//! Cross-platform serial port manager (macOS, Linux, Windows).
//!
//! Opens a serial device with the requested line settings (baud, data bits,
//! parity, stop bits, flow control) and bridges its I/O to the terminal UI
//! through `serial-data-{session_id}` / `serial-closed-{session_id}` events,
//! mirroring the local PTY manager.
//!
//! Each session is driven by a single IO thread that exclusively owns the
//! device handle: it is the only place that reads or writes the port, so typed
//! input never queues behind a blocking read, and nothing on Tauri's async
//! runtime ever waits for the hardware. Keyboard input is handed to that thread
//! through a channel, which makes `serial_write` an instant queue push.

use serial::{
    BaudRate, CharSize, FlowControl, Parity, PortSettings, SerialPort, SerialPortSettings,
    StopBits, SystemPort,
};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

/// Timeout for a single blocking read/write on the device. The IO thread wakes
/// at least this often to flush queued keystrokes, emit batched output and
/// notice a requested close, so it must stay short.
const IO_TIMEOUT: Duration = Duration::from_millis(10);

/// Read chunk size for serial data events.
const READ_CHUNK: usize = 4096;

/// At most this many queued bytes are written to the device per loop pass, so a
/// large paste can't hold up incoming data.
const WRITE_CHUNK: usize = 1024;

/// Pause after a zero-length read, so a driver that keeps reporting "readable"
/// with no bytes can't turn the IO thread into a busy loop.
const IDLE_PAUSE: Duration = Duration::from_millis(2);

/// Adaptive output coalescing, same shape as the SSH/PTY streaming workers: an
/// idle device emits each chunk immediately (interactive echo at 0ms), a burst
/// is batched into ~8ms / 64KB events so a chatty device (boot logs, a `cat` of
/// a file) can't saturate the IPC bridge.
const OUTPUT_COALESCE_DELAY: Duration = Duration::from_millis(8);
const OUTPUT_COALESCE_CAP: usize = 64 * 1024;

/// How long `close` waits for the IO thread to release the device. The thread
/// normally exits on its next wakeup; the bound only matters if a driver call
/// refuses to return.
const SHUTDOWN_WAIT: Duration = Duration::from_millis(500);

/// Baud rates offered in the UI. The `serial` crate (termios) only accepts
/// rates it has a constant for, so keep this list conservative.
pub const SUPPORTED_BAUDS: &[u32] = &[9600, 19200, 38400, 57600, 115200, 230400];

/// One open serial session: a queue of pending input plus its IO thread.
struct SerialSession {
    /// Bytes typed in the terminal, drained by the IO thread.
    writer: Mutex<Sender<Vec<u8>>>,
    stop: Arc<AtomicBool>,
    /// Handle of the IO thread, taken by `close` so the port is released by the
    /// time the close command returns. Shared with the spawn site, which fills
    /// it in right after the thread starts.
    thread: Arc<Mutex<Option<JoinHandle<()>>>>,
}

#[derive(Clone)]
pub struct SerialManager {
    sessions: Arc<Mutex<HashMap<String, SerialSession>>>,
}

