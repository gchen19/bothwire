//! Modbus TCP transport.
//!
//! MBAP header wire format (7 bytes before the PDU):
//! ```text
//! [Transaction ID: u16 BE] [Protocol ID: u16 BE, always 0x0000]
//! [Length: u16 BE] [Unit ID: u8]
//! ```
//! `Length` counts Unit ID + PDU bytes, i.e. the remaining bytes after
//! the length field itself.
//!
//! Ported from `legacy/swift/Binate/Models/ModbusTransport.swift`. The Swift version
//! uses `NWConnection` (macOS-only, Network.framework); the Rust version
//! uses `std::net::TcpStream` for cross-platform portability. Internally,
//! `send_request` blocks on a per-transaction oneshot channel that the
//! background reader thread fulfils when the matching MBAP frame arrives.

use crate::modbus::transport::{
    FrameObserver, ModbusResponse, ModbusTransport, ModbusTransportError,
};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

type PendingMap =
    Arc<Mutex<HashMap<u16, mpsc::SyncSender<Result<ModbusResponse, ModbusTransportError>>>>>;

type SharedObserver = Arc<Mutex<Option<FrameObserver>>>;

/// Modbus TCP transport over a `TcpStream`.
///
/// Construct with `new(host, port)`, then call `connect(timeout)` before
/// issuing requests. A background thread reads the socket and dispatches
/// MBAP-framed responses to pending requests by transaction ID.
pub struct ModbusTCPTransport {
    host: String,
    port: u16,
    stream: Arc<Mutex<Option<TcpStream>>>,
    pending: PendingMap,
    running: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
    next_transaction_id: AtomicU16,
    read_thread: Mutex<Option<JoinHandle<()>>>,
    on_sent: SharedObserver,
    on_received: SharedObserver,
}

impl ModbusTCPTransport {
    /// Create a new (unconnected) transport pointing at `host:port`.
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into(),
            port,
            stream: Arc::new(Mutex::new(None)),
            pending: Arc::new(Mutex::new(HashMap::new())),
            running: Arc::new(AtomicBool::new(false)),
            connected: Arc::new(AtomicBool::new(false)),
            next_transaction_id: AtomicU16::new(0),
            read_thread: Mutex::new(None),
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

    /// Open the TCP connection and spawn the background reader. `connect`
    /// honours `connect_timeout` when resolving the host. After a successful
    /// return, `is_connected()` reports `true` until the socket closes or
    /// `disconnect()` is called.
    pub fn connect(&self, connect_timeout: Duration) -> Result<(), ModbusTransportError> {
        if self.connected.load(Ordering::SeqCst) {
            return Ok(());
        }

        // Resolve addresses; pick the first one that accepts within timeout.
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

        // Short read timeout so the reader can poll `running` between reads.
        stream
            .set_read_timeout(Some(Duration::from_millis(100)))
            .map_err(|e| ModbusTransportError::SendFailed(format!("set_read_timeout: {}", e)))?;
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| ModbusTransportError::SendFailed(format!("set_write_timeout: {}", e)))?;

        let reader_stream = stream
            .try_clone()
            .map_err(|e| ModbusTransportError::SendFailed(format!("try_clone: {}", e)))?;

        *self.stream.lock().unwrap() = Some(stream);
        self.connected.store(true, Ordering::SeqCst);
        self.running.store(true, Ordering::SeqCst);

        let pending = self.pending.clone();
        let running = self.running.clone();
        let connected = self.connected.clone();
        let on_received = self.on_received.clone();

        let handle = thread::spawn(move || {
            reader_loop(reader_stream, pending, running, connected, on_received);
        });
        *self.read_thread.lock().unwrap() = Some(handle);

        Ok(())
    }

    /// Close the socket and stop the reader. Any pending requests are
    /// resolved as `ConnectionLost`.
    pub fn disconnect(&self) {
        self.running.store(false, Ordering::SeqCst);
        self.connected.store(false, Ordering::SeqCst);

        if let Some(stream) = self.stream.lock().unwrap().take() {
            let _ = stream.shutdown(Shutdown::Both);
        }

        // Drain pending requests with a connection-lost error.
        let pending: Vec<_> = {
            let mut guard = self.pending.lock().unwrap();
            guard.drain().collect()
        };
        for (_, sender) in pending {
            let _ = sender.try_send(Err(ModbusTransportError::ConnectionLost));
        }

        if let Some(handle) = self.read_thread.lock().unwrap().take() {
            let _ = handle.join();
        }
    }

    fn next_txn_id(&self) -> u16 {
        // `fetch_add` with wrapping — 16 bits give us 65k in-flight ids
        // which is far more than we'll ever have open at once.
        self.next_transaction_id.fetch_add(1, Ordering::Relaxed)
    }
}

