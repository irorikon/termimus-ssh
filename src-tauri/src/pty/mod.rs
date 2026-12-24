//! Cross-platform local PTY manager (macOS, Linux, Windows ConPTY).
//!
//! Spawns local interactive shells (zsh/bash on POSIX, PowerShell/cmd on Windows)
//! and bridges I/O to Tauri IPC events with near-zero latency, adaptive chunk coalescing,
//! and automatic child process reaping.

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use tauri::{AppHandle, Emitter};
use tokio::sync::RwLock;

pub struct LocalPtySession {
    pub id: String,
    master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    /// Queue to the session's writer thread, which is the only owner of the PTY
    /// master writer. See [`spawn_writer_thread`] for why writes are offloaded.
    writer_tx: Sender<Vec<u8>>,
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
}

/// Hands the PTY master writer to a dedicated OS thread and feeds it from `rx`.
///
/// Writing to a PTY master is a blocking syscall: the kernel buffers only about
/// a kilobyte of input, so once a foreground program stops reading its stdin
/// (a `sleep`, a paused app, Ctrl+S flow control) `write_all` blocks until it
/// reads again. Doing that inside `write` blocked an async worker and, because
/// it held the session map lock, also `kill` — the tab could not be closed. A
/// thread of its own absorbs the stall; `write` only pushes onto the queue.
fn spawn_writer_thread(mut writer: Box<dyn Write + Send>, rx: Receiver<Vec<u8>>) -> JoinHandle<()> {
    std::thread::spawn(move || {
        while let Ok(mut buf) = rx.recv() {
            // Coalesce anything already queued (a paste, fast typing) into one
            // write so the blocked-then-resumed case makes fewer syscalls.
            while let Ok(more) = rx.try_recv() {
                buf.extend_from_slice(&more);
            }
            if writer.write_all(&buf).is_err() {
                break;
            }
            let _ = writer.flush();
        }
    })
}

/// Kills the shell and reaps it. `portable_pty`'s Unix `kill` sends SIGHUP and
/// then waits in short sleeps before escalating to SIGKILL, so callers run this
/// off the async runtime and outside any lock they share with other tabs.
fn terminate_child(child: &Mutex<Box<dyn Child + Send + Sync>>) {
    if let Ok(mut child) = child.lock() {
        let _ = child.kill();
        let _ = child.try_wait();
    }
}

#[derive(Clone)]
pub struct PtyManager {
    sessions: Arc<RwLock<HashMap<String, Arc<LocalPtySession>>>>,
}

