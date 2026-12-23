//! Protocol-agnostic decoder driven by a JSON schema. Schema fields mirror
//! the Swift reference `legacy/swift/Binate/Models/ProtocolDictionaryDecoder.swift` 1:1
//! on the wire (camelCase) via `#[serde(rename_all = "camelCase")]`.
//!
//! Layers:
//! - L1 (this file, top): data model + loader + legacy AT migration.
//! - L2 (this file, bottom): newline framing + delimiter extraction +
//!   classify / colorize / category color / summary template.
//! - L3+ (future): sequential binary decoding, startEnd/byteFlag/lengthField
//!   framing, XOR + COBS byte stuffing, regex field extraction.

use crate::decoders::{
    now_millis, DecodedField, DecodedMessage, Direction, MessageColor, ProtocolDecoder,
};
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
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "protocol")]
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

/// Scan `dir` for `*.json` files that declare `"type": "protocol-dictionary"`
/// or the legacy `"at-dictionary"`. Returns (path, definition) pairs so
/// callers (e.g. a delete command) can locate the source file. Files with
/// other types are silently skipped so this can coexist in the same
/// directory as plain JSON plugins.
pub fn scan_protocol_dictionary_files(
    dir: &Path,
) -> Vec<(std::path::PathBuf, ProtocolDictionaryDefinition)> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    let mut paths: Vec<_> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|e| e == "json").unwrap_or(false))
        .collect();
    paths.sort();
    for path in paths {
        // Peek at the `type` field without fully decoding.
        let Ok(bytes) = fs::read(&path) else { continue };
        let Ok(value): Result<serde_json::Value, _> = serde_json::from_slice(&bytes) else {
            continue;
        };
        let kind = value.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if kind == "protocol-dictionary" || kind == "at-dictionary" {
            match ProtocolDictionaryDefinition::load_from_path(&path) {
                Ok(mut def) => {
                    // Use filename stem as the authoritative id if it parses
                    // as a UUID. Our imports always name files `<id>.json`,
                    // so this keeps id stable across scans even when the
                    // source JSON omits the `id` field (otherwise serde's
                    // #[serde(default)] generates a fresh UUID every parse
                    // and delete-by-id never matches).
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        if Uuid::parse_str(stem).is_ok() {
                            def.id = stem.to_string();
                        }
                    }
                    out.push((path, def));
                }
                Err(e) => log::warn!("Skipping protocol dictionary {}: {}", path.display(), e),
            }
        }
    }
    out
}

