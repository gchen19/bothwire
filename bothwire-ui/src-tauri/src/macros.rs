use crate::config_file::{ConfigFile, Problem};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A single action in a macro sequence.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MacroAction {
    /// "send", "send_hex", or "delay"
    pub action_type: String,
    /// Text payload for send/send_hex actions
    pub text: Option<String>,
    /// Delay in milliseconds for delay actions
    pub delay_ms: Option<u64>,
}

/// A named macro — a sequence of actions optionally bound to a keyboard shortcut.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Macro {
    pub id: String,
    pub name: String,
    pub actions: Vec<MacroAction>,
    /// 1-9 for Ctrl+1 through Ctrl+9, or None
    pub shortcut_number: Option<u32>,
}

/// Persists macros to a JSON file on disk.
pub struct MacroStore {
    macros: Vec<Macro>,
    file: ConfigFile,
}

impl MacroStore {
    /// Load macros from a JSON file. Creates an empty store if the file doesn't exist.
    /// Macros that can't be read are left out: see [`Self::problem`].
    pub fn load(path: PathBuf) -> Self {
        let (macros, file) = ConfigFile::read::<Vec<Macro>>(path);
        Self { macros, file }
    }

    /// What was wrong with the file when it was loaded.
    pub fn problem(&self) -> Option<&Problem> {
        self.file.problem()
    }

    /// Persist current macros to disk.
    pub fn save(&self) -> Result<(), String> {
        self.file
            .write(&self.macros)
            .map_err(|e| format!("Failed to write macros file: {}", e))
    }

    /// Return all macros.
    pub fn list(&self) -> &[Macro] {
        &self.macros
    }

    /// Add a new macro or update an existing one (matched by id).
    /// If the macro has a shortcut, clears conflicting shortcuts from other macros.
    pub fn add(&mut self, mac: Macro) {
        // Clear conflicting shortcut
        if let Some(num) = mac.shortcut_number {
            for existing in self.macros.iter_mut() {
                if existing.id != mac.id && existing.shortcut_number == Some(num) {
                    existing.shortcut_number = None;
                }
            }
        }

        if let Some(idx) = self.macros.iter().position(|m| m.id == mac.id) {
            self.macros[idx] = mac;
        } else {
            self.macros.push(mac);
        }
    }

    /// Remove a macro by id. Returns true if found.
    pub fn remove(&mut self, id: &str) -> bool {
        let len_before = self.macros.len();
        self.macros.retain(|m| m.id != id);
        self.macros.len() < len_before
    }

    /// Get a macro by id.
    pub fn get(&self, id: &str) -> Option<&Macro> {
        self.macros.iter().find(|m| m.id == id)
    }

    /// Find the macro assigned to a shortcut number (1-9).
    pub fn get_by_shortcut(&self, number: u32) -> Option<&Macro> {
        self.macros
            .iter()
            .find(|m| m.shortcut_number == Some(number))
    }

