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

#[cfg(test)]
mod tests {
    use super::*;

    /// A UUID-named socket address plus its id, unique per call so parallel
    /// tests (and parallel test *binaries*) never collide on `/tmp`.
    fn unique_session_id() -> String {
        uuid::Uuid::new_v4().to_string()
    }

    #[test]
    fn test_socket_path_shapes() {
        let app = app_socket_path();
        let session = session_socket_path("abc");
        assert_eq!(app, socket_path("app"));
        assert_eq!(session, socket_path("abc"));
        assert!(app.contains("binate-app"), "got: {}", app);
        assert!(session.contains("binate-abc"), "got: {}", session);
        #[cfg(not(windows))]
        {
            assert_eq!(app, "/tmp/binate-app.sock");
            assert_eq!(session, "/tmp/binate-abc.sock");
        }
        #[cfg(windows)]
        {
            assert_eq!(app, r"\\.\pipe\binate-app");
            assert_eq!(session, r"\\.\pipe\binate-abc");
        }
    }

    /// The UUID filter is what keeps the CLI's auto-discovery and the MCP's
    /// probing off leftover non-session sockets (gh #172).
    #[test]
    fn test_looks_like_session_id_accepts_only_uuids() {
        assert!(looks_like_session_id(
            "f5005046-1234-5678-9abc-def012345678"
        ));
        // Uppercase and braces are both valid UUID spellings.
        assert!(looks_like_session_id(
            "F5005046-1234-5678-9ABC-DEF012345678"
        ));
        assert!(looks_like_session_id(&uuid::Uuid::new_v4().to_string()));
        // Everything that is *not* a session id.
        assert!(!looks_like_session_id("app"));
        assert!(!looks_like_session_id("mcp-fake-123-4"));
        assert!(!looks_like_session_id("pair-4242-0"));
        assert!(!looks_like_session_id("test-lifecycle-99"));
        assert!(!looks_like_session_id(""));
        // A near-miss: right shape, one character short.
        assert!(!looks_like_session_id(
            "f5005046-1234-5678-9abc-def01234567"
        ));
    }

    /// Both errno cases mean "nothing is serving this address" to a client;
    /// everything else must stay a real error (gh #164, gh #172).
    #[test]
    fn test_error_means_not_running_covers_missing_and_stale() {
        use std::io::ErrorKind;
        assert!(error_means_not_running(ErrorKind::NotFound));
        assert!(error_means_not_running(ErrorKind::ConnectionRefused));
        assert!(!error_means_not_running(ErrorKind::PermissionDenied));
        assert!(!error_means_not_running(ErrorKind::TimedOut));
        assert!(!error_means_not_running(ErrorKind::WouldBlock));
        assert!(!error_means_not_running(ErrorKind::BrokenPipe));
    }

    /// A live listener classifies its own connect error correctly: connecting
    /// to a bound address succeeds, and to an unbound one yields an errno that
    /// [`error_means_not_running`] recognises.
    #[test]
    fn test_error_means_not_running_matches_a_real_connect() {
        let id = unique_session_id();
        let addr = session_socket_path(&id);
        let listener = LocalListener::bind(&addr).unwrap();
        assert!(LocalStream::connect(&addr).is_ok(), "bound address");
        drop(listener);

        let missing = session_socket_path(&unique_session_id());
        let err = match LocalStream::connect(&missing) {
            Err(e) => e,
            Ok(_) => panic!("connect to an unbound address must fail"),
        };
        assert!(
            error_means_not_running(err.kind()),
            "connect to an unbound address: {:?}",
            err.kind()
        );
        let _ = std::fs::remove_file(&addr);
    }

    /// Poll `cond` for up to two seconds. Windows' `\\.\pipe\` namespace is
    /// documented (here and in `binate_mcp.rs`) as enumerating unreliably — a
    /// just-created pipe can be missed — so presence checks are retried rather
    /// than sampled once. On Unix the first poll always wins.
    fn eventually(mut cond: impl FnMut() -> bool) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            if cond() {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn test_socket_available_tracks_the_listener() {
        let addr = session_socket_path(&unique_session_id());
        assert!(!socket_available(&addr), "nothing bound yet");
        let listener = LocalListener::bind(&addr).unwrap();
        assert!(
            eventually(|| socket_available(&addr)),
            "a bound address must report available"
        );
        drop(listener);
        #[cfg(not(windows))]
        let _ = std::fs::remove_file(&addr);
        assert!(
            eventually(|| !socket_available(&addr)),
            "an unbound address must stop reporting available"
        );
    }

    /// `list_session_ids` must return exactly the UUID-named sockets: the app
    /// socket and any non-UUID leftover under the `binate-` prefix are not
    /// sessions and must never be latched onto.
    #[test]
    fn test_list_session_ids_returns_only_uuid_sockets() {
        let session_id = unique_session_id();
        let session_addr = session_socket_path(&session_id);
        let decoy_name = format!("not-a-session-{}", std::process::id());
        let decoy_addr = socket_path(&decoy_name);

        let session_listener = LocalListener::bind(&session_addr).unwrap();
        let decoy_listener = LocalListener::bind(&decoy_addr).unwrap();

        assert!(
            eventually(|| list_session_ids().contains(&session_id)),
            "UUID socket missing from {:?}",
            list_session_ids()
        );
        // The filtering half — asserted on the same listing that found it.
        let ids = list_session_ids();
        assert!(
            !ids.contains(&decoy_name),
            "non-UUID socket listed: {:?}",
            ids
        );
        assert!(!ids.iter().any(|id| id == "app"), "app socket listed");
        assert!(
            ids.iter().all(|id| looks_like_session_id(id)),
            "non-session id listed: {:?}",
            ids
        );

        drop(session_listener);
        drop(decoy_listener);
        #[cfg(not(windows))]
        {
            let _ = std::fs::remove_file(&session_addr);
            let _ = std::fs::remove_file(&decoy_addr);
        }
    }

    /// A dropped listener leaves the socket *file* behind on Unix, and the id
    /// keeps showing up in the scan — which is exactly why callers probe and
    /// reap rather than trusting the listing.
    #[cfg(not(windows))]
    #[test]
    fn test_list_session_ids_still_lists_a_stale_socket_file() {
        let id = unique_session_id();
        let addr = session_socket_path(&id);
        let listener = LocalListener::bind(&addr).unwrap();
        drop(listener);
        assert!(std::path::Path::new(&addr).exists());

        assert!(list_session_ids().contains(&id));
        std::fs::remove_file(&addr).unwrap();
        assert!(!list_session_ids().contains(&id));
    }

    #[test]
    fn test_stream_pair_round_trips() {
        use std::io::{Read, Write};
        let (mut a, mut b) = LocalStream::pair().unwrap();
        a.write_all(b"ping\n").unwrap();
        a.flush().unwrap();
        let mut buf = [0u8; 5];
        b.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ping\n");
    }
}
