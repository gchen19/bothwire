//! RX event coalescing.
//!
//! At high baud rates the serial read thread delivers many small chunks per
//! second. Emitting one Tauri `serial-rx` event per chunk floods the
//! backend→frontend IPC channel (each event is a JSON-serialized payload that
//! crosses the webview boundary), which is the dominant display-latency cost
//! for the terminal view.
//!
//! `RxCoalescer` mirrors the Swift `HexDataStore` flush/coalesce strategy:
//! incoming text is appended to an in-memory buffer and flushed to the frontend
//! on a fixed cadence (~60 FPS by default) regardless of how many chunks
//! arrived in between. Ordering is preserved and no data is dropped — chunks are
//! concatenated in arrival order and emitted as one batched event per tick.
//!
//! The coalescer is deliberately generic over the emit closure so it can be
//! unit-tested without a Tauri `AppHandle` (see the stress tests below).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Default flush cadence — ~60 FPS. Terminal display lag of up to one frame is
/// imperceptible, while event count is bounded to the flush rate.
pub const DEFAULT_FLUSH_INTERVAL: Duration = Duration::from_millis(16);

/// Default back-pressure cap on the un-flushed terminal buffer (4 MiB).
///
/// Normally the buffer holds only ~one flush-interval of data (a few KiB even at
/// multi-Mbps baud). It can only grow if the emit path — JSON-serializing the
/// batch and pushing it across the webview IPC boundary into xterm.js — falls
/// behind the inbound rate (a frontend stall, or a truly extreme bus). Without a
/// cap the buffer would grow without bound, taking memory and display latency
/// with it. At 4 MiB this only trips after the emit path stalls for seconds, so
/// it never affects normal operation.
pub const DEFAULT_MAX_PENDING_BYTES: usize = 4 * 1024 * 1024;

/// A cheap, cloneable handle for appending RX text into a coalescer's buffer
/// from the serial read thread.
#[derive(Clone)]
pub struct RxPusher {
    pending: Arc<Mutex<String>>,
    max_pending: usize,
    dropped: Arc<AtomicU64>,
}

impl RxPusher {
    /// Append text to the pending buffer. Cheap in the common case: a single
    /// lock + `push_str`.
    ///
    /// Back-pressure: if appending would push the un-flushed buffer past
    /// `max_pending`, the OLDEST bytes are dropped to bring it back under the
    /// cap (advancing to a UTF-8 char boundary so the buffer stays valid). This
    /// keeps display latency and memory bounded under sustained overload while
    /// preserving the most recent output — what a live terminal user actually
    /// watches. Dropping here is DISPLAY-ONLY: the logger, hex store, decoder
    /// engine, and script buffer all consume the raw bytes upstream of the
    /// coalescer (see `setup_session_reader`), so recording is never affected.
    pub fn push(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        let mut guard = self.pending.lock().unwrap();
        guard.push_str(text);
        if guard.len() > self.max_pending {
            let mut cut = guard.len() - self.max_pending;
            // Don't slice through a multi-byte char — advance to a boundary.
            while cut < guard.len() && !guard.is_char_boundary(cut) {
                cut += 1;
            }
            guard.drain(..cut);
            self.dropped.fetch_add(cut as u64, Ordering::Relaxed);
        }
    }
}

