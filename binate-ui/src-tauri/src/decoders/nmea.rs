use super::{now_millis, DecodedField, DecodedMessage, Direction, MessageColor, ProtocolDecoder};

/// NMEA 0183 decoder — parses GPS/GNSS sentences with checksum validation
pub struct NMEADecoder {
    buffer: Vec<u8>,
}

/// Known field names for common NMEA sentence types
fn gpgga_field_names() -> &'static [&'static str] {
    &[
        "Time",
        "Latitude",
        "N/S",
        "Longitude",
        "E/W",
        "Fix Quality",
        "Satellites",
        "HDOP",
        "Altitude",
        "Alt Unit",
        "Geoid Sep",
        "Geoid Unit",
        "DGPS Age",
        "DGPS Station",
    ]
}

fn gprmc_field_names() -> &'static [&'static str] {
    &[
        "Time",
        "Status",
        "Latitude",
        "N/S",
        "Longitude",
        "E/W",
        "Speed",
        "Course",
        "Date",
        "Mag Var",
        "Var Dir",
    ]
}

fn field_names_for_sentence(sentence_type: &str) -> Option<&'static [&'static str]> {
    match sentence_type {
        "GPGGA" => Some(gpgga_field_names()),
        "GPRMC" => Some(gprmc_field_names()),
        _ => None,
    }
}

impl Default for NMEADecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl NMEADecoder {
    pub fn new() -> Self {
        Self { buffer: Vec::new() }
    }

    /// Validate XOR checksum of an NMEA sentence string (including $ and *XX)
    pub fn validate_checksum(sentence: &str) -> bool {
        let trimmed = sentence.trim_end_matches(['\r', '\n']);
        // Must start with $ and have * followed by 2 hex digits
        if !trimmed.starts_with('$') {
            return false;
        }
        let star_pos = match trimmed.rfind('*') {
            Some(p) => p,
            None => return false,
        };
        if star_pos + 3 > trimmed.len() {
            return false;
        }
        let checksum_str = &trimmed[star_pos + 1..];
        if checksum_str.len() < 2 {
            return false;
        }
        let expected = match u8::from_str_radix(&checksum_str[..2], 16) {
            Ok(v) => v,
            Err(_) => return false,
        };

        // XOR all bytes between $ and *
        let body = &trimmed[1..star_pos];
        let mut computed: u8 = 0;
        for b in body.bytes() {
            computed ^= b;
        }

        computed == expected
    }

    fn parse_sentence(&self, sentence: &str, direction: Direction) -> DecodedMessage {
        let trimmed = sentence.trim_end_matches(['\r', '\n']);
        let valid = Self::validate_checksum(trimmed);

        // Extract sentence type (e.g., GPGGA from $GPGGA,...)
        let body_start = if trimmed.starts_with('$') { 1 } else { 0 };
        let star_pos = trimmed.rfind('*').unwrap_or(trimmed.len());
        let body = &trimmed[body_start..star_pos];
        let csv_fields: Vec<&str> = body.split(',').collect();
        let sentence_type = csv_fields.first().copied().unwrap_or("UNKNOWN");

        let (summary, color) = if valid {
            (sentence_type.to_string(), MessageColor::Cyan)
        } else {
            (
                format!("{} — BAD CHECKSUM", sentence_type),
                MessageColor::Red,
            )
        };

        // Build fields
        let mut fields = Vec::new();
        fields.push(DecodedField {
            name: "Sentence".to_string(),
            value: sentence_type.to_string(),
        });
        fields.push(DecodedField {
            name: "Checksum".to_string(),
            value: if valid {
                "Valid".to_string()
            } else {
                "INVALID".to_string()
            },
        });

        // Named fields for known sentence types
        let known_names = field_names_for_sentence(sentence_type);
        for (i, field_val) in csv_fields.iter().enumerate().skip(1) {
            let name = if let Some(names) = known_names {
                if i - 1 < names.len() {
                    names[i - 1].to_string()
                } else {
                    format!("Field {}", i)
                }
            } else {
                format!("Field {}", i)
            };
            fields.push(DecodedField {
                name,
                value: field_val.to_string(),
            });
        }

        DecodedMessage {
            decoder_name: self.name().to_string(),
            summary,
            raw: trimmed.to_string(),
            fields,
            direction,
            timestamp: now_millis(),
            color,
        }
    }
}

impl ProtocolDecoder for NMEADecoder {
    fn name(&self) -> &str {
        "NMEA 0183"
    }

    fn id(&self) -> &str {
        "nmea-0183"
    }