    /// Execute a macro's actions sequentially.
    /// `send_fn` is called for send/send_hex actions with the bytes to transmit.
    /// Delays pause the current thread.
    pub fn run(
        &self,
        id: &str,
        send_fn: impl Fn(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        let mac = self
            .get(id)
            .ok_or_else(|| format!("Macro not found: {}", id))?;

        for action in &mac.actions {
            match action.action_type.as_str() {
                "send" => {
                    if let Some(ref text) = action.text {
                        let bytes = process_escapes(text);
                        if !bytes.is_empty() {
                            send_fn(&bytes)?;
                        }
                    }
                }
                "send_hex" => {
                    if let Some(ref hex) = action.text {
                        let bytes = parse_hex_string(hex)?;
                        if !bytes.is_empty() {
                            send_fn(&bytes)?;
                        }
                    }
                }
                "delay" => {
                    if let Some(ms) = action.delay_ms {
                        std::thread::sleep(std::time::Duration::from_millis(ms));
                    }
                }
                other => {
                    return Err(format!("Unknown action type: {}", other));
                }
            }
        }
        Ok(())
    }
}

/// Parse a hex string like "41 42 43" or "0x41 0x42" into bytes.
fn parse_hex_string(hex: &str) -> Result<Vec<u8>, String> {
    hex.split_whitespace()
        .map(|h| {
            let h = h.trim_start_matches("0x").trim_start_matches("0X");
            u8::from_str_radix(h, 16).map_err(|e| format!("Invalid hex '{}': {}", h, e))
        })
        .collect()
}

/// Process escape sequences in a string, returning raw bytes.
/// Supports: \r (CR), \n (LF), \t (TAB), \\ (backslash), \xHH (hex byte).
pub fn process_escapes(input: &str) -> Vec<u8> {
    let mut result = Vec::new();
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('r') => result.push(0x0D),
                Some('n') => result.push(0x0A),
                Some('t') => result.push(0x09),
                Some('\\') => result.push(b'\\'),
                Some('x') | Some('X') => {
                    let h1 = chars.next();
                    let h2 = chars.next();
                    match (h1, h2) {
                        (Some(a), Some(b)) => {
                            let hex_str: String = [a, b].iter().collect();
                            match u8::from_str_radix(&hex_str, 16) {
                                Ok(byte) => result.push(byte),
                                Err(_) => {
                                    // Invalid hex — emit literal
                                    result.extend_from_slice(b"\\x");
                                    result.extend_from_slice(a.to_string().as_bytes());
                                    result.extend_from_slice(b.to_string().as_bytes());
                                }
                            }
                        }
                        (Some(a), None) => {
                            result.extend_from_slice(b"\\x");
                            result.extend_from_slice(a.to_string().as_bytes());
                        }
                        _ => {
                            result.extend_from_slice(b"\\x");
                        }
                    }
                }
                Some(c) => {
                    result.push(b'\\');
                    result.extend_from_slice(c.to_string().as_bytes());
                }
                None => {
                    result.push(b'\\');
                }
            }
        } else {
            result.extend_from_slice(ch.to_string().as_bytes());
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn temp_path() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bothwire-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("macros.json")
    }

    #[test]
    fn a_bad_macro_does_not_lose_the_others() {
        // gh #384
        let path = temp_path();
        let good = r#"{"id": "good", "name": "Good", "actions": []}"#;
        std::fs::write(
            &path,
            format!(r#"[{good}, {{"id": "bad", "name": "Bad"}}]"#),
        )
        .unwrap();
        let store = MacroStore::load(path.clone());
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].name, "Good");
        assert_eq!(store.problem().unwrap().lost, ["Bad"]);

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_macro_store_add_and_list() {
        let path = temp_path();
        let mut store = MacroStore::load(path.clone());

        let m1 = Macro {
            id: "id1".into(),
            name: "Macro 1".into(),
            actions: vec![MacroAction {
                action_type: "send".into(),
                text: Some("hello".into()),
                delay_ms: None,
            }],
            shortcut_number: None,
        };
        let m2 = Macro {
            id: "id2".into(),
            name: "Macro 2".into(),
            actions: vec![MacroAction {
                action_type: "delay".into(),
                text: None,
                delay_ms: Some(100),
            }],
            shortcut_number: Some(1),
        };

        store.add(m1);
        store.add(m2);

        assert_eq!(store.list().len(), 2);
        assert_eq!(store.list()[0].name, "Macro 1");
        assert_eq!(store.list()[1].name, "Macro 2");

        // Clean up
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_macro_store_remove() {
        let path = temp_path();
        let mut store = MacroStore::load(path.clone());

        store.add(Macro {
            id: "id1".into(),
            name: "ToDelete".into(),
            actions: vec![MacroAction {
                action_type: "send".into(),
                text: Some("x".into()),
                delay_ms: None,
            }],
            shortcut_number: None,
        });
        assert_eq!(store.list().len(), 1);

        let removed = store.remove("id1");
        assert!(removed);
        assert!(store.list().is_empty());

        // Remove non-existent
        let removed = store.remove("nope");
        assert!(!removed);

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_macro_store_save_load() {
        let path = temp_path();

        {
            let mut store = MacroStore::load(path.clone());
            store.add(Macro {
                id: "id1".into(),
                name: "Persisted".into(),
                actions: vec![MacroAction {
                    action_type: "send".into(),
                    text: Some("AT\\r\\n".into()),
                    delay_ms: None,
                }],
                shortcut_number: Some(3),
            });
            store.save().unwrap();
        }

        // Reload from file
        let store2 = MacroStore::load(path.clone());
        assert_eq!(store2.list().len(), 1);
        assert_eq!(store2.list()[0].name, "Persisted");
        assert_eq!(store2.list()[0].shortcut_number, Some(3));

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_shortcut_conflict() {
        let path = temp_path();
        let mut store = MacroStore::load(path.clone());

        store.add(Macro {
            id: "id1".into(),
            name: "First".into(),
            actions: vec![MacroAction {
                action_type: "send".into(),
                text: Some("a".into()),
                delay_ms: None,
            }],
            shortcut_number: Some(1),
        });

        // Second macro takes shortcut 1 — first should lose it
        store.add(Macro {
            id: "id2".into(),
            name: "Second".into(),
            actions: vec![MacroAction {
                action_type: "send".into(),
                text: Some("b".into()),
                delay_ms: None,
            }],
            shortcut_number: Some(1),
        });

        assert_eq!(store.get("id1").unwrap().shortcut_number, None);
        assert_eq!(store.get("id2").unwrap().shortcut_number, Some(1));

        // get_by_shortcut should return the second
        let found = store.get_by_shortcut(1).unwrap();
        assert_eq!(found.id, "id2");

        // Unassigned shortcut returns None
        assert!(store.get_by_shortcut(5).is_none());

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_escape_sequences() {
        let result = process_escapes("cmd\\r\\n");
        assert_eq!(result, vec![b'c', b'm', b'd', 0x0D, 0x0A]);
    }

    #[test]
    fn test_escape_tab() {
        let result = process_escapes("a\\tb");
        assert_eq!(result, vec![b'a', 0x09, b'b']);
    }

    #[test]
    fn test_escape_backslash() {
        let result = process_escapes("a\\\\b");
        assert_eq!(result, vec![b'a', b'\\', b'b']);
    }

    #[test]
    fn test_hex_escape() {
        let result = process_escapes("\\x41");
        assert_eq!(result, vec![0x41]); // 'A'

        let result2 = process_escapes("\\xFF\\x00\\x7F");
        assert_eq!(result2, vec![0xFF, 0x00, 0x7F]);
    }

    #[test]
    fn test_hex_escape_lowercase() {
        let result = process_escapes("\\x1b");
        assert_eq!(result, vec![0x1B]);
    }

    #[test]
    fn test_hex_escape_uppercase_x() {
        let result = process_escapes("\\X1B");
        assert_eq!(result, vec![0x1B]);
    }

    #[test]
    fn test_escape_mixed() {
        let result = process_escapes("AT\\r\\n\\x00");
        assert_eq!(result, vec![b'A', b'T', 0x0D, 0x0A, 0x00]);
    }

    #[test]
    fn test_escape_invalid_hex() {
        let result = process_escapes("\\xGG");
        assert_eq!(result, b"\\xGG");
    }

    #[test]
    fn test_escape_trailing_backslash() {
        let result = process_escapes("cmd\\");
        assert_eq!(result, vec![b'c', b'm', b'd', b'\\']);
    }

    #[test]
    fn test_escape_empty() {
        let result = process_escapes("");
        assert!(result.is_empty());
    }

    #[test]
    fn test_escape_no_escapes() {
        let result = process_escapes("hello");
        assert_eq!(result, b"hello");
    }

    #[test]
    fn test_run_macro_actions() {
        let path = temp_path();
        let mut store = MacroStore::load(path.clone());

        store.add(Macro {
            id: "run1".into(),
            name: "Run Test".into(),
            actions: vec![
                MacroAction {
                    action_type: "send".into(),
                    text: Some("hello\\r".into()),
                    delay_ms: None,
                },
                MacroAction {
                    action_type: "delay".into(),
                    text: None,
                    delay_ms: Some(10),
                },
                MacroAction {
                    action_type: "send".into(),
                    text: Some("world\\n".into()),
                    delay_ms: None,
                },
            ],
            shortcut_number: None,
        });

        let sent = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
        let sent_clone = sent.clone();

        store
            .run("run1", move |bytes| {
                sent_clone.lock().unwrap().push(bytes.to_vec());
                Ok(())
            })
            .unwrap();

        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 2);
        // "hello" + CR
        assert_eq!(sent[0], vec![b'h', b'e', b'l', b'l', b'o', 0x0D]);
        // "world" + LF
        assert_eq!(sent[1], vec![b'w', b'o', b'r', b'l', b'd', 0x0A]);

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_run_macro_send_hex() {
        let path = temp_path();
        let mut store = MacroStore::load(path.clone());

        store.add(Macro {
            id: "hex1".into(),
            name: "Hex Test".into(),
            actions: vec![MacroAction {
                action_type: "send_hex".into(),
                text: Some("41 42 43".into()),
                delay_ms: None,
            }],
            shortcut_number: None,
        });

        let sent = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
        let sent_clone = sent.clone();

        store
            .run("hex1", move |bytes| {
                sent_clone.lock().unwrap().push(bytes.to_vec());
                Ok(())
            })
            .unwrap();

        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0], vec![0x41, 0x42, 0x43]); // "ABC"

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_run_macro_not_found() {
        let path = temp_path();
        let store = MacroStore::load(path.clone());

        let result = store.run("nonexistent", |_| Ok(()));
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("not found"));

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_macro_store_persistence() {
        let path = temp_path();

        {
            let mut store = MacroStore::load(path.clone());
            store.add(Macro {
                id: "p1".into(),
                name: "Alpha".into(),
                actions: vec![
                    MacroAction {
                        action_type: "send".into(),
                        text: Some("AT\\r".into()),
                        delay_ms: None,
                    },
                    MacroAction {
                        action_type: "delay".into(),
                        text: None,
                        delay_ms: Some(500),
                    },
                ],
                shortcut_number: Some(2),
            });
            store.add(Macro {
                id: "p2".into(),
                name: "Beta".into(),
                actions: vec![MacroAction {
                    action_type: "send_hex".into(),
                    text: Some("FF 00".into()),
                    delay_ms: None,
                }],
                shortcut_number: None,
            });
            store.save().unwrap();
        }

        // Reload and verify
        let store2 = MacroStore::load(path.clone());
        assert_eq!(store2.list().len(), 2);

        let alpha = store2.get("p1").unwrap();
        assert_eq!(alpha.name, "Alpha");
        assert_eq!(alpha.shortcut_number, Some(2));
        assert_eq!(alpha.actions.len(), 2);
        assert_eq!(alpha.actions[0].action_type, "send");
        assert_eq!(alpha.actions[0].text.as_deref(), Some("AT\\r"));
        assert_eq!(alpha.actions[1].action_type, "delay");
        assert_eq!(alpha.actions[1].delay_ms, Some(500));

        let beta = store2.get("p2").unwrap();
        assert_eq!(beta.name, "Beta");
        assert_eq!(beta.shortcut_number, None);

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_macro_store_update_existing() {
        let path = temp_path();
        let mut store = MacroStore::load(path.clone());

        store.add(Macro {
            id: "u1".into(),
            name: "Original".into(),
            actions: vec![MacroAction {
                action_type: "send".into(),
                text: Some("old".into()),
                delay_ms: None,
            }],
            shortcut_number: None,
        });

        // Update with same id
        store.add(Macro {
            id: "u1".into(),
            name: "Updated".into(),
            actions: vec![MacroAction {
                action_type: "send".into(),
                text: Some("new".into()),
                delay_ms: None,
            }],
            shortcut_number: Some(5),
        });

        assert_eq!(store.list().len(), 1);
        assert_eq!(store.get("u1").unwrap().name, "Updated");
        assert_eq!(store.get("u1").unwrap().shortcut_number, Some(5));

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_parse_hex_string() {
        assert_eq!(
            parse_hex_string("41 42 43").unwrap(),
            vec![0x41, 0x42, 0x43]
        );
        assert_eq!(parse_hex_string("0x41 0x42").unwrap(), vec![0x41, 0x42]);
        assert_eq!(
            parse_hex_string("ff 00 7f").unwrap(),
            vec![0xFF, 0x00, 0x7F]
        );
        assert!(parse_hex_string("GG").is_err());
    }

    #[test]
    fn test_load_nonexistent_file() {
        let path = std::env::temp_dir().join("bothwire-nonexistent-12345/macros.json");
        let store = MacroStore::load(path);
        assert!(store.list().is_empty());
    }
}
