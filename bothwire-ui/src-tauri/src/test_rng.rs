//! Seeded property-test harness (gh #317).
//!
//! Bothwire's parsers eat bytes from devices that can send anything — line noise
//! at the wrong baud, half a frame at connect, a reset mid-transfer. The
//! properties built on this module feed them seeded random input and check that
//! they never panic, that they decode the same frames however the input is
//! chunked, and that encoders and decoders round-trip.
//!
//! No dependency: a SplitMix64 generator plus a small runner. Shrinking is the
//! one thing given up against `proptest`; in exchange every failure prints the
//! seed of the failing case, and the case replays exactly:
//!
//! ```text
//! BOTHWIRE_PROP_SEED=<seed> cargo test <property_name>
//! ```
//!
//! `BOTHWIRE_PROP_CASES=<n>` multiplies every property's case count by `n`, for a
//! longer nightly run (`BOTHWIRE_PROP_CASES=100 cargo test prop_`). Case seeds are
//! derived from the property name and the case index, so a plain `cargo test` is
//! deterministic run to run and a scaled run explores new seeds after the
//! default ones.
//!
//! A property is a closure that takes the case's [`Rng`] and panics (usually via
//! `assert!`) when the property does not hold. Put what the failure needs into
//! the assert message — [`hex`] formats an input for that.

#![cfg(test)]

use std::panic::{self, AssertUnwindSafe};

/// SplitMix64: tiny, fast, and statistically fine for test input.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        mix(self.0)
    }

    /// Uniform in `0..n`. `n` must be non-zero.
    pub fn below(&mut self, n: usize) -> usize {
        assert!(n > 0, "Rng::below(0)");
        // Modulo bias is irrelevant at the sizes tests use.
        (self.next_u64() % n as u64) as usize
    }

    /// Uniform in `lo..=hi`.
    pub fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.below(hi - lo + 1)
    }

    /// True with probability `1/n`.
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    pub fn bool(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }

    pub fn byte(&mut self) -> u8 {
        self.next_u64() as u8
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }

    /// `len` uniformly random bytes.
    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.byte()).collect()
    }

    /// A length in `0..=max`, skewed towards short values (an empty or one-byte
    /// input is where off-by-one bugs live).
    pub fn len_upto(&mut self, max: usize) -> usize {
        match self.below(4) {
            0 => self.below(max.min(4) + 1),
            1 => self.below(max.min(32) + 1),
            _ => self.below(max + 1),
        }
    }

    /// Random bytes biased towards `favourites` (the framing bytes a parser
    /// branches on), so a random stream actually reaches the parser's deeper
    /// states instead of being discarded as garbage at the first check.
    pub fn bytes_biased(&mut self, len: usize, favourites: &[u8]) -> Vec<u8> {
        (0..len)
            .map(|_| {
                if !favourites.is_empty() && self.bool() {
                    *self.pick(favourites)
                } else {
                    self.byte()
                }
            })
            .collect()
    }

    /// Damage `data` in place: flip, insert, delete, duplicate or truncate.
    pub fn mutate(&mut self, data: &mut Vec<u8>) {
        for _ in 0..self.range(1, 3) {
            match self.below(5) {
                0 if !data.is_empty() => {
                    let i = self.below(data.len());
                    data[i] ^= 1 << self.below(8);
                }
                1 => {
                    let i = self.below(data.len() + 1);
                    let b = self.byte();
                    data.insert(i, b);
                }
                2 if !data.is_empty() => {
                    let i = self.below(data.len());
                    data.remove(i);
                }
                3 if !data.is_empty() => {
                    let i = self.below(data.len());
                    let b = data[i];
                    data.insert(i, b);
                }
                4 => {
                    let n = self.below(data.len() + 1);
                    data.truncate(n);
                }
                _ => {}
            }
        }
    }

    /// Split `data` into the reads a serial port might deliver it as: whole,
    /// byte by byte, or at random boundaries (empty reads included).
    pub fn chunks<'a>(&mut self, data: &'a [u8]) -> Vec<&'a [u8]> {
        match self.below(4) {
            0 => vec![data],
            1 => data.chunks(1).collect(),
            _ => split_random(self, data),
        }
    }

    /// Split at random boundaries only (the case `chunks` covers half the time).
    pub fn random_chunks<'a>(&mut self, data: &'a [u8]) -> Vec<&'a [u8]> {
        split_random(self, data)
    }
}

fn split_random<'a>(rng: &mut Rng, data: &'a [u8]) -> Vec<&'a [u8]> {
    let max = rng.pick(&[2usize, 8, 64, 512]).to_owned();
    let mut out = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        let n = rng.below(max + 1).min(rest.len());
        let (head, tail) = rest.split_at(n);
        out.push(head);
        rest = tail;
    }
    out
}

/// The SplitMix64 finaliser, also used to derive per-case seeds.
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// FNV-1a, so each property gets its own seed sequence.
fn name_hash(name: &str) -> u64 {
    name.bytes().fold(0xCBF2_9CE4_8422_2325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x0100_0000_01B3)
    })
}

fn parse_u64(s: &str) -> Option<u64> {
    let s = s.trim();
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => s.parse().ok(),
    }
}

fn env_u64(var: &str) -> Option<u64> {
    let raw = std::env::var(var).ok()?;
    match parse_u64(&raw) {
        Some(v) => Some(v),
        None => panic!("{var}={raw:?} is not a number"),
    }
}

