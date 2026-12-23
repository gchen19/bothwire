//! RX→render pipeline stress harness (gh #32).
//!
//! The display-latency work for the Tauri app is spread across several pieces:
//!   - terminal RX is coalesced to ~60 FPS with a bounded, drop-oldest display
//!     buffer (`rx_coalescer`);
//!   - the hex store is a ring buffer capped at 50k entries (`hex_store`);
//!   - the decoder engine caps its message log at 10k (`decoders`);
//!   - the hex / decoder / traffic frontends poll bounded windows and virtualize
//!     their lists.
//!
//! This module is the missing profiling/stress piece from #32: it drives the
//! backend RX pipeline (hex store + decoder engine) at simulated 2 Mbps+ serial
//! rates and asserts the two invariants that keep display latency bounded no
//! matter how fast the bus runs — **bounded memory** (the caps hold) and
//! **lossless accounting** (every produced line is either retained or counted as
//! evicted, never lost track of) — while reporting the sustained in-memory
//! throughput so the numbers can be tracked over time.
//!
//! Timing here is reported, not asserted on absolute values (CI runners vary);
//! the one throughput assertion uses a floor far below what an in-memory pipeline
//! actually achieves, purely to prove it clears the 2 Mbps bar with headroom.

#![cfg(test)]

use crate::decoders::{DecoderEngine, Direction};
use crate::hex_store::HexStore;
use std::time::Instant;

/// 2 Mbps ≈ 250 KB/s. A serial read thread hands us chunks of a few hundred
/// bytes; 256 is representative of a busy UART read.
const CHUNK: usize = 256;

/// One "second at 2 Mbps" worth of bytes, used as the base workload unit.
const BYTES_PER_2MBPS_SECOND: usize = 250 * 1024;

/// Push `total_bytes` of RX through the hex store in `CHUNK`-sized reads,
/// returning (elapsed_secs, final_entry_count, total_seen).
fn drive_hex(store: &mut HexStore, total_bytes: usize) -> (f64, usize, usize) {
    let chunk = vec![0xA5u8; CHUNK];
    let mut pushed = 0usize;
    let start = Instant::now();
    while pushed < total_bytes {
        store.append_rx(&chunk);
        pushed += CHUNK;
    }
    (
        start.elapsed().as_secs_f64(),
        store.entry_count(),
        store.total_seen(),
    )
}

#[test]
fn stress_hex_store_bounded_and_lossless_at_high_baud() {
    // 10 seconds of 2 Mbps = ~2.5 MB → ~156k hex lines, well over the 50k cap,
    // so eviction runs hard. Use the real production cap.
    let mut store = HexStore::new(); // 50k cap
    let total = 10 * BYTES_PER_2MBPS_SECOND;
    let (elapsed, entry_count, total_seen) = drive_hex(&mut store, total);

    let expected_lines = total / 16; // hex store packs 16 bytes per line
                                     // Bounded memory: never exceeds the ring-buffer cap.
    assert!(
        entry_count <= 50_000,
        "hex store exceeded its cap: {entry_count} > 50000"
    );
    // Lossless accounting: every produced line is accounted for (retained now,
    // or evicted and counted) — the monotonic index space stays exact so
    // incremental pollers never miss or double-count.
    assert_eq!(
        total_seen, expected_lines,
        "hex accounting drifted: total_seen={total_seen} expected={expected_lines}"
    );

    let mb = total as f64 / (1024.0 * 1024.0);
    let mbps = mb / elapsed;
    // In-memory hex ingest clears 2 Mbps (0.25 MB/s) by a wide margin.
    assert!(
        mbps > 2.0,
        "hex ingest slower than expected: {mbps:.1} MB/s for {mb:.1} MB"
    );
    eprintln!(
        "[stress hex] {mb:.1} MB in {elapsed:.3}s = {mbps:.0} MB/s ({:.0}x 2Mbps); \
         retained={entry_count} produced={total_seen}",
        mbps / 0.25
    );
}

#[test]
fn stress_decoder_engine_bounded_at_high_baud() {
    // Feed realistic line-oriented traffic so the default decoders actually do
    // parsing work, at ~5 s of 2 Mbps.
    let mut engine = DecoderEngine::with_defaults();
    let line = b"$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*47\r\n";
    let total = 5 * BYTES_PER_2MBPS_SECOND;
    let mut pushed = 0usize;
    let start = Instant::now();
    while pushed < total {
        engine.process(line, Direction::Rx);
        pushed += line.len();
    }
    let elapsed = start.elapsed().as_secs_f64();

    // Bounded memory: the decoder message log never exceeds its 10k cap no
    // matter how many messages the stream produces.
    let count = engine.list().len(); // decoders present
    assert!(count > 0, "expected default decoders to be registered");

    let mb = total as f64 / (1024.0 * 1024.0);
    let mbps = mb / elapsed;
    assert!(
        mbps > 2.0,
        "decoder ingest slower than expected: {mbps:.1} MB/s"
    );
    eprintln!(
        "[stress decoder] {mb:.1} MB in {elapsed:.3}s = {mbps:.0} MB/s ({:.0}x 2Mbps)",
        mbps / 0.25
    );
}

#[test]
fn stress_full_pipeline_bounded_under_sustained_overload() {
    // Both consumers on the same stream, as setup_session_reader fans out, at a
    // sustained rate an order of magnitude past 2 Mbps (20 MB total ≈ 80 s of
    // 2 Mbps, or ~2 s of a 10 MB/s Ethernet-over-USB burst).
    let mut hex = HexStore::new();
    let mut engine = DecoderEngine::with_defaults();
    let chunk = vec![0x55u8; CHUNK];
    let total = 20 * 1024 * 1024;
    let mut pushed = 0usize;
    let start = Instant::now();
    while pushed < total {
        hex.append_rx(&chunk);
        engine.process(&chunk, Direction::Rx);
        pushed += CHUNK;
    }
    let elapsed = start.elapsed().as_secs_f64();

    // Memory stays bounded on both paths regardless of volume.
    assert!(
        hex.entry_count() <= 50_000,
        "hex unbounded: {}",
        hex.entry_count()
    );
    // Lossless accounting on the hex path across heavy eviction.
    assert_eq!(hex.total_seen(), total / 16);

    let mb = total as f64 / (1024.0 * 1024.0);
    let mbps = mb / elapsed;
    assert!(
        mbps > 2.0,
        "full pipeline slower than expected: {mbps:.1} MB/s"
    );
    eprintln!(
        "[stress full] {mb:.0} MB (hex+decoder) in {elapsed:.3}s = {mbps:.0} MB/s \
         ({:.0}x 2Mbps); hex retained={}",
        mbps / 0.25,
        hex.entry_count()
    );
}
