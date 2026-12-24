//! A session's received bytes, kept in a bounded ring (gh #363).
//!
//! The buffer used to be the received data decoded to text, appended forever:
//! it grew without limit, and any byte that isn't UTF-8 was gone (it had
//! become U+FFFD) before a client could ask for it. It now holds the bytes
//! themselves, at most [`RECEIVE_BUFFER_CAP`] of them, and decodes to text only
//! where text is asked for: [`ReceiveBuffer::get`] and the pattern waits.
//!
//! Every byte has an *absolute position*: how many bytes the session received
//! before it. Neither overflow nor a clear rewinds positions, so a reader that
//! remembers where it stopped always gets the data that follows, or is told how
//! many bytes are gone.

use crate::script_server::incomplete_utf8_tail;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Bytes kept per session; the oldest are dropped first. About six minutes of
/// continuous data at 115200 baud.
pub const RECEIVE_BUFFER_CAP: usize = 4 * 1024 * 1024;

/// How often a wait looks for new data.
const WAIT_POLL: Duration = Duration::from_millis(50);

/// Accumulates RX data for pattern matching and buffer inspection.
///
/// Besides the bytes, the buffer remembers where data nobody has waited past
/// yet begins. A send moves that to the end of the buffer (what came before a
/// command is not its reply), and a match moves it to the end of the match. A
/// `wait_for` with `new_only` matches only from there, so the previous
/// command's prompt can't satisfy the wait for this one's (gh #328) — while a
/// reply that arrived before the wait was issued still counts, because it is
/// past the send. `since_send` goes by the send alone: a match uses nothing up
/// (gh #408).
pub struct ReceiveBuffer {
    ring: Mutex<Ring>,
}

struct Ring {
    data: VecDeque<u8>,
    cap: usize,
    /// Absolute position of `data[0]`.
    base: u64,
    /// Absolute position where data past the last send and match starts.
    unconsumed: u64,
    /// Absolute position where data past the last send starts; 0 before any.
    sent: u64,
    /// Bytes dropped by overflow since the last clear.
    lost: u64,
}

/// Where a wait may match from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WaitFrom {
    /// Anywhere in the buffer.
    Start,
    /// Past the session's last send and last match, and at or after an absolute
    /// position.
    Unconsumed { not_before: u64 },
    /// At or after an absolute position.
    At(u64),
}

/// How a wait ended.
#[derive(Debug)]
pub struct Waited {
    /// The text that matched, or `None` on timeout.
    pub matched: Option<String>,
    /// Absolute position the match had to start at or after. It may be older
    /// than what the ring still holds.
    pub from: u64,
    /// The whole buffer as text when the wait ended, if asked for.
    pub text: Option<String>,
}

/// Bytes returned by [`ReceiveBuffer::read`].
#[derive(Debug, PartialEq)]
pub struct Chunk {
    pub bytes: Vec<u8>,
    /// Absolute position of the first byte in `bytes`.
    pub start: u64,
    /// Absolute position of the end of the buffer: where the next byte lands.
    pub end: u64,
    /// Bytes between the requested position and `start` that are no longer
    /// held, because the ring overflowed or was cleared.
    pub lost: u64,
}

impl Chunk {
    /// Where the next read continues.
    pub fn next(&self) -> u64 {
        self.start + self.bytes.len() as u64
    }
}

enum Matcher<'a> {
    Literal(&'a str),
    Regex(regex::Regex),
}

impl Ring {
    fn end(&self) -> u64 {
        self.base + self.data.len() as u64
    }

    /// Index into `data` of an absolute position, clamped to what is held.
    fn index(&self, position: u64) -> usize {
        (position.saturating_sub(self.base)).min(self.data.len() as u64) as usize
    }

    fn drop_front(&mut self, n: usize) {
        self.data.drain(..n);
        self.base += n as u64;
    }

