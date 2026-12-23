use super::{
    now_millis, DecodedField, DecodedMessage, Direction, MessageColor, PerDirection,
    ProtocolDecoder,
};

/// NMEA 0183 decoder — parses GPS/GNSS sentences with checksum validation
pub struct NMEADecoder {
    buffers: PerDirection<Vec<u8>>,
}

const GGA: &[&str] = &[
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
];

const RMC: &[&str] = &[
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
    "Mode",       // NMEA 2.3
    "Nav Status", // NMEA 4.1
];

const GLL: &[&str] = &[
    "Latitude",
    "N/S",
    "Longitude",
    "E/W",
    "Time",
    "Status",
    "Mode", // NMEA 2.3
];

const VTG: &[&str] = &[
    "Course (true)",
    "True Mark",
    "Course (magnetic)",
    "Magnetic Mark",
    "Speed (knots)",
    "Knots Unit",
    "Speed (km/h)",
    "km/h Unit",
    "Mode", // NMEA 2.3
];

/// Before NMEA 3, without a letter after each value.
const VTG_OLD: &[&str] = &[
    "Course (true)",
    "Course (magnetic)",
    "Speed (knots)",
    "Speed (km/h)",
];

const GSA: &[&str] = &[
    "Selection Mode",
    "Fix Type",
    "Satellite 1",
    "Satellite 2",
    "Satellite 3",
    "Satellite 4",
    "Satellite 5",
    "Satellite 6",
    "Satellite 7",
    "Satellite 8",
    "Satellite 9",
    "Satellite 10",
    "Satellite 11",
    "Satellite 12",
    "PDOP",
    "HDOP",
    "VDOP",
    "System ID", // NMEA 4.1
];

const GSV: &[&str] = &["Messages", "Message Number", "Satellites in View"];
const GSV_SATELLITE: &[&str] = &["ID", "Elevation", "Azimuth", "SNR"];

/// The kind of sentence in an address such as `GNGGA`: what follows the two letters of
/// the talker, which say who sent it (`GP` GPS, `GL` GLONASS, `GA` Galileo, `GB` or `BD`
/// BeiDou, `GN` several at once).
///
/// `None` for an address of another form, and for one that starts with `P`: those are
/// the makers' own. Garmin's `PGRMC` is not an RMC.
fn sentence_kind(address: &str) -> Option<&str> {
    if address.len() == 5 && !address.starts_with('P') {
        address.get(2..)
    } else {
        None
    }
}

/// The name of the value at `index` of a sentence, if it is known. The layouts are those
/// in "NMEA Revealed", <https://gpsd.gitlab.io/gpsd/NMEA.html>.
fn field_name(address: &str, values: &[&str], index: usize) -> Option<String> {
    let names = match sentence_kind(address)? {
        "GGA" => GGA,
        "RMC" => RMC,
        "GLL" => GLL,
        "GSA" => GSA,
        "VTG" if values.len() == VTG_OLD.len() && values[1] != "T" => VTG_OLD,
        "VTG" => VTG,
        "GSV" => return gsv_field_name(values.len(), index),
        _ => return None,
    };
    names.get(index).map(|name| name.to_string())
}

/// GSV has one to four satellites of four values each, and since NMEA 4.1 the signal
/// after them. So a single value left over is the signal.
fn gsv_field_name(count: usize, index: usize) -> Option<String> {
    let Some(at) = index.checked_sub(GSV.len()) else {
        return Some(GSV[index].to_string());
    };
    let per_satellite = GSV_SATELLITE.len();
    if index + 1 == count && at % per_satellite == 0 {
        return Some("Signal ID".to_string());
    }
    let satellite = at / per_satellite + 1;
    (satellite <= 4).then(|| {
        format!(
            "Satellite {satellite} {}",
            GSV_SATELLITE[at % per_satellite]
        )
    })
}

