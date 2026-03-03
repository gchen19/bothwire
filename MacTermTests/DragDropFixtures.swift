import Foundation

/// Centralized factory for drag-and-drop test data.
///
/// All helpers return `(data: Data, url: URL)` pairs — the URL points to
/// a real file on disk so tests can exercise the full code path that reads
/// from a file URL (security-scoped or otherwise).
///
/// Call `DragDropFixtures.setUp()` / `tearDown()` in XCTestCase hooks.
enum DragDropFixtures {

    // MARK: - Lifecycle

    private(set) static var tmpDir: URL = FileManager.default.temporaryDirectory

    static func setUp() throws {
        tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("DragDropFixtures-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
    }

    static func tearDown() {
        try? FileManager.default.removeItem(at: tmpDir)
    }

    // MARK: - Helpers

    /// Writes `data` to a temp file and returns the URL.
    static func url(for data: Data, name: String) throws -> URL {
        let url = tmpDir.appendingPathComponent(name)
        try data.write(to: url)
        return url
    }

    // MARK: - Text Fixtures

    /// Simple ASCII, Unix LF — baseline happy path.
    static var asciiLF: Data {
        Data("Hello, MacTerm!\nSecond line.\nATZ\r\n".utf8)
    }

    /// Windows CRLF line endings.
    static var crlfText: Data {
        Data("Line 1\r\nLine 2\r\nEnd\r\n".utf8)
    }

    /// Mix of CR, CRLF, and LF in one file.
    static var mixedLineEndings: Data {
        Data("LF\nCRLF\r\nCR\rNoEnding".utf8)
    }

    /// UTF-8 with multi-byte characters (accented, CJK, emoji).
    static var utf8Unicode: Data {
        Data("café\n日本語\n🔌📡\n".utf8)
    }

    /// UTF-8 BOM prefix followed by valid text.
    static var utf8BOM: Data {
        Data([0xEF, 0xBB, 0xBF]) + Data("BOM-prefixed text\n".utf8)
    }

    /// Zero-byte file — must not crash; nothing sent.
    static var empty: Data { Data() }

    /// Single byte of text.
    static var singleByteText: Data { Data([UInt8(ascii: "A")]) }

    /// One long line, no newlines except at end (~8 KB).
    static var longLine: Data {
        Data(String(repeating: "A", count: 8192).appending("\n").utf8)
    }

    /// Only newline characters.
    static var onlyNewlines: Data { Data(repeating: UInt8(ascii: "\n"), count: 20) }

    /// ASCII control codes + ANSI escape — valid UTF-8 but non-printable.
    static var controlChars: Data {
        Data([0x01, 0x07, 0x1B]) + Data("[31mRed".utf8) + Data([0x1B]) + Data("[0m\n".utf8)
    }

    /// Large text (~82 KB) — useful for testing progress advancement.
    static var largeText: Data {
        var lines = [String]()
        for i in 0..<1000 {
            lines.append(String(format: "Line %04d: The quick brown fox jumps over the lazy dog.\n", i))
        }
        return Data(lines.joined().utf8)
    }

    // MARK: - Binary Fixtures

    /// Single byte `0xFF` — minimal binary.
    static var oneByteBinary: Data { Data([0xFF]) }

    /// Two bytes — UTF-16 BOM-like pattern.
    static var twoBytesBinary: Data { Data([0xFE, 0xFF]) }

    /// All-zero (null) bytes — must not be truncated.
    static var nullBytes: Data { Data(repeating: 0x00, count: 512) }

    /// All `0xFF` bytes — high-byte stress.
    static var allFF: Data { Data(repeating: 0xFF, count: 512) }

    /// Exactly 256 bytes (one exact chunk boundary).
    static var exactOneChunk: Data { Data(Array(0..<256).map { UInt8($0) }) }

    /// 255 bytes — one byte *under* the 256-byte chunk boundary.
    static var underChunk: Data { Data(Array(0..<255).map { UInt8($0) }) }

    /// 257 bytes — one byte *over* the 256-byte chunk boundary.
    static var overChunk: Data { Data(Array(0..<256).map { UInt8($0) } + [0xFF]) }

    /// Large random-ish binary (~256 KB) — for progress bar testing.
    static var largeBinary: Data {
        var bytes = [UInt8]()
        bytes.reserveCapacity(262_144)
        var state: UInt32 = 0xDEADBEEF  // deterministic PRNG
        for _ in 0..<262_144 {
            state = state &* 1664525 &+ 1013904223
            bytes.append(UInt8(state >> 24))
        }
        return Data(bytes)
    }

    /// PNG magic bytes (simulates an image file being dropped).
    static var pngMagic: Data {
        Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
    }

    /// Valid ASCII prefix then invalid UTF-8 continuation bytes.
    /// Detection must not stop at the valid prefix.
    static var validPrefixThenInvalidUTF8: Data {
        Data("Hello valid ASCII then: ".utf8) + Data([0x80, 0x81, 0x82, 0xFF, 0xFE])
    }

    /// ~1 KB of mostly valid UTF-8 with three `0x80` bytes injected.
    /// Tests that detection scans past the start of the file.
    static var mostlyValidUTF8: Data {
        var bytes = Array(Data(String(repeating: "The quick brown fox\n", count: 50).utf8))
        // Inject lone continuation bytes at three positions
        bytes[200] = 0x80
        bytes[500] = 0x80
        bytes[800] = 0x80
        return Data(bytes)
    }

    /// Latin-1 "café" — `0xE9` is not a valid standalone UTF-8 byte.
    static var latin1Text: Data {
        Data([0x63, 0x61, 0x66, 0xE9, 0x0D, 0x0A])  // "caf\xe9\r\n"
    }

    /// ASCII text lines with embedded null bytes.
    static var embeddedNulls: Data {
        Data("line one\0garbage\nline two\0more\n".utf8)
    }

    // MARK: - Protocol-Specific Binary

    /// Valid Modbus RTU frame with correct CRC16.
    static var modbusRTU: Data {
        let frame: [UInt8] = [0x01, 0x03, 0x00, 0x00, 0x00, 0x0A]
        var crc: UInt16 = 0xFFFF
        for byte in frame {
            crc ^= UInt16(byte)
            for _ in 0..<8 {
                if crc & 0x0001 != 0 { crc = (crc >> 1) ^ 0xA001 } else { crc >>= 1 }
            }
        }
        return Data(frame + [UInt8(crc & 0xFF), UInt8(crc >> 8)])
    }

    /// AT command with STX/ETX binary framing.
    static var atCommandFramed: Data {
        Data([0x02]) + Data("AT+CMGR=1\r".utf8) + Data([0x03])
    }
}