impl PtyManager {
    pub fn new() -> Self {
        PtyManager {
            sessions: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Detect the default interactive shell for the host operating system.
    pub fn detect_default_shell() -> String {
        #[cfg(target_os = "windows")]
        {
            // On Windows, preferred order:
            // 1. PowerShell 7+ (pwsh.exe)
            // 2. Windows PowerShell (powershell.exe)
            // 3. Command Prompt (cmd.exe)
            if which_executable("pwsh.exe") {
                "pwsh.exe".to_string()
            } else if which_executable("powershell.exe") {
                "powershell.exe".to_string()
            } else {
                std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string())
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            if let Ok(shell) = std::env::var("SHELL") {
                let trimmed = shell.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
            if std::path::Path::new("/bin/zsh").exists() {
                "/bin/zsh".to_string()
            } else if std::path::Path::new("/bin/bash").exists() {
                "/bin/bash".to_string()
            } else {
                "/bin/sh".to_string()
            }
        }
    }

    /// Spawn a new local PTY process and stream its output to frontend via `pty-data-{session_id}`.
    pub async fn spawn(
        &self,
        app: AppHandle,
        session_id: String,
        cols: u16,
        rows: u16,
        shell_path: Option<String>,
    ) -> Result<String, String> {
        let cols = cols.max(10);
        let rows = rows.max(3);

        let shell = match shell_path.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            Some(requested) => {
                if !is_allowed_shell(&requested) {
                    return Err(format!("Shell is not an allowed login shell: {requested}"));
                }
                requested
            }
            None => Self::detect_default_shell(),
        };

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("Failed to open PTY: {e}"))?;

        let cmd = build_shell_command(&shell);

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("Failed to spawn shell '{shell}': {e}"))?;

        let writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("Failed to open PTY writer: {e}"))?;

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("Failed to clone PTY reader: {e}"))?;

        let (writer_tx, writer_rx) = mpsc::channel::<Vec<u8>>();
        spawn_writer_thread(writer, writer_rx);

        let session = Arc::new(LocalPtySession {
            id: session_id.clone(),
            master: Arc::new(Mutex::new(pair.master)),
            writer_tx,
            child: Arc::new(Mutex::new(child)),
        });

        {
            let mut sessions = self.sessions.write().await;
            sessions.insert(session_id.clone(), session.clone());
        }

        let event_name = format!("pty-data-{session_id}");
        let closed_event = format!("pty-closed-{session_id}");
        let app_clone = app.clone();

        let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(256);

        // Dedicated background reader thread to read stdout/stderr from master PTY
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if tx.blocking_send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });

        let sessions_for_exit = self.sessions.clone();
        let sid_for_exit = session_id.clone();
        let child_for_exit = session.child.clone();

        // Adaptive output coalescing (identical to SSH PTY streaming):
        // 1. Idle stream: emit interactive keystroke echo immediately (0ms delay)
        // 2. High-output bursts (cat, build logs): accumulate in pending & emit in ~8ms batches / 64KB cap
        tokio::spawn(async move {
            let mut pending: Vec<u8> = Vec::new();
            let flush_delay = tokio::time::Duration::from_millis(8);
            let mut flush_deadline: Option<tokio::time::Instant> = None;

            loop {
                let sleep = async {
                    match flush_deadline {
                        Some(deadline) => tokio::time::sleep_until(deadline).await,
                        None => std::future::pending::<()>().await,
                    }
                };

                tokio::select! {
                    chunk = rx.recv() => {
                        match chunk {
                            Some(data) => {
                                match flush_deadline {
                                    None => {
                                        // Idle stream: emit interactive echo immediately (0ms delay)
                                        let _ = app_clone.emit(&event_name, data);
                                        flush_deadline = Some(tokio::time::Instant::now() + flush_delay);
                                    }
                                    Some(_) => {
                                        pending.extend_from_slice(&data);
                                        if pending.len() >= 64 * 1024 {
                                            let _ = app_clone.emit(&event_name, std::mem::take(&mut pending));
                                            flush_deadline = None;
                                        }
                                    }
                                }
                            }
                            None => break, // Reader thread reached EOF (shell exited)
                        }
                    }
                    _ = sleep => {
                        // 8ms cooldown expired: flush accumulated burst
                        if !pending.is_empty() {
                            let _ = app_clone.emit(&event_name, std::mem::take(&mut pending));
                        }
                        flush_deadline = None;
                    }
                }
            }

            if !pending.is_empty() {
                let _ = app_clone.emit(&event_name, std::mem::take(&mut pending));
            }

            // Cleanup session from map and reap child process to prevent zombie processes
            {
                let mut map = sessions_for_exit.write().await;
                map.remove(&sid_for_exit);
            }
            if let Ok(mut child) = child_for_exit.lock() {
                let _ = child.try_wait();
            }

            let _ = app_clone.emit(&closed_event, ());
        });

        Ok(session_id)
    }

    /// Write user keyboard input to the running PTY process.
    ///
    /// The bytes are queued to the session's writer thread and this returns
    /// immediately, so a program that stopped reading its input can never hold
    /// up typing in this or any other tab.
    pub async fn write(&self, session_id: &str, data: &[u8]) -> Result<(), String> {
        if data.is_empty() {
            return Ok(());
        }

        let tx = {
            let sessions = self.sessions.read().await;
            sessions
                .get(session_id)
                .ok_or_else(|| format!("Local PTY session '{session_id}' not found"))?
                .writer_tx
                .clone()
        };

        tx.send(data.to_vec())
            .map_err(|_| format!("Local PTY session '{session_id}' is no longer running"))
    }

    /// Resize PTY dimensions when window or split pane dimensions change.
    pub async fn resize(&self, session_id: &str, cols: u16, rows: u16) -> Result<(), String> {
        let cols = cols.max(10);
        let rows = rows.max(3);

        let sessions = self.sessions.read().await;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| format!("Local PTY session '{session_id}' not found"))?;

        let master = session.master.lock().map_err(|e| e.to_string())?;
        master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("PTY resize failed: {e}"))?;
        Ok(())
    }

    /// Terminate a running PTY session and clean up.
    pub async fn kill(&self, session_id: &str) -> Result<(), String> {
        // Drop the map lock before touching the child: killing and reaping can
        // sleep, and it must not hold up `write` or `spawn` in other tabs.
        let session = {
            let mut sessions = self.sessions.write().await;
            sessions.remove(session_id)
        };
        if let Some(session) = session {
            let _ = tokio::task::spawn_blocking(move || terminate_child(&session.child)).await;
        }
        Ok(())
    }

    /// Terminate all running PTY sessions (called on application shutdown).
    pub async fn kill_all(&self) {
        let sessions: Vec<Arc<LocalPtySession>> = {
            let mut sessions = self.sessions.write().await;
            sessions.drain().map(|(_, session)| session).collect()
        };
        for session in sessions {
            let _ = tokio::task::spawn_blocking(move || terminate_child(&session.child)).await;
        }
    }
}

impl Drop for LocalPtySession {
    fn drop(&mut self) {
        terminate_child(&self.child);
    }
}

