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

/// One `T` for the bytes sent and one for the bytes received.
///
/// The two directions are separate streams: a command can go out while a line is
/// still coming in. A decoder that collects bytes across calls keeps them in one of
/// these, so that neither direction ends up inside the other's message (gh #390).
#[derive(Debug, Default)]
pub(crate) struct PerDirection<T> {
    tx: T,
    rx: T,
}

impl<T> PerDirection<T> {
    pub fn get_mut(&mut self, direction: Direction) -> &mut T {
        match direction {
            Direction::Tx => &mut self.tx,
            Direction::Rx => &mut self.rx,
        }
    }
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

/// A message and its number: the first a session decodes has 0, and none is used twice.
#[derive(Debug, Clone, Serialize)]
pub struct NumberedMessage {
    pub index: u64,
    #[serde(flatten)]
    pub message: DecodedMessage,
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
    /// Decode the next bytes of one direction. What is incomplete waits for the next
    /// call with the same direction; see [`PerDirection`].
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
    /// How many messages came before `messages[0]`.
    dropped: u64,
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
            dropped: 0,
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

    /// Enable a decoder by ID. It starts afresh: what it knew is from before it was off.
    pub fn enable(&mut self, id: &str) -> bool {
        for (d, enabled) in &mut self.decoders {
            if d.id() == id {
                if !*enabled {
                    d.reset();
                }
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
            self.dropped += excess as u64;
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

    /// The first `limit` messages from number `index` on. Unlike a time, a number says
    /// exactly where the last call stopped: many messages share a millisecond when a
    /// paste is decoded (gh #390).
    pub fn messages_from(&self, index: u64, limit: usize) -> Vec<NumberedMessage> {
        (self.dropped..)
            .zip(&self.messages)
            .skip(index.saturating_sub(self.dropped) as usize)
            .take(limit)
            .map(|(index, message)| NumberedMessage {
                index,
                message: message.clone(),
            })
            .collect()
    }

    /// Clear all stored messages
    pub fn clear(&mut self) {
        self.dropped += self.messages.len() as u64;
        self.messages.clear();
    }

    /// Reset all decoders (clear their internal buffers). The messages stay.
    pub fn reset_all(&mut self) {
        for (decoder, _) in &mut self.decoders {
            decoder.reset();
        }
    }
}

/// Helper to get current timestamp as millis since UNIX epoch
pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Shared helpers for the decoder property tests (gh #317).
#[cfg(test)]
pub(crate) mod prop_support {
    use super::*;
    use crate::test_rng::{hex, Rng};

    /// Everything a message carries except its wall-clock timestamp, which
    /// differs between two otherwise identical decodes.
    pub type MsgKey = (
        String,
        String,
        String,
        Vec<(String, String)>,
        Direction,
        MessageColor,
    );

    pub fn keys(msgs: &[DecodedMessage]) -> Vec<MsgKey> {
        msgs.iter()
            .map(|m| {
                (
                    m.decoder_name.clone(),
                    m.summary.clone(),
                    m.raw.clone(),
                    m.fields
                        .iter()
                        .map(|f| (f.name.clone(), f.value.clone()))
                        .collect(),
                    m.direction,
                    m.color,
                )
            })
            .collect()
    }

    /// Function codes worth hitting: every one the PDU parser knows, their
    /// exception forms, and a few it does not.
    pub const MODBUS_FCS: &[u8] = &[
        0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x0F, 0x10, 0x81, 0x83, 0x86, 0x90, 0x00, 0x2B,
        0x42, 0xFF,
    ];

    /// Unit id, function code and PDU data of a Modbus frame: request-shaped,
    /// response-shaped, exception-shaped, or arbitrary.
    pub fn modbus_parts(rng: &mut Rng) -> (u8, u8, Vec<u8>) {
        let unit = if rng.bool() {
            rng.range(1, 247) as u8
        } else {
            rng.byte()
        };
        let fc = if rng.one_in(5) {
            rng.byte()
        } else {
            *rng.pick(MODBUS_FCS)
        };
        let data = match rng.below(5) {
            0 => rng.bytes(4), // read request / write-single echo / write-multiple response
            1 => {
                let bc = rng.len_upto(250);
                let mut d = vec![bc as u8];
                d.extend(rng.bytes(bc));
                d
            }
            2 => {
                let bc = rng.len_upto(240);
                let mut d = rng.bytes(4);
                d.push(bc as u8);
                d.extend(rng.bytes(bc));
                d
            }
            3 => vec![rng.byte()], // exception code / exception status
            _ => {
                let len = rng.len_upto(252);
                rng.bytes(len)
            }
        };
        (unit, fc, data)
    }

    /// Feed `chunks` to `decoder` as successive reads; collect every message.
    pub fn feed(
        decoder: &mut dyn ProtocolDecoder,
        chunks: &[&[u8]],
        direction: Direction,
    ) -> Vec<MsgKey> {
        let mut out = Vec::new();
        for chunk in chunks {
            out.extend(keys(&decoder.process(chunk, direction)));
        }
        out
    }

    /// Decode `input` in one read, byte by byte, and in random reads, each
    /// with a fresh decoder from `make`: all three must produce the same
    /// messages. Each run doubles as a no-panic check on that chunking.
    pub fn assert_chunking_invariant(
        rng: &mut Rng,
        input: &[u8],
        direction: Direction,
        make: &dyn Fn() -> Box<dyn ProtocolDecoder>,
    ) {
        let whole = feed(make().as_mut(), &[input], direction);
        let bytewise: Vec<&[u8]> = input.chunks(1).collect();
        let by_byte = feed(make().as_mut(), &bytewise, direction);
        assert_eq!(
            whole,
            by_byte,
            "one read vs byte-by-byte differ\n  input: {}",
            hex(input)
        );
        let chunks = rng.random_chunks(input);
        let sizes: Vec<usize> = chunks.iter().map(|c| c.len()).collect();
        let chunked = feed(make().as_mut(), &chunks, direction);
        assert_eq!(
            whole,
            chunked,
            "one read vs random reads differ\n  input: {}\n  read sizes: {sizes:?}",
            hex(input)
        );
    }

    /// Feed `input` in arbitrary reads, then `reset` and feed it again: the
    /// decoder must survive both and decode identically after the reset.
    pub fn assert_survives(rng: &mut Rng, decoder: &mut dyn ProtocolDecoder, input: &[u8]) {
        let direction = if rng.bool() {
            Direction::Rx
        } else {
            Direction::Tx
        };
        let chunks = rng.chunks(input);
        let first = feed(decoder, &chunks, direction);
        decoder.reset();
        let second = feed(decoder, &chunks, direction);
        decoder.reset();
        assert_eq!(
            first,
            second,
            "decode after reset() differs\n  input: {}",
            hex(input)
        );
    }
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

    /// A send in the middle of a received line, for every built-in decoder: both come
    /// out whole, each with its own direction (gh #390).
    #[test]
    fn a_send_in_the_middle_of_a_received_line_corrupts_neither() {
        let rmc =
            b"$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A\r\n".as_slice();
        // Received, then sent. The command is not terminated by the same bytes in all.
        let cases: [(&str, &[u8], &[u8]); 5] = [
            ("at-commands", b"+CSQ: 24,99\r\n", b"AT+CREG?\r"),
            ("nmea-0183", rmc, b"$PMTK220,1000*1F\r"),
            (
                "modbus-rtu",
                &[0x11, 0x03, 0x02, 0x00, 0x2A, 0xF8, 0x58],
                &[0x01, 0x03, 0x00, 0x00, 0x00, 0x01, 0x84, 0x0A],
            ),
            ("modbus-ascii", b":0103020001F9\r\n", b":0103006B00038E\r"),
            ("frame-decoder", &[0xAA, 3, 1, 2, 3], &[0xAA, 2, 7, 8]),
        ];
        for (id, received, sent) in cases {
            let alone = |data: &[u8], direction| {
                let mut engine = DecoderEngine::with_defaults();
                assert!(engine.enable(id));
                prop_support::keys(&engine.process(data, direction))
            };
            let (rx, tx) = (alone(received, Direction::Rx), alone(sent, Direction::Tx));
            assert_eq!((rx.len(), tx.len()), (1, 1), "{id}");

            // Cut both everywhere, so that each is interrupted by the other.
            for at in 1..received.len() {
                for cut in 1..sent.len() {
                    let mut engine = DecoderEngine::with_defaults();
                    engine.enable(id);
                    engine.process(&received[..at], Direction::Rx);
                    engine.process(&sent[..cut], Direction::Tx);
                    engine.process(&received[at..], Direction::Rx);
                    engine.process(&sent[cut..], Direction::Tx);
                    let got = prop_support::keys(&engine.messages(None, None));
                    assert_eq!(got, [rx.clone(), tx.clone()].concat(), "{id} {at} {cut}");
                }
            }
        }
    }

    /// A reader that goes on where it stopped gets every message once, however many share
    /// a millisecond, after a clear, and after the oldest ones are dropped (gh #390).
    #[test]
    fn numbered_messages_are_read_exactly_once() {
        let mut engine = DecoderEngine::with_defaults();
        engine.enable("at-commands");
        let mut next = 0;
        let mut read = |engine: &DecoderEngine| {
            let mut got = Vec::new();
            loop {
                let page = engine.messages_from(next, 200);
                let Some(last) = page.last() else { return got };
                next = last.index + 1;
                got.extend(page.into_iter().map(|m| m.message.raw));
            }
        };
        let lines = |range: std::ops::Range<usize>| -> Vec<String> {
            range.map(|i| format!("AT+N={i}")).collect()
        };
        let send = |engine: &mut DecoderEngine, lines: &[String]| {
            engine.process((lines.join("\r") + "\r").as_bytes(), Direction::Tx);
        };

        send(&mut engine, &lines(0..700));
        assert_eq!(read(&engine), lines(0..700));
        send(&mut engine, &lines(700..701));
        assert_eq!(read(&engine), lines(700..701));
        assert!(read(&engine).is_empty());

        engine.clear();
        send(&mut engine, &lines(0..3));
        assert_eq!(read(&engine), lines(0..3));

        // More than are kept: the reader goes on with the oldest one left.
        send(&mut engine, &lines(0..10_050));
        assert_eq!(read(&engine), lines(50..10_050));
    }

    /// A decoder that is turned on starts afresh: neither half a line nor who asked for
    /// what is left from before. Turning it on again while it is on changes nothing.
    #[test]
    fn turning_a_decoder_on_resets_it() {
        let mut engine = DecoderEngine::with_defaults();
        let raw = |engine: &mut DecoderEngine, data: &[u8]| -> Vec<String> {
            let msgs = engine.process(data, Direction::Rx);
            msgs.into_iter().map(|m| m.raw).collect()
        };
        engine.enable("at-commands");
        raw(&mut engine, b"O");
        engine.enable("at-commands");
        assert_eq!(raw(&mut engine, b"K\r"), ["OK"]);

        raw(&mut engine, b"+CS");
        engine.disable("at-commands");
        engine.enable("at-commands");
        assert_eq!(raw(&mut engine, b"OK\r"), ["OK"]);
        engine.disable("at-commands");

        let read = b":0103006B00038E\r";
        let write = b":010600010003F5\r";
        engine.enable("modbus-ascii");
        engine.process(read, Direction::Rx);
        engine.disable("modbus-ascii");
        engine.enable("modbus-ascii");
        engine.process(read, Direction::Tx);
        let msgs = engine.process(write, Direction::Rx);
        assert_eq!(msgs[0].summary, "[ASCII] Write Single Register Response");
    }

    /// Typing sends a key at a time, and Enter sends CR alone. That is one message for
    /// the line, when Enter is pressed (gh #390).
    #[test]
    fn typing_a_line_is_one_message() {
        for (id, line) in [
            ("at-commands", "AT+CSQ\r"),
            ("nmea-0183", "$PMTK220,1000*1F\r"),
            ("modbus-ascii", ":0103006B00038E\r"),
        ] {
            let mut engine = DecoderEngine::with_defaults();
            engine.enable(id);
            for key in line.trim_end().as_bytes() {
                let early = engine.process(std::slice::from_ref(key), Direction::Tx);
                assert!(early.is_empty(), "{id}: {early:?}");
            }
            let msgs = engine.process(b"\r", Direction::Tx);
            assert_eq!(msgs.len(), 1, "{id}");
            assert_eq!(msgs[0].raw, line.trim_end());
            assert_ne!(msgs[0].color, MessageColor::Red, "{}", msgs[0].summary);
        }
    }

    /// Text typed while a decoder for binary frames is on gives no message for each
    /// key either.
    #[test]
    fn typing_text_does_not_flood_the_binary_decoders() {
        for id in ["modbus-rtu", "frame-decoder"] {
            let mut engine = DecoderEngine::with_defaults();
            engine.enable(id);
            for key in b"help me with this device please\r" {
                engine.process(std::slice::from_ref(key), Direction::Tx);
            }
            assert!(engine.messages(None, None).is_empty(), "{id}");
        }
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
        // Buffer partial data after a whole line
        engine.process(b"OK\r\n+CS", Direction::Rx);
        engine.reset_all();
        // After reset, new data should work independently
        let msgs = engine.process(b"OK\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].summary, "OK");
        // What was decoded before stays.
        assert_eq!(engine.messages(None, None).len(), 2);
    }
}

/// Engine-level property (gh #317): every built-in decoder enabled at once, plus
/// a JSON plugin, survives arbitrary bytes in arbitrary reads and directions.
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::test_rng::check;

    /// For every built-in decoder, mixing the reads of the two directions changes
    /// nothing in what either decodes to (gh #390).
    #[test]
    fn prop_directions_do_not_mix() {
        check("prop_directions_do_not_mix", 150, |rng| {
            for info in DecoderEngine::with_defaults().list() {
                let engine = || {
                    let mut engine = DecoderEngine::with_defaults();
                    engine.enable(&info.id);
                    engine
                };
                // The bytes and their place in the stream. Not the summary: whether a
                // Modbus frame is an answer depends on the other direction.
                let raws = |engine: &DecoderEngine, direction| -> Vec<String> {
                    engine
                        .messages(None, None)
                        .into_iter()
                        .filter(|m| m.direction == direction)
                        .map(|m| m.raw)
                        .collect()
                };
                let mut stream = || {
                    let len = rng.len_upto(300);
                    rng.bytes_biased(len, b"$*:,\r\n+AT\xAA\x01\x03")
                };
                let (tx, rx) = (stream(), stream());
                let mut tx_reads = rng.random_chunks(&tx).into_iter().peekable();
                let mut rx_reads = rng.random_chunks(&rx).into_iter().peekable();
                let mut mixed = engine();
                while tx_reads.peek().is_some() || rx_reads.peek().is_some() {
                    if rng.bool() {
                        if let Some(read) = tx_reads.next() {
                            mixed.process(read, Direction::Tx);
                        }
                    } else if let Some(read) = rx_reads.next() {
                        mixed.process(read, Direction::Rx);
                    }
                }
                for (direction, stream) in [(Direction::Tx, &tx), (Direction::Rx, &rx)] {
                    let mut alone = engine();
                    alone.process(stream, direction);
                    assert_eq!(
                        raws(&mixed, direction),
                        raws(&alone, direction),
                        "{} {direction:?}",
                        info.id
                    );
                }
            }
        });
    }

    #[test]
    fn prop_engine_all_decoders_never_panic() {
        let plugin = json_plugin::JSONDecoderDefinition {
            id: "p".to_string(),
            name: "P".to_string(),
            description: None,
            rules: vec![json_plugin::DecoderRule {
                id: "r".to_string(),
                label: "num".to_string(),
                pattern: Some(r"\d+".to_string()),
                hex_pattern: Some("AA ??".to_string()),
                color: "green".to_string(),
                direction: None,
            }],
        };
        check("prop_engine_all_decoders_never_panic", 150, |rng| {
            let mut engine = DecoderEngine::with_defaults();
            engine.add_json_plugins(std::slice::from_ref(&plugin));
            for info in engine.list() {
                engine.enable(&info.id);
            }
            let len = rng.len_upto(600);
            let input = rng.bytes_biased(len, b"$*:,\r\n+AT\xAA");
            for chunk in rng.chunks(&input) {
                let dir = if rng.bool() {
                    Direction::Rx
                } else {
                    Direction::Tx
                };
                engine.process(chunk, dir);
            }
            if rng.one_in(4) {
                engine.reset_all();
            }
            let _ = engine.messages(None, Some(10));
        });
    }
}
