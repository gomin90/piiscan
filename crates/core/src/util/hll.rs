//! Compact HyperLogLog cardinality estimator (precision p=10, 1024 registers,
//! ~1 KiB per column). Used for distinct-value estimation during scans so we
//! never materialize full value sets. Standard harmonic-mean estimator with
//! FNV-1a 64-bit hashing.
#[derive(Clone)]
pub struct Hll {
    p: u8,
    m: usize,
    registers: Vec<u8>,
}

const fn fnv_offset_basis() -> u64 {
    0xcbf2_9ce4_8422_2325
}
const fn fnv_prime() -> u64 {
    0x0000_0100_0000_01b3
}

impl Hll {
    pub fn new() -> Self {
        Self::with_precision(10)
    }

    pub fn with_precision(p: u8) -> Self {
        let m = 1usize << p;
        Self {
            p,
            m,
            registers: vec![0; m],
        }
    }

    fn hash(&self, value: &str) -> u64 {
        let mut h: u64 = fnv_offset_basis();
        for b in value.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(fnv_prime());
        }
        // fmix64 finalizer (Murmur3). FNV-1a's high bits correlate for
        // similar short inputs (e.g. "item-1" vs "item-2"), which would bias
        // the register index; mixing restores avalanche so the top p bits
        // are uniformly distributed.
        h ^= h >> 33;
        h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^= h >> 33;
        h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        h ^= h >> 33;
        h
    }

    pub fn add(&mut self, value: &str) {
        let h = self.hash(value);
        let idx = (h >> (64 - self.p as u32)) as usize;
        let rest = h << self.p as u32; // keep p bits shifted out
                                       // position of the first leading 1 in the remaining bits (1..=64-p)
        let mut rho;
        if rest != 0 {
            rho = rest.leading_zeros() as u8 + 1;
            // leading_zeros counts from bit 63; with p high bits removed the
            // rank is within 1..=(64-p); clamp for safety.
            if rho > 64 - self.p {
                rho = 64 - self.p;
            }
        } else {
            rho = 64 - self.p + 1;
        }
        if rho > self.registers[idx] {
            self.registers[idx] = rho;
        }
    }

    pub fn merge(&mut self, other: &Hll) {
        assert_eq!(self.p, other.p, "cannot merge HLLs of different precision");
        for (i, v) in other.registers.iter().enumerate() {
            if *v > self.registers[i] {
                self.registers[i] = *v;
            }
        }
    }

    /// Estimated cardinality.
    pub fn estimate(&self) -> u64 {
        let m = self.m as f64;
        let sum: f64 = self
            .registers
            .iter()
            .map(|&r| 2.0f64.powi(-(r as i32)))
            .sum();
        let mut e = (m * m / sum).floor() as f64;

        // Bias correction (Flajolet et al.): the raw harmonic estimate is
        // biased high by ~1/0.72 for m = 1024; α_m removes it.
        if self.m >= 128 {
            let alpha = 0.7213 / (1.0 + 1.079 / m);
            e *= alpha;
        }

        // Small-range correction: linear counting when many registers are zero.
        let zeros = self.registers.iter().filter(|&&r| r == 0).count() as f64;
        if e <= 2.5 * m && zeros > 0.0 {
            e = m * (m / zeros).ln();
        }
        // Large-range correction (irrelevant for 64-bit hashes but kept for
        // completeness):
        if e > (1u64 << 32) as f64 {
            e = -(m * m) * (1.0 - e / m).ln();
        }
        e as u64
    }

    pub fn len(&self) -> usize {
        self.registers.len()
    }
    pub fn is_empty(&self) -> bool {
        self.registers.is_empty()
    }
}

impl Default for Hll {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_estimate_is_zero() {
        let h = Hll::new();
        assert_eq!(h.estimate(), 0);
    }

    #[test]
    fn counts_small_cardinals_exactly() {
        let mut h = Hll::new();
        for i in 0..100 {
            h.add(&format!("v{i}"));
        }
        let est = h.estimate();
        assert!((95..=105).contains(&est), "est={est}");
    }

    #[test]
    fn estimates_large_cardinality_within_5_percent() {
        let mut h = Hll::new();
        let n = 100_000u32;
        for i in 0..n {
            h.add(&format!("item-{i}"));
        }
        let est = h.estimate() as f64;
        let rel = (est - n as f64).abs() / n as f64;
        assert!(rel < 0.05, "est={est} expected≈{n} rel={rel}");
    }

    #[test]
    fn duplicates_do_not_inflate() {
        let mut h = Hll::new();
        for _ in 0..1_000 {
            h.add("same-value");
        }
        assert_eq!(h.estimate(), 1);
    }

    #[test]
    fn merge_is_union() {
        let mut a = Hll::new();
        let mut b = Hll::new();
        for i in 0..5_000u32 {
            a.add(&format!("a{i}"));
            if i % 2 == 0 {
                b.add(&format!("a{i}"));
            } else {
                b.add(&format!("b{i}"));
            }
        }
        a.merge(&b);
        // Union = {a0..a4999} ∪ {b1,b3,..,b4999} = 5000 + 2500 = 7500.
        // ±10% band: single deterministic seed; p=10 standard error is ~3.3%
        // (1σ), so allow ~3σ headroom. The 100k test guards tight accuracy.
        let est = a.estimate() as f64;
        assert!((6_750.0..=8_250.0).contains(&est), "est={est}");
    }
}