/// Build the command line used to launch a local shell.
///
/// On POSIX systems the shell is started as a login shell (`-l`) so it reads
/// the same startup files as a native terminal (`/etc/zprofile`, `~/.zprofile`
/// — where Homebrew's `brew shellenv` usually lives — `/etc/profile`,
/// `~/.profile`, …). An app launched from the Dock/Finder only inherits a bare
/// `PATH=/usr/bin:/bin:/usr/sbin:/sbin`, so without this, tools installed by
/// package managers (e.g. `brew`) are "command not found" compared to a
/// native terminal.
fn build_shell_command(shell: &str) -> CommandBuilder {
    let mut cmd = CommandBuilder::new(shell);

    #[cfg(not(target_os = "windows"))]
    for arg in login_shell_args(shell) {
        cmd.arg(arg);
    }

    // Spawn shell in user's home directory if available
    if let Some(home) = dirs::home_dir() {
        cmd.cwd(home);
    }

    // Standard terminal environment variables
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERM_PROGRAM", "Termimus");
    #[cfg(not(target_os = "windows"))]
    if std::env::var_os("SHELL").is_none() {
        cmd.env("SHELL", shell);
    }
    if std::env::var_os("LANG").is_none() {
        cmd.env("LANG", "en_US.UTF-8");
    }
    cmd
}

/// Arguments that make a POSIX shell start as a login shell, or none for shells
/// whose `-l` flag means something else (we then keep the plain invocation).
#[cfg(not(target_os = "windows"))]
fn login_shell_args(shell: &str) -> &'static [&'static str] {
    let name = std::path::Path::new(shell)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(shell);
    match name {
        "sh" | "bash" | "zsh" | "fish" | "dash" | "ash" | "ksh" | "mksh" | "pdksh" | "csh"
        | "tcsh" | "yash" => &["-l"],
        _ => &[],
    }
}

#[cfg(target_os = "windows")]
fn which_executable(name: &str) -> bool {
    if let Some(paths) = std::env::var_os("PATH") {
        for path in std::env::split_paths(&paths) {
            let full = path.join(name);
            if full.is_file() {
                return true;
            }
        }
    }
    false
}

