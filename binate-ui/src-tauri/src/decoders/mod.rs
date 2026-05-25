pub mod at;
pub mod frame;
pub mod json_plugin;
pub mod modbus_ascii;
pub mod modbus_pdu;
pub mod modbus_rtu;
pub mod nmea;
pub mod protocol_dictionary;

use serde::Serialize;
use std::collections::HashMap;
use std::time::SystemTime;
use uuid::Uuid;

/// Direction of data flow
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Tx,
    Rx,
}

/// A single decoded field (name-value pair)
#[derive(Debug, Clone, Serialize)]
pub struct DecodedField {
    pub name: String,
    pub value: String,
}

/// A decoded message produced by a protocol decoder
#[derive(Debug, Clone, Serialize)]
pub struct DecodedMessage {
    pub decoder_name: String,
    pub summary: String,
    pub raw: String,
    pub fields: Vec<DecodedField>,
    pub direction: Direction,
    pub timestamp: u64, // millis since UNIX epoch for JSON serialization
    pub color: MessageColor,
}

/// Color hint for display
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageColor {
    Cyan,
    Green,
    Red,
    Yellow,
    Gray,
    Magenta,
}

/// Trait that all protocol decoders implement
pub trait ProtocolDecoder: Send {
    fn name(&self) -> &str;
    fn id(&self) -> &str;
    fn process(&mut self, data: &[u8], direction: Direction) -> Vec<DecodedMessage>;
    fn reset(&mut self);
}

/// Info about a decoder for listing purposes
#[derive(Debug, Clone, Serialize)]
pub struct DecoderInfo {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

/// Observer callback invoked with the batch of new messages produced by
/// a single `DecoderEngine::process` call.
pub type MessagesDecodedObserver = Box<dyn Fn(&[DecodedMessage]) + Send + Sync>;

/// The decoder engine holds all decoders, routes data, stores messages
pub struct DecoderEngine {
    decoders: Vec<(Box<dyn ProtocolDecoder>, bool)>, // (decoder, enabled)
    messages: Vec<DecodedMessage>,
    max_messages: usize,
    /// Observers called with each batch of newly-decoded messages. Multi-
    /// subscriber dictionary (keyed by UUID) mirrors Swift's
    /// `messagesDecodedObservers`.
    pub messages_decoded_observers: HashMap<Uuid, MessagesDecodedObserver>,
}

impl Default for DecoderEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl DecoderEngine {
    pub fn new() -> Self {
        Self {
            decoders: Vec::new(),
            messages: Vec::new(),
            max_messages: 10000,
            messages_decoded_observers: HashMap::new(),
        }
    }

    /// Create an engine pre-loaded with all built-in decoders
    pub fn with_defaults() -> Self {
        let mut engine = Self::new();
        engine.add_decoder(Box::new(at::ATCommandDecoder::new()), false);
        engine.add_decoder(Box::new(nmea::NMEADecoder::new()), false);
        engine.add_decoder(Box::new(modbus_rtu::ModbusRTUDecoder::new()), false);
        engine.add_decoder(Box::new(modbus_ascii::ModbusASCIIDecoder::new()), false);
        engine.add_decoder(Box::new(frame::FrameDecoder::new()), false);
        engine
    }

    pub fn add_decoder(&mut self, decoder: Box<dyn ProtocolDecoder>, enabled: bool) {
        self.decoders.push((decoder, enabled));
    }

    /// Register user-defined JSON plugin decoders. Each definition becomes a
    /// `JSONPluginDecoder` instance with its own RX/TX buffers, so the same
    /// definition can be registered on multiple engines independently.
    pub fn add_json_plugins(&mut self, defs: &[json_plugin::JSONDecoderDefinition]) {
        for def in defs {
            self.add_decoder(
                Box::new(json_plugin::JSONPluginDecoder::new(def.clone())),
                false,
            );
        }
    }

    /// Register user-defined Protocol Dictionary decoders (per-session).
    pub fn add_protocol_dictionaries(
        &mut self,
        defs: &[protocol_dictionary::ProtocolDictionaryDefinition],
    ) {
        for def in defs {
            self.add_decoder(
                Box::new(protocol_dictionary::ProtocolDictionaryDecoder::new(
                    def.clone(),
                )),
                false,
            );
        }
    }

    /// List all decoders with their enabled status
    pub fn list(&self) -> Vec<DecoderInfo> {
        self.decoders
            .iter()
            .map(|(d, enabled)| DecoderInfo {
                id: d.id().to_string(),
                name: d.name().to_string(),
                enabled: *enabled,
            })
            .collect()
    }

    /// Enable a decoder by ID
    pub fn enable(&mut self, id: &str) -> bool {
        for (d, enabled) in &mut self.decoders {
            if d.id() == id {
                *enabled = true;
                return true;
            }
        }
        false
    }

    /// Disable a decoder by ID
    pub fn disable(&mut self, id: &str) -> bool {
        for (d, enabled) in &mut self.decoders {
            if d.id() == id {
                *enabled = false;
                return true;
            }
        }
        false
    }

    /// Remove a decoder by ID. Returns true if one was removed. Used when a
    /// user-defined decoder file gets deleted from disk while live sessions
    /// still have it registered.
    pub fn remove(&mut self, id: &str) -> bool {
        let len_before = self.decoders.len();
        self.decoders.retain(|(d, _)| d.id() != id);
        self.decoders.len() != len_before
    }