    fn push(&mut self, data: &[u8]) {
        let overflow = (self.data.len() + data.len()).saturating_sub(self.cap);
        let from_ring = overflow.min(self.data.len());
        self.drop_front(from_ring);
        // A read larger than the whole ring: only its end is kept.
        let skipped = overflow - from_ring;
        self.base += skipped as u64;
        self.lost += overflow as u64;
        self.data.extend(&data[skipped..]);
    }

    /// The bytes that decode to complete characters: all but the start of a
    /// character whose remaining bytes haven't arrived yet.
    fn decodable(&mut self) -> &[u8] {
        let bytes = self.data.make_contiguous();
        let keep = incomplete_utf8_tail(bytes);
        &bytes[..bytes.len() - keep]
    }

    fn text(&mut self) -> String {
        String::from_utf8_lossy(self.decodable()).into_owned()
    }

    /// A clear drops what `text` shows. The start of a character still being
    /// received stays, or its remaining bytes would decode as U+FFFD.
    fn clear(&mut self) {
        let shown = self.decodable().len();
        self.drop_front(shown);
        self.lost = 0;
    }

    /// Search the text from byte `from` of `data` on, returning the match and
    /// the index in `data` where it ends. `scanned` is how much of `data` an
    /// earlier call for the same literal has already ruled out.
    fn find(&mut self, matcher: &Matcher, from: usize, scanned: usize) -> Option<(String, usize)> {
        let bytes = self.decodable();
        // Never start in the middle of a character.
        let floor = |at: usize| {
            let at = at.min(bytes.len());
            at - incomplete_utf8_tail(&bytes[..at])
        };
        match matcher {
            Matcher::Literal(pattern) => {
                // One received byte is never more than its share of the text,
                // so a match reaches back at most the pattern's own length.
                let from = floor(from.max(scanned.saturating_sub(pattern.len())));
                let text = String::from_utf8_lossy(&bytes[from..]);
                let at = text.find(pattern)?;
                let end = from + raw_len(&bytes[from..], at + pattern.len());
                Some((pattern.to_string(), end))
            }
            Matcher::Regex(re) => {
                // The whole buffer is the haystack, so `^`, `\b` and the like
                // see the data before `from` as context.
                let text = String::from_utf8_lossy(bytes);
                let from = String::from_utf8_lossy(&bytes[..floor(from)]).len();
                let m = re.find_at(&text, from)?;
                Some((m.as_str().to_string(), raw_len(bytes, m.end())))
            }
        }
    }
}

/// How many of `bytes` the first `text_len` bytes of their lossy decoding came
/// from. An invalid sequence of one to three bytes decodes to one U+FFFD.
fn raw_len(bytes: &[u8], text_len: usize) -> usize {
    let (mut raw, mut text) = (0, 0);
    while raw < bytes.len() && text < text_len {
        let (valid, invalid) = match std::str::from_utf8(&bytes[raw..]) {
            Ok(s) => (s.len(), 0),
            Err(e) => {
                let valid = e.valid_up_to();
                let rest = bytes.len() - raw - valid;
                (valid, e.error_len().unwrap_or(rest))
            }
        };
        if text + valid >= text_len {
            return raw + (text_len - text);
        }
        raw += valid + invalid;
        text += valid + char::REPLACEMENT_CHARACTER.len_utf8();
    }
    raw
}

impl Default for ReceiveBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl ReceiveBuffer {
    pub fn new() -> Self {
        Self::with_cap(RECEIVE_BUFFER_CAP)
    }

    /// A buffer that keeps at most `cap` bytes (for tests).
    pub fn with_cap(cap: usize) -> Self {
        Self {
            ring: Mutex::new(Ring {
                data: VecDeque::new(),
                cap,
                base: 0,
                unconsumed: 0,
                sent: 0,
                lost: 0,
            }),
        }
    }

    /// Feed received data (called from the serial reader callback).
    pub fn feed(&self, data: &[u8]) {
        self.ring.lock().unwrap().push(data);
    }

