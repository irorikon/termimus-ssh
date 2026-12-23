//! Cross-platform serial port manager (macOS, Linux, Windows).
//!
//! Opens a serial device with the requested line settings (baud, data bits,
//! parity, stop bits, flow control) and bridges its I/O to the terminal UI
//! through `serial-data-{session_id}` / `serial-closed-{session_id}` events,
//! mirroring the local PTY manager.

use serial::{
    BaudRate, CharSize, FlowControl, Parity, PortSettings, SerialPort, SerialPortSettings,
    StopBits, SystemPort,
};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

/// Timeout for a single blocking read. Kept short so the reader thread notices
/// a requested close (or an unplugged device) promptly.
const READ_TIMEOUT: Duration = Duration::from_millis(50);

/// Read chunk size for serial data events.
const READ_CHUNK: usize = 4096;

/// Baud rates offered in the UI. The `serial` crate (termios) only accepts
/// rates it has a constant for, so keep this list conservative.
pub const SUPPORTED_BAUDS: &[u32] = &[9600, 19200, 38400, 57600, 115200, 230400];

struct SerialSession {
    port: Arc<Mutex<SystemPort>>,
    stop: Arc<AtomicBool>,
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

        let mut port = serial::open(&port_name)
            .map_err(|e| format!("Failed to open serial port '{port_name}': {e}"))?;
        port.configure(&settings)
            .map_err(|e| format!("Failed to configure serial port '{port_name}': {e}"))?;
        port.set_timeout(READ_TIMEOUT)
            .map_err(|e| format!("Failed to set serial timeout: {e}"))?;

        let port = Arc::new(Mutex::new(port));
        let stop = Arc::new(AtomicBool::new(false));

        {
            let mut sessions = self.sessions.lock().map_err(|e| e.to_string())?;
            sessions.insert(
                session_id.clone(),
                SerialSession {
                    port: port.clone(),
                    stop: stop.clone(),
                },
            );
        }

        let sessions_ref = self.sessions.clone();
        let reader_port = port;
        let reader_stop = stop;
        let app_clone = app.clone();
        let sid = session_id.clone();

        std::thread::spawn(move || {
            let mut buf = [0u8; READ_CHUNK];
            let data_event = format!("serial-data-{sid}");
            let closed_event = format!("serial-closed-{sid}");

            loop {
                if reader_stop.load(Ordering::SeqCst) {
                    break;
                }

                let result = match reader_port.lock() {
                    Ok(mut p) => p.read(&mut buf),
                    Err(_) => break,
                };

                match result {
                    Ok(0) => continue,
                    Ok(n) => {
                        let payload = buf[..n].to_vec();
                        let _ = app_clone.emit(&data_event, payload);
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::TimedOut
                                | std::io::ErrorKind::WouldBlock
                                | std::io::ErrorKind::Interrupted
                        ) =>
                    {
                        continue;
                    }
                    Err(_) => {
                        // Device unplugged or closed externally.
                        if !reader_stop.swap(true, Ordering::SeqCst) {
                            let _ = app_clone.emit(&closed_event, ());
                        }
                        break;
                    }
                }
            }

            // Drop the map entry unless `close` already removed it.
            if let Ok(mut sessions) = sessions_ref.lock() {
                if sessions
                    .get(&sid)
                    .map(|s| Arc::ptr_eq(&s.stop, &reader_stop))
                    .unwrap_or(false)
                {
                    sessions.remove(&sid);
                }
            }
        });

        Ok(())
    }

    /// Write bytes to an open serial session.
    pub fn write(&self, session_id: &str, data: &[u8]) -> Result<(), String> {
        let port = {
            let sessions = self.sessions.lock().map_err(|e| e.to_string())?;
            sessions
                .get(session_id)
                .map(|s| s.port.clone())
                .ok_or_else(|| format!("Serial session '{session_id}' not found"))?
        };

        let mut port = port.lock().map_err(|e| e.to_string())?;
        port.write_all(data)
            .map_err(|e| format!("Serial write failed: {e}"))?;
        port.flush().map_err(|e| format!("Serial flush failed: {e}"))?;
        Ok(())
    }

    /// Close a serial session and stop its reader thread.
    pub fn close(&self, session_id: &str) -> Result<(), String> {
        let session = {
            let mut sessions = self.sessions.lock().map_err(|e| e.to_string())?;
            sessions.remove(session_id)
        };
        if let Some(session) = session {
            session.stop.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    /// Close every open serial session (called on application shutdown).
    pub fn close_all(&self) {
        if let Ok(mut sessions) = self.sessions.lock() {
            for (_, session) in sessions.drain() {
                session.stop.store(true, Ordering::SeqCst);
            }
        }
    }
}

impl Default for SerialManager {
    fn default() -> Self {
        Self::new()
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
    fn test_list_ports_is_sorted_and_deduped() {
        let ports = list_available_ports();
        let mut sorted = ports.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(ports, sorted);
    }
}