/// Run `property` for `cases` seeded cases (times `BOTHWIRE_PROP_CASES`), or for
/// exactly the one seed in `BOTHWIRE_PROP_SEED`. On the first failing case, panic
/// with the property name, the seed and the command that replays it.
///
/// `name` should be the test function's name, so the printed replay command
/// selects it.
pub fn check<F>(name: &str, cases: usize, property: F)
where
    F: Fn(&mut Rng),
{
    let seeds: Vec<u64> = match env_u64("BOTHWIRE_PROP_SEED") {
        Some(seed) => vec![seed],
        None => {
            let scale = env_u64("BOTHWIRE_PROP_CASES").unwrap_or(1).max(1) as usize;
            let base = name_hash(name);
            (0..cases * scale)
                .map(|i| mix(base ^ mix(i as u64)))
                .collect()
        }
    };
    let total = seeds.len();
    for (i, seed) in seeds.into_iter().enumerate() {
        let mut rng = Rng::new(seed);
        let outcome = panic::catch_unwind(AssertUnwindSafe(|| property(&mut rng)));
        if let Err(cause) = outcome {
            let cause = cause
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| cause.downcast_ref::<&str>().copied())
                .unwrap_or("<non-string panic payload>");
            panic!(
                "property `{name}` failed on case {n} of {total}, seed {seed}\n  \
                 replay: BOTHWIRE_PROP_SEED={seed} cargo test {name}\n  \
                 cause: {cause}",
                n = i + 1,
            );
        }
    }
}

/// Bit-serial reference CRC in the Rocksoft/"catalogue" parameterisation, as
/// an independent oracle for the table-free byte-wise CRCs in the crate. It
/// feeds the message one bit at a time, MSB first, into a non-reflected shift
/// register and handles reflection by reversing bits on the way in and out —
/// a different formulation from the production code, so a shared mistake is
/// unlikely. `width` is at most 32.
pub fn reference_crc(
    width: u32,
    poly: u64,
    init: u64,
    reflect: bool,
    xorout: u64,
    data: &[u8],
) -> u64 {
    let mask = (1u64 << width) - 1;
    let top = 1u64 << (width - 1);
    let mut crc = init & mask;
    for &byte in data {
        let byte = if reflect { byte.reverse_bits() } else { byte };
        for i in (0..8).rev() {
            let feedback = (crc & top != 0) ^ ((byte >> i) & 1 == 1);
            crc = (crc << 1) & mask;
            if feedback {
                crc ^= poly;
            }
        }
    }
    if reflect {
        crc = crc.reverse_bits() >> (64 - width);
    }
    (crc ^ xorout) & mask
}

/// Space-separated upper-case hex, cut at 256 bytes, for assert messages.
pub fn hex(data: &[u8]) -> String {
    const MAX: usize = 256;
    let mut s = data
        .iter()
        .take(MAX)
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    if data.len() > MAX {
        s.push_str(&format!(" … ({} bytes)", data.len()));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_stream() {
        let a: Vec<u64> = {
            let mut r = Rng::new(42);
            (0..8).map(|_| r.next_u64()).collect()
        };
        let mut r = Rng::new(42);
        let b: Vec<u64> = (0..8).map(|_| r.next_u64()).collect();
        assert_eq!(a, b);
        assert_ne!(a[0], a[1]);
    }

    #[test]
    fn chunks_reassemble() {
        check("chunks_reassemble", 200, |rng| {
            let len = rng.len_upto(2000);
            let data = rng.bytes(len);
            let parts = rng.chunks(&data);
            assert_eq!(parts.concat(), data);
        });
    }

    #[test]
    fn range_is_inclusive_and_bounded() {
        let mut r = Rng::new(7);
        let mut seen = [false; 3];
        for _ in 0..200 {
            let v = r.range(5, 7);
            assert!((5..=7).contains(&v));
            seen[v - 5] = true;
        }
        assert_eq!(seen, [true; 3]);
    }

    #[test]
    fn reference_crc_matches_catalogue_check_values() {
        let msg = b"123456789";
        // CRC-16/XMODEM, CRC-16/MODBUS, CRC-32/ISO-HDLC check values.
        assert_eq!(reference_crc(16, 0x1021, 0, false, 0, msg), 0x31C3);
        assert_eq!(reference_crc(16, 0x8005, 0xFFFF, true, 0, msg), 0x4B37);
        assert_eq!(
            reference_crc(32, 0x04C1_1DB7, 0xFFFF_FFFF, true, 0xFFFF_FFFF, msg),
            0xCBF4_3926
        );
    }

    #[test]
    fn parses_decimal_and_hex_seeds() {
        assert_eq!(parse_u64("123"), Some(123));
        assert_eq!(parse_u64("0xff"), Some(255));
        assert_eq!(parse_u64(" 0XFF "), Some(255));
        assert_eq!(parse_u64("nope"), None);
    }

    #[test]
    fn failure_reports_seed_and_replay_command() {
        if std::env::var("BOTHWIRE_PROP_SEED").is_ok() {
            return; // a replay pins every property to one seed; this one would pass it
        }
        let err = panic::catch_unwind(|| {
            check("always_fails", 3, |rng| {
                let v = rng.next_u64();
                assert_eq!(v, 0, "value was {v}");
            })
        })
        .unwrap_err();
        let msg = err.downcast_ref::<String>().unwrap();
        assert!(msg.contains("property `always_fails` failed on case 1 of 3"));
        assert!(msg.contains("replay: BOTHWIRE_PROP_SEED="));
        assert!(msg.contains("cargo test always_fails"));
        assert!(msg.contains("value was"));

        // The printed seed reproduces the failing case's first draw exactly.
        let seed: u64 = msg
            .split("seed ")
            .nth(1)
            .and_then(|s| s.split_whitespace().next())
            .and_then(|s| s.parse().ok())
            .unwrap();
        let first_draw = Rng::new(seed).next_u64();
        assert!(msg.contains(&format!("value was {first_draw}")));
    }
}