/// The webview can request a specific shell, so restrict it to real shells
/// instead of letting any script launch an arbitrary binary.
#[cfg(not(target_os = "windows"))]
fn is_allowed_shell(shell: &str) -> bool {
    if shell == PtyManager::detect_default_shell() {
        return true;
    }
    std::fs::read_to_string("/etc/shells")
        .map(|list| {
            list.lines()
                .map(str::trim)
                .any(|line| !line.starts_with('#') && line == shell)
        })
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
fn is_allowed_shell(shell: &str) -> bool {
    let name = std::path::Path::new(shell)
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(name.as_str(), "pwsh.exe" | "powershell.exe" | "cmd.exe" | "bash.exe" | "wsl.exe")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_allowed_shell() {
        assert!(is_allowed_shell(&PtyManager::detect_default_shell()));
        assert!(!is_allowed_shell("/tmp/not-a-shell"));
    }

    #[test]
    fn test_detect_default_shell() {
        let shell = PtyManager::detect_default_shell();
        assert!(!shell.trim().is_empty(), "Default shell must not be empty");
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn test_login_shell_args_for_posix_shells() {
        assert_eq!(login_shell_args("/bin/zsh"), &["-l"]);
        assert_eq!(login_shell_args("/bin/bash"), &["-l"]);
        assert_eq!(login_shell_args("/usr/local/bin/fish"), &["-l"]);
        assert_eq!(login_shell_args("/bin/sh"), &["-l"]);
        // Shells whose `-l` means something else keep the plain invocation.
        assert!(login_shell_args("/opt/homebrew/bin/nu").is_empty());
    }

    #[test]
    fn test_build_shell_command_env() {
        let cmd = build_shell_command("/bin/zsh");
        assert_eq!(cmd.get_argv()[0], std::ffi::OsString::from("/bin/zsh"));
        assert_eq!(
            cmd.get_env("TERM"),
            Some(std::ffi::OsStr::new("xterm-256color"))
        );
        assert_eq!(
            cmd.get_env("TERM_PROGRAM"),
            Some(std::ffi::OsStr::new("Termimus"))
        );
        assert_eq!(
            cmd.get_env("COLORTERM"),
            Some(std::ffi::OsStr::new("truecolor"))
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn test_build_shell_command_starts_login_shell() {
        let cmd = build_shell_command("/bin/zsh");
        assert_eq!(
            cmd.get_argv(),
            &vec![
                std::ffi::OsString::from("/bin/zsh"),
                std::ffi::OsString::from("-l"),
            ]
        );
        if let Some(home) = dirs::home_dir() {
            assert_eq!(cmd.get_cwd(), Some(&home.into_os_string()));
        }
    }

    /// Regression test for "brew: command not found" in the local terminal: a
    /// login shell must read `~/.profile` / `~/.zprofile`, where Homebrew's
    /// `brew shellenv` adds `/opt/homebrew/bin` to `PATH`, even when the app
    /// was started from Finder with a bare `PATH`.
    #[cfg(not(target_os = "windows"))]
    #[test]
    fn test_login_shell_reads_profile_path() {
        if !std::path::Path::new("/bin/sh").exists() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("termimus-pty-test-{}", std::process::id()));
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(dir.join(".profile"), "export PATH=\"$HOME/bin:$PATH\"\n").unwrap();

        let output = std::process::Command::new("/bin/sh")
            .args(login_shell_args("/bin/sh"))
            .arg("-c")
            .arg("printf '%s' \"$PATH\"")
            .env_clear()
            .env("HOME", &dir)
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .output()
            .unwrap();
        let path = String::from_utf8_lossy(&output.stdout).into_owned();
        let _ = std::fs::remove_dir_all(&dir);

        assert!(
            path.contains(&bin.to_string_lossy().to_string()),
            "login shell did not load ~/.profile PATH: {path}"
        );
    }

    #[test]
    fn test_writer_thread_preserves_order_and_exits_on_close() {
        struct Spy(Arc<Mutex<Vec<u8>>>);
        impl Write for Spy {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let sink = Arc::new(Mutex::new(Vec::new()));
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let handle = spawn_writer_thread(Box::new(Spy(sink.clone())), rx);

        tx.send(b"abc".to_vec()).unwrap();
        tx.send(b"def".to_vec()).unwrap();
        tx.send(b"ghi".to_vec()).unwrap();
        // Closing the session drops the sender; the thread must finish and exit.
        drop(tx);
        handle.join().unwrap();

        assert_eq!(&sink.lock().unwrap()[..], b"abcdefghi");
    }

    /// End-to-end through the writer thread: input queued for a live child must
    /// reach it in order, across chunk boundaries (a line typed in pieces).
    #[cfg(unix)]
    #[test]
    fn test_writer_thread_delivers_input_to_live_child() {
        if !std::path::Path::new("/bin/cat").exists() {
            return;
        }

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 10,
                cols: 40,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();

        let mut child = pair
            .slave
            .spawn_command(CommandBuilder::new("/bin/cat"))
            .unwrap();
        let writer = pair.master.take_writer().unwrap();
        let mut reader = pair.master.try_clone_reader().unwrap();
        drop(pair.slave);

        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let handle = spawn_writer_thread(writer, rx);

        let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 1024];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || out_tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });

        tx.send(b"ab".to_vec()).unwrap();
        tx.send(b"cd".to_vec()).unwrap();
        tx.send(b"\n".to_vec()).unwrap();

        // The terminal echoes what it was given, so "abcd" appearing means all
        // three chunks arrived in order.
        let mut seen = String::new();
        while !seen.contains("abcd") {
            let chunk = out_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .expect("no output from cat within 2s");
            seen.push_str(&String::from_utf8_lossy(&chunk));
        }

        let _ = child.kill();
        let _ = child.try_wait();
        drop(tx);
        handle.join().unwrap();
    }

    /// Regression test for the local terminal freezing on a foreground program
    /// that stops reading its input: the kernel's PTY input buffer holds about a
    /// kilobyte, after which writing to the master blocks. Queuing input must
    /// stay instant no matter how long the writer thread is stuck.
    #[cfg(unix)]
    #[test]
    fn test_write_queue_does_not_block_on_unread_pty() {
        if !std::path::Path::new("/bin/sleep").exists() {
            return;
        }

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 10,
                cols: 40,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();

        let mut cmd = CommandBuilder::new("/bin/sleep");
        cmd.arg("30");
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        let writer = pair.master.take_writer().unwrap();
        // Only the child holds the slave side now, so killing it unblocks the
        // writer thread with EIO.
        drop(pair.slave);

        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let handle = spawn_writer_thread(writer, rx);

        // Far more than the PTY input buffer: the writer thread is stuck in
        // write_all almost immediately.
        let started = std::time::Instant::now();
        for _ in 0..64 {
            tx.send(vec![b'x'; 1024]).unwrap();
        }
        let enqueue = started.elapsed();

        let _ = child.kill();
        let _ = child.try_wait();
        drop(tx);
        handle.join().unwrap();

        assert!(
            enqueue < std::time::Duration::from_millis(500),
            "queuing local terminal input blocked for {enqueue:?}"
        );
    }

    #[tokio::test]
    async fn test_pty_manager_lifecycle() {
        let manager = PtyManager::new();
        assert_eq!(manager.sessions.read().await.len(), 0);

        // Kill non-existent session should return Ok without panic
        assert!(manager.kill("non-existent").await.is_ok());
    }
}
