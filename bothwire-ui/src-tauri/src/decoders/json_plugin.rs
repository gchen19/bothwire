use super::{now_millis, DecodedField, DecodedMessage, Direction, MessageColor, ProtocolDecoder};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use uuid::Uuid;

fn new_uuid_string() -> String {
    Uuid::new_v4().to_string()
}

/// A single rule inside a JSON plugin definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecoderRule {
    #[serde(default = "new_uuid_string")]
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "hexPattern"
    )]
    pub hex_pattern: Option<String>,
    pub color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
}

/// A user-defined decoder loaded from a JSON file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JSONDecoderDefinition {
    #[serde(default = "new_uuid_string")]
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub rules: Vec<DecoderRule>,
}

impl JSONDecoderDefinition {
    /// Read and parse a `JSONDecoderDefinition` from a JSON file.
    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let data = fs::read_to_string(path).map_err(|e| e.to_string())?;
        serde_json::from_str(&data).map_err(|e| e.to_string())
    }
}

/// Scan a directory for `*.json` plugin files and return `(path, definition)`
/// pairs for each file that parsed successfully. Missing directory → empty
/// Vec (not an error). Files that fail to read or parse are logged and
/// skipped so one bad plugin doesn't break the rest. Sorted by path for
/// deterministic ordering.
pub fn scan_plugin_files(dir: &Path) -> Vec<(std::path::PathBuf, JSONDecoderDefinition)> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return out,
    };
    let mut paths: Vec<_> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|e| e == "json").unwrap_or(false))
        .collect();
    paths.sort();
    for path in paths {
        match JSONDecoderDefinition::load_from_path(&path) {
            Ok(mut def) => {
                // Use filename stem as authoritative id when it parses as a
                // UUID — see the same rationale in protocol_dictionary.rs's
                // scan_protocol_dictionary_files.
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    if Uuid::parse_str(stem).is_ok() {
                        def.id = stem.to_string();
                    }
                }
                out.push((path, def));
            }
            Err(e) => log::warn!("Skipping decoder plugin {}: {}", path.display(), e),
        }
    }
    out
}

/// Convenience wrapper around `scan_plugin_files` that returns just the
/// definitions — used when callers don't care where each one lives on disk.
pub fn scan_plugins_dir(dir: &Path) -> Vec<JSONDecoderDefinition> {
    scan_plugin_files(dir).into_iter().map(|(_, d)| d).collect()
}

/// User-extensible decoder driven by a JSON definition. Supports regex patterns
/// for text and hex-byte patterns (with `??` wildcards) for binary.
pub struct JSONPluginDecoder {
    name: String,
    decoder_id: String,
    compiled: Vec<(DecoderRule, Option<Regex>)>,
    rx_buffer: Vec<u8>,
    tx_buffer: Vec<u8>,
}

impl JSONPluginDecoder {
    pub fn new(definition: JSONDecoderDefinition) -> Self {
        let decoder_id = format!("json-{}", definition.id);
        let name = definition.name.clone();
        let compiled = definition
            .rules
            .into_iter()
            .map(|rule| {
                let re = rule.pattern.as_deref().and_then(|p| Regex::new(p).ok());
                (rule, re)
            })
            .collect();
        Self {
            name,
            decoder_id,
            compiled,
            rx_buffer: Vec::new(),
            tx_buffer: Vec::new(),
        }
    }

