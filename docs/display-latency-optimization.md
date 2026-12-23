# Display Latency Optimization (gh #32)

Keep display lag low and data loss at zero when the hex view, decoder view,
terminal, and session logging are all active — especially at extreme throughput
(USB-serial at 2+ Mbps, Ethernet-over-USB).

> **Scope note.** The original version of this document targeted the legacy
> SwiftUI app, where every consumer ran synchronously on the main thread. The
> **Tauri app (`bothwire-ui/`)** — now the primary product — has a fundamentally
> different, already-async architecture (Rust backend + a polling React
> frontend). This document describes that architecture, what is already in
> place, the measured throughput, and the remaining opportunities. The Swift
> plan is preserved in git history if needed for the maintenance-only macOS app.

## Architecture (Tauri)

The RX path is fully decoupled from the UI. The serial read loop runs on a
background thread in Rust; the WebView polls bounded snapshots on its own timers.
No serial byte ever touches the render thread synchronously.

```
Serial read thread (Rust, background)              per SessionEntry
    │  raw chunk
    ├─► rx_coalescer         terminal feed: 60 FPS batch + drop-oldest cap
    │                        → "terminal-data" event → xterm.js
    ├─► hex_store            16-byte lines, ring buffer (50k cap), monotonic index
    ├─► decoders::Engine     protocol parse, message log (10k cap)
    ├─► session logger       file I/O (own thread)
    └─► script receive buf   waitFor matching

WebView (React) — pull, never pushed the firehose
    ├─ HexView       polls hex_dump(since) → virtualized list
    ├─ DecoderPane   polls decoder_messages(since) → virtualized list
    └─ RouterTraffic polls router_traffic(since) → virtualized list
```

Two invariants keep display latency bounded regardless of bus speed:

1. **Bounded memory** — every in-memory buffer has a hard cap (`hex_store` 50k
   lines, `decoders` 10k messages, `rx_coalescer` drop-oldest display buffer).
   Memory plateaus under sustained overload; it never grows with total volume.
2. **Lossless accounting** — each buffer exposes a *monotonic* absolute index
   (`total_seen`), so an incremental poller that passes back its last cursor
   always receives exactly the new entries. Evicted entries are skipped per the
   documented drop policy, never silently re-sent, reordered, or double-counted.

## What is already implemented

| Piece | File | Mechanism |
|-------|------|-----------|
| Terminal coalescing | `src-tauri/src/rx_coalescer.rs` | ~60 FPS batching + bounded drop-oldest display buffer (back-pressure) |
| Hex ring buffer | `src-tauri/src/hex_store.rs` | 50k-line cap; monotonic index via `dropped` offset; **amortized-O(1) eviction (this change)** |
| Decoder cap | `src-tauri/src/decoders/mod.rs` | 10k-message log cap |
| List virtualization | `src/components/HexView.tsx`, `DecoderPane.tsx`, router traffic | only visible rows rendered; polls a bounded window with a `since` cursor |
| Off-thread ingest | serial read thread | all decode/hex/log work is off the WebView thread by construction |

### This change — hex_store eviction is now amortized O(1)

**Problem the stress harness found.** `hex_store::evict_if_needed()` used
`Vec::drain(..excess)` on every append once the 50k cap was hit. `drain` shifts
every surviving element left, so at cap each 16-byte line cost an O(n) shift of
~50,000 entries. The `rx_pipeline_stress` harness (below) measured hex ingest at
**0.7 MB/s** — *under* the 0.25 MB/s-times-headroom bar we wanted and far below
what an in-memory path should do. This was the dominant display-latency cost at
the cap.

**Fix.** Lazy compaction with a logical-front offset (`start`):

- Eviction advances `start` (an index into `entries`) instead of shifting —
  **O(1)** per append.
- The dead prefix `entries[..start]` is reclaimed with a single bulk
  `drain(..start)` only once it exceeds `max_entries` — so the O(n) shift runs
  at most once per `max_entries` evictions, i.e. **amortized O(1)** per append.
- Physical memory stays bounded at `<= 2 * max_entries` between compactions.
- All public semantics are preserved: `entries()` still returns a contiguous
  `&[HexEntry]` slice (`&entries[start..]`), `entry_count()` is the logical
  count, and `total_seen()` / `entries_since()` keep the exact monotonic index
  space the incremental pollers depend on.

