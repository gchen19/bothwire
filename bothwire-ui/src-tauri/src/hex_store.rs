use serde::Serialize;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// A single hex dump line (up to 16 bytes)
#[derive(Debug, Clone, Serialize)]
pub struct HexEntry {
    pub direction: String, // "TX" or "RX"
    pub offset: usize,     // byte offset for this direction
    pub bytes: Vec<u8>,    // up to 16 bytes
    pub timestamp: f64,    // Unix timestamp (seconds)
}

/// Observer callback invoked whenever new HexEntry lines are emitted
/// by append_rx/append_tx/flush_pending. The closure receives a slice
/// of only the newly-added entries (not the whole history).
pub type LinesFlushedObserver = Box<dyn Fn(&[HexEntry]) + Send + Sync>;

impl HexEntry {
    /// Format as hex string, e.g. "41 54 0D 0A"
    /// Pads to 16 columns for alignment.
    pub fn hex_string(&self) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(17);
        for i in 0..16 {
            if i < self.bytes.len() {
                parts.push(format!("{:02X}", self.bytes[i]));
            } else {
                parts.push("  ".to_string());
            }
            if i == 7 {
                parts.push(String::new()); // extra space between byte 7 and 8
            }
        }
        parts.join(" ")
    }

    /// Format as ASCII string. Non-printable bytes shown as '.'.
    pub fn ascii_string(&self) -> String {
        let ascii: String = self
            .bytes
            .iter()
            .map(|&b| {
                if (0x20..=0x7E).contains(&b) {
                    b as char
                } else {
                    '.'
                }
            })
            .collect();
        // Pad to 16 chars for alignment
        let padding = " ".repeat(16usize.saturating_sub(self.bytes.len()));
        format!("|{}{}|", ascii, padding)
    }
}

/// Hex data store that accumulates serial bytes and produces 16-byte hex lines
pub struct HexStore {
    entries: Vec<HexEntry>,
    rx_offset: usize,
    tx_offset: usize,
    rx_pending: Vec<u8>,
    tx_pending: Vec<u8>,
    rx_bytes: u64,
    tx_bytes: u64,
    max_entries: usize,
    /// Total number of entries ever evicted from the front of `entries` by the
    /// ring buffer. Together with `entries.len()` this defines a monotonic
    /// absolute index space so incremental pollers keep advancing correctly even
    /// after eviction. Without it, array-index polling froze once the 50k cap
    /// was hit and front entries started dropping (the `since_index` could never
    /// exceed `entries.len()` again).
    dropped: usize,
    /// Physical index into `entries` of the logical front. Eviction advances
    /// this in O(1) instead of shifting the whole Vec on every append once the
    /// cap is hit (the old `drain(..excess)` was O(n) per append at cap — the
    /// dominant cost in the RX-stress profile, gh #32). The dead prefix
    /// `entries[..start]` is reclaimed in bulk by `evict_if_needed` only once it
    /// exceeds `max_entries`, so the O(n) shift amortizes to O(1) per append.
    start: usize,
    /// Rows produced before the last clear. `total_seen` restarts at a clear,
    /// so a client that only holds an index can't tell one happened; see
    /// [`HexStore::next_row`].
    rows_before_clear: u64,
    /// Observers called with newly-emitted HexEntry lines. Multi-subscriber
    /// dictionary (keyed by UUID) mirrors Swift's `linesFlushedObservers`.
    pub lines_flushed_observers: HashMap<Uuid, LinesFlushedObserver>,
}

impl Default for HexStore {
    fn default() -> Self {
        Self::new()
    }
}

