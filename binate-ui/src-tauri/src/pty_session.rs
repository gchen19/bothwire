//! PTY-based session for local shell and SSH connections.
//!
//! Uses the `portable-pty` crate for cross-platform pseudo-terminal support.
//! SSH spawns the system `ssh` binary (same approach as the Swift app).

use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// Writes to a PTY session's stdin without borrowing the session. Taken under
/// whatever lock guards the session and used after it is released.
pub struct PtyWriter {
    writer: Arc<Mutex<Option<Box<dyn Write + Send>>>>,
    bytes_sent: Arc<AtomicU64>,
}

impl PtyWriter {
    /// One write to the PTY, then a flush. `Ok` carries how many bytes the
    /// PTY took, which can be fewer than `data.len()`.
    pub fn write(&self, data: &[u8]) -> Result<usize, String> {
        let mut guard = self.writer.lock().unwrap();
        let writer = guard.as_mut().ok_or("PTY writer not available")?;
        let n = writer
            .write(data)
            .map_err(|e| format!("PTY write error: {}", e))?;
        writer
            .flush()
            .map_err(|e| format!("PTY flush error: {}", e))?;
        self.bytes_sent.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// A PTY-based session that can run a local shell or SSH process.
pub struct PtySession {
    writer: Arc<Mutex<Option<Box<dyn Write + Send>>>>,
    reader_handle: Mutex<Option<JoinHandle<()>>>,
    running: Arc<AtomicBool>,
    bytes_sent: Arc<AtomicU64>,
    bytes_received: Arc<AtomicU64>,
    child: Mutex<Option<Box<dyn portable_pty::Child + Send>>>,
    master: Mutex<Option<Box<dyn portable_pty::MasterPty + Send>>>,
}

impl std::fmt::Debug for PtySession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PtySession")
            .field("running", &self.running.load(Ordering::Relaxed))
            .field("bytes_sent", &self.bytes_sent.load(Ordering::Relaxed))
            .field(
                "bytes_received",
                &self.bytes_received.load(Ordering::Relaxed),
            )
            .finish()
    }
}