impl SerialManager {
    pub fn new() -> Self {
        SerialManager {
            sessions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Open `port_name` and start streaming its output to the frontend.
    pub async fn open(
        &self,
        app: AppHandle,
        session_id: String,
        port_name: String,
        baud_rate: u32,
        data_bits: Option<u8>,
        parity: Option<String>,
        stop_bits: Option<u8>,
        flow_control: Option<String>,
    ) -> Result<(), String> {
        let port_name = port_name.trim().to_string();
        if !is_allowed_port(&port_name) {
            return Err(format!("Invalid serial port: {}", port_name));
        }
        let settings = build_settings(
            baud_rate,
            data_bits.unwrap_or(8),
            parity.as_deref().unwrap_or("none"),
            stop_bits.unwrap_or(1),
            flow_control.as_deref().unwrap_or("none"),
        )?;

        // A reconnect under the same session id (e.g. "Retry" in the terminal)
        // must not leave the previous handle open on the same device.
        if let Some(previous) = self.take_session(&session_id) {
            previous.shutdown();
        }

        let mut port = serial::open(&port_name)
            .map_err(|e| format!("Failed to open serial port '{port_name}': {e}"))?;
        port.configure(&settings)
            .map_err(|e| format!("Failed to configure serial port '{port_name}': {e}"))?;
        port.set_timeout(IO_TIMEOUT)
            .map_err(|e| format!("Failed to set serial timeout: {e}"))?;

        let (writer, write_rx) = mpsc::channel::<Vec<u8>>();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_slot: Arc<Mutex<Option<JoinHandle<()>>>> = Arc::new(Mutex::new(None));

        {
            let mut sessions = self.sessions.lock().map_err(|e| e.to_string())?;
            sessions.insert(
                session_id.clone(),
                SerialSession {
                    writer: Mutex::new(writer),
                    stop: stop.clone(),
                    thread: thread_slot.clone(),
                },
            );
        }

        let sessions_ref = self.sessions.clone();
        let sid = session_id.clone();
        let thread_stop = stop.clone();
        let thread_app = app.clone();

        let handle = std::thread::spawn(move || {
            run_io_thread(thread_app, sid, port, write_rx, thread_stop, sessions_ref);
        });

        // Publish the handle so `close` can wait for the device to be released.
        if let Ok(mut slot) = thread_slot.lock() {
            *slot = Some(handle);
        }

        Ok(())
    }

    /// Write bytes to an open serial session.
    ///
    /// The bytes are queued for the session's IO thread and the call returns
    /// immediately: typing never waits on the device (nor on a Tauri runtime
    /// worker thread) no matter how busy the port is in the other direction.
    pub fn write(&self, session_id: &str, data: &[u8]) -> Result<(), String> {
        if data.is_empty() {
            return Ok(());
        }
        let sessions = self.sessions.lock().map_err(|e| e.to_string())?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| format!("Serial session '{session_id}' not found"))?;
        let writer = session.writer.lock().map_err(|e| e.to_string())?;
        writer
            .send(data.to_vec())
            .map_err(|_| format!("Serial session '{session_id}' is no longer open"))
    }

    /// Close a serial session, stop its IO thread and wait for the port to be
    /// released.
    pub fn close(&self, session_id: &str) -> Result<(), String> {
        if let Some(session) = self.take_session(session_id) {
            session.shutdown();
        }
        Ok(())
    }

    /// Close every open serial session (called on application shutdown).
    pub fn close_all(&self) {
        let sessions = match self.sessions.lock() {
            Ok(mut map) => std::mem::take(&mut *map),
            Err(_) => return,
        };
        for (_, session) in sessions {
            session.stop.store(true, Ordering::SeqCst);
            // Dropping the session closes the write channel; each IO thread
            // exits on its next wakeup and drops its device handle.
        }
    }

    /// Remove a session from the map so the caller owns shutting it down.
    fn take_session(&self, session_id: &str) -> Option<SerialSession> {
        self.sessions
            .lock()
            .ok()
            .and_then(|mut sessions| sessions.remove(session_id))
    }
}

impl Default for SerialManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SerialSession {
    /// Stop the IO thread and release the device. Returns once the port is
    /// closed (or after `SHUTDOWN_WAIT` if a driver call refuses to return).
    fn shutdown(self) {
        self.stop.store(true, Ordering::SeqCst);
        let handle = self.thread.lock().ok().and_then(|mut slot| slot.take());
        // Dropping the session also drops the write channel, so the IO thread
        // notices even while it is blocked in a read.
        drop(self);
        if let Some(handle) = handle {
            let deadline = Instant::now() + SHUTDOWN_WAIT;
            while !handle.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            if handle.is_finished() {
                let _ = handle.join();
            }
        }
    }
}

/// Buffers device output before it is handed to the IPC bridge (see
/// `OUTPUT_COALESCE_DELAY`).
struct OutputBatcher {
    pending: Vec<u8>,
    cooldown_until: Option<Instant>,
}

impl OutputBatcher {
    fn new() -> Self {
        Self {
            pending: Vec::new(),
            cooldown_until: None,
        }
    }