    /// Get buffer contents as text, optionally clearing. Bytes that aren't
    /// UTF-8 read as U+FFFD; [`Self::read`] returns the bytes themselves.
    pub fn get(&self, clear: bool) -> String {
        self.get_with_lost(clear).0
    }

    /// [`Self::get`], plus how many bytes overflow has dropped from the front
    /// of that text.
    pub fn get_with_lost(&self, clear: bool) -> (String, u64) {
        let mut ring = self.ring.lock().unwrap();
        let contents = (ring.text(), ring.lost);
        if clear {
            ring.clear();
        }
        contents
    }

    /// Clear the buffer.
    pub fn clear(&self) {
        self.ring.lock().unwrap().clear();
    }

    /// Up to `max` bytes from absolute position `from` on, or from the oldest
    /// byte held if `from` is `None`.
    ///
    /// With `whole_chars`, a chunk cut short by `max` doesn't end inside a
    /// UTF-8 character: its first bytes are left for the next read. Data that
    /// simply ends there is returned as it is, since binary data may.
    ///
    /// A position past the end is an error rather than an empty answer: it came
    /// from another session, and waiting for it would skip real data.
    pub fn read(&self, from: Option<u64>, max: usize, whole_chars: bool) -> Result<Chunk, String> {
        let ring = self.ring.lock().unwrap();
        let end = ring.end();
        if let Some(from) = from.filter(|f| *f > end) {
            return Err(format!(
                "cursor {from} is past the end of this session's data ({end}); \
                 it belongs to another session"
            ));
        }
        let start = from.unwrap_or(0).max(ring.base);
        let at = ring.index(start);
        let len = max.min(ring.data.len() - at);
        let mut bytes: Vec<u8> = ring.data.range(at..at + len).copied().collect();
        if whole_chars && at + len < ring.data.len() {
            let split = incomplete_utf8_tail(&bytes);
            if split < bytes.len() {
                bytes.truncate(bytes.len() - split);
            }
        }
        Ok(Chunk {
            bytes,
            start,
            end,
            lost: from.map_or(ring.lost, |f| start - f),
        })
    }

    /// Mark everything received so far as not being the reply to what is
    /// about to be sent: a `new_only` or `since_send` wait after this sees only
    /// later data. Returns the absolute position where that reply will start.
    pub fn note_send(&self) -> u64 {
        let mut ring = self.ring.lock().unwrap();
        ring.unconsumed = ring.end();
        ring.sent = ring.unconsumed;
        ring.sent
    }

    /// [`Self::note_send`] for `data` that comes from a terminal. What the
    /// terminal answers by itself doesn't count: it comes after the text a
    /// client is waiting for, and would hide it.
    pub fn note_typed(&self, data: &[u8]) -> u64 {
        if is_terminal_reply(data) {
            self.ring.lock().unwrap().end()
        } else {
            self.note_send()
        }
    }

    /// Where data past the session's last send starts, or 0 if nothing was
    /// sent yet.
    pub fn last_send(&self) -> u64 {
        self.ring.lock().unwrap().sent
    }

    /// Wait for a literal pattern to appear in the buffer.
    /// Returns `Ok(buffer_snapshot)` on match or `Err(buffer_snapshot)` on timeout.
    pub fn wait_for(&self, pattern: &str, timeout: Duration) -> Result<String, String> {
        self.wait_for_new(pattern, timeout, false)
    }

    /// `wait_for`, but with `new_only` the pattern must lie wholly past the
    /// last send and the last match (gh #328). Either way the snapshot
    /// returned is the whole buffer, older data included.
    pub fn wait_for_new(
        &self,
        pattern: &str,
        timeout: Duration,
        new_only: bool,
    ) -> Result<String, String> {
        let waited = self.wait_literal(pattern, WaitFrom::new(new_only), timeout, true);
        let text = waited.text.unwrap_or_default();
        match waited.matched {
            Some(_) => Ok(text),
            None => Err(text),
        }
    }