    /// Returns a version of `data` with regex matches wrapped in ANSI SGR
    /// color codes. Returns `None` if nothing matched (no colorization done).
    ///
    /// Every rule's regex runs against the original text, never against
    /// another rule's output, so no rule can match inside an escape code
    /// (gh #338). Where matches overlap, **the earlier rule in the plugin
    /// wins, character by character**: each character takes the color of the
    /// first rule whose match covers it, and a later rule colors only what no
    /// earlier rule claimed. So `ERROR` (red) before `.*` (green) gives a
    /// green line with a red `ERROR` in it. The codes go in in one pass, one
    /// `color … reset` pair per run of same-colored text, never nested.
    pub fn colorize(&self, data: &[u8], direction: Direction) -> Option<Vec<u8>> {
        let text = std::str::from_utf8(data).ok()?;
        // The SGR code each byte is painted with, if any.
        let mut paint: Vec<Option<&'static str>> = vec![None; text.len()];

        for (rule, regex) in &self.compiled {
            if !matches_direction(rule.direction.as_deref(), direction) {
                continue;
            }
            let Some(re) = regex else { continue };
            let sgr = sgr_code_for(color_for(&rule.color));
            for m in re.find_iter(text) {
                for slot in &mut paint[m.range()] {
                    slot.get_or_insert(sgr);
                }
            }
        }

        if paint.iter().all(Option::is_none) {
            return None;
        }

        // Run boundaries fall on match boundaries, which regex keeps on char
        // boundaries, so slicing `text` at them is safe.
        let mut out = String::with_capacity(text.len() + 16);
        let mut start = 0;
        while start < text.len() {
            let sgr = paint[start];
            let end = paint[start..]
                .iter()
                .position(|p| *p != sgr)
                .map_or(text.len(), |n| start + n);
            match sgr {
                Some(code) => {
                    out.push_str(code);
                    out.push_str(&text[start..end]);
                    out.push_str("\x1b[0m");
                }
                None => out.push_str(&text[start..end]),
            }
            start = end;
        }
        Some(out.into_bytes())
    }

    /// Match a hex byte pattern like `"AA 55 ?? 01"` against `data`.
    /// `??` is a wildcard matching any single byte. Uses a sliding window —
    /// matches anywhere in `data`, not just the start.
    pub fn matches_hex_pattern(data: &[u8], pattern: &str) -> bool {
        let tokens: Vec<&str> = pattern.split_whitespace().collect();
        if tokens.is_empty() || data.len() < tokens.len() {
            return false;
        }
        for offset in 0..=(data.len() - tokens.len()) {
            let mut ok = true;
            for (i, tok) in tokens.iter().enumerate() {
                if *tok == "??" {
                    continue;
                }
                match u8::from_str_radix(tok, 16) {
                    Ok(b) if b == data[offset + i] => {}
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                return true;
            }
        }
        false
    }

    fn buffer_mut(&mut self, dir: Direction) -> &mut Vec<u8> {
        match dir {
            Direction::Rx => &mut self.rx_buffer,
            Direction::Tx => &mut self.tx_buffer,
        }
    }

    /// Append `data` to the direction's buffer, then drain complete lines
    /// (split on `\r` or `\n`, empty lines dropped). The remainder stays in
    /// the buffer for the next call.
    fn drain_lines(&mut self, direction: Direction, data: &[u8]) -> Vec<String> {
        let buf = self.buffer_mut(direction);
        buf.extend_from_slice(data);

        let mut lines = Vec::new();
        let mut last_end = 0usize;
        let mut cursor = 0usize;
        while cursor < buf.len() {
            let b = buf[cursor];
            if b == b'\n' || b == b'\r' {
                if let Ok(s) = std::str::from_utf8(&buf[last_end..cursor]) {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        lines.push(trimmed.to_string());
                    }
                }
                cursor += 1;
                last_end = cursor;
            } else {
                cursor += 1;
            }
        }
        buf.drain(..last_end);
        lines
    }
}

impl ProtocolDecoder for JSONPluginDecoder {
    fn name(&self) -> &str {
        &self.name
    }

    fn id(&self) -> &str {
        &self.decoder_id
    }

    fn process(&mut self, data: &[u8], direction: Direction) -> Vec<DecodedMessage> {
        let lines = self.drain_lines(direction, data);
        let mut messages = Vec::new();

        for line in lines {
            for (rule, regex) in &self.compiled {
                if !matches_direction(rule.direction.as_deref(), direction) {
                    continue;
                }

                // Regex match first — consistent with Swift ordering
                if let Some(re) = regex {
                    if re.is_match(&line) {
                        messages.push(build_regex_message(&self.name, rule, &line, direction));
                        break;
                    }
                }

                // Hex pattern
                if let Some(hex) = &rule.hex_pattern {
                    if Self::matches_hex_pattern(line.as_bytes(), hex) {
                        messages.push(build_hex_message(&self.name, rule, hex, &line, direction));
                        break;
                    }
                }
            }
        }

        messages
    }

    fn reset(&mut self) {
        self.rx_buffer.clear();
        self.tx_buffer.clear();
    }
}

