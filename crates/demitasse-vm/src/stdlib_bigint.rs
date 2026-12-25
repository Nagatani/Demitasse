//! `BigInteger` のビット演算・平方根・素数判定。絶対値を 2^32 進（下の桁が先）の数にして計算する

use crate::stdlib_math::{extract_bi, to_words};
use crate::value::{NativeValue, Value};
use crate::vm::{Vm, VmOutcome};
use std::cmp::Ordering;

/// `shiftLeft` で作れる大きさの上限（10進への変換に時間がかかりすぎないようにする）
const MAX_BITS: i64 = 200_000;

/// 小さい素数。素数判定の底にも使う
const PRIMES: [u32; 13] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41];

pub(crate) fn dispatch_bigint(
    vm: &mut Vm,
    name: &str,
    args: &[Value],
    line: u32,
) -> Option<Result<Value, VmOutcome>> {
    let method = name.strip_prefix("BigInteger::")?;
    let (digits, negative) = extract_bi(args.first()?)?;
    let a = to_words(&digits);
    let int_arg = || args.get(1).and_then(Value::as_int).unwrap_or(0);
    let fail = |vm: &mut Vm, message: &str| match vm.raise_exception("ArithmeticException", message.to_string(), line) {
        Some(outcome) => Some(Err(outcome)),
        None => Some(Ok(Value::Null)),
    };
    let result = match method {
        "sqrt" if negative => return fail(vm, "Negative BigInteger"),
        "sqrt" => big(sqrt(&a), false),
        "and" | "or" | "xor" => {
            let (other, other_negative) = extract_bi(args.get(1)?)?;
            let b = to_words(&other);
            let len = a.len().max(b.len()) + 1;
            let (x, y) = (complement(&a, negative, len), complement(&b, other_negative, len));
            let op = |(p, q): (&u32, &u32)| match method {
                "and" => p & q,
                "or" => p | q,
                _ => p ^ q,
            };
            from_complement(x.iter().zip(&y).map(op).collect())
        }
        "not" => from_complement(complement(&a, negative, a.len() + 1).iter().map(|w| !w).collect()),
        "shiftLeft" | "shiftRight" => {
            let n = i64::from(int_arg());
            let left = if method == "shiftLeft" { n } else { -n };
            if left + a.len() as i64 * 32 > MAX_BITS {
                return fail(vm, "BigInteger would overflow supported range");
            }
            if left >= 0 {
                big(shift_left(&a, left as usize), negative)
            } else {
                let n = left.unsigned_abs() as usize;
                let extended = complement(&a, negative, a.len() + 1);
                let fill = if negative { u32::MAX } else { 0 };
                let word = |i: usize| extended.get(i).copied().unwrap_or(fill);
                let (skip, bits) = (n / 32, n % 32);
                let shifted = (0..extended.len())
                    .map(|i| ((u64::from(word(i + skip + 1)) << 32 | u64::from(word(i + skip))) >> bits) as u32)
                    .collect();
                from_complement(shifted)
            }
        }
        "testBit" => {
            let n = int_arg();
            if n < 0 {
                return fail(vm, "Negative bit address");
            }
            let n = n as usize;
            let len = a.len().max(n / 32) + 1;
            Value::Bool(complement(&a, negative, len)[n / 32] >> (n % 32) & 1 == 1)
        }
        "modPow" => {
            let (exponent, exponent_negative) = extract_bi(args.get(1)?)?;
            let (modulus, modulus_negative) = extract_bi(args.get(2)?)?;
            if modulus_negative || modulus == "0" {
                return fail(vm, "BigInteger: modulus not positive");
            }
            let m = to_words(&modulus);
            let mut base = modulo(&a, negative, &m);
            if exponent_negative {
                match inverse(&base, &m) {
                    Some(inverse) => base = inverse,
                    None => return fail(vm, "BigInteger not invertible."),
                }
            }
            big(pow_mod(&base, &to_words(&exponent), &m), false)
        }
        "modInverse" => {
            let (modulus, modulus_negative) = extract_bi(args.get(1)?)?;
            if modulus_negative || modulus == "0" {
                return fail(vm, "BigInteger: modulus not positive");
            }
            let m = to_words(&modulus);
            match inverse(&modulo(&a, negative, &m), &m) {
                Some(inverse) => big(inverse, false),
                None => return fail(vm, "BigInteger not invertible."),
            }
        }
        "isProbablePrime" => Value::Bool(is_prime(&a)),
        "nextProbablePrime" if negative => return fail(vm, "start < 0: -"),
        "nextProbablePrime" => {
            let mut n = add_small(&a, 1);
            while !is_prime(&n) {
                n = add_small(&n, 1);
            }
            big(n, false)
        }
        "toString" => {
            let radix = Some(int_arg() as u32).filter(|r| (2..=36).contains(r)).unwrap_or(10);
            let sign = if negative && !is_zero(&a) { "-" } else { "" };
            Value::str(format!("{sign}{}", radix_digits(a, radix)))
        }
        _ => return None,
    };
    Some(Ok(result))
}