    /// Wait for a regex pattern to match in the buffer.
    /// Returns `Ok((matched_text, buffer_snapshot))` on match or `Err(buffer_snapshot)` on timeout.
    pub fn wait_for_regex(
        &self,
        pattern: &str,
        timeout: Duration,
    ) -> Result<(String, String), String> {
        self.wait_for_regex_new(pattern, timeout, false)
    }

    /// `wait_for_regex` with `wait_for_new`'s `new_only` rule: the match must
    /// start past the last send and match. The search still sees older data as
    /// context, so `^`, `\b` and the like mean what they do over the whole
    /// buffer.
    pub fn wait_for_regex_new(
        &self,
        pattern: &str,
        timeout: Duration,
        new_only: bool,
    ) -> Result<(String, String), String> {
        let waited = self.wait_regex(pattern, WaitFrom::new(new_only), timeout, true)?;
        let text = waited.text.unwrap_or_default();
        match waited.matched {
            Some(matched) => Ok((matched, text)),
            None => Err(text),
        }
    }

    /// Wait for a literal pattern at or after `from`. `snapshot` asks for the
    /// whole buffer as text along with the outcome.
    pub fn wait_literal(
        &self,
        pattern: &str,
        from: WaitFrom,
        timeout: Duration,
        snapshot: bool,
    ) -> Waited {
        self.wait(&Matcher::Literal(pattern), from, timeout, snapshot)
    }

    /// [`Self::wait_literal`] for a regex. `Err` is an invalid pattern.
    pub fn wait_regex(
        &self,
        pattern: &str,
        from: WaitFrom,
        timeout: Duration,
        snapshot: bool,
    ) -> Result<Waited, String> {
        let re = regex::Regex::new(pattern).map_err(|e| format!("Invalid regex: {}", e))?;
        Ok(self.wait(&Matcher::Regex(re), from, timeout, snapshot))
    }

    fn wait(&self, matcher: &Matcher, from: WaitFrom, timeout: Duration, snapshot: bool) -> Waited {
        let deadline = Instant::now() + timeout;
        // End of the data already searched, so a quiet line costs nothing and
        // a literal wait doesn't rescan a full buffer on every poll.
        let mut searched: Option<u64> = None;
        loop {
            {
                let mut ring = self.ring.lock().unwrap();
                // Resolved on every poll: a send or a clear on another
                // connection moves where the wait may match.
                let from = match from {
                    WaitFrom::Start => ring.base,
                    WaitFrom::Unconsumed { not_before } => ring.unconsumed.max(not_before),
                    WaitFrom::At(position) => position,
                };
                let mut matched = None;
                if searched != Some(ring.end()) {
                    let (at, scanned) = (ring.index(from), ring.index(searched.unwrap_or(0)));
                    if let Some((text, end)) = ring.find(matcher, at, scanned) {
                        ring.unconsumed = ring.unconsumed.max(ring.base + end as u64);
                        matched = Some(text);
                    }
                    // An unfinished character was not searched, but it is
                    // shorter than the overlap `find` allows for.
                    searched = Some(ring.end());
                }
                if matched.is_some() || Instant::now() >= deadline {
                    return Waited {
                        matched,
                        from,
                        text: snapshot.then(|| ring.text()),
                    };
                }
            }
            std::thread::sleep(WAIT_POLL);
        }
    }
}

/// Whether `data` is what a terminal sends without anybody typing: its answer
/// to a device that asks for the cursor position, the terminal type, a mode or
/// a colour, or its report that the window got or lost the focus. The questions
/// themselves look much the same, but somebody has to send those.
fn is_terminal_reply(data: &[u8]) -> bool {
    match data {
        b"\x1b[I" | b"\x1b[O" | b"\x1b[0n" => true,
        [0x1b, b'[', params @ .., last] => {
            let several = params.contains(&b';');
            params.iter().all(|b| b"0123456789;?>$".contains(b))
                && match last {
                    b'R' | b'n' | b't' => several,
                    b'c' => params.starts_with(b"?") || (params.starts_with(b">") && several),
                    b'y' => params.ends_with(b"$"),
                    _ => false,
                }
        }
        // Up to its end mark and no further.
        [0x1b, b']', text @ .., 0x07] | [0x1b, b']' | b'P', text @ .., 0x1b, b'\\'] => {
            !text.is_empty() && text.iter().all(|b| *b >= b' ')
        }
        _ => false,
    }
}