fn matches_direction(rule_dir: Option<&str>, incoming: Direction) -> bool {
    match rule_dir {
        None => true,
        Some(d) => matches!(
            (d.to_ascii_uppercase().as_str(), incoming),
            ("TX", Direction::Tx) | ("RX", Direction::Rx)
        ),
    }
}

fn color_for(name: &str) -> MessageColor {
    match name.to_ascii_lowercase().as_str() {
        "cyan" => MessageColor::Cyan,
        "green" => MessageColor::Green,
        "red" => MessageColor::Red,
        "yellow" => MessageColor::Yellow,
        "magenta" => MessageColor::Magenta,
        _ => MessageColor::Gray,
    }
}

fn sgr_code_for(color: MessageColor) -> &'static str {
    match color {
        MessageColor::Cyan => "\x1b[36m",
        MessageColor::Green => "\x1b[32m",
        MessageColor::Red => "\x1b[31m",
        MessageColor::Yellow => "\x1b[33m",
        MessageColor::Magenta => "\x1b[35m",
        MessageColor::Gray => "\x1b[90m",
    }
}

fn build_regex_message(
    decoder_name: &str,
    rule: &DecoderRule,
    line: &str,
    direction: Direction,
) -> DecodedMessage {
    DecodedMessage {
        decoder_name: decoder_name.to_string(),
        summary: format!("{}: {}", rule.label, line),
        raw: line.to_string(),
        fields: vec![
            DecodedField {
                name: "Rule".to_string(),
                value: rule.label.clone(),
            },
            DecodedField {
                name: "Pattern".to_string(),
                value: rule.pattern.clone().unwrap_or_default(),
            },
            DecodedField {
                name: "Match".to_string(),
                value: line.to_string(),
            },
        ],
        direction,
        timestamp: now_millis(),
        color: color_for(&rule.color),
    }
}

