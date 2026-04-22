//! CRC computation for file transfer protocols.
//!
//! - `crc16_xmodem`: CRC-16/CCITT (polynomial 0x1021, init 0x0000) — used by XMODEM-CRC, YMODEM, ZMODEM headers
//! - `crc32`: CRC-32 (polynomial 0xEDB88320, init 0xFFFFFFFF) — used by ZMODEM data frames

/// CRC-16-CCITT: polynomial 0x1021, init 0x0000.
/// Also known as CRC-16/XMODEM.
pub fn crc16_xmodem(data: &[u8]) -> u16 {
    let mut crc: u16 = 0x0000;
    for &byte in data {
        crc ^= (byte as u16) << 8;
        for _ in 0..8 {
            if crc & 0x8000 != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

/// CRC-32: polynomial 0xEDB88320 (reflected), init 0xFFFFFFFF, final XOR 0xFFFFFFFF.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFFFFFF;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB88320;
            } else {
                crc >>= 1;
            }
        }
    }
    crc ^ 0xFFFFFFFF
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- CRC-16 tests (ported from TransferCRCTests.swift) ----

    #[test]
    fn test_crc16_standard() {
        // Standard test vector: "123456789" -> 0x31C3
        let data = b"123456789";
        assert_eq!(crc16_xmodem(data), 0x31C3);
    }

    #[test]
    fn test_crc16_empty() {
        assert_eq!(crc16_xmodem(&[]), 0x0000);
    }

    #[test]
    fn test_crc16_single_zero() {
        assert_eq!(crc16_xmodem(&[0x00]), 0x0000);
    }

    #[test]
    fn test_crc16_single_byte() {
        // 'A' should produce a non-zero CRC
        let crc = crc16_xmodem(&[0x41]);
        assert_ne!(crc, 0);
    }

    #[test]
    fn test_crc16_full_block_128() {
        let data = vec![0xFF; 128];
        let crc = crc16_xmodem(&data);
        // Deterministic
        assert_eq!(crc16_xmodem(&data), crc);
        assert_ne!(crc, 0);
    }

    #[test]
    fn test_crc16_full_block_1024() {
        let data: Vec<u8> = (0..1024).map(|i| (i % 256) as u8).collect();
        let crc = crc16_xmodem(&data);
        assert_eq!(crc16_xmodem(&data), crc);
    }

    #[test]
    fn test_crc16_different_data_produces_different_crc() {
        let crc1 = crc16_xmodem(b"Hello");
        let crc2 = crc16_xmodem(b"World");
        assert_ne!(crc1, crc2);
    }

    // ---- CRC-32 tests (ported from TransferCRCTests.swift) ----

    #[test]
    fn test_crc32_standard() {
        // Standard test vector: "123456789" -> 0xCBF43926
        let data = b"123456789";
        assert_eq!(crc32(data), 0xCBF43926);
    }

    #[test]
    fn test_crc32_empty() {
        assert_eq!(crc32(&[]), 0x00000000);
    }

    #[test]
    fn test_crc32_single_byte() {
        // CRC-32 of 0x00: 0xD202EF8D
        assert_eq!(crc32(&[0x00]), 0xD202EF8D);
    }

    #[test]
    fn test_crc32_different_data_produces_different_crc() {
        let crc1 = crc32(b"Hello");
        let crc2 = crc32(b"World");
        assert_ne!(crc1, crc2);
    }

    #[test]
    fn test_crc32_deterministic() {
        let data: Vec<u8> = (0..256).map(|i| i as u8).collect();
        let crc1 = crc32(&data);
        let crc2 = crc32(&data);
        assert_eq!(crc1, crc2);
    }
}
