//! `java.util.Random`。JDK の Javadoc で決められた計算式を使い、同じシード値から同じ数列を作る。

const MULTIPLIER: u64 = 0x5_DEEC_E66D;
const MASK: u64 = (1 << 48) - 1;

#[derive(Debug, Clone)]
pub struct JavaRandom {
    seed: u64,
    next_gaussian: Option<f64>,
}

/// `ints` / `longs` / `doubles` が作る値の種類と範囲
#[derive(Debug, Clone, Copy)]
pub enum RandomKind {
    Int(Option<(i32, i32)>),
    Long(Option<(i64, i64)>),
    Double(Option<(f64, f64)>),
}

impl JavaRandom {
    pub fn new(seed: i64) -> Self {
        let mut r = Self { seed: 0, next_gaussian: None };
        r.set_seed(seed);
        r
    }

    pub fn set_seed(&mut self, seed: i64) {
        self.seed = (seed as u64 ^ MULTIPLIER) & MASK;
        self.next_gaussian = None;
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.seed = self.seed.wrapping_mul(MULTIPLIER).wrapping_add(0xB) & MASK;
        (self.seed >> (48 - bits)) as i32
    }

    pub fn next_int(&mut self) -> i32 {
        self.next(32)
    }

    /// `nextInt(bound)`。`bound` は正の値
    pub fn next_int_bound(&mut self, bound: i32) -> i32 {
        let mut u = self.next(31);
        let m = bound - 1;
        if bound & m == 0 {
            return ((bound as i64 * u as i64) >> 31) as i32;
        }
        loop {
            let r = u % bound;
            if u.wrapping_sub(r).wrapping_add(m) >= 0 {
                return r;
            }
            u = self.next(31);
        }
    }

    /// `nextInt(origin, bound)`。`origin < bound`
    pub fn next_int_range(&mut self, origin: i32, bound: i32) -> i32 {
        let mut r = self.next_int();
        let n = bound.wrapping_sub(origin);
        let m = n.wrapping_sub(1);
        if n & m == 0 {
            return (r & m).wrapping_add(origin);
        }
        if n > 0 {
            let mut u = ((r as u32) >> 1) as i32;
            loop {
                r = u % n;
                if u.wrapping_add(m).wrapping_sub(r) >= 0 {
                    return r + origin;
                }
                u = ((self.next_int() as u32) >> 1) as i32;
            }
        }
        while r < origin || r >= bound {
            r = self.next_int();
        }
        r
    }

    pub fn next_long(&mut self) -> i64 {
        let hi = (self.next(32) as i64) << 32;
        hi.wrapping_add(self.next(32) as i64)
    }

    /// `nextLong(origin, bound)`。`origin < bound`
    pub fn next_long_range(&mut self, origin: i64, bound: i64) -> i64 {
        let mut r = self.next_long();
        let n = bound.wrapping_sub(origin);
        let m = n.wrapping_sub(1);
        if n & m == 0 {
            return (r & m).wrapping_add(origin);
        }
        if n > 0 {
            let mut u = ((r as u64) >> 1) as i64;
            loop {
                r = u % n;
                if u.wrapping_add(m).wrapping_sub(r) >= 0 {
                    return r + origin;
                }
                u = ((self.next_long() as u64) >> 1) as i64;
            }
        }
        while r < origin || r >= bound {
            r = self.next_long();
        }
        r
    }

    pub fn next_boolean(&mut self) -> bool {
        self.next(1) != 0
    }

    pub fn next_float(&mut self) -> f32 {
        self.next(24) as f32 / (1 << 24) as f32
    }

    pub fn next_double(&mut self) -> f64 {
        let hi = (self.next(26) as i64) << 27;
        (hi + self.next(27) as i64) as f64 / (1i64 << 53) as f64
    }

    /// `nextDouble(origin, bound)`。`origin < bound`
    pub fn next_double_range(&mut self, origin: f64, bound: f64) -> f64 {
        let r = self.next_double() * (bound - origin) + origin;
        if r >= bound { bound.next_down() } else { r }
    }

    pub fn next_gaussian(&mut self) -> f64 {
        if let Some(g) = self.next_gaussian.take() {
            return g;
        }
        loop {
            let v1 = 2.0 * self.next_double() - 1.0;
            let v2 = 2.0 * self.next_double() - 1.0;
            let s = v1 * v1 + v2 * v2;
            if s < 1.0 && s != 0.0 {
                let multiplier = (-2.0 * s.ln() / s).sqrt();
                self.next_gaussian = Some(v2 * multiplier);
                return v1 * multiplier;
            }
        }
    }
}
