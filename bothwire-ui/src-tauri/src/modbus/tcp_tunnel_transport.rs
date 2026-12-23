//! Modbus RTU-over-TCP ("TCP Tunnel") transport.
//!
//! Wire format is identical to `SerialRTUTransport`:
//!   `[unit_id(1)] [fc(1)] [data(N)] [crc_lo(1)] [crc_hi(1)]`
//! No MBAP header — the frame is raw RTU, carried over a TCP socket instead
//! of a serial line. Used with Ethernet-to-serial gateways (Moxa NPort,
//! Lantronix, etc.) that transparently forward the bytes to downstream
//! RS-485 devices.
//!
//! Framing strategy: same silence-gap as RTU. The TCP socket's
//! `read_timeout` gives us the silence boundary for free — once bytes stop
//! arriving for `framing_delay`, we treat the frame as complete. A default
//! of 50ms (much looser than serial RTU's 5ms) accounts for the added
//! variability of TCP packetization without being so long that it slows
//! normal back-to-back polling.
//!
//! Based on the `TCPTunnelTransport` design in
//! `modbus-implementation-spec.md` §4. The Swift side never shipped this
//! transport — the Rust implementation is the first concrete one.

use crate::decoders::modbus_pdu;
use crate::modbus::transport::{
    FrameObserver, ModbusResponse, ModbusTransport, ModbusTransportError, BROADCAST_TURNAROUND,
};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Modbus RTU-over-TCP transport.
///
/// Construct with `new(host, port)`, then call `connect(timeout)` before
/// issuing requests. Unlike `ModbusTCPTransport` (MBAP), this transport
/// sends bare RTU frames and uses inter-frame silence to detect frame
/// boundaries — there are no transaction IDs to match on.
pub struct ModbusTCPTunnelTransport {
    host: String,
    port: u16,
    framing_delay: Duration,
    stream: Arc<Mutex<Option<TcpStream>>>,
    connected: Arc<AtomicBool>,
    on_sent: Arc<Mutex<Option<FrameObserver>>>,
    on_received: Arc<Mutex<Option<FrameObserver>>>,
}

impl ModbusTCPTunnelTransport {
    /// Create a new (unconnected) transport pointing at `host:port`, using
    /// the default 50ms framing-silence gap.
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self::with_framing(host, port, Duration::from_millis(50))
    }

    /// Create a transport with a custom framing-silence gap. Useful if the
    /// downstream gateway is known to buffer aggressively (raise the delay)
    /// or the network is unusually quiet (lower it).
    pub fn with_framing(host: impl Into<String>, port: u16, framing_delay: Duration) -> Self {
        Self {
            host: host.into(),
            port,
            framing_delay,
            stream: Arc::new(Mutex::new(None)),
            connected: Arc::new(AtomicBool::new(false)),
            on_sent: Arc::new(Mutex::new(None)),
            on_received: Arc::new(Mutex::new(None)),
        }
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Open the TCP connection. Idempotent — calling `connect` twice is a
    /// no-op after the first success.
    pub fn connect(&self, connect_timeout: Duration) -> Result<(), ModbusTransportError> {
        if self.connected.load(Ordering::SeqCst) {
            return Ok(());
        }

        let addrs = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|e| ModbusTransportError::SendFailed(format!("resolve: {}", e)))?
            .collect::<Vec<_>>();
        if addrs.is_empty() {
            return Err(ModbusTransportError::SendFailed(format!(
                "no addresses for {}:{}",
                self.host, self.port
            )));
        }

        let mut last_err: Option<ModbusTransportError> = None;
        let mut stream_opt: Option<TcpStream> = None;
        for addr in &addrs {
            match TcpStream::connect_timeout(addr, connect_timeout) {
                Ok(s) => {
                    stream_opt = Some(s);
                    break;
                }
                Err(e) => {
                    last_err = Some(ModbusTransportError::SendFailed(format!(
                        "connect {}: {}",
                        addr, e
                    )));
                }
            }
        }
        let stream =
            stream_opt.ok_or_else(|| last_err.unwrap_or(ModbusTransportError::NotConnected))?;

        // Set a write timeout so a stuck peer can't hang us indefinitely;
        // the read timeout is set per-request to the framing_delay so
        // silence acts as an end-of-frame signal.
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| ModbusTransportError::SendFailed(format!("set_write_timeout: {}", e)))?;

        *self.stream.lock().unwrap() = Some(stream);
        self.connected.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Close the socket. Further requests return `NotConnected`.
    pub fn disconnect(&self) {
        self.connected.store(false, Ordering::SeqCst);
        if let Some(stream) = self.stream.lock().unwrap().take() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    /// Framing-silence window used to detect end of a response frame.
    pub fn framing_delay(&self) -> Duration {
        self.framing_delay
    }
}

