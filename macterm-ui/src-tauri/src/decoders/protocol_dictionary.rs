//! Protocol-agnostic decoder driven by a JSON schema. Schema fields mirror
//! the Swift reference `MacTerm/Models/ProtocolDictionaryDecoder.swift` 1:1
//! on the wire (camelCase) via `#[serde(rename_all = "camelCase")]`.
//!
//! This module is the data model + loader + legacy migration. Actual
//! message decoding is layered on in follow-up modules/commits.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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
}
