//! In-memory Modbus server data store.
//!
//! Four independent 16-bit-addressable stores per Modbus convention:
//!   * Holding registers (read/write, 16-bit words) — FC03 read, FC06/FC10 write
//!   * Input registers   (read-only, 16-bit words)  — FC04 read
//!   * Coils             (read/write, 1-bit)        — FC01 read, FC05/FC0F write
//!   * Discrete inputs   (read-only, 1-bit)          — FC02 read
//!
//! Uses a fixed 65536-element backing for each so any 0..=0xFFFF address is
//! valid to address. Out-of-range addresses (address + quantity > 0x10000)
//! produce Illegal Data Address exceptions at the dispatcher layer.

use std::sync::{Arc, Mutex};

pub const ADDRESS_SPACE: usize = 0x10000;

/// Handle to the server's data stores. Cheap to clone (shares underlying
/// locks), so each connection handler thread holds its own `DataTable`.
#[derive(Clone)]
pub struct DataTable {
    inner: Arc<Mutex<DataTableInner>>,
}

struct DataTableInner {
    holding: Vec<u16>,
    input: Vec<u16>,
    coils: Vec<bool>,
    discrete: Vec<bool>,
}

impl Default for DataTable {
    fn default() -> Self {
        Self::new()
    }
}

impl DataTable {
    /// A fresh table with every address zero/false.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(DataTableInner {
                holding: vec![0u16; ADDRESS_SPACE],
                input: vec![0u16; ADDRESS_SPACE],
                coils: vec![false; ADDRESS_SPACE],
                discrete: vec![false; ADDRESS_SPACE],
            })),
        }
    }

    // ── Reads (all bounds-checked; return None on out-of-range) ─────────────

    pub fn read_holding(&self, start: u16, count: u16) -> Option<Vec<u16>> {
        let s = start as usize;
        let n = count as usize;
        if s + n > ADDRESS_SPACE {
            return None;
        }
        let inner = self.inner.lock().unwrap();
        Some(inner.holding[s..s + n].to_vec())
    }

    pub fn read_input(&self, start: u16, count: u16) -> Option<Vec<u16>> {
        let s = start as usize;
        let n = count as usize;
        if s + n > ADDRESS_SPACE {
            return None;
        }
        let inner = self.inner.lock().unwrap();
        Some(inner.input[s..s + n].to_vec())
    }

    pub fn read_coils(&self, start: u16, count: u16) -> Option<Vec<bool>> {
        let s = start as usize;
        let n = count as usize;
        if s + n > ADDRESS_SPACE {
            return None;
        }
        let inner = self.inner.lock().unwrap();
        Some(inner.coils[s..s + n].to_vec())
    }

    pub fn read_discrete(&self, start: u16, count: u16) -> Option<Vec<bool>> {
        let s = start as usize;
        let n = count as usize;
        if s + n > ADDRESS_SPACE {
            return None;
        }
        let inner = self.inner.lock().unwrap();
        Some(inner.discrete[s..s + n].to_vec())
    }

    // ── Writes (false = out-of-range) ───────────────────────────────────────

    pub fn write_holding(&self, start: u16, values: &[u16]) -> bool {
        let s = start as usize;
        if s + values.len() > ADDRESS_SPACE {
            return false;
        }
        let mut inner = self.inner.lock().unwrap();
        inner.holding[s..s + values.len()].copy_from_slice(values);
        true
    }

    pub fn write_coils(&self, start: u16, values: &[bool]) -> bool {
        let s = start as usize;
        if s + values.len() > ADDRESS_SPACE {
            return false;
        }
        let mut inner = self.inner.lock().unwrap();
        inner.coils[s..s + values.len()].copy_from_slice(values);
        true
    }

    // ── Test-side seeding helpers ───────────────────────────────────────────

    /// Bulk-set input registers (FC04 read-only from the wire — this helper
    /// is how the simulator's owner pre-seeds values). Returns false if the
    /// range is out of bounds.
    pub fn seed_input(&self, start: u16, values: &[u16]) -> bool {
        let s = start as usize;
        if s + values.len() > ADDRESS_SPACE {
            return false;
        }
        let mut inner = self.inner.lock().unwrap();
        inner.input[s..s + values.len()].copy_from_slice(values);
        true
    }

    /// Bulk-set discrete inputs (FC02 read-only from the wire).
    pub fn seed_discrete(&self, start: u16, values: &[bool]) -> bool {
        let s = start as usize;
        if s + values.len() > ADDRESS_SPACE {
            return false;
        }
        let mut inner = self.inner.lock().unwrap();
        inner.discrete[s..s + values.len()].copy_from_slice(values);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_table_is_zero_filled() {
        let t = DataTable::new();
        assert_eq!(t.read_holding(0, 5).unwrap(), vec![0, 0, 0, 0, 0]);
        assert_eq!(t.read_input(0, 5).unwrap(), vec![0, 0, 0, 0, 0]);
        assert_eq!(
            t.read_coils(0, 5).unwrap(),
            vec![false, false, false, false, false]
        );
        assert_eq!(
            t.read_discrete(0, 5).unwrap(),
            vec![false, false, false, false, false]
        );
    }

    #[test]
    fn test_write_and_read_back_holding() {
        let t = DataTable::new();
        assert!(t.write_holding(100, &[0x1234, 0x5678, 0xABCD]));
        assert_eq!(t.read_holding(100, 3).unwrap(), vec![0x1234, 0x5678, 0xABCD]);
        // Neighbours still zero.
        assert_eq!(t.read_holding(99, 1).unwrap(), vec![0]);
        assert_eq!(t.read_holding(103, 1).unwrap(), vec![0]);
    }

    #[test]
    fn test_write_and_read_back_coils() {
        let t = DataTable::new();
        assert!(t.write_coils(200, &[true, false, true, true]));
        assert_eq!(
            t.read_coils(200, 4).unwrap(),
            vec![true, false, true, true]
        );
    }

    #[test]
    fn test_read_out_of_range_returns_none() {
        let t = DataTable::new();
        // start + count overflows the 16-bit address space.
        assert_eq!(t.read_holding(0xFFFE, 10), None);
        assert_eq!(t.read_input(0xFFFF, 2), None);
        assert_eq!(t.read_coils(0xFFFE, 10), None);
        assert_eq!(t.read_discrete(0xFFFF, 2), None);
    }

    #[test]
    fn test_write_out_of_range_returns_false() {
        let t = DataTable::new();
        assert!(!t.write_holding(0xFFFF, &[1, 2, 3]));
        assert!(!t.write_coils(0xFFFD, &[true; 10]));
        // State unchanged.
        assert_eq!(t.read_holding(0xFFFF, 1).unwrap(), vec![0]);
    }

    #[test]
    fn test_max_address_edge_case_read_is_valid() {
        let t = DataTable::new();
        // Addressing the very last cell works.
        assert!(t.write_holding(0xFFFF, &[0xDEAD]));
        assert_eq!(t.read_holding(0xFFFF, 1).unwrap(), vec![0xDEAD]);
    }

    #[test]
    fn test_seed_input_and_discrete() {
        let t = DataTable::new();
        assert!(t.seed_input(0, &[11, 22, 33]));
        assert!(t.seed_discrete(0, &[true, false, true]));
        assert_eq!(t.read_input(0, 3).unwrap(), vec![11, 22, 33]);
        assert_eq!(t.read_discrete(0, 3).unwrap(), vec![true, false, true]);
    }

    #[test]
    fn test_clone_shares_backing_store() {
        let a = DataTable::new();
        let b = a.clone();
        a.write_holding(0, &[42]);
        assert_eq!(b.read_holding(0, 1).unwrap(), vec![42]);
    }
}
