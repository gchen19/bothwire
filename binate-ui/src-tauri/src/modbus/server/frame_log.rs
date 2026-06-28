//! Turns server-side MBAP frames into `ModbusFrameLogEntry` records so the
//! simulator's request/response traffic can be surfaced in the same frame-log
//! UI used by the Modbus client.
//!
//! The TCP server hands raw MBAP frames (7-byte header + PDU) to a
//! [`FrameObserver`](super::tcp_server::FrameObserver) along with a direction.
//! We strip the MBAP header, parse the PDU via the shared `modbus_pdu` helpers
//! (the same ones the client's frame log uses), and tag the entry so the UI can
//! colour requests vs responses vs exceptions consistently.

use super::tcp_server::ObservedDirection;
use crate::decoders::modbus_pdu;
use crate::modbus::client::{FrameColor, FrameDirection, ModbusFrameLogEntry};
use std::time::SystemTime;

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Parse a server-observed MBAP frame into a frame-log entry, or `None` if the
/// frame is too short to contain a valid MBAP header + function code.
///
/// `direction` is relative to the *server*: a `Request` was received from a
/// client (logged as `Rx`), a `Response` was sent back (logged as `Tx`).
pub fn mbap_frame_to_log_entry(
    direction: ObservedDirection,
    frame: &[u8],
) -> Option<ModbusFrameLogEntry> {
    // MBAP header is 7 bytes; we need at least the function-code byte after it.
    if frame.len() < 8 {
        return None;
    }
    let unit_id = frame[6];
    let pdu = &frame[7..];
    let fc = pdu[0];
    let pdu_data = &pdu[1..];

    let is_response = matches!(direction, ObservedDirection::Response);
    let fields = modbus_pdu::parse_pdu_fields(unit_id, fc, pdu_data, is_response);

    let color = if fc & 0x80 != 0 {
        FrameColor::Yellow
    } else if is_response {
        FrameColor::Green
    } else {
        FrameColor::Cyan
    };

    let summary = format!(
        "[{}] {} {}",
        unit_id,
        modbus_pdu::function_code_name(fc),
        if is_response { "Response" } else { "Request" }
    );

    // Map server-relative direction to the log's Tx/Rx convention: the server
    // receives requests (Rx) and transmits responses (Tx).
    let log_direction = match direction {
        ObservedDirection::Request => FrameDirection::Rx,
        ObservedDirection::Response => FrameDirection::Tx,
    };

    Some(ModbusFrameLogEntry {
        timestamp: now_millis(),
        direction: log_direction,
        raw_bytes: frame.to_vec(),
        summary,
        fields,
        color,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // FC03 request: txn=0001 proto=0000 len=0006 unit=01 | fc=03 addr=0064 qty=0003
    fn fc03_request() -> Vec<u8> {
        vec![
            0x00, 0x01, 0x00, 0x00, 0x00, 0x06, 0x01, 0x03, 0x00, 0x64, 0x00, 0x03,
        ]
    }

    // FC03 response: ... unit=01 | fc=03 bytecount=06 | 0x1234 0x5678 0x9ABC
    fn fc03_response() -> Vec<u8> {
        vec![
            0x00, 0x01, 0x00, 0x00, 0x00, 0x09, 0x01, 0x03, 0x06, 0x12, 0x34, 0x56, 0x78, 0x9A,
            0xBC,
        ]
    }

    #[test]
    fn request_frame_parses_as_rx_cyan() {
        let entry =
            mbap_frame_to_log_entry(ObservedDirection::Request, &fc03_request()).unwrap();
        assert_eq!(entry.direction, FrameDirection::Rx);
        assert_eq!(entry.color, FrameColor::Cyan);
        assert!(entry.summary.contains("Request"));
        assert!(entry.summary.contains("[1]"));
        assert_eq!(entry.raw_bytes, fc03_request());
        // Unit ID + Function Code fields always present.
        assert!(entry.fields.iter().any(|f| f.name == "Function Code"));
    }

    #[test]
    fn response_frame_parses_as_tx_green() {
        let entry =
            mbap_frame_to_log_entry(ObservedDirection::Response, &fc03_response()).unwrap();
        assert_eq!(entry.direction, FrameDirection::Tx);
        assert_eq!(entry.color, FrameColor::Green);
        assert!(entry.summary.contains("Response"));
    }

    #[test]
    fn exception_response_is_yellow() {
        // unit=01 | fc=0x83 (exception) | exc=0x02 (illegal data address)
        let frame = vec![0x00, 0x01, 0x00, 0x00, 0x00, 0x03, 0x01, 0x83, 0x02];
        let entry = mbap_frame_to_log_entry(ObservedDirection::Response, &frame).unwrap();
        assert_eq!(entry.color, FrameColor::Yellow);
        assert!(entry
            .fields
            .iter()
            .any(|f| f.name == "Exception Code"));
    }

    #[test]
    fn short_frame_returns_none() {
        // Only a 7-byte MBAP header, no PDU.
        let frame = vec![0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x01];
        assert!(mbap_frame_to_log_entry(ObservedDirection::Request, &frame).is_none());
        assert!(mbap_frame_to_log_entry(ObservedDirection::Request, &[]).is_none());
    }
}