impl HexStore {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            rx_offset: 0,
            tx_offset: 0,
            rx_pending: Vec::new(),
            tx_pending: Vec::new(),
            rx_bytes: 0,
            tx_bytes: 0,
            max_entries: 50_000,
            dropped: 0,
            start: 0,
            rows_before_clear: 0,
            lines_flushed_observers: HashMap::new(),
        }
    }

    /// Create with a custom max_entries cap (for testing).
    pub fn with_max_entries(max_entries: usize) -> Self {
        Self {
            max_entries,
            ..Self::new()
        }
    }

    /// Notify all registered observers with the given newly-added entries.
    fn notify_lines_flushed(&self, new_entries: &[HexEntry]) {
        if new_entries.is_empty() || self.lines_flushed_observers.is_empty() {
            return;
        }
        for cb in self.lines_flushed_observers.values() {
            cb(new_entries);
        }
    }

    fn now_timestamp() -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64()
    }

    /// Append received (RX) data, splitting into 16-byte lines.
    pub fn append_rx(&mut self, data: &[u8]) {
        self.rx_bytes += data.len() as u64;
        self.rx_pending.extend_from_slice(data);
        let new_entries = self.drain_pending_rx();
        self.notify_lines_flushed(&new_entries);
    }

    /// Append transmitted (TX) data, splitting into 16-byte lines.
    pub fn append_tx(&mut self, data: &[u8]) {
        self.tx_bytes += data.len() as u64;
        self.tx_pending.extend_from_slice(data);
        let new_entries = self.drain_pending_tx();
        self.notify_lines_flushed(&new_entries);
    }

    /// Flush any partial pending data as short hex lines.
    pub fn flush_pending(&mut self) {
        let ts = Self::now_timestamp();
        let mut new_entries: Vec<HexEntry> = Vec::new();
        if !self.rx_pending.is_empty() {
            // `mem::take` rather than `drain(..).collect()`: both leave the
            // buffer empty, but take hands over the existing allocation
            // instead of copying it out byte for byte (clippy::drain_collect).
            let bytes: Vec<u8> = std::mem::take(&mut self.rx_pending);
            let entry = HexEntry {
                direction: "RX".to_string(),
                offset: self.rx_offset,
                bytes: bytes.clone(),
                timestamp: ts,
            };
            self.rx_offset += bytes.len();
            self.entries.push(entry.clone());
            new_entries.push(entry);
        }
        if !self.tx_pending.is_empty() {
            // `mem::take` rather than `drain(..).collect()`: both leave the
            // buffer empty, but take hands over the existing allocation
            // instead of copying it out byte for byte (clippy::drain_collect).
            let bytes: Vec<u8> = std::mem::take(&mut self.tx_pending);
            let entry = HexEntry {
                direction: "TX".to_string(),
                offset: self.tx_offset,
                bytes: bytes.clone(),
                timestamp: ts,
            };
            self.tx_offset += bytes.len();
            self.entries.push(entry.clone());
            new_entries.push(entry);
        }
        self.evict_if_needed();
        self.notify_lines_flushed(&new_entries);
    }

    fn drain_pending_rx(&mut self) -> Vec<HexEntry> {
        let ts = Self::now_timestamp();
        let mut new_entries: Vec<HexEntry> = Vec::new();
        while self.rx_pending.len() >= 16 {
            let bytes: Vec<u8> = self.rx_pending.drain(..16).collect();
            let entry = HexEntry {
                direction: "RX".to_string(),
                offset: self.rx_offset,
                bytes,
                timestamp: ts,
            };
            self.entries.push(entry.clone());
            new_entries.push(entry);
            self.rx_offset += 16;
        }
        self.evict_if_needed();
        new_entries
    }

    fn drain_pending_tx(&mut self) -> Vec<HexEntry> {
        let ts = Self::now_timestamp();
        let mut new_entries: Vec<HexEntry> = Vec::new();
        while self.tx_pending.len() >= 16 {
            let bytes: Vec<u8> = self.tx_pending.drain(..16).collect();
            let entry = HexEntry {
                direction: "TX".to_string(),
                offset: self.tx_offset,
                bytes,
                timestamp: ts,
            };
            self.entries.push(entry.clone());
            new_entries.push(entry);
            self.tx_offset += 16;
        }
        self.evict_if_needed();
        new_entries
    }

    fn evict_if_needed(&mut self) {
        // Logical length excludes the dead prefix `entries[..start]`.
        let logical = self.entries.len() - self.start;
        if logical > self.max_entries {
            // O(1): just advance the logical front. The evicted entries are
            // still physically present in `entries[..start]` but no longer
            // visible; they're reclaimed in the bulk drain below.
            let excess = logical - self.max_entries;
            self.start += excess;
            self.dropped += excess;
        }
        // Reclaim the dead prefix in one shot once it grows past the cap, so the
        // O(n) Vec shift runs at most once per `max_entries` evictions rather
        // than on every append. This bounds physical memory to <= 2*max_entries
        // while keeping per-append eviction amortized O(1).
        if self.start > self.max_entries {
            self.entries.drain(..self.start);
            self.start = 0;
        }
    }

    /// Return all (logically live) entries.
    pub fn entries(&self) -> &[HexEntry] {
        &self.entries[self.start..]
    }

    /// Return entries added since a given absolute index (for incremental
    /// polling). `index` is a monotonic position in the index space described by
    /// [`HexStore::total_seen`] — i.e. it counts entries ever produced, not the
    /// current array offset. This stays correct across ring-buffer eviction: a
    /// poller that passes back the previous `total_seen` always receives exactly
    /// the new entries (any entries evicted in between are simply skipped, per
    /// the documented ring-buffer drop policy — never re-sent or reordered).
    pub fn entries_since(&self, index: usize) -> &[HexEntry] {
        // `index` is absolute (counts entries ever produced); `dropped` is the
        // absolute index of the logical front. Translate to a physical offset
        // past the dead prefix, clamped to the live range.
        let logical = index.saturating_sub(self.dropped);
        let phys = self.start.saturating_add(logical).min(self.entries.len());
        &self.entries[phys..]
    }

    /// Total number of entries currently stored (after eviction).
    pub fn entry_count(&self) -> usize {
        self.entries.len() - self.start
    }

    /// Monotonic count of all entries ever produced (including evicted ones).
    /// Use this as the `since_index` for the next incremental poll.
    pub fn total_seen(&self) -> usize {
        self.dropped + (self.entries.len() - self.start)
    }

    /// Index of the next row over the store's whole life. Unlike
    /// [`Self::total_seen`] it never goes back, so an index kept across a clear
    /// still means the same row (gh #363).
    pub fn next_row(&self) -> u64 {
        self.rows_before_clear + self.total_seen() as u64
    }

    /// Clear all entries and reset offsets/counters.
    pub fn clear(&mut self) {
        self.rows_before_clear = self.next_row();
        self.entries.clear();
        self.rx_offset = 0;
        self.tx_offset = 0;
        self.rx_pending.clear();
        self.tx_pending.clear();
        self.rx_bytes = 0;
        self.tx_bytes = 0;
        self.dropped = 0;
        self.start = 0;
    }

    pub fn rx_bytes(&self) -> u64 {
        self.rx_bytes
    }

    pub fn tx_bytes(&self) -> u64 {
        self.tx_bytes
    }
}

