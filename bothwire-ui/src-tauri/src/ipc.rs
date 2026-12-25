//! Cross-platform local IPC.
//!
//! Unix: filesystem-backed Unix domain sockets (`/tmp/bothwire-*.sock`) — exactly
//! as before, so macOS/Linux behaviour is unchanged. Windows: named pipes
//! (`\\.\pipe\bothwire-*`) via the `interprocess` crate.
//!
//! Callers treat a socket purely as a string *address* and use the wrapper
//! types below instead of `std::os::unix::net` directly. The reader/writer
//! split (previously `UnixStream::try_clone()` + `Arc<Mutex<UnixStream>>`) is
//! expressed via [`LocalStream::into_split`], which maps to `try_clone` on Unix
//! and to a named-pipe half-split on Windows.

use std::io;
use std::time::Duration;

// ── Address helpers ───────────────────────────────────────────────────────────

/// Directory holding the Unix socket files. `/tmp` unless overridden.
///
/// `BOTHWIRE_SOCKET_DIR` exists **for test isolation** (gh #262) and is never set
/// in production, so the default path is byte-identical to what shipped before.
///
/// The problem it solves: socket addresses are a machine-global namespace, so a
/// Bothwire under test discovers gh #186 external sessions belonging to every
/// other Bothwire on the host — another agent's e2e run, a developer's app, a
/// stray `bothwire direct`. `scripts/e2e.sh` already isolates the WebDriver port
/// and the XDG config/data dirs per run; this closes the same hole for sockets.
///
/// Read fresh rather than cached in a `OnceLock`: it is consulted once per
/// socket operation (never in a hot loop), and caching would freeze whatever
/// value happened to be set when the first socket was touched — which is
/// exactly wrong for a knob that exists so a test process can control it.
///
/// **Keep the path short.** `sun_path` is ~108 bytes, and a session address is
/// `{dir}/bothwire-{uuid}.sock` — 52 characters of that budget before the
/// directory. A deep temp dir will fail to bind, not fall back.
#[cfg(not(windows))]
pub(crate) fn socket_dir() -> String {
    std::env::var("BOTHWIRE_SOCKET_DIR").unwrap_or_else(|_| "/tmp".to_string())
}

/// Build a Unix socket address from an explicit directory. Split out from
/// [`socket_path`] so the naming contract can be unit-tested without touching
/// process-global environment state (which would race other tests).
#[cfg(not(windows))]
fn socket_path_in(dir: &str, name: &str) -> String {
    format!("{}/bothwire-{}.sock", dir.trim_end_matches('/'), name)
}

