//! Test-only helpers for the Modbus stack. Gated behind `#[cfg(test)]` so
//! it never ships in release builds. Both `modbus::client::tests` and the
//! IPC tests in `lib.rs` use the `MockTransport` defined here so request
//! encoding and event emission paths can be verified without a real
//! serial port or PTY.

#![cfg(test)]

use crate::decoders::modbus_pdu;
use crate::modbus::transport::{
    FrameObserver, ModbusResponse, ModbusTransport, ModbusTransportError,
};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub type SentLog = Vec<(u8, u8, Vec<u8>)>;

/// A scripted transport that returns pre-queued responses in order and
/// records every request for later assertions. The `sent` handle is an
/// `Arc` so tests can hold a clone after the transport has been moved
/// into `Box<dyn ModbusTransport>`.
pub struct MockTransport {
    responses: Mutex<VecDeque<Result<ModbusResponse, ModbusTransportError>>>,
    sent: Arc<Mutex<SentLog>>,
    on_sent: Option<FrameObserver>,
    on_received: Option<FrameObserver>,
    connected: bool,
}

impl MockTransport {
    pub fn new(responses: Vec<Result<ModbusResponse, ModbusTransportError>>) -> Self {
        Self {
            responses: Mutex::new(responses.into_iter().collect()),
            sent: Arc::new(Mutex::new(Vec::new())),
            on_sent: None,
            on_received: None,
            connected: true,
        }
    }

    pub fn disconnected() -> Self {
        let mut m = Self::new(Vec::new());
        m.connected = false;
        m
    }

    pub fn sent_handle(&self) -> Arc<Mutex<SentLog>> {
        self.sent.clone()
    }
}

impl ModbusTransport for MockTransport {
    fn send_request(
        &mut self,
        unit_id: u8,
        function_code: u8,
        data: &[u8],
        _timeout: Duration,
    ) -> Result<ModbusResponse, ModbusTransportError> {
        self.sent
            .lock()
            .unwrap()
            .push((unit_id, function_code, data.to_vec()));

        // Reconstruct the same raw RTU frame the real transport would emit
        // so frame-log observers see realistic input.
        let mut tx_frame = vec![unit_id, function_code];
        tx_frame.extend_from_slice(data);
        let tx_crc = modbus_pdu::crc16(&tx_frame);
        tx_frame.push((tx_crc & 0xFF) as u8);
        tx_frame.push(((tx_crc >> 8) & 0xFF) as u8);
        if let Some(cb) = &self.on_sent {
            cb(&tx_frame);
        }

        let next = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Err(ModbusTransportError::Timeout));

        if let Ok(resp) = &next {
            let mut rx_frame = vec![resp.unit_id, resp.function_code];
            rx_frame.extend_from_slice(&resp.data);
            let rx_crc = modbus_pdu::crc16(&rx_frame);
            rx_frame.push((rx_crc & 0xFF) as u8);
            rx_frame.push(((rx_crc >> 8) & 0xFF) as u8);
            if let Some(cb) = &self.on_received {
                cb(&rx_frame);
            }
        }

        next
    }

    fn send_broadcast(
        &mut self,
        function_code: u8,
        data: &[u8],
    ) -> Result<(), ModbusTransportError> {
        if !self.connected {
            return Err(ModbusTransportError::NotConnected);
        }
        // Record the broadcast with unit id 0 so tests can assert it was sent,
        // and fire the TX observer — but never consume a queued response.
        self.sent
            .lock()
            .unwrap()
            .push((0, function_code, data.to_vec()));

        let mut tx_frame = vec![0, function_code];
        tx_frame.extend_from_slice(data);
        let tx_crc = modbus_pdu::crc16(&tx_frame);
        tx_frame.push((tx_crc & 0xFF) as u8);
        tx_frame.push(((tx_crc >> 8) & 0xFF) as u8);
        if let Some(cb) = &self.on_sent {
            cb(&tx_frame);
        }
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.connected
    }

    fn set_on_frame_sent(&mut self, observer: Option<FrameObserver>) {
        self.on_sent = observer;
    }

    fn set_on_frame_received(&mut self, observer: Option<FrameObserver>) {
        self.on_received = observer;
    }
}
