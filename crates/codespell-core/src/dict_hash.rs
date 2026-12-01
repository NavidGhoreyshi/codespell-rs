//! Deterministic key hash shared by the build script and the runtime lookup.
//!
//! The build script generates a static open-addressed index from the same
//! dictionaries the binary ships; the runtime must hash keys identically or
//! every lookup would miss. FNV-1a plus a final avalanche is enough for a
//! table kept at <= 50% load, and needs no dependency.

#[must_use]
pub fn hash_key(key: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for b in key.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h
}

/// Initial open-addressing slot for `key` in a power-of-two table.
#[must_use]
pub fn slot(key: &str, len: usize) -> usize {
    debug_assert!(len.is_power_of_two());
    let mask = u64::try_from(len - 1).expect("table length fits in u64");
    usize::try_from(hash_key(key) & mask).expect("masked hash fits in usize")
}
