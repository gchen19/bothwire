//! Modbus TCP server (MBAP framing).
//!
//! Accepts connections on the configured address, reads MBAP-framed
//! requests, routes each request PDU through `dispatcher::dispatch_pdu`
//! against a shared `DataTable`, and writes MBAP-framed responses back.
//!
//! Runs on a dedicated accept thread with per-connection reader threads.
//! `stop()` signals all threads to exit; the accept thread closes the
//! listener, and reader threads exit naturally once their socket closes
//! or the next short-read-timeout tick lets them see the stop flag.

use super::data_table::DataTable;
use super::dispatcher::dispatch_pdu;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Direction of an observed frame, relative to the server: a `Request` is a
/// frame received from a client, a `Response` is a frame the server sent back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservedDirection {
    Request,
    Response,
}

/// Callback invoked once per request received and once per response sent.
/// Useful for logging and for tests to assert which frames flowed. Receives
/// the direction plus the raw MBAP frame (7-byte header + PDU).
pub type FrameObserver = Box<dyn Fn(ObservedDirection, &[u8]) + Send + Sync>;

/// Back-compat alias for callers that only care about the frame bytes. New
/// code should prefer [`FrameObserver`], which also reports direction.
pub type RequestObserver = FrameObserver;

/// Handle to a running Modbus TCP server. Drop the handle to stop the
/// server (alternatively call `stop()` explicitly).
pub struct ModbusTcpServer {
    bound_addr: SocketAddr,
    table: DataTable,
    running: Arc<AtomicBool>,
    connection_count: Arc<AtomicU64>,
    request_count: Arc<AtomicU64>,
    accept_thread: Mutex<Option<JoinHandle<()>>>,
}

impl ModbusTcpServer {
    /// Bind to `addr` and start serving. Returns a handle with the
    /// actually-bound address (useful when port 0 asks the kernel to
    /// pick a free port).
    pub fn start(
        addr: impl std::net::ToSocketAddrs,
        table: DataTable,
        observer: Option<FrameObserver>,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind(addr)?;
        let bound_addr = listener.local_addr()?;
        // Short accept timeout so the accept loop can notice `running=false`
        // promptly when `stop()` is called. Linux TcpListener has no
        // accept_timeout, but `set_nonblocking` with a small poll loop
        // achieves the same outcome.
        listener.set_nonblocking(true)?;

        let running = Arc::new(AtomicBool::new(true));
        let connection_count = Arc::new(AtomicU64::new(0));
        let request_count = Arc::new(AtomicU64::new(0));
        let observer = Arc::new(observer);

        let accept_running = running.clone();
        let accept_table = table.clone();
        let accept_conns = connection_count.clone();
        let accept_reqs = request_count.clone();
        let accept_observer = observer.clone();
        let accept_thread = thread::spawn(move || {
            accept_loop(
                listener,
                accept_running,
                accept_table,
                accept_conns,
                accept_reqs,
                accept_observer,
            );
        });

        Ok(Self {
            bound_addr,
            table,
            running,
            connection_count,
            request_count,
            accept_thread: Mutex::new(Some(accept_thread)),
        })
    }

    /// The address the server is actually bound to. Differs from the
    /// address passed to `start` when port 0 was requested.
    pub fn local_addr(&self) -> SocketAddr {
        self.bound_addr
    }

    /// The shared `DataTable` — clone if you want to seed from outside.
    pub fn data_table(&self) -> &DataTable {
        &self.table
    }

    /// Count of connections ever accepted (not currently open).
    pub fn connection_count(&self) -> u64 {
        self.connection_count.load(Ordering::Relaxed)
    }

    /// Count of requests handled across all connections.
    pub fn request_count(&self) -> u64 {
        self.request_count.load(Ordering::Relaxed)
    }

    /// Whether the server is still accepting connections (i.e. `stop()` has
    /// not been called).
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    /// Signal the server to stop accepting new connections and close the
    /// listener. Per-connection threads exit when their socket closes.
    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(handle) = self.accept_thread.lock().unwrap().take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ModbusTcpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept_loop(
    listener: TcpListener,
    running: Arc<AtomicBool>,
    table: DataTable,
    conn_count: Arc<AtomicU64>,
    req_count: Arc<AtomicU64>,
    observer: Arc<Option<FrameObserver>>,
) {
    while running.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                conn_count.fetch_add(1, Ordering::Relaxed);
                let table = table.clone();
                let running = running.clone();
                let req_count = req_count.clone();
                let observer = observer.clone();
                thread::spawn(move || {
                    handle_connection(stream, running, table, req_count, observer);
                });
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(_) => break,
        }
    }
}