/// Coalesces high-frequency RX text into batched flushes on a timer thread.
pub struct RxCoalescer {
    pending: Arc<Mutex<String>>,
    running: Arc<AtomicBool>,
    flushes: Arc<AtomicU64>,
    dropped: Arc<AtomicU64>,
    max_pending: usize,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl RxCoalescer {
    /// Start a coalescer with the given flush interval and the default
    /// back-pressure cap ([`DEFAULT_MAX_PENDING_BYTES`]). `emit` is invoked with
    /// the accumulated batch on each non-empty flush (and once more on stop, to
    /// drain any trailing bytes).
    pub fn start<F>(interval: Duration, emit: F) -> Self
    where
        F: Fn(String) + Send + 'static,
    {
        Self::start_with_cap(interval, DEFAULT_MAX_PENDING_BYTES, emit)
    }

    /// Like [`start`](Self::start) but with an explicit back-pressure cap on the
    /// un-flushed buffer. See [`RxPusher::push`] for the drop semantics.
    pub fn start_with_cap<F>(interval: Duration, max_pending: usize, emit: F) -> Self
    where
        F: Fn(String) + Send + 'static,
    {
        let pending = Arc::new(Mutex::new(String::new()));
        let running = Arc::new(AtomicBool::new(true));
        let flushes = Arc::new(AtomicU64::new(0));

        let pending_t = pending.clone();
        let running_t = running.clone();
        let flushes_t = flushes.clone();

        let handle = std::thread::spawn(move || {
            while running_t.load(Ordering::Relaxed) {
                std::thread::sleep(interval);
                Self::flush_once(&pending_t, &flushes_t, &emit);
            }
            // Final flush so trailing bytes received just before stop are not lost.
            Self::flush_once(&pending_t, &flushes_t, &emit);
        });

        Self {
            pending,
            running,
            flushes,
            dropped: Arc::new(AtomicU64::new(0)),
            max_pending,
            handle: Mutex::new(Some(handle)),
        }
    }

    fn flush_once<F>(pending: &Arc<Mutex<String>>, flushes: &Arc<AtomicU64>, emit: &F)
    where
        F: Fn(String),
    {
        let batch = {
            let mut guard = pending.lock().unwrap();
            if guard.is_empty() {
                return;
            }
            std::mem::take(&mut *guard)
        };
        flushes.fetch_add(1, Ordering::Relaxed);
        emit(batch);
    }

    /// Get a cloneable pusher for the serial read thread.
    pub fn pusher(&self) -> RxPusher {
        RxPusher {
            pending: self.pending.clone(),
            max_pending: self.max_pending,
            dropped: self.dropped.clone(),
        }
    }

    /// Number of flushes (emitted events) performed so far. Used by tests and
    /// for measuring the coalescing ratio.
    pub fn flush_count(&self) -> u64 {
        self.flushes.load(Ordering::Relaxed)
    }

    /// Total bytes dropped from the display buffer under back-pressure (see
    /// [`RxPusher::push`]). Zero in normal operation; non-zero only after the
    /// emit path stalls long enough to overflow the cap. Display-only — recorded
    /// data is never dropped.
    pub fn dropped_bytes(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Stop the timer thread, performing a final drain flush.
    pub fn stop(&self) {
        if !self.running.swap(false, Ordering::Relaxed) {
            return; // already stopped
        }
        if let Some(handle) = self.handle.lock().unwrap().take() {
            let _ = handle.join();
        }
    }
}

impl Drop for RxCoalescer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn test_coalesces_multiple_pushes_into_one_flush() {
        let emitted = Arc::new(Mutex::new(Vec::<String>::new()));
        let emitted_c = emitted.clone();
        // Long interval so all pushes land in a single flush window.
        let coalescer = RxCoalescer::start(Duration::from_millis(50), move |batch| {
            emitted_c.lock().unwrap().push(batch);
        });
        let pusher = coalescer.pusher();
        for i in 0..100 {
            pusher.push(&format!("{}", i % 10));
        }
        coalescer.stop();

        let batches = emitted.lock().unwrap();
        // 100 pushes collapsed into a small number of flushes (<= a couple).
        assert!(
            batches.len() <= 2,
            "expected coalescing, got {} flushes",
            batches.len()
        );
        // No data lost or reordered: concatenation equals the pushed sequence.
        let joined: String = batches.concat();
        let expected: String = (0..100).map(|i| format!("{}", i % 10)).collect();
        assert_eq!(joined, expected);
    }

    #[test]
    fn test_empty_buffer_does_not_flush() {
        let count = Arc::new(AtomicUsize::new(0));
        let count_c = count.clone();
        let coalescer = RxCoalescer::start(Duration::from_millis(5), move |_| {
            count_c.fetch_add(1, Ordering::Relaxed);
        });
        std::thread::sleep(Duration::from_millis(40));
        coalescer.stop();
        // Nothing was pushed, so no flush should have emitted.
        assert_eq!(count.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn test_final_flush_on_stop_preserves_trailing_data() {
        let emitted = Arc::new(Mutex::new(String::new()));
        let emitted_c = emitted.clone();
        // Very long interval: the only flush will be the drain-on-stop flush.
        let coalescer = RxCoalescer::start(Duration::from_secs(60), move |batch| {
            emitted_c.lock().unwrap().push_str(&batch);
        });
        coalescer.pusher().push("trailing bytes");
        coalescer.stop();
        assert_eq!(&*emitted.lock().unwrap(), "trailing bytes");
    }

    /// Stress harness: simulate a high-baud read thread pushing many small
    /// chunks as fast as possible, and measure the coalescing ratio (events that
    /// *would* have been emitted per-chunk vs. events actually emitted after
    /// coalescing). At the tight-loop push rate (tens of MB/s) the emit path
    /// can't always keep up, so back-pressure may shed some bytes from the
    /// display buffer — the invariant checked here is lossless *accounting*
    /// (delivered + dropped == pushed), not zero loss. Run with `--nocapture` to
    /// see the numbers.
    #[test]
    fn stress_high_rate_coalescing_ratio() {
        let bytes = Arc::new(AtomicU64::new(0));
        let bytes_c = bytes.clone();
        let coalescer = RxCoalescer::start(DEFAULT_FLUSH_INTERVAL, move |batch| {
            bytes_c.fetch_add(batch.len() as u64, Ordering::Relaxed);
        });
        let pusher = coalescer.pusher();

        // Simulate a sustained high-baud stream: 64-byte chunks pushed in a
        // tight loop for 500 ms.
        let chunk = "x".repeat(64);
        let mut pushes: u64 = 0;
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            pusher.push(&chunk);
            pushes += 1;
        }
        let pushed_bytes = pushes * 64;
        coalescer.stop();

        let flushes = coalescer.flush_count();
        let delivered = bytes.load(Ordering::Relaxed);
        let dropped = coalescer.dropped_bytes();

        // Correctness: every pushed byte was either delivered or shed under
        // back-pressure — nothing is unaccounted for or double-counted.
        assert_eq!(
            delivered + dropped,
            pushed_bytes,
            "accounting mismatch: delivered={delivered} dropped={dropped} pushed={pushed_bytes}"
        );
        // Coalescing actually happened: far fewer flushes than pushes.
        assert!(
            flushes < pushes,
            "no coalescing: pushes={} flushes={}",
            pushes,
            flushes
        );

        eprintln!(
            "[stress] pushes(before-events)={} flushes(after-events)={} reduction={:.1}x delivered={} dropped={}",
            pushes,
            flushes,
            pushes as f64 / flushes.max(1) as f64,
            delivered,
            dropped,
        );
    }

    /// Back-pressure: under sustained overload (emit/frontend not draining), the
    /// un-flushed buffer must stay bounded by the cap, drop the OLDEST bytes, and
    /// keep the most-recent tail. Constructs the pusher directly so the policy is
    /// tested without timer-thread timing (fully deterministic).
    #[test]
    fn backpressure_drops_oldest_keeps_tail_and_bounds_memory() {
        let pending = Arc::new(Mutex::new(String::new()));
        let dropped = Arc::new(AtomicU64::new(0));
        let cap = 1024usize;
        let pusher = RxPusher {
            pending: pending.clone(),
            max_pending: cap,
            dropped: dropped.clone(),
        };

        // Flood with 200 distinct 100-byte ASCII chunks (20 KiB ≫ 1 KiB cap).
        let mut full = String::new();
        for i in 0..200u32 {
            let chunk = format!("{:0>99}\n", i);
            assert_eq!(chunk.len(), 100);
            pusher.push(&chunk);
            full.push_str(&chunk);
        }
        let buf = pending.lock().unwrap().clone();
        let dropped = dropped.load(Ordering::Relaxed);

        // Memory stayed bounded by the cap.
        assert!(
            buf.len() <= cap,
            "buffer exceeded cap: {} > {}",
            buf.len(),
            cap
        );
        // Oldest dropped, newest kept: survivor is a suffix of the full stream.
        assert!(
            full.ends_with(&buf),
            "kept bytes are not the most-recent tail"
        );
        // Lossless accounting: every pushed byte was either kept or counted dropped.
        assert_eq!(
            dropped + buf.len() as u64,
            full.len() as u64,
            "dropped + kept must equal pushed"
        );
        assert!(dropped > 0, "expected drops under a 20x-over-cap flood");
        eprintln!(
            "[stress] pushed={} dropped={} kept={} cap={}",
            full.len(),
            dropped,
            buf.len(),
            cap
        );
    }

    /// The drop trim must never slice through a multi-byte UTF-8 char (it would
    /// corrupt the `String`). Flood with 4-byte emoji and confirm no panic and a
    /// still-bounded, valid buffer.
    #[test]
    fn backpressure_respects_utf8_char_boundaries() {
        let pending = Arc::new(Mutex::new(String::new()));
        let dropped = Arc::new(AtomicU64::new(0));
        let cap = 1000usize; // not a multiple of 4 — forces boundary advancement
        let pusher = RxPusher {
            pending: pending.clone(),
            max_pending: cap,
            dropped: dropped.clone(),
        };

        for _ in 0..2000 {
            pusher.push("😀"); // 4 bytes each → 8 KiB total
        }
        let buf = pending.lock().unwrap().clone();
        // Bounded to the cap plus at most 3 bytes of boundary slack.
        assert!(buf.len() <= cap + 3, "buffer not bounded: {}", buf.len());
        // Still valid UTF-8 (it's a String) and only whole emoji survived.
        assert!(buf.chars().all(|c| c == '😀'), "char boundary was sliced");
        assert!(dropped.load(Ordering::Relaxed) > 0);
    }
}

/// Property tests (gh #317). The flush thread runs on a real 1 ms timer, so a
/// replayed seed reproduces the input exactly but not the flush timing; the
/// properties hold for every interleaving of pushes and flushes.
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::test_rng::check;

    const PIECES: &[&str] = &[
        "a",
        "OK\r\n",
        "é",
        "€",
        "日本語",
        "\u{1F600}",
        "\x1b[31m",
        "",
        "0123456789",
    ];

    #[test]
    fn prop_rx_coalescer_conserves_order_and_bytes() {
        check("prop_rx_coalescer_conserves_order_and_bytes", 60, |rng| {
            let unbounded = rng.one_in(3);
            let cap = if unbounded {
                DEFAULT_MAX_PENDING_BYTES
            } else {
                rng.range(8, 120)
            };
            let out = Arc::new(Mutex::new(Vec::<String>::new()));
            let sink = out.clone();
            let c = RxCoalescer::start_with_cap(Duration::from_millis(1), cap, move |b| {
                sink.lock().unwrap().push(b)
            });
            let pusher = c.pusher();
            let mut pushes = Vec::new();
            for _ in 0..rng.below(60) {
                let s: String = (0..rng.below(6)).map(|_| *rng.pick(PIECES)).collect();
                pusher.push(&s);
                pushes.push(s);
                if rng.one_in(8) {
                    std::thread::yield_now();
                }
            }
            c.stop();

            let batches = out.lock().unwrap().clone();
            let input: String = pushes.concat();
            let emitted: String = batches.concat();
            assert_eq!(
                emitted.len() as u64 + c.dropped_bytes(),
                input.len() as u64,
                "every byte is emitted or counted as dropped"
            );
            for b in &batches {
                assert!(!b.is_empty(), "no empty flushes");
                assert!(b.len() <= cap, "batch of {} over cap {cap}", b.len());
            }
            if unbounded {
                assert_eq!(emitted, input);
            } else {
                // Drops only remove bytes, so what is emitted is the input with
                // pieces taken out — in order.
                let mut rest = input.as_bytes().iter();
                assert!(
                    emitted.as_bytes().iter().all(|b| rest.any(|x| x == b)),
                    "emitted is not a subsequence of the input"
                );
                // The newest output always survives.
                if let Some(last) = pushes.iter().rev().find(|p| !p.is_empty()) {
                    if last.len() + 3 <= cap {
                        assert!(emitted.ends_with(last.as_str()), "lost the latest push");
                    }
                }
            }
        });
    }
}