    /// Feed freshly read bytes; returns a batch to emit immediately, if any.
    fn push(&mut self, now: Instant, data: &[u8]) -> Option<Vec<u8>> {
        if self.cooldown_until.is_none() {
            // Idle stream: emit interactive echo right away.
            self.cooldown_until = Some(now + OUTPUT_COALESCE_DELAY);
            return Some(data.to_vec());
        }
        self.pending.extend_from_slice(data);
        if self.pending.len() >= OUTPUT_COALESCE_CAP {
            self.cooldown_until = None;
            return self.take_pending();
        }
        None
    }

    /// Returns the buffered burst once the cooldown has elapsed.
    fn take_due(&mut self, now: Instant) -> Option<Vec<u8>> {
        match self.cooldown_until {
            Some(until) if now >= until => {
                self.cooldown_until = None;
                self.take_pending()
            }
            _ => None,
        }
    }

    /// Returns whatever is still buffered (the session is ending).
    fn take_all(&mut self) -> Option<Vec<u8>> {
        self.cooldown_until = None;
        self.take_pending()
    }

    fn take_pending(&mut self) -> Option<Vec<u8>> {
        if self.pending.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.pending))
        }
    }
}

/// Whether a read/write error just means "nothing to do yet" (the port's own
/// timeout fired) rather than a dead device.
fn is_transient(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::Interrupted
    )
}

/// Body of a serial session's IO thread: the only code that touches the device.
///
/// Every pass (a) hands queued keystrokes to the device, (b) emits any batched
/// output that is due and (c) does one bounded read, which doubles as the
/// wakeup that notices `stop`.
fn run_io_thread(
    app: AppHandle,
    session_id: String,
    mut port: SystemPort,
    write_rx: Receiver<Vec<u8>>,
    stop: Arc<AtomicBool>,
    sessions: Arc<Mutex<HashMap<String, SerialSession>>>,
) {
    let data_event = format!("serial-data-{session_id}");
    let closed_event = format!("serial-closed-{session_id}");
    let mut buf = [0u8; READ_CHUNK];
    let mut outgoing: Vec<u8> = Vec::new();
    let mut batcher = OutputBatcher::new();
    let mut device_lost = false;

    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }

        // Input typed since the last pass. The device belongs to this thread
        // alone, so writes never queue behind a read.
        match write_rx.try_recv() {
            Ok(chunk) => outgoing.extend_from_slice(&chunk),
            Err(TryRecvError::Empty) => {}
            // `close` dropped the session, and with it the sender.
            Err(TryRecvError::Disconnected) => break,
        }

        if !outgoing.is_empty() {
            let len = outgoing.len().min(WRITE_CHUNK);
            match port.write(&outgoing[..len]) {
                // A short write is normal on a serial line: keep the rest for
                // the next pass. No tcdrain here — waiting for bytes to leave
                // the wire would stall both echo and reading.
                Ok(written) => {
                    outgoing.drain(..written);
                }
                Err(e) if is_transient(&e) => {}
                Err(_) => {
                    device_lost = true;
                    break;
                }
            }
        }

        if let Some(batch) = batcher.take_due(Instant::now()) {
            let _ = app.emit(&data_event, batch);
        }

        match port.read(&mut buf) {
            Ok(0) => std::thread::sleep(IDLE_PAUSE),
            Ok(n) => {
                if let Some(batch) = batcher.push(Instant::now(), &buf[..n]) {
                    let _ = app.emit(&data_event, batch);
                }
            }
            // The port's own timeout: nothing arrived, go flush queued input
            // and re-check `stop`.
            Err(e) if is_transient(&e) => {}
            Err(_) => {
                // Device unplugged or reset.
                device_lost = true;
                break;
            }
        }
    }

    // Release the device before telling anyone, so it can be reopened right away.
    drop(port);

    if let Some(batch) = batcher.take_all() {
        let _ = app.emit(&data_event, batch);
    }

    // Drop the map entry unless `close` already removed it (or a newer session
    // reused the id).
    let still_registered = match sessions.lock() {
        Ok(mut map) => {
            let ours = map
                .get(&session_id)
                .map(|s| Arc::ptr_eq(&s.stop, &stop))
                .unwrap_or(false);
            if ours {
                map.remove(&session_id);
            }
            ours
        }
        Err(_) => false,
    };

    // A requested close (tab closed in the UI) must not report "closed" back.
    if device_lost && still_registered {
        let _ = app.emit(&closed_event, ());
    }
}

