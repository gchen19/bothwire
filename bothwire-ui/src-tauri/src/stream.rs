//! `ByteStream` — the continuous byte-stream connection abstraction.
//!
//! This formalises the contract that the existing stream backends —
//! [`SerialSession`](crate::serial::SerialSession) (UART / RS-485) and
//! [`PtySession`](crate::pty_session::PtySession) (shell / SSH) — already
//! satisfy: write bytes, install a single background reader, query liveness,
//! and close.
//!
//! Phase 7 of the multi-protocol-bus roadmap (see
//! `docs/MultiProtocolBuses.md`). Modbus RTU keeps riding on this stream
//! model unchanged. SPI/I²C deliberately do **not** use `ByteStream` — they
//! are master/transfer oriented and get the transactional
//! [`BusMaster`](crate::bus::BusMaster) trait instead.
//!
//! ## Refactor tradeoff (non-breaking)
//!
//! This first increment introduces the trait as an *adapter* over the
//! backends' existing inherent methods rather than rewriting them. The
//! inherent `write` / `start_reader` / `close` methods on `SerialSession` and
//! `PtySession` stay exactly as they are, so every existing call site (the
//! router, `lib.rs` Tauri commands, the script server) compiles and behaves
//! unchanged. The trait simply gives callers a single name for the shared
//! surface and a place to hang generic stream code in later phases.
//!
//! The trait is intentionally **not** object-safe: `start_reader` is generic
//! over the callback so it can be monomorphised (matching the existing
//! signatures). Backends are dispatched through the `SessionBackend` enum, not
//! through `dyn ByteStream`, so object safety is not required today.

use crate::pty_session::PtySession;
use crate::serial::SerialSession;

/// A continuous byte-stream connection (UART, RS-485, PTY).
///
/// Implementors push received bytes to the single reader callback installed
/// via [`start_reader`](ByteStream::start_reader) and accept outbound bytes
/// via [`write`](ByteStream::write).
pub trait ByteStream: Send {
    /// Write `data` to the stream, returning the number of bytes written.
    fn write(&self, data: &[u8]) -> Result<usize, String>;

    /// Install the single background reader callback (called once).
    ///
    /// The callback is invoked with each received chunk on a background
    /// thread for as long as the stream is connected.
    fn start_reader<F>(&self, on_data: F)
    where
        F: Fn(&[u8]) + Send + 'static;

    /// Whether the stream is currently connected/running.
    fn is_connected(&self) -> bool;

    /// Close the stream and stop the background reader.
    fn close(&self);
}

impl ByteStream for SerialSession {
    fn write(&self, data: &[u8]) -> Result<usize, String> {
        SerialSession::write(self, data)
    }

    fn start_reader<F>(&self, on_data: F)
    where
        F: Fn(&[u8]) + Send + 'static,
    {
        SerialSession::start_reader(self, on_data)
    }

    fn is_connected(&self) -> bool {
        SerialSession::is_connected(self)
    }

    fn close(&self) {
        SerialSession::close(self)
    }
}

impl ByteStream for PtySession {
    fn write(&self, data: &[u8]) -> Result<usize, String> {
        PtySession::write(self, data)
    }

    fn start_reader<F>(&self, on_data: F)
    where
        F: Fn(&[u8]) + Send + 'static,
    {
        PtySession::start_reader(self, on_data)
    }

    fn is_connected(&self) -> bool {
        // PtySession spells this `is_running`.
        PtySession::is_running(self)
    }

    fn close(&self) {
        PtySession::close(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serial::SerialConfig;

    /// Compile-time proof that the bound is satisfiable.
    fn assert_byte_stream<S: ByteStream>(_: &S) {}

    #[test]
    fn serial_session_satisfies_byte_stream() {
        let cfg = SerialConfig::default();
        let s = SerialSession::disconnected_for_test("/dev/null-bytestream-test", &cfg);

        assert_byte_stream(&s);

        // Disconnected: trait methods route to the inherent behaviour.
        assert!(!ByteStream::is_connected(&s));
        assert!(ByteStream::write(&s, b"x").is_err());
        ByteStream::close(&s); // no-op, must not panic
    }

    #[cfg(unix)]
    #[test]
    fn pty_session_satisfies_byte_stream() {
        let pty = PtySession::open_shell().expect("open shell");
        assert_byte_stream(&pty);
        assert!(ByteStream::is_connected(&pty));
        assert!(ByteStream::write(&pty, b"echo hi\n").is_ok());
        ByteStream::close(&pty);
        assert!(!ByteStream::is_connected(&pty));
    }
}
