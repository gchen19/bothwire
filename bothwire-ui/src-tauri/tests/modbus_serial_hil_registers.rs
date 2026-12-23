//! Tier-3.5 Modbus register-interpretation HIL suite — write a known 32-bit bit
//! pattern across two holding registers over the real RS485 wire, read it back,
//! and confirm both the raw round-trip and the word-order-aware interpretation
//! (`format_u32`). Covers `docs/dev/ModbusTestMatrix.md` §8.2 end-to-end.
//!
//! The pure interpretation logic is unit-tested in `src/modbus/client.rs`; this
//! suite proves the *wire path* (write → read across two registers) composes
//! with it — i.e. the high/low words survive the transport intact and assemble
//! into the intended Float32/Int32 value under the correct word order.
//!
//! All tests `#[ignore]`; run single-threaded (shared bus):
//!   cargo test --test modbus_serial_hil_registers -- --ignored --test-threads 1

mod common;

use app_lib::modbus::client::{format_u32, RegisterDataType, RegisterValue, WordOrder};
use common::hil::{rtu_client, LineParams, SerialServer, UNIT};

fn raws(regs: Vec<RegisterValue>) -> Vec<u16> {
    regs.into_iter().map(|r| r.raw_value).collect()
}

/// Split a 32-bit pattern into [high_word, low_word] (big-endian register order).
fn words(bits: u32) -> [u16; 2] {
    [(bits >> 16) as u16, (bits & 0xFFFF) as u16]
}

/// Write `bits` into two holding registers at `addr`, read them back, and assert
/// the raw words round-trip and `format_u32` interprets them as `expect_be`
/// under BigEndian — and that LittleEndian yields the word-swapped value (so the
/// word-order knob demonstrably matters on the wire).
fn check_u32(addr: u16, bits: u32, data_type: RegisterDataType, expect_be: &str) {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());

    let [hi, lo] = words(bits);
    client
        .write_multiple_registers(UNIT, addr, &[hi, lo])
        .expect("FC10 write 32-bit pattern");
    let back = raws(
        client
            .read_holding_registers(UNIT, addr, 2)
            .expect("FC03 read-back"),
    );
    assert_eq!(
        back,
        vec![hi, lo],
        "raw words must round-trip over the wire"
    );

    assert_eq!(
        format_u32(hi, lo, data_type, WordOrder::BigEndian),
        expect_be,
        "BigEndian interpretation of {:#010X}",
        bits
    );

    // LittleEndian assembles (low << 16) | high → the word-swapped pattern.
    let swapped = ((lo as u32) << 16) | (hi as u32);
    let expect_le = match data_type {
        RegisterDataType::Float32 => format!("{}", f32::from_bits(swapped)),
        RegisterDataType::Int32 => format!("{}", swapped as i32),
        RegisterDataType::Uint32 => format!("{}", swapped),
        _ => format!("0x{:08X}", swapped),
    };
    assert_eq!(
        format_u32(hi, lo, data_type, WordOrder::LittleEndian),
        expect_le,
        "LittleEndian must word-swap relative to BigEndian"
    );
}

#[test]
#[ignore]
fn float32_plus_one() {
    // +1.0 = 0x3F800000
    check_u32(
        40,
        0x3F80_0000,
        RegisterDataType::Float32,
        &format!("{}", 1.0f32),
    );
}

#[test]
#[ignore]
fn float32_minus_one() {
    // -1.0 = 0xBF800000
    check_u32(
        42,
        0xBF80_0000,
        RegisterDataType::Float32,
        &format!("{}", -1.0f32),
    );
}

#[test]
#[ignore]
fn float32_pi() {
    // Pi ≈ 0x40490FDB
    check_u32(
        44,
        0x4049_0FDB,
        RegisterDataType::Float32,
        &format!("{}", f32::from_bits(0x4049_0FDB)),
    );
}

#[test]
#[ignore]
fn float32_zero() {
    check_u32(
        46,
        0x0000_0000,
        RegisterDataType::Float32,
        &format!("{}", 0.0f32),
    );
}

#[test]
#[ignore]
fn int32_positive() {
    // 0x00012345 = 74565
    check_u32(48, 0x0001_2345, RegisterDataType::Int32, "74565");
}

#[test]
#[ignore]
fn int32_negative() {
    // 0xFFFFFFFE = -2 (two's complement)
    check_u32(50, 0xFFFF_FFFE, RegisterDataType::Int32, "-2");
}

#[test]
#[ignore]
fn uint32_large() {
    // 0xCAFEBABE = 3405691582
    check_u32(52, 0xCAFE_BABE, RegisterDataType::Uint32, "3405691582");
}
