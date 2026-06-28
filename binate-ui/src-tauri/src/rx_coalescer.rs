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

/// A cheap, cloneable handle for appending RX text into a coalescer's buffer
/// from the serial read thread.
#[derive(Clone)]
pub struct RxPusher {
    pending: Arc<Mutex<String>>,
}

impl RxPusher {
    /// Append text to the pending buffer. Cheap: a single lock + `push_str`.
    pub fn push(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.pending.lock().unwrap().push_str(text);
    }
}

/// Coalesces high-frequency RX text into batched flushes on a timer thread.
pub struct RxCoalescer {
    pending: Arc<Mutex<String>>,
    running: Arc<AtomicBool>,
    flushes: Arc<AtomicU64>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl RxCoalescer {
    /// Start a coalescer with the given flush interval. `emit` is invoked with
    /// the accumulated batch on each non-empty flush (and once more on stop, to
    /// drain any trailing bytes).
    pub fn start<F>(interval: Duration, emit: F) -> Self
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
        }
    }

    /// Number of flushes (emitted events) performed so far. Used by tests and
    /// for measuring the coalescing ratio.
    pub fn flush_count(&self) -> u64 {
        self.flushes.load(Ordering::Relaxed)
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
    /// chunks as fast as possible, and measure the coalescing ratio
    /// (events that *would* have been emitted per-chunk vs. events actually
    /// emitted after coalescing). Run with `--nocapture` to see the numbers.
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

        // Correctness: every pushed byte was delivered exactly once.
        assert_eq!(delivered, pushed_bytes, "byte loss in coalescer");
        // Coalescing actually happened: far fewer flushes than pushes.
        assert!(
            flushes < pushes,
            "no coalescing: pushes={} flushes={}",
            pushes,
            flushes
        );

        eprintln!(
            "[stress] pushes(before-events)={} flushes(after-events)={} reduction={:.1}x bytes={}",
            pushes,
            flushes,
            pushes as f64 / flushes.max(1) as f64,
            delivered
        );
    }
}