/// Resolve a logical socket name to its platform address string.
///
/// * Unix:    `{socket_dir()}/bothwire-{name}.sock` (`/tmp` by default)
/// * Windows: `\\.\pipe\bothwire-{name}`
pub fn socket_path(name: &str) -> String {
    #[cfg(windows)]
    {
        // Named pipes have no containing directory, so BOTHWIRE_SOCKET_DIR is a
        // deliberate no-op here rather than a half-applied prefix. The visual
        // suite that motivated gh #262 is Linux-only (visual.e2e.ts skips on
        // win32), and the Windows specs do no baseline comparison — so the
        // isolation buys nothing there today. If Windows ever needs it, it wants
        // a pipe-name prefix plus matching strip logic in
        // `enumerate_session_ids`, not this variable.
        format!(r"\\.\pipe\bothwire-{}", name)
    }
    #[cfg(not(windows))]
    {
        socket_path_in(&socket_dir(), name)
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

/// True if `id` is a Bothwire session id (a UUID). Session sockets are
/// `/tmp/bothwire-<uuid>.sock`; anything else under the `bothwire-` prefix (test
/// fixtures like `pair-<pid>-<n>`, unrelated files) is not a session and must
/// not be treated as one. Shared by the CLI's auto-discovery and the MCP's
/// session probing so a leftover non-UUID socket can never be latched onto
/// (gh #172).
pub fn looks_like_session_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

/// Recover the session id from a socket address, if it is one.
///
/// `/tmp/bothwire-<uuid>.sock` → `Some(uuid)`; the app socket, a test fixture, or
/// anything else → `None`. Callers use this to tell "I am talking to a session"
/// from "I am talking to something else" by address alone — the CLI needs that
/// to decide whether to introduce itself with `client_hello` (gh #221), and
/// deciding by "not the app socket" was wrong: every fixture socket in the test
/// suite is also not the app socket.
pub fn session_id_from_socket_path(addr: &str) -> Option<String> {
    // Mirrors `socket_path` — keep the two in step. Raw strings on purpose:
    // in a normal string `\b` is a backspace byte, so the Windows prefix
    // would silently match nothing.
    #[cfg(not(windows))]
    let (prefix, suffix) = ("/tmp/bothwire-", ".sock");
    #[cfg(windows)]
    let (prefix, suffix) = (r"\\.\pipe\bothwire-", "");

    let rest = addr.strip_prefix(prefix)?;
    let id = if suffix.is_empty() {
        rest
    } else {
        rest.strip_suffix(suffix)?
    };
    looks_like_session_id(id).then(|| id.to_string())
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
        // Named pipes don't answer `Path::exists`; enumerate the pipe
        // namespace. A hit is conclusive, but a *miss* is not — see
        // `ENUM_PASSES`: one listing can omit a live pipe. So a miss (or a
        // failed listing) falls through to a probe connect, which is
        // authoritative. Without that, a live app or a just-started headless
        // session reads as "not running" (gh #208).
        let name = addr.rsplit('\\').next().unwrap_or(addr);
        let listed = std::fs::read_dir(r"\\.\pipe\").is_ok_and(|rd| {
            rd.flatten()
                .any(|e| e.file_name().to_string_lossy() == name)
        });
        if listed {
            return true;
        }
        match LocalStream::connect(addr) {
            Ok(_) => true,
            // A busy single-client pipe refuses the *connect*, not the
            // existence question — only "nothing is there" means unavailable.
            Err(e) => !error_means_not_running(e.kind()),
        }
    }
}

/// Number of enumeration passes [`list_session_ids`] unions together on
/// Windows, and the gap between them. Unix has no such problem — one
/// `read_dir("/tmp")` is authoritative — so these don't exist there and it pays
/// nothing.
///
/// On Windows the `\\.\pipe\` namespace **does not enumerate reliably**: a
/// single listing can silently omit a pipe that exists for its whole duration.
/// The listing is not atomic — `FindNextFile` resumes NPFS's directory query by
/// index across several buffer fills, so entries can be skipped when other
/// processes create and destroy pipes mid-listing. This is the enumerate-side
/// half of the hazard already documented on `bothwire_mcp::connect_socket` for
/// the connect side (gh #208).
///
/// Measured on a Windows 11 machine with the `diag_*` tests below — bind a pipe, then
/// immediately list for it:
///
/// | namespace | 1 pass | 2 passes | 3 passes | 3 passes, 2 ms apart |
/// |---|---|---|---|---|
/// | quiet | 0 % | — | — | — |
/// | 3 threads churning | 8.5 % | 0.50 % | 0.25 % | **0 %** |
///
/// So misses are near-independent per listing, and spacing the passes out beats
/// simply adding more of them — three passes 2 ms apart cost ~4 ms and drove
/// 400 trials of the pathological case to zero.
#[cfg(windows)]
const ENUM_PASSES: usize = 3;
#[cfg(windows)]
const ENUM_PASS_GAP: Duration = Duration::from_millis(2);

