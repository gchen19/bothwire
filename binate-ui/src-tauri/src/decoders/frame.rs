use super::{now_millis, DecodedField, DecodedMessage, Direction, MessageColor, ProtocolDecoder};

/// Checksum type for frame validation
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChecksumType {
    None,
    Xor,
    Sum8,
}

/// Configuration for a binary frame format
#[derive(Debug, Clone)]
pub struct FrameFormat {
    pub name: String,
    pub start_bytes: Vec<u8>,
    pub length_field_offset: usize,
    pub length_field_size: usize, // 1 or 2 bytes
    pub length_includes_header: bool,
    pub big_endian: bool,
    pub checksum_type: ChecksumType,
}

impl Default for FrameFormat {
    fn default() -> Self {
        Self {
            name: "Frame".to_string(),
            start_bytes: vec![0xAA],
            length_field_offset: 1,
            length_field_size: 1,
            length_includes_header: false,
            big_endian: true,
            checksum_type: ChecksumType::None,
        }
    }
}

/// Configurable binary frame decoder
pub struct FrameDecoder {
    format: FrameFormat,
    buffer: Vec<u8>,
}

impl Default for FrameDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameDecoder {
    pub fn new() -> Self {
        Self {
            format: FrameFormat::default(),
            buffer: Vec::new(),
        }
    }

    pub fn with_format(format: FrameFormat) -> Self {
        Self {
            format,
            buffer: Vec::new(),
        }
    }

    /// Compute checksum over data
    pub fn compute_checksum(&self, data: &[u8], checksum_type: ChecksumType) -> u8 {
        match checksum_type {
            ChecksumType::None => 0,
            ChecksumType::Xor => {
                let mut result: u8 = 0;
                for &b in data {
                    result ^= b;
                }
                result
            }
            ChecksumType::Sum8 => {
                let mut result: u8 = 0;
                for &b in data {
                    result = result.wrapping_add(b);
                }
                result
            }
        }
    }

    fn try_parse_frame(
        &self,
        data: &[u8],
        direction: Direction,
    ) -> Option<(DecodedMessage, usize)> {
        let fmt = &self.format;

        // Find start bytes
        let start_pos = data
            .windows(fmt.start_bytes.len())
            .position(|w| w == fmt.start_bytes.as_slice())?;

        let frame_start = start_pos;
        let remaining = &data[frame_start..];

        // Need enough bytes for start + length field
        let length_end = fmt.length_field_offset + fmt.length_field_size;
        if remaining.len() < length_end {
            return None;
        }

        // Read length field
        let length_value = if fmt.length_field_size == 1 {
            remaining[fmt.length_field_offset] as usize
        } else if fmt.length_field_size == 2 {
            if fmt.big_endian {
                (remaining[fmt.length_field_offset] as usize) << 8
                    | remaining[fmt.length_field_offset + 1] as usize
            } else {
                remaining[fmt.length_field_offset] as usize
                    | (remaining[fmt.length_field_offset + 1] as usize) << 8
            }
        } else {
            return None;
        };

        // Calculate total frame size
        let checksum_size = if fmt.checksum_type != ChecksumType::None {
            1
        } else {
            0
        };

        let total_frame_size = if fmt.length_includes_header {
            length_value + checksum_size
        } else {
            length_end + length_value + checksum_size
        };

        if remaining.len() < total_frame_size {
            return None; // Incomplete
        }

        let frame_data = &remaining[..total_frame_size];

        // Validate checksum if applicable
        let (color, checksum_valid) = if fmt.checksum_type != ChecksumType::None {
            let data_to_check = &frame_data[..total_frame_size - 1];
            let expected = frame_data[total_frame_size - 1];
            let computed = self.compute_checksum(data_to_check, fmt.checksum_type);
            if computed == expected {
                (MessageColor::Cyan, true)
            } else {
                (MessageColor::Red, false)
            }
        } else {
            (MessageColor::Cyan, true)
        };

        let summary = if checksum_valid {
            format!("[{}] Frame: {} bytes", fmt.name, total_frame_size)
        } else {
            format!(
                "[{}] Frame: {} bytes — BAD CHECKSUM",
                fmt.name, total_frame_size
            )
        };

        let raw = frame_data
            .iter()
            .map(|b| format!("{:02X}", b))
            .collect::<Vec<_>>()
            .join(" ");

        let mut fields = Vec::new();
        fields.push(DecodedField {
            name: "Length".to_string(),
            value: format!("{}", length_value),
        });
        fields.push(DecodedField {
            name: "Frame Size".to_string(),
            value: format!("{} bytes", total_frame_size),
        });

        if fmt.checksum_type != ChecksumType::None {
            fields.push(DecodedField {
                name: "Checksum".to_string(),
                value: if checksum_valid {
                    "Valid".to_string()
                } else {
                    "INVALID".to_string()
                },
            });
        }

        let msg = DecodedMessage {
            decoder_name: format!("{} Decoder", fmt.name),
            summary,
            raw,
            fields,
            direction,
            timestamp: now_millis(),
            color,
        };

        Some((msg, frame_start + total_frame_size))
    }
}