impl Drop for ModbusTCPTunnelTransport {
    fn drop(&mut self) {
        self.disconnect();
    }
}

impl ModbusTransport for ModbusTCPTunnelTransport {
    fn send_request(
        &mut self,
        unit_id: u8,
        function_code: u8,
        data: &[u8],
        timeout: Duration,
    ) -> Result<ModbusResponse, ModbusTransportError> {
        if !self.connected.load(Ordering::SeqCst) {
            return Err(ModbusTransportError::NotConnected);
        }

        // Build raw RTU frame: unit + fc + data + CRC16 (little-endian).
        let mut frame = Vec::with_capacity(4 + data.len());
        frame.push(unit_id);
        frame.push(function_code);
        frame.extend_from_slice(data);
        let crc = modbus_pdu::crc16(&frame);
        frame.push((crc & 0xFF) as u8);
        frame.push(((crc >> 8) & 0xFF) as u8);

        // Send the frame.
        {
            let mut guard = self.stream.lock().unwrap();
            let stream = guard.as_mut().ok_or(ModbusTransportError::NotConnected)?;
            stream
                .write_all(&frame)
                .map_err(|e| ModbusTransportError::SendFailed(e.to_string()))?;
            stream
                .flush()
                .map_err(|e| ModbusTransportError::SendFailed(e.to_string()))?;
            // Configure the silence-gap read timeout for this response. If
            // we get a gap of `framing_delay` with no bytes, `read` returns
            // a TimedOut/WouldBlock error which we interpret as end of frame.
            stream
                .set_read_timeout(Some(self.framing_delay))
                .map_err(|e| {
                    ModbusTransportError::SendFailed(format!("set_read_timeout: {}", e))
                })?;
        }

        if let Some(cb) = self.on_sent.lock().unwrap().as_ref() {
            cb(&frame);
        }

        // Collect bytes until we see silence (end of frame) or hit the
        // overall deadline (no response).
        let deadline = Instant::now() + timeout;
        let mut accumulated: Vec<u8> = Vec::new();
        let mut buf = [0u8; 256];

        loop {
            if Instant::now() >= deadline {
                // Overall timeout expired. If we got nothing, report
                // Timeout; if we got *some* bytes but they never settled
                // into a frame, we still emit the partial for the observer
                // and return Timeout (mirrors how RTU handles the same case).
                if !accumulated.is_empty() {
                    if let Some(cb) = self.on_received.lock().unwrap().as_ref() {
                        cb(&accumulated);
                    }
                }
                return Err(ModbusTransportError::Timeout);
            }

            let read_result = {
                let mut guard = self.stream.lock().unwrap();
                let stream = guard.as_mut().ok_or(ModbusTransportError::ConnectionLost)?;
                stream.read(&mut buf)
            };

            match read_result {
                Ok(0) => return Err(ModbusTransportError::ConnectionLost),
                Ok(n) => {
                    accumulated.extend_from_slice(&buf[..n]);
                    // Keep reading until the framing-delay silence trips.
                }
                Err(ref e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    if !accumulated.is_empty() {
                        // Silence after bytes → frame complete.
                        break;
                    }
                    // No bytes yet; loop until overall deadline.
                }
                Err(e) => {
                    return Err(ModbusTransportError::SendFailed(e.to_string()));
                }
            }
        }

        if let Some(cb) = self.on_received.lock().unwrap().as_ref() {
            cb(&accumulated);
        }

        // Validate RTU frame: at least unit + fc + crc_lo + crc_hi = 4 bytes.
        if accumulated.len() < 4 {
            return Err(ModbusTransportError::FrameTooShort(accumulated.len()));
        }

        let payload = &accumulated[..accumulated.len() - 2];
        let received_crc = (accumulated[accumulated.len() - 2] as u16)
            | ((accumulated[accumulated.len() - 1] as u16) << 8);
        let computed_crc = modbus_pdu::crc16(payload);
        if received_crc != computed_crc {
            return Err(ModbusTransportError::CrcError {
                expected: computed_crc,
                received: received_crc,
            });
        }

        Ok(ModbusResponse {
            unit_id: accumulated[0],
            function_code: accumulated[1],
            data: accumulated[2..accumulated.len() - 2].to_vec(),
        })
    }