    /// Feed data to all enabled decoders and collect messages
    pub fn process(&mut self, data: &[u8], direction: Direction) -> Vec<DecodedMessage> {
        let mut new_messages = Vec::new();
        for (decoder, enabled) in &mut self.decoders {
            if *enabled {
                let msgs = decoder.process(data, direction);
                new_messages.extend(msgs);
            }
        }
        self.messages.extend(new_messages.clone());

        // Trim to max
        if self.messages.len() > self.max_messages {
            let excess = self.messages.len() - self.max_messages;
            self.messages.drain(..excess);
        }

        // Notify observers with the newly-produced batch (if any).
        if !new_messages.is_empty() && !self.messages_decoded_observers.is_empty() {
            for cb in self.messages_decoded_observers.values() {
                cb(&new_messages);
            }
        }

        new_messages
    }

    /// Get messages, optionally filtered by timestamp and limited
    pub fn messages(&self, since: Option<u64>, limit: Option<usize>) -> Vec<DecodedMessage> {
        let iter: Box<dyn Iterator<Item = &DecodedMessage>> = if let Some(ts) = since {
            Box::new(self.messages.iter().filter(move |m| m.timestamp > ts))
        } else {
            Box::new(self.messages.iter())
        };

        let msgs: Vec<DecodedMessage> = if let Some(lim) = limit {
            iter.take(lim).cloned().collect()
        } else {
            iter.cloned().collect()
        };
        msgs
    }

    /// Clear all stored messages
    pub fn clear(&mut self) {
        self.messages.clear();
    }

    /// Reset all decoders (clear their internal buffers)
    pub fn reset_all(&mut self) {
        for (decoder, _) in &mut self.decoders {
            decoder.reset();
        }
        self.messages.clear();
    }
}

/// Helper to get current timestamp as millis since UNIX epoch
pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_engine_list_defaults() {
        let engine = DecoderEngine::with_defaults();
        let list = engine.list();
        assert_eq!(list.len(), 5);
        // All disabled by default
        for info in &list {
            assert!(!info.enabled);
        }
    }

    #[test]
    fn test_engine_enable_disable() {
        let mut engine = DecoderEngine::with_defaults();
        assert!(engine.enable("at-commands"));
        let list = engine.list();
        assert!(list.iter().find(|d| d.id == "at-commands").unwrap().enabled);

        assert!(engine.disable("at-commands"));
        let list = engine.list();
        assert!(!list.iter().find(|d| d.id == "at-commands").unwrap().enabled);

        // Non-existent decoder
        assert!(!engine.enable("nonexistent"));
        assert!(!engine.disable("nonexistent"));
    }

    #[test]
    fn test_engine_remove() {
        let mut engine = DecoderEngine::with_defaults();
        let before = engine.list().len();

        // Remove an existing decoder — returns true and shrinks the list.
        assert!(engine.remove("at-commands"));
        let after = engine.list();
        assert_eq!(after.len(), before - 1);
        assert!(after.iter().all(|d| d.id != "at-commands"));

        // Remove again — no match, returns false, list unchanged.
        assert!(!engine.remove("at-commands"));
        assert_eq!(engine.list().len(), before - 1);

        // Remove never-existed decoder — returns false.
        assert!(!engine.remove("nonexistent"));
    }

    #[test]
    fn test_engine_process_disabled_decoder() {
        let mut engine = DecoderEngine::with_defaults();
        // All disabled, should produce no messages
        let msgs = engine.process(b"AT\r\n", Direction::Tx);
        assert!(msgs.is_empty());
    }

    #[test]
    fn test_engine_process_enabled_decoder() {
        let mut engine = DecoderEngine::with_defaults();
        engine.enable("at-commands");
        let msgs = engine.process(b"AT\r\n", Direction::Tx);
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].summary.contains("Command"));
    }

    #[test]
    fn test_engine_message_cap() {
        let mut engine = DecoderEngine::new();
        engine.add_decoder(Box::new(at::ATCommandDecoder::new()), true);
        engine.max_messages = 5;

        for _ in 0..10 {
            engine.process(b"OK\r\n", Direction::Rx);
        }
        assert_eq!(engine.messages.len(), 5);
    }

    #[test]
    fn test_engine_messages_filter() {
        let mut engine = DecoderEngine::new();
        engine.add_decoder(Box::new(at::ATCommandDecoder::new()), true);
        engine.process(b"OK\r\n", Direction::Rx);
        engine.process(b"ERROR\r\n", Direction::Rx);

        let all = engine.messages(None, None);
        assert_eq!(all.len(), 2);

        let limited = engine.messages(None, Some(1));
        assert_eq!(limited.len(), 1);
    }

    #[test]
    fn test_engine_clear() {
        let mut engine = DecoderEngine::new();
        engine.add_decoder(Box::new(at::ATCommandDecoder::new()), true);
        engine.process(b"OK\r\n", Direction::Rx);
        assert_eq!(engine.messages(None, None).len(), 1);
        engine.clear();
        assert_eq!(engine.messages(None, None).len(), 0);
    }

    #[test]
    fn test_engine_reset_all() {
        let mut engine = DecoderEngine::new();
        engine.add_decoder(Box::new(at::ATCommandDecoder::new()), true);
        // Buffer partial data
        engine.process(b"AT+CG", Direction::Tx);
        engine.reset_all();
        // After reset, new data should work independently
        let msgs = engine.process(b"OK\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].summary, "OK");
    }
}