impl ProtocolDecoder for FrameDecoder {
    fn name(&self) -> &str {
        "Frame Decoder"
    }

    fn id(&self) -> &str {
        "frame-decoder"
    }

    fn process(&mut self, data: &[u8], direction: Direction) -> Vec<DecodedMessage> {
        self.buffer.extend_from_slice(data);
        let mut messages = Vec::new();

        while let Some((msg, consumed)) = self.try_parse_frame(&self.buffer.clone(), direction) {
            self.buffer.drain(..consumed);
            messages.push(msg);
        }

        // If buffer is too large without finding start bytes, trim garbage
        if self.buffer.len() > 1024 {
            // Keep only last portion that might contain start of a frame
            let keep = self.format.start_bytes.len() + 256;
            if self.buffer.len() > keep {
                let drain = self.buffer.len() - keep;
                self.buffer.drain(..drain);
            }
        }

        messages
    }

    fn reset(&mut self) {
        self.buffer.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_frame_start_bytes() {
        let format = FrameFormat {
            name: "Test".to_string(),
            start_bytes: vec![0xAA, 0x55],
            length_field_offset: 2,
            length_field_size: 1,
            length_includes_header: false,
            big_endian: true,
            checksum_type: ChecksumType::None,
        };
        let mut decoder = FrameDecoder::with_format(format);
        let data = [0xAA, 0x55, 0x03, 0x01, 0x02, 0x03];
        let msgs = decoder.process(&data, Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].summary.contains("6 bytes"));
    }

    #[test]
    fn test_frame_xor_checksum_valid() {
        let format = FrameFormat {
            name: "XOR".to_string(),
            start_bytes: vec![0xAA],
            length_field_offset: 1,
            length_field_size: 1,
            length_includes_header: false,
            big_endian: true,
            checksum_type: ChecksumType::Xor,
        };
        let mut decoder = FrameDecoder::with_format(format);

        let payload: [u8; 4] = [0xAA, 0x02, 0x10, 0x20];
        let mut xor: u8 = 0;
        for &b in &payload {
            xor ^= b;
        }
        let mut frame = payload.to_vec();
        frame.push(xor);

        let msgs = decoder.process(&frame, Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Cyan);
    }

    #[test]
    fn test_frame_xor_checksum_invalid() {
        let format = FrameFormat {
            name: "XOR".to_string(),
            start_bytes: vec![0xAA],
            length_field_offset: 1,
            length_field_size: 1,
            length_includes_header: false,
            big_endian: true,
            checksum_type: ChecksumType::Xor,
        };
        let mut decoder = FrameDecoder::with_format(format);
        let frame = [0xAA, 0x02, 0x10, 0x20, 0xFF]; // Bad checksum
        let msgs = decoder.process(&frame, Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Red);
        assert!(msgs[0].summary.contains("BAD CHECKSUM"));
    }

    #[test]
    fn test_frame_sum8_checksum_valid() {
        let format = FrameFormat {
            name: "Sum8".to_string(),
            start_bytes: vec![0xBB],
            length_field_offset: 1,
            length_field_size: 1,
            length_includes_header: false,
            big_endian: true,
            checksum_type: ChecksumType::Sum8,
        };
        let mut decoder = FrameDecoder::with_format(format);

        let payload: [u8; 3] = [0xBB, 0x01, 0x42];
        let mut sum: u8 = 0;
        for &b in &payload {
            sum = sum.wrapping_add(b);
        }
        let mut frame = payload.to_vec();
        frame.push(sum);

        let msgs = decoder.process(&frame, Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Cyan);
    }

    #[test]
    fn test_frame_length_field_big_endian() {
        let format = FrameFormat {
            name: "BigEndian".to_string(),
            start_bytes: vec![0xCC],
            length_field_offset: 1,
            length_field_size: 2,
            length_includes_header: false,
            big_endian: true,
            checksum_type: ChecksumType::None,
        };
        let mut decoder = FrameDecoder::with_format(format);
        let data = [0xCC, 0x00, 0x03, 0x01, 0x02, 0x03];
        let msgs = decoder.process(&data, Direction::Rx);
        assert_eq!(msgs.len(), 1);
    }

