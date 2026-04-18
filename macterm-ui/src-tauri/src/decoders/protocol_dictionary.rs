//! Protocol-agnostic decoder driven by a JSON schema. Schema fields mirror
//! the Swift reference `MacTerm/Models/ProtocolDictionaryDecoder.swift` 1:1
//! on the wire (camelCase) via `#[serde(rename_all = "camelCase")]`.
//!
//! Layers:
//! - L1 (this file, top): data model + loader + legacy AT migration.
//! - L2 (this file, bottom): newline framing + delimiter extraction +
//!   classify / colorize / category color / summary template.
//! - L3+ (future): sequential binary decoding, startEnd/byteFlag/lengthField
//!   framing, XOR + COBS byte stuffing, regex field extraction.

use crate::decoders::{now_millis, DecodedField, DecodedMessage, Direction, MessageColor, ProtocolDecoder};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use uuid::Uuid;

fn new_uuid_string() -> String {
    Uuid::new_v4().to_string()
}

// ---------------------------------------------------------------------------
// Top-level definition
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolDictionaryDefinition {
    #[serde(default = "new_uuid_string")]
    pub id: String,
    /// Must be `"protocol-dictionary"` (or `"at-dictionary"` in legacy files,
    /// which the loader migrates before handing back this struct).
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framing: Option<FramingDef>,
    /// Renamed from Swift's `protocol` (reserved-adjacent in Rust). Wire
    /// format preserves the `protocol` key.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "protocol"
    )]
    pub protocol_settings: Option<ProtocolSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub categories: Option<BTreeMap<String, CategoryDef>>,
    pub message_types: Vec<MessageTypeDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub errors: Option<BTreeMap<String, BTreeMap<String, String>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FramingDef {
    /// "newline", "startEnd", "regex", "byteFlag", "lengthField".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flag_byte: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub byte_stuffing: Option<ByteStuffingDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_field: Option<LengthFieldDef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ByteStuffingDef {
    /// "xor" (default) or "cobs".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escape_char: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xor_mask: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LengthFieldDef {
    pub header_size: usize,
    pub length_offset: usize,
    /// "uint8", "uint16be", "uint16le", "uint32be", "varint", "ber".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_encoding: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_adjust: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delimiter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_char: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case_sensitive: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryDef {
    pub label: String,
    /// ANSIHighlight raw value — "cyan", "green", "red", ...
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageTypeDef {
    pub id: String,
    pub label: String,
    pub pattern: String,
    /// "tx", "rx", or absent for both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_template: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extraction: Option<ExtractionDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<FieldDef>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractionDef {
    /// "delimiter", "regex", or "sequential".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix_pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delimiter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_char: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldDef {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub byte_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bits: Option<BitsDef>,
    /// "decimal", "hex", "binary", "ascii".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// "raw", "uint8", "uint16be", "varint", "zigzag", "float32le", ...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BitsDef {
    pub offset: u32,
    pub length: u32,
}

// ---------------------------------------------------------------------------
// Legacy AT dictionary migration
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyATDictionary {
    #[serde(rename = "type")]
    kind: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    vendor: Option<String>,
    #[serde(default)]
    categories: Option<BTreeMap<String, LegacyCategoryDef>>,
    commands: BTreeMap<String, LegacyCommandDef>,
    #[serde(default)]
    errors: Option<BTreeMap<String, BTreeMap<String, String>>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyCategoryDef {
    label: String,
    color: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyCommandDef {
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    write_fields: Option<Vec<LegacyFieldDef>>,
    #[serde(default)]
    response_fields: Option<Vec<LegacyFieldDef>>,
    #[serde(default, rename = "isURC")]
    is_urc: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyFieldDef {
    name: String,
    index: usize,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    values: Option<BTreeMap<String, String>>,
}

fn field_from_legacy(f: LegacyFieldDef) -> FieldDef {
    FieldDef {
        name: f.name,
        label: None,
        index: Some(f.index),
        description: f.description,
        values: f.values,
        color: None,
        byte_count: None,
        bits: None,
        format: None,
        encoding: None,
    }
}

impl ProtocolDictionaryDefinition {
    /// Read and parse either a new-format `"protocol-dictionary"` or legacy
    /// `"at-dictionary"` JSON file. Legacy files are migrated on the fly.
    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let data = fs::read(path).map_err(|e| e.to_string())?;

        // Peek at the `type` field so we can dispatch.
        let value: serde_json::Value =
            serde_json::from_slice(&data).map_err(|e| format!("Invalid JSON: {}", e))?;
        let kind = value
            .get("type")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "Missing \"type\" field".to_string())?;

        match kind {
            "at-dictionary" => Self::from_legacy_at_dictionary(&data),
            "protocol-dictionary" => serde_json::from_slice(&data).map_err(|e| e.to_string()),
            other => Err(format!(
                "Not a protocol-dictionary file (type = {})",
                other
            )),
        }
    }

    /// Migrate a legacy AT dictionary (raw JSON bytes with `type: "at-dictionary"`)
    /// into the new `ProtocolDictionaryDefinition` schema.
    pub fn from_legacy_at_dictionary(data: &[u8]) -> Result<Self, String> {
        let legacy: LegacyATDictionary = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        if legacy.kind != "at-dictionary" {
            return Err(format!(
                "Expected type \"at-dictionary\", got \"{}\"",
                legacy.kind
            ));
        }

        let mut message_types: Vec<MessageTypeDef> = Vec::new();

        // Iterate commands in sorted order — BTreeMap already does this.
        for (cmd_name, cmd) in legacy.commands {
            let upper = cmd_name.to_uppercase();
            let escaped_upper = regex::escape(&upper);
            let escaped_raw = regex::escape(&cmd_name);
            let desc = cmd.description.clone();

            // TX write — `AT+CMD=...`
            if let Some(write_fields) = cmd.write_fields {
                message_types.push(MessageTypeDef {
                    id: format!("tx-write-{}", cmd_name),
                    label: desc.clone().unwrap_or_else(|| cmd_name.clone()),
                    pattern: format!("^AT{}=", escaped_upper),
                    direction: Some("tx".into()),
                    category: cmd.category.clone(),
                    color: None,
                    summary_template: None,
                    extraction: Some(ExtractionDef {
                        method: Some("delimiter".into()),
                        prefix_pattern: Some("^AT[^=]+=".into()),
                        delimiter: Some(",".into()),
                        quote_char: None,
                        pattern: None,
                    }),
                    fields: Some(
                        write_fields.into_iter().map(field_from_legacy).collect(),
                    ),
                });
            }

            // TX exec — `AT+CMD` (no params)
            message_types.push(MessageTypeDef {
                id: format!("tx-exec-{}", cmd_name),
                label: desc.clone().unwrap_or_else(|| cmd_name.clone()),
                pattern: format!("^AT{}", escaped_upper),
                direction: Some("tx".into()),
                category: cmd.category.clone(),
                color: None,
                summary_template: None,
                extraction: None,
                fields: None,
            });

            // RX response — `+CMD: values`
            if let Some(response_fields) = cmd.response_fields {
                let is_urc = cmd.is_urc.unwrap_or(false);
                let summary = if is_urc {
                    format!("URC: {}", cmd_name)
                } else {
                    format!("{} — {}", cmd_name, desc.clone().unwrap_or_default())
                };
                message_types.push(MessageTypeDef {
                    id: format!("rx-resp-{}", cmd_name),
                    label: desc.unwrap_or_else(|| cmd_name.clone()),
                    pattern: format!("^\\{}:\\s*", escaped_raw),
                    direction: Some("rx".into()),
                    category: cmd.category,
                    color: None,
                    summary_template: Some(summary),
                    extraction: Some(ExtractionDef {
                        method: Some("delimiter".into()),
                        prefix_pattern: Some(format!("^\\{}:\\s*", escaped_raw)),
                        delimiter: Some(",".into()),
                        quote_char: None,
                        pattern: None,
                    }),
                    fields: Some(
                        response_fields.into_iter().map(field_from_legacy).collect(),
                    ),
                });
            }
        }

        // Append standard AT patterns so migrated dictionaries don't need them.
        message_types.push(MessageTypeDef {
            id: "rx-ok".into(),
            label: "OK".into(),
            pattern: "^OK$".into(),
            direction: Some("rx".into()),
            category: None,
            color: Some("green".into()),
            summary_template: Some("OK".into()),
            extraction: None,
            fields: None,
        });
        message_types.push(MessageTypeDef {
            id: "rx-cme-error".into(),
            label: "CME Error".into(),
            pattern: "^\\+CME ERROR:\\s*".into(),
            direction: Some("rx".into()),
            category: None,
            color: Some("red".into()),
            summary_template: None,
            extraction: Some(ExtractionDef {
                method: Some("delimiter".into()),
                prefix_pattern: Some("^\\+CME ERROR:\\s*".into()),
                delimiter: None,
                quote_char: None,
                pattern: None,
            }),
            fields: Some(vec![FieldDef {
                name: "Code".into(),
                label: None,
                index: Some(0),
                description: None,
                values: None,
                color: None,
                byte_count: None,
                bits: None,
                format: None,
                encoding: None,
            }]),
        });
        message_types.push(MessageTypeDef {
            id: "rx-cms-error".into(),
            label: "CMS Error".into(),
            pattern: "^\\+CMS ERROR:\\s*".into(),
            direction: Some("rx".into()),
            category: None,
            color: Some("red".into()),
            summary_template: None,
            extraction: Some(ExtractionDef {
                method: Some("delimiter".into()),
                prefix_pattern: Some("^\\+CMS ERROR:\\s*".into()),
                delimiter: None,
                quote_char: None,
                pattern: None,
            }),
            fields: Some(vec![FieldDef {
                name: "Code".into(),
                label: None,
                index: Some(0),
                description: None,
                values: None,
                color: None,
                byte_count: None,
                bits: None,
                format: None,
                encoding: None,
            }]),
        });
        message_types.push(MessageTypeDef {
            id: "rx-error".into(),
            label: "ERROR".into(),
            pattern: "^ERROR$".into(),
            direction: Some("rx".into()),
            category: None,
            color: Some("red".into()),
            summary_template: Some("Error: ERROR".into()),
            extraction: None,
            fields: None,
        });
        message_types.push(MessageTypeDef {
            id: "tx-at".into(),
            label: "AT Command".into(),
            pattern: "^AT".into(),
            direction: Some("tx".into()),
            category: None,
            color: Some("cyan".into()),
            summary_template: None,
            extraction: None,
            fields: None,
        });

        Ok(ProtocolDictionaryDefinition {
            id: new_uuid_string(),
            kind: "protocol-dictionary".into(),
            name: legacy.name,
            description: legacy.description,
            version: legacy.version,
            vendor: legacy.vendor,
            framing: Some(FramingDef {
                method: Some("newline".into()),
                start_pattern: None,
                end_pattern: None,
                flag_byte: None,
                byte_stuffing: None,
                length_field: None,
            }),
            protocol_settings: Some(ProtocolSettings {
                delimiter: Some(",".into()),
                quote_char: Some("\"".into()),
                case_sensitive: Some(false),
            }),
            categories: legacy
                .categories
                .map(|m| {
                    m.into_iter()
                        .map(|(k, v)| {
                            (
                                k,
                                CategoryDef {
                                    label: v.label,
                                    color: v.color,
                                },
                            )
                        })
                        .collect()
                }),
            message_types,
            errors: legacy.errors,
        })
    }
}

// ===========================================================================
// L2 — Newline framing + delimiter extraction + classify / colorize
// ===========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FramingMethod {
    Newline,
    StartEnd,
    Regex,
    ByteFlag,
    LengthField,
}

impl FramingMethod {
    fn parse(method: Option<&str>) -> Self {
        match method {
            Some("startEnd") => FramingMethod::StartEnd,
            Some("regex") => FramingMethod::Regex,
            Some("byteFlag") => FramingMethod::ByteFlag,
            Some("lengthField") => FramingMethod::LengthField,
            _ => FramingMethod::Newline,
        }
    }
}

struct ExtractedField {
    name: String,
    label: Option<String>,
    value: String,
}

/// Protocol-agnostic decoder built from a `ProtocolDictionaryDefinition`.
/// L2 supports newline framing + delimiter-based field extraction — enough
/// for AT commands, NMEA, HL7, and similar text protocols.
pub struct ProtocolDictionaryDecoder {
    name: String,
    decoder_id: String,
    definition: ProtocolDictionaryDefinition,
    /// Pre-compiled message-type regexes paired with the index into
    /// `definition.message_types`.
    compiled_patterns: Vec<(Regex, usize)>,
    /// Pre-compiled extraction prefix regexes keyed by `MessageTypeDef.id`.
    extraction_prefixes: HashMap<String, Regex>,
    framing: FramingMethod,
    delimiter: char,
    quote_char: char,
    rx_buffer: Vec<u8>,
    tx_buffer: Vec<u8>,
}

impl ProtocolDictionaryDecoder {
    pub fn new(definition: ProtocolDictionaryDefinition) -> Self {
        let decoder_id = format!("proto-dict-{}", definition.id);
        let name = definition.name.clone();

        let (delimiter, quote_char, case_sensitive) = match definition.protocol_settings.as_ref() {
            Some(p) => (
                p.delimiter
                    .as_ref()
                    .and_then(|s| s.chars().next())
                    .unwrap_or(','),
                p.quote_char
                    .as_ref()
                    .and_then(|s| s.chars().next())
                    .unwrap_or('"'),
                p.case_sensitive.unwrap_or(false),
            ),
            None => (',', '"', false),
        };

        let framing = FramingMethod::parse(
            definition
                .framing
                .as_ref()
                .and_then(|f| f.method.as_deref()),
        );

        let mut compiled_patterns = Vec::new();
        let mut extraction_prefixes = HashMap::new();
        for (i, mt) in definition.message_types.iter().enumerate() {
            if let Some(re) = compile_regex(&mt.pattern, case_sensitive) {
                compiled_patterns.push((re, i));
            }
            if let Some(ex) = mt.extraction.as_ref() {
                if let Some(prefix) = ex.prefix_pattern.as_ref() {
                    if let Some(re) = compile_regex(prefix, case_sensitive) {
                        extraction_prefixes.insert(mt.id.clone(), re);
                    }
                }
            }
        }

        Self {
            name,
            decoder_id,
            definition,
            compiled_patterns,
            extraction_prefixes,
            framing,
            delimiter,
            quote_char,
            rx_buffer: Vec::new(),
            tx_buffer: Vec::new(),
        }
    }

    /// Definition inspection hook (useful for tests + diagnostic UI).
    pub fn definition(&self) -> &ProtocolDictionaryDefinition {
        &self.definition
    }

    fn buffer_mut(&mut self, direction: Direction) -> &mut Vec<u8> {
        match direction {
            Direction::Rx => &mut self.rx_buffer,
            Direction::Tx => &mut self.tx_buffer,
        }
    }

    /// Append `data` to the direction buffer, then drain complete lines
    /// (split on `\r` or `\n`; empty lines dropped; remainder kept).
    fn buffer_and_split_lines(&mut self, data: &[u8], direction: Direction) -> Vec<String> {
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

    /// Split data into per-line segments preserving the line-ending chars.
    /// Used by `colorize` so the output keeps its visual line breaks.
    fn split_preserving_endings(&self, data: &[u8]) -> Vec<String> {
        let text = match std::str::from_utf8(data) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let mut out = Vec::new();
        let mut current = String::new();
        for ch in text.chars() {
            current.push(ch);
            if ch == '\n' || ch == '\r' {
                out.push(std::mem::take(&mut current));
            }
        }
        if !current.is_empty() {
            out.push(current);
        }
        out
    }

    fn classify(&self, trimmed: &str, direction: Direction) -> DecodedMessage {
        for (regex, index) in &self.compiled_patterns {
            let mt = &self.definition.message_types[*index];
            if !direction_matches(mt.direction.as_deref(), direction) {
                continue;
            }
            if regex.is_match(trimmed) {
                return self.build_message(trimmed, mt, direction);
            }
        }
        // No match — plain gray message (matches Swift fallback).
        DecodedMessage {
            decoder_name: self.name.clone(),
            summary: trimmed.to_string(),
            raw: trimmed.to_string(),
            fields: Vec::new(),
            direction,
            timestamp: now_millis(),
            color: MessageColor::Gray,
        }
    }

    fn classify_color(&self, text: &str, direction: Direction) -> MessageColor {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return MessageColor::Gray;
        }
        for (regex, index) in &self.compiled_patterns {
            let mt = &self.definition.message_types[*index];
            if !direction_matches(mt.direction.as_deref(), direction) {
                continue;
            }
            if regex.is_match(trimmed) {
                return self.resolve_color(mt);
            }
        }
        MessageColor::Gray
    }

    fn build_message(
        &self,
        text: &str,
        mt: &MessageTypeDef,
        direction: Direction,
    ) -> DecodedMessage {
        let color = self.resolve_color(mt);
        let fields = self.extract_fields(text, mt);
        let summary = build_summary(text, mt, &fields);

        DecodedMessage {
            decoder_name: self.name.clone(),
            summary,
            raw: text.to_string(),
            fields: fields
                .into_iter()
                .map(|f| DecodedField {
                    name: f.label.unwrap_or(f.name),
                    value: f.value,
                })
                .collect(),
            direction,
            timestamp: now_millis(),
            color,
        }
    }

    fn resolve_color(&self, mt: &MessageTypeDef) -> MessageColor {
        if let Some(c) = mt.color.as_deref() {
            return color_for(c);
        }
        if let Some(cat) = mt.category.as_deref() {
            if let Some(cats) = self.definition.categories.as_ref() {
                if let Some(cat_def) = cats.get(cat) {
                    return color_for(&cat_def.color);
                }
            }
        }
        MessageColor::Gray
    }

    fn extract_fields(&self, text: &str, mt: &MessageTypeDef) -> Vec<ExtractedField> {
        let fields = match mt.fields.as_ref() {
            Some(f) if !f.is_empty() => f,
            _ => return Vec::new(),
        };
        let method = mt
            .extraction
            .as_ref()
            .and_then(|e| e.method.as_deref())
            .unwrap_or("delimiter");
        match method {
            "delimiter" => self.extract_delimiter(text, mt, fields),
            // "regex" and "sequential" arrive in L3+.
            _ => Vec::new(),
        }
    }

    fn extract_delimiter(
        &self,
        text: &str,
        mt: &MessageTypeDef,
        fields: &[FieldDef],
    ) -> Vec<ExtractedField> {
        let mut work: String = text.to_string();

        if let Some(prefix) = self.extraction_prefixes.get(&mt.id) {
            if let Some(m) = prefix.find(&work) {
                work = work[m.end()..].to_string();
            }
        }

        let ex = mt.extraction.as_ref();
        let delim = ex
            .and_then(|e| e.delimiter.as_ref())
            .and_then(|s| s.chars().next())
            .unwrap_or(self.delimiter);
        let quote = ex
            .and_then(|e| e.quote_char.as_ref())
            .and_then(|s| s.chars().next())
            .unwrap_or(self.quote_char);

        let values = split_quoted(&work, delim, quote);

        let mut out = Vec::new();
        for fd in fields {
            let idx = match fd.index {
                Some(i) => i,
                None => continue,
            };
            let raw = match values.get(idx) {
                Some(v) => v.clone(),
                None => continue,
            };
            out.push(ExtractedField {
                name: fd.name.clone(),
                label: fd.label.clone(),
                value: resolve_field_value(&raw, fd),
            });
        }
        out
    }

    /// Return the bytes for `data` with ANSI SGR color codes wrapping each
    /// classified line. Returns `None` for framing methods that don't have a
    /// per-line colorize view yet (everything except newline in this layer).
    pub fn colorize(&self, data: &[u8], direction: Direction) -> Option<Vec<u8>> {
        if self.framing != FramingMethod::Newline {
            return None;
        }
        let segments = self.split_preserving_endings(data);
        if segments.is_empty() {
            return None;
        }

        let mut out = String::new();
        for seg in segments {
            let color = self.classify_color(&seg, direction);
            out.push_str(sgr_code_for(color));
            out.push_str(&seg);
            out.push_str("\x1b[0m");
        }
        if out.is_empty() {
            None
        } else {
            Some(out.into_bytes())
        }
    }
}

impl ProtocolDecoder for ProtocolDictionaryDecoder {
    fn name(&self) -> &str {
        &self.name
    }
    fn id(&self) -> &str {
        &self.decoder_id
    }
    fn process(&mut self, data: &[u8], direction: Direction) -> Vec<DecodedMessage> {
        // L2 only handles newline framing; other framings arrive in L4.
        let lines = match self.framing {
            FramingMethod::Newline => self.buffer_and_split_lines(data, direction),
            _ => Vec::new(),
        };
        lines
            .into_iter()
            .map(|l| self.classify(&l, direction))
            .collect()
    }
    fn reset(&mut self) {
        self.rx_buffer.clear();
        self.tx_buffer.clear();
    }
}

// ---------- Stateless helpers ----------

fn compile_regex(pattern: &str, case_sensitive: bool) -> Option<Regex> {
    RegexBuilder::new(pattern)
        .case_insensitive(!case_sensitive)
        .build()
        .ok()
}

fn direction_matches(rule_dir: Option<&str>, incoming: Direction) -> bool {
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

/// Split a delimited string, respecting quoted spans. Quote characters are
/// stripped from the output; leading/trailing whitespace on each field is
/// trimmed.
fn split_quoted(input: &str, delim: char, quote: char) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in input.chars() {
        if ch == quote {
            in_quotes = !in_quotes;
        } else if ch == delim && !in_quotes {
            result.push(current.trim().to_string());
            current.clear();
        } else {
            current.push(ch);
        }
    }
    let trimmed = current.trim().to_string();
    if !trimmed.is_empty() || !result.is_empty() {
        result.push(trimmed);
    }
    result
}

fn resolve_field_value(raw: &str, fd: &FieldDef) -> String {
    match fd.values.as_ref() {
        Some(m) => match m.get(raw) {
            Some(mapped) => format!("{} ({})", raw, mapped),
            None => raw.to_string(),
        },
        None => raw.to_string(),
    }
}

fn build_summary(text: &str, mt: &MessageTypeDef, fields: &[ExtractedField]) -> String {
    let template = match mt.summary_template.as_ref() {
        Some(t) => t,
        None => return mt.label.clone(),
    };
    let mut result = template.replace("{__raw__}", text);
    for f in fields {
        result = result.replace(&format!("{{{}}}", f.name), &f.value);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_definition() -> ProtocolDictionaryDefinition {
        ProtocolDictionaryDefinition {
            id: new_uuid_string(),
            kind: "protocol-dictionary".into(),
            name: "Minimal".into(),
            description: None,
            version: None,
            vendor: None,
            framing: None,
            protocol_settings: None,
            categories: None,
            message_types: Vec::new(),
            errors: None,
        }
    }

    fn sample_at_definition() -> ProtocolDictionaryDefinition {
        let mut categories = BTreeMap::new();
        categories.insert(
            "network".into(),
            CategoryDef {
                label: "Network".into(),
                color: "cyan".into(),
            },
        );
        let mut cme_errors = BTreeMap::new();
        cme_errors.insert("10".into(), "SIM not inserted".into());
        let mut errors = BTreeMap::new();
        errors.insert("CME".into(), cme_errors);

        ProtocolDictionaryDefinition {
            id: new_uuid_string(),
            kind: "protocol-dictionary".into(),
            name: "Test AT Modem".into(),
            description: Some("Test AT modem dictionary".into()),
            version: Some("1.0".into()),
            vendor: Some("TestCorp".into()),
            framing: Some(FramingDef {
                method: Some("newline".into()),
                start_pattern: None,
                end_pattern: None,
                flag_byte: None,
                byte_stuffing: None,
                length_field: None,
            }),
            protocol_settings: Some(ProtocolSettings {
                delimiter: Some(",".into()),
                quote_char: Some("\"".into()),
                case_sensitive: Some(false),
            }),
            categories: Some(categories),
            message_types: vec![MessageTypeDef {
                id: "csq-resp".into(),
                label: "Signal Quality".into(),
                pattern: "^\\+CSQ:\\s*".into(),
                direction: Some("rx".into()),
                category: Some("network".into()),
                color: None,
                summary_template: Some("Signal: {RSSI} dBm".into()),
                extraction: Some(ExtractionDef {
                    method: Some("delimiter".into()),
                    prefix_pattern: Some("^\\+CSQ:\\s*".into()),
                    delimiter: Some(",".into()),
                    quote_char: None,
                    pattern: None,
                }),
                fields: Some(vec![FieldDef {
                    name: "RSSI".into(),
                    label: None,
                    index: Some(0),
                    description: None,
                    values: None,
                    color: None,
                    byte_count: None,
                    bits: None,
                    format: None,
                    encoding: None,
                }]),
            }],
            errors: Some(errors),
        }
    }

    #[test]
    fn test_round_trip_encode_decode() {
        let original = sample_at_definition();
        let encoded = serde_json::to_string(&original).unwrap();
        let decoded: ProtocolDictionaryDefinition = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.name, original.name);
        assert_eq!(decoded.kind, "protocol-dictionary");
        assert_eq!(decoded.vendor.as_deref(), Some("TestCorp"));
        assert_eq!(decoded.message_types.len(), 1);
        assert_eq!(
            decoded.errors.as_ref().unwrap()["CME"]["10"],
            "SIM not inserted"
        );
    }

    #[test]
    fn test_minimal_definition_round_trip() {
        let original = minimal_definition();
        let encoded = serde_json::to_string(&original).unwrap();
        let decoded: ProtocolDictionaryDefinition = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.name, "Minimal");
        assert!(decoded.message_types.is_empty());
        assert!(decoded.vendor.is_none());
        assert!(decoded.categories.is_none());
        assert!(decoded.errors.is_none());
    }

    #[test]
    fn test_wire_format_is_camel_case() {
        // Spot-check that renamed fields land on the wire with the keys the
        // Swift reference uses, so cross-platform JSON files stay compatible.
        let def = sample_at_definition();
        let encoded = serde_json::to_string(&def).unwrap();
        assert!(encoded.contains("\"messageTypes\""));
        assert!(encoded.contains("\"summaryTemplate\""));
        assert!(encoded.contains("\"prefixPattern\""));
        assert!(encoded.contains("\"protocol\""));
        assert!(!encoded.contains("message_types"));
        assert!(!encoded.contains("protocol_settings"));
    }

    #[test]
    fn test_load_definition_from_disk() {
        let dir = std::env::temp_dir().join(format!("macterm-pd-load-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.json");
        fs::write(&path, serde_json::to_vec(&sample_at_definition()).unwrap()).unwrap();

        let loaded = ProtocolDictionaryDefinition::load_from_path(&path).unwrap();
        assert_eq!(loaded.name, "Test AT Modem");
        assert_eq!(loaded.kind, "protocol-dictionary");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_load_definition_rejects_invalid_type() {
        let dir = std::env::temp_dir().join(format!("macterm-pd-badtype-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wrong.json");
        fs::write(
            &path,
            r#"{"type":"json-decoder","name":"x","messageTypes":[]}"#,
        )
        .unwrap();

        let err = ProtocolDictionaryDefinition::load_from_path(&path).unwrap_err();
        assert!(err.contains("json-decoder") || err.contains("protocol-dictionary"));

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_load_definition_rejects_invalid_json() {
        let dir = std::env::temp_dir().join(format!("macterm-pd-badjson-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bad.json");
        fs::write(&path, "not valid json").unwrap();

        let err = ProtocolDictionaryDefinition::load_from_path(&path);
        assert!(err.is_err());

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_legacy_at_dictionary_migration() {
        let legacy_json = r#"{
            "type": "at-dictionary",
            "name": "Legacy Modem",
            "vendor": "OldCorp",
            "commands": {
                "+CSQ": {
                    "description": "Signal quality",
                    "category": "network",
                    "responseFields": [
                        { "name": "RSSI", "index": 0, "values": { "99": "Unknown" } }
                    ]
                }
            },
            "categories": {
                "network": { "label": "Network", "color": "cyan" }
            },
            "errors": {
                "CME": { "10": "SIM not inserted" }
            }
        }"#;
        let def =
            ProtocolDictionaryDefinition::from_legacy_at_dictionary(legacy_json.as_bytes())
                .unwrap();

        assert_eq!(def.kind, "protocol-dictionary");
        assert_eq!(def.name, "Legacy Modem");
        assert_eq!(def.vendor.as_deref(), Some("OldCorp"));
        assert!(!def.message_types.is_empty());
        assert_eq!(
            def.errors.as_ref().unwrap()["CME"]["10"],
            "SIM not inserted"
        );
        assert!(def.categories.as_ref().unwrap().contains_key("network"));
    }

    #[test]
    fn test_load_legacy_at_dictionary_from_disk() {
        let dir = std::env::temp_dir().join(format!("macterm-pd-legacy-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("legacy.json");
        fs::write(
            &path,
            r#"{"type":"at-dictionary","name":"Legacy Test","commands":{"+CSQ":{"description":"Signal"}}}"#,
        )
        .unwrap();

        let loaded = ProtocolDictionaryDefinition::load_from_path(&path).unwrap();
        assert_eq!(loaded.name, "Legacy Test");
        assert_eq!(loaded.kind, "protocol-dictionary");
        // The legacy loader seeds the standard AT message types even when
        // the source only had one command.
        assert!(!loaded.message_types.is_empty());

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_legacy_migration_emits_tx_and_rx_patterns() {
        let legacy = r#"{
            "type": "at-dictionary",
            "name": "T",
            "commands": {
                "+FOO": {
                    "description": "Foo",
                    "category": "c1",
                    "writeFields": [{"name":"x","index":0}],
                    "responseFields": [{"name":"y","index":0}]
                }
            }
        }"#;
        let def =
            ProtocolDictionaryDefinition::from_legacy_at_dictionary(legacy.as_bytes()).unwrap();
        let ids: Vec<_> = def.message_types.iter().map(|m| m.id.as_str()).collect();
        assert!(ids.contains(&"tx-write-+FOO"), "tx-write expected; got {:?}", ids);
        assert!(ids.contains(&"tx-exec-+FOO"));
        assert!(ids.contains(&"rx-resp-+FOO"));
        // Standard tail appended to every migration.
        assert!(ids.contains(&"rx-ok"));
        assert!(ids.contains(&"rx-error"));
        assert!(ids.contains(&"tx-at"));
    }

    #[test]
    fn test_legacy_rejects_non_at_dictionary_type() {
        let bad = r#"{"type":"protocol-dictionary","name":"x","commands":{}}"#;
        let err = ProtocolDictionaryDefinition::from_legacy_at_dictionary(bad.as_bytes())
            .unwrap_err();
        assert!(err.contains("at-dictionary"));
    }

    // ============================================================
    // L2 — Decoder behavior: classify / extract / colorize.
    //
    // The fixtures below mirror the Swift tests in
    // `MacTermTests/ProtocolDictionaryDecoderTests.swift`.
    // ============================================================

    fn rx_resp(
        id: &str,
        label: &str,
        pattern: &str,
        category: Option<&str>,
        extraction: Option<ExtractionDef>,
        fields: Option<Vec<FieldDef>>,
        summary_template: Option<&str>,
    ) -> MessageTypeDef {
        MessageTypeDef {
            id: id.into(),
            label: label.into(),
            pattern: pattern.into(),
            direction: Some("rx".into()),
            category: category.map(String::from),
            color: None,
            summary_template: summary_template.map(String::from),
            extraction,
            fields,
        }
    }

    fn simple_field(name: &str, index: usize) -> FieldDef {
        FieldDef {
            name: name.into(),
            label: None,
            index: Some(index),
            description: None,
            values: None,
            color: None,
            byte_count: None,
            bits: None,
            format: None,
            encoding: None,
        }
    }

    fn field_with_values(name: &str, index: usize, pairs: &[(&str, &str)]) -> FieldDef {
        let mut values = BTreeMap::new();
        for (k, v) in pairs {
            values.insert((*k).into(), (*v).into());
        }
        FieldDef {
            name: name.into(),
            label: None,
            index: Some(index),
            description: None,
            values: Some(values),
            color: None,
            byte_count: None,
            bits: None,
            format: None,
            encoding: None,
        }
    }

    fn at_modem_definition() -> ProtocolDictionaryDefinition {
        let mut categories = BTreeMap::new();
        categories.insert(
            "network".into(),
            CategoryDef {
                label: "Network".into(),
                color: "cyan".into(),
            },
        );
        categories.insert(
            "sim".into(),
            CategoryDef {
                label: "SIM".into(),
                color: "magenta".into(),
            },
        );

        let message_types = vec![
            rx_resp(
                "csq-resp",
                "Signal Quality",
                r"^\+CSQ:\s*",
                Some("network"),
                Some(ExtractionDef {
                    method: Some("delimiter".into()),
                    prefix_pattern: Some(r"^\+CSQ:\s*".into()),
                    delimiter: Some(",".into()),
                    quote_char: None,
                    pattern: None,
                }),
                Some(vec![
                    field_with_values("RSSI", 0, &[("0", "≤ -113 dBm"), ("31", "≥ -51 dBm"), ("99", "Unknown")]),
                    field_with_values("BER", 1, &[("99", "Unknown")]),
                ]),
                Some("Signal: {RSSI} dBm"),
            ),
            rx_resp(
                "cpin-resp",
                "SIM PIN Status",
                r"^\+CPIN:\s*",
                Some("sim"),
                Some(ExtractionDef {
                    method: Some("delimiter".into()),
                    prefix_pattern: Some(r"^\+CPIN:\s*".into()),
                    delimiter: Some(",".into()),
                    quote_char: None,
                    pattern: None,
                }),
                Some(vec![field_with_values(
                    "Status",
                    0,
                    &[("READY", "SIM ready"), ("SIM PIN", "PIN required")],
                )]),
                None,
            ),
            rx_resp(
                "cops-resp",
                "Operator",
                r"^\+COPS:\s*",
                Some("network"),
                Some(ExtractionDef {
                    method: Some("delimiter".into()),
                    prefix_pattern: Some(r"^\+COPS:\s*".into()),
                    delimiter: Some(",".into()),
                    quote_char: Some("\"".into()),
                    pattern: None,
                }),
                Some(vec![
                    simple_field("Mode", 0),
                    simple_field("Format", 1),
                    simple_field("Operator", 2),
                    field_with_values("AcT", 3, &[("0", "GSM"), ("7", "LTE")]),
                ]),
                None,
            ),
            MessageTypeDef {
                id: "creg-write".into(),
                label: "Set CREG".into(),
                pattern: r"^AT\+CREG=".into(),
                direction: Some("tx".into()),
                category: Some("network".into()),
                color: None,
                summary_template: None,
                extraction: Some(ExtractionDef {
                    method: Some("delimiter".into()),
                    prefix_pattern: Some(r"^AT\+CREG=".into()),
                    delimiter: Some(",".into()),
                    quote_char: None,
                    pattern: None,
                }),
                fields: Some(vec![field_with_values(
                    "Mode",
                    0,
                    &[("0", "Disable URC"), ("1", "Enable URC")],
                )]),
            },
            MessageTypeDef {
                id: "csq-cmd".into(),
                label: "Signal Quality".into(),
                pattern: r"^AT\+CSQ".into(),
                direction: Some("tx".into()),
                category: Some("network".into()),
                color: None,
                summary_template: Some("Command: +CSQ — Signal quality".into()),
                extraction: None,
                fields: None,
            },
            MessageTypeDef {
                id: "rx-ok".into(),
                label: "OK".into(),
                pattern: "^OK$".into(),
                direction: Some("rx".into()),
                category: None,
                color: Some("green".into()),
                summary_template: Some("OK".into()),
                extraction: None,
                fields: None,
            },
            MessageTypeDef {
                id: "rx-cme-error".into(),
                label: "CME Error".into(),
                pattern: r"^\+CME ERROR:\s*".into(),
                direction: Some("rx".into()),
                category: None,
                color: Some("red".into()),
                summary_template: None,
                extraction: Some(ExtractionDef {
                    method: Some("delimiter".into()),
                    prefix_pattern: Some(r"^\+CME ERROR:\s*".into()),
                    delimiter: None,
                    quote_char: None,
                    pattern: None,
                }),
                fields: Some(vec![simple_field("Code", 0)]),
            },
            MessageTypeDef {
                id: "rx-error".into(),
                label: "ERROR".into(),
                pattern: "^ERROR$".into(),
                direction: Some("rx".into()),
                category: None,
                color: Some("red".into()),
                summary_template: Some("Error: ERROR".into()),
                extraction: None,
                fields: None,
            },
        ];

        ProtocolDictionaryDefinition {
            id: new_uuid_string(),
            kind: "protocol-dictionary".into(),
            name: "Test AT Modem".into(),
            description: None,
            version: None,
            vendor: None,
            framing: Some(FramingDef {
                method: Some("newline".into()),
                start_pattern: None,
                end_pattern: None,
                flag_byte: None,
                byte_stuffing: None,
                length_field: None,
            }),
            protocol_settings: Some(ProtocolSettings {
                delimiter: Some(",".into()),
                quote_char: Some("\"".into()),
                case_sensitive: Some(false),
            }),
            categories: Some(categories),
            message_types,
            errors: None,
        }
    }

    fn nmea_definition() -> ProtocolDictionaryDefinition {
        let message_types = vec![
            rx_resp(
                "gpgga",
                "GGA Fix",
                r"^\$GPGGA,",
                None,
                Some(ExtractionDef {
                    method: Some("delimiter".into()),
                    prefix_pattern: Some(r"^\$GPGGA,".into()),
                    delimiter: Some(",".into()),
                    quote_char: None,
                    pattern: None,
                }),
                Some(vec![
                    simple_field("Time", 0),
                    simple_field("Lat", 1),
                    simple_field("NS", 2),
                    simple_field("Lon", 3),
                    simple_field("EW", 4),
                ]),
                Some("Fix: {Lat} {NS}, {Lon} {EW}"),
            ),
            rx_resp(
                "gprmc",
                "RMC Nav",
                r"^\$GPRMC,",
                None,
                Some(ExtractionDef {
                    method: Some("delimiter".into()),
                    prefix_pattern: Some(r"^\$GPRMC,".into()),
                    delimiter: Some(",".into()),
                    quote_char: None,
                    pattern: None,
                }),
                Some(vec![
                    simple_field("Time", 0),
                    field_with_values("Status", 1, &[("A", "Active"), ("V", "Void")]),
                ]),
                None,
            ),
        ];

        ProtocolDictionaryDefinition {
            id: new_uuid_string(),
            kind: "protocol-dictionary".into(),
            name: "NMEA GPS".into(),
            description: None,
            version: None,
            vendor: None,
            framing: Some(FramingDef {
                method: Some("newline".into()),
                start_pattern: None,
                end_pattern: None,
                flag_byte: None,
                byte_stuffing: None,
                length_field: None,
            }),
            protocol_settings: Some(ProtocolSettings {
                delimiter: Some(",".into()),
                quote_char: None,
                case_sensitive: Some(true),
            }),
            categories: None,
            message_types,
            errors: None,
        }
    }

    fn hl7_definition() -> ProtocolDictionaryDefinition {
        let message_types = vec![rx_resp(
            "msh",
            "Message Header",
            r"^MSH\|",
            None,
            Some(ExtractionDef {
                method: Some("delimiter".into()),
                prefix_pattern: Some(r"^MSH\|".into()),
                delimiter: Some("|".into()),
                quote_char: None,
                pattern: None,
            }),
            Some(vec![
                simple_field("SendingApp", 1),
                simple_field("SendingFacility", 2),
            ]),
            None,
        )];

        ProtocolDictionaryDefinition {
            id: new_uuid_string(),
            kind: "protocol-dictionary".into(),
            name: "HL7 v2".into(),
            description: None,
            version: None,
            vendor: None,
            framing: Some(FramingDef {
                method: Some("newline".into()),
                start_pattern: None,
                end_pattern: None,
                flag_byte: None,
                byte_stuffing: None,
                length_field: None,
            }),
            protocol_settings: Some(ProtocolSettings {
                delimiter: Some("|".into()),
                quote_char: None,
                case_sensitive: None,
            }),
            categories: None,
            message_types,
            errors: None,
        }
    }

    fn make_at_decoder() -> ProtocolDictionaryDecoder {
        ProtocolDictionaryDecoder::new(at_modem_definition())
    }

    #[test]
    fn test_decoder_id_format() {
        let decoder = make_at_decoder();
        assert!(decoder.id().starts_with("proto-dict-"));
    }

    #[test]
    fn test_decoder_name_matches_definition() {
        let decoder = make_at_decoder();
        assert_eq!(decoder.name(), "Test AT Modem");
    }

    #[test]
    fn test_at_command_detection() {
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"AT+CSQ\r\n", Direction::Tx);
        assert_eq!(msgs.len(), 1);
        assert!(
            msgs[0].summary.contains("Signal quality"),
            "got: {}",
            msgs[0].summary
        );
    }

    #[test]
    fn test_at_write_command_with_params() {
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"AT+CREG=1\r\n", Direction::Tx);
        assert_eq!(msgs.len(), 1);
        let mode = msgs[0].fields.iter().find(|f| f.name == "Mode").unwrap();
        assert_eq!(mode.value, "1 (Enable URC)");
    }

    #[test]
    fn test_ok_response() {
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"OK\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Green);
        assert_eq!(msgs[0].summary, "OK");
    }

    #[test]
    fn test_error_response() {
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"ERROR\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Red);
    }

    #[test]
    fn test_cme_error_classified_red() {
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"+CME ERROR: 10\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Red);
        assert_eq!(msgs[0].fields[0].value, "10");
    }

    #[test]
    fn test_response_with_field_names() {
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"+CSQ: 15,99\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].fields.len(), 2);
        assert_eq!(msgs[0].fields[0].name, "RSSI");
        assert_eq!(msgs[0].fields[0].value, "15");
        assert_eq!(msgs[0].fields[1].name, "BER");
        assert_eq!(msgs[0].fields[1].value, "99 (Unknown)");
    }

    #[test]
    fn test_value_map_lookup_on_known_value() {
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"+CSQ: 0,0\r\n", Direction::Rx);
        let rssi = msgs[0].fields.iter().find(|f| f.name == "RSSI").unwrap();
        assert_eq!(rssi.value, "0 (≤ -113 dBm)");
    }

    #[test]
    fn test_category_color_applied() {
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"+CSQ: 15,99\r\n", Direction::Rx);
        // "network" category → cyan, even though the message type has no
        // color of its own.
        assert_eq!(msgs[0].color, MessageColor::Cyan);
    }

    #[test]
    fn test_sim_category_color() {
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"+CPIN: READY\r\n", Direction::Rx);
        assert_eq!(msgs[0].color, MessageColor::Magenta);
    }

    #[test]
    fn test_quoted_string_in_response() {
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"+COPS: 0,0,\"T-Mobile, Inc.\",7\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        let operator = msgs[0]
            .fields
            .iter()
            .find(|f| f.name == "Operator")
            .unwrap();
        // Quote chars stripped, delimiter inside quotes ignored.
        assert_eq!(operator.value, "T-Mobile, Inc.");
        let act = msgs[0].fields.iter().find(|f| f.name == "AcT").unwrap();
        assert_eq!(act.value, "7 (LTE)");
    }

    #[test]
    fn test_summary_template_interpolation() {
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"+CSQ: 15,99\r\n", Direction::Rx);
        assert_eq!(msgs[0].summary, "Signal: 15 dBm");
    }

    #[test]
    fn test_nmea_gpgga_extracts_fields() {
        let mut decoder = ProtocolDictionaryDecoder::new(nmea_definition());
        let msgs = decoder.process(
            b"$GPGGA,123519,4807.038,N,01131.000,E,1,08\r\n",
            Direction::Rx,
        );
        assert_eq!(msgs.len(), 1);
        let lat = msgs[0].fields.iter().find(|f| f.name == "Lat").unwrap();
        assert_eq!(lat.value, "4807.038");
        assert_eq!(msgs[0].summary, "Fix: 4807.038 N, 01131.000 E");
    }

    #[test]
    fn test_nmea_gprmc_value_map() {
        let mut decoder = ProtocolDictionaryDecoder::new(nmea_definition());
        let msgs = decoder.process(b"$GPRMC,123519,A,4807.038,N\r\n", Direction::Rx);
        let status = msgs[0]
            .fields
            .iter()
            .find(|f| f.name == "Status")
            .unwrap();
        assert_eq!(status.value, "A (Active)");
    }

    #[test]
    fn test_hl7_msh_pipe_delimiter() {
        let mut decoder = ProtocolDictionaryDecoder::new(hl7_definition());
        let msgs = decoder.process(
            b"MSH|^~\\&|ADT1|MCM|LABADT|MCM|...\r\n",
            Direction::Rx,
        );
        assert_eq!(msgs.len(), 1);
        let sending_app = msgs[0]
            .fields
            .iter()
            .find(|f| f.name == "SendingApp")
            .unwrap();
        assert_eq!(sending_app.value, "ADT1");
    }

    #[test]
    fn test_direction_filtering() {
        let mut decoder = make_at_decoder();
        // csq-resp is rx-only. Sending on TX shouldn't match it; falls back
        // to gray plain message because no other rule matches "+CSQ: ..." on
        // TX.
        let tx = decoder.process(b"+CSQ: 15,99\r\n", Direction::Tx);
        assert_eq!(tx.len(), 1);
        assert_eq!(tx[0].color, MessageColor::Gray);

        let rx = decoder.process(b"+CSQ: 15,99\r\n", Direction::Rx);
        assert_eq!(rx[0].color, MessageColor::Cyan);
    }

    #[test]
    fn test_first_matching_rule_wins() {
        // +CPIN matches cpin-resp (magenta) before csq-resp.
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"+CPIN: READY\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        let status = msgs[0]
            .fields
            .iter()
            .find(|f| f.name == "Status")
            .unwrap();
        assert_eq!(status.value, "READY (SIM ready)");
    }

    #[test]
    fn test_partial_line_buffered_across_calls() {
        let mut decoder = make_at_decoder();
        let first = decoder.process(b"+CS", Direction::Rx);
        assert!(first.is_empty());
        let second = decoder.process(b"Q: 15,99\r\n", Direction::Rx);
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].summary, "Signal: 15 dBm");
    }

    #[test]
    fn test_multiple_lines_in_one_chunk() {
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"OK\r\nERROR\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].color, MessageColor::Green);
        assert_eq!(msgs[1].color, MessageColor::Red);
    }

    #[test]
    fn test_reset_clears_buffers() {
        let mut decoder = make_at_decoder();
        let _ = decoder.process(b"+CS", Direction::Rx);
        decoder.reset();
        // No buffered remainder should merge with this fresh line.
        let msgs = decoder.process(b"OK\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].summary, "OK");
    }

    #[test]
    fn test_separate_tx_rx_buffers() {
        let mut decoder = make_at_decoder();
        let _ = decoder.process(b"AT+", Direction::Tx); // TX partial
        let _ = decoder.process(b"O", Direction::Rx); // RX partial
        // Completing TX shouldn't drain RX.
        let tx_done = decoder.process(b"CSQ\r\n", Direction::Tx);
        assert_eq!(tx_done.len(), 1);
        let rx_done = decoder.process(b"K\r\n", Direction::Rx);
        assert_eq!(rx_done.len(), 1);
        assert_eq!(rx_done[0].summary, "OK");
    }

    #[test]
    fn test_empty_message_types_falls_back_to_gray() {
        let def = ProtocolDictionaryDefinition {
            id: new_uuid_string(),
            kind: "protocol-dictionary".into(),
            name: "Empty".into(),
            description: None,
            version: None,
            vendor: None,
            framing: None,
            protocol_settings: None,
            categories: None,
            message_types: Vec::new(),
            errors: None,
        };
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(b"hello world\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Gray);
        assert_eq!(msgs[0].summary, "hello world");
    }

    #[test]
    fn test_invalid_regex_skipped() {
        // First rule has invalid regex (should compile to None, skipped);
        // the second should still match.
        let mut def = at_modem_definition();
        def.message_types.insert(
            0,
            MessageTypeDef {
                id: "bad".into(),
                label: "Bad".into(),
                pattern: "[invalid".into(),
                direction: Some("rx".into()),
                category: None,
                color: Some("yellow".into()),
                summary_template: None,
                extraction: None,
                fields: None,
            },
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(b"OK\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Green);
    }

    #[test]
    fn test_case_insensitive_matching() {
        // case_sensitive = false (default for AT dict).
        let mut decoder = make_at_decoder();
        // Lower-case variant of +CSQ should still match the rx csq-resp rule.
        let msgs = decoder.process(b"+csq: 15,99\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Cyan);
    }

    #[test]
    fn test_case_sensitive_matching() {
        // NMEA dict has case_sensitive = true.
        let mut decoder = ProtocolDictionaryDecoder::new(nmea_definition());
        let msgs = decoder.process(b"$gpgga,123519,4807.038,N\r\n", Direction::Rx);
        // Lower-case variant shouldn't match GPGGA → falls back to gray.
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Gray);
    }

    #[test]
    fn test_direction_preserved_in_output() {
        let mut decoder = make_at_decoder();
        let tx = decoder.process(b"AT+CSQ\r\n", Direction::Tx);
        assert_eq!(tx[0].direction, Direction::Tx);
        let rx = decoder.process(b"OK\r\n", Direction::Rx);
        assert_eq!(rx[0].direction, Direction::Rx);
    }

    #[test]
    fn test_colorize_produces_ansi_for_ok() {
        let decoder = make_at_decoder();
        let out = decoder.colorize(b"OK\r\n", Direction::Rx).unwrap();
        let s = std::str::from_utf8(&out).unwrap();
        assert!(s.contains("\x1b[32m"), "expected green SGR, got {:?}", s);
        assert!(s.contains("\x1b[0m"));
    }

    #[test]
    fn test_colorize_with_category_color() {
        let decoder = make_at_decoder();
        let out = decoder
            .colorize(b"+CPIN: READY\r\n", Direction::Rx)
            .unwrap();
        let s = std::str::from_utf8(&out).unwrap();
        assert!(s.contains("\x1b[35m"), "expected magenta SGR, got {:?}", s);
    }

    #[test]
    fn test_unicode_preserved_in_messages() {
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"+CSQ: 0,99\r\n", Direction::Rx);
        let rssi = msgs[0].fields.iter().find(|f| f.name == "RSSI").unwrap();
        // The value-map label contains "≤" (U+2264) — it must survive round-trip.
        assert_eq!(rssi.value, "0 (≤ -113 dBm)");
    }

    #[test]
    fn test_raw_preserved_on_decoded_message() {
        let mut decoder = make_at_decoder();
        let msgs = decoder.process(b"+CSQ: 15,99\r\n", Direction::Rx);
        assert_eq!(msgs[0].raw, "+CSQ: 15,99");
    }

    #[test]
    fn test_summary_raw_token_substitution() {
        let def = ProtocolDictionaryDefinition {
            id: new_uuid_string(),
            kind: "protocol-dictionary".into(),
            name: "T".into(),
            description: None,
            version: None,
            vendor: None,
            framing: Some(FramingDef {
                method: Some("newline".into()),
                start_pattern: None,
                end_pattern: None,
                flag_byte: None,
                byte_stuffing: None,
                length_field: None,
            }),
            protocol_settings: None,
            categories: None,
            message_types: vec![MessageTypeDef {
                id: "echo".into(),
                label: "Echo".into(),
                pattern: ".".into(),
                direction: None,
                category: None,
                color: Some("cyan".into()),
                summary_template: Some("Got: {__raw__}".into()),
                extraction: None,
                fields: None,
            }],
            errors: None,
        };
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(b"hello\r\n", Direction::Rx);
        assert_eq!(msgs[0].summary, "Got: hello");
    }
}
