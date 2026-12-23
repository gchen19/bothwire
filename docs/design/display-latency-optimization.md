# Keeping the display fast at high data rates

> **Status: built.** The measures under [Not needed so far](#not-needed-so-far) are
> not.

The terminal, hex view, decoders and log must keep up when a device sends without
pause, at 2 Mbit/s and more, and the log must never lose a byte.

## How data flows

A background thread in Rust reads the port. The user interface asks for a limited
piece of the hex view and the decoded messages on its own timer. No received byte
reaches the drawing thread directly.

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

The display may drop data when it cannot keep up; the status bar then says "Display
throttled". The log may not: the session logger gets every byte before that.

## The hex store

At its limit of 50,000 lines, the first version removed the oldest line by moving all
the others, for every 16 bytes received. The stress test measured 0.7 MB/s. Now the
start of the list moves instead, and the unused part is freed in one go when it has
grown as long as the list. That measured about 25 MB/s in the same debug build. For
comparison, 2 Mbit/s is about 0.25 MB/s. Memory stays below twice the limit.

## The stress test

`bothwire-ui/src-tauri/src/rx_pipeline_stress.rs` sends simulated traffic through the
hex store and the decoders. It needs no hardware and runs with `cargo test`:

```bash
cargo test --lib rx_pipeline_stress -- --nocapture
```

It checks that the buffers stay within their limits and that the counts are exact. It
prints speeds, and fails only below 2 MB/s, so that a slow machine passes and a
mistake like the one above does not.

## Not needed so far

Worth looking at if a device sends faster than the hex store takes it:

- how often the hex and decoder panes ask, and how much they ask for;
- the size of the terminal's display buffer under a long burst of several MB/s;
- JSON as the format between Rust and the user interface;
- how the decoder list drops old messages at its limit of 10,000.