    #[test]
    fn test_frame_length_field_little_endian() {
        let format = FrameFormat {
            name: "LittleEndian".to_string(),
            start_bytes: vec![0xCC],
            length_field_offset: 1,
            length_field_size: 2,
            length_includes_header: false,
            big_endian: false,
            checksum_type: ChecksumType::None,
        };
        let mut decoder = FrameDecoder::with_format(format);
        let data = [0xCC, 0x03, 0x00, 0x01, 0x02, 0x03];
        let msgs = decoder.process(&data, Direction::Rx);
        assert_eq!(msgs.len(), 1);
    }

    #[test]
    fn test_frame_incomplete_buffered() {
        let format = FrameFormat {
            name: "Test".to_string(),
            start_bytes: vec![0xAA, 0x55],
            length_field_offset: 2,
            length_field_size: 1,
            length_includes_header: false,
            big_endian: true,
            checksum_type: ChecksumType::None,
        };
        let mut decoder = FrameDecoder::with_format(format);

        let msgs1 = decoder.process(&[0xAA, 0x55, 0x03, 0x01], Direction::Rx);
        assert!(msgs1.is_empty(), "Incomplete frame should be buffered");

        let msgs2 = decoder.process(&[0x02, 0x03], Direction::Rx);
        assert_eq!(msgs2.len(), 1);
    }

    #[test]
    fn test_frame_garbage_before_frame() {
        let format = FrameFormat {
            name: "Test".to_string(),
            start_bytes: vec![0xAA, 0x55],
            length_field_offset: 2,
            length_field_size: 1,
            length_includes_header: false,
            big_endian: true,
            checksum_type: ChecksumType::None,
        };
        let mut decoder = FrameDecoder::with_format(format);

        let mut data = vec![0xFF, 0xFE, 0xFD]; // garbage
        data.extend_from_slice(&[0xAA, 0x55, 0x02, 0x10, 0x20]); // valid frame
        let msgs = decoder.process(&data, Direction::Rx);
        assert_eq!(msgs.len(), 1);
    }

    #[test]
    fn test_frame_multiple_in_one_chunk() {
        let format = FrameFormat {
            name: "Test".to_string(),
            start_bytes: vec![0xAA],
            length_field_offset: 1,
            length_field_size: 1,
            length_includes_header: false,
            big_endian: true,
            checksum_type: ChecksumType::None,
        };
        let mut decoder = FrameDecoder::with_format(format);
        let data = [0xAA, 0x01, 0x42, 0xAA, 0x01, 0x43];
        let msgs = decoder.process(&data, Direction::Rx);
        assert_eq!(msgs.len(), 2);
    }

    #[test]
    fn test_compute_checksum_xor() {
        let decoder = FrameDecoder::new();
        let data = [0x01, 0x02, 0x03];
        assert_eq!(
            decoder.compute_checksum(&data, ChecksumType::Xor),
            0x01 ^ 0x02 ^ 0x03
        );
    }

    #[test]
    fn test_compute_checksum_sum8() {
        let decoder = FrameDecoder::new();
        let data = [0x80u8, 0x80, 0x80];
        // 0x80 + 0x80 + 0x80 = 0x180, truncated to 0x80
        assert_eq!(decoder.compute_checksum(&data, ChecksumType::Sum8), 0x80);
    }

    #[test]
    fn test_frame_reset_clears_buffer() {
        let format = FrameFormat {
            name: "Test".to_string(),
            start_bytes: vec![0xAA],
            length_field_offset: 1,
            length_field_size: 1,
            length_includes_header: false,
            big_endian: true,
            checksum_type: ChecksumType::None,
        };
        let mut decoder = FrameDecoder::with_format(format);

        decoder.process(&[0xAA, 0x05, 0x01], Direction::Rx);
        decoder.reset();

        let msgs = decoder.process(&[0xAA, 0x01, 0x42], Direction::Rx);
        assert_eq!(msgs.len(), 1);
    }

    #[test]
    fn test_frame_direction_preserved() {
        let format = FrameFormat {
            name: "Test".to_string(),
            start_bytes: vec![0xAA],
            length_field_offset: 1,
            length_field_size: 1,
            length_includes_header: false,
            big_endian: true,
            checksum_type: ChecksumType::None,
        };
        let mut decoder = FrameDecoder::with_format(format);
        let msgs = decoder.process(&[0xAA, 0x01, 0x42], Direction::Tx);
        assert_eq!(msgs[0].direction, Direction::Tx);
    }

    #[test]
    fn test_frame_metadata() {
        let decoder = FrameDecoder::new();
        assert!(decoder.name().contains("Frame"));
        assert!(decoder.id().starts_with("frame-"));
    }
}
