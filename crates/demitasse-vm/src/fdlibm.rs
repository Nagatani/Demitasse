//! `Math.sinh` などの計算。JDK が使う fdlibm の式に合わせ、最後の桁までそろえる。
//! `tanh` は、JDK の計算のしかたが CPU によって違うので、最後の桁が合わないことがある。

const LN2: f64 = std::f64::consts::LN_2;
const LN2_HI: f64 = 6.931_471_803_691_238e-1;
const LN2_LO: f64 = 1.908_214_929_270_587_7e-10;
/// これより大きいと、`exp` の結果が f64 に収まらない
const MAX_EXPONENT: f64 = 709.782_712_893_384;

/// `c[0] + x * (c[1] + x * (…))`
fn polynomial(x: f64, coefficients: &[f64]) -> f64 {
    coefficients.iter().rev().fold(0.0, |sum, c| c + x * sum)
}

/// 0.5 * ln 2 以上の数の `exp`
fn exp(x: f64) -> f64 {
    const P: [f64; 5] = [
        1.666_666_666_666_660_2e-1,
        -2.777_777_777_701_559_3e-3,
        6.613_756_321_437_934e-5,
        -1.653_390_220_546_525_2e-6,
        4.138_136_797_057_238_5e-8,
    ];
    let k = if x < 1.5 * LN2 { 1.0 } else { (std::f64::consts::LOG2_E * x + 0.5).trunc() };
    let (hi, lo) = (x - k * LN2_HI, k * LN2_LO);
    let r = hi - lo;
    let t = r * r;
    let c = r - t * polynomial(t, &P);
    let y = 1.0 - ((lo - (r * c) / (2.0 - c)) - hi);
    // 2^k が f64 に収まるように、2回に分けてかける
    y * 2f64.powi(k as i32 - 1) * 2.0
}

pub(crate) fn expm1(x: f64) -> f64 {
    const Q: [f64; 6] = [
        1.0,
        -3.333_333_333_333_313e-2,
        1.587_301_587_254_814_6e-3,
        -7.936_507_578_674_879e-5,
        4.008_217_827_329_362_4e-6,
        -2.010_992_181_836_243_7e-7,
    ];
    let a = x.abs();
    if x.is_nan() || a < 2f64.powi(-54) {
        return x;
    }
    if x > MAX_EXPONENT {
        return f64::INFINITY;
    }
    if x < -56.0 * LN2 {
        return -1.0;
    }
    let k = if a <= 0.5 * LN2 {
        0.0
    } else if a < 1.5 * LN2 {
        x.signum()
    } else {
        (std::f64::consts::LOG2_E * x + 0.5f64.copysign(x)).trunc()
    };
    let (hi, lo) = (x - k * LN2_HI, k * LN2_LO);
    let x = hi - lo;
    let c = (hi - x) - lo;
    let half = 0.5 * x;
    let square = x * half;
    let r = polynomial(square, &Q);
    let t = 3.0 - r * half;
    let e = square * ((r - t) / (6.0 - x * t));
    if k == 0.0 {
        return x - (x * e - square);
    }
    let e = (x * (e - c) - c) - square;
    let scale = |y: f64| y * 2f64.powi(k as i32 - 1) * 2.0;
    match k as i32 {
        -1 => 0.5 * (x - e) - 0.5,
        1 if x < -0.25 => -2.0 * (e - (x + 0.5)),
        1 => 1.0 + 2.0 * (x - e),
        k if k <= -2 || k > 56 => scale(1.0 - (e - x)) - 1.0,
        k if k < 20 => scale((1.0 - 2f64.powi(-k)) - (e - x)),
        k => scale((x - (e + 2f64.powi(-k))) + 1.0),
    }
}

pub(crate) fn log1p(x: f64) -> f64 {
    const L: [f64; 7] = [
        6.666_666_666_666_735e-1,
        3.999_999_999_940_942e-1,
        2.857_142_874_366_239e-1,
        2.222_219_843_214_978_4e-1,
        1.818_357_216_161_805e-1,
        1.531_383_769_920_937_3e-1,
        1.479_819_860_511_658_6e-1,
    ];
    if x.is_nan() || x == f64::INFINITY || x.abs() < 2f64.powi(-54) {
        return x;
    }
    if x <= -1.0 {
        return if x == -1.0 { f64::NEG_INFINITY } else { f64::NAN };
    }
    if x.abs() < 2f64.powi(-29) {
        return x - x * x * 0.5;
    }
    let (k, f, c) = if x > -0.2929 && x < 0.41422 {
        (0.0, x, 0.0)
    } else {
        let u = if x < 2f64.powi(53) { 1.0 + x } else { x };
        let bits = u.to_bits();
        let exponent = (bits >> 52) as i32 - 1023;
        let c = match exponent {
            _ if x >= 2f64.powi(53) => 0.0,
            1.. => (1.0 - (u - x)) / u,
            _ => (x - (u - 1.0)) / u,
        };
        // 仮数を [√2/2, √2) にそろえる
        let mantissa = bits & ((1 << 52) - 1);
        if mantissa >> 32 < 0x6a09e {
            (f64::from(exponent), f64::from_bits(mantissa | 1023 << 52) - 1.0, c)
        } else {
            (f64::from(exponent + 1), f64::from_bits(mantissa | 1022 << 52) - 1.0, c)
        }
    };
    let half = 0.5 * f * f;
    if f.abs() < 2f64.powi(-20) {
        let r = half * (1.0 - 0.666_666_666_666_666_6 * f);
        return if k == 0.0 { f - r } else { k * LN2_HI - ((r - (k * LN2_LO + c)) - f) };
    }
    let s = f / (2.0 + f);
    let z = s * s;
    let r = z * polynomial(z, &L);
    if k == 0.0 {
        return f - (half - s * (half + r));
    }
    k * LN2_HI - ((half - (s * (half + r) + (k * LN2_LO + c))) - f)
}

/// `sinh` と `cosh` の、22 以上の数での値
fn large(a: f64, half: f64) -> f64 {
    if a <= MAX_EXPONENT {
        return half * exp(a);
    }
    if a > 710.475_860_073_943_9 {
        return half * f64::INFINITY;
    }
    let w = exp(0.5 * a);
    half * w * w
}

pub(crate) fn sinh(x: f64) -> f64 {
    let (a, half) = (x.abs(), 0.5f64.copysign(x));
    if x.is_nan() || a < 2f64.powi(-28) {
        return x;
    }
    if a >= 22.0 {
        return large(a, half);
    }
    let t = expm1(a);
    if a < 1.0 { half * (2.0 * t - t * t / (t + 1.0)) } else { half * (t + t / (t + 1.0)) }
}

pub(crate) fn cosh(x: f64) -> f64 {
    let a = x.abs();
    if x.is_nan() {
        return x;
    }
    if a < 0.5 * LN2 {
        let t = expm1(a);
        let w = 1.0 + t;
        return if a < 2f64.powi(-55) { w } else { 1.0 + t * t / (w + w) };
    }
    if a >= 22.0 {
        return large(a, 0.5);
    }
    let t = exp(a);
    0.5 * t + 0.5 / t
}

pub(crate) fn tanh(x: f64) -> f64 {
    let a = x.abs();
    if x.is_nan() || a < 2f64.powi(-55) {
        return x;
    }
    let z = if a >= 22.0 {
        1.0
    } else if a >= 1.0 {
        1.0 - 2.0 / (expm1(2.0 * a) + 2.0)
    } else {
        let t = expm1(-2.0 * a);
        -t / (t + 2.0)
    };
    z.copysign(x)
}