/// Build `PortSettings` from the frontend's line parameters.
fn build_settings(
    baud_rate: u32,
    data_bits: u8,
    parity: &str,
    stop_bits: u8,
    flow_control: &str,
) -> Result<PortSettings, String> {
    // `BaudRate::from_speed` accepts any number (`BaudOther`), but the
    // underlying termios call rejects rates it has no constant for, so restrict
    // to the rates offered in the UI before touching the device.
    if !SUPPORTED_BAUDS.contains(&baud_rate) {
        return Err(format!(
            "Unsupported baud rate {baud_rate}: supported rates are {SUPPORTED_BAUDS:?}"
        ));
    }

    let mut settings = PortSettings {
        baud_rate: BaudRate::Baud9600,
        char_size: CharSize::Bits8,
        parity: Parity::ParityNone,
        stop_bits: StopBits::Stop1,
        flow_control: FlowControl::FlowNone,
    };
    settings
        .set_baud_rate(BaudRate::from_speed(baud_rate as usize))
        .map_err(|e| format!("Unsupported baud rate {baud_rate}: {e}"))?;

    settings.set_char_size(match data_bits {
        5 => CharSize::Bits5,
        6 => CharSize::Bits6,
        7 => CharSize::Bits7,
        8 => CharSize::Bits8,
        other => return Err(format!("Unsupported data bits: {other}")),
    });

    settings.set_parity(match parity.to_ascii_lowercase().as_str() {
        "none" | "" => Parity::ParityNone,
        "odd" => Parity::ParityOdd,
        "even" => Parity::ParityEven,
        other => return Err(format!("Unsupported parity: {other}")),
    });

    settings.set_stop_bits(match stop_bits {
        1 => StopBits::Stop1,
        2 => StopBits::Stop2,
        other => return Err(format!("Unsupported stop bits: {other}")),
    });

    settings.set_flow_control(match flow_control.to_ascii_lowercase().as_str() {
        "none" | "" => FlowControl::FlowNone,
        "software" => FlowControl::FlowSoftware,
        "hardware" => FlowControl::FlowHardware,
        other => return Err(format!("Unsupported flow control: {other}")),
    });

    Ok(settings)
}

/// Enumerate serial devices that a user could reasonably connect to.
pub fn list_available_ports() -> Vec<String> {
    #[cfg(not(target_os = "windows"))]
    {
        let mut ports = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/dev") {
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    if is_serial_device_name(name) {
                        ports.push(format!("/dev/{name}"));
                    }
                }
            }
        }
        ports.sort();
        ports.dedup();
        ports
    }

    #[cfg(target_os = "windows")]
    {
        // The `serial` crate has no port enumeration on Windows; probe the
        // COM1..COM32 range, which covers built-in and USB adapters.
        (1..=32).map(|n| format!("COM{n}")).collect()
    }
}

/// Whether a `/dev` entry looks like an outbound serial device.
/// On macOS `cu.*` is the call-out port (the right one to open); `tty.*`
/// blocks while waiting for carrier detect, so it is not listed.
fn is_serial_device_name(name: &str) -> bool {
    name.starts_with("cu.")
        || name.starts_with("ttyUSB")
        || name.starts_with("ttyACM")
        || name.starts_with("ttyAMA")
        || name.starts_with("ttyS")
        || name.starts_with("rfcomm")
}

