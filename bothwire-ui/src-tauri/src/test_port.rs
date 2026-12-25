//! A serial port in memory, for tests that need to see the bytes a session
//! sends. The `serialport` crate can't open a macOS pty, and Windows has none.

use crate::serial::{SerialConfig, SerialSession};
use serialport::{ClearBuffer, DataBits, FlowControl, Parity, Result, SerialPort, StopBits};
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Device = Arc<Mutex<dyn FnMut(&[u8]) + Send>>;

/// Records what is written, and hands it to a pretend device at once: its answer
/// arrives while the write is still going on, as a quick device's does.
#[derive(Clone)]
struct FakePort {
    sent: Arc<Mutex<Vec<u8>>>,
    device: Device,
    line: Line,
}

/// The port as the device sees it.
#[derive(Clone, Default)]
pub(crate) struct Line {
    /// What the device has said and nobody has read yet.
    pub said: Arc<Mutex<Vec<u8>>>,
    /// While set, the port has no room and a write waits.
    pub full: Arc<AtomicBool>,
    /// Set when the device is unplugged. What it said before can still be read.
    pub gone: Arc<AtomicBool>,
}

/// An open session on a [`FakePort`], and everything that is sent to it.
pub(crate) fn session(
    device: impl FnMut(&[u8]) + Send + 'static,
) -> (SerialSession, Arc<Mutex<Vec<u8>>>) {
    session_on(Line::default(), device)
}

pub(crate) fn session_on(
    line: Line,
    device: impl FnMut(&[u8]) + Send + 'static,
) -> (SerialSession, Arc<Mutex<Vec<u8>>>) {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let port = FakePort {
        sent: sent.clone(),
        device: Arc::new(Mutex::new(device)),
        line,
    };
    let session =
        SerialSession::on_port_for_test(Box::new(port), "/dev/fake", &SerialConfig::default());
    (session, sent)
}

impl Write for FakePort {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        while self.line.full.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        if self.line.gone.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if data.is_empty() {
            return Ok(0);
        }
        self.sent.lock().unwrap().extend_from_slice(data);
        (self.device.lock().unwrap())(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for FakePort {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut said = self.line.said.lock().unwrap();
        if said.is_empty() {
            drop(said);
            if self.line.gone.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            std::thread::sleep(Duration::from_millis(1));
            return Err(io::ErrorKind::TimedOut.into());
        }
        let n = said.len().min(buf.len());
        buf[..n].copy_from_slice(&said[..n]);
        said.drain(..n);
        Ok(n)
    }
}

impl SerialPort for FakePort {
    fn name(&self) -> Option<String> {
        None
    }
    fn baud_rate(&self) -> Result<u32> {
        Ok(115200)
    }
    fn data_bits(&self) -> Result<DataBits> {
        Ok(DataBits::Eight)
    }
    fn flow_control(&self) -> Result<FlowControl> {
        Ok(FlowControl::None)
    }
    fn parity(&self) -> Result<Parity> {
        Ok(Parity::None)
    }
    fn stop_bits(&self) -> Result<StopBits> {
        Ok(StopBits::One)
    }
    fn timeout(&self) -> Duration {
        Duration::ZERO
    }
    fn set_baud_rate(&mut self, _: u32) -> Result<()> {
        Ok(())
    }
    fn set_data_bits(&mut self, _: DataBits) -> Result<()> {
        Ok(())
    }
    fn set_flow_control(&mut self, _: FlowControl) -> Result<()> {
        Ok(())
    }
    fn set_parity(&mut self, _: Parity) -> Result<()> {
        Ok(())
    }
    fn set_stop_bits(&mut self, _: StopBits) -> Result<()> {
        Ok(())
    }
    fn set_timeout(&mut self, _: Duration) -> Result<()> {
        Ok(())
    }
    fn write_request_to_send(&mut self, _: bool) -> Result<()> {
        Ok(())
    }
    fn write_data_terminal_ready(&mut self, _: bool) -> Result<()> {
        Ok(())
    }
    fn read_clear_to_send(&mut self) -> Result<bool> {
        Ok(true)
    }
    fn read_data_set_ready(&mut self) -> Result<bool> {
        Ok(true)
    }
    fn read_ring_indicator(&mut self) -> Result<bool> {
        Ok(false)
    }
    fn read_carrier_detect(&mut self) -> Result<bool> {
        Ok(true)
    }
    fn bytes_to_read(&self) -> Result<u32> {
        Ok(0)
    }
    fn bytes_to_write(&self) -> Result<u32> {
        Ok(0)
    }
    fn clear(&self, _: ClearBuffer) -> Result<()> {
        Ok(())
    }
    fn try_clone(&self) -> Result<Box<dyn SerialPort>> {
        Ok(Box::new(self.clone()))
    }
    fn set_break(&self) -> Result<()> {
        Ok(())
    }
    fn clear_break(&self) -> Result<()> {
        Ok(())
    }
}