/// Convenience wrapper around `scan_protocol_dictionary_files` that returns
/// just the definitions. Preserves the original single-return-type API
/// used at app startup.
pub fn scan_protocol_dictionaries(dir: &Path) -> Vec<ProtocolDictionaryDefinition> {
    scan_protocol_dictionary_files(dir)
        .into_iter()
        .map(|(_, d)| d)
        .collect()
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
            other => Err(format!("Not a protocol-dictionary file (type = {})", other)),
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
                    fields: Some(write_fields.into_iter().map(field_from_legacy).collect()),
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
                    fields: Some(response_fields.into_iter().map(field_from_legacy).collect()),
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
            categories: legacy.categories.map(|m| {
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StuffingMethod {
    None,
    Xor,
    Cobs,
}

pub struct ProtocolDictionaryDecoder {
    name: String,
    decoder_id: String,
    definition: ProtocolDictionaryDefinition,
    /// Pre-compiled message-type regexes paired with the index into
    /// `definition.message_types`.
    compiled_patterns: Vec<(Regex, usize)>,
    /// Pre-compiled extraction prefix regexes keyed by `MessageTypeDef.id`.
    extraction_prefixes: HashMap<String, Regex>,
    /// Pre-compiled extraction regex patterns keyed by `MessageTypeDef.id`,
    /// for `extraction.method == "regex"`. Named capture groups correspond
    /// to `FieldDef.name`.
    extraction_regexes: HashMap<String, Regex>,
    framing: FramingMethod,
    delimiter: char,
    quote_char: char,
    // L4 framing state
    start_pattern_regex: Option<Regex>,
    end_pattern_regex: Option<Regex>,
    flag_byte: Option<u8>,
    escape_char: Option<u8>,
    xor_mask: Option<u8>,
    stuffing: StuffingMethod,
    length_field: Option<LengthFieldDef>,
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

        let framing_def = definition.framing.as_ref();
        let framing = FramingMethod::parse(framing_def.and_then(|f| f.method.as_deref()));

        let flag_byte = framing_def
            .and_then(|f| f.flag_byte.as_deref())
            .and_then(parse_hex_byte);
        let escape_char = framing_def
            .and_then(|f| f.byte_stuffing.as_ref())
            .and_then(|s| s.escape_char.as_deref())
            .and_then(parse_hex_byte);
        let xor_mask = framing_def
            .and_then(|f| f.byte_stuffing.as_ref())
            .and_then(|s| s.xor_mask.as_deref())
            .and_then(parse_hex_byte);
        let stuffing = match framing_def
            .and_then(|f| f.byte_stuffing.as_ref())
            .and_then(|s| s.method.as_deref())
        {
            Some("cobs") => StuffingMethod::Cobs,
            Some("xor") => StuffingMethod::Xor,
            _ => {
                if escape_char.is_some() {
                    StuffingMethod::Xor
                } else {
                    StuffingMethod::None
                }
            }
        };
        let start_pattern_regex = framing_def
            .and_then(|f| f.start_pattern.as_deref())
            .and_then(|p| compile_regex(p, case_sensitive));
        let end_pattern_regex = framing_def
            .and_then(|f| f.end_pattern.as_deref())
            .and_then(|p| compile_regex(p, case_sensitive));
        let length_field = framing_def.and_then(|f| f.length_field.clone());

        let mut compiled_patterns = Vec::new();
        let mut extraction_prefixes = HashMap::new();
        let mut extraction_regexes = HashMap::new();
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
                if ex.method.as_deref() == Some("regex") {
                    if let Some(pattern) = ex.pattern.as_ref() {
                        if let Some(re) = compile_regex(pattern, case_sensitive) {
                            extraction_regexes.insert(mt.id.clone(), re);
                        }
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
            extraction_regexes,
            framing,
            delimiter,
            quote_char,
            start_pattern_regex,
            end_pattern_regex,
            flag_byte,
            escape_char,
            xor_mask,
            stuffing,
            length_field,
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

    // ---- L4 framers ----

    /// Find frames delimited by start/end regexes. Incomplete frames stay
    /// buffered until both ends are seen.
    fn buffer_start_end(&mut self, data: &[u8], direction: Direction) -> Vec<String> {
        // Clone regexes so we don't hold a borrow on self while mutating the buffer.
        let start_re = self.start_pattern_regex.clone();
        let end_re = self.end_pattern_regex.clone();

        let buf = self.buffer_mut(direction);
        buf.extend_from_slice(data);
        let text = match std::str::from_utf8(buf) {
            Ok(s) => s.to_string(),
            Err(_) => return Vec::new(),
        };
        let (Some(start_re), Some(end_re)) = (start_re, end_re) else {
            return Vec::new();
        };

        let mut messages = Vec::new();
        let mut search_from = 0usize;
        let mut last_consumed = 0usize;
        while search_from < text.len() {
            let Some(start_match) = start_re.find_at(&text, search_from) else {
                break;
            };
            let Some(end_match) = end_re.find_at(&text, start_match.end()) else {
                break;
            };
            let frame = &text[start_match.start()..end_match.end()];
            let trimmed = frame.trim();
            if !trimmed.is_empty() {
                messages.push(trimmed.to_string());
            }
            search_from = end_match.end();
            last_consumed = end_match.end();
        }

        if last_consumed > 0 {
            let remainder = text.as_bytes()[last_consumed..].to_vec();
            *buf = remainder;
        }
        messages
    }

    /// End-pattern-only framing: emit each match-delimited segment.
    fn buffer_regex(&mut self, data: &[u8], direction: Direction) -> Vec<String> {
        let end_re = self.end_pattern_regex.clone();
        let buf = self.buffer_mut(direction);
        buf.extend_from_slice(data);
        let text = match std::str::from_utf8(buf) {
            Ok(s) => s.to_string(),
            Err(_) => return Vec::new(),
        };
        let Some(end_re) = end_re else {
            return Vec::new();
        };

        let mut messages = Vec::new();
        let mut last_end = 0usize;
        for m in end_re.find_iter(&text) {
            let frame = &text[last_end..m.end()];
            let trimmed = frame.trim();
            if !trimmed.is_empty() {
                messages.push(trimmed.to_string());
            }
            last_end = m.end();
        }
        if last_end > 0 {
            let remainder = text.as_bytes()[last_end..].to_vec();
            *buf = remainder;
        }
        messages
    }

    /// Byte-flag framing. Frames are delimited by a single flag byte; between
    /// delimiters the content may be byte-stuffed (XOR or COBS). Output is
    /// hex-formatted ("AA BB CC") so downstream extractors can treat frames
    /// uniformly with the delimiter/sequential paths in L2/L3.
    fn buffer_byte_flag(&mut self, data: &[u8], direction: Direction) -> Vec<String> {
        // Snapshot fields before the mutable borrow on the direction buffer.
        let Some(flag) = self.flag_byte else {
            return Vec::new();
        };
        let stuffing = self.stuffing;
        let escape = self.escape_char;
        let xor_mask = self.xor_mask;

        let buf = self.buffer_mut(direction);
        buf.extend_from_slice(data);

        let mut messages = Vec::new();
        // If the buffer starts with non-flag bytes, that's the tail of a
        // frame whose opening flag was consumed on a previous call. Start
        // "inside" the frame at index 0 so the next flag closes it.
        let mut frame_start: Option<usize> = if !buf.is_empty() && buf[0] != flag {
            Some(0)
        } else {
            None
        };
        let mut last_consumed = 0usize;

        let mut i = 0usize;
        while i < buf.len() {
            if buf[i] == flag {
                if let Some(start) = frame_start {
                    let frame_bytes: Vec<u8> = buf[start..i].to_vec();
                    if !frame_bytes.is_empty() {
                        let destuffed = match stuffing {
                            StuffingMethod::None => frame_bytes,
                            StuffingMethod::Xor => destuff_xor(&frame_bytes, escape, xor_mask),
                            StuffingMethod::Cobs => destuff_cobs(&frame_bytes),
                        };
                        if !destuffed.is_empty() {
                            let hex: Vec<String> =
                                destuffed.iter().map(|b| format!("{:02X}", b)).collect();
                            messages.push(hex.join(" "));
                        }
                    }
                    frame_start = Some(i + 1);
                    last_consumed = i + 1;
                } else {
                    frame_start = Some(i + 1);
                    last_consumed = i + 1;
                }
            }
            i += 1;
        }

        buf.drain(..last_consumed);
        messages
    }

    /// Header + length-field framing (MQTT / Modbus TCP style). Reads the
    /// length at the configured offset, then consumes header + payload.
    fn buffer_length_field(&mut self, data: &[u8], direction: Direction) -> Vec<String> {
        let Some(cfg) = self.length_field.clone() else {
            return Vec::new();
        };

        let buf = self.buffer_mut(direction);
        buf.extend_from_slice(data);

        let mut messages = Vec::new();
        let mut consumed = 0usize;
        let encoding = cfg
            .length_encoding
            .as_deref()
            .unwrap_or("uint8")
            .to_string();

        loop {
            let available = &buf[consumed..];
            let Some((length, length_size)) =
                decode_length_field(available, cfg.length_offset, &encoding)
            else {
                break;
            };
            let adjusted = (length as i64) + cfg.length_adjust.unwrap_or(0) as i64;
            if adjusted < 0 {
                break;
            }
            let length = adjusted as usize;

            let header_bytes = match encoding.as_str() {
                "varint" | "ber" => cfg.length_offset + length_size,
                _ => cfg.header_size,
            };
            let total = header_bytes + length;
            if available.len() < total {
                break;
            }
            let frame = &available[..total];
            let hex: Vec<String> = frame.iter().map(|b| format!("{:02X}", b)).collect();
            messages.push(hex.join(" "));
            consumed += total;
        }

        buf.drain(..consumed);
        messages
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
            "sequential" => extract_sequential(text, fields),
            "regex" => self.extract_regex(text, mt, fields),
            _ => Vec::new(),
        }
    }

    /// Regex extraction: apply the compiled `extraction.pattern` to `text`,
    /// then for each FieldDef look up its name as a named capture group.
    /// Missing groups are silently skipped so the author can mix fixed
    /// fields with optional ones. If the pattern doesn't match at all,
    /// returns an empty Vec.
    fn extract_regex(
        &self,
        text: &str,
        mt: &MessageTypeDef,
        fields: &[FieldDef],
    ) -> Vec<ExtractedField> {
        let re = match self.extraction_regexes.get(&mt.id) {
            Some(r) => r,
            None => return Vec::new(),
        };
        let caps = match re.captures(text) {
            Some(c) => c,
            None => return Vec::new(),
        };
        let mut out = Vec::new();
        for fd in fields {
            if let Some(m) = caps.name(&fd.name) {
                out.push(ExtractedField {
                    name: fd.name.clone(),
                    label: fd.label.clone(),
                    value: resolve_field_value(m.as_str(), fd),
                });
            }
        }
        out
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
        let binary = is_binary_content(text);

        let mut out = Vec::new();
        for fd in fields {
            let idx = match fd.index {
                Some(i) => i,
                None => continue,
            };

            // Bitfield / byte-indexed extraction over hex-text frames.
            if binary {
                if let Some(f) = extract_binary_field(&values, fd) {
                    out.push(f);
                    continue;
                }
            }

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
        // Only newline framing has a stable per-line mapping between raw
        // bytes and decoded text — other framings colorize by round-tripping
        // through a fresh decoder instance so extractor state doesn't leak.
        let segments: Vec<String> = if self.framing == FramingMethod::Newline {
            self.split_preserving_endings(data)
        } else {
            let mut scratch = ProtocolDictionaryDecoder::new(self.definition.clone());
            match scratch.framing {
                FramingMethod::StartEnd => scratch.buffer_start_end(data, direction),
                FramingMethod::Regex => scratch.buffer_regex(data, direction),
                FramingMethod::ByteFlag => scratch.buffer_byte_flag(data, direction),
                FramingMethod::LengthField => scratch.buffer_length_field(data, direction),
                FramingMethod::Newline => scratch.buffer_and_split_lines(data, direction),
            }
        };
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
        let messages = match self.framing {
            FramingMethod::Newline => self.buffer_and_split_lines(data, direction),
            FramingMethod::StartEnd => self.buffer_start_end(data, direction),
            FramingMethod::Regex => self.buffer_regex(data, direction),
            FramingMethod::ByteFlag => self.buffer_byte_flag(data, direction),
            FramingMethod::LengthField => self.buffer_length_field(data, direction),
        };
        messages
            .into_iter()
            .map(|m| self.classify(&m, direction))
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

// ---------- Binary / sequential extraction helpers ----------

/// Return true if `text` looks like a hex-encoded frame — `"AA BB 01 2F"`
/// style (at least two two-digit hex tokens separated by single spaces).
fn is_binary_content(text: &str) -> bool {
    let mut count = 0usize;
    for tok in text.split(' ') {
        if tok.len() != 2 || !tok.chars().all(|c| c.is_ascii_hexdigit()) {
            return false;
        }
        count += 1;
    }
    count >= 2
}

fn hex_string_to_bytes(text: &str) -> Vec<u8> {
    text.split_whitespace()
        .filter_map(|tok| u8::from_str_radix(tok, 16).ok())
        .collect()
}

/// Format a decoded unsigned value for display based on `format` field.
fn format_field_value(value: u64, fd: &FieldDef) -> String {
    match fd.format.as_deref().unwrap_or("decimal") {
        "hex" => format!("0x{:02X}", value),
        "binary" => format!("0b{:b}", value),
        "ascii" => {
            if value < 128 {
                if let Some(ch) = char::from_u32(value as u32) {
                    return ch.to_string();
                }
            }
            value.to_string()
        }
        _ => value.to_string(), // "decimal"
    }
}

/// Byte-indexed field extraction over a hex-text frame. Combines `byte_count`
/// bytes big-endian into a `u64`, then applies optional `bits` masking.
fn extract_binary_field(values: &[String], fd: &FieldDef) -> Option<ExtractedField> {
    let idx = fd.index?;
    let hex: String = values.join(" ");
    let bytes = hex_string_to_bytes(&hex);
    if idx >= bytes.len() {
        return None;
    }
    let byte_count = fd.byte_count.unwrap_or(1);
    if idx + byte_count > bytes.len() {
        return None;
    }

    let mut combined: u64 = 0;
    for b in 0..byte_count {
        combined = (combined << 8) | (bytes[idx + b] as u64);
    }

    if let Some(bits) = fd.bits.as_ref() {
        let mask: u64 = if bits.length >= 64 {
            u64::MAX
        } else {
            (1u64 << bits.length) - 1
        };
        combined = (combined >> bits.offset) & mask;
    }

    let formatted = format_field_value(combined, fd);
    let resolved = resolve_field_value(&formatted, fd);
    Some(ExtractedField {
        name: fd.name.clone(),
        label: fd.label.clone(),
        value: resolved,
    })
}

fn parse_hex_byte(s: &str) -> Option<u8> {
    let cleaned = s.trim_start_matches("0x").trim_start_matches("0X");
    u8::from_str_radix(cleaned, 16).ok()
}

/// HDLC/XBee-style XOR byte destuffing: whenever the escape byte is seen,
/// the next byte is XORed with the mask.
fn destuff_xor(data: &[u8], escape: Option<u8>, mask: Option<u8>) -> Vec<u8> {
    let (Some(esc), Some(xm)) = (escape, mask) else {
        return data.to_vec();
    };
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0usize;
    while i < data.len() {
        if data[i] == esc && i + 1 < data.len() {
            out.push(data[i + 1] ^ xm);
            i += 2;
        } else {
            out.push(data[i]);
            i += 1;
        }
    }
    out
}

/// COBS (Consistent Overhead Byte Stuffing) decode. Each block starts with
/// a code byte = distance to the next zero (or 0xFF = 254 non-zero bytes
/// with no implicit zero appended at the end of the block).
fn destuff_cobs(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0usize;
    while i < data.len() {
        let code = data[i] as usize;
        i += 1;
        if code == 0 {
            break; // unexpected zero inside COBS data
        }
        let count = code - 1;
        if i + count > data.len() {
            break; // truncated
        }
        out.extend_from_slice(&data[i..i + count]);
        i += count;
        // Implicit zero unless code was 0xFF (block-fill) or we're at end.
        if code < 0xFF && i < data.len() {
            out.push(0x00);
        }
    }
    out
}

/// Decode a length field per the given `encoding`. Returns `(length, bytes_consumed)`
/// where `bytes_consumed` is the on-wire width of the length field itself
/// (not the full frame). `offset` is where the length starts in `data`.
fn decode_length_field(data: &[u8], offset: usize, encoding: &str) -> Option<(u64, usize)> {
    match encoding {
        "uint8" => data.get(offset).map(|b| (*b as u64, 1)),
        "uint16be" => {
            if offset + 2 > data.len() {
                return None;
            }
            Some((
                u16::from_be_bytes([data[offset], data[offset + 1]]) as u64,
                2,
            ))
        }
        "uint16le" => {
            if offset + 2 > data.len() {
                return None;
            }
            Some((
                u16::from_le_bytes([data[offset], data[offset + 1]]) as u64,
                2,
            ))
        }
        "uint32be" => {
            if offset + 4 > data.len() {
                return None;
            }
            Some((
                u32::from_be_bytes([
                    data[offset],
                    data[offset + 1],
                    data[offset + 2],
                    data[offset + 3],
                ]) as u64,
                4,
            ))
        }
        "varint" => decode_varint(data, offset),
        "ber" => {
            let first = *data.get(offset)?;
            if first < 0x80 {
                Some((first as u64, 1))
            } else {
                let n = (first & 0x7F) as usize;
                if offset + 1 + n > data.len() {
                    return None;
                }
                let mut v = 0u64;
                for j in 0..n {
                    v = (v << 8) | data[offset + 1 + j] as u64;
                }
                Some((v, 1 + n))
            }
        }
        _ => None,
    }
}

/// Protobuf-style base-128 varint decoder. Returns `(value, bytes_consumed)`
/// or `None` on truncation / overflow.
fn decode_varint(data: &[u8], offset: usize) -> Option<(u64, usize)> {
    let mut value: u64 = 0;
    let mut shift: u32 = 0;
    let mut consumed = 0usize;
    let mut i = offset;
    while i < data.len() {
        let b = data[i];
        let chunk = (b & 0x7F) as u64;
        value = value.checked_add(chunk.checked_shl(shift)?)?;
        consumed += 1;
        i += 1;
        if (b & 0x80) == 0 {
            return Some((value, consumed));
        }
        shift = shift.checked_add(7)?;
        if shift >= 64 {
            return None;
        }
    }
    None
}

/// Sequential field extraction. `text` is a hex-encoded frame body; each
/// field's `encoding` advances an offset pointer through the byte stream.
fn extract_sequential(text: &str, fields: &[FieldDef]) -> Vec<ExtractedField> {
    let bytes = hex_string_to_bytes(text);
    if bytes.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut offset: usize = 0;

    for fd in fields {
        if offset > bytes.len() {
            break;
        }
        let encoding = fd.encoding.as_deref().unwrap_or("uint8");

        match encoding {
            "skip" => {
                offset = offset.saturating_add(fd.byte_count.unwrap_or(1));
            }
            "varint" => {
                let Some((value, consumed)) = decode_varint(&bytes, offset) else {
                    break;
                };
                let display = format_field_value(value, fd);
                out.push(ExtractedField {
                    name: fd.name.clone(),
                    label: fd.label.clone(),
                    value: resolve_field_value(&display, fd),
                });
                offset += consumed;
            }
            "zigzag" => {
                let Some((raw, consumed)) = decode_varint(&bytes, offset) else {
                    break;
                };
                let signed: i64 = ((raw >> 1) as i64) ^ -((raw & 1) as i64);
                out.push(ExtractedField {
                    name: fd.name.clone(),
                    label: fd.label.clone(),
                    value: resolve_field_value(&signed.to_string(), fd),
                });
                offset += consumed;
            }
            "uint8" => {
                if offset >= bytes.len() {
                    break;
                }
                let value = bytes[offset] as u64;
                let display = format_field_value(value, fd);
                out.push(ExtractedField {
                    name: fd.name.clone(),
                    label: fd.label.clone(),
                    value: resolve_field_value(&display, fd),
                });
                offset += 1;
            }
            "uint16be" | "uint16le" => {
                if offset + 2 > bytes.len() {
                    break;
                }
                let value = if encoding == "uint16be" {
                    u16::from_be_bytes([bytes[offset], bytes[offset + 1]]) as u64
                } else {
                    u16::from_le_bytes([bytes[offset], bytes[offset + 1]]) as u64
                };
                let display = format_field_value(value, fd);
                out.push(ExtractedField {
                    name: fd.name.clone(),
                    label: fd.label.clone(),
                    value: resolve_field_value(&display, fd),
                });
                offset += 2;
            }
            "uint32be" | "uint32le" => {
                if offset + 4 > bytes.len() {
                    break;
                }
                let chunk = [
                    bytes[offset],
                    bytes[offset + 1],
                    bytes[offset + 2],
                    bytes[offset + 3],
                ];
                let value = if encoding == "uint32be" {
                    u32::from_be_bytes(chunk) as u64
                } else {
                    u32::from_le_bytes(chunk) as u64
                };
                let display = format_field_value(value, fd);
                out.push(ExtractedField {
                    name: fd.name.clone(),
                    label: fd.label.clone(),
                    value: resolve_field_value(&display, fd),
                });
                offset += 4;
            }
            "float32le" => {
                if offset + 4 > bytes.len() {
                    break;
                }
                let chunk = [
                    bytes[offset],
                    bytes[offset + 1],
                    bytes[offset + 2],
                    bytes[offset + 3],
                ];
                let value = f32::from_le_bytes(chunk);
                out.push(ExtractedField {
                    name: fd.name.clone(),
                    label: fd.label.clone(),
                    value: resolve_field_value(&format!("{:.2}", value), fd),
                });
                offset += 4;
            }
            "float64le" => {
                if offset + 8 > bytes.len() {
                    break;
                }
                let mut chunk = [0u8; 8];
                chunk.copy_from_slice(&bytes[offset..offset + 8]);
                let value = f64::from_le_bytes(chunk);
                out.push(ExtractedField {
                    name: fd.name.clone(),
                    label: fd.label.clone(),
                    value: resolve_field_value(&format!("{:.4}", value), fd),
                });
                offset += 8;
            }
            "utf8" => {
                let count = fd.byte_count.unwrap_or(0);
                if count == 0 || offset + count > bytes.len() {
                    break;
                }
                let Ok(s) = std::str::from_utf8(&bytes[offset..offset + count]) else {
                    break;
                };
                out.push(ExtractedField {
                    name: fd.name.clone(),
                    label: fd.label.clone(),
                    value: resolve_field_value(s, fd),
                });
                offset += count;
            }
            "utf8_prefixed" => {
                if offset + 2 > bytes.len() {
                    break;
                }
                let length = u16::from_be_bytes([bytes[offset], bytes[offset + 1]]) as usize;
                let start = offset + 2;
                if start + length > bytes.len() {
                    break;
                }
                let Ok(s) = std::str::from_utf8(&bytes[start..start + length]) else {
                    break;
                };
                out.push(ExtractedField {
                    name: fd.name.clone(),
                    label: fd.label.clone(),
                    value: resolve_field_value(s, fd),
                });
                offset = start + length;
            }
            "raw" => {
                let count = fd.byte_count.unwrap_or(1);
                if offset + count > bytes.len() {
                    break;
                }
                let hex: Vec<String> = bytes[offset..offset + count]
                    .iter()
                    .map(|b| format!("{:02X}", b))
                    .collect();
                out.push(ExtractedField {
                    name: fd.name.clone(),
                    label: fd.label.clone(),
                    value: resolve_field_value(&hex.join(" "), fd),
                });
                offset += count;
            }
            "ber_tlv" => {
                if offset + 1 >= bytes.len() {
                    break;
                }
                let tag = bytes[offset];
                let len_byte = bytes[offset + 1];
                let (length, length_consumed) = if len_byte < 0x80 {
                    (len_byte as usize, 1usize)
                } else {
                    let n = (len_byte & 0x7F) as usize;
                    if offset + 2 + n > bytes.len() {
                        break;
                    }
                    let mut len: usize = 0;
                    for j in 0..n {
                        len = (len << 8) | bytes[offset + 2 + j] as usize;
                    }
                    (len, 1 + n)
                };
                let value_start = offset + 1 + length_consumed;
                let value_end = value_start + length;
                if value_end > bytes.len() {
                    break;
                }
                let hex_value: Vec<String> = bytes[value_start..value_end]
                    .iter()
                    .map(|b| format!("{:02X}", b))
                    .collect();
                let display = format!(
                    "tag=0x{:02X} len={} value={}",
                    tag,
                    length,
                    hex_value.join(" ")
                );
                out.push(ExtractedField {
                    name: fd.name.clone(),
                    label: fd.label.clone(),
                    value: resolve_field_value(&display, fd),
                });
                offset = value_end;
            }
            _ => break,
        }
    }

    out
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
        let dir = std::env::temp_dir().join(format!("bothwire-pd-load-{}", Uuid::new_v4()));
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
        let dir = std::env::temp_dir().join(format!("bothwire-pd-badtype-{}", Uuid::new_v4()));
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
        let dir = std::env::temp_dir().join(format!("bothwire-pd-badjson-{}", Uuid::new_v4()));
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
        let def = ProtocolDictionaryDefinition::from_legacy_at_dictionary(legacy_json.as_bytes())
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
        let dir = std::env::temp_dir().join(format!("bothwire-pd-legacy-{}", Uuid::new_v4()));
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
        assert!(
            ids.contains(&"tx-write-+FOO"),
            "tx-write expected; got {:?}",
            ids
        );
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
        let err =
            ProtocolDictionaryDefinition::from_legacy_at_dictionary(bad.as_bytes()).unwrap_err();
        assert!(err.contains("at-dictionary"));
    }

    // ============================================================
    // L2 — Decoder behavior: classify / extract / colorize.
    //
    // The fixtures below mirror the Swift tests in
    // `legacy/swift/BinateTests/ProtocolDictionaryDecoderTests.swift`.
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
                    field_with_values(
                        "RSSI",
                        0,
                        &[("0", "≤ -113 dBm"), ("31", "≥ -51 dBm"), ("99", "Unknown")],
                    ),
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
        let status = msgs[0].fields.iter().find(|f| f.name == "Status").unwrap();
        assert_eq!(status.value, "A (Active)");
    }

    #[test]
    fn test_hl7_msh_pipe_delimiter() {
        let mut decoder = ProtocolDictionaryDecoder::new(hl7_definition());
        let msgs = decoder.process(b"MSH|^~\\&|ADT1|MCM|LABADT|MCM|...\r\n", Direction::Rx);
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
        let status = msgs[0].fields.iter().find(|f| f.name == "Status").unwrap();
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

    // ============================================================
    // L3 — Sequential binary decoding + bitfields.
    //
    // All L3 fixtures use newline framing with hex-encoded text input
    // (e.g. "01 2F\r\n") so we can exercise the extractors without
    // needing L4's byteFlag framer in place yet.
    // ============================================================

    fn bitfield_field(
        name: &str,
        label: &str,
        index: usize,
        offset: u32,
        length: u32,
        values: &[(&str, &str)],
    ) -> FieldDef {
        let mut fd = simple_field(name, index);
        fd.label = Some(label.into());
        fd.bits = Some(BitsDef { offset, length });
        if !values.is_empty() {
            let mut m = BTreeMap::new();
            for (k, v) in values {
                m.insert((*k).into(), (*v).into());
            }
            fd.values = Some(m);
        }
        fd
    }

    fn make_hex_newline_def(
        mt_id: &str,
        extraction_method: &str,
        fields: Vec<FieldDef>,
    ) -> ProtocolDictionaryDefinition {
        ProtocolDictionaryDefinition {
            id: new_uuid_string(),
            kind: "protocol-dictionary".into(),
            name: "Binary".into(),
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
                delimiter: Some(" ".into()),
                quote_char: None,
                case_sensitive: Some(true),
            }),
            categories: None,
            message_types: vec![MessageTypeDef {
                id: mt_id.into(),
                label: "Message".into(),
                pattern: ".".into(),
                direction: None,
                category: None,
                color: None,
                summary_template: None,
                extraction: Some(ExtractionDef {
                    method: Some(extraction_method.into()),
                    prefix_pattern: None,
                    delimiter: Some(" ".into()),
                    quote_char: None,
                    pattern: None,
                }),
                fields: Some(fields),
            }],
            errors: None,
        }
    }

    #[test]
    fn test_bitfield_high_nibble() {
        let def = make_hex_newline_def(
            "msg",
            "delimiter",
            vec![bitfield_field(
                "hi",
                "High Nibble",
                1,
                4,
                4,
                &[("1", "Request"), ("2", "Response")],
            )],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // Byte 1 = 0x2F, high nibble = 0x2 → "Response"
        let msgs = decoder.process(b"01 2F\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        let hi = msgs[0]
            .fields
            .iter()
            .find(|f| f.name == "High Nibble")
            .unwrap();
        assert_eq!(hi.value, "2 (Response)");
    }

    #[test]
    fn test_bitfield_low_nibble() {
        let def = make_hex_newline_def(
            "msg",
            "delimiter",
            vec![bitfield_field("lo", "Low Nibble", 1, 0, 4, &[])],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(b"01 AB\r\n", Direction::Rx);
        let lo = msgs[0]
            .fields
            .iter()
            .find(|f| f.name == "Low Nibble")
            .unwrap();
        assert_eq!(lo.value, "11"); // 0xB
    }

    #[test]
    fn test_bitfield_single_bit() {
        let def = make_hex_newline_def(
            "msg",
            "delimiter",
            vec![bitfield_field(
                "flag",
                "Flag",
                1,
                2,
                1,
                &[("0", "Off"), ("1", "On")],
            )],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // byte 1 = 0x04 = bit 2 set
        let msgs = decoder.process(b"01 04\r\n", Direction::Rx);
        let f = msgs[0].fields.iter().find(|f| f.name == "Flag").unwrap();
        assert_eq!(f.value, "1 (On)");
    }

    #[test]
    fn test_bitfield_format_hex() {
        let mut fd = simple_field("val", 1);
        fd.label = Some("Value".into());
        fd.format = Some("hex".into());
        let def = make_hex_newline_def("msg", "delimiter", vec![fd]);
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(b"01 FF\r\n", Direction::Rx);
        let v = msgs[0].fields.iter().find(|f| f.name == "Value").unwrap();
        assert_eq!(v.value, "0xFF");
    }

    fn encoding_field(
        name: &str,
        encoding: &str,
        label: Option<&str>,
        byte_count: Option<usize>,
    ) -> FieldDef {
        FieldDef {
            name: name.into(),
            label: label.map(String::from),
            index: None,
            description: None,
            values: None,
            color: None,
            byte_count,
            bits: None,
            format: None,
            encoding: Some(encoding.into()),
        }
    }

    #[test]
    fn test_sequential_varint() {
        let def = make_hex_newline_def(
            "msg",
            "sequential",
            vec![
                encoding_field("tag1", "varint", None, None),
                encoding_field("temp", "varint", Some("Temperature"), None),
            ],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // 0x08 = 8, 0x96 0x01 = 150
        let msgs = decoder.process(b"08 96 01\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        let tag = msgs[0].fields.iter().find(|f| f.name == "tag1").unwrap();
        assert_eq!(tag.value, "8");
        let temp = msgs[0]
            .fields
            .iter()
            .find(|f| f.name == "Temperature")
            .unwrap();
        assert_eq!(temp.value, "150");
    }

    #[test]
    fn test_sequential_zigzag_signed() {
        let def = make_hex_newline_def(
            "msg",
            "sequential",
            vec![encoding_field("val", "zigzag", Some("Signed Value"), None)],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // zigzag(varint=3) → (3 >> 1) ^ -(3 & 1) = 1 ^ -1 = -2
        let msgs = decoder.process(b"03\r\n", Direction::Rx);
        let v = msgs[0]
            .fields
            .iter()
            .find(|f| f.name == "Signed Value")
            .unwrap();
        assert_eq!(v.value, "-2");
    }

    #[test]
    fn test_sequential_uint16be() {
        let def = make_hex_newline_def(
            "msg",
            "sequential",
            vec![encoding_field("val", "uint16be", None, None)],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // 0x01 0x00 = 256 BE
        let msgs = decoder.process(b"01 00\r\n", Direction::Rx);
        let v = &msgs[0].fields[0];
        assert_eq!(v.value, "256");
    }

    #[test]
    fn test_sequential_uint16le() {
        let def = make_hex_newline_def(
            "msg",
            "sequential",
            vec![encoding_field("val", "uint16le", None, None)],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // 0x01 0x00 = 1 LE
        let msgs = decoder.process(b"01 00\r\n", Direction::Rx);
        assert_eq!(msgs[0].fields[0].value, "1");
    }

    #[test]
    fn test_sequential_float32le() {
        let def = make_hex_newline_def(
            "msg",
            "sequential",
            vec![encoding_field("val", "float32le", None, None)],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // 42.0f32 IEEE 754 LE → 0x00 0x00 0x28 0x42
        let bytes = 42.0f32.to_le_bytes();
        let hex = format!(
            "{:02X} {:02X} {:02X} {:02X}\r\n",
            bytes[0], bytes[1], bytes[2], bytes[3]
        );
        let msgs = decoder.process(hex.as_bytes(), Direction::Rx);
        assert_eq!(msgs[0].fields[0].value, "42.00");
    }

    #[test]
    fn test_sequential_utf8_with_skip() {
        let def = make_hex_newline_def(
            "msg",
            "sequential",
            vec![
                encoding_field("skip", "skip", None, Some(1)),
                encoding_field("text", "utf8", None, Some(3)),
            ],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // skip 0xFF, then "ABC" = 0x41 0x42 0x43
        let msgs = decoder.process(b"FF 41 42 43\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        // Skip encoding doesn't emit a field.
        assert_eq!(msgs[0].fields.len(), 1);
        assert_eq!(msgs[0].fields[0].name, "text");
        assert_eq!(msgs[0].fields[0].value, "ABC");
    }

    #[test]
    fn test_sequential_utf8_prefixed() {
        let def = make_hex_newline_def(
            "msg",
            "sequential",
            vec![encoding_field("topic", "utf8_prefixed", None, None)],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // BE length 0x00 0x05, then "hello"
        let msgs = decoder.process(b"00 05 68 65 6C 6C 6F\r\n", Direction::Rx);
        assert_eq!(msgs[0].fields[0].value, "hello");
    }

    #[test]
    fn test_sequential_raw_byte_count() {
        let mut fd = encoding_field("raw", "raw", None, Some(3));
        fd.label = Some("Header".into());
        let def = make_hex_newline_def("msg", "sequential", vec![fd]);
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(b"AA BB CC\r\n", Direction::Rx);
        assert_eq!(msgs[0].fields[0].value, "AA BB CC");
    }

    #[test]
    fn test_sequential_truncated_break_stops_extraction() {
        // Ask for a uint32be but only give 2 bytes — extractor must stop cleanly.
        let def = make_hex_newline_def(
            "msg",
            "sequential",
            vec![encoding_field("val", "uint32be", None, None)],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(b"01 00\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].fields.is_empty());
    }

    #[test]
    fn test_varint_decoder_multi_byte() {
        // 0x96 0x01 = 150 per Protobuf encoding.
        let (value, consumed) = decode_varint(&[0x96, 0x01], 0).unwrap();
        assert_eq!(value, 150);
        assert_eq!(consumed, 2);

        // Single byte path.
        let (value, consumed) = decode_varint(&[0x08], 0).unwrap();
        assert_eq!(value, 8);
        assert_eq!(consumed, 1);

        // Truncated (MSB set but no continuation byte).
        assert!(decode_varint(&[0x96], 0).is_none());
    }

    #[test]
    fn test_is_binary_content_matches_hex_only() {
        assert!(is_binary_content("AA BB CC"));
        assert!(is_binary_content("01 2F"));
        assert!(!is_binary_content("hello world"));
        assert!(!is_binary_content("AA"));
        assert!(!is_binary_content("+CSQ: 15"));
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

    // ============================================================
    // L4 — Binary framing + byte stuffing (startEnd, byteFlag,
    // lengthField) + XOR + COBS destuffing.
    // ============================================================

    fn any_match_def(framing: FramingDef) -> ProtocolDictionaryDefinition {
        ProtocolDictionaryDefinition {
            id: new_uuid_string(),
            kind: "protocol-dictionary".into(),
            name: "F".into(),
            description: None,
            version: None,
            vendor: None,
            framing: Some(framing),
            protocol_settings: None,
            categories: None,
            message_types: vec![MessageTypeDef {
                id: "any".into(),
                label: "Any".into(),
                pattern: ".".into(),
                direction: None,
                category: None,
                color: Some("cyan".into()),
                summary_template: None,
                extraction: None,
                fields: None,
            }],
            errors: None,
        }
    }

    #[test]
    fn test_start_end_framing() {
        let def = any_match_def(FramingDef {
            method: Some("startEnd".into()),
            start_pattern: Some(":".into()),
            end_pattern: Some("\r\n".into()),
            flag_byte: None,
            byte_stuffing: None,
            length_field: None,
        });
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(b":0103006B00038E\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
    }

    #[test]
    fn test_start_end_partial_keeps_buffer() {
        let def = any_match_def(FramingDef {
            method: Some("startEnd".into()),
            start_pattern: Some(":".into()),
            end_pattern: Some("\r\n".into()),
            flag_byte: None,
            byte_stuffing: None,
            length_field: None,
        });
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let first = decoder.process(b":abc", Direction::Rx);
        assert!(first.is_empty());
        let second = decoder.process(b"def\r\n", Direction::Rx);
        assert_eq!(second.len(), 1);
    }

    #[test]
    fn test_byte_flag_framing_no_stuffing() {
        let def = any_match_def(FramingDef {
            method: Some("byteFlag".into()),
            start_pattern: None,
            end_pattern: None,
            flag_byte: Some("0x7E".into()),
            byte_stuffing: None,
            length_field: None,
        });
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(&[0x7E, 0x01, 0x03, 0x7E], Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].raw, "01 03");
    }

    #[test]
    fn test_byte_flag_with_xor_stuffing() {
        let def = any_match_def(FramingDef {
            method: Some("byteFlag".into()),
            start_pattern: None,
            end_pattern: None,
            flag_byte: Some("0x7E".into()),
            byte_stuffing: Some(ByteStuffingDef {
                method: Some("xor".into()),
                escape_char: Some("0x7D".into()),
                xor_mask: Some("0x20".into()),
            }),
            length_field: None,
        });
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // [flag, 0x7D, 0x5E → 0x7E, 0x7D, 0x5D → 0x7D, flag]
        let msgs = decoder.process(&[0x7E, 0x7D, 0x5E, 0x7D, 0x5D, 0x7E], Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].raw, "7E 7D");
    }

    #[test]
    fn test_destuff_xor_preserves_unescaped() {
        let out = destuff_xor(&[0x01, 0x7D, 0x5E, 0x02], Some(0x7D), Some(0x20));
        assert_eq!(out, vec![0x01, 0x7E, 0x02]);
    }

    #[test]
    fn test_destuff_cobs_simple() {
        // [0x04, 0x01, 0x02, 0x03] → [0x01, 0x02, 0x03]
        let out = destuff_cobs(&[0x04, 0x01, 0x02, 0x03]);
        assert_eq!(out, vec![0x01, 0x02, 0x03]);
    }

    #[test]
    fn test_destuff_cobs_with_embedded_zeros() {
        // [0x02, 0x01, 0x02, 0x02] → [0x01, 0x00, 0x02]
        let out = destuff_cobs(&[0x02, 0x01, 0x02, 0x02]);
        assert_eq!(out, vec![0x01, 0x00, 0x02]);
    }

    #[test]
    fn test_destuff_cobs_all_zeros() {
        // [0x01, 0x01, 0x01, 0x01] → [0x00, 0x00, 0x00]
        let out = destuff_cobs(&[0x01, 0x01, 0x01, 0x01]);
        assert_eq!(out, vec![0x00, 0x00, 0x00]);
    }

    #[test]
    fn test_destuff_cobs_single_zero() {
        // [0x01, 0x01] → [0x00]
        let out = destuff_cobs(&[0x01, 0x01]);
        assert_eq!(out, vec![0x00]);
    }

    #[test]
    fn test_byte_flag_cobs_multi_frame() {
        let def = any_match_def(FramingDef {
            method: Some("byteFlag".into()),
            start_pattern: None,
            end_pattern: None,
            flag_byte: Some("0x00".into()),
            byte_stuffing: Some(ByteStuffingDef {
                method: Some("cobs".into()),
                escape_char: None,
                xor_mask: None,
            }),
            length_field: None,
        });
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // Two COBS-encoded frames delimited by 0x00 flag:
        //   frame A: [0x04, 0x01, 0x02, 0x03] → [0x01, 0x02, 0x03]
        //   frame B: [0x03, 0xAA, 0xBB] → [0xAA, 0xBB]
        let data = [0x00, 0x04, 0x01, 0x02, 0x03, 0x00, 0x03, 0xAA, 0xBB, 0x00];
        let msgs = decoder.process(&data, Direction::Rx);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].raw, "01 02 03");
        assert_eq!(msgs[1].raw, "AA BB");
    }

    #[test]
    fn test_byte_flag_frames_across_calls() {
        let def = any_match_def(FramingDef {
            method: Some("byteFlag".into()),
            start_pattern: None,
            end_pattern: None,
            flag_byte: Some("0x7E".into()),
            byte_stuffing: None,
            length_field: None,
        });
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // Start a frame, finish it in the next call.
        let first = decoder.process(&[0x7E, 0xAA], Direction::Rx);
        assert!(first.is_empty());
        let second = decoder.process(&[0xBB, 0x7E], Direction::Rx);
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].raw, "AA BB");
    }

    #[test]
    fn test_length_field_uint8() {
        let def = any_match_def(FramingDef {
            method: Some("lengthField".into()),
            start_pattern: None,
            end_pattern: None,
            flag_byte: None,
            byte_stuffing: None,
            length_field: Some(LengthFieldDef {
                header_size: 2,
                length_offset: 1,
                length_encoding: Some("uint8".into()),
                length_adjust: None,
            }),
        });
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // Header 2 bytes: [type=0x10, length=0x03]; payload: 0xAA 0xBB 0xCC.
        let msgs = decoder.process(&[0x10, 0x03, 0xAA, 0xBB, 0xCC], Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].raw, "10 03 AA BB CC");
    }

    #[test]
    fn test_length_field_uint16be() {
        // Modbus MBAP-like: 4 bytes of header before length, length is uint16be.
        let def = any_match_def(FramingDef {
            method: Some("lengthField".into()),
            start_pattern: None,
            end_pattern: None,
            flag_byte: None,
            byte_stuffing: None,
            length_field: Some(LengthFieldDef {
                header_size: 6,
                length_offset: 4,
                length_encoding: Some("uint16be".into()),
                length_adjust: None,
            }),
        });
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // 4 header bytes + [0x00, 0x03] length + 3 payload bytes.
        let data = [0xAA, 0xBB, 0xCC, 0xDD, 0x00, 0x03, 0x11, 0x22, 0x33];
        let msgs = decoder.process(&data, Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].raw, "AA BB CC DD 00 03 11 22 33");
    }

    #[test]
    fn test_length_field_varint() {
        // MQTT-like: 1 byte fixed-header type, then varint remaining-length.
        let def = any_match_def(FramingDef {
            method: Some("lengthField".into()),
            start_pattern: None,
            end_pattern: None,
            flag_byte: None,
            byte_stuffing: None,
            length_field: Some(LengthFieldDef {
                header_size: 2, // ignored for varint — computed dynamically
                length_offset: 1,
                length_encoding: Some("varint".into()),
                length_adjust: None,
            }),
        });
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // type=0x30, varint remaining-len 0x02, then 2 payload bytes.
        let msgs = decoder.process(&[0x30, 0x02, 0x11, 0x22], Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].raw, "30 02 11 22");
    }

    #[test]
    fn test_length_field_partial_buffered() {
        let def = any_match_def(FramingDef {
            method: Some("lengthField".into()),
            start_pattern: None,
            end_pattern: None,
            flag_byte: None,
            byte_stuffing: None,
            length_field: Some(LengthFieldDef {
                header_size: 2,
                length_offset: 1,
                length_encoding: Some("uint8".into()),
                length_adjust: None,
            }),
        });
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        // Just the header — payload not arrived yet.
        let first = decoder.process(&[0x10, 0x03], Direction::Rx);
        assert!(first.is_empty());
        let second = decoder.process(&[0xAA], Direction::Rx);
        assert!(second.is_empty());
        let third = decoder.process(&[0xBB, 0xCC], Direction::Rx);
        assert_eq!(third.len(), 1);
    }

    #[test]
    fn test_regex_framing_end_pattern_only() {
        let def = any_match_def(FramingDef {
            method: Some("regex".into()),
            start_pattern: None,
            end_pattern: Some(r"\r\n".into()),
            flag_byte: None,
            byte_stuffing: None,
            length_field: None,
        });
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(b"one\r\ntwo\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 2);
    }

    #[test]
    fn test_scan_protocol_dictionary_files_returns_paths() {
        let dir = std::env::temp_dir().join(format!("bothwire-pd-scan-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        // Legacy AT dictionary — scanner should migrate it.
        let p1 = dir.join("a.json");
        fs::write(
            &p1,
            r#"{"type":"at-dictionary","name":"Legacy","commands":{"+CSQ":{"description":"x"}}}"#,
        )
        .unwrap();
        // Non-dictionary JSON — should be skipped.
        let p2 = dir.join("b.json");
        fs::write(&p2, r#"{"type":"something-else","name":"Skip"}"#).unwrap();

        let pairs = scan_protocol_dictionary_files(&dir);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0, p1);
        assert_eq!(pairs[0].1.name, "Legacy");

        // Wrapper returns just definitions.
        let defs = scan_protocol_dictionaries(&dir);
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].name, "Legacy");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_scan_protocol_dictionary_files_missing_dir() {
        let dir = std::env::temp_dir().join(format!("bothwire-pd-missing-{}", Uuid::new_v4()));
        // Don't create it.
        assert!(scan_protocol_dictionary_files(&dir).is_empty());
        assert!(scan_protocol_dictionaries(&dir).is_empty());
    }

    #[test]
    fn test_scan_uses_filename_stem_as_id_when_uuid() {
        // A file whose JSON omits `id` but whose filename stem is a valid
        // UUID should report that UUID as the id — and it should be stable
        // across repeat scans (regression for the delete-after-import bug
        // where every scan generated a fresh UUID).
        let dir = std::env::temp_dir().join(format!("bothwire-pd-stem-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let stem = "3aba385d-6ffd-4fa8-85e8-37abf456ecd5";
        let path = dir.join(format!("{}.json", stem));
        fs::write(
            &path,
            r#"{"type":"protocol-dictionary","name":"NoId","messageTypes":[]}"#,
        )
        .unwrap();

        let first = scan_protocol_dictionary_files(&dir);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].1.id, stem);
        // Second scan must produce the same id.
        let second = scan_protocol_dictionary_files(&dir);
        assert_eq!(second[0].1.id, stem);

        // When the filename stem is NOT a UUID, we fall back to serde's
        // default (a fresh UUID each time — acceptable; only filename-based
        // files get the stable-id guarantee).
        let odd = dir.join("not-a-uuid.json");
        fs::write(
            &odd,
            r#"{"type":"protocol-dictionary","name":"Odd","messageTypes":[]}"#,
        )
        .unwrap();
        let pairs = scan_protocol_dictionary_files(&dir);
        let odd_def = pairs.iter().find(|(p, _)| p == &odd).unwrap();
        assert!(Uuid::parse_str(&odd_def.1.id).is_ok());
        assert_ne!(odd_def.1.id, stem);

        fs::remove_dir_all(&dir).ok();
    }

    // ── Regex extraction ────────────────────────────────────────────────

    fn make_regex_def(
        mt_id: &str,
        mt_pattern: &str,
        extraction_pattern: &str,
        fields: Vec<FieldDef>,
    ) -> ProtocolDictionaryDefinition {
        ProtocolDictionaryDefinition {
            id: new_uuid_string(),
            kind: "protocol-dictionary".into(),
            name: "RegexTest".into(),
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
            message_types: vec![MessageTypeDef {
                id: mt_id.into(),
                label: "Msg".into(),
                pattern: mt_pattern.into(),
                direction: None,
                category: None,
                color: None,
                summary_template: None,
                extraction: Some(ExtractionDef {
                    method: Some("regex".into()),
                    prefix_pattern: None,
                    delimiter: None,
                    quote_char: None,
                    pattern: Some(extraction_pattern.into()),
                }),
                fields: Some(fields),
            }],
            errors: None,
        }
    }

    fn plain_field(name: &str, label: Option<&str>) -> FieldDef {
        FieldDef {
            name: name.into(),
            label: label.map(String::from),
            index: None,
            description: None,
            values: None,
            color: None,
            byte_count: None,
            bits: None,
            format: None,
            encoding: None,
        }
    }

    #[test]
    fn test_regex_extraction_named_groups() {
        // Pattern like "TEMP=23.5 HUM=60" → capture name + value.
        let def = make_regex_def(
            "env",
            r"^TEMP=",
            r"TEMP=(?P<temp>[0-9.]+)\s+HUM=(?P<hum>[0-9]+)",
            vec![plain_field("temp", None), plain_field("hum", None)],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(b"TEMP=23.5 HUM=60\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        let temp = msgs[0].fields.iter().find(|f| f.name == "temp").unwrap();
        assert_eq!(temp.value, "23.5");
        let hum = msgs[0].fields.iter().find(|f| f.name == "hum").unwrap();
        assert_eq!(hum.value, "60");
    }

    #[test]
    fn test_regex_extraction_missing_group_is_skipped() {
        // Field whose name doesn't exist as a capture group is silently
        // dropped — lets authors mix captured fields with "maybe present"
        // ones without errors.
        let def = make_regex_def(
            "one",
            r"^VAL=",
            r"VAL=(?P<v>\d+)",
            vec![
                plain_field("v", None),
                plain_field("nope", None), // no capture group for this
            ],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(b"VAL=42\r\n", Direction::Rx);
        assert_eq!(msgs[0].fields.len(), 1);
        assert_eq!(msgs[0].fields[0].name, "v");
        assert_eq!(msgs[0].fields[0].value, "42");
    }

    #[test]
    fn test_regex_extraction_no_match_returns_empty() {
        // The message-type pattern classified the line, but the extraction
        // pattern doesn't match the text — no fields extracted.
        let def = make_regex_def(
            "x",
            r"^DATA",
            r"DATA=(?P<v>\d+)",
            vec![plain_field("v", None)],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(b"DATA (no equals sign)\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].fields.is_empty());
    }

    #[test]
    fn test_regex_extraction_values_lookup() {
        // FieldDef.values map still applies — regex extracts the raw value
        // and resolve_field_value replaces it with the human label.
        let mut fd = plain_field("code", None);
        let mut map = BTreeMap::new();
        map.insert("0".into(), "OK".into());
        map.insert("1".into(), "FAIL".into());
        fd.values = Some(map);
        let def = make_regex_def("s", r"^STATUS", r"STATUS=(?P<code>\d+)", vec![fd]);
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(b"STATUS=1\r\n", Direction::Rx);
        let code = msgs[0].fields.iter().find(|f| f.name == "code").unwrap();
        assert_eq!(code.value, "1 (FAIL)");
    }

    #[test]
    fn test_regex_extraction_multiple_messages() {
        // Verify one decoder processes two successive lines correctly —
        // regex state should not leak across messages.
        let def = make_regex_def(
            "n",
            r"^N=",
            r"N=(?P<val>\d+)",
            vec![plain_field("val", None)],
        );
        let mut decoder = ProtocolDictionaryDecoder::new(def);
        let msgs = decoder.process(b"N=1\r\nN=2\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].fields[0].value, "1");
        assert_eq!(msgs[1].fields[0].value, "2");
    }
}
