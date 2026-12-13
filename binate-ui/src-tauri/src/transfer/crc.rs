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

/// Property tests (gh #317): both CRCs against an independent bit-serial
/// reference, and the residue identities receivers rely on.
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::test_rng::{check, hex, reference_crc};

    #[test]
    fn prop_crc16_xmodem_matches_reference() {
        check("prop_crc16_xmodem_matches_reference", 300, |rng| {
            let len = rng.len_upto(1100);
            let data = rng.bytes(len);
            let want = reference_crc(16, 0x1021, 0, false, 0, &data) as u16;
            assert_eq!(crc16_xmodem(&data), want, "data: {}", hex(&data));
        });
    }

    #[test]
    fn prop_crc32_matches_reference() {
        check("prop_crc32_matches_reference", 300, |rng| {
            let len = rng.len_upto(1100);
            let data = rng.bytes(len);
            let want = reference_crc(32, 0x04C1_1DB7, 0xFFFF_FFFF, true, 0xFFFF_FFFF, &data);
            assert_eq!(crc32(&data) as u64, want, "data: {}", hex(&data));
        });
    }

    #[test]
    fn prop_crc_residues() {
        check("prop_crc_residues", 300, |rng| {
            let len = rng.len_upto(600);
            let data = rng.bytes(len);
            // CRC-16/XMODEM appended big-endian (the X/YMODEM wire order) leaves 0.
            let mut framed = data.clone();
            framed.extend_from_slice(&crc16_xmodem(&data).to_be_bytes());
            assert_eq!(crc16_xmodem(&framed), 0, "data: {}", hex(&data));
            // CRC-32 appended little-endian (ZMODEM's order) leaves the fixed
            // CRC-32 residue.
            let mut framed = data.clone();
            framed.extend_from_slice(&crc32(&data).to_le_bytes());
            assert_eq!(crc32(&framed), 0x2144_DF1C, "data: {}", hex(&data));
        });
    }
}