/// `new BigInteger(byte[])`。上の桁から並んだ、2の補数
pub(crate) fn from_bytes(bytes: &[i32]) -> Value {
    let fill = if bytes.first().is_some_and(|b| *b < 0) { 0xff } else { 0 };
    let word = |chunk: &[i32]| (0..4).rev().fold(0, |w, i| w << 8 | chunk.get(i).map_or(fill, |b| *b as u32 & 0xff));
    let reversed: Vec<i32> = bytes.iter().rev().copied().collect();
    from_complement(reversed.chunks(4).map(word).collect())
}

/// 10進の数字の列を、`radix` 進にする
pub(crate) fn to_radix(digits: &str, radix: u32) -> String {
    radix_digits(to_words(digits), radix)
}

fn radix_digits(mut n: Vec<u32>, radix: u32) -> String {
    let mut out = Vec::new();
    while !is_zero(&n) {
        out.push(char::from_digit(div_small(&mut n, radix), radix).unwrap_or('0'));
    }
    if out.is_empty() {
        out.push('0');
    }
    out.into_iter().rev().collect()
}

fn big(words: Vec<u32>, negative: bool) -> Value {
    let mut n = words;
    let mut parts = Vec::new();
    while !is_zero(&n) {
        parts.push(div_small(&mut n, 1_000_000_000));
    }
    let mut digits = parts.pop().unwrap_or(0).to_string();
    for part in parts.iter().rev() {
        digits.push_str(&format!("{part:09}"));
    }
    let negative = negative && digits != "0";
    Value::Native(NativeValue::BigInteger { digits, negative })
}

/// 2の補数で `len` 語にする
fn complement(words: &[u32], negative: bool, len: usize) -> Vec<u32> {
    let mut out = words.to_vec();
    out.resize(len, 0);
    if negative {
        negate(&mut out);
    }
    out
}

fn from_complement(mut words: Vec<u32>) -> Value {
    let negative = words.last().is_some_and(|w| w >> 31 == 1);
    if negative {
        negate(&mut words);
    }
    big(words, negative)
}

fn negate(words: &mut [u32]) {
    let mut carry = true;
    for w in words {
        let (value, overflow) = (!*w).overflowing_add(u32::from(carry));
        *w = value;
        carry = overflow;
    }
}

fn is_zero(words: &[u32]) -> bool {
    words.iter().all(|&w| w == 0)
}

fn bit_length(words: &[u32]) -> usize {
    words.iter().rposition(|&w| w != 0).map_or(0, |i| i * 32 + 32 - words[i].leading_zeros() as usize)
}

fn bit(words: &[u32], n: usize) -> bool {
    words.get(n / 32).is_some_and(|w| w >> (n % 32) & 1 == 1)
}

fn compare(a: &[u32], b: &[u32]) -> Ordering {
    let word = |x: &[u32], i: usize| x.get(i).copied().unwrap_or(0);
    let order = |i| word(a, i).cmp(&word(b, i));
    (0..a.len().max(b.len())).rev().map(order).find(|o| o.is_ne()).unwrap_or(Ordering::Equal)
}

/// `a - b`（`a >= b` であること）
fn sub(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut borrow = 0i64;
    let mut out = Vec::with_capacity(a.len());
    for (i, &w) in a.iter().enumerate() {
        let n = i64::from(w) - i64::from(b.get(i).copied().unwrap_or(0)) - borrow;
        borrow = i64::from(n < 0);
        out.push(n as u32);
    }
    out
}

fn add_small(a: &[u32], n: u32) -> Vec<u32> {
    let mut out = a.to_vec();
    let mut carry = n;
    for w in &mut out {
        let (value, overflow) = w.overflowing_add(carry);
        *w = value;
        carry = u32::from(overflow);
    }
    if carry > 0 {
        out.push(carry);
    }
    out
}

/// `words` を `divisor` で割り、余りを返す
fn div_small(words: &mut Vec<u32>, divisor: u32) -> u32 {
    let mut rest = 0u64;
    for w in words.iter_mut().rev() {
        let n = rest << 32 | u64::from(*w);
        *w = (n / u64::from(divisor)) as u32;
        rest = n % u64::from(divisor);
    }
    while words.last() == Some(&0) {
        words.pop();
    }
    rest as u32
}