**Result.** Hex ingest went from **0.7 MB/s → ~25 MB/s** (≈100× the 2 Mbps bar)
with the full RX pipeline (hex + decoder on one stream) at **~25 MB/s**. See
measured numbers below.

## Stress / profiling harness

`src-tauri/src/rx_pipeline_stress.rs` (`#![cfg(test)]`) drives the backend RX
pipeline at simulated 2 Mbps+ and asserts the two invariants, reporting sustained
in-memory throughput. It is the profiling piece #32 asked for. Run it with:

```bash
cargo test --lib rx_pipeline_stress -- --nocapture
```

Three tests:

- `stress_hex_store_bounded_and_lossless_at_high_baud` — 10 s of 2 Mbps
  (~2.4 MB, ~156k lines) through `HexStore` at the real 50k cap. Asserts
  `entry_count <= 50_000` and `total_seen == bytes/16` (exact).
- `stress_decoder_engine_bounded_at_high_baud` — NMEA lines through
  `DecoderEngine::with_defaults()` at ~5 s of 2 Mbps; asserts the decoders stay
  registered and bounded.
- `stress_full_pipeline_bounded_under_sustained_overload` — 20 MB through hex +
  decoder on one stream (≈80 s of 2 Mbps, or ~2 s of a 10 MB/s burst); asserts
  both paths stay bounded and hex accounting stays exact across heavy eviction.

Timing is *reported*, not asserted on absolute values (CI runners vary). The one
throughput assertion (`mbps > 2.0`) is a floor far below what an in-memory
pipeline achieves — it only proves we clear the 2 Mbps bar with headroom, so a
future regression that reintroduces an O(n) hot path fails the build.

### Measured (dev build, windows-runner Windows runner)

| Path | Throughput | vs 2 Mbps |
|------|-----------|-----------|
| Hex ingest (before this change) | 0.7 MB/s | 2.8× |
| Hex ingest (after) | ~25 MB/s | ~100× |
| Decoder ingest | ~560 MB/s | ~2200× |
| Full pipeline (hex + decoder) | ~25 MB/s | ~100× |

These are *dev* (unoptimized + debuginfo) numbers; release is faster. The hex
path is now the pipeline floor, and it clears the bar with two orders of
magnitude of headroom.

## Remaining opportunities (not yet needed)

The measured headroom means none of these is currently a bottleneck; they are
recorded for when a real device pushes the pipeline past the current floor.

- **Frontend poll interval / window size.** The hex/decoder panes poll a bounded
  window on a timer. If a future device sustains > ~25 MB/s, revisit the poll
  cadence and window size so the WebView round-trip (IPC + JSON) doesn't become
  the new floor before the Rust path does.
- **`rx_coalescer` display-buffer sizing.** The drop-oldest terminal buffer is
  tuned for 60 FPS; validate its cap under a sustained multi-MB/s burst so the
  terminal degrades to tail-mode cleanly rather than lagging.
- **JSON snapshot cost.** `hex_dump`/`decoder_messages` serialize their window to
  JSON per poll. At very high poll rates this is measurable; a binary or
  delta-only encoding is the lever if it ever shows up in a profile.
- **Decoder message trimming.** `decoders` caps at 10k; confirm its trim is not
  the O(n) shift `hex_store` just shed (apply the same logical-front trick if so).

## Recording guarantee

The #1 invariant: **log files never miss data, regardless of display state.**
Logging runs on its own thread off the ingest path, and load-shedding (the
`rx_coalescer` drop-oldest policy) only ever drops *display* bytes — the hex
ring buffer's eviction is accounted for exactly (`total_seen`) and the session
logger receives every byte.

## Testing strategy

- **Synthetic load** — `rx_pipeline_stress.rs` (above) needs no hardware; it is
  the regression guard for the O(n) hot path and the bounded/lossless invariants.
- **Metrics to watch** if profiling a real device: hex-path MB/s (the floor),
  memory plateau (ring buffers must not grow with total volume), and WebView
  frame time under a sustained burst.
- **Baud matrix** — 115200 (~11.5 KB/s) through 2 Mbps (~250 KB/s) are fully in
  headroom today; the open question is only the multi-MB/s Ethernet-over-USB
  class, where the frontend poll/serialize cost is the next thing to measure.
