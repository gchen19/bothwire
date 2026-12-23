use super::{
    now_millis, DecodedField, DecodedMessage, Direction, MessageColor, PerDirection,
    ProtocolDecoder,
};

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

/// What `try_parse_frame` found at the front of the buffer.
enum Parse {
    /// A complete frame, and how many bytes it and the garbage before it took.
    Frame(DecodedMessage, usize),
    /// A frame starts at this offset but has not fully arrived. Everything
    /// before the offset is garbage that can never be part of a frame.
    Pending(usize),
    /// No frame start in the buffer (a start sequence may still be completing
    /// in its last `start_bytes.len() - 1` bytes).
    NoStart,
}

/// Configurable binary frame decoder
pub struct FrameDecoder {
    format: FrameFormat,
    buffers: PerDirection<Vec<u8>>,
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
            buffers: PerDirection::default(),
        }
    }

    pub fn with_format(format: FrameFormat) -> Self {
        Self {
            format,
            buffers: PerDirection::default(),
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

    fn try_parse_frame(&self, data: &[u8], direction: Direction) -> Parse {
        let fmt = &self.format;
        let checksum_size = if fmt.checksum_type != ChecksumType::None {
            1
        } else {
            0
        };
        let length_end = fmt.length_field_offset + fmt.length_field_size;

        // Candidate frame starts are tried in order: a start whose length field
        // declares a frame shorter than its own header is line noise, not a
        // frame, so skip it and resync on the next one (gh #317).
        let mut search_from = 0;
        let (frame_start, remaining, length_value, total_frame_size) = loop {
            let Some(rest) = data.get(search_from..) else {
                return Parse::NoStart;
            };
            // An empty start sequence means frames follow back to back.
            // (`windows(0)` panics, so it can't go through the search.)
            let start_pos = if fmt.start_bytes.is_empty() {
                if rest.is_empty() {
                    return Parse::NoStart;
                }
                search_from
            } else {
                match rest
                    .windows(fmt.start_bytes.len())
                    .position(|w| w == fmt.start_bytes.as_slice())
                {
                    Some(i) => search_from + i,
                    None => return Parse::NoStart,
                }
            };
            let remaining = &data[start_pos..];

            // Need enough bytes for start + length field
            if remaining.len() < length_end {
                return Parse::Pending(start_pos);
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
                // No length field this decoder can read: nothing ever decodes.
                return Parse::NoStart;
            };

            // Calculate total frame size
            let total_frame_size = if fmt.length_includes_header {
                length_value + checksum_size
            } else {
                length_end + length_value + checksum_size
            };

            // This includes the zero-size frame (`length_includes_header`, a
            // length of 0, no checksum) that consumed nothing, so `process`
            // looped on it forever.
            if total_frame_size < length_end + checksum_size {
                search_from = start_pos + 1;
                continue;
            }
            break (start_pos, remaining, length_value, total_frame_size);
        };

        if remaining.len() < total_frame_size {
            return Parse::Pending(frame_start);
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

        Parse::Frame(msg, frame_start + total_frame_size)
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
        // Taken out while the frames in it are parsed.
        let mut buffer = std::mem::take(self.buffers.get_mut(direction));
        buffer.extend_from_slice(data);
        let mut messages = Vec::new();

        // Trim only what can never be part of a frame (gh #337): the garbage
        // before a pending frame's start, or, with no start in sight, all but
        // the tail a start sequence could still be completing in. A frame
        // whose start has been seen is kept whole however long it is, so the
        // buffer is bounded by the format's largest frame (its length field's
        // maximum plus header and checksum), not by a fixed size. The old
        // fixed trim (last `start_bytes.len() + 256` bytes once past 1 KiB)
        // cut the start off any longer frame that was still arriving.
        loop {
            match self.try_parse_frame(&buffer, direction) {
                Parse::Frame(msg, consumed) => {
                    buffer.drain(..consumed);
                    messages.push(msg);
                }
                Parse::Pending(start) => {
                    buffer.drain(..start);
                    break;
                }
                Parse::NoStart => {
                    let keep = self.format.start_bytes.len().saturating_sub(1);
                    let drop = buffer.len().saturating_sub(keep);
                    buffer.drain(..drop);
                    break;
                }
            }
        }

        *self.buffers.get_mut(direction) = buffer;
        messages
    }

    fn reset(&mut self) {
        self.buffers = PerDirection::default();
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

/// Property tests (gh #317).
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::decoders::prop_support::{assert_chunking_invariant, assert_survives};
    use crate::test_rng::{check, hex, Rng};

    const CHECKSUMS: [ChecksumType; 3] =
        [ChecksumType::None, ChecksumType::Xor, ChecksumType::Sum8];

    /// Any format the struct can express, degenerate ones included.
    fn any_format(rng: &mut Rng) -> FrameFormat {
        let start_len = rng.below(4);
        FrameFormat {
            name: "P".to_string(),
            start_bytes: rng.bytes_biased(start_len, &[0xAA, 0x55, 0x7E]),
            length_field_offset: rng.below(5),
            length_field_size: *rng.pick(&[0usize, 1, 1, 2, 2, 3]),
            length_includes_header: rng.bool(),
            big_endian: rng.bool(),
            checksum_type: *rng.pick(&CHECKSUMS),
        }
    }

    /// A format a device could actually use: a start sequence, and a length
    /// field after it.
    fn sane_format(rng: &mut Rng) -> FrameFormat {
        let start_len = rng.range(1, 3);
        FrameFormat {
            name: "P".to_string(),
            start_bytes: rng.bytes_biased(start_len, &[0xAA, 0x55, 0x7E]),
            length_field_offset: start_len + rng.below(3),
            length_field_size: rng.range(1, 2),
            length_includes_header: rng.bool(),
            big_endian: rng.bool(),
            checksum_type: *rng.pick(&CHECKSUMS),
        }
    }

    /// Encode one frame of `fmt` around `payload`. `None` if the payload is too
    /// long for the length field.
    fn encode(rng: &mut Rng, fmt: &FrameFormat, payload: &[u8]) -> Option<Vec<u8>> {
        let mut f = fmt.start_bytes.clone();
        while f.len() < fmt.length_field_offset {
            f.push(rng.byte()); // bytes between the start sequence and the length
        }
        let length_end = fmt.length_field_offset + fmt.length_field_size;
        let length = if fmt.length_includes_header {
            length_end + payload.len()
        } else {
            payload.len()
        };
        let max = if fmt.length_field_size == 1 {
            0xFF
        } else {
            0xFFFF
        };
        if length > max {
            return None;
        }
        let le = (length as u16).to_le_bytes();
        let be = (length as u16).to_be_bytes();
        match (fmt.length_field_size, fmt.big_endian) {
            (1, _) => f.push(length as u8),
            (_, true) => f.extend_from_slice(&be),
            (_, false) => f.extend_from_slice(&le),
        }
        f.extend_from_slice(payload);
        let sum = FrameDecoder::with_format(fmt.clone()).compute_checksum(&f, fmt.checksum_type);
        if fmt.checksum_type != ChecksumType::None {
            f.push(sum);
        }
        Some(f)
    }

    fn stream(rng: &mut Rng, fmt: &FrameFormat, max_payload: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..rng.below(6) {
            if rng.one_in(3) {
                let len = rng.len_upto(64);
                let favourites = fmt.start_bytes.clone();
                out.extend(rng.bytes_biased(len, &favourites));
            } else {
                let len = rng.len_upto(max_payload);
                let payload = rng.bytes(len);
                if let Some(mut f) = encode(rng, fmt, &payload) {
                    if rng.one_in(4) {
                        rng.mutate(&mut f);
                    }
                    out.extend(f);
                }
            }
        }
        out
    }

    #[test]
    fn prop_frame_arbitrary_bytes_never_panic() {
        check("prop_frame_arbitrary_bytes_never_panic", 400, |rng| {
            let fmt = if rng.bool() {
                FrameFormat::default()
            } else {
                any_format(rng)
            };
            let len = rng.len_upto(1500);
            let mut favourites = fmt.start_bytes.clone();
            favourites.extend_from_slice(&[0x00, 0x01, 0xFF]);
            let input = rng.bytes_biased(len, &favourites);
            assert_survives(rng, &mut FrameDecoder::with_format(fmt), &input);
        });
    }

    /// The default format is the one the app ships.
    #[test]
    fn prop_frame_chunking_invariance_default_format() {
        check(
            "prop_frame_chunking_invariance_default_format",
            300,
            |rng| {
                let fmt = FrameFormat::default();
                let input = stream(rng, &fmt, 255);
                // Lead with a lot of garbage now and then.
                let mut input = input;
                if rng.one_in(4) {
                    let n = rng.range(900, 1400);
                    let mut noise = rng.bytes(n);
                    noise.retain(|&b| b != 0xAA);
                    noise.extend(input);
                    input = noise;
                }
                assert_chunking_invariant(rng, &input, Direction::Rx, &|| {
                    Box::new(FrameDecoder::new())
                });
            },
        );
    }

    /// Frames longer than 257 bytes (a 2-byte length field, or bytes between
    /// the start sequence and the length) used to lose their start to the
    /// fixed 1 KiB trim while still arriving, so they decoded in one read but
    /// not byte by byte (gh #337).
    #[test]
    fn prop_frame_chunking_invariance_any_format() {
        check("prop_frame_chunking_invariance_any_format", 300, |rng| {
            let fmt = sane_format(rng);
            let mut input = stream(rng, &fmt, 700);
            if rng.bool() {
                let n = rng.range(900, 1400);
                let mut noise = rng.bytes(n);
                noise.retain(|b| !fmt.start_bytes.contains(b));
                noise.extend(input);
                input = noise;
            }
            let make = {
                let fmt = fmt.clone();
                move || Box::new(FrameDecoder::with_format(fmt.clone())) as Box<dyn ProtocolDecoder>
            };
            assert_chunking_invariant(rng, &input, Direction::Rx, &make);
        });
    }

    /// encode → decode: back-to-back frames of any sane format come out one
    /// message each, checksum valid, raw bytes intact.
    #[test]
    fn prop_frame_roundtrip() {
        check("prop_frame_roundtrip", 300, |rng| {
            let fmt = sane_format(rng);
            let mut wire = Vec::new();
            let mut frames = Vec::new();
            for _ in 0..rng.range(1, 5) {
                let len = rng.len_upto(300);
                let payload = rng.bytes(len);
                if let Some(f) = encode(rng, &fmt, &payload) {
                    wire.extend_from_slice(&f);
                    frames.push(f);
                }
            }
            let msgs = FrameDecoder::with_format(fmt.clone()).process(&wire, Direction::Rx);
            assert_eq!(msgs.len(), frames.len(), "{fmt:?}\n  wire: {}", hex(&wire));
            for (m, f) in msgs.iter().zip(&frames) {
                assert_eq!(m.color, MessageColor::Cyan, "{fmt:?}: {}", m.summary);
                let spaced: Vec<String> = f.iter().map(|b| format!("{b:02X}")).collect();
                assert_eq!(m.raw, spaced.join(" "), "{fmt:?}");
            }
        });
    }

    /// The hang the no-panic property would have hit: a zero-length frame that
    /// counts its header consumed no bytes, so `process` never returned.
    #[test]
    fn zero_length_frame_does_not_hang() {
        let fmt = FrameFormat {
            length_includes_header: true,
            ..FrameFormat::default()
        };
        let mut decoder = FrameDecoder::with_format(fmt);
        // AA 00 is bogus; the real frame after it (length 3 = AA 03 + 1 byte)
        // still decodes.
        let msgs = decoder.process(&[0xAA, 0x00, 0xAA, 0x03, 0x42], Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].raw, "AA 03 42");
    }

    /// The #337 repro: a 503-byte frame behind 600 bytes of garbage, fed byte
    /// by byte, used to lose its start to the trim once the buffer passed 1 KiB.
    #[test]
    fn long_frame_survives_garbage_and_bytewise_reads() {
        let fmt = FrameFormat {
            length_field_size: 2,
            ..FrameFormat::default()
        };
        let mut input = vec![0x00; 600];
        input.extend_from_slice(&[0xAA, 0x01, 0xF4]);
        input.extend([0x42; 500]);
        let mut decoder = FrameDecoder::with_format(fmt);
        let msgs: Vec<_> = input
            .iter()
            .flat_map(|b| decoder.process(std::slice::from_ref(b), Direction::Rx))
            .collect();
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].summary.contains("503 bytes"), "{}", msgs[0].summary);
    }

    /// Memory stays bounded: garbage with no start sequence is not kept, and a
    /// pending frame holds at most one frame's worth.
    #[test]
    fn buffer_is_bounded_by_the_largest_frame() {
        let fmt = FrameFormat {
            start_bytes: vec![0xAA, 0x55],
            length_field_offset: 2,
            ..FrameFormat::default()
        };
        let mut decoder = FrameDecoder::with_format(fmt);
        for _ in 0..100 {
            decoder.process(&[0x00; 1000], Direction::Rx);
        }
        // Only the tail a start sequence could still be completing in.
        assert_eq!(decoder.buffers.rx, [0x00]);

        // A trailing `AA` might be the first half of the next start sequence.
        decoder.process(&[0x01, 0xAA], Direction::Rx);
        assert_eq!(decoder.buffers.rx, [0xAA]);

        // A frame declaring 255 payload bytes keeps garbage out but itself in.
        decoder.process(&[0x55, 0xFF], Direction::Rx);
        decoder.process(&[0x11; 200], Direction::Rx);
        assert_eq!(decoder.buffers.rx.len(), 3 + 200); // AA 55 FF + payload so far
        let msgs = decoder.process(&[0x00; 1000], Direction::Rx); // completes it, then garbage
        assert_eq!(msgs.len(), 1);
        assert_eq!(decoder.buffers.rx, [0x00]);

        // A format whose length field cannot be read decodes nothing and
        // keeps nothing.
        let bad = FrameFormat {
            length_field_size: 3,
            ..FrameFormat::default()
        };
        let mut decoder = FrameDecoder::with_format(bad);
        for _ in 0..10 {
            assert!(decoder.process(&[0xAA; 1000], Direction::Rx).is_empty());
        }
        assert!(decoder.buffers.rx.is_empty());
    }

    #[test]
    fn empty_start_bytes_do_not_panic() {
        let fmt = FrameFormat {
            start_bytes: Vec::new(),
            length_field_offset: 0,
            ..FrameFormat::default()
        };
        let msgs = FrameDecoder::with_format(fmt).process(&[0x01, 0x42, 0x00], Direction::Rx);
        assert_eq!(msgs.len(), 2); // [01 42] then the empty frame [00]
    }
}