impl WaitFrom {
    fn new(new_only: bool) -> Self {
        if new_only {
            Self::Unconsumed { not_before: 0 }
        } else {
            Self::Start
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_rng::check;
    use std::sync::Arc;

    const NO_WAIT: Duration = Duration::ZERO;

    #[test]
    fn every_byte_value_reads_back_unchanged() {
        let all: Vec<u8> = (0..=255).collect();
        let buf = ReceiveBuffer::new();
        for b in &all {
            buf.feed(&[*b]);
        }
        let chunk = buf.read(None, usize::MAX, true).unwrap();
        assert_eq!(chunk.bytes, all);
        assert_eq!((chunk.start, chunk.end, chunk.lost), (0, 256, 0));
    }

    #[test]
    fn a_capped_read_continues_at_next_without_gaps_or_repeats() {
        let buf = ReceiveBuffer::new();
        let data: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
        buf.feed(&data);
        let mut got = Vec::new();
        let mut at = None;
        loop {
            let chunk = buf.read(at, 64, false).unwrap();
            assert!(chunk.bytes.len() <= 64);
            if chunk.bytes.is_empty() {
                break;
            }
            got.extend_from_slice(&chunk.bytes);
            at = Some(chunk.next());
        }
        assert_eq!(got, data);
        // Reading consumes nothing: an older position still works.
        assert_eq!(buf.read(Some(990), 64, false).unwrap().bytes, data[990..]);
        // New data only, from where the reader stopped.
        buf.feed(b"new");
        assert_eq!(buf.read(at, 64, false).unwrap().bytes, b"new");
    }

    #[test]
    fn overflow_keeps_the_newest_bytes_and_counts_the_rest() {
        let buf = ReceiveBuffer::with_cap(10);
        buf.feed(b"0123456789");
        assert_eq!(buf.read(None, 99, false).unwrap().lost, 0);
        buf.feed(b"abc");
        let chunk = buf.read(Some(0), 99, false).unwrap();
        assert_eq!(chunk.bytes, b"3456789abc");
        assert_eq!((chunk.start, chunk.end, chunk.lost), (3, 13, 3));
        // A reader that had got past the lost bytes lost nothing.
        assert_eq!(buf.read(Some(5), 99, false).unwrap().lost, 0);
        assert_eq!(buf.get_with_lost(false), ("3456789abc".into(), 3));
        // One read larger than the whole ring.
        buf.feed(b"ABCDEFGHIJKLMNO");
        let chunk = buf.read(Some(13), 99, false).unwrap();
        assert_eq!(chunk.bytes, b"FGHIJKLMNO");
        assert_eq!((chunk.start, chunk.end, chunk.lost), (18, 28, 5));
    }

    #[test]
    fn memory_stays_bounded_over_a_long_capture() {
        let buf = ReceiveBuffer::with_cap(64 * 1024);
        let line = [b'x'; 997];
        for _ in 0..20_000 {
            buf.feed(&line);
        }
        let ring = buf.ring.lock().unwrap();
        assert_eq!(ring.end(), 20_000 * 997);
        assert_eq!(ring.data.len(), 64 * 1024);
        assert!(
            ring.data.capacity() <= 128 * 1024,
            "{} bytes allocated for a 64 KiB ring",
            ring.data.capacity()
        );
    }

    #[test]
    fn a_position_past_the_end_is_an_error() {
        let buf = ReceiveBuffer::new();
        buf.feed(b"abc");
        assert_eq!(buf.read(Some(3), 9, false).unwrap().bytes, b"");
        let err = buf.read(Some(4), 9, false).unwrap_err();
        assert!(err.contains("past the end"), "{err}");
    }

    #[test]
    fn a_cut_never_splits_a_character_but_the_end_of_the_data_may() {
        let buf = ReceiveBuffer::new();
        buf.feed("a°b".as_bytes()); // 61 C2 B0 62
        let chunk = buf.read(None, 2, true).unwrap();
        assert_eq!(chunk.bytes, b"a");
        let chunk = buf.read(Some(chunk.next()), 2, true).unwrap();
        assert_eq!(chunk.bytes, "°".as_bytes());
        // Too small for the character: progress beats tidiness.
        assert_eq!(buf.read(Some(1), 1, true).unwrap().bytes, [0xC2]);
        // Not asked for, or nothing after it to wait for: exact bytes.
        assert_eq!(buf.read(None, 2, false).unwrap().bytes, [b'a', 0xC2]);
        buf.feed(&[0xE2]);
        assert_eq!(buf.read(Some(3), 9, true).unwrap().bytes, [b'b', 0xE2]);
    }

    #[test]
    fn a_character_split_by_a_clear_is_still_whole() {
        let buf = ReceiveBuffer::new();
        buf.feed(b"21 \xC2");
        assert_eq!(buf.get(true), "21 ");
        buf.feed(b"\xB0C");
        assert_eq!(buf.get(false), "°C");
    }

    #[test]
    fn a_match_can_span_chunks_and_follow_binary() {
        let buf = Arc::new(ReceiveBuffer::new());
        let writer = buf.clone();
        let feeder = std::thread::spawn(move || {
            for chunk in [
                &b"\xFF\x80\xC3"[..],
                b"temp 21 \xC2",
                b"\xB0",
                b"C do",
                b"ne",
            ] {
                std::thread::sleep(Duration::from_millis(70));
                writer.feed(chunk);
            }
        });
        let waited = buf.wait_literal("21 °C done", WaitFrom::Start, Duration::from_secs(5), false);
        feeder.join().unwrap();
        assert_eq!(waited.matched.as_deref(), Some("21 °C done"));
        // The match ended at the right *byte*, although the three bytes before
        // it decode to nine: what follows is unconsumed, and it isn't.
        buf.feed(b"|21 done");
        let again = buf.wait_literal("21", WaitFrom::new(true), NO_WAIT, false);
        assert_eq!(again.from, 3 + "temp 21 °C done".len() as u64);
        assert!(again.matched.is_some());
    }

    #[test]
    fn a_wait_survives_the_ring_overflowing_under_it() {
        let buf = Arc::new(ReceiveBuffer::with_cap(32));
        buf.feed(b"login: ");
        let writer = buf.clone();
        let feeder = std::thread::spawn(move || {
            for _ in 0..20 {
                writer.feed(b"noise noise noise ");
                std::thread::sleep(Duration::from_millis(10));
            }
            writer.feed(b"READY");
        });
        let waited = buf.wait_literal("READY", WaitFrom::At(7), Duration::from_secs(5), false);
        feeder.join().unwrap();
        assert!(waited.matched.is_some());
        // The window opened at byte 7, long gone: a read from it says so.
        let chunk = buf.read(Some(waited.from), 99, false).unwrap();
        assert!(chunk.lost > 0);
        assert!(chunk.bytes.ends_with(b"READY"));
    }

    #[test]
    fn typing_is_a_send_and_an_automatic_answer_is_not() {
        for reply in [
            "\x1b[24;80R",
            "\x1b[?1;2c",
            "\x1b[?6c",
            "\x1b[>0;276;0c",
            "\x1b[0n",
            "\x1b[?997;1n",
            "\x1b[?2004;1$y",
            "\x1b[8;24;80t",
            "\x1b[I",
            "\x1b]11;rgb:0000/0000/0000\x1b\\",
            "\x1b]11;rgb:0000/0000/0000\x07",
            "\x1bP1$r0m\x1b\\",
        ] {
            assert!(is_terminal_reply(reply.as_bytes()), "{reply:?}");
        }
        for typed in [
            "",
            "a",
            "AT\r",
            "\x1b",
            "\x1b[",
            "\x1b[A",
            "\x1b[R",
            "\x1b[1;5C",
            "\x1b[3~",
            "\x1bP",
            "\x1b]",
            "\x1b[200~24R\x1b[201~",
            // What a terminal is asked, not what it answers.
            "\x1b[5n",
            "\x1b[6n",
            "\x1b[?6n",
            "\x1b[c",
            "\x1b[0c",
            "\x1b[>0c",
            "\x1b[18t",
            // Not one whole string: never ended, or with more after it.
            "\x1bPhello\r",
            "\x1b]0;x",
            "\x1b]11;x\x07AT\r",
            "\x1b]11;x\x07AT\x1b]11;x\x07",
        ] {
            assert!(!is_terminal_reply(typed.as_bytes()), "{typed:?}");
        }
    }

    #[test]
    fn a_wait_from_a_position_ignores_what_came_before_it() {
        let buf = ReceiveBuffer::new();
        buf.feed(b"OK OK ");
        let at = |p| buf.wait_literal("OK", WaitFrom::At(p), NO_WAIT, false);
        assert!(at(3).matched.is_some());
        assert!(at(4).matched.is_none());
        let re = |p| {
            buf.wait_regex(r"^OK|\bOK", WaitFrom::At(p), NO_WAIT, false)
                .unwrap()
        };
        assert!(re(3).matched.is_some());
        assert!(re(4).matched.is_none());
    }

    /// Against an unbounded copy of everything fed: reads return exactly that
    /// data (or say what is gone), text is its lossy decoding, and a literal
    /// wait finds what a search of that text finds, ending at the same place.
    #[test]
    fn prop_ring_matches_an_unbounded_model() {
        check("prop_ring_matches_an_unbounded_model", 300, |rng| {
            let cap = rng.range(4, 60);
            let buf = ReceiveBuffer::with_cap(cap);
            let mut all: Vec<u8> = Vec::new();
            for _ in 0..rng.range(1, 25) {
                let data = if rng.bool() {
                    let word = *rng.pick(&["OK", "°C", "€", "uart:~$ ", "🙂"]);
                    let bytes = word.as_bytes();
                    let cut = rng.below(bytes.len());
                    buf.feed(&bytes[..cut]);
                    all.extend_from_slice(&bytes[..cut]);
                    bytes[cut..].to_vec()
                } else {
                    let len = rng.len_upto(70);
                    rng.bytes(len)
                };
                buf.feed(&data);
                all.extend_from_slice(&data);
                let base = all.len().saturating_sub(cap);

                let from = rng.below(all.len() + 1);
                let max = rng.range(0, 80);
                let chunk = buf.read(Some(from as u64), max, false).unwrap();
                let start = from.max(base);
                assert_eq!(chunk.bytes, all[start..(start + max).min(all.len())]);
                assert_eq!(chunk.start as usize, start);
                assert_eq!(chunk.lost as usize, start - from);
                assert_eq!(chunk.end as usize, all.len());

                let held = &all[base..];
                let held = &held[..held.len() - incomplete_utf8_tail(held)];
                let text = String::from_utf8_lossy(held);
                assert_eq!(buf.get(false), text);

                let pattern = *rng.pick(&["OK", "°C", "€", "\u{FFFD}", "$ ", "🙂"]);
                let found = buf.wait_literal(pattern, WaitFrom::Start, NO_WAIT, false);
                let expected = text.find(pattern);
                assert_eq!(found.matched.is_some(), expected.is_some(), "{pattern:?}");
                if let Some(at) = expected {
                    let end = raw_len(held, at + pattern.len());
                    assert_eq!(
                        String::from_utf8_lossy(&held[..end]),
                        text[..at + pattern.len()]
                    );
                }
            }
        });
    }
}
