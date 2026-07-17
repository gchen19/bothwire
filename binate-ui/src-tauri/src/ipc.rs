//! Cross-platform local IPC.
//!
//! Unix: filesystem-backed Unix domain sockets (`/tmp/binate-*.sock`) — exactly
//! as before, so macOS/Linux behaviour is unchanged. Windows: named pipes
//! (`\\.\pipe\binate-*`) via the `interprocess` crate.
//!
//! Callers treat a socket purely as a string *address* and use the wrapper
//! types below instead of `std::os::unix::net` directly. The reader/writer
//! split (previously `UnixStream::try_clone()` + `Arc<Mutex<UnixStream>>`) is
//! expressed via [`LocalStream::into_split`], which maps to `try_clone` on Unix
//! and to a named-pipe half-split on Windows.

use std::io;
use std::time::Duration;

// ── Address helpers ───────────────────────────────────────────────────────────

/// Resolve a logical socket name to its platform address string.
///
/// * Unix:    `/tmp/binate-{name}.sock`
/// * Windows: `\\.\pipe\binate-{name}`
pub fn socket_path(name: &str) -> String {
    #[cfg(windows)]
    {
        format!(r"\\.\pipe\binate-{}", name)
    }
    #[cfg(not(windows))]
    {
        format!("/tmp/binate-{}.sock", name)
    }
}

/// Address of the app-level control socket.
pub fn app_socket_path() -> String {
    socket_path("app")
}

/// Address of a per-session script/CLI socket.
pub fn session_socket_path(id: &str) -> String {
    socket_path(id)
}

/// True if `id` is a Binate session id (a UUID). Session sockets are
/// `/tmp/binate-<uuid>.sock`; anything else under the `binate-` prefix (test
/// fixtures like `pair-<pid>-<n>`, unrelated files) is not a session and must
/// not be treated as one. Shared by the CLI's auto-discovery and the MCP's
/// session probing so a leftover non-UUID socket can never be latched onto
/// (gh #172).
pub fn looks_like_session_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

/// Both `NotFound` (no socket file / pipe) and `ConnectionRefused` (a socket
/// file lingers but nothing is listening — the server crashed or quit) mean the
/// same thing to a client: nothing is serving this address. Shared by the CLI
/// and MCP so a lingering socket maps to a friendly "not running" instead of a
/// raw errno (gh #164, gh #172).
pub fn error_means_not_running(kind: std::io::ErrorKind) -> bool {
    matches!(
        kind,
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
    )
}

/// True if a server appears to be listening at `addr`.
pub fn socket_available(addr: &str) -> bool {
    #[cfg(not(windows))]
    {
        std::path::Path::new(addr).exists()
    }
    #[cfg(windows)]
    {
        // Named pipes don't answer `Path::exists`; enumerate the pipe namespace.
        let name = addr.rsplit('\\').next().unwrap_or(addr);
        match std::fs::read_dir(r"\\.\pipe\") {
            Ok(rd) => rd
                .flatten()
                .any(|e| e.file_name().to_string_lossy() == name),
            // If enumeration fails, fall back to a probe connect.
            Err(_) => LocalStream::connect(addr).is_ok(),
        }
    }
}

/// Enumerate active per-session socket ids (excludes the app socket and any
/// non-UUID sockets under the `binate-` prefix — see [`looks_like_session_id`]).
/// Used by the CLI's headless-discovery fallback and the MCP's probing.
pub fn list_session_ids() -> Vec<String> {
    #[cfg(not(windows))]
    let (dir, suffix) = ("/tmp", ".sock");
    #[cfg(windows)]
    let (dir, suffix) = (r"\\.\pipe\", "");

    let mut ids = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(rest) = name.strip_prefix("binate-") else {
                continue;
            };
            let id = if suffix.is_empty() {
                rest
            } else {
                match rest.strip_suffix(suffix) {
                    Some(id) => id,
                    None => continue,
                }
            };
            if !id.is_empty() && id != "app" && looks_like_session_id(id) {
                ids.push(id.to_string());
            }
        }
    }
    ids
}

// ── Unix backend ──────────────────────────────────────────────────────────────