impl PtySession {
    /// Open a local shell session using the user's default shell
    /// ($SHELL, else `/bin/bash` on Unix / `%COMSPEC%` (cmd.exe) on Windows).
    pub fn open_shell() -> Result<Self, String> {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| {
            if cfg!(windows) {
                std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string())
            } else {
                "/bin/bash".to_string()
            }
        });

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("Failed to open PTY: {}", e))?;

        let mut cmd = CommandBuilder::new(&shell);
        // Set TERM for proper terminal emulation
        cmd.env("TERM", "xterm-256color");

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("Failed to spawn shell '{}': {}", shell, e))?;

        let writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("Failed to get PTY writer: {}", e))?;

        Ok(Self {
            writer: Arc::new(Mutex::new(Some(writer))),
            reader_handle: Mutex::new(None),
            running: Arc::new(AtomicBool::new(true)),
            bytes_sent: Arc::new(AtomicU64::new(0)),
            bytes_received: Arc::new(AtomicU64::new(0)),
            child: Mutex::new(Some(child)),
            master: Mutex::new(Some(pair.master)),
        })
    }

    /// Open an SSH session by spawning the system `ssh` binary in a PTY.
    pub fn open_ssh(
        host: &str,
        port: u16,
        username: &str,
        identity_file: Option<&str>,
    ) -> Result<Self, String> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("Failed to open PTY: {}", e))?;

        let mut cmd = CommandBuilder::new("ssh");
        cmd.env("TERM", "xterm-256color");

        // Add identity file if provided
        if let Some(key) = identity_file {
            if !key.is_empty() {
                cmd.arg("-i");
                cmd.arg(key);
            }
        }

        // Port
        cmd.arg("-p");
        cmd.arg(port.to_string());

        // Disable strict host key checking for convenience (user can override via ~/.ssh/config)
        cmd.arg("-o");
        cmd.arg("StrictHostKeyChecking=accept-new");

        // user@host
        cmd.arg(format!("{}@{}", username, host));

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("Failed to spawn ssh: {}", e))?;

        let writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("Failed to get PTY writer: {}", e))?;

        Ok(Self {
            writer: Arc::new(Mutex::new(Some(writer))),
            reader_handle: Mutex::new(None),
            running: Arc::new(AtomicBool::new(true)),
            bytes_sent: Arc::new(AtomicU64::new(0)),
            bytes_received: Arc::new(AtomicU64::new(0)),
            child: Mutex::new(Some(child)),
            master: Mutex::new(Some(pair.master)),
        })
    }

    /// Start a background thread that reads PTY output and calls `on_data`.
    pub fn start_reader<F>(&self, on_data: F)
    where
        F: Fn(&[u8]) + Send + 'static,
    {
        let reader = {
            let guard = self.master.lock().unwrap();
            guard.as_ref().and_then(|m| m.try_clone_reader().ok())
        };

        let Some(mut reader) = reader else {
            log::error!("Cannot start PTY reader: master not available");
            return;
        };

        let running = self.running.clone();
        let bytes_received = self.bytes_received.clone();

        let handle = std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while running.load(Ordering::Relaxed) {
                match std::io::Read::read(&mut reader, &mut buf) {
                    Ok(0) => {
                        // EOF — child process exited
                        log::info!("PTY EOF — child process exited");
                        running.store(false, Ordering::Relaxed);
                        break;
                    }
                    Ok(n) => {
                        bytes_received.fetch_add(n as u64, Ordering::Relaxed);
                        on_data(&buf[..n]);
                    }
                    Err(e) => {
                        if running.load(Ordering::Relaxed) {
                            log::error!("PTY read error: {}", e);
                        }
                        break;
                    }
                }
            }
        });

        *self.reader_handle.lock().unwrap() = Some(handle);
    }

    /// Write data to the PTY stdin.
    pub fn write(&self, data: &[u8]) -> Result<usize, String> {
        self.writer().write(data)
    }

    /// A handle for writing after the lock that guards this session has been
    /// released, like [`SerialSession::writer`](crate::serial::SerialSession::writer).
    pub fn writer(&self) -> PtyWriter {
        PtyWriter {
            writer: self.writer.clone(),
            bytes_sent: self.bytes_sent.clone(),
        }
    }

    /// Resize the PTY (sends SIGWINCH to the child process).
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        let guard = self.master.lock().unwrap();
        if let Some(ref master) = *guard {
            master
                .resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .map_err(|e| format!("PTY resize error: {}", e))?;
        }
        Ok(())
    }

    /// Check if the child process is still running.
    pub fn is_running(&self) -> bool {
        if !self.running.load(Ordering::Relaxed) {
            return false;
        }

        // Try to poll the child process
        let mut guard = self.child.lock().unwrap();
        if let Some(ref mut child) = *guard {
            match child.try_wait() {
                Ok(Some(_status)) => {
                    // Child exited
                    self.running.store(false, Ordering::Relaxed);
                    false
                }
                Ok(None) => true, // Still running
                Err(_) => {
                    self.running.store(false, Ordering::Relaxed);
                    false
                }
            }
        } else {
            false
        }
    }

    /// Get byte counters.
    pub fn bytes_sent(&self) -> u64 {
        self.bytes_sent.load(Ordering::Relaxed)
    }

    pub fn bytes_received(&self) -> u64 {
        self.bytes_received.load(Ordering::Relaxed)
    }

    /// Close the PTY session — kill the child process and clean up.
    pub fn close(&self) {
        self.running.store(false, Ordering::Relaxed);

        // Kill child process
        {
            let mut guard = self.child.lock().unwrap();
            if let Some(ref mut child) = *guard {
                let _ = child.kill();
                let _ = child.wait();
            }
            *guard = None;
        }

        // Drop writer to unblock reader
        {
            let mut guard = self.writer.lock().unwrap();
            *guard = None;
        }

        // Drop master to close PTY
        {
            let mut guard = self.master.lock().unwrap();
            *guard = None;
        }

        // Wait for reader thread
        if let Some(handle) = self.reader_handle.lock().unwrap().take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn test_open_shell() {
        let session = PtySession::open_shell().expect("Failed to open shell");
        assert!(session.is_running(), "Shell should be running after open");
        session.close();
    }

    #[test]
    fn test_shell_write_read() {
        let session = PtySession::open_shell().expect("Failed to open shell");

        let received = Arc::new(Mutex::new(Vec::new()));
        let received_clone = received.clone();
        session.start_reader(move |data| {
            received_clone.lock().unwrap().extend_from_slice(data);
        });

        // Wait for shell prompt to appear
        std::thread::sleep(Duration::from_millis(500));

        // Write a command
        session.write(b"echo hello_pty_test\n").unwrap();

        // Wait for output
        std::thread::sleep(Duration::from_millis(1000));

        // Copy the buffer into an owned String and drop the lock *before*
        // close(): close() joins the reader thread, whose on_data callback
        // also locks `received`. Holding this lock across close() deadlocks if
        // a late output chunk arrives while the reader is mid-callback — which
        // happens under load when the shell's echo lands after the sleep above.
        let output = {
            let rx = received.lock().unwrap();
            String::from_utf8_lossy(&rx).into_owned()
        };
        assert!(
            output.contains("hello_pty_test"),
            "Expected 'hello_pty_test' in output, got: {}",
            output
        );

        session.close();
    }

    #[test]
    fn test_shell_close() {
        let session = PtySession::open_shell().expect("Failed to open shell");
        assert!(session.is_running());

        session.close();

        // After close, is_running should return false
        assert!(
            !session.is_running(),
            "Shell should not be running after close"
        );
    }

    #[test]
    fn test_shell_resize() {
        let session = PtySession::open_shell().expect("Failed to open shell");

        // Resize should not crash
        session.resize(120, 40).expect("resize should succeed");
        session.resize(80, 24).expect("resize should succeed");

        session.close();
    }

    #[test]
    fn test_ssh_nonexistent_host() {
        // SSH to a nonexistent host should still spawn (ssh handles connection errors)
        // but the process should start — it will fail with connection refused/timeout
        let result = PtySession::open_ssh("192.0.2.1", 22, "nobody", None);
        // open_ssh spawns the ssh binary; it may succeed at spawning even if connection fails later
        match result {
            Ok(session) => {
                // The ssh process was spawned; it will fail to connect but the PTY is valid
                session.close();
            }
            Err(e) => {
                // If ssh binary is not found, that's acceptable in test environments
                assert!(
                    e.contains("spawn") || e.contains("ssh") || e.contains("PTY"),
                    "Unexpected error: {}",
                    e
                );
            }
        }
    }

    #[test]
    fn test_byte_counters() {
        let session = PtySession::open_shell().expect("Failed to open shell");

        session.start_reader(|_data| {});

        // Wait for shell to start
        std::thread::sleep(Duration::from_millis(300));

        session.write(b"echo test\n").unwrap();
        std::thread::sleep(Duration::from_millis(500));

        assert!(
            session.bytes_sent() >= 10,
            "Should have sent at least 10 bytes"
        );
        assert!(
            session.bytes_received() > 0,
            "Should have received some output"
        );

        session.close();
    }
}