/// Restrict opening to plausible serial device paths so a compromised frontend
/// can't ask the backend to open arbitrary files as a serial port.
fn is_allowed_port(port: &str) -> bool {
    if port.is_empty() || port.contains("..") {
        return false;
    }

    #[cfg(target_os = "windows")]
    {
        let upper = port.to_ascii_uppercase();
        let digits = upper.strip_prefix("COM").unwrap_or("");
        !digits.is_empty()
            && digits.chars().all(|c| c.is_ascii_digit())
            && digits
                .parse::<u32>()
                .map(|n| (1..=256).contains(&n))
                .unwrap_or(false)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let rest = match port.strip_prefix("/dev/") {
            Some(rest) => rest,
            None => return false,
        };
        !rest.contains('/') && is_serial_device_name(rest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_settings_rejects_bad_values() {
        assert!(build_settings(9600, 8, "none", 1, "none").is_ok());
        assert!(build_settings(115200, 7, "even", 2, "hardware").is_ok());
        assert!(build_settings(12345, 8, "none", 1, "none").is_err());
        assert!(build_settings(9600, 9, "none", 1, "none").is_err());
        assert!(build_settings(9600, 8, "mark", 1, "none").is_err());
        assert!(build_settings(9600, 8, "none", 3, "none").is_err());
        assert!(build_settings(9600, 8, "none", 1, "rts").is_err());
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn test_allowed_port_paths() {
        assert!(is_allowed_port("/dev/cu.usbserial-1420"));
        assert!(is_allowed_port("/dev/ttyUSB0"));
        assert!(is_allowed_port("/dev/ttyACM0"));
        assert!(!is_allowed_port("/dev/tty.USB0"));
        assert!(!is_allowed_port("/dev/pts/1"));
        assert!(!is_allowed_port("/tmp/ttyUSB0"));
        assert!(!is_allowed_port("/dev/../etc/passwd"));
        assert!(!is_allowed_port(""));
    }

    #[test]
    fn test_manager_lifecycle() {
        let manager = SerialManager::new();
        assert!(manager.write("missing", b"x").is_err());
        // Closing an unknown session is a no-op.
        assert!(manager.close("missing").is_ok());
        manager.close_all();
    }

    #[test]
    fn test_transient_errors_are_not_device_loss() {
        assert!(is_transient(&std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "read timed out"
        )));
        assert!(is_transient(&std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "nothing yet"
        )));
        assert!(is_transient(&std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "signal"
        )));
        // An unplugged device surfaces as a hard error, not a timeout.
        assert!(!is_transient(&std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "device gone"
        )));
        // Any other I/O failure means the device is gone, not just quiet.
        let generic = std::io::Error::other("unspecified i/o error");
        assert!(!is_transient(&generic));
    }

    #[test]
    fn test_output_batcher_emits_idle_immediately_and_batches_bursts() {
        let mut batcher = OutputBatcher::new();
        let t0 = Instant::now();

        // Idle stream: first chunk goes out with no added latency.
        assert_eq!(batcher.push(t0, b"a"), Some(b"a".to_vec()));

        // Following chunks inside the cooldown window are accumulated.
        assert_eq!(batcher.push(t0, b"b"), None);
        assert_eq!(batcher.push(t0, b"c"), None);
        assert_eq!(batcher.take_due(t0), None);

        // Once the window elapsed the burst is emitted as one batch, and the
        // stream is idle again.
        let due = t0 + OUTPUT_COALESCE_DELAY;
        assert_eq!(batcher.take_due(due), Some(b"bc".to_vec()));
        assert_eq!(batcher.take_due(due), None);
        assert_eq!(batcher.take_all(), None);

        // Idle again -> immediate emit, then a cap-sized burst flushes at once.
        assert_eq!(batcher.push(due, b"z"), Some(b"z".to_vec()));
        let burst = vec![b'y'; OUTPUT_COALESCE_CAP];
        assert_eq!(
            batcher.push(due, &burst).map(|b| b.len()),
            Some(OUTPUT_COALESCE_CAP)
        );
        assert_eq!(batcher.take_all(), None);

        // Whatever is still buffered is returned when the session ends.
        assert_eq!(batcher.push(due, b"1"), Some(b"1".to_vec()));
        assert_eq!(batcher.push(due, b"2"), None);
        assert_eq!(batcher.take_all(), Some(b"2".to_vec()));
        assert_eq!(batcher.take_all(), None);
    }

    #[test]
    fn test_list_ports_is_sorted_and_deduped() {
        let ports = list_available_ports();
        let mut sorted = ports.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(ports, sorted);
    }
}