fn handle_connection(
    mut stream: TcpStream,
    running: Arc<AtomicBool>,
    table: DataTable,
    req_count: Arc<AtomicU64>,
    observer: Arc<Option<FrameObserver>>,
) {
    // Short read timeout so the handler can notice `running=false`.
    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));

    let mut buffer: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 512];

    while running.load(Ordering::Relaxed) {
        match stream.read(&mut tmp) {
            Ok(0) => return, // client closed
            Ok(n) => buffer.extend_from_slice(&tmp[..n]),
            Err(ref e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(_) => return,
        }

        // Reassemble zero or more complete MBAP frames.
        loop {
            if buffer.len() < 7 {
                break;
            }
            let length = u16::from_be_bytes([buffer[4], buffer[5]]) as usize;
            let total = 6 + length;
            if buffer.len() < total {
                break;
            }
            let frame: Vec<u8> = buffer.drain(..total).collect();

            if let Some(cb) = observer.as_ref() {
                cb(ObservedDirection::Request, &frame);
            }

            // MBAP: [txn_hi txn_lo proto_hi proto_lo len_hi len_lo unit_id] [pdu...]
            let txn_hi = frame[0];
            let txn_lo = frame[1];
            let protocol_id = u16::from_be_bytes([frame[2], frame[3]]);
            if protocol_id != 0 {
                // Ignore non-Modbus frames rather than crashing the connection.
                continue;
            }
            let unit_id = frame[6];
            let pdu = &frame[7..total];

            let response_pdu = dispatch_pdu(&table, pdu);
            req_count.fetch_add(1, Ordering::Relaxed);

            // Build MBAP response: len = unit_id + response_pdu.
            let resp_len = (response_pdu.len() + 1) as u16;
            let mut resp = Vec::with_capacity(7 + response_pdu.len());
            resp.push(txn_hi);
            resp.push(txn_lo);
            resp.push(0x00); // protocol id
            resp.push(0x00);
            resp.push((resp_len >> 8) as u8);
            resp.push((resp_len & 0xFF) as u8);
            resp.push(unit_id);
            resp.extend_from_slice(&response_pdu);

            if let Some(cb) = observer.as_ref() {
                cb(ObservedDirection::Response, &resp);
            }

            if stream.write_all(&resp).is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modbus::client::{ModbusClient, TransportKind};
    use crate::modbus::tcp_transport::ModbusTCPTransport;
    use std::sync::Arc;

    fn start_local_server() -> ModbusTcpServer {
        ModbusTcpServer::start("127.0.0.1:0", DataTable::new(), None).unwrap()
    }

    fn connected_client(server: &ModbusTcpServer) -> Arc<ModbusClient> {
        let addr = server.local_addr();
        let transport = ModbusTCPTransport::new(addr.ip().to_string(), addr.port());
        transport.connect(Duration::from_secs(2)).unwrap();
        let c = ModbusClient::new(Box::new(transport), TransportKind::Tcp);
        c.set_timeout(Duration::from_secs(2));
        c.set_retries(0);
        c
    }

    #[test]
    fn server_binds_and_reports_local_addr() {
        let server = start_local_server();
        assert!(server.local_addr().port() > 0);
    }

    #[test]
    fn fc03_roundtrip_through_our_own_client() {
        let server = start_local_server();
        server.data_table().write_holding(100, &[0x1234, 0x5678]);

        let c = connected_client(&server);
        let regs = c.read_holding_registers(1, 100, 2).unwrap();
        let raws: Vec<u16> = regs.iter().map(|r| r.raw_value).collect();
        assert_eq!(raws, vec![0x1234, 0x5678]);
    }

    #[test]
    fn fc06_write_visible_via_fc03_roundtrip() {
        let server = start_local_server();
        let c = connected_client(&server);
        c.write_single_register(1, 50, 0xBEEF).unwrap();
        let regs = c.read_holding_registers(1, 50, 1).unwrap();
        assert_eq!(regs[0].raw_value, 0xBEEF);
    }

    #[test]
    fn fc05_write_visible_via_fc01_roundtrip() {
        let server = start_local_server();
        let c = connected_client(&server);
        c.write_single_coil(1, 10, true).unwrap();
        let coils = c.read_coils(1, 10, 1).unwrap();
        assert_eq!(coils, vec![true]);
    }

    #[test]
    fn fc10_then_fc03_roundtrip() {
        let server = start_local_server();
        let c = connected_client(&server);
        let values = vec![0x0001, 0x0002, 0xCAFE, 0xBABE];
        c.write_multiple_registers(1, 200, &values).unwrap();
        let regs = c.read_holding_registers(1, 200, 4).unwrap();
        let raws: Vec<u16> = regs.iter().map(|r| r.raw_value).collect();
        assert_eq!(raws, values);
    }

    #[test]
    fn fc0f_then_fc01_roundtrip() {
        let server = start_local_server();
        let c = connected_client(&server);
        let pattern = vec![true, false, true, true, false, false, true, false];
        c.write_multiple_coils(1, 300, &pattern).unwrap();
        let bits = c.read_coils(1, 300, 8).unwrap();
        assert_eq!(bits, pattern);
    }

    #[test]
    fn out_of_range_read_produces_illegal_address_exception() {
        let server = start_local_server();
        let c = connected_client(&server);
        // Ask for 5 registers starting at 0xFFFE → overflows 16-bit space.
        let err = c
            .read_holding_registers(1, 0xFFFE, 5)
            .expect_err("should be exception");
        let s = err.to_string();
        assert!(
            s.to_lowercase().contains("illegal") || s.contains("0x02"),
            "expected illegal-address exception, got: {}",
            s
        );
    }

    #[test]
    fn connection_and_request_counts_increment() {
        let server = start_local_server();
        let c = connected_client(&server);
        c.read_holding_registers(1, 0, 1).unwrap();
        c.read_holding_registers(1, 1, 1).unwrap();
        drop(c);
        // Give the server thread a moment to update counters.
        thread::sleep(Duration::from_millis(50));
        assert!(server.connection_count() >= 1);
        assert!(server.request_count() >= 2);
    }

    #[test]
    fn frame_observer_receives_request_and_response_frames() {
        type Observed = Vec<(ObservedDirection, Vec<u8>)>;
        let observed: Arc<Mutex<Observed>> = Arc::new(Mutex::new(Vec::new()));
        let observed_clone = observed.clone();
        let server = ModbusTcpServer::start(
            "127.0.0.1:0",
            DataTable::new(),
            Some(Box::new(move |dir, frame| {
                observed_clone.lock().unwrap().push((dir, frame.to_vec()));
            })),
        )
        .unwrap();

        let c = connected_client(&server);
        c.read_holding_registers(1, 0, 3).unwrap();
        drop(c);
        thread::sleep(Duration::from_millis(50));

        let frames = observed.lock().unwrap();
        // One request frame in, one response frame out.
        let requests: Vec<_> = frames
            .iter()
            .filter(|(d, _)| *d == ObservedDirection::Request)
            .collect();
        let responses: Vec<_> = frames
            .iter()
            .filter(|(d, _)| *d == ObservedDirection::Response)
            .collect();
        assert_eq!(requests.len(), 1);
        assert_eq!(responses.len(), 1);
        // Request: MBAP header (7) + FC03 request PDU (5) = 12 bytes.
        assert_eq!(requests[0].1.len(), 12);
        assert_eq!(requests[0].1[7], 0x03); // function code
                                            // Response: MBAP header (7) + FC03 response PDU (2 + 6 data) = 15 bytes.
        assert_eq!(responses[0].1[7], 0x03);
    }

    #[test]
    fn server_stops_cleanly_and_rejects_new_connections() {
        let server = start_local_server();
        let addr = server.local_addr();
        server.stop();
        // After stop, attempting to connect should fail. Give the OS a
        // moment to actually tear down the listener.
        thread::sleep(Duration::from_millis(100));
        let attempt = TcpStream::connect_timeout(&addr, Duration::from_millis(200));
        assert!(attempt.is_err(), "connect to stopped server should fail");
    }

    #[test]
    fn two_parallel_clients_both_get_correct_responses() {
        let server = start_local_server();
        server.data_table().write_holding(0, &[0xAA, 0xBB, 0xCC]);
        let addr = server.local_addr();

        let t1 = thread::spawn(move || {
            let t = ModbusTCPTransport::new(addr.ip().to_string(), addr.port());
            t.connect(Duration::from_secs(2)).unwrap();
            let c = ModbusClient::new(Box::new(t), TransportKind::Tcp);
            c.set_timeout(Duration::from_secs(2));
            let r = c.read_holding_registers(1, 0, 3).unwrap();
            r.iter().map(|r| r.raw_value).collect::<Vec<u16>>()
        });
        let t2 = thread::spawn(move || {
            let t = ModbusTCPTransport::new(addr.ip().to_string(), addr.port());
            t.connect(Duration::from_secs(2)).unwrap();
            let c = ModbusClient::new(Box::new(t), TransportKind::Tcp);
            c.set_timeout(Duration::from_secs(2));
            let r = c.read_holding_registers(1, 0, 3).unwrap();
            r.iter().map(|r| r.raw_value).collect::<Vec<u16>>()
        });
        assert_eq!(t1.join().unwrap(), vec![0xAA, 0xBB, 0xCC]);
        assert_eq!(t2.join().unwrap(), vec![0xAA, 0xBB, 0xCC]);
    }
}