    fn process(&mut self, data: &[u8], direction: Direction) -> Vec<DecodedMessage> {
        self.buffer.extend_from_slice(data);
        let mut messages = Vec::new();

        loop {
            // Find a complete sentence: $ ... * XX \r\n
            let dollar_pos = match self.buffer.iter().position(|&b| b == b'$') {
                Some(p) => p,
                None => {
                    // No $ found, discard buffer (it's garbage)
                    self.buffer.clear();
                    break;
                }
            };

            // Discard any garbage before $
            if dollar_pos > 0 {
                self.buffer.drain(..dollar_pos);
            }

            // Find \n after $
            let newline_pos = match self.buffer.iter().position(|&b| b == b'\n') {
                Some(p) => p,
                None => break, // Incomplete, wait for more data
            };

            let sentence_bytes: Vec<u8> = self.buffer.drain(..=newline_pos).collect();
            let sentence = String::from_utf8_lossy(&sentence_bytes).to_string();

            // Only process if it looks like an NMEA sentence (has * for checksum)
            if sentence.contains('*') {
                messages.push(self.parse_sentence(&sentence, direction));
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
    fn test_nmea_valid_sentence() {
        let mut decoder = NMEADecoder::new();
        let msgs = decoder.process(
            b"$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F\r\n",
            Direction::Rx,
        );
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Cyan);
        assert!(msgs[0].summary.contains("GPGGA"));
    }

    #[test]
    fn test_nmea_valid_gprmc() {
        let mut decoder = NMEADecoder::new();
        let msgs = decoder.process(
            b"$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A\r\n",
            Direction::Rx,
        );
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].summary.contains("GPRMC"));
    }

    #[test]
    fn test_nmea_checksum_valid() {
        assert!(NMEADecoder::validate_checksum(
            "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F"
        ));
    }

    #[test]
    fn test_nmea_checksum_invalid() {
        assert!(!NMEADecoder::validate_checksum(
            "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*FF"
        ));
    }

    #[test]
    fn test_nmea_checksum_missing() {
        assert!(!NMEADecoder::validate_checksum("$GPGGA,123519"));
    }

    #[test]
    fn test_nmea_checksum_failure_marked_red() {
        let mut decoder = NMEADecoder::new();
        let msgs = decoder.process(
            b"$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*FF\r\n",
            Direction::Rx,
        );
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Red);
        assert!(msgs[0].summary.contains("BAD CHECKSUM"));
    }

    #[test]
    fn test_nmea_buffering() {
        let mut decoder = NMEADecoder::new();
        let msgs1 = decoder.process(b"$GPGGA,1235", Direction::Rx);
        assert!(msgs1.is_empty(), "Partial sentence should be buffered");

        let msgs2 = decoder.process(
            b"19,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*47\r\n",
            Direction::Rx,
        );
        assert_eq!(msgs2.len(), 1);
    }

    #[test]
    fn test_nmea_multiple_sentences() {
        let mut decoder = NMEADecoder::new();
        let data = b"$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F\r\n$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A\r\n";
        let msgs = decoder.process(data, Direction::Rx);
        assert_eq!(msgs.len(), 2);
    }

    #[test]
    fn test_nmea_field_names() {
        let mut decoder = NMEADecoder::new();
        let msgs = decoder.process(
            b"$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F\r\n",
            Direction::Rx,
        );
        let fields = &msgs[0].fields;
        assert_eq!(fields[0].name, "Sentence");
        assert_eq!(fields[0].value, "GPGGA");
        assert_eq!(fields[2].name, "Time");
        assert_eq!(fields[2].value, "123519");
        assert_eq!(fields[3].name, "Latitude");
        assert_eq!(fields[3].value, "4807.038");
    }

    #[test]
    fn test_nmea_direction_preserved() {
        let mut decoder = NMEADecoder::new();
        let msgs = decoder.process(
            b"$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F\r\n",
            Direction::Rx,
        );
        assert_eq!(msgs[0].direction, Direction::Rx);

        decoder.reset();
        let msgs = decoder.process(
            b"$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F\r\n",
            Direction::Tx,
        );
        assert_eq!(msgs[0].direction, Direction::Tx);
    }

    #[test]
    fn test_nmea_reset_clears_buffer() {
        let mut decoder = NMEADecoder::new();
        decoder.process(b"$GPGGA,1235", Direction::Rx);
        decoder.reset();
        let msgs = decoder.process(
            b"$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A\r\n",
            Direction::Rx,
        );
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].summary.contains("GPRMC"));
    }

    #[test]
    fn test_nmea_simple_checksum_calculation() {
        let body = "GPVTG,,T,,M,,N,,K,N";
        let mut checksum: u8 = 0;
        for b in body.bytes() {
            checksum ^= b;
        }
        let sentence = format!("${}*{:02X}", body, checksum);
        assert!(NMEADecoder::validate_checksum(&sentence));
    }

    #[test]
    fn test_nmea_metadata() {
        let decoder = NMEADecoder::new();
        assert_eq!(decoder.name(), "NMEA 0183");
        assert_eq!(decoder.id(), "nmea-0183");
    }
}
