use crate::value::{format_big_decimal, NativeValue, Value};
use crate::vm::{Vm, VmOutcome};
use std::cmp::Ordering;

pub(crate) fn dispatch_math(
    vm: &mut Vm,
    name: &str,
    args: &[Value],
    line: u32,
) -> Option<Result<Value, VmOutcome>> {
    // `Number` として受けた BigInteger・BigDecimal
    if let (Some(method), Some(Value::Native(n))) = (name.strip_prefix("Number::"), args.first()) {
        let class = n.builtin_class().display_name();
        if method == "floatValue" {
            let double = dispatch_math(vm, &format!("{class}::doubleValue"), args, line);
            return double.map(|r| r.map(|v| Value::Float(v.as_double().unwrap_or(0.0) as f32)));
        }
        return dispatch_math(vm, &format!("{class}::{method}"), args, line);
    }
    if let Some(result) = with_math_context(vm, name, args, line) {
        return Some(result);
    }
    match name {
        // ===== RoundingMode constants =====
        "RoundingMode::const" => {
            let mode = args.first().map(|v| vm.format_value(v)).unwrap_or_else(|| "HALF_UP".to_string());
            Some(Ok(Value::Native(NativeValue::RoundingMode(mode))))
        }

        // ===== BigDecimal construction & constants =====
        "BigDecimal::new" | "BigDecimal::valueOf" => {
            let s = match args.first() {
                Some(Value::Str(s)) => (**s).clone(),
                // new BigDecimal(double) は、double の値を誤差も含めてそのまま表す
                Some(Value::Double(d)) if name == "BigDecimal::new" => {
                    let exact = format!("{:.1074}", d);
                    exact.trim_end_matches('0').trim_end_matches('.').to_string()
                }
                Some(other) => vm.format_value(other),
                None => "0".to_string(),
            };
            match parse_big_decimal(&s) {
                Ok((digits, scale, negative)) => Some(Ok(Value::Native(NativeValue::BigDecimal {
                    digits,
                    // BigDecimal.valueOf(unscaledVal, scale)
                    scale: args.get(1).and_then(|v| v.as_int()).unwrap_or(scale),
                    negative,
                }))),
                Err(message) => {
                    let shown = message.clone().unwrap_or_default();
                    if let Some(o) = vm.raise_exception_jdk("NumberFormatException", message, shown, line) {
                        return Some(Err(o));
                    }
                    Some(Ok(Value::Null))
                }
            }
        }
        "BigDecimal::add" => {
            let (a, b) = extract_two_bd(args)?;
            Some(Ok(bd_add(&a, &b)))
        }
        "BigDecimal::subtract" => {
            let (a, mut b) = extract_two_bd(args)?;
            b.2 = !b.2;
            Some(Ok(bd_add(&a, &b)))
        }
        "BigDecimal::multiply" => {
            let (a, b) = extract_two_bd(args)?;
            let digits = uint_mul(&a.0, &b.0);
            let scale = a.1 + b.1;
            let negative = (a.2 ^ b.2) && digits != "0";
            Some(Ok(Value::Native(NativeValue::BigDecimal {
                digits,
                scale,
                negative,
            })))
        }
        "BigDecimal::divide" => {
            let (a, b) = extract_two_bd(args)?;
            if b.0 == "0" {
                if let Some(o) = vm.raise_exception_jdk(
                    "ArithmeticException",
                    Some(if args.len() == 2 { "Division by zero" } else { "/ by zero" }.to_string()),
                    "BigDecimal のゼロ除算です".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
                return Some(Ok(Value::Null));
            }
            let (target_scale, mode) = match (args.get(2), args.get(3)) {
                (Some(Value::Int(sc)), Some(Value::Native(NativeValue::RoundingMode(m)))) => {
                    (Some(*sc), m.as_str())
                }
                (Some(Value::Native(NativeValue::RoundingMode(m))), None) => (Some(a.1), m.as_str()),
                (Some(Value::Int(sc)), None) => (Some(*sc), "HALF_UP"),
                _ => (None, "HALF_UP"),
            };
            match bd_divide(&a, &b, target_scale, mode) {
                Ok(v) => Some(Ok(v)),
                Err(message) if message == ROUNDING_NECESSARY => Some(Err(rounding_necessary(vm, line))),
                Err(msg) => {
                    if let Some(o) = vm.raise_exception_jdk(
                        "ArithmeticException",
                        Some(msg),
                        "割り切れない除算です（RoundingMode を指定してください）".to_string(),
                        line,
                    ) {
                        return Some(Err(o));
                    }
                    Some(Ok(Value::Null))
                }
            }
        }
        "BigDecimal::remainder" => {
            let (a, b) = extract_two_bd(args)?;
            if b.0 == "0" {
                if let Some(o) = vm.raise_exception_jdk(
                    "ArithmeticException",
                    Some("/ by zero".to_string()),
                    "BigDecimal のゼロ除算です".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
                return Some(Ok(Value::Null));
            }
            let max_scale = a.1.max(b.1);
            let ad = pad_right(&a.0, (max_scale - a.1) as usize);
            let bd = pad_right(&b.0, (max_scale - b.1) as usize);
            let (_, rem) = uint_div_rem(&ad, &bd);
            let neg = a.2 && rem != "0";
            Some(Ok(Value::Native(NativeValue::BigDecimal {
                digits: rem,
                scale: max_scale,
                negative: neg,
            })))
        }
        "BigDecimal::pow" => {
            let a = extract_bd(args.first()?)?;
            let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            if n < 0 {
                if let Some(o) = vm.raise_exception_jdk(
                    "ArithmeticException",
                    Some("Invalid operation".to_string()),
                    "BigDecimal.pow に負の指数は指定できません".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
                return Some(Ok(Value::Null));
            }
            let mut res = ("1".to_string(), 0i32, false);
            let mut base = a;
            let mut exp = n as u32;
            while exp > 0 {
                if exp & 1 == 1 {
                    let d = uint_mul(&res.0, &base.0);
                    res = (d.clone(), res.1 + base.1, (res.2 ^ base.2) && d != "0");
                }
                let d = uint_mul(&base.0, &base.0);
                base = (d, base.1 * 2, false);
                exp >>= 1;
            }
            Some(Ok(Value::Native(NativeValue::BigDecimal {
                digits: res.0,
                scale: res.1,
                negative: res.2,
            })))
        }
        "BigDecimal::abs" => {
            let a = extract_bd(args.first()?)?;
            Some(Ok(Value::Native(NativeValue::BigDecimal {
                digits: a.0,
                scale: a.1,
                negative: false,
            })))
        }
        "BigDecimal::negate" => {
            let a = extract_bd(args.first()?)?;
            let neg = !a.2 && a.0 != "0";
            Some(Ok(Value::Native(NativeValue::BigDecimal {
                digits: a.0,
                scale: a.1,
                negative: neg,
            })))
        }
        "BigDecimal::compareTo" => {
            let (a, b) = extract_two_bd(args)?;
            let ord = bd_cmp(&a, &b);
            let n = match ord {
                Ordering::Less => -1,
                Ordering::Equal => 0,
                Ordering::Greater => 1,
            };
            Some(Ok(Value::Int(n)))
        }
        "BigDecimal::min" => {
            let (a, b) = extract_two_bd(args)?;
            let chosen = if bd_cmp(&a, &b) != Ordering::Greater { a } else { b };
            Some(Ok(Value::Native(NativeValue::BigDecimal {
                digits: chosen.0,
                scale: chosen.1,
                negative: chosen.2,
            })))
        }
        "BigDecimal::max" => {
            let (a, b) = extract_two_bd(args)?;
            let chosen = if bd_cmp(&a, &b) != Ordering::Less { a } else { b };
            Some(Ok(Value::Native(NativeValue::BigDecimal {
                digits: chosen.0,
                scale: chosen.1,
                negative: chosen.2,
            })))
        }
        "BigDecimal::precision" => {
            let (digits, ..) = extract_bd(args.first()?)?;
            Some(Ok(Value::Int(trim_leading_zeros(&digits).len() as i32)))
        }
        "BigDecimal::scale" => {
            let a = extract_bd(args.first()?)?;
            Some(Ok(Value::Int(a.1)))
        }
        "BigDecimal::setScale" => {
            let a = extract_bd(args.first()?)?;
            let new_scale = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            let mode = match args.get(2) {
                Some(Value::Native(NativeValue::RoundingMode(m))) => m.as_str(),
                _ => "UNNECESSARY",
            };
            if mode == "UNNECESSARY" && loses_digits(&a.0, a.1, new_scale) {
                return Some(Err(rounding_necessary(vm, line)));
            }
            let (d, neg) = bd_rescale(&a.0, a.1, a.2, new_scale, mode);
            Some(Ok(Value::Native(NativeValue::BigDecimal {
                digits: d,
                scale: new_scale,
                negative: neg,
            })))
        }
        "BigDecimal::stripTrailingZeros" => {
            let mut a = extract_bd(args.first()?)?;
            if a.0 == "0" {
                a.1 = 0;
                a.2 = false;
            } else {
                while a.0.len() > 1 && a.0.ends_with('0') {
                    a.0.pop();
                    a.1 -= 1;
                }
            }
            Some(Ok(Value::Native(NativeValue::BigDecimal {
                digits: a.0,
                scale: a.1,
                negative: a.2,
            })))
        }
        "BigDecimal::plus" => args.first().cloned().map(Ok),
        "BigDecimal::unscaledValue" => {
            let (digits, _, negative) = extract_bd(args.first()?)?;
            Some(Ok(Value::Native(NativeValue::BigInteger { digits, negative })))
        }
        "BigDecimal::toBigInteger" => {
            let (digits, scale, negative) = extract_bd(args.first()?)?;
            let (digits, negative) = bd_rescale(&digits, scale, negative, 0, "DOWN");
            Some(Ok(Value::Native(NativeValue::BigInteger { digits, negative })))
        }
        "BigDecimal::movePointLeft" | "BigDecimal::movePointRight" => {
            let (digits, scale, negative) = extract_bd(args.first()?)?;
            let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            if n == 0 {
                return args.first().cloned().map(Ok);
            }
            let moved = if name == "BigDecimal::movePointLeft" { scale + n } else { scale - n };
            let (digits, negative) = if moved < 0 { bd_rescale(&digits, moved, negative, 0, "DOWN") } else { (digits, negative) };
            Some(Ok(Value::Native(NativeValue::BigDecimal { digits, scale: moved.max(0), negative })))
        }
        "BigInteger::divideAndRemainder" => {
            let quotient = match dispatch_math(vm, "BigInteger::divide", args, line)? {
                Ok(value) => value,
                Err(outcome) => return Some(Err(outcome)),
            };
            if matches!(quotient, Value::Null) {
                return Some(Ok(quotient));
            }
            let remainder = match dispatch_math(vm, "BigInteger::remainder", args, line)? {
                Ok(value) => value,
                Err(outcome) => return Some(Err(outcome)),
            };
            Some(Ok(Value::Array(std::rc::Rc::new(crate::value::Fields::new(vec![quotient, remainder])))))
        }
        "BigDecimal::signum" => {
            let a = extract_bd(args.first()?)?;
            let s = if a.0 == "0" { 0 } else if a.2 { -1 } else { 1 };
            Some(Ok(Value::Int(s)))
        }
        "BigDecimal::intValue" => {
            let a = extract_bd(args.first()?)?;
            let (d, neg) = bd_rescale(&a.0, a.1, a.2, 0, "DOWN");
            let mut n = d.parse::<i64>().unwrap_or(0) as i32;
            if neg {
                n = -n;
            }
            Some(Ok(Value::Int(n)))
        }
        "BigDecimal::longValue" => {
            let (digits, negative, scale) = extract_bd(args.first()?)?;
            let (digits, negative) = bd_rescale(&digits, negative, scale, 0, "DOWN");
            Some(Ok(Value::Long(low_long(&digits, negative))))
        }
        "BigDecimal::doubleValue" => {
            let a = extract_bd(args.first()?)?;
            let s = format_big_decimal(&a.0, a.1, a.2);
            Some(Ok(Value::Double(s.parse::<f64>().unwrap_or(0.0))))
        }
        "BigDecimal::toPlainString" => {
            let a = extract_bd(args.first()?)?;
            Some(Ok(Value::str(format_big_decimal(&a.0, a.1, a.2))))
        }

        // ===== BigInteger =====
        "BigInteger::new" | "BigInteger::valueOf" => {
            let s = match args.first() {
                Some(Value::Str(s)) => (**s).clone(),
                Some(Value::Int(n)) => n.to_string(),
                Some(other) => vm.format_value(other),
                None => "0".to_string(),
            };
            match parse_big_int(&s, args.get(1).and_then(Value::as_int).unwrap_or(10)) {
                Ok((digits, negative)) => Some(Ok(Value::Native(NativeValue::BigInteger {
                    digits,
                    negative,
                }))),
                Err(msg) => {
                    if let Some(o) = vm.raise_exception("NumberFormatException", msg, line) {
                        return Some(Err(o));
                    }
                    Some(Ok(Value::Null))
                }
            }
        }
        "BigInteger::add" => {
            let (a, b) = extract_two_bi(args)?;
            let (d, neg) = signed_add(&a.0, a.1, &b.0, b.1);
            Some(Ok(Value::Native(NativeValue::BigInteger { digits: d, negative: neg })))
        }
        "BigInteger::subtract" => {
            let (a, b) = extract_two_bi(args)?;
            let (d, neg) = signed_add(&a.0, a.1, &b.0, !b.1);
            Some(Ok(Value::Native(NativeValue::BigInteger { digits: d, negative: neg })))
        }
        "BigInteger::multiply" => {
            let (a, b) = extract_two_bi(args)?;
            let d = uint_mul(&a.0, &b.0);
            let neg = (a.1 ^ b.1) && d != "0";
            Some(Ok(Value::Native(NativeValue::BigInteger { digits: d, negative: neg })))
        }
        "BigInteger::divide" => {
            let (a, b) = extract_two_bi(args)?;
            if b.0 == "0" {
                if let Some(o) = vm.raise_exception_jdk(
                    "ArithmeticException",
                    Some("BigInteger divide by zero".to_string()),
                    "BigInteger のゼロ除算です".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
                return Some(Ok(Value::Null));
            }
            let (q, _) = uint_div_rem(&a.0, &b.0);
            let neg = (a.1 ^ b.1) && q != "0";
            Some(Ok(Value::Native(NativeValue::BigInteger { digits: q, negative: neg })))
        }
        "BigInteger::remainder" => {
            let (a, b) = extract_two_bi(args)?;
            if b.0 == "0" {
                if let Some(o) = vm.raise_exception_jdk(
                    "ArithmeticException",
                    Some("BigInteger divide by zero".to_string()),
                    "BigInteger のゼロ除算です".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
                return Some(Ok(Value::Null));
            }
            let (_, r) = uint_div_rem(&a.0, &b.0);
            let neg = a.1 && r != "0";
            Some(Ok(Value::Native(NativeValue::BigInteger { digits: r, negative: neg })))
        }
        "BigInteger::mod" => {
            let (a, b) = extract_two_bi(args)?;
            if b.0 == "0" || b.1 {
                if let Some(o) = vm.raise_exception_jdk(
                    "ArithmeticException",
                    Some("BigInteger: modulus not positive".to_string()),
                    "BigInteger.mod の法は正である必要があります".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
                return Some(Ok(Value::Null));
            }
            let (_, r) = uint_div_rem(&a.0, &b.0);
            let res = if a.1 && r != "0" {
                uint_sub(&b.0, &r)
            } else {
                r
            };
            Some(Ok(Value::Native(NativeValue::BigInteger { digits: res, negative: false })))
        }
        "BigInteger::pow" => {
            let a = extract_bi(args.first()?)?;
            let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            if n < 0 {
                if let Some(o) = vm.raise_exception_jdk(
                    "ArithmeticException",
                    Some("Negative exponent".to_string()),
                    "BigInteger.pow に負の指数は指定できません".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
                return Some(Ok(Value::Null));
            }
            let mut res = ("1".to_string(), false);
            let mut base = a;
            let mut exp = n as u32;
            while exp > 0 {
                if exp & 1 == 1 {
                    let d = uint_mul(&res.0, &base.0);
                    res = (d.clone(), (res.1 ^ base.1) && d != "0");
                }
                let d = uint_mul(&base.0, &base.0);
                base = (d, false);
                exp >>= 1;
            }
            Some(Ok(Value::Native(NativeValue::BigInteger { digits: res.0, negative: res.1 })))
        }
        "BigInteger::gcd" => {
            let (a, b) = extract_two_bi(args)?;
            let mut x = a.0;
            let mut y = b.0;
            while y != "0" {
                let (_, r) = uint_div_rem(&x, &y);
                x = y;
                y = r;
            }
            Some(Ok(Value::Native(NativeValue::BigInteger { digits: x, negative: false })))
        }
        "BigInteger::abs" => {
            let a = extract_bi(args.first()?)?;
            Some(Ok(Value::Native(NativeValue::BigInteger { digits: a.0, negative: false })))
        }
        "BigInteger::negate" => {
            let a = extract_bi(args.first()?)?;
            Some(Ok(Value::Native(NativeValue::BigInteger {
                digits: a.0.clone(),
                negative: !a.1 && a.0 != "0",
            })))
        }
        "BigInteger::compareTo" => {
            let (a, b) = extract_two_bi(args)?;
            let ord = bi_cmp(&a, &b);
            let n = match ord {
                Ordering::Less => -1,
                Ordering::Equal => 0,
                Ordering::Greater => 1,
            };
            Some(Ok(Value::Int(n)))
        }
        "BigInteger::min" => {
            let (a, b) = extract_two_bi(args)?;
            let c = if bi_cmp(&a, &b) != Ordering::Greater { a } else { b };
            Some(Ok(Value::Native(NativeValue::BigInteger { digits: c.0, negative: c.1 })))
        }
        "BigInteger::max" => {
            let (a, b) = extract_two_bi(args)?;
            let c = if bi_cmp(&a, &b) != Ordering::Less { a } else { b };
            Some(Ok(Value::Native(NativeValue::BigInteger { digits: c.0, negative: c.1 })))
        }
        "BigInteger::signum" => {
            let a = extract_bi(args.first()?)?;
            let s = if a.0 == "0" { 0 } else if a.1 { -1 } else { 1 };
            Some(Ok(Value::Int(s)))
        }
        "BigInteger::intValue" => {
            let (digits, negative) = extract_bi(args.first()?)?;
            Some(Ok(Value::Int(low_long(&digits, negative) as i32)))
        }
        "BigInteger::intValueExact" | "BigInteger::longValueExact" => {
            let (digits, negative) = extract_bi(args.first()?)?;
            let is_int = name == "BigInteger::intValueExact";
            match exact_long(&digits, negative, is_int) {
                Some(value) => Some(Ok(value)),
                None => {
                    let message = format!("BigInteger out of {} range", if is_int { "int" } else { "long" });
                    Some(Err(vm.raise_and_stop("ArithmeticException", Some(message.clone()), message, line)))
                }
            }
        }
        "BigDecimal::intValueExact" | "BigDecimal::longValueExact" => {
            let (digits, scale, negative) = extract_bd(args.first()?)?;
            let (whole, _) = bd_rescale(&digits, scale, negative, 0, "DOWN");
            let is_whole = scale <= 0 || bd_rescale(&whole, 0, false, scale, "DOWN").0 == digits;
            let found = is_whole.then(|| exact_long(&whole, negative, name == "BigDecimal::intValueExact"));
            match found.flatten() {
                Some(value) => Some(Ok(value)),
                None => {
                    let message = if is_whole { "Overflow" } else { "Rounding necessary" }.to_string();
                    Some(Err(vm.raise_and_stop("ArithmeticException", Some(message.clone()), message, line)))
                }
            }
        }
        "BigDecimal::divideToIntegralValue" => {
            let (a, b) = extract_two_bd(args)?;
            if b.0 == "0" {
                let message = if a.0 == "0" { "Division undefined" } else { "Division by zero" }.to_string();
                return Some(Err(vm.raise_and_stop("ArithmeticException", Some(message.clone()), message, line)));
            }
            let preferred = a.1 - b.1;
            let (num, den) = if preferred >= 0 {
                (a.0.clone(), pad_right(&b.0, preferred as usize))
            } else {
                (pad_right(&a.0, preferred.unsigned_abs() as usize), b.0.clone())
            };
            let (mut digits, _) = uint_div_rem(&num, &den);
            let mut scale = 0;
            if digits == "0" {
                return Some(Ok(big_decimal((digits, preferred, false))));
            }
            while scale > preferred && digits.ends_with('0') {
                digits.pop();
                scale -= 1;
            }
            if scale < preferred {
                digits = pad_right(&digits, (preferred - scale) as usize);
                scale = preferred;
            }
            Some(Ok(big_decimal((digits, scale, a.2 ^ b.2))))
        }
        "BigInteger::longValue" => {
            let (digits, negative) = extract_bi(args.first()?)?;
            Some(Ok(Value::Long(low_long(&digits, negative))))
        }
        "BigInteger::bitLength" | "BigInteger::bitCount" => {
            let (digits, negative) = extract_bi(args.first()?)?;
            let mut words = to_words(&digits);
            if negative {
                // 負の数は2の補数で数えるので、絶対値から1を引いたものと同じ
                for w in &mut words {
                    let (value, borrowed) = w.overflowing_sub(1);
                    *w = value;
                    if !borrowed {
                        break;
                    }
                }
            }
            let bits = if name == "BigInteger::bitCount" {
                words.iter().map(|w| w.count_ones()).sum()
            } else {
                words.iter().rposition(|&w| w != 0).map_or(0, |i| i as u32 * 32 + 32 - words[i].leading_zeros())
            };
            Some(Ok(Value::Int(bits as i32)))
        }
        "BigInteger::doubleValue" => {
            let a = extract_bi(args.first()?)?;
            let mut d = a.0.parse::<f64>().unwrap_or(0.0);
            if a.1 {
                d = -d;
            }
            Some(Ok(Value::Double(d)))
        }

        _ => None,
    }
}

/// BigDecimal / BigInteger どうしの大小。それ以外なら None
pub(crate) fn compare_big_numbers(a: &NativeValue, b: &NativeValue) -> Option<Ordering> {
    let (a, b) = (Value::Native(a.clone()), Value::Native(b.clone()));
    if let (Some(x), Some(y)) = (extract_bd(&a), extract_bd(&b)) {
        return Some(bd_cmp(&x, &y));
    }
    Some(bi_cmp(&extract_bi(&a)?, &extract_bi(&b)?))
}

/// `%.2f` の書式。小数点以下を `places` 桁に四捨五入する
/// 最後の引数が `MathContext` の `BigDecimal` の計算。結果を、指定された桁数に丸める
fn with_math_context(vm: &mut Vm, name: &str, args: &[Value], line: u32) -> Option<Result<Value, VmOutcome>> {
    let method = name.strip_prefix("BigDecimal::")?;
    let (Value::Object { fields, .. }, rest) = args.split_last()? else { return None };
    let (precision, mode) = match fields.borrow().as_slice() {
        [Value::Int(p), Value::Native(NativeValue::RoundingMode(mode))] => (*p as usize, mode.clone()),
        _ => return None,
    };
    let exact = match method {
        "divide" if precision > 0 => {
            let (a, b) = extract_two_bd(rest)?;
            if b.0 != "0" {
                return Some(Ok(divide_to_precision(&a, &b, precision, &mode)));
            }
            dispatch_math(vm, name, rest, line)?
        }
        "sqrt" => {
            let value = extract_bd(rest.first()?)?;
            return Some(square_root(vm, &value, precision, &mode, line));
        }
        "round" => rest.first().cloned().map(Ok)?,
        _ => dispatch_math(vm, name, rest, line)?,
    };
    if let (Ok(value), "UNNECESSARY") = (&exact, mode.as_str()) {
        let dropped = extract_bd(value).filter(|v| precision > 0 && v.0.len() > precision);
        if dropped.is_some_and(|v| loses_digits(&v.0, 0, precision as i32 - v.0.len() as i32)) {
            return Some(Err(rounding_necessary(vm, line)));
        }
    }
    Some(exact.map(|value| match extract_bd(&value) {
        Some(value) => big_decimal(round_to_precision(value, precision, &mode)),
        None => value,
    }))
}

/// `int`（か `long`）で表せる値
fn exact_long(digits: &str, negative: bool, is_int: bool) -> Option<Value> {
    let value: i128 = digits.parse().ok()?;
    let value = i64::try_from(if negative { -value } else { value }).ok()?;
    if is_int { i32::try_from(value).ok().map(Value::Int) } else { Some(Value::Long(value)) }
}

/// `BigDecimal.sqrt(MathContext)`
fn square_root(vm: &mut Vm, value: &(String, i32, bool), precision: usize, mode: &str, line: u32) -> Result<Value, VmOutcome> {
    let (digits, scale, negative) = value;
    let fail = |vm: &mut Vm, message: &str| {
        Err(vm.raise_and_stop("ArithmeticException", Some(message.to_string()), message.to_string(), line))
    };
    if *negative {
        return fail(vm, "Attempted square root of negative BigDecimal");
    }
    let preferred = scale / 2;
    if digits == "0" {
        return Ok(big_decimal(("0".to_string(), preferred, false)));
    }
    // 小数点以下の桁数を偶数にそろえ、必要な桁数より多めに求める
    let wanted = if precision == 0 { digits.len() / 2 + 1 } else { precision } + 2;
    let mut shift = (2 * wanted).saturating_sub(digits.len());
    if (*scale + shift as i32) % 2 != 0 {
        shift += 1;
    }
    let scaled = pad_right(digits, shift);
    let input = Value::Native(NativeValue::BigInteger { digits: scaled.clone(), negative: false });
    let root = crate::stdlib_bigint::dispatch_bigint(vm, "BigInteger::sqrt", &[input], line);
    let Some((mut root, _)) = root.transpose()?.as_ref().and_then(extract_bi) else { return Ok(Value::Null) };
    let mut root_scale = (*scale + shift as i32) / 2;
    let is_exact = uint_mul(&root, &root) == scaled;
    if !is_exact {
        if precision == 0 {
            return fail(vm, "Computed square root not exact.");
        }
        root.push('1');
        root_scale += 1;
    }
    let (mut root, mut root_scale, _) = round_to_precision((root, root_scale, false), precision, mode);
    if is_exact {
        while root_scale > preferred && root.len() > 1 && root.ends_with('0') {
            root.pop();
            root_scale -= 1;
        }
        while root_scale < preferred && (precision == 0 || root.len() < precision) {
            root.push('0');
            root_scale += 1;
        }
    }
    Ok(big_decimal((root, root_scale, false)))
}

fn big_decimal((digits, scale, negative): (String, i32, bool)) -> Value {
    Value::Native(NativeValue::BigDecimal { digits, scale, negative })
}

/// 有効数字を `precision` 桁にする（0 なら、そのまま）
fn round_to_precision(value: (String, i32, bool), precision: usize, mode: &str) -> (String, i32, bool) {
    let (mut digits, mut scale, mut negative) = value;
    // 切り上げで桁が増えたら、もう一度丸める
    while precision > 0 && digits.len() > precision {
        let new_scale = scale - (digits.len() - precision) as i32;
        (digits, negative) = bd_rescale(&digits, scale, negative, new_scale, mode);
        scale = new_scale;
    }
    (digits, scale, negative)
}

/// `a.divide(b, new MathContext(precision, mode))`
fn divide_to_precision(a: &(String, i32, bool), b: &(String, i32, bool), precision: usize, mode: &str) -> Value {
    let preferred = a.1 - b.1;
    if a.0 == "0" {
        return big_decimal(("0".to_string(), preferred, false));
    }
    let shift = (precision + b.0.len() + 2).saturating_sub(a.0.len());
    let (mut quotient, rest) = uint_div_rem(&pad_right(&a.0, shift), &b.0);
    let mut scale = preferred + shift as i32;
    let is_exact = rest == "0";
    if !is_exact {
        // 余りがあることを、丸めのときに分かるようにする
        quotient.push('1');
        scale += 1;
    }
    let (mut digits, mut scale, negative) = round_to_precision((quotient, scale, a.2 ^ b.2), precision, mode);
    while is_exact && scale > preferred && digits.len() > 1 && digits.ends_with('0') {
        digits.pop();
        scale -= 1;
    }
    big_decimal((digits, scale, negative))
}

/// `BigInteger.hashCode()`
pub(crate) fn big_integer_hash(digits: &str, negative: bool) -> i32 {
    let hash = to_words(digits).iter().rev().fold(0i32, |h, w| h.wrapping_mul(31).wrapping_add(*w as i32));
    if negative { hash.wrapping_neg() } else { hash }
}

/// `BigDecimal.hashCode()`
pub(crate) fn big_decimal_hash(digits: &str, scale: i32, negative: bool) -> i32 {
    big_integer_hash(digits, negative).wrapping_mul(31).wrapping_add(scale)
}

pub(crate) fn format_big_decimal_fixed(digits: &str, scale: i32, negative: bool, places: usize) -> String {
    let (digits, negative) = bd_rescale(digits, scale, negative, places as i32, "HALF_UP");
    crate::value::format_big_decimal(&digits, places as i32, negative)
}

fn extract_bd(v: &Value) -> Option<(String, i32, bool)> {
    match v {
        Value::Native(NativeValue::BigDecimal { digits, scale, negative }) => {
            Some((digits.clone(), *scale, *negative))
        }
        _ => None,
    }
}

fn extract_two_bd(args: &[Value]) -> Option<((String, i32, bool), (String, i32, bool))> {
    Some((extract_bd(args.first()?)?, extract_bd(args.get(1)?)?))
}

pub(crate) fn extract_bi(v: &Value) -> Option<(String, bool)> {
    match v {
        Value::Native(NativeValue::BigInteger { digits, negative }) => Some((digits.clone(), *negative)),
        _ => None,
    }
}

fn extract_two_bi(args: &[Value]) -> Option<((String, bool), (String, bool))> {
    Some((extract_bi(args.first()?)?, extract_bi(args.get(1)?)?))
}

/// `new BigDecimal(raw)`。`Err` は、例外のメッセージ（JDK でも、メッセージのない例外がある）
fn parse_big_decimal(raw: &str) -> Result<(String, i32, bool), Option<String>> {
    let error = |message: &str| Some(message.to_string());
    if raw.is_empty() {
        return Err(None);
    }
    let text = crate::vm::ascii_digits(raw);
    let mut digits = String::new();
    let mut fraction = None;
    let mut exponent = 0;
    let body = text.strip_prefix(['-', '+']).unwrap_or(&text);
    for (at, c) in body.char_indices() {
        match c {
            '0'..='9' => {
                digits.push(c);
                fraction = fraction.map(|n: i64| n + 1);
            }
            '.' if fraction.is_some() => return Err(error("Character array contains more than one decimal point.")),
            '.' => fraction = Some(0),
            'e' | 'E' => {
                exponent = parse_exponent(&body[at + 1..])?;
                break;
            }
            _ => {
                let expected = "neither a decimal digit number, decimal point, nor \"e\" notation exponential mark";
                return Err(Some(format!("Character {c} is {expected}.")));
            }
        }
    }
    if digits.is_empty() {
        return Err(error("No digits found."));
    }
    let scale = i32::try_from(fraction.unwrap_or(0) - exponent).map_err(|_| error("Scale out of range."))?;
    let digits = trim_leading_zeros(&digits);
    let is_negative = raw.starts_with('-') && digits != "0";
    Ok((digits, scale, is_negative))
}

fn parse_exponent(text: &str) -> Result<i64, Option<String>> {
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    if digits.is_empty() {
        return Err(None);
    }
    let zeros = digits.bytes().take_while(|&b| b == b'0').count();
    if digits.len() - zeros > 10 {
        return Err(Some("Too many nonzero exponent digits.".to_string()));
    }
    let value: i64 = match digits.bytes().all(|b| b.is_ascii_digit()) {
        true => digits.parse().unwrap_or(0),
        false => return Err(Some("Not a digit.".to_string())),
    };
    Ok(if text.starts_with('-') { -value } else { value })
}

/// `radix` 進数の数字を、`int` に入るだけまとめて読むときの桁数
const DIGITS_PER_INT: [usize; 37] = [
    0, 0, 30, 19, 15, 13, 11, 11, 10, 9, 9, 8, 8, 8, 8, 7, 7, 7, 7, 7, 7, 7, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 5,
];

/// `new BigInteger(raw, radix)`。`Err` は、例外のメッセージ
fn parse_big_int(raw: &str, radix: i32) -> Result<(String, bool), String> {
    if !(2..=36).contains(&radix) {
        return Err("Radix out of range".to_string());
    }
    let digits = raw.strip_prefix(['-', '+']).unwrap_or(raw);
    if digits.contains(['-', '+']) {
        return Err("Illegal embedded sign character".to_string());
    }
    if digits.is_empty() {
        return Err("Zero length BigInteger".to_string());
    }
    let ascii = crate::vm::ascii_digits(digits);
    let base = radix.to_string();
    let mut value = "0".to_string();
    if radix == 10 && ascii.bytes().all(|b| b.is_ascii_digit()) {
        value = trim_leading_zeros(&ascii);
    } else {
        // JDK は、何桁かずつ `Integer.parseInt` で読むので、メッセージにはその部分だけが入る
        let shown: Vec<char> = digits.chars().collect();
        let ascii: Vec<char> = ascii.chars().collect();
        let start = ascii.iter().take_while(|&&c| c == '0').count();
        let size = DIGITS_PER_INT[radix as usize];
        let mut at = start;
        while at < ascii.len() {
            let len = if at == start { (ascii.len() - at - 1) % size + 1 } else { size };
            let group = at..at + len;
            if ascii[group.clone()].iter().any(|c| !c.is_digit(radix as u32)) {
                return Err(crate::vm::not_a_number(&shown[group].iter().collect::<String>(), radix));
            }
            for digit in ascii[group].iter().filter_map(|c| c.to_digit(radix as u32)) {
                value = uint_add(&uint_mul(&value, &base), &digit.to_string());
            }
            at += len;
        }
    }
    let is_negative = raw.starts_with('-') && value != "0";
    Ok((value, is_negative))
}

fn trim_leading_zeros(s: &str) -> String {
    let t = s.trim_start_matches('0');
    if t.is_empty() {
        "0".to_string()
    } else {
        t.to_string()
    }
}

fn pad_right(s: &str, zeros: usize) -> String {
    if s == "0" || zeros == 0 {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + zeros);
    out.push_str(s);
    for _ in 0..zeros {
        out.push('0');
    }
    out
}

fn uint_cmp(a: &str, b: &str) -> Ordering {
    let a = a.trim_start_matches('0');
    let b = b.trim_start_matches('0');
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn uint_add(a: &str, b: &str) -> String {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = ab.len();
    let mut j = bb.len();
    let mut carry = 0u8;
    let mut out = Vec::with_capacity(i.max(j) + 1);
    while i > 0 || j > 0 || carry > 0 {
        let da = if i > 0 { i -= 1; ab[i] - b'0' } else { 0 };
        let db = if j > 0 { j -= 1; bb[j] - b'0' } else { 0 };
        let sum = da + db + carry;
        out.push((sum % 10) + b'0');
        carry = sum / 10;
    }
    out.reverse();
    trim_leading_zeros(&String::from_utf8(out).unwrap())
}

/// Assumes a >= b
fn uint_sub(a: &str, b: &str) -> String {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = ab.len();
    let mut j = bb.len();
    let mut borrow = 0i8;
    let mut out = Vec::with_capacity(i);
    while i > 0 {
        i -= 1;
        let da = (ab[i] - b'0') as i8 - borrow;
        let db = if j > 0 { j -= 1; (bb[j] - b'0') as i8 } else { 0 };
        let mut diff = da - db;
        if diff < 0 {
            diff += 10;
            borrow = 1;
        } else {
            borrow = 0;
        }
        out.push((diff as u8) + b'0');
    }
    out.reverse();
    trim_leading_zeros(&String::from_utf8(out).unwrap())
}

fn uint_mul(a: &str, b: &str) -> String {
    if a == "0" || b == "0" {
        return "0".to_string();
    }
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut res = vec![0u32; ab.len() + bb.len()];
    for (i, &da) in ab.iter().enumerate().rev() {
        for (j, &db) in bb.iter().enumerate().rev() {
            let prod = (da - b'0') as u32 * (db - b'0') as u32;
            let sum = res[i + j + 1] + prod;
            res[i + j + 1] = sum % 10;
            res[i + j] += sum / 10;
        }
    }
    let s: String = res.into_iter().map(|d| (d as u8 + b'0') as char).collect();
    trim_leading_zeros(&s)
}

/// 10進の整数の下位 64 ビット
fn low_long(digits: &str, negative: bool) -> i64 {
    let low = digits.bytes().fold(0i64, |n, d| n.wrapping_mul(10).wrapping_add(i64::from(d - b'0')));
    if negative { low.wrapping_neg() } else { low }
}

/// 10進の数字の並びを、下の桁から順に並べた 2^32 進の数にする
pub(crate) fn to_words(digits: &str) -> Vec<u32> {
    let mut words: Vec<u32> = Vec::new();
    for d in digits.bytes() {
        let mut carry = u64::from(d - b'0');
        for w in &mut words {
            let n = u64::from(*w) * 10 + carry;
            *w = n as u32;
            carry = n >> 32;
        }
        if carry > 0 {
            words.push(carry as u32);
        }
    }
    words
}

fn uint_div_rem(a: &str, b: &str) -> (String, String) {
    if uint_cmp(a, b) == Ordering::Less {
        return ("0".to_string(), trim_leading_zeros(a));
    }
    let mut q = String::new();
    let mut cur = String::new();
    for ch in a.chars() {
        if cur == "0" {
            cur.clear();
        }
        cur.push(ch);
        let cur_norm = trim_leading_zeros(&cur);
        cur = cur_norm;
        let mut digit = 0u8;
        while uint_cmp(&cur, b) != Ordering::Less {
            cur = uint_sub(&cur, b);
            digit += 1;
        }
        q.push((digit + b'0') as char);
    }
    (trim_leading_zeros(&q), trim_leading_zeros(&cur))
}

fn signed_add(a: &str, a_neg: bool, b: &str, b_neg: bool) -> (String, bool) {
    if a_neg == b_neg {
        let d = uint_add(a, b);
        (d.clone(), a_neg && d != "0")
    } else {
        match uint_cmp(a, b) {
            Ordering::Equal => ("0".to_string(), false),
            Ordering::Greater => (uint_sub(a, b), a_neg),
            Ordering::Less => (uint_sub(b, a), b_neg),
        }
    }
}

fn bd_add(a: &(String, i32, bool), b: &(String, i32, bool)) -> Value {
    let max_scale = a.1.max(b.1);
    let ad = pad_right(&a.0, (max_scale - a.1) as usize);
    let bd = pad_right(&b.0, (max_scale - b.1) as usize);
    let (digits, negative) = signed_add(&ad, a.2, &bd, b.2);
    Value::Native(NativeValue::BigDecimal {
        digits,
        scale: max_scale,
        negative,
    })
}

fn bd_cmp(a: &(String, i32, bool), b: &(String, i32, bool)) -> Ordering {
    let a_zero = a.0 == "0";
    let b_zero = b.0 == "0";
    if a_zero && b_zero {
        return Ordering::Equal;
    }
    match (a.2 && !a_zero, b.2 && !b_zero) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (neg, _) => {
            let max_scale = a.1.max(b.1);
            let ad = pad_right(&a.0, (max_scale - a.1) as usize);
            let bd = pad_right(&b.0, (max_scale - b.1) as usize);
            let ord = uint_cmp(&ad, &bd);
            if neg { ord.reverse() } else { ord }
        }
    }
}

fn bi_cmp(a: &(String, bool), b: &(String, bool)) -> Ordering {
    let a_zero = a.0 == "0";
    let b_zero = b.0 == "0";
    if a_zero && b_zero {
        return Ordering::Equal;
    }
    match (a.1 && !a_zero, b.1 && !b_zero) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (neg, _) => {
            let ord = uint_cmp(&a.0, &b.0);
            if neg { ord.reverse() } else { ord }
        }
    }
}

const ROUNDING_NECESSARY: &str = "Rounding necessary";

/// `RoundingMode.UNNECESSARY` なのに、丸めが必要なとき
fn rounding_necessary(vm: &mut Vm, line: u32) -> VmOutcome {
    let message = "丸めが必要です。RoundingMode を指定してください（ArithmeticException）".to_string();
    vm.raise_and_stop("ArithmeticException", Some(ROUNDING_NECESSARY.to_string()), message, line)
}

/// 小数点以下を `new_scale` 桁にすると、0 でない桁を捨てることになるか
fn loses_digits(digits: &str, scale: i32, new_scale: i32) -> bool {
    let dropped = usize::try_from(i64::from(scale) - i64::from(new_scale)).unwrap_or(0).min(digits.len());
    digits.as_bytes()[digits.len() - dropped..].iter().any(|d| *d != b'0')
}

fn bd_rescale(digits: &str, scale: i32, negative: bool, new_scale: i32, mode: &str) -> (String, bool) {
    if new_scale == scale {
        return (digits.to_string(), negative && digits != "0");
    }
    if new_scale > scale {
        let d = pad_right(digits, (new_scale - scale) as usize);
        return (d.clone(), negative && d != "0");
    }
    let drop = (scale - new_scale) as usize;
    if drop >= digits.len() {
        // Entire number is fractional part
        let frac = format!("{}{}", "0".repeat(drop - digits.len()), digits);
        let inc = should_round_up("0", &frac, negative, mode);
        let d = if inc { "1".to_string() } else { "0".to_string() };
        return (d.clone(), negative && d != "0");
    }
    let split = digits.len() - drop;
    let kept = trim_leading_zeros(&digits[..split]);
    let dropped = &digits[split..];
    let inc = should_round_up(&kept, dropped, negative, mode);
    let final_d = if inc { uint_add(&kept, "1") } else { kept };
    (final_d.clone(), negative && final_d != "0")
}

fn should_round_up(kept: &str, dropped: &str, negative: bool, mode: &str) -> bool {
    let all_zero = dropped.bytes().all(|b| b == b'0');
    if all_zero {
        return false;
    }
    let first = dropped.as_bytes()[0] - b'0';
    let rest_nonzero = dropped.as_bytes()[1..].iter().any(|&b| b != b'0');
    match mode {
        "UP" => true,
        "DOWN" => false,
        "CEILING" => !negative,
        "FLOOR" => negative,
        "HALF_UP" => first >= 5,
        "HALF_DOWN" => first > 5 || (first == 5 && rest_nonzero),
        "HALF_EVEN" => {
            if first > 5 || (first == 5 && rest_nonzero) {
                true
            } else if first < 5 {
                false
            } else {
                let last_kept = kept.as_bytes().last().copied().unwrap_or(b'0') - b'0';
                last_kept % 2 == 1
            }
        }
        _ => first >= 5,
    }
}

fn bd_divide(
    a: &(String, i32, bool),
    b: &(String, i32, bool),
    target_scale: Option<i32>,
    mode: &str,
) -> Result<Value, String> {
    let neg = a.2 ^ b.2;
    if let Some(sc) = target_scale {
        // Compute with 1 extra guard digit for exact rounding
        let extra = 2;
        let shift = sc + b.1 - a.1 + extra;
        let (num, den) = if shift >= 0 {
            (pad_right(&a.0, shift as usize), b.0.clone())
        } else {
            (a.0.clone(), pad_right(&b.0, (-shift) as usize))
        };
        let (q, rem) = uint_div_rem(&num, &den);
        let _q_with_rem = if rem != "0" {
            // Append non-zero sentinel digit so HALF_DOWN / HALF_EVEN / UP see exact remainder
            let mut s = q;
            s.push('1');
            if mode == "UNNECESSARY" {
                return Err(ROUNDING_NECESSARY.to_string());
            }
            let (d, n) = bd_rescale(&s, sc + extra + 1, neg, sc, mode);
            return Ok(Value::Native(NativeValue::BigDecimal {
                digits: d,
                scale: sc,
                negative: n,
            }));
        } else {
            if mode == "UNNECESSARY" && loses_digits(&q, sc + extra, sc) {
                return Err(ROUNDING_NECESSARY.to_string());
            }
            let (d, n) = bd_rescale(&q, sc + extra, neg, sc, mode);
            return Ok(Value::Native(NativeValue::BigDecimal {
                digits: d,
                scale: sc,
                negative: n,
            }));
        };
        #[allow(unreachable_code)]
        Ok(Value::Null)
    } else {
        // Exact division (up to 34 decimal places)
        let mut num = a.0.clone();
        let scale = a.1 - b.1;
        let mut extra = 0;
        loop {
            let (q, rem) = uint_div_rem(&num, &b.0);
            if rem == "0" {
                let neg_final = neg && q != "0";
                return Ok(Value::Native(NativeValue::BigDecimal {
                    digits: q,
                    scale: scale + extra,
                    negative: neg_final,
                }));
            }
            if extra >= 34 {
                return Err(
                    "Non-terminating decimal expansion; no exact representable decimal result.".to_string()
                );
            }
            num.push('0');
            extra += 1;
        }
    }
}