fn build_hex_message(
    decoder_name: &str,
    rule: &DecoderRule,
    hex_pattern: &str,
    line: &str,
    direction: Direction,
) -> DecodedMessage {
    DecodedMessage {
        decoder_name: decoder_name.to_string(),
        summary: format!("{}: {}", rule.label, line),
        raw: line.to_string(),
        fields: vec![
            DecodedField {
                name: "Rule".to_string(),
                value: rule.label.clone(),
            },
            DecodedField {
                name: "Hex Pattern".to_string(),
                value: hex_pattern.to_string(),
            },
        ],
        direction,
        timestamp: now_millis(),
        color: color_for(&rule.color),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(label: &str, pattern: Option<&str>, color: &str) -> DecoderRule {
        DecoderRule {
            id: new_uuid_string(),
            label: label.to_string(),
            pattern: pattern.map(|s| s.to_string()),
            hex_pattern: None,
            color: color.to_string(),
            direction: None,
        }
    }

    fn def(name: &str, rules: Vec<DecoderRule>) -> JSONDecoderDefinition {
        JSONDecoderDefinition {
            id: new_uuid_string(),
            name: name.to_string(),
            description: None,
            rules,
        }
    }

    #[test]
    fn test_regex_rule_matches() {
        let d = def(
            "Test",
            vec![rule("Temperature", Some(r"TEMP:\s*\d+"), "cyan")],
        );
        let mut decoder = JSONPluginDecoder::new(d);
        let msgs = decoder.process(b"TEMP: 25\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Cyan);
        assert!(msgs[0].summary.contains("Temperature"));
    }

    #[test]
    fn test_regex_no_match() {
        let d = def(
            "Test",
            vec![rule("Temperature", Some(r"TEMP:\s*\d+"), "cyan")],
        );
        let mut decoder = JSONPluginDecoder::new(d);
        let msgs = decoder.process(b"HUMIDITY: 50\r\n", Direction::Rx);
        assert!(msgs.is_empty());
    }

    #[test]
    fn test_first_matching_rule_wins() {
        let d = def(
            "Test",
            vec![
                rule("Error", Some("ERROR"), "red"),
                rule("Any", Some(".*"), "gray"),
            ],
        );
        let mut decoder = JSONPluginDecoder::new(d);
        let msgs = decoder.process(b"ERROR: something\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Red);
        assert!(msgs[0].summary.contains("Error"));
    }

    #[test]
    fn test_direction_filter_tx() {
        let mut r = rule("Command", Some("CMD"), "cyan");
        r.direction = Some("TX".into());
        let d = def("Test", vec![r]);
        let mut decoder = JSONPluginDecoder::new(d);

        let tx = decoder.process(b"CMD: test\r\n", Direction::Tx);
        assert_eq!(tx.len(), 1);

        let rx = decoder.process(b"CMD: test\r\n", Direction::Rx);
        assert!(rx.is_empty());
    }

    #[test]
    fn test_direction_filter_rx() {
        let mut r = rule("Response", Some("RSP"), "green");
        r.direction = Some("RX".into());
        let d = def("Test", vec![r]);
        let mut decoder = JSONPluginDecoder::new(d);

        let rx = decoder.process(b"RSP: ok\r\n", Direction::Rx);
        assert_eq!(rx.len(), 1);

        let tx = decoder.process(b"RSP: ok\r\n", Direction::Tx);
        assert!(tx.is_empty());
    }

    #[test]
    fn test_no_direction_filter_matches_both() {
        let d = def("Test", vec![rule("Match", Some("DATA"), "yellow")]);
        let mut decoder = JSONPluginDecoder::new(d);

        let tx = decoder.process(b"DATA: 1\r\n", Direction::Tx);
        assert_eq!(tx.len(), 1);

        let rx = decoder.process(b"DATA: 2\r\n", Direction::Rx);
        assert_eq!(rx.len(), 1);
    }

    #[test]
    fn test_hex_pattern_matches() {
        let mut r = rule("Magic", None, "magenta");
        r.hex_pattern = Some("41 42".into());
        let d = def("Test", vec![r]);
        let mut decoder = JSONPluginDecoder::new(d);

        // "AB" == 0x41 0x42
        let msgs = decoder.process(b"AB\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Magenta);
    }

    #[test]
    fn test_hex_pattern_wildcard() {
        let data = [0xAAu8, 0x55, 0x42];
        assert!(JSONPluginDecoder::matches_hex_pattern(&data, "AA ?? 42"));
        assert!(!JSONPluginDecoder::matches_hex_pattern(&data, "AA ?? 43"));
    }

    #[test]
    fn test_hex_pattern_no_match() {
        let data = [0x01u8, 0x02, 0x03];
        assert!(!JSONPluginDecoder::matches_hex_pattern(&data, "FF EE"));
    }

    #[test]
    fn test_colorize_produces_ansi() {
        let d = def("Test", vec![rule("OK", Some("OK"), "green")]);
        let decoder = JSONPluginDecoder::new(d);
        let out = decoder.colorize(b"OK\r\n", Direction::Rx).unwrap();
        let s = std::str::from_utf8(&out).unwrap();
        assert!(
            s.contains("\x1b[32m"),
            "expected green SGR code, got {:?}",
            s
        );
    }

    /// The #338 repro: a later rule matching digits used to match inside the
    /// earlier rule's `ESC[36m` / `ESC[0m` and split them.
    #[test]
    fn test_colorize_later_rule_does_not_match_inside_escape_codes() {
        let d = def(
            "Test",
            vec![
                rule("Temp", Some("TEMP"), "cyan"),
                rule("Num", Some(r"\d+"), "green"),
            ],
        );
        let out = JSONPluginDecoder::new(d)
            .colorize(b"TEMP 25", Direction::Rx)
            .unwrap();
        assert_eq!(
            std::str::from_utf8(&out).unwrap(),
            "\x1b[36mTEMP\x1b[0m \x1b[32m25\x1b[0m"
        );
    }

    /// Overlaps resolve per character in rule order: the first rule to cover a
    /// character colors it, and a later rule keeps only what is left.
    #[test]
    fn test_colorize_earlier_rule_wins_overlaps() {
        let d = def(
            "Test",
            vec![
                rule("Error", Some("ERROR"), "red"),
                rule("Line", Some(".*"), "green"),
            ],
        );
        let decoder = JSONPluginDecoder::new(d);
        let out = decoder.colorize(b"x ERROR 3", Direction::Rx).unwrap();
        assert_eq!(
            std::str::from_utf8(&out).unwrap(),
            "\x1b[32mx \x1b[0m\x1b[31mERROR\x1b[0m\x1b[32m 3\x1b[0m"
        );

        // Reversed order: the catch-all comes first and takes the whole line.
        let d = def(
            "Test",
            vec![
                rule("Line", Some(".*"), "green"),
                rule("Error", Some("ERROR"), "red"),
            ],
        );
        let out = JSONPluginDecoder::new(d)
            .colorize(b"x ERROR 3", Direction::Rx)
            .unwrap();
        assert_eq!(
            std::str::from_utf8(&out).unwrap(),
            "\x1b[32mx ERROR 3\x1b[0m"
        );
    }

    #[test]
    fn test_colorize_only_empty_matches_is_none() {
        let d = def("Test", vec![rule("Empty", Some("^"), "red")]);
        assert!(JSONPluginDecoder::new(d)
            .colorize(b"abc", Direction::Rx)
            .is_none());
    }

    #[test]
    fn test_invalid_regex_does_not_crash() {
        let d = def("Test", vec![rule("Bad", Some("[invalid regex"), "red")]);
        let mut decoder = JSONPluginDecoder::new(d);
        let msgs = decoder.process(b"test data\r\n", Direction::Rx);
        assert!(msgs.is_empty());
    }

    #[test]
    fn test_reset_clears_buffers() {
        let d = def("Test", vec![rule("Match", Some("HELLO"), "cyan")]);
        let mut decoder = JSONPluginDecoder::new(d);

        // Partial data lingers in rx_buffer (no newline yet)
        let _ = decoder.process(b"HEL", Direction::Rx);
        decoder.reset();

        let msgs = decoder.process(b"HELLO\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
    }

    #[test]
    fn test_decoder_metadata() {
        let d = def("My Protocol", vec![]);
        let decoder = JSONPluginDecoder::new(d);
        assert_eq!(decoder.name(), "My Protocol");
        assert!(decoder.id().starts_with("json-"));
    }

    #[test]
    fn test_definition_codable_round_trip() {
        let mut r2 = rule("Pong", Some("PONG"), "green");
        r2.direction = Some("RX".into());
        let original = JSONDecoderDefinition {
            id: new_uuid_string(),
            name: "Test Protocol".into(),
            description: Some("A test".into()),
            rules: vec![rule("Ping", Some("PING"), "cyan"), r2],
        };
        let encoded = serde_json::to_string(&original).unwrap();
        let decoded: JSONDecoderDefinition = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.name, "Test Protocol");
        assert_eq!(decoded.rules.len(), 2);
        assert_eq!(decoded.rules[0].label, "Ping");
        assert_eq!(decoded.rules[1].direction.as_deref(), Some("RX"));
    }

    #[test]
    fn test_partial_line_buffered_across_calls() {
        let d = def("Test", vec![rule("Match", Some("HELLO"), "cyan")]);
        let mut decoder = JSONPluginDecoder::new(d);

        let msgs = decoder.process(b"HEL", Direction::Rx);
        assert!(msgs.is_empty(), "partial line should be buffered");

        let msgs = decoder.process(b"LO\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
    }

    #[test]
    fn test_scan_plugins_dir_missing_is_empty() {
        let dir = std::env::temp_dir().join(format!("bothwire-plugins-missing-{}", Uuid::new_v4()));
        // Do not create the dir.
        let defs = scan_plugins_dir(&dir);
        assert!(defs.is_empty());
    }

    #[test]
    fn test_scan_plugins_dir_reads_json_files() {
        let dir = std::env::temp_dir().join(format!("bothwire-plugins-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let plugin_a = r#"{"name":"A","rules":[{"label":"ping","pattern":"PING","color":"cyan"}]}"#;
        fs::write(dir.join("a.json"), plugin_a).unwrap();

        let plugin_b =
            r#"{"name":"B","rules":[{"label":"pong","pattern":"PONG","color":"green"}]}"#;
        fs::write(dir.join("b.json"), plugin_b).unwrap();

        // Non-JSON files must be ignored.
        fs::write(dir.join("readme.txt"), "not a plugin").unwrap();

        // Malformed JSON must be skipped, not crash.
        fs::write(dir.join("broken.json"), "{ this is not json").unwrap();

        let defs = scan_plugins_dir(&dir);
        let names: Vec<_> = defs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["A", "B"],
            "sorted by filename, bad JSON skipped"
        );

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_scan_plugin_files_returns_paths() {
        let dir = std::env::temp_dir().join(format!("bothwire-plugins-paths-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let plugin =
            r#"{"id":"abc-123","name":"P","rules":[{"label":"x","pattern":"X","color":"cyan"}]}"#;
        let path = dir.join("p.json");
        fs::write(&path, plugin).unwrap();

        let files = scan_plugin_files(&dir);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].0, path);
        assert_eq!(files[0].1.id, "abc-123");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_scan_plugin_files_finds_target_by_id() {
        // Simulates the delete command's "find file by inner id" logic.
        let dir = std::env::temp_dir().join(format!("bothwire-plugins-find-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let plugin_a = r#"{"id":"aaaa","name":"A","rules":[]}"#;
        let plugin_b = r#"{"id":"bbbb","name":"B","rules":[]}"#;
        fs::write(dir.join("any.json"), plugin_a).unwrap();
        fs::write(dir.join("other.json"), plugin_b).unwrap();

        let hit = scan_plugin_files(&dir)
            .into_iter()
            .find(|(_, d)| d.id == "bbbb")
            .map(|(p, _)| p);

        assert!(hit.is_some());
        assert_eq!(hit.unwrap().file_name().unwrap(), "other.json");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_separate_rx_tx_buffers() {
        // A partial TX line must not merge with RX bytes, and vice versa.
        let d = def("Test", vec![rule("Match", Some("ABC"), "cyan")]);
        let mut decoder = JSONPluginDecoder::new(d);

        let _ = decoder.process(b"AB", Direction::Tx);
        let _ = decoder.process(b"C\n", Direction::Rx);
        // TX buffer still has "AB" uncompleted — shouldn't produce a message
        // when RX closes with "C\n".
        let rx_remainder = decoder.process(b"", Direction::Rx);
        assert!(rx_remainder.is_empty());

        let tx_complete = decoder.process(b"C\n", Direction::Tx);
        assert_eq!(tx_complete.len(), 1);
    }
}

/// Property tests (gh #317).
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::decoders::prop_support::{assert_chunking_invariant, assert_survives};
    use crate::test_rng::{check, Rng};

    const PATTERNS: &[&str] = &[
        r"TEMP:\s*\d+",
        "^OK$",
        "ERROR",
        ".*",
        r"\d+",
        "é",
        "^$",
        "(",
        "[a-z]+",
        r"\x00",
        r"(?i)warn",
        "€|日本",
    ];
    const HEX_PATTERNS: &[&str] = &[
        "AA 55", "?? 01", "4F 4B", "", "ZZ", "+1", "?? ??", "41", "FFFF", "c3 a9",
    ];
    const COLORS: &[&str] = &["cyan", "GREEN", "red", "yellow", "magenta", "nope"];

    fn definition(rng: &mut Rng) -> JSONDecoderDefinition {
        let rules = (0..rng.range(1, 4))
            .map(|i| DecoderRule {
                id: format!("r{i}"),
                label: format!("rule{i}"),
                pattern: rng.bool().then(|| rng.pick(PATTERNS).to_string()),
                hex_pattern: rng.bool().then(|| rng.pick(HEX_PATTERNS).to_string()),
                color: rng.pick(COLORS).to_string(),
                direction: rng
                    .pick(&[None, Some("TX"), Some("rx"), Some("both")])
                    .map(str::to_string),
            })
            .collect();
        JSONDecoderDefinition {
            id: "prop".to_string(),
            name: "Prop".to_string(),
            description: None,
            rules,
        }
    }

    fn text(rng: &mut Rng) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..rng.below(8) {
            match rng.below(3) {
                0 => {
                    let len = rng.len_upto(24);
                    out.extend(rng.bytes_biased(len, b"\r\n\xAA\x55\x01OK"));
                }
                _ => out.extend_from_slice(
                    rng.pick(&["TEMP: 25", "OK", "ERROR 3", "warn", "é€", "日本", "  ", "x"])
                        .as_bytes(),
                ),
            }
            out.extend_from_slice(rng.pick(&[&b"\r\n"[..], b"\n", b"\r", b""]));
        }
        out
    }

    #[test]
    fn prop_json_plugin_arbitrary_bytes_never_panic() {
        check("prop_json_plugin_arbitrary_bytes_never_panic", 300, |rng| {
            let def = definition(rng);
            let len = rng.len_upto(300);
            let input = rng.bytes_biased(len, b"\r\n\xAA\x55");
            let mut decoder = JSONPluginDecoder::new(def);
            assert_survives(rng, &mut decoder, &input);
            let _ = decoder.colorize(&input, Direction::Rx);
            let _ = decoder.colorize(&text(rng), Direction::Tx);
            let pattern = String::from_utf8_lossy(&rng.bytes_biased(12, b" ?0aF")).to_string();
            let _ = JSONPluginDecoder::matches_hex_pattern(&input, &pattern);
        });
    }

    #[test]
    fn prop_json_plugin_chunking_invariance() {
        check("prop_json_plugin_chunking_invariance", 300, |rng| {
            let def = definition(rng);
            let input = text(rng);
            let direction = if rng.bool() {
                Direction::Rx
            } else {
                Direction::Tx
            };
            assert_chunking_invariant(rng, &input, direction, &|| {
                Box::new(JSONPluginDecoder::new(def.clone()))
            });
        });
    }

    /// RX and TX keep separate line buffers, so interleaving the two streams'
    /// reads must not change what either decodes.
    #[test]
    fn prop_json_plugin_directions_do_not_mix() {
        check("prop_json_plugin_directions_do_not_mix", 200, |rng| {
            let def = definition(rng);
            let rx = text(rng);
            let tx = text(rng);
            let alone = |input: &[u8], dir: Direction| {
                let mut d = JSONPluginDecoder::new(def.clone());
                crate::decoders::prop_support::keys(&d.process(input, dir))
            };
            let mut d = JSONPluginDecoder::new(def.clone());
            let (mut got_rx, mut got_tx) = (Vec::new(), Vec::new());
            let mut rx_reads = rng.random_chunks(&rx).into_iter();
            let mut tx_reads = rng.random_chunks(&tx).into_iter();
            loop {
                let (read, dir, sink) = if rng.bool() {
                    match rx_reads.next() {
                        Some(r) => (r, Direction::Rx, &mut got_rx),
                        None => match tx_reads.next() {
                            Some(r) => (r, Direction::Tx, &mut got_tx),
                            None => break,
                        },
                    }
                } else {
                    match tx_reads.next() {
                        Some(r) => (r, Direction::Tx, &mut got_tx),
                        None => match rx_reads.next() {
                            Some(r) => (r, Direction::Rx, &mut got_rx),
                            None => break,
                        },
                    }
                };
                sink.extend(crate::decoders::prop_support::keys(&d.process(read, dir)));
            }
            assert_eq!(got_rx, alone(&rx, Direction::Rx));
            assert_eq!(got_tx, alone(&tx, Direction::Tx));
        });
    }

    /// Strip well-formed SGR sequences (`ESC [ digits/; m`).
    fn strip_sgr(s: &str) -> String {
        let re = Regex::new("\x1b\\[[0-9;]*m").unwrap();
        re.replace_all(s, "").into_owned()
    }

    /// Colorizing only adds colour: removing the SGR codes gives back the text,
    /// and the codes are well formed — flat `color text reset` runs, with no
    /// escape byte anywhere else and nothing nested.
    ///
    /// Each rule's regex used to run over the output of the rules before it,
    /// escape codes included, so a later rule that matched digits (`\d+`) or
    /// `[` split an earlier rule's `ESC[36m` (gh #338).
    #[test]
    fn prop_json_plugin_colorize_preserves_text() {
        let well_formed =
            Regex::new("^(?:[^\x1b]|\x1b\\[(?:3[1-6]|90)m[^\x1b]+\x1b\\[0m)*$").unwrap();
        check("prop_json_plugin_colorize_preserves_text", 300, |rng| {
            let mut def = definition(rng);
            for rule in &mut def.rules {
                rule.pattern = Some(rng.pick(PATTERNS).to_string());
                rule.direction = None;
            }
            let words = [
                "TEMP: 25", "OK", "ERROR 3", "warn", "é€", "日本", " ", "x", "[1;2]",
            ];
            let original: String = (0..rng.range(1, 6)).map(|_| *rng.pick(&words)).collect();
            let input = original.as_bytes();
            let decoder = JSONPluginDecoder::new(def);
            if let Some(out) = decoder.colorize(input, Direction::Rx) {
                let out = String::from_utf8(out).expect("colorize keeps UTF-8");
                assert_eq!(strip_sgr(&out), original, "colorized: {out:?}");
                assert!(well_formed.is_match(&out), "malformed SGR: {out:?}");
            }
        });
    }
}