/// Enumerate active per-session socket ids (excludes the app socket and any
/// non-UUID sockets under the `bothwire-` prefix — see [`looks_like_session_id`]).
/// Used by the CLI's headless-discovery fallback and the MCP's probing.
///
/// On Windows this unions `ENUM_PASSES` listings of the pipe namespace, because
/// one listing can miss a live pipe. Callers therefore get "every id seen in any
/// recent pass" — a session that goes away mid-call may linger for one call,
/// which is harmless: every consumer probes the socket before believing it
/// (`discover_sessions`, the CLI's auto-discovery), so a stale id reads as dead
/// rather than being trusted. A *missed* id has no such backstop, which is why
/// the bias is deliberately toward over-reporting.
pub fn list_session_ids() -> Vec<String> {
    #[cfg(not(windows))]
    {
        enumerate_session_ids()
    }
    #[cfg(windows)]
    {
        let mut ids = enumerate_session_ids();
        for _ in 1..ENUM_PASSES {
            std::thread::sleep(ENUM_PASS_GAP);
            for id in enumerate_session_ids() {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        ids
    }
}

/// One listing of the socket/pipe namespace. See [`list_session_ids`] for why
/// Windows callers must not rely on a single pass.
fn enumerate_session_ids() -> Vec<String> {
    // Must be the same directory socket_path() writes into, or discovery would
    // scan one place while sessions bind in another (gh #262).
    #[cfg(not(windows))]
    let (dir, suffix) = (socket_dir(), ".sock");
    #[cfg(not(windows))]
    let dir = dir.as_str();
    #[cfg(windows)]
    let (dir, suffix) = (r"\\.\pipe\", "");

    let mut ids = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(rest) = name.strip_prefix("bothwire-") else {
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
        /// Close the connection (both directions), unblocking a peer's read, and
        /// a write of our own in another thread.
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
    /// So that one thread can shut down what another one writes to.
    impl Write for &LocalWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            (&self.inner).write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            (&self.inner).flush()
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
    use std::os::windows::io::{AsHandle, AsRawHandle, RawHandle};

    // `interprocess` does this only for a listener.
    #[link(name = "kernel32")]
    extern "system" {
        fn DisconnectNamedPipe(pipe: RawHandle) -> i32;
    }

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
        /// On the server's end, close the connection as on Unix, except that the
        /// client loses what it has not read yet. The client's end cannot do
        /// that: this is an error there, and changes nothing. Its halves close
        /// when both are dropped, and its reader thread also observes its
        /// `running` flag and EOF when the peer goes away.
        pub fn shutdown(&self) -> io::Result<()> {
            let SendHalf::NamedPipe(pipe) = &self.inner;
            // SAFETY: the handle is open for as long as `self` is.
            match unsafe { DisconnectNamedPipe(pipe.as_handle().as_raw_handle()) } {
                0 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            }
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
    /// So that one thread can shut down what another one writes to.
    impl Write for &LocalWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            (&self.inner).write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            (&self.inner).flush()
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

    /// The address contract with an explicit directory (gh #262). Tested
    /// through the pure helper rather than by setting BOTHWIRE_SOCKET_DIR,
    /// because environment variables are process-global and cargo runs tests in
    /// parallel threads — a test that mutated the env could change the address
    /// another test is mid-way through asserting.
    #[cfg(not(windows))]
    #[test]
    fn test_socket_path_in_directory() {
        assert_eq!(
            socket_path_in("/tmp", "app"),
            "/tmp/bothwire-app.sock",
            "the default directory must produce the historical address"
        );
        let id = unique_session_id();
        assert_eq!(
            socket_path_in("/run/bothwire-e2e", &id),
            format!("/run/bothwire-e2e/bothwire-{}.sock", id)
        );
        // A trailing slash is a plausible way to set the variable and must not
        // produce a doubled separator — "//" would still resolve, but the
        // address string is compared against read_dir output during discovery.
        assert_eq!(
            socket_path_in("/tmp/", "app"),
            "/tmp/bothwire-app.sock",
            "a trailing slash must not double the separator"
        );
    }

    /// socket_dir() falls back to /tmp when the override is absent. Guarded so
    /// it reports honestly if the suite is ever run under the e2e harness's
    /// environment rather than silently asserting the wrong thing.
    #[cfg(not(windows))]
    #[test]
    fn test_socket_dir_defaults_to_tmp() {
        if std::env::var("BOTHWIRE_SOCKET_DIR").is_ok() {
            eprintln!("skipping: BOTHWIRE_SOCKET_DIR is set in this environment");
            return;
        }
        assert_eq!(socket_dir(), "/tmp");
    }

    #[test]
    fn test_socket_path_shapes() {
        let app = app_socket_path();
        let session = session_socket_path("abc");
        assert_eq!(app, socket_path("app"));
        assert_eq!(session, socket_path("abc"));
        assert!(app.contains("bothwire-app"), "got: {}", app);
        assert!(session.contains("bothwire-abc"), "got: {}", session);
        #[cfg(not(windows))]
        {
            // The production default is unchanged by gh #262: BOTHWIRE_SOCKET_DIR
            // is never set outside the e2e harness, and this asserts it.
            assert_eq!(app, "/tmp/bothwire-app.sock");
            assert_eq!(session, "/tmp/bothwire-abc.sock");
        }
        #[cfg(windows)]
        {
            assert_eq!(app, r"\\.\pipe\bothwire-app");
            assert_eq!(session, r"\\.\pipe\bothwire-abc");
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
    /// documented (here and in `bothwire_mcp.rs`) as enumerating unreliably — a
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
    /// socket and any non-UUID leftover under the `bothwire-` prefix are not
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

    /// Only a real session address gets a session id — the CLI keys its
    /// `client_hello` off this, and a false positive would send a hello to
    /// something that has no activity log to record it (gh #221).
    #[test]
    fn test_session_id_from_socket_path() {
        let id = unique_session_id();
        assert_eq!(
            session_id_from_socket_path(&session_socket_path(&id)).as_deref(),
            Some(id.as_str())
        );
        assert_eq!(session_id_from_socket_path(&app_socket_path()), None);
        assert_eq!(
            session_id_from_socket_path(&socket_path("test-fixture-1")),
            None
        );
        assert_eq!(session_id_from_socket_path("/tmp/unrelated.sock"), None);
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

    // ── Windows `\\.\pipe\` enumeration robustness (gh #208) ──────────────
    //
    // Separate from the helpers above: these cover the multi-pass union and its
    // diagnostics, and they name fixtures per *run* because the pipe namespace
    // is machine-global on Windows.

    /// A UUID unique to this test run, so concurrently-running tests — and the
    /// machine-global `\\.\pipe\` namespace they all share on Windows — can't
    /// collide.
    fn unique_id(tag: u16) -> String {
        format!(
            "{:08x}-{:04x}-4000-8000-{:012x}",
            std::process::id(),
            tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos() as u64
                & 0xffff_ffff_ffff
        )
    }

    /// Bound socket → listed. The Windows half of this is the whole point of
    /// [`ENUM_PASSES`]; on Unix it pins the `/tmp/bothwire-*.sock` contract.
    #[test]
    fn list_session_ids_finds_a_bound_socket() {
        let id = unique_id(1);
        let path = session_socket_path(&id);
        let listener = LocalListener::bind(&path).unwrap();

        let ids = list_session_ids();
        assert!(ids.contains(&id), "{id} missing from {ids:?}");

        drop(listener);
        let _ = std::fs::remove_file(&path);
    }

    /// Non-UUID names under the `bothwire-` prefix are test fixtures and
    /// unrelated files, never sessions (gh #172). The multi-pass union must not
    /// have loosened that.
    #[test]
    fn list_session_ids_ignores_non_uuid_sockets() {
        let path = socket_path(&format!("pair-{}-fixture", std::process::id()));
        let listener = LocalListener::bind(&path).unwrap();

        let ids = list_session_ids();
        assert!(
            !ids.iter().any(|id| id.contains("fixture")),
            "fixture socket leaked into {ids:?}"
        );

        drop(listener);
        let _ = std::fs::remove_file(&path);
    }

    /// The app socket is not a session.
    #[test]
    fn list_session_ids_excludes_the_app_socket() {
        assert!(!list_session_ids().iter().any(|id| id == "app"));
    }

    /// Regression for gh #208: a pipe bound moments ago must be discoverable
    /// even while other processes thrash the namespace — which is what a
    /// multi-threaded test binary, and a busy dev box, actually look like. A
    /// single `read_dir(r"\\.\pipe\")` misses it often enough that this test
    /// failed 3/3 runs (2–7 misses out of 40) while `ENUM_PASSES` was 1.
    #[cfg(windows)]
    #[test]
    fn list_session_ids_survives_pipe_namespace_churn() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        const ITERS: usize = 40;
        let stop = Arc::new(AtomicBool::new(false));
        let churners = spawn_churners(&stop, 3);
        // Let the churn actually get going — without this the loop below can
        // finish before the threads have bound anything, and the test passes
        // for the wrong reason (it did, while being written).
        std::thread::sleep(Duration::from_millis(50));

        let mut missed = Vec::new();
        for i in 0..ITERS {
            let id = unique_id(0x200 + i as u16);
            let listener = LocalListener::bind(&session_socket_path(&id)).unwrap();
            if !list_session_ids().contains(&id) {
                missed.push(i);
            }
            drop(listener);
        }

        stop.store(true, Ordering::Relaxed);
        for c in churners {
            let _ = c.join();
        }
        assert!(
            missed.is_empty(),
            "{}/{ITERS} just-bound pipes were not enumerated (iterations {missed:?})",
            missed.len()
        );
    }

    // ── Diagnostics ───────────────────────────────────────────────────────
    //
    // Ignored by default: these measure the hazard rather than assert on it,
    // and they produced the numbers in the `ENUM_PASSES` table. Re-run them on
    // a new box or a new Windows build before changing the pass count:
    //
    //   cargo test -p bothwire-ui --lib ipc::tests::diag -- --ignored --nocapture

    /// Background threads that bind and drop pipes as fast as they can, to
    /// widen the enumeration race the way concurrent tests do.
    #[cfg(windows)]
    fn spawn_churners(
        stop: &std::sync::Arc<std::sync::atomic::AtomicBool>,
        threads: u16,
    ) -> Vec<std::thread::JoinHandle<()>> {
        use std::sync::atomic::Ordering;
        (0..threads)
            .map(|t| {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let held: Vec<_> = (0..150)
                            .filter_map(|n| {
                                LocalListener::bind(&socket_path(&format!(
                                    "churn-{}-{t}-{n}",
                                    std::process::id()
                                )))
                                .ok()
                            })
                            .collect();
                        drop(held);
                    }
                })
            })
            .collect()
    }

    /// How often does a *single* listing miss a just-bound pipe?
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn diag_single_pass_miss_rate() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        const ITERS: usize = 400;
        for threads in [0u16, 3] {
            let stop = Arc::new(AtomicBool::new(false));
            let churners = spawn_churners(&stop, threads);
            std::thread::sleep(Duration::from_millis(50));

            let mut misses = 0;
            for i in 0..ITERS {
                let id = unique_id(0x300 + i as u16);
                let listener = LocalListener::bind(&session_socket_path(&id)).unwrap();
                if !enumerate_session_ids().contains(&id) {
                    misses += 1;
                }
                drop(listener);
            }

            stop.store(true, Ordering::Relaxed);
            for c in churners {
                let _ = c.join();
            }
            println!(
                "1 pass, {threads} churners: misses={misses}/{ITERS} ({:.2}%)",
                100.0 * misses as f64 / ITERS as f64
            );
        }
    }

    /// Does an extra immediate pass help, and does spacing them out help more?
    /// Every variant is measured under the same churn so the rates compare.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn diag_passes_and_gap() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        const ITERS: usize = 400;
        let stop = Arc::new(AtomicBool::new(false));
        let churners = spawn_churners(&stop, 3);
        std::thread::sleep(Duration::from_millis(50));

        for (passes, gap_ms) in [(2usize, 0u64), (3, 0), (4, 0), (3, 2), (3, 10)] {
            let mut misses = 0;
            for i in 0..ITERS {
                let id = unique_id(0x400 + i as u16);
                let listener = LocalListener::bind(&session_socket_path(&id)).unwrap();
                let mut found = false;
                for p in 0..passes {
                    if p > 0 && gap_ms > 0 {
                        std::thread::sleep(Duration::from_millis(gap_ms));
                    }
                    found = found || enumerate_session_ids().contains(&id);
                }
                if !found {
                    misses += 1;
                }
                drop(listener);
            }
            println!(
                "{passes} passes, gap={gap_ms}ms: misses={misses}/{ITERS} ({:.2}%)",
                100.0 * misses as f64 / ITERS as f64
            );
        }

        stop.store(true, Ordering::Relaxed);
        for c in churners {
            let _ = c.join();
        }
    }
}