fn shift_left(a: &[u32], n: usize) -> Vec<u32> {
    let bits = n % 32;
    let mut out = vec![0; n / 32];
    let mut carry = 0u64;
    for &w in a {
        let value = u64::from(w) << bits | carry;
        out.push(value as u32);
        carry = value >> 32;
    }
    out.push(carry as u32);
    out
}

fn mul(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = vec![0u32; a.len() + b.len()];
    for (i, &x) in a.iter().enumerate() {
        let mut carry = 0u64;
        for (j, &y) in b.iter().enumerate() {
            let n = u64::from(x) * u64::from(y) + u64::from(out[i + j]) + carry;
            out[i + j] = n as u32;
            carry = n >> 32;
        }
        out[i + b.len()] = carry as u32;
    }
    out
}

fn rem(a: &[u32], m: &[u32]) -> Vec<u32> {
    let mut rest = vec![0u32; m.len() + 1];
    for i in (0..bit_length(a)).rev() {
        let mut carry = u32::from(bit(a, i));
        for w in &mut rest {
            let next = *w >> 31;
            *w = *w << 1 | carry;
            carry = next;
        }
        if compare(&rest, m).is_ge() {
            rest = sub(&rest, m);
        }
    }
    rest
}

fn pow_mod(base: &[u32], exponent: &[u32], m: &[u32]) -> Vec<u32> {
    let mut result = rem(&[1], m);
    let base = rem(base, m);
    for i in (0..bit_length(exponent)).rev() {
        result = rem(&mul(&result, &result), m);
        if bit(exponent, i) {
            result = rem(&mul(&result, &base), m);
        }
    }
    result
}

/// 0 以上 `m` 未満にした余り
fn modulo(a: &[u32], negative: bool, m: &[u32]) -> Vec<u32> {
    let rest = rem(a, m);
    if negative && !is_zero(&rest) {
        sub(m, &rest)
    } else {
        rest
    }
}

/// `a * x` を `m` で割った余りが 1 になる `x`（拡張ユークリッドの互除法）
fn inverse(a: &[u32], m: &[u32]) -> Option<Vec<u32>> {
    let one = rem(&[1], m);
    let (mut r0, mut r1) = (m.to_vec(), a.to_vec());
    let (mut x0, mut x1) = (vec![0], one.clone());
    // `r = a * x (mod m)` を保ったまま、`r0` を最大公約数にする
    while !is_zero(&r1) {
        while compare(&r0, &r1).is_ge() {
            let mut shift = bit_length(&r0) - bit_length(&r1);
            if compare(&shift_left(&r1, shift), &r0).is_gt() {
                shift -= 1;
            }
            r0 = sub(&r0, &shift_left(&r1, shift));
            let y = rem(&shift_left(&x1, shift), m);
            x0 = if compare(&x0, &y).is_ge() { sub(&x0, &y) } else { sub(m, &sub(&y, &x0)) };
        }
        std::mem::swap(&mut r0, &mut r1);
        std::mem::swap(&mut x0, &mut x1);
    }
    compare(&r0, &[1]).is_eq().then_some(x0)
}

fn sqrt(n: &[u32]) -> Vec<u32> {
    let mut root = vec![0u32; n.len() / 2 + 1];
    for i in (0..bit_length(n).div_ceil(2)).rev() {
        root[i / 32] |= 1 << (i % 32);
        if compare(&mul(&root, &root), n).is_gt() {
            root[i / 32] &= !(1 << (i % 32));
        }
    }
    root
}

/// ミラー–ラビン素数判定法
fn is_prime(n: &[u32]) -> bool {
    if compare(n, &[2]).is_lt() {
        return false;
    }
    for p in PRIMES {
        if compare(n, &[p]).is_eq() {
            return true;
        }
        if div_small(&mut n.to_vec(), p) == 0 {
            return false;
        }
    }
    let minus_one = sub(n, &[1]);
    let twos = (0..bit_length(n)).find(|&i| bit(&minus_one, i)).unwrap_or(0);
    // `minus_one = odd * 2^twos`
    let mut odd = minus_one.clone();
    for _ in 0..twos {
        div_small(&mut odd, 2);
    }
    PRIMES.iter().all(|&p| {
        let mut x = pow_mod(&[p], &odd, n);
        if compare(&x, &[1]).is_eq() {
            return true;
        }
        for _ in 0..twos {
            if compare(&x, &minus_one).is_eq() {
                return true;
            }
            x = rem(&mul(&x, &x), n);
        }
        false
    })
}