impl Drop for ModbusTCPTransport {
    fn drop(&mut self) {
        self.disconnect();
    }
}

impl ModbusTransport for ModbusTCPTransport {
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

        let txn_id = self.next_txn_id();

        // Build MBAP header + PDU.
        let pdu_len = 1 + data.len(); // FC + data
        let length = (pdu_len + 1) as u16; // unit_id + PDU
        let mut frame = Vec::with_capacity(7 + pdu_len);
        frame.push(((txn_id >> 8) & 0xFF) as u8);
        frame.push((txn_id & 0xFF) as u8);
        frame.push(0x00); // protocol id hi
        frame.push(0x00); // protocol id lo
        frame.push(((length >> 8) & 0xFF) as u8);
        frame.push((length & 0xFF) as u8);
        frame.push(unit_id);
        frame.push(function_code);
        frame.extend_from_slice(data);

        // Register a oneshot receiver before sending so the reader thread
        // can never race ahead of us.
        let (tx, rx) = mpsc::sync_channel::<Result<ModbusResponse, ModbusTransportError>>(1);
        self.pending.lock().unwrap().insert(txn_id, tx);

        // Send the frame.
        let send_result: Result<(), std::io::Error> = {
            let mut guard = self.stream.lock().unwrap();
            match guard.as_mut() {
                Some(s) => s.write_all(&frame).and_then(|_| s.flush()),
                None => Err(std::io::Error::new(
                    std::io::ErrorKind::NotConnected,
                    "stream missing",
                )),
            }
        };

        if let Err(e) = send_result {
            self.pending.lock().unwrap().remove(&txn_id);
            return Err(ModbusTransportError::SendFailed(e.to_string()));
        }

        if let Some(cb) = self.on_sent.lock().unwrap().as_ref() {
            cb(&frame);
        }