impl Default for NMEADecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl NMEADecoder {
    pub fn new() -> Self {
        Self {
            buffers: PerDirection::default(),
        }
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
        // `get`, not `[..2]`: the two bytes after `*` need not be ASCII — a
        // noisy line arrives as U+FFFD (3 bytes) after the lossy UTF-8
        // conversion, and slicing inside it panicked (gh #317).
        let expected = match checksum_str
            .get(..2)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            Some(v) => v,
            None => return false,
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

        let values = csv_fields.get(1..).unwrap_or_default();
        for (i, value) in values.iter().enumerate() {
            fields.push(DecodedField {
                name: field_name(sentence_type, values, i)
                    .unwrap_or_else(|| format!("Field {}", i + 1)),
                value: value.to_string(),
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
        let buffer = self.buffers.get_mut(direction);
        buffer.extend_from_slice(data);
        let mut sentences = Vec::new();

        loop {
            // Find a complete sentence: $ ... * XX \r\n
            let dollar_pos = match buffer.iter().position(|&b| b == b'$') {
                Some(p) => p,
                None => {
                    // No $ found, discard buffer (it's garbage)
                    buffer.clear();
                    break;
                }
            };

            // Discard any garbage before $
            if dollar_pos > 0 {
                buffer.drain(..dollar_pos);
            }

            // It ends at the CR, not the LF: Enter in the terminal sends CR alone. The
            // LF is then garbage before the next $.
            let end = match buffer.iter().position(|&b| b == b'\r' || b == b'\n') {
                Some(p) => p,
                None => break, // Incomplete, wait for more data
            };

            let sentence_bytes: Vec<u8> = buffer.drain(..=end).collect();
            let sentence = String::from_utf8_lossy(&sentence_bytes).to_string();

            // Only process if it looks like an NMEA sentence (has * for checksum)
            if sentence.contains('*') {
                sentences.push(sentence);
            }
        }

        sentences
            .iter()
            .map(|sentence| self.parse_sentence(sentence, direction))
            .collect()
    }

    fn reset(&mut self) {
        self.buffers = PerDirection::default();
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

    /// The fields of `body` (the text between `$` and `*`) as `name=value`, without the
    /// two that every sentence has.
    fn fields_of(body: &str) -> Vec<String> {
        let checksum = body.bytes().fold(0, |sum, b| sum ^ b);
        let wire = format!("${body}*{checksum:02X}\r\n");
        let msgs = NMEADecoder::new().process(wire.as_bytes(), Direction::Rx);
        assert_eq!(msgs.len(), 1, "{body}");
        assert_eq!(msgs[0].fields[1].value, "Valid", "{body}");
        msgs[0].fields[2..]
            .iter()
            .map(|f| format!("{}={}", f.name, f.value))
            .collect()
    }

    #[test]
    fn names_depend_on_the_sentence_not_the_talker() {
        let gga = "001043.00,4404.14036,N,12118.85961,W,1,12,0.98,1113.0,M,-21.3,M,,";
        let want = fields_of(&format!("GPGGA,{gga}"));
        assert_eq!(want[0], "Time=001043.00");
        assert_eq!(want[13], "DGPS Station=");
        for talker in ["GN", "GL", "GA", "GB", "BD", "GQ", "GI", "QZ"] {
            assert_eq!(fields_of(&format!("{talker}GGA,{gga}")), want, "{talker}");
        }
    }

    /// A maker's own sentence can end like a standard one.
    #[test]
    fn proprietary_sentences_get_no_standard_names() {
        for address in ["PGRMC", "PXGGA", "GGA", "GPRMCX", "GPZDA"] {
            assert_eq!(
                fields_of(&format!("{address},A,218.8")),
                ["Field 1=A", "Field 2=218.8"]
            );
        }
    }

    #[test]
    fn rmc_with_the_fields_of_newer_versions() {
        // NMEA 2.3 added the mode, 4.1 the navigational status.
        let got = fields_of("GNRMC,001031.00,A,4404.13993,N,12118.86023,W,0.146,,100117,,,A,V");
        assert_eq!(got[7], "Course=");
        assert_eq!(
            got[8..],
            [
                "Date=100117",
                "Mag Var=",
                "Var Dir=",
                "Mode=A",
                "Nav Status=V"
            ]
        );
    }

    #[test]
    fn gll_fields() {
        assert_eq!(
            fields_of("GNGLL,4404.14012,N,12118.85993,W,001037.00,A,A"),
            [
                "Latitude=4404.14012",
                "N/S=N",
                "Longitude=12118.85993",
                "E/W=W",
                "Time=001037.00",
                "Status=A",
                "Mode=A"
            ]
        );
    }

    #[test]
    fn vtg_fields_in_the_present_and_the_old_form() {
        assert_eq!(
            fields_of("GPVTG,220.86,T,,M,2.550,N,4.724,K,A"),
            [
                "Course (true)=220.86",
                "True Mark=T",
                "Course (magnetic)=",
                "Magnetic Mark=M",
                "Speed (knots)=2.550",
                "Knots Unit=N",
                "Speed (km/h)=4.724",
                "km/h Unit=K",
                "Mode=A"
            ]
        );
        assert_eq!(
            fields_of("GPVTG,054.7,034.4,005.5,010.2"),
            [
                "Course (true)=054.7",
                "Course (magnetic)=034.4",
                "Speed (knots)=005.5",
                "Speed (km/h)=010.2"
            ]
        );
    }

    #[test]
    fn gsa_fields_with_and_without_the_system() {
        let old = fields_of("GNGSA,A,3,80,71,73,79,69,,,,,,,,1.83,1.09,1.47");
        assert_eq!(
            old[..4],
            [
                "Selection Mode=A",
                "Fix Type=3",
                "Satellite 1=80",
                "Satellite 2=71"
            ]
        );
        assert_eq!(
            old[13..],
            ["Satellite 12=", "PDOP=1.83", "HDOP=1.09", "VDOP=1.47"]
        );
        let new = fields_of("GNGSA,A,3,80,71,73,79,69,,,,,,,,1.83,1.09,1.47,1");
        assert_eq!(new[..17], old);
        assert_eq!(new[17..], ["System ID=1"]);
    }

    /// No sentence has more than four satellites. A fifth is not given a name.
    #[test]
    fn gsv_with_too_many_satellites() {
        let got = fields_of(&format!("GPGSV,1,1,05{}", ",01,02,003,04".repeat(5)));
        assert_eq!(got[18], "Satellite 4 SNR=04");
        assert_eq!(got[19], "Field 20=01");
    }

    #[test]
    fn gsv_fields_for_any_number_of_satellites() {
        let four = "3,1,11,03,03,111,00,04,15,270,00,06,01,010,00,13,06,292,07";
        let got = fields_of(&format!("GPGSV,{four}"));
        assert_eq!(
            got[..7],
            [
                "Messages=3",
                "Message Number=1",
                "Satellites in View=11",
                "Satellite 1 ID=03",
                "Satellite 1 Elevation=03",
                "Satellite 1 Azimuth=111",
                "Satellite 1 SNR=00"
            ]
        );
        assert_eq!(got[18], "Satellite 4 SNR=07");
        // NMEA 4.1 adds the signal at the end, however many satellites there are.
        let signal = fields_of(&format!("GAGSV,{four},7"));
        assert_eq!(signal[..19], got);
        assert_eq!(signal[19..], ["Signal ID=7"]);
        let one = fields_of("GPGSV,3,3,09,22,42,067,42,1");
        assert_eq!(one[6..], ["Satellite 1 SNR=42", "Signal ID=1"]);
        assert_eq!(fields_of("GBGSV,1,1,00,1")[3..], ["Signal ID=1"]);
        assert_eq!(fields_of("GPGSV,1,1,00").len(), 3);
        // Some receivers leave out the strength of a satellite they do not track.
        let short = fields_of("GLGSV,3,3,09,88,07,028");
        assert_eq!(short[5..], ["Satellite 1 Azimuth=028"]);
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

/// Property tests (gh #317): arbitrary bytes never panic, chunking never
/// changes what is decoded, and a well-formed sentence decodes to its parts.
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::decoders::prop_support::{assert_chunking_invariant, assert_survives};
    use crate::test_rng::{check, hex, Rng};

    const FIELD_POOL: &[&str] = &[
        "",
        "0",
        "123519",
        "4807.038",
        "N",
        "01131.000",
        "E",
        "1",
        "08",
        "0.9",
        "545.4",
        "M",
        "46.9",
        "A",
        "V",
        "*",
        "$",
        "é",
        "€",
        "日本",
        "\u{FFFD}",
        " ",
        "4A",
    ];

    fn xor(body: &[u8]) -> u8 {
        body.iter().fold(0, |acc, b| acc ^ b)
    }

    /// One sentence-shaped run of bytes: valid, or broken in one of the ways a
    /// noisy line breaks them.
    fn sentence(rng: &mut Rng) -> Vec<u8> {
        let talker = *rng.pick(&["GPGGA", "GPRMC", "GNGSA", "GPGSV", "PUBX", "X", ""]);
        let mut body = talker.as_bytes().to_vec();
        for _ in 0..rng.below(16) {
            body.push(b',');
            body.extend_from_slice(rng.pick(FIELD_POOL).as_bytes());
        }
        let cs = xor(&body);
        let mut out = vec![b'$'];
        out.extend_from_slice(&body);
        match rng.below(8) {
            0 => {} // no checksum at all
            1 => out.extend_from_slice(format!("*{:02x}", cs).as_bytes()),
            2 => out.extend_from_slice(format!("*{:02X}", cs ^ 0x5A).as_bytes()),
            3 => {
                // Star followed by junk — including non-ASCII and invalid UTF-8.
                out.push(b'*');
                let len = rng.below(5);
                let junk = rng.bytes_biased(len, &[b'A', b'0', 0xC3, 0xE2, 0x82, 0xAC, 0xFF]);
                out.extend_from_slice(&junk);
            }
            _ => out.extend_from_slice(format!("*{:02X}", cs).as_bytes()),
        }
        match rng.below(4) {
            0 => out.push(b'\n'),
            1 => {}
            _ => out.extend_from_slice(b"\r\n"),
        }
        if rng.one_in(4) {
            rng.mutate(&mut out);
        }
        out
    }

    /// A stream of sentences interleaved with line noise.
    fn stream(rng: &mut Rng) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..rng.below(8) {
            if rng.bool() {
                out.extend(sentence(rng));
            } else {
                let len = rng.len_upto(40);
                out.extend(rng.bytes_biased(len, b"$*,\r\n"));
            }
        }
        out
    }

    /// The case `prop_nmea_arbitrary_bytes_never_panic` first found: a non-hex,
    /// non-UTF-8 byte after `*` became U+FFFD and `&checksum[..2]` sliced into it.
    #[test]
    fn invalid_utf8_after_star_does_not_panic() {
        let msgs = NMEADecoder::new().process(b"$GPGGA*\xFF\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Red);
        assert!(!NMEADecoder::validate_checksum("$A*\u{20AC}"));
    }

    #[test]
    fn prop_nmea_arbitrary_bytes_never_panic() {
        check("prop_nmea_arbitrary_bytes_never_panic", 400, |rng| {
            let len = rng.len_upto(300);
            let input = if rng.bool() {
                rng.bytes(len)
            } else {
                rng.bytes_biased(len, b"$*,\r\n0A")
            };
            assert_survives(rng, &mut NMEADecoder::new(), &input);
            let text = String::from_utf8_lossy(&input);
            let _ = NMEADecoder::validate_checksum(&text);
        });
    }

    #[test]
    fn prop_nmea_chunking_invariance() {
        check("prop_nmea_chunking_invariance", 300, |rng| {
            let input = stream(rng);
            assert_chunking_invariant(rng, &input, Direction::Rx, &|| Box::new(NMEADecoder::new()));
        });
    }

    #[test]
    fn prop_nmea_valid_sentence_roundtrip() {
        check("prop_nmea_valid_sentence_roundtrip", 300, |rng| {
            let talker = *rng.pick(&["GPGGA", "GPRMC", "GNGSA", "PUBX"]);
            // Field values free of the framing characters `$ * , \r \n`.
            let values: Vec<String> = (0..rng.below(16))
                .map(|_| {
                    let v = *rng.pick(FIELD_POOL);
                    v.replace(['$', '*'], "")
                })
                .collect();
            let mut body = talker.to_string();
            for v in &values {
                body.push(',');
                body.push_str(v);
            }
            let line = format!("${}*{:02X}", body, xor(body.as_bytes()));
            let wire = format!("{line}\r\n");
            assert!(NMEADecoder::validate_checksum(&wire), "{line:?}");

            let msgs = NMEADecoder::new().process(wire.as_bytes(), Direction::Rx);
            assert_eq!(msgs.len(), 1, "{}", hex(wire.as_bytes()));
            let m = &msgs[0];
            assert_eq!(m.summary, talker);
            assert_eq!(m.color, MessageColor::Cyan);
            assert_eq!(m.raw, line);
            assert_eq!(m.fields[0].value, talker);
            assert_eq!(m.fields[1].value, "Valid");
            let decoded: Vec<&str> = m.fields[2..].iter().map(|f| f.value.as_str()).collect();
            assert_eq!(decoded, values);
        });
    }
}
