//! PTY-based session for local shell and SSH connections.
//!
//! Uses the `portable-pty` crate for cross-platform pseudo-terminal support.
//! SSH spawns the system `ssh` binary (same approach as the Swift app).

use crate::shell_folder::{folder_of_process, ShellLook};
use portable_pty::{native_pty_system, CommandBuilder, PtyPair, PtySize};
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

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
    /// The child has exited, so the terminal no longer needs emptying.
    child_gone: Arc<AtomicBool>,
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

/// Open an 80x24 terminal.
///
/// macOS fails with a made-up error (-6) when another terminal is closing at
/// the same moment, so a failure is retried briefly (gh #385).
fn open_pty() -> Result<PtyPair, String> {
    let size = PtySize {
        rows: 24,
        cols: 80,
        pixel_width: 0,
        pixel_height: 0,
    };
    let mut attempts = 0;
    loop {
        match native_pty_system().openpty(size) {
            Ok(pair) => return Ok(pair),
            Err(e) if attempts == 5 => return Err(format!("Failed to open PTY: {}", e)),
            Err(_) => {
                attempts += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
        }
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

        let pair = open_pty()?;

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
            child_gone: Arc::new(AtomicBool::new(false)),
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
        let pair = open_pty()?;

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
            child_gone: Arc::new(AtomicBool::new(false)),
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
        let child_gone = self.child_gone.clone();
        let bytes_received = self.bytes_received.clone();

        let handle = std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            // Read until the child is gone, not until `running` is cleared: a
            // process cannot finish exiting on macOS while its terminal holds
            // unread output, and close() waits for that exit (gh #385).
            while !child_gone.load(Ordering::Relaxed) {
                match std::io::Read::read(&mut reader, &mut buf) {
                    Ok(0) => {
                        // EOF — child process exited
                        log::info!("PTY EOF — child process exited");
                        running.store(false, Ordering::Relaxed);
                        break;
                    }
                    Ok(n) => {
                        // Closing: only empty the terminal, nobody wants the data.
                        if running.load(Ordering::Relaxed) {
                            bytes_received.fetch_add(n as u64, Ordering::Relaxed);
                            on_data(&buf[..n]);
                        }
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

    /// Which folder the process of a local shell is in, and which program it has
    /// given the terminal. `None` once it has exited, and where that cannot be read
    /// (always on Windows).
    pub fn look_at_shell(&self) -> Option<ShellLook> {
        let mut guard = self.child.lock().unwrap();
        let child = guard.as_mut()?;
        // Held until the folder is read: until the exit is collected, no other
        // process can get the same number.
        if !matches!(child.try_wait(), Ok(None)) {
            return None;
        }
        let pid = child.process_id()?;
        Some(ShellLook {
            folder: folder_of_process(pid)?,
            program: self.program_in_front(pid),
        })
    }

    #[cfg(unix)]
    fn program_in_front(&self, shell: u32) -> Option<i32> {
        let master = self.master.lock().unwrap();
        let front = master.as_ref().and_then(|m| m.process_group_leader())?;
        (front as u32 != shell).then_some(front)
    }

    #[cfg(not(unix))]
    fn program_in_front(&self, _shell: u32) -> Option<i32> {
        None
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

        let child = self.child.lock().unwrap().take();
        let reader = self.reader_handle.lock().unwrap().take();

        if let Some(mut child) = child {
            let _ = child.kill();
            // The child's exit needs its output taken (gh #385). The reader
            // does that; without one, hang up before waiting.
            if reader.is_none() {
                self.hang_up();
            }
            let _ = child.wait();
        }
        self.child_gone.store(true, Ordering::Relaxed);
        self.hang_up();

        // A background job can outlive the shell and keep the terminal open, so
        // the reader may be stuck in a read. Leave it: it delivers nothing more
        // and ends with the job.
        if let Some(handle) = reader {
            let deadline = Instant::now() + Duration::from_millis(500);
            while !handle.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if handle.is_finished() {
                let _ = handle.join();
            }
        }
    }

    /// Close our end of the terminal.
    fn hang_up(&self) {
        *self.writer.lock().unwrap() = None;
        *self.master.lock().unwrap() = None;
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

    #[test]
    fn test_open_shell() {
        let session = PtySession::open_shell().expect("Failed to open shell");
        assert!(session.is_running(), "Shell should be running after open");
        session.close();
    }

    /// Wait until `done`, for up to 20 s: a busy machine can take seconds to
    /// start a shell (gh #402).
    fn wait_until(mut done: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    /// Close on another thread, so a hang fails the test instead of the run.
    fn closes_in_time(session: PtySession) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            session.close();
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(10))
            .expect("close() did not return within 10 s");
    }

    // gh #385: on macOS a process cannot finish exiting while its terminal
    // holds unread output, so close() waited for it forever.
    #[test]
    fn closing_a_shell_that_is_printing_returns() {
        for _ in 0..5 {
            let session = PtySession::open_shell().expect("Failed to open shell");
            session.start_reader(|_| {});
            session.write(b"yes\n").unwrap();
            assert!(
                wait_until(|| session.bytes_received() > 0),
                "the shell printed nothing"
            );
            std::thread::sleep(Duration::from_millis(300));
            closes_in_time(session);
        }
    }

    #[test]
    fn closing_a_shell_nobody_reads_returns() {
        for _ in 0..5 {
            let session = PtySession::open_shell().expect("Failed to open shell");
            session.write(b"yes\n").unwrap();
            std::thread::sleep(Duration::from_millis(300));
            closes_in_time(session);
        }
    }

    // Jobs that outlive the shell keep the terminal open on Linux.
    fn closes_despite_background_job(command: &str) {
        let session = PtySession::open_shell().expect("Failed to open shell");
        session.start_reader(|_| {});
        session.write(command.as_bytes()).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        closes_in_time(session);
    }

    #[test]
    fn a_printing_background_job_does_not_block_close() {
        closes_despite_background_job(
            "sh -c 'trap \"\" HUP; i=0; while [ $i -lt 15 ]; do echo x; sleep 1; i=$((i+1)); done' &\n",
        );
    }

    #[test]
    fn a_silent_background_job_does_not_block_close() {
        closes_despite_background_job("sh -c 'trap \"\" HUP; sleep 15' &\n");
    }

    #[test]
    fn no_output_is_delivered_after_close() {
        let session = PtySession::open_shell().expect("Failed to open shell");
        let closed = Arc::new(AtomicBool::new(false));
        let late = Arc::new(AtomicBool::new(false));
        let (c, l) = (closed.clone(), late.clone());
        session.start_reader(move |_| {
            if c.load(Ordering::SeqCst) {
                l.store(true, Ordering::SeqCst);
            }
        });
        session.write(b"yes\n").unwrap();
        std::thread::sleep(Duration::from_millis(300));
        closes_in_time(session);
        closed.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(200));
        assert!(!late.load(Ordering::SeqCst), "output arrived after close()");
    }

    #[test]
    fn test_shell_write_read() {
        let session = PtySession::open_shell().expect("Failed to open shell");

        let received = Arc::new(Mutex::new(Vec::new()));
        let received_clone = received.clone();
        session.start_reader(move |data| {
            received_clone.lock().unwrap().extend_from_slice(data);
        });

        // Type only once the shell has printed its prompt. Before that, the
        // terminal itself would echo the text back.
        assert!(
            wait_until(|| session.bytes_received() > 0),
            "the shell printed nothing"
        );
        session.write(b"echo hello_pty_test\n").unwrap();

        // Look at a copy, so the lock is never held across close(): close()
        // waits for the reader thread, whose callback also locks `received`.
        let output = || String::from_utf8_lossy(&received.lock().unwrap()).into_owned();
        assert!(
            wait_until(|| output().contains("hello_pty_test")),
            "Expected 'hello_pty_test' in output, got: {}",
            output()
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

        session.write(b"echo test\n").unwrap();

        assert!(
            session.bytes_sent() >= 10,
            "Should have sent at least 10 bytes"
        );
        assert!(
            wait_until(|| session.bytes_received() > 0),
            "Should have received some output"
        );

        session.close();
    }
}