    fn send_broadcast(
        &mut self,
        function_code: u8,
        data: &[u8],
    ) -> Result<(), ModbusTransportError> {
        if !self.connected.load(Ordering::SeqCst) {
            return Err(ModbusTransportError::NotConnected);
        }

        // Raw RTU broadcast frame: unit 0 + fc + data + CRC16. Write, flush,
        // and return — no response is expected for a broadcast.
        let mut frame = Vec::with_capacity(4 + data.len());
        frame.push(0);
        frame.push(function_code);
        frame.extend_from_slice(data);
        let crc = modbus_pdu::crc16(&frame);
        frame.push((crc & 0xFF) as u8);
        frame.push(((crc >> 8) & 0xFF) as u8);

        {
            let mut guard = self.stream.lock().unwrap();
            let stream = guard.as_mut().ok_or(ModbusTransportError::NotConnected)?;
            stream
                .write_all(&frame)
                .map_err(|e| ModbusTransportError::SendFailed(e.to_string()))?;
            stream
                .flush()
                .map_err(|e| ModbusTransportError::SendFailed(e.to_string()))?;
        }

        if let Some(cb) = self.on_sent.lock().unwrap().as_ref() {
            cb(&frame);
        }

        // Broadcast turnaround. Afterwards, drain anything a non-conformant
        // gateway may have echoed so it isn't mistaken for the next response.
        std::thread::sleep(BROADCAST_TURNAROUND);
        {
            let mut guard = self.stream.lock().unwrap();
            if let Some(stream) = guard.as_mut() {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(1)));
                let mut scratch = [0u8; 256];
                while let Ok(n) = stream.read(&mut scratch) {
                    if n == 0 {
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    fn set_on_frame_sent(&mut self, observer: Option<FrameObserver>) {
        *self.on_sent.lock().unwrap() = observer;
    }

    fn set_on_frame_received(&mut self, observer: Option<FrameObserver>) {
        *self.on_received.lock().unwrap() = observer;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::sync::Mutex;
    use std::thread::{self, JoinHandle};

    /// Spawn a fake gateway that accepts one connection and hands it to
    /// `handler`. Returns the bound address and the accept thread handle.
    fn spawn_fake_gateway<F>(handler: F) -> (SocketAddr, JoinHandle<()>)
    where
        F: FnOnce(TcpStream) + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            handler(stream);
        });
        (addr, handle)
    }

    /// Blocking-read `n` bytes off `stream` with a 2s wall-clock bound —
    /// used by the test handlers to pull request bytes the client writes.
    fn read_exact(stream: &mut TcpStream, n: usize) -> Vec<u8> {
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut buf = vec![0u8; n];
        stream.read_exact(&mut buf).unwrap();
        buf
    }

    /// Build an RTU frame (same format as what we send and expect to receive).
    fn build_rtu_frame(unit_id: u8, fc: u8, data: &[u8]) -> Vec<u8> {
        let mut frame = vec![unit_id, fc];
        frame.extend_from_slice(data);
        let crc = modbus_pdu::crc16(&frame);
        frame.push((crc & 0xFF) as u8);
        frame.push(((crc >> 8) & 0xFF) as u8);
        frame
    }

    #[test]
    fn test_new_transport_is_disconnected() {
        let t = ModbusTCPTunnelTransport::new("localhost", 4001);
        assert!(!t.is_connected());
        assert_eq!(t.host(), "localhost");
        assert_eq!(t.port(), 4001);
        assert_eq!(t.framing_delay(), Duration::from_millis(50));
    }

    #[test]
    fn test_send_request_not_connected() {
        let mut t = ModbusTCPTunnelTransport::new("localhost", 4001);
        let err = t
            .send_request(1, 0x03, &[0, 0, 0, 1], Duration::from_millis(100))
            .unwrap_err();
        assert_eq!(err, ModbusTransportError::NotConnected);
    }

    #[test]
    fn test_request_response_roundtrip() {
        // Expected request: FC03 read 3 regs from addr 0x006B, unit 0x11.
        let expected_req = build_rtu_frame(0x11, 0x03, &[0x00, 0x6B, 0x00, 0x03]);
        let expected_req_for_assert = expected_req.clone();
        let resp_payload = vec![0x06, 0x02, 0x2B, 0x00, 0x00, 0x00, 0x64];

        let (addr, handle) = spawn_fake_gateway(move |mut stream| {
            // Read exactly the request bytes, assert they match, then write
            // a correctly-framed RTU response.
            let got = read_exact(&mut stream, expected_req.len());
            assert_eq!(got, expected_req);
            let resp = build_rtu_frame(0x11, 0x03, &resp_payload);
            stream.write_all(&resp).unwrap();
            stream.flush().unwrap();
            // Hold the connection open briefly so the silence gap can trip
            // on the client side without EOF racing in.
            thread::sleep(Duration::from_millis(200));
        });

        let mut t = ModbusTCPTunnelTransport::with_framing(
            addr.ip().to_string(),
            addr.port(),
            Duration::from_millis(40),
        );
        t.connect(Duration::from_secs(2)).unwrap();
        let resp = t
            .send_request(
                0x11,
                0x03,
                &[0x00, 0x6B, 0x00, 0x03],
                Duration::from_secs(2),
            )
            .unwrap();
        assert_eq!(resp.unit_id, 0x11);
        assert_eq!(resp.function_code, 0x03);
        assert_eq!(resp.data, vec![0x06, 0x02, 0x2B, 0x00, 0x00, 0x00, 0x64]);

        // Also double-check the request bytes were exactly what we expect,
        // using the copy captured before the handler moved ownership.
        assert_eq!(
            expected_req_for_assert,
            build_rtu_frame(0x11, 0x03, &[0x00, 0x6B, 0x00, 0x03])
        );

        t.disconnect();
        handle.join().unwrap();
    }

    #[test]
    fn test_crc_error_surfaces() {
        let (addr, handle) = spawn_fake_gateway(|mut stream| {
            // Drain the request (exact bytes don't matter for this test).
            let _ = read_exact(&mut stream, 8);
            // Send a frame with a corrupted CRC — flip the last byte.
            let mut bad = build_rtu_frame(0x01, 0x03, &[0x02, 0x00, 0x2A]);
            let last = bad.len() - 1;
            bad[last] ^= 0xFF;
            stream.write_all(&bad).unwrap();
            stream.flush().unwrap();
            thread::sleep(Duration::from_millis(200));
        });

        let mut t = ModbusTCPTunnelTransport::with_framing(
            addr.ip().to_string(),
            addr.port(),
            Duration::from_millis(40),
        );
        t.connect(Duration::from_secs(2)).unwrap();
        let err = t
            .send_request(0x01, 0x03, &[0, 0, 0, 1], Duration::from_secs(1))
            .unwrap_err();
        match err {
            ModbusTransportError::CrcError { .. } => {}
            other => panic!("expected CrcError, got {:?}", other),
        }
        t.disconnect();
        handle.join().unwrap();
    }

    #[test]
    fn test_timeout_when_gateway_silent() {
        let (addr, handle) = spawn_fake_gateway(|mut stream| {
            let _ = read_exact(&mut stream, 8);
            // Hold the socket open without writing anything.
            thread::sleep(Duration::from_millis(400));
        });

        let mut t = ModbusTCPTunnelTransport::with_framing(
            addr.ip().to_string(),
            addr.port(),
            Duration::from_millis(40),
        );
        t.connect(Duration::from_secs(2)).unwrap();
        let err = t
            .send_request(1, 0x03, &[0, 0, 0, 1], Duration::from_millis(200))
            .unwrap_err();
        assert_eq!(err, ModbusTransportError::Timeout);
        t.disconnect();
        handle.join().unwrap();
    }

    #[test]
    fn test_frame_too_short() {
        let (addr, handle) = spawn_fake_gateway(|mut stream| {
            let _ = read_exact(&mut stream, 8);
            // Write just 2 bytes then hold — silence after < 4 bytes.
            stream.write_all(&[0xAA, 0xBB]).unwrap();
            stream.flush().unwrap();
            thread::sleep(Duration::from_millis(200));
        });

        let mut t = ModbusTCPTunnelTransport::with_framing(
            addr.ip().to_string(),
            addr.port(),
            Duration::from_millis(40),
        );
        t.connect(Duration::from_secs(2)).unwrap();
        let err = t
            .send_request(1, 0x03, &[0, 0, 0, 1], Duration::from_secs(1))
            .unwrap_err();
        match err {
            ModbusTransportError::FrameTooShort(n) => assert_eq!(n, 2),
            other => panic!("expected FrameTooShort, got {:?}", other),
        }
        t.disconnect();
        handle.join().unwrap();
    }

    #[test]
    fn test_connect_refused() {
        // Port 1 is almost always firewalled/unbound on a dev box.
        let t = ModbusTCPTunnelTransport::new("127.0.0.1", 1);
        let err = t
            .connect(Duration::from_millis(200))
            .expect_err("connection should fail");
        match err {
            ModbusTransportError::SendFailed(msg) => {
                assert!(
                    msg.contains("connect")
                        || msg.contains("refused")
                        || msg.contains("denied")
                        || msg.contains("permitted"),
                    "unexpected error: {}",
                    msg
                );
            }
            other => panic!("unexpected error variant: {:?}", other),
        }
        assert!(!t.is_connected());
    }

    #[test]
    fn test_frame_observers_fire() {
        let (addr, handle) = spawn_fake_gateway(|mut stream| {
            let _ = read_exact(&mut stream, 8);
            let resp = build_rtu_frame(0x01, 0x03, &[0x02, 0x00, 0x2A]);
            stream.write_all(&resp).unwrap();
            stream.flush().unwrap();
            thread::sleep(Duration::from_millis(200));
        });

        let mut t = ModbusTCPTunnelTransport::with_framing(
            addr.ip().to_string(),
            addr.port(),
            Duration::from_millis(40),
        );
        let sent = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
        let recv = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
        {
            let sent_c = sent.clone();
            t.set_on_frame_sent(Some(Box::new(move |b| {
                sent_c.lock().unwrap().push(b.to_vec());
            })));
            let recv_c = recv.clone();
            t.set_on_frame_received(Some(Box::new(move |b| {
                recv_c.lock().unwrap().push(b.to_vec());
            })));
        }

        t.connect(Duration::from_secs(2)).unwrap();
        t.send_request(0x01, 0x03, &[0, 0, 0, 1], Duration::from_secs(1))
            .unwrap();
        t.disconnect();
        handle.join().unwrap();

        let sent = sent.lock().unwrap();
        let recv = recv.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(recv.len(), 1);
        // Sent = unit(1) + fc(1) + 4 data + 2 CRC = 8.
        assert_eq!(sent[0].len(), 8);
        // Received = unit(1) + fc(1) + byte_count(1) + 2 reg data + 2 CRC = 7.
        assert_eq!(recv[0].len(), 7);
    }

    #[test]
    fn test_connect_is_idempotent() {
        let (addr, handle) = spawn_fake_gateway(|_stream| {
            thread::sleep(Duration::from_millis(200));
        });

        let t = ModbusTCPTunnelTransport::new(addr.ip().to_string(), addr.port());
        t.connect(Duration::from_secs(1)).unwrap();
        // Second connect should be a no-op and not attempt a new socket.
        t.connect(Duration::from_secs(1)).unwrap();
        assert!(t.is_connected());
        t.disconnect();
        assert!(!t.is_connected());
        handle.join().unwrap();
    }
}
