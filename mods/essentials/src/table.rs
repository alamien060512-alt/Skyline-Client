//! A string-keyed table for the frame path, where each step of an ordered lookup costs fuel.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// Values by name, in no order.
pub type Table<V> = HashMap<String, V, BuildHasherDefault<Fnv>>;

/// 32-bit FNV-1a: short and deterministic. Keys come from this mod and the server's own text,
/// and every table is bounded, so collisions cannot grow into more than a slow frame.
#[derive(Debug)]
pub struct Fnv(u32);

impl Default for Fnv {
    fn default() -> Self {
        Self(0x811c_9dc5)
    }
}

impl Hasher for Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u32::from(*byte)).wrapping_mul(0x0100_0193);
        }
    }

    /// Spreads the hash over both halves; the table reads its tag from the top bits.
    fn finish(&self) -> u64 {
        u64::from(self.0) << 32 | u64::from(self.0)
    }
}
