import Foundation

/// Shared CRC utilities for YMODEM and ZMODEM file transfer protocols.
struct TransferCRC {
    /// CRC-16-CCITT: polynomial 0x1021, init 0x0000.
    /// Used by YMODEM and ZMODEM for block/header CRC validation.
    static func crc16(_ data: Data) -> UInt16 {
        var crc: UInt16 = 0x0000
        for byte in data {
            crc ^= UInt16(byte) << 8
            for _ in 0..<8 {
                if crc & 0x8000 != 0 {
                    crc = (crc << 1) ^ 0x1021
                } else {
                    crc = crc << 1
                }
            }
        }
        return crc
    }

    /// CRC-32: polynomial 0xEDB88320 (reflected), init 0xFFFFFFFF, final XOR 0xFFFFFFFF.
    /// Used by ZMODEM for frame CRC validation.
    static func crc32(_ data: Data) -> UInt32 {
        var crc: UInt32 = 0xFFFFFFFF
        for byte in data {
            crc ^= UInt32(byte)
            for _ in 0..<8 {
                if crc & 1 != 0 {
                    crc = (crc >> 1) ^ 0xEDB88320
                } else {
                    crc = crc >> 1
                }
            }
        }
        return crc ^ 0xFFFFFFFF
    }
}