/// JSON-serializable response for the hex_dump Tauri command
#[derive(Debug, Clone, Serialize)]
pub struct HexDumpResponse {
    pub entries: Vec<HexEntryJson>,
    pub total_entries: usize,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// JSON-serializable hex entry with pre-formatted strings
#[derive(Debug, Clone, Serialize)]
pub struct HexEntryJson {
    pub direction: String,
    pub offset: usize,
    pub hex: String,
    pub ascii: String,
    pub timestamp: f64,
}

impl From<&HexEntry> for HexEntryJson {
    fn from(entry: &HexEntry) -> Self {
        Self {
            direction: entry.direction.clone(),
            offset: entry.offset,
            hex: entry.hex_string(),
            ascii: entry.ascii_string(),
            timestamp: entry.timestamp,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_append_rx_single_line() {
        let mut store = HexStore::new();
        store.append_rx(&[0x41, 0x54, 0x0D, 0x0A]); // "AT\r\n" — less than 16 bytes
                                                    // Should be in pending, not yet an entry
        assert_eq!(store.entries().len(), 0);
        // Flush to create the entry
        store.flush_pending();
        assert_eq!(store.entries().len(), 1);
        let entry = &store.entries()[0];
        assert_eq!(entry.direction, "RX");
        assert_eq!(entry.bytes, vec![0x41, 0x54, 0x0D, 0x0A]);
        assert_eq!(entry.offset, 0);
    }

    #[test]
    fn test_append_rx_multi_line() {
        let mut store = HexStore::new();
        // 32 bytes → should produce 2 entries of 16 each
        let data: Vec<u8> = (0..32).collect();
        store.append_rx(&data);
        assert_eq!(store.entries().len(), 2);
        assert_eq!(store.entries()[0].bytes.len(), 16);
        assert_eq!(store.entries()[0].offset, 0);
        assert_eq!(store.entries()[1].bytes.len(), 16);
        assert_eq!(store.entries()[1].offset, 16);
    }

    #[test]
    fn test_append_tx_tracking() {
        let mut store = HexStore::new();
        let data: Vec<u8> = (0..20).collect();
        store.append_tx(&data);
        // 16 bytes drained → 1 entry, 4 bytes pending
        assert_eq!(store.entries().len(), 1);
        assert_eq!(store.entries()[0].direction, "TX");
        assert_eq!(store.entries()[0].offset, 0);
        assert_eq!(store.tx_bytes(), 20);

        // Flush the remaining 4 bytes
        store.flush_pending();
        assert_eq!(store.entries().len(), 2);
        assert_eq!(store.entries()[1].offset, 16);
        assert_eq!(store.entries()[1].bytes.len(), 4);
    }

    #[test]
    fn test_format_hex_line() {
        let entry = HexEntry {
            direction: "RX".to_string(),
            offset: 0,
            bytes: vec![0x41, 0x54, 0x0D, 0x0A],
            timestamp: 0.0,
        };
        let hex = entry.hex_string();
        assert!(hex.starts_with("41 54 0D 0A"));
        // Should have padding to 16 columns
        assert!(hex.contains("  ")); // empty column padding

        let ascii = entry.ascii_string();
        assert_eq!(ascii, "|AT..            |");
    }

    #[test]
    fn test_clear_resets() {
        let mut store = HexStore::new();
        store.append_rx(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
        store.append_tx(&[0x41, 0x42]);
        assert_eq!(store.entries().len(), 1);
        assert!(store.rx_bytes() > 0);
        assert!(store.tx_bytes() > 0);

        store.clear();
        assert_eq!(store.entries().len(), 0);
        assert_eq!(store.rx_bytes(), 0);
        assert_eq!(store.tx_bytes(), 0);
    }

    #[test]
    fn test_ring_buffer_eviction() {
        let mut store = HexStore::with_max_entries(5);
        // Add 10 full lines (16 bytes each)
        for i in 0..10u8 {
            let data: Vec<u8> = vec![i; 16];
            store.append_rx(&data);
        }
        // Should cap at 5 entries
        assert_eq!(store.entries().len(), 5);
        // The first entry should be the 6th one added (indices 5-9 remain)
        assert_eq!(store.entries()[0].bytes[0], 5);
    }

    #[test]
    fn test_non_printable_ascii() {
        let entry = HexEntry {
            direction: "RX".to_string(),
            offset: 0,
            bytes: vec![0x00, 0x01, 0x1F, 0x20, 0x41, 0x7E, 0x7F, 0xFF],
            timestamp: 0.0,
        };
        let ascii = entry.ascii_string();
        // 0x00, 0x01, 0x1F → '.', 0x20 → ' ', 0x41 → 'A', 0x7E → '~', 0x7F → '.', 0xFF → '.'
        assert_eq!(ascii, "|... A~..        |");
    }

    #[test]
    fn test_entries_since() {
        let mut store = HexStore::new();
        for i in 0..3u8 {
            store.append_rx(&[i; 16]);
        }
        assert_eq!(store.entries().len(), 3);
        assert_eq!(store.entries_since(0).len(), 3);
        assert_eq!(store.entries_since(2).len(), 1);
        assert_eq!(store.entries_since(3).len(), 0);
        assert_eq!(store.entries_since(100).len(), 0);
    }

    #[test]
    fn test_total_seen_is_monotonic_across_eviction() {
        let mut store = HexStore::with_max_entries(5);
        for i in 0..5u8 {
            store.append_rx(&[i; 16]);
        }
        assert_eq!(store.entry_count(), 5);
        assert_eq!(store.total_seen(), 5);

        // Push 5 more — front 5 get evicted, but total_seen keeps climbing.
        for i in 5..10u8 {
            store.append_rx(&[i; 16]);
        }
        assert_eq!(store.entry_count(), 5);
        assert_eq!(store.total_seen(), 10);
    }

    #[test]
    fn test_incremental_polling_survives_eviction() {
        // Reproduces the high-baud "hex view freeze" bug: after the ring buffer
        // caps, an array-index poller could never advance again. With monotonic
        // indices, each poll returns exactly the new entries.
        let mut store = HexStore::with_max_entries(5);
        let mut since = 0usize;
        let mut received = 0usize;

        for round in 0..20u8 {
            store.append_rx(&[round; 16]);
            let new = store.entries_since(since);
            received += new.len();
            since = store.total_seen();
        }

        // 20 entries produced; with a cap of 5 we must have observed every entry
        // as it streamed by (one per round), never freezing.
        assert_eq!(received, 20);
        assert_eq!(store.total_seen(), 20);
        // A fully caught-up poll yields nothing.
        assert_eq!(store.entries_since(since).len(), 0);
    }

    #[test]
    fn test_entries_since_behind_frontier_skips_evicted() {
        let mut store = HexStore::with_max_entries(3);
        for i in 0..6u8 {
            store.append_rx(&[i; 16]); // entries 3,4,5 remain; 0,1,2 evicted
        }
        // A poller stuck at index 1 (behind the eviction frontier of 3) gets the
        // current window only — no panic, no duplicates of what it already had.
        let got = store.entries_since(1);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].bytes[0], 3);
    }

    #[test]
    fn test_byte_counters() {
        let mut store = HexStore::new();
        store.append_rx(&[1, 2, 3]);
        store.append_tx(&[4, 5]);
        assert_eq!(store.rx_bytes(), 3);
        assert_eq!(store.tx_bytes(), 2);
        store.append_rx(&[6, 7, 8, 9]);
        assert_eq!(store.rx_bytes(), 7);
    }

    #[test]
    fn test_hex_entry_json_conversion() {
        let entry = HexEntry {
            direction: "TX".to_string(),
            offset: 0,
            bytes: vec![0x48, 0x65, 0x6C, 0x6C, 0x6F],
            timestamp: 1234567890.0,
        };
        let json: HexEntryJson = (&entry).into();
        assert_eq!(json.direction, "TX");
        assert_eq!(json.offset, 0);
        assert!(json.hex.starts_with("48 65 6C 6C 6F"));
        assert!(json.ascii.starts_with("|Hello"));
        assert_eq!(json.timestamp, 1234567890.0);
    }
}

/// Property tests (gh #317): a model-based check of the hex store under random
/// appends, flushes, polls and clears.
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::test_rng::{check, hex};
    use std::sync::{Arc, Mutex};