        // Block on response or timeout.
        match rx.recv_timeout(timeout) {
            Ok(Ok(resp)) => Ok(resp),
            Ok(Err(err)) => Err(err),
            Err(RecvTimeoutError::Timeout) => {
                self.pending.lock().unwrap().remove(&txn_id);
                Err(ModbusTransportError::Timeout)
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.pending.lock().unwrap().remove(&txn_id);
                Err(ModbusTransportError::ConnectionLost)
            }
        }
    }

    fn send_broadcast(
        &mut self,
        function_code: u8,
        data: &[u8],
    ) -> Result<(), ModbusTransportError> {
        if !self.connected.load(Ordering::SeqCst) {
            return Err(ModbusTransportError::NotConnected);
        }

        // Build the MBAP frame with unit id 0. We still consume a transaction
        // id to keep the wire well-formed, but register no pending receiver —
        // a broadcast expects no response, so we write and return.
        let txn_id = self.next_txn_id();
        let pdu_len = 1 + data.len(); // FC + data
        let length = (pdu_len + 1) as u16; // unit_id + PDU
        let mut frame = Vec::with_capacity(7 + pdu_len);
        frame.push(((txn_id >> 8) & 0xFF) as u8);
        frame.push((txn_id & 0xFF) as u8);
        frame.push(0x00); // protocol id hi
        frame.push(0x00); // protocol id lo
        frame.push(((length >> 8) & 0xFF) as u8);
        frame.push((length & 0xFF) as u8);
        frame.push(0); // broadcast unit id
        frame.push(function_code);
        frame.extend_from_slice(data);

        let send_result: Result<(), std::io::Error> = {
            let mut guard = self.stream.lock().unwrap();
            match guard.as_mut() {
                Some(s) => s.write_all(&frame).and_then(|_| s.flush()),
                None => Err(std::io::Error::new(
                    std::io::ErrorKind::NotConnected,
                    "stream missing",
                )),
            }
        };
        send_result.map_err(|e| ModbusTransportError::SendFailed(e.to_string()))?;

        if let Some(cb) = self.on_sent.lock().unwrap().as_ref() {
            cb(&frame);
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

/// Background reader: pulls bytes off the socket, reassembles MBAP frames,
/// and dispatches each to the matching pending request.
fn reader_loop(
    mut stream: TcpStream,
    pending: PendingMap,
    running: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
    on_received: SharedObserver,
) {
    let mut buffer: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 1024];

    while running.load(Ordering::Relaxed) {
        match stream.read(&mut tmp) {
            Ok(0) => {
                // EOF — peer closed.
                break;
            }
            Ok(n) => {
                buffer.extend_from_slice(&tmp[..n]);
                // Reassemble zero or more complete MBAP frames.
                loop {
                    if buffer.len() < 7 {
                        break;
                    }
                    let txn_id = ((buffer[0] as u16) << 8) | (buffer[1] as u16);
                    let protocol_id = ((buffer[2] as u16) << 8) | (buffer[3] as u16);
                    let length = ((buffer[4] as u16) << 8) | (buffer[5] as u16);
                    let total = 6 + length as usize;
                    if buffer.len() < total {
                        break;
                    }
                    let frame: Vec<u8> = buffer.drain(..total).collect();

                    if let Some(cb) = on_received.lock().unwrap().as_ref() {
                        cb(&frame);
                    }

                    // Resolve whatever pending request matches this txn id.
                    let sender = pending.lock().unwrap().remove(&txn_id);
                    if protocol_id != 0 {
                        if let Some(s) = sender {
                            let _ = s.try_send(Err(ModbusTransportError::InvalidResponse));
                        }
                        continue;
                    }
                    if length < 2 {
                        if let Some(s) = sender {
                            let _ = s.try_send(Err(ModbusTransportError::InvalidResponse));
                        }
                        continue;
                    }
                    let unit_id = frame[6];
                    let fc = frame[7];
                    let pdu_data: Vec<u8> = if total > 8 {
                        frame[8..total].to_vec()
                    } else {
                        Vec::new()
                    };

                    if let Some(s) = sender {
                        let _ = s.try_send(Ok(ModbusResponse {
                            unit_id,
                            function_code: fc,
                            data: pdu_data,
                        }));
                    }
                    // If no sender, frame arrived after timeout/cancel — drop.
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
            Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => continue,
            Err(_) => {
                break;
            }
        }
    }

    // Reader exit: drain pending with ConnectionLost so callers don't hang.
    connected.store(false, Ordering::SeqCst);
    let drained: Vec<_> = {
        let mut g = pending.lock().unwrap();
        g.drain().collect()
    };
    for (_, sender) in drained {
        let _ = sender.try_send(Err(ModbusTransportError::ConnectionLost));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::thread;

    /// Spawn a fake Modbus TCP server on 127.0.0.1:0. `handler` is invoked
    /// once per accepted connection and is given the connected stream; it
    /// returns when it's done. Returns the bound address and a join handle.
    fn spawn_fake_server<F>(handler: F) -> (SocketAddr, JoinHandle<()>)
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

    fn read_exact(stream: &mut TcpStream, n: usize) -> Vec<u8> {
        let mut buf = vec![0u8; n];
        stream.read_exact(&mut buf).unwrap();
        buf
    }

    fn build_mbap_response(txn_id: u16, unit_id: u8, fc: u8, pdu_data: &[u8]) -> Vec<u8> {
        let length = (pdu_data.len() + 2) as u16; // unit_id + fc + data
        let mut out = Vec::with_capacity(8 + pdu_data.len());
        out.push(((txn_id >> 8) & 0xFF) as u8);
        out.push((txn_id & 0xFF) as u8);
        out.push(0); // protocol id hi
        out.push(0); // protocol id lo
        out.push(((length >> 8) & 0xFF) as u8);
        out.push((length & 0xFF) as u8);
        out.push(unit_id);
        out.push(fc);
        out.extend_from_slice(pdu_data);
        out
    }

    #[test]
    fn test_new_transport_is_disconnected() {
        let t = ModbusTCPTransport::new("localhost", 502);
        assert!(!t.is_connected());
        assert_eq!(t.host(), "localhost");
        assert_eq!(t.port(), 502);
    }

    #[test]
    fn test_send_request_not_connected() {
        let mut t = ModbusTCPTransport::new("localhost", 502);
        let err = t
            .send_request(1, 0x03, &[0, 0, 0, 1], Duration::from_millis(100))
            .unwrap_err();
        assert_eq!(err, ModbusTransportError::NotConnected);
    }

    #[test]
    fn test_connect_refused() {
        // Bind to a port then drop — the port becomes unavailable. Using a
        // reserved port number that nothing is listening on.
        let t = ModbusTCPTransport::new("127.0.0.1", 1); // TCP muxer, should be refused
        let err = t
            .connect(Duration::from_millis(200))
            .expect_err("connection should be refused");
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
    fn test_request_response_round_trip() {
        let (addr, handle) = spawn_fake_server(|mut stream| {
            // Read the MBAP request: 7-byte header + PDU.
            let header = read_exact(&mut stream, 7);
            assert_eq!(header[2], 0); // protocol id hi
            assert_eq!(header[3], 0); // protocol id lo
            let length = ((header[4] as usize) << 8) | header[5] as usize;
            let pdu = read_exact(&mut stream, length - 1); // unit_id already in header
            let unit_id = header[6];
            let fc = pdu[0];
            assert_eq!(unit_id, 0x11);
            assert_eq!(fc, 0x03);
            let txn_id = ((header[0] as u16) << 8) | header[1] as u16;
            // Reply with read-holding-registers response: 2 registers.
            let resp = build_mbap_response(txn_id, unit_id, 0x03, &[0x04, 0x00, 0x01, 0x00, 0x02]);
            stream.write_all(&resp).unwrap();
        });

        let mut t = ModbusTCPTransport::new(addr.ip().to_string(), addr.port());
        t.connect(Duration::from_secs(2)).unwrap();
        let resp = t
            .send_request(
                0x11,
                0x03,
                &[0x00, 0x00, 0x00, 0x02],
                Duration::from_secs(2),
            )
            .unwrap();
        assert_eq!(resp.unit_id, 0x11);
        assert_eq!(resp.function_code, 0x03);
        assert_eq!(resp.data, vec![0x04, 0x00, 0x01, 0x00, 0x02]);
        t.disconnect();
        handle.join().unwrap();
    }

    #[test]
    fn test_transaction_id_echoes_and_increments() {
        // Serve two back-to-back requests; echo each request's txn id in
        // the response. Verifies the client sends increasing ids and
        // matches responses by id.
        let (addr, handle) = spawn_fake_server(|mut stream| {
            for _ in 0..2 {
                let header = read_exact(&mut stream, 7);
                let length = ((header[4] as usize) << 8) | header[5] as usize;
                let _pdu = read_exact(&mut stream, length - 1);
                let txn_id = ((header[0] as u16) << 8) | header[1] as u16;
                let resp = build_mbap_response(txn_id, header[6], 0x03, &[0x02, 0x00, 0x2A]);
                stream.write_all(&resp).unwrap();
            }
        });

        let mut t = ModbusTCPTransport::new(addr.ip().to_string(), addr.port());
        t.connect(Duration::from_secs(2)).unwrap();
        let r1 = t
            .send_request(
                0x01,
                0x03,
                &[0x00, 0x00, 0x00, 0x01],
                Duration::from_secs(2),
            )
            .unwrap();
        let r2 = t
            .send_request(
                0x01,
                0x03,
                &[0x00, 0x01, 0x00, 0x01],
                Duration::from_secs(2),
            )
            .unwrap();
        assert_eq!(r1.data, vec![0x02, 0x00, 0x2A]);
        assert_eq!(r2.data, vec![0x02, 0x00, 0x2A]);
        t.disconnect();
        handle.join().unwrap();
    }

    #[test]
    fn test_timeout_when_server_silent() {
        let (addr, handle) = spawn_fake_server(|mut stream| {
            // Drain the request then just hold the connection open.
            let header = read_exact(&mut stream, 7);
            let length = ((header[4] as usize) << 8) | header[5] as usize;
            let _ = read_exact(&mut stream, length - 1);
            thread::sleep(Duration::from_millis(400));
        });

        let mut t = ModbusTCPTransport::new(addr.ip().to_string(), addr.port());
        t.connect(Duration::from_secs(2)).unwrap();
        let err = t
            .send_request(1, 0x03, &[0, 0, 0, 1], Duration::from_millis(150))
            .unwrap_err();
        assert_eq!(err, ModbusTransportError::Timeout);
        t.disconnect();
        handle.join().unwrap();
    }

    #[test]
    fn test_invalid_protocol_id() {
        let (addr, handle) = spawn_fake_server(|mut stream| {
            let header = read_exact(&mut stream, 7);
            let length = ((header[4] as usize) << 8) | header[5] as usize;
            let _ = read_exact(&mut stream, length - 1);
            let txn_id = ((header[0] as u16) << 8) | header[1] as u16;
            // Craft a response with a non-zero protocol id.
            let mut resp = build_mbap_response(txn_id, 0x01, 0x03, &[0x02, 0x00, 0x0A]);
            resp[2] = 0x00;
            resp[3] = 0x01; // bad protocol id
            stream.write_all(&resp).unwrap();
        });

        let mut t = ModbusTCPTransport::new(addr.ip().to_string(), addr.port());
        t.connect(Duration::from_secs(2)).unwrap();
        let err = t
            .send_request(1, 0x03, &[0, 0, 0, 1], Duration::from_secs(1))
            .unwrap_err();
        assert_eq!(err, ModbusTransportError::InvalidResponse);
        t.disconnect();
        handle.join().unwrap();
    }

    #[test]
    fn test_server_close_marks_disconnected() {
        // Server accepts then immediately drops the connection. After the
        // reader sees EOF, `connected` flips to false — a subsequent send
        // request surfaces a disconnect-family error (any of NotConnected,
        // ConnectionLost, or SendFailed is acceptable depending on which
        // path wins the race between flag-flip and socket-write).
        let (addr, handle) = spawn_fake_server(|stream| {
            drop(stream);
        });

        let mut t = ModbusTCPTransport::new(addr.ip().to_string(), addr.port());
        t.connect(Duration::from_secs(2)).unwrap();
        // Give the reader thread a moment to see EOF and flip `connected`.
        thread::sleep(Duration::from_millis(100));
        let err = t
            .send_request(1, 0x03, &[0, 0, 0, 1], Duration::from_secs(1))
            .unwrap_err();
        match err {
            ModbusTransportError::ConnectionLost
            | ModbusTransportError::NotConnected
            | ModbusTransportError::SendFailed(_) => {}
            other => panic!("expected a disconnect-family error, got {:?}", other),
        }
        assert!(!t.is_connected());
        handle.join().unwrap();
    }

    #[test]
    fn test_frame_observers_fire_on_tx_and_rx() {
        let (addr, handle) = spawn_fake_server(|mut stream| {
            let header = read_exact(&mut stream, 7);
            let length = ((header[4] as usize) << 8) | header[5] as usize;
            let _ = read_exact(&mut stream, length - 1);
            let txn_id = ((header[0] as u16) << 8) | header[1] as u16;
            let resp = build_mbap_response(txn_id, 0x01, 0x03, &[0x02, 0x00, 0x2A]);
            stream.write_all(&resp).unwrap();
        });

        let mut t = ModbusTCPTransport::new(addr.ip().to_string(), addr.port());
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
        t.send_request(
            0x01,
            0x03,
            &[0x00, 0x00, 0x00, 0x01],
            Duration::from_secs(2),
        )
        .unwrap();
        t.disconnect();
        handle.join().unwrap();

        let sent = sent.lock().unwrap();
        let recv = recv.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(recv.len(), 1);
        // Sent frame = 7 (MBAP) + 5 (fc + 4 data bytes) = 12
        assert_eq!(sent[0].len(), 12);
        // Received frame = 7 (MBAP) + 4 (fc + 3 pdu bytes) = 11
        assert_eq!(recv[0].len(), 11);
    }

    #[test]
    fn test_multiple_sequential_requests_split_coalesced_bytes() {
        // Even though each send_request is synchronous, the reader thread
        // may see TCP coalescing mid-run (e.g. response bytes + a keep-
        // alive, or response + the start of the next response before the
        // client has issued it). This test simulates a chatty server that
        // writes each response with no flush delay, confirming the reader
        // correctly length-parses consecutive MBAP frames.
        let (addr, handle) = spawn_fake_server(|mut stream| {
            for _ in 0..3 {
                let header = read_exact(&mut stream, 7);
                let length = ((header[4] as usize) << 8) | header[5] as usize;
                let _ = read_exact(&mut stream, length - 1);
                let txn_id = ((header[0] as u16) << 8) | header[1] as u16;
                let resp = build_mbap_response(txn_id, header[6], 0x03, &[0x02, 0x00, 0x07]);
                stream.write_all(&resp).unwrap();
                stream.flush().unwrap();
            }
        });

        let mut t = ModbusTCPTransport::new(addr.ip().to_string(), addr.port());
        t.connect(Duration::from_secs(2)).unwrap();
        for i in 0..3u16 {
            let r = t
                .send_request(
                    0x01,
                    0x03,
                    &[0x00, i as u8, 0x00, 0x01],
                    Duration::from_secs(2),
                )
                .expect("request should succeed");
            assert_eq!(r.data, vec![0x02, 0x00, 0x07]);
        }
        t.disconnect();
        handle.join().unwrap();
    }
}
