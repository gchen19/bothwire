# Drag-and-Drop Test Fixtures

Sample files for testing MacTerm's drag-and-drop file sending feature, covering both the automated unit tests and manual drag-and-drop testing in the running app.

## File Inventory

### Text files (expected: line-by-line send via serial; raw dump via SSH/Shell)

| File | Size | Purpose / Edge case |
|------|------|---------------------|
| `text-ascii-lf.txt` | 86 B | Baseline ASCII with Unix LF — the happy path |
| `text-crlf.txt` | 29 B | Windows CRLF endings — verify no double `\r\n` |
| `text-mixed-endings.txt` | 43 B | Mix of LF / CRLF / bare CR — split-line edge case |
| `text-utf8-unicode.txt` | 101 B | Accented chars, CJK, emoji — multi-byte UTF-8 |
| `text-utf8-bom.txt` | 39 B | UTF-8 BOM (`\xEF\xBB\xBF`) — verify BOM not treated as binary |
| `text-long-line.txt` | 8 KB | 8 192-char line — no intermediate newline |
| `text-large-64k.txt` | ~81 KB | 1 000 lines — verify progress counter advances |
| `text-empty.txt` | 0 B | Zero bytes — must not crash; sends nothing |
| `text-single-line-no-newline.txt` | 13 B | No trailing newline — verify last line still sent |
| `text-only-newlines.txt` | 20 B | File is just `\n` × 20 — empty lines only |
| `text-1byte.txt` | 1 B | Single byte `'A'` — minimal text |
| `text-control-chars.txt` | 63 B | ASCII control codes + ANSI escape — valid UTF-8 but non-printable |
| `text-nmea-sentences.txt` | 183 B | Real NMEA sentences — useful for decoder integration test |
| `text-disguised-as-binary.exe` | 21 B | `.exe` extension but UTF-8 text content — must not reject by extension |

### Binary files (expected: transfer method picker on serial; warning on SSH/Shell)

| File | Size | Purpose / Edge case |
|------|------|---------------------|
| `binary-1byte.bin` | 1 B | Single byte `0xFF` — minimal binary |
| `binary-2bytes.bin` | 2 B | Two bytes `0xFE 0xFF` — UTF-16 BOM-like |
| `binary-255bytes.bin` | 255 B | One byte *under* 256-byte chunk boundary |
| `binary-256bytes-exact-chunk.bin` | 256 B | *Exactly* one chunk — verify boundary not duplicated |
| `binary-257bytes.bin` | 257 B | One byte *over* chunk — requires a 1-byte second chunk |
| `binary-null-bytes.bin` | 512 B | All `\x00` — null bytes must not terminate string |
| `binary-all-ff.bin` | 512 B | All `0xFF` — high-byte stress test |
| `binary-random-1k.bin` | 1 KB | Random bytes — general binary |
| `binary-large-256k.bin` | 256 KB | 256 KB random — progress bar at ~50% at 128 KB |
| `binary-png-header.bin` | 33 B | PNG magic bytes — simulates image drop |
| `binary-modbus-rtu.bin` | 8 B | Valid Modbus RTU frame with correct CRC16 |
| `binary-atcmd-framed.bin` | 44 B | AT command with STX/ETX binary framing |
| `binary-utf8-prefix-then-invalid.bin` | 47 B | Valid ASCII prefix then `\x80\x81…` — tricky: starts as text |
| `binary-mostly-utf8.bin` | 1 KB | ~1 000 valid UTF-8 bytes with 3 injected `\x80` bytes — late-fail |
| `binary-latin1.bin` | 13 B | Latin-1 `"café"` — `0xE9` is invalid as standalone UTF-8 byte |
| `binary-embedded-nulls.bin` | 39 B | ASCII lines with embedded `\x00` — null inside otherwise-text content |

## Manual Testing Procedure

1. Build and run MacTerm.
2. Open a **Serial** session (use `socat` loopback if no hardware).
3. Drag and drop each fixture file onto the terminal:
   - **Text files** → line-by-line send should start; status bar shows progress.
   - **Binary files** → transfer method picker sheet should appear.
4. Switch to an **SSH** or **Local Shell** session.
5. Drag and drop text files → content pasted into terminal.
6. Drag and drop binary files → warning alert should appear.

## Key Scenarios to Verify

| # | Scenario | Expected behaviour |
|---|----------|--------------------|
| 1 | Drop `text-empty.txt` on serial | No progress, no error, isSendingFile briefly true then false |
| 2 | Drop `text-large-64k.txt` on serial | Progress counter 0→1000; cancel mid-send stops cleanly |
| 3 | Drop `binary-256bytes-exact-chunk.bin` via Raw | Exactly 256 bytes sent; sendFileProgress = 1 (1 chunk) |
| 4 | Drop `binary-257bytes.bin` via Raw | 257 bytes sent; sendFileProgress = 2 (chunk + remainder) |
| 5 | Drop `binary-utf8-prefix-then-invalid.bin` on serial | Method picker shown (binary detected despite valid prefix) |
| 6 | Drop `binary-mostly-utf8.bin` on serial | Method picker shown (invalid bytes detected despite valid prefix) |
| 7 | Drop `text-disguised-as-binary.exe` on serial | Line-by-line send (content is text; extension ignored) |
| 8 | Drop `binary-null-bytes.bin` via Raw | 512 null bytes sent without truncation |
| 9 | Drop while transfer already running | Drop ignored (handleDrop returns false) |
| 10 | Drop on disconnected serial | Drop ignored; no crash |
| 11 | Drop `text-utf8-bom.txt` on serial | BOM bytes sent as-is (no crash, no binary detection trigger) |
| 12 | Drop `binary-latin1.bin` on SSH/Shell | Binary warning alert shown |