    type Line = (String, usize, Vec<u8>);

    fn line(e: &HexEntry) -> Line {
        (e.direction.clone(), e.offset, e.bytes.clone())
    }

    fn observed(store: &mut HexStore) -> Arc<Mutex<Vec<Line>>> {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        store.lines_flushed_observers.insert(
            Uuid::new_v4(),
            Box::new(move |new: &[HexEntry]| sink.lock().unwrap().extend(new.iter().map(line))),
        );
        seen
    }

    /// Every line ever emitted (via the observer) must tile each direction's
    /// byte stream exactly, in order, with contiguous offsets; full lines are
    /// 16 bytes and only a flush emits a short one; the store keeps exactly
    /// the newest `max_entries` of them; `entries_since` hands a poller exactly
    /// what is new; and the byte counters match.
    #[test]
    fn prop_hex_store_model() {
        check("prop_hex_store_model", 200, |rng| {
            let max = if rng.one_in(4) {
                50_000
            } else {
                rng.range(1, 40)
            };
            let mut store = HexStore::with_max_entries(max);
            let seen = observed(&mut store);
            let mut sent: [Vec<u8>; 2] = [Vec::new(), Vec::new()]; // RX, TX since last clear
            let mut flushed_upto = [0usize; 2]; // bytes covered by a flush
            let mut base = 0usize; // index in `seen` where the current clear-epoch starts
            let mut poll_from = 0usize;

            for _ in 0..rng.range(1, 40) {
                match rng.below(10) {
                    0 => {
                        store.flush_pending();
                        flushed_upto = [sent[0].len(), sent[1].len()];
                    }
                    1 if rng.one_in(3) => {
                        store.clear();
                        sent = [Vec::new(), Vec::new()];
                        flushed_upto = [0, 0];
                        base = seen.lock().unwrap().len();
                        poll_from = 0;
                    }
                    2 => {
                        // An incremental poller sees exactly the lines it has not
                        // seen yet that are still retained.
                        let all = seen.lock().unwrap();
                        let epoch = &all[base..];
                        let live_from = epoch.len().saturating_sub(max);
                        let want = &epoch[poll_from.max(live_from)..];
                        let got: Vec<Line> =
                            store.entries_since(poll_from).iter().map(line).collect();
                        assert_eq!(got, want, "poll from {poll_from}");
                        poll_from = store.total_seen();
                    }
                    _ => {
                        let len = rng.len_upto(70);
                        let data = rng.bytes(len);
                        if rng.bool() {
                            store.append_rx(&data);
                            sent[0].extend_from_slice(&data);
                        } else {
                            store.append_tx(&data);
                            sent[1].extend_from_slice(&data);
                        }
                    }
                }
            }

            let all = seen.lock().unwrap().clone();
            let epoch = &all[base..];
            for (d, name) in [(0usize, "RX"), (1, "TX")] {
                let lines: Vec<&Line> = epoch.iter().filter(|l| l.0 == name).collect();
                let mut offset = 0;
                for l in &lines {
                    assert_eq!(l.1, offset, "{name} offsets must be contiguous");
                    assert!(!l.2.is_empty() && l.2.len() <= 16);
                    if l.2.len() < 16 {
                        assert!(
                            offset + l.2.len() <= flushed_upto[d],
                            "short line without a flush"
                        );
                    }
                    offset += l.2.len();
                }
                let tiled: Vec<u8> = lines.iter().flat_map(|l| l.2.clone()).collect();
                assert!(
                    sent[d].starts_with(&tiled),
                    "{name} lines are not a prefix of the stream\n  sent: {}\n  lines: {}",
                    hex(&sent[d]),
                    hex(&tiled)
                );
                assert!(
                    sent[d].len() - tiled.len() < 16,
                    "{name}: a full line was held back"
                );
            }
            assert_eq!(store.rx_bytes(), sent[0].len() as u64);
            assert_eq!(store.tx_bytes(), sent[1].len() as u64);
            assert_eq!(store.total_seen(), epoch.len());
            assert_eq!(store.entry_count(), epoch.len().min(max));
            let live: Vec<Line> = store.entries().iter().map(line).collect();
            assert_eq!(live, &epoch[epoch.len() - epoch.len().min(max)..]);
            for e in store.entries() {
                let json = HexEntryJson::from(e);
                assert_eq!(json.hex.len(), 48, "{:?}", json.hex);
                assert_eq!(json.ascii.chars().count(), 18, "{:?}", json.ascii);
            }
        });
    }

    /// Without flushes, each direction's lines depend only on its bytes, not
    /// on how the appends split them. (How RX and TX lines interleave in
    /// `entries()` does depend on the reads, by design: it is arrival order.)
    #[test]
    fn prop_hex_store_chunking_invariance() {
        check("prop_hex_store_chunking_invariance", 200, |rng| {
            let len = rng.len_upto(400);
            let data = rng.bytes(len);
            let lines = |reads: &[&[u8]]| {
                let mut s = HexStore::new();
                for r in reads {
                    s.append_rx(r);
                    s.append_tx(r);
                }
                s.flush_pending();
                let mut lines: Vec<Line> = s.entries().iter().map(line).collect();
                lines.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
                lines
            };
            let reads = rng.chunks(&data);
            assert_eq!(lines(&[&data]), lines(&reads), "data: {}", hex(&data));
        });
    }
}