#[cfg(not(windows))]
mod backend {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};

    /// Listening local socket.
    pub struct LocalListener {
        inner: UnixListener,
    }

    impl LocalListener {
        /// Bind, clearing any stale socket file first.
        pub fn bind(addr: &str) -> io::Result<Self> {
            let _ = std::fs::remove_file(addr);
            Ok(Self {
                inner: UnixListener::bind(addr)?,
            })
        }

        pub fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
            self.inner.set_nonblocking(nonblocking)
        }

        /// Accept a client. Returns `WouldBlock` when non-blocking and idle.
        pub fn accept(&self) -> io::Result<LocalStream> {
            let (stream, _) = self.inner.accept()?;
            Ok(LocalStream { inner: stream })
        }
    }

    /// Connected local socket stream (full duplex).
    pub struct LocalStream {
        inner: UnixStream,
    }

    impl LocalStream {
        pub fn connect(addr: &str) -> io::Result<Self> {
            Ok(Self {
                inner: UnixStream::connect(addr)?,
            })
        }

        /// A connected, full-duplex stream pair (used by tests).
        pub fn pair() -> io::Result<(LocalStream, LocalStream)> {
            let (a, b) = UnixStream::pair()?;
            Ok((LocalStream { inner: a }, LocalStream { inner: b }))
        }

        pub fn set_read_timeout(&self, dur: Option<Duration>) -> io::Result<()> {
            self.inner.set_read_timeout(dur)
        }

        pub fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
            self.inner.set_nonblocking(nonblocking)
        }

        /// Split into independent reader / writer halves.
        pub fn into_split(self) -> io::Result<(LocalReader, LocalWriter)> {
            let reader = self.inner.try_clone()?;
            Ok((
                LocalReader { inner: reader },
                LocalWriter { inner: self.inner },
            ))
        }
    }

    impl Read for LocalStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.inner.read(buf)
        }
    }

    impl Write for LocalStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.inner.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.inner.flush()
        }
    }

    /// Read half of a split stream.
    pub struct LocalReader {
        inner: UnixStream,
    }
    impl Read for LocalReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.inner.read(buf)
        }
    }

    /// Write half of a split stream.
    pub struct LocalWriter {
        inner: UnixStream,
    }
    impl LocalWriter {
        /// Close the connection (both directions), unblocking a peer's read.
        pub fn shutdown(&self) -> io::Result<()> {
            self.inner.shutdown(std::net::Shutdown::Both)
        }
    }
    impl Write for LocalWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.inner.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.inner.flush()
        }
    }
}

// ── Windows backend ───────────────────────────────────────────────────────────

#[cfg(windows)]
mod backend {
    use super::*;
    use interprocess::local_socket::{
        prelude::*, GenericFilePath, ListenerNonblockingMode, ListenerOptions, RecvHalf, SendHalf,
        Stream,
    };
    use std::io::{Read, Write};

    type Listener = interprocess::local_socket::Listener;

    fn name(addr: &str) -> io::Result<interprocess::local_socket::Name<'_>> {
        addr.to_fs_name::<GenericFilePath>()
    }

    pub struct LocalListener {
        inner: Listener,
    }

    impl LocalListener {
        pub fn bind(addr: &str) -> io::Result<Self> {
            let inner = ListenerOptions::new().name(name(addr)?).create_sync()?;
            Ok(Self { inner })
        }

        pub fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
            let mode = if nonblocking {
                ListenerNonblockingMode::Accept
            } else {
                ListenerNonblockingMode::Neither
            };
            self.inner.set_nonblocking(mode)
        }

        pub fn accept(&self) -> io::Result<LocalStream> {
            let stream = self.inner.accept()?;
            Ok(LocalStream { inner: stream })
        }
    }

    pub struct LocalStream {
        inner: Stream,
    }

    impl LocalStream {
        pub fn connect(addr: &str) -> io::Result<Self> {
            Ok(Self {
                inner: Stream::connect(name(addr)?)?,
            })
        }

        /// A connected, full-duplex stream pair (used by tests). Built from a
        /// uniquely-named transient pipe — bind, connect on a helper thread,
        /// accept here.
        pub fn pair() -> io::Result<(LocalStream, LocalStream)> {
            use std::sync::atomic::{AtomicU64, Ordering};
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let addr = super::socket_path(&format!("pair-{}-{}", std::process::id(), n));
            let listener = LocalListener::bind(&addr)?;
            let addr2 = addr.clone();
            let handle = std::thread::spawn(move || LocalStream::connect(&addr2));
            let server = listener.accept()?;
            let client = handle
                .join()
                .map_err(|_| io::Error::other("pair connect thread panicked"))??;
            Ok((client, server))
        }

        /// Named pipes have no per-read timeout (interprocess returns
        /// `Unsupported`). Blocking-read consumers must instead poll the stop
        /// flag by disconnecting the peer; raw-read consumers can use
        /// [`Self::set_nonblocking`] + polling. No-op so callers stay portable.
        pub fn set_read_timeout(&self, _dur: Option<Duration>) -> io::Result<()> {
            Ok(())
        }

        pub fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
            self.inner.set_nonblocking(nonblocking)
        }

        pub fn into_split(self) -> io::Result<(LocalReader, LocalWriter)> {
            let (recv, send) = self.inner.split();
            Ok((LocalReader { inner: recv }, LocalWriter { inner: send }))
        }
    }

    impl Read for LocalStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.inner.read(buf)
        }
    }

    impl Write for LocalStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.inner.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.inner.flush()
        }
    }

    pub struct LocalReader {
        inner: RecvHalf,
    }
    impl Read for LocalReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.inner.read(buf)
        }
    }

    pub struct LocalWriter {
        inner: SendHalf,
    }
    impl LocalWriter {
        /// Named-pipe halves close on drop; there is no separate half-shutdown,
        /// so this is a no-op. The reader thread also observes its `running`
        /// flag and EOF when the peer goes away.
        pub fn shutdown(&self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Write for LocalWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.inner.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.inner.flush()
        }
    }
}

pub use backend::{LocalListener, LocalReader, LocalStream, LocalWriter};
