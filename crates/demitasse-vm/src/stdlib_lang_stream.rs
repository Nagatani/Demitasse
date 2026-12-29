use crate::value::{ClosureValue, Value};
use crate::vm::{Vm, VmOutcome};
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) fn dispatch_lang_stream(
    vm: &mut Vm,
    name: &str,
    args: &[Value],
    line: u32,
) -> Option<Result<Value, VmOutcome>> {
    match name {
        // ===== Stream extras =====
        "Stream::empty" => Some(Ok(Value::Stream(Vec::new()))),
        "Stream::toArray" => {
            let items = match args.first() {
                Some(Value::Stream(v)) => v.clone(),
                _ => Vec::new(),
            };
            Some(Ok(Value::new_array(items)))
        }
        "Optional::stream" => match args.first() {
            Some(Value::Optional(Some(v))) => Some(Ok(Value::Stream(vec![(**v).clone()]))),
            _ => Some(Ok(Value::Stream(Vec::new()))),
        },
        "Stream::concat" => {
            let mut out = match args.first() {
                Some(Value::Stream(v)) => v.clone(),
                _ => Vec::new(),
            };
            if let Some(Value::Stream(v)) = args.get(1) {
                out.extend(v.iter().cloned());
            }
            Some(Ok(Value::Stream(out)))
        }
        // ===== Collectors extras =====
        "Collectors::toCollection" => {
            let (Some(Value::Stream(items)), Some(Value::Closure(supplier))) = (args.first(), args.get(1)) else {
                return Some(Ok(Value::Null));
            };
            let collection = try_vm!(vm.call_closure_sync(supplier, Vec::new(), line));
            for item in items {
                match &collection {
                    Value::Set(set) => {
                        try_vm!(vm.set_add(set, item.clone(), line));
                    }
                    Value::List(list) => list.borrow_mut().push(item.clone()),
                    _ => {
                        try_vm!(vm.exec_native("PriorityQueue::add", &[collection.clone(), item.clone()], line));
                    }
                }
            }
            Some(Ok(collection))
        }
        "Collectors::finish" => {
            let (Some(collected), Some(Value::Closure(finish))) = (args.first(), args.get(1)) else {
                return Some(Ok(Value::Null));
            };
            Some(vm.call_closure_sync(finish, vec![collected.clone()], line))
        }
        "Collectors::teeing" => {
            let [Value::Stream(items), first, second, Value::Closure(merge)] = args else {
                return Some(Ok(Value::Null));
            };
            let a = try_vm!(collect_group(vm, Some(first), items.clone(), line));
            let b = try_vm!(collect_group(vm, Some(second), items.clone(), line));
            Some(vm.call_closure_sync(merge, vec![a, b], line))
        }
        "Collectors::joining3" => {
            let items = match args.first() {
                Some(Value::Stream(v)) => v.clone(),
                _ => Vec::new(),
            };
            let delim = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            let prefix = args.get(2).map(|v| vm.format_value(v)).unwrap_or_default();
            let suffix = args.get(3).map(|v| vm.format_value(v)).unwrap_or_default();
            let parts: Vec<String> = items.iter().map(|v| vm.format_value(v)).collect();
            Some(Ok(Value::str(format!("{}{}{}", prefix, parts.join(&delim), suffix))))
        }
        "Collectors::summingInt" => {
            let items = match args.first() {
                Some(Value::Stream(v)) => v.clone(),
                _ => Vec::new(),
            };
            let Some(Value::Closure(func)) = args.get(1).cloned() else {
                return Some(Ok(Value::Int(0)));
            };
            let mut sum = 0i32;
            for item in items {
                match vm.call_closure_sync(&func, vec![item], line) {
                    Ok(Value::Int(n)) => sum = sum.wrapping_add(n),
                    Ok(Value::Double(d)) => sum = sum.wrapping_add(d as i32),
                    Ok(_) => {}
                    Err(o) => return Some(Err(o)),
                }
            }
            Some(Ok(Value::Int(sum)))
        }
        "Collectors::summingDouble" => {
            let items = match args.first() {
                Some(Value::Stream(v)) => v.clone(),
                _ => Vec::new(),
            };
            let Some(Value::Closure(func)) = args.get(1).cloned() else {
                return Some(Ok(Value::Double(0.0)));
            };
            let mut sum = 0.0f64;
            for item in items {
                match vm.call_closure_sync(&func, vec![item], line) {
                    Ok(Value::Double(d)) => sum += d,
                    Ok(Value::Int(n)) => sum += n as f64,
                    Ok(_) => {}
                    Err(o) => return Some(Err(o)),
                }
            }
            Some(Ok(Value::Double(sum)))
        }
        "Collectors::averaging" => {
            let items = match args.first() {
                Some(Value::Stream(v)) => v.clone(),
                _ => Vec::new(),
            };
            let Some(Value::Closure(func)) = args.get(1).cloned() else {
                return Some(Ok(Value::Double(0.0)));
            };
            if items.is_empty() {
                return Some(Ok(Value::Double(0.0)));
            }
            let n = items.len() as f64;
            let mut sum = 0.0f64;
            for item in items {
                match vm.call_closure_sync(&func, vec![item], line) {
                    Ok(Value::Double(d)) => sum += d,
                    Ok(Value::Int(k)) => sum += k as f64,
                    Ok(Value::Long(k)) => sum += k as f64,
                    Ok(_) => {}
                    Err(o) => return Some(Err(o)),
                }
            }
            Some(Ok(Value::Double(sum / n)))
        }
        "Collectors::groupingBy" => {
            let items = match args.first() {
                Some(Value::Stream(v)) => v.clone(),
                _ => Vec::new(),
            };
            let Some(Value::Closure(classifier)) = args.get(1).cloned() else {
                return Some(Ok(Value::new_map(Vec::new())));
            };
            let map_val = if let Some(Value::Closure(sup)) = args.get(2).cloned() {
                match vm.call_closure_sync(&sup, vec![], line) {
                    Ok(v) => v,
                    Err(o) => return Some(Err(o)),
                }
            } else {
                Value::new_map(Vec::new())
            };
            if let Value::Map(ref rc) = map_val {
                for item in items {
                    let key = try_vm!(vm.call_closure_sync(&classifier, vec![item.clone()], line));
                    if let Some(Value::List(bucket)) = try_vm!(vm.map_get_for_compute(rc, &key, line)) {
                        bucket.borrow_mut().push(item);
                    } else {
                        try_vm!(vm.map_insert_computed(rc, key, Value::new_list(vec![item]), line));
                    }
                }
                let groups = rc.borrow().entries();
                for (k, bucket) in groups {
                    let Value::List(bucket) = bucket else { continue };
                    let bucket = bucket.borrow().clone();
                    let collected = match collect_group(vm, args.get(3), bucket, line) {
                        Ok(v) => v,
                        Err(o) => return Some(Err(o)),
                    };
                    if let Err(o) = vm.map_put(rc, k, collected, line) {
                        return Some(Err(o));
                    }
                }
            }
            Some(Ok(map_val))
        }
        "Collectors::partitioningBy" => {
            let items = match args.first() {
                Some(Value::Stream(v)) => v.clone(),
                _ => Vec::new(),
            };
            let Some(Value::Closure(pred)) = args.get(1).cloned() else {
                return Some(Ok(Value::new_map(Vec::new())));
            };
            let mut trues = Vec::new();
            let mut falses = Vec::new();
            for item in items {
                match vm.call_closure_sync(&pred, vec![item.clone()], line) {
                    Ok(Value::Bool(true)) => trues.push(item),
                    Ok(_) => falses.push(item),
                    Err(o) => return Some(Err(o)),
                }
            }
            let mut entries = Vec::with_capacity(2);
            for (key, group) in [(false, falses), (true, trues)] {
                match collect_group(vm, args.get(2), group, line) {
                    Ok(v) => entries.push((Value::Bool(key), v)),
                    Err(o) => return Some(Err(o)),
                }
            }
            Some(Ok(Value::new_map(entries)))
        }
        "Collectors::toMap" => {
            let items = match args.first() {
                Some(Value::Stream(v)) => v.clone(),
                _ => Vec::new(),
            };
            let (Some(Value::Closure(key_fn)), Some(Value::Closure(val_fn))) =
                (args.get(1).cloned(), args.get(2).cloned())
            else {
                return Some(Ok(Value::new_map(Vec::new())));
            };
            let merge_fn = match args.get(3).cloned() {
                Some(Value::Closure(c)) => Some(c),
                _ => None,
            };
            let map = match args.get(4) {
                Some(Value::Closure(factory)) => try_vm!(vm.call_closure_sync(factory, Vec::new(), line)),
                _ => Value::new_map(Vec::new()),
            };
            if let Value::Map(rc) = &map {
                for item in items {
                    let k = try_vm!(vm.call_closure_sync(&key_fn, vec![item.clone()], line));
                    let v = try_vm!(vm.call_closure_sync(&val_fn, vec![item], line));
                    if let Some(merge) = &merge_fn {
                        try_vm!(vm.map_merge(rc, k, v, merge, line));
                    } else {
                        try_vm!(vm.reject_null(&v, "Collectors.toMap の値", line));
                        let old = try_vm!(vm.map_put(rc, k.clone(), v.clone(), line));
                        if let Some(old) = old {
                            let (k, old, v) = (vm.format_value(&k), vm.format_value(&old), vm.format_value(&v));
                            let outcome = vm.raise_exception_jdk(
                                "IllegalStateException",
                                Some(format!("Duplicate key {k} (attempted merging values {old} and {v})")),
                                format!("Collectors.toMap のキー '{k}' が重複しています（値: {old} と {v}）。重複したときの値の決め方を、3番目の引数で指定してください"),
                                line,
                            );
                            return Some(outcome.map_or(Ok(Value::Null), Err));
                        }
                    }
                }
            }
            Some(Ok(map))
        }

        // ===== java.lang.Character =====
        "Character::isDigit" => Some(Ok(Value::Bool(crate::value::decimal_digit(arg_char(args.first())).is_some()))),
        "Character::isLetter" | "Character::isAlphabetic" => {
            Some(Ok(Value::Bool(arg_char(args.first()).is_alphabetic())))
        }
        "Character::isLetterOrDigit" => {
            let c = arg_char(args.first());
            Some(Ok(Value::Bool(c.is_alphabetic() || crate::value::decimal_digit(c).is_some())))
        },
        "Character::isWhitespace" => Some(Ok(Value::Bool(crate::vm::is_java_space(arg_char(args.first()))))),
        "Character::isUpperCase" => Some(Ok(Value::Bool(arg_char(args.first()).is_uppercase()))),
        "Character::isLowerCase" => Some(Ok(Value::Bool(arg_char(args.first()).is_lowercase()))),
        "Character::toUpperCase" => {
            let c = arg_char(args.first());
            // 'ß' のように、大文字が2文字になるものは変わらない
            let mut upper = c.to_uppercase();
            let upper = if upper.len() == 1 { upper.next().unwrap_or(c) } else { c };
            Some(Ok(Value::Char(upper as u32 as u16)))
        }
        "Character::toLowerCase" => {
            let c = arg_char(args.first());
            Some(Ok(Value::Char(c.to_lowercase().next().unwrap_or(c) as u32 as u16)))
        }
        "Character::compare" => {
            let (a, b) = (arg_char(args.first()) as i32, arg_char(args.get(1)) as i32);
            Some(Ok(Value::Int(a - b)))
        }
        "CharSequence::range" => {
            let units: Vec<u16> = args.first()?.to_java_string().encode_utf16().collect();
            let (start, end) = (arg_i64(args.get(1)), arg_i64(args.get(2)));
            if start < 0 || start > end || end > units.len() as i64 {
                let msg = format!("Range [{start}, {end}) out of bounds for length {}", units.len());
                return Some(match vm.raise_exception("IndexOutOfBoundsException", msg, line) {
                    Some(o) => Err(o),
                    None => Ok(Value::Null),
                });
            }
            let part = String::from_utf16_lossy(&units[start as usize..end as usize]);
            Some(Ok(Value::str(part)))
        }
        "Character::getNumericValue" => {
            let c = arg_char(args.first());
            let v = c.to_digit(36).or_else(|| crate::value::decimal_digit(c)).map_or(-1, |d| d as i32);
            Some(Ok(Value::Int(v)))
        }
        "Character::toString" => Some(Ok(Value::str(arg_char(args.first()).to_string()))),

        // ===== java.lang.Integer / Double extras =====
        "Integer::valueOf" => match args.first() {
            Some(Value::Int(n)) => Some(Ok(Value::Int(*n))),
            value @ Some(Value::Str(_) | Value::Null) => {
                let radix = args.get(1).cloned().unwrap_or(Value::Int(10));
                Some(vm.exec_native("Integer::parseIntRadix", &[value?.clone(), radix], line))
            }
            _ => Some(Ok(Value::Int(0))),
        },
        "Integer::toString" => Some(Ok(Value::str(args.first().map(|v| vm.format_value(v)).unwrap_or_default()))),
        "Integer::compare" => {
            let a = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            let b = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            Some(Ok(Value::Int(a.cmp(&b) as i32)))
        }
        "Integer::max" => {
            let a = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            let b = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            Some(Ok(Value::Int(a.max(b))))
        }
        "Integer::min" => {
            let a = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            let b = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            Some(Ok(Value::Int(a.min(b))))
        }
        "Integer::sum" => {
            let a = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            let b = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            Some(Ok(Value::Int(a.wrapping_add(b))))
        }
        "Integer::signum" => {
            let a = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            Some(Ok(Value::Int(a.signum())))
        }
        "Integer::toBinaryString" => {
            let a = args.first().and_then(|v| v.as_int()).unwrap_or(0) as u32;
            Some(Ok(Value::str(format!("{:b}", a))))
        }
        "Integer::toHexString" => {
            let a = args.first().and_then(|v| v.as_int()).unwrap_or(0) as u32;
            Some(Ok(Value::str(format!("{:x}", a))))
        }
        "Integer::toOctalString" => {
            let a = args.first().and_then(|v| v.as_int()).unwrap_or(0) as u32;
            Some(Ok(Value::str(format!("{:o}", a))))
        }
        "Integer::toUnsignedString" => {
            let a = args.first().and_then(|v| v.as_int()).unwrap_or(0) as u32;
            let radix = args.get(1).and_then(|v| v.as_int()).unwrap_or(10);
            let s = match radix {
                2 => format!("{:b}", a),
                8 => format!("{:o}", a),
                16 => format!("{:x}", a),
                10 => a.to_string(),
                r if (2..=36).contains(&r) => {
                    let mut n = a;
                    if n == 0 {
                        "0".to_string()
                    } else {
                        let mut chars = Vec::new();
                        let base = r as u32;
                        while n > 0 {
                            let d = (n % base) as u8;
                            chars.push(if d < 10 { (b'0' + d) as char } else { (b'a' + d - 10) as char });
                            n /= base;
                        }
                        chars.into_iter().rev().collect()
                    }
                }
                _ => a.to_string(),
            };
            Some(Ok(Value::str(s)))
        }
        "Long::toUnsignedString" => {
            let a = match args.first() {
                Some(Value::Long(n)) => *n as u64,
                Some(Value::Int(n)) => (*n as i64) as u64,
                _ => 0u64,
            };
            let radix = args.get(1).and_then(|v| v.as_int()).unwrap_or(10);
            let s = match radix {
                2 => format!("{:b}", a),
                8 => format!("{:o}", a),
                16 => format!("{:x}", a),
                10 => a.to_string(),
                r if (2..=36).contains(&r) => {
                    let mut n = a;
                    if n == 0 {
                        "0".to_string()
                    } else {
                        let mut chars = Vec::new();
                        let base = r as u64;
                        while n > 0 {
                            let d = (n % base) as u8;
                            chars.push(if d < 10 { (b'0' + d) as char } else { (b'a' + d - 10) as char });
                            n /= base;
                        }
                        chars.into_iter().rev().collect()
                    }
                }
                _ => a.to_string(),
            };
            Some(Ok(Value::str(s)))
        }
        "Comparator::comparingWith" => {
            if let (Some(Value::Closure(key_fn)), Some(Value::Closure(key_comp))) =
                (args.first().cloned(), args.get(1).cloned())
            {
                return Some(Ok(Value::Closure(Rc::new(ClosureValue::ComparingWith(
                    key_fn, key_comp,
                )))));
            }
            Some(Ok(Value::Null))
        }
        "Math::absLong" => {
            let a = match args.first() {
                Some(Value::Long(n)) => *n,
                Some(Value::Int(n)) => *n as i64,
                _ => 0,
            };
            Some(Ok(Value::Long(a.wrapping_abs())))
        }
        "Math::absFloat" => {
            let a = match args.first() {
                Some(Value::Float(f)) => *f,
                Some(Value::Double(d)) => *d as f32,
                Some(Value::Int(n)) => *n as f32,
                _ => 0.0,
            };
            Some(Ok(Value::Float(a.abs())))
        }
        "Math::addExactInt" | "Math::subtractExactInt" | "Math::multiplyExactInt" => {
            let [a, b] = [0, 1].map(|i| args.get(i).and_then(|v| v.as_int()).unwrap_or(0));
            let result = match name {
                "Math::addExactInt" => a.checked_add(b),
                "Math::subtractExactInt" => a.checked_sub(b),
                _ => a.checked_mul(b),
            };
            match result {
                Some(n) => Some(Ok(Value::Int(n))),
                None => Some(vm.raise_exact_overflow("int", "integer overflow", line)),
            }
        }
        "Math::addExactLong" | "Math::subtractExactLong" | "Math::multiplyExactLong" => {
            let [a, b] = [0, 1].map(|i| match args.get(i) {
                Some(Value::Long(n)) => *n,
                Some(Value::Int(n)) => i64::from(*n),
                _ => 0,
            });
            let result = match name {
                "Math::addExactLong" => a.checked_add(b),
                "Math::subtractExactLong" => a.checked_sub(b),
                _ => a.checked_mul(b),
            };
            match result {
                Some(n) => Some(Ok(Value::Long(n))),
                None => Some(vm.raise_exact_overflow("long", "long overflow", line)),
            }
        }

        "Double::valueOf" => match args.first() {
            Some(Value::Double(d)) => Some(Ok(Value::Double(*d))),
            Some(Value::Int(n)) => Some(Ok(Value::Double(*n as f64))),
            Some(Value::Str(s)) => match crate::format_check::parse_double(s) {
                Some(d) => Some(Ok(Value::Double(d))),
                None => {
                    if let Some(o) = vm.raise_exception_jdk("NumberFormatException", Some(crate::format_check::double_error(s)), format!("実数に変換できません: '{}'", s), line) {
                        return Some(Err(o));
                    }
                    Some(Ok(Value::Double(0.0)))
                }
            },
            _ => Some(raise_null_text(vm, ("length", "in"), "double 型の小数", line).map_or(Ok(Value::Double(0.0)), Err)),
        },
        "Double::toString" => Some(Ok(Value::str(args.first().map(|v| vm.format_value(v)).unwrap_or_default()))),
        "Double::isNaN" => Some(Ok(Value::Bool(number_f64(args.first()).is_nan()))),
        "Double::isInfinite" => Some(Ok(Value::Bool(number_f64(args.first()).is_infinite()))),
        "Double::isFinite" => Some(Ok(Value::Bool(number_f64(args.first()).is_finite()))),
        "Double::compare" => {
            let a = number_f64(args.first());
            let b = number_f64(args.get(1));
            Some(Ok(Value::Int(a.total_cmp(&b) as i32)))
        }
        "Double::max" => Some(Ok(Value::Double(number_f64(args.first()).max(number_f64(args.get(1)))))),
        "Double::min" => Some(Ok(Value::Double(number_f64(args.first()).min(number_f64(args.get(1)))))),
        "Double::sum" => Some(Ok(Value::Double(number_f64(args.first()) + number_f64(args.get(1))))),

        // ===== java.lang.Math extras =====
        "Math::sin" => Some(Ok(Value::Double(number_f64(args.first()).sin()))),
        "Math::cos" => Some(Ok(Value::Double(number_f64(args.first()).cos()))),
        "Math::tan" => Some(Ok(Value::Double(number_f64(args.first()).tan()))),
        "Math::asin" => Some(Ok(Value::Double(number_f64(args.first()).asin()))),
        "Math::acos" => Some(Ok(Value::Double(number_f64(args.first()).acos()))),
        "Math::atan" => Some(Ok(Value::Double(number_f64(args.first()).atan()))),
        "Math::atan2" => Some(Ok(Value::Double(number_f64(args.first()).atan2(number_f64(args.get(1)))))),
        "Math::log" => Some(Ok(Value::Double(number_f64(args.first()).ln()))),
        "Math::log10" => Some(Ok(Value::Double(number_f64(args.first()).log10()))),
        "Math::exp" => Some(Ok(Value::Double(number_f64(args.first()).exp()))),
        "Math::cbrt" => Some(Ok(Value::Double(number_f64(args.first()).cbrt()))),
        "Math::hypot" => Some(Ok(Value::Double(number_f64(args.first()).hypot(number_f64(args.get(1)))))),
        "Math::signum" => {
            let d = number_f64(args.first());
            let r = if d == 0.0 || d.is_nan() { d } else { d.signum() };
            Some(Ok(Value::Double(r)))
        }
        "Math::toRadians" => Some(Ok(Value::Double(number_f64(args.first()).to_radians()))),
        "Math::toDegrees" => Some(Ok(Value::Double(number_f64(args.first()).to_degrees()))),
        "Math::clampInt" | "Math::clampLong" => {
            let v = arg_i64(args.first());
            let lo = arg_i64(args.get(1));
            let hi = arg_i64(args.get(2));
            let res = v.max(lo).min(hi);
            Some(Ok(if name == "Math::clampLong" {
                Value::Long(res)
            } else {
                Value::Int(res as i32)
            }))
        }
        "Math::clampDouble" => {
            let v = number_f64(args.first());
            let lo = number_f64(args.get(1));
            let hi = number_f64(args.get(2));
            Some(Ok(Value::Double(v.clamp(lo, hi))))
        }

        // ===== java.lang.String extras =====
        "String::join" => {
            let delim = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let parts: Vec<String> = if args.len() == 2 {
                match &args[1] {
                    Value::List(rc) | Value::Array(rc) => {
                        rc.borrow().iter().map(|v| vm.format_value(v)).collect()
                    }
                    Value::Set(rc) => {
                        rc.borrow().iter().map(|v| vm.format_value(v)).collect()
                    }
                    other => vec![vm.format_value(other)],
                }
            } else {
                args[1..].iter().map(|v| vm.format_value(v)).collect()
            };
            Some(Ok(Value::str(parts.join(&delim))))
        }
        "String::indexOf" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let needle = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            let from = arg_i32(args.get(2)).max(0) as usize;
            let len = s.encode_utf16().count();
            let found = crate::vm::utf16_index_of(&s, &needle, from.min(len));
            Some(Ok(Value::Int(found)))
        }
        "String::startsWith" => {
            let s: Vec<u16> = args.first().map(|v| vm.format_value(v)).unwrap_or_default().encode_utf16().collect();
            let prefix: Vec<u16> = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default().encode_utf16().collect();
            let offset = usize::try_from(arg_i32(args.get(2))).ok();
            let rest = offset.and_then(|i| s.get(i..));
            Some(Ok(Value::Bool(rest.is_some_and(|r| r.starts_with(&prefix)))))
        }
        "String::regionMatches" => {
            let (ignore_case, args) = match args {
                [s, Value::Bool(b), rest @ ..] => (*b, [std::slice::from_ref(s), rest].concat()),
                _ => (false, args.to_vec()),
            };
            let units = |i: usize| -> Vec<u16> {
                args.get(i).map(|v| v.to_java_string()).unwrap_or_default().encode_utf16().collect()
            };
            let (a, b) = (units(0), units(2));
            let (at, bt, len) = (i64::from(arg_i32(args.get(1))), i64::from(arg_i32(args.get(3))), arg_i32(args.get(4)));
            let fold = |u: u16| match char::from_u32(u32::from(u)) {
                Some(c) if ignore_case => c.to_uppercase().next().and_then(|c| c.to_lowercase().next()).map_or(u32::from(u), u32::from),
                _ => u32::from(u),
            };
            let end = i64::from(len);
            let matches = at >= 0
                && bt >= 0
                && at + end <= a.len() as i64
                && bt + end <= b.len() as i64
                && (0..end.max(0)).all(|i| fold(a[(at + i) as usize]) == fold(b[(bt + i) as usize]));
            Some(Ok(Value::Bool(matches)))
        }
        "String::lastIndexOf" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let needle = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            let from = args.get(2).map(|v| arg_i32(Some(v)));
            Some(Ok(Value::Int(crate::vm::utf16_last_index_of(&s, &needle, from))))
        }
        "String::codePointCount" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let begin = arg_i32(args.get(1));
            let end = arg_i32(args.get(2));
            let units: Vec<u16> = s.encode_utf16().collect();
            if begin < 0 || end < begin || (end as usize) > units.len() {
                if let Some(o) = vm.raise_exception_jdk(
                    "IndexOutOfBoundsException",
                    Some(format!("Range [{}, {}) out of bounds for length {}", begin, end, units.len())),
                    format!("codePointCount({}, {}) が文字列の範囲外です（長さ: {}）", begin, end, units.len()),
                    line,
                ) {
                    return Some(Err(o));
                }
                return Some(Ok(Value::Int(0)));
            }
            let count = char::decode_utf16(units[begin as usize..end as usize].iter().copied()).count() as i32;
            Some(Ok(Value::Int(count)))
        }
        "String::codePointAt" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let idx = arg_i32(args.get(1));
            let units: Vec<u16> = s.encode_utf16().collect();
            if idx < 0 || (idx as usize) >= units.len() {
                if let Some(o) = vm.raise_exception_jdk(
                    "StringIndexOutOfBoundsException",
                    Some(format!("Index {} out of bounds for length {}", idx, units.len())),
                    format!("codePointAt({}) が文字列の範囲外です（長さ: {}）", idx, units.len()),
                    line,
                ) {
                    return Some(Err(o));
                }
                return Some(Ok(Value::Int(0)));
            }
            let i = idx as usize;
            let u = units[i];
            if (0xD800..=0xDBFF).contains(&u) && i + 1 < units.len() {
                let u2 = units[i + 1];
                if (0xDC00..=0xDFFF).contains(&u2) {
                    let cp = 0x10000 + (((u as u32 - 0xD800) << 10) | (u2 as u32 - 0xDC00));
                    return Some(Ok(Value::Int(cp as i32)));
                }
            }
            Some(Ok(Value::Int(u as i32)))
        }
        "String::intern" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(Value::Str(vm.intern_string(&s))))
        }
        "String::toCharArray" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let chars: Vec<Value> = s.encode_utf16().map(Value::Char).collect();
            Some(Ok(Value::new_array(chars)))
        }
        "String::contentEquals" => {
            let text = |i: usize| args.get(i).map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(Value::Bool(text(0) == text(1))))
        }
        "String::compareTo" => {
            let a = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let b = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(Value::Int(crate::vm::compare_strings(&a, &b))))
        }
        "String::compareToIgnoreCase" => {
            let a = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let b = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(Value::Int(crate::vm::compare_strings_ignore_case(&a, &b))))
        }
        "String::concat" => {
            let a = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let b = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            if b.is_empty() {
                return args.first().cloned().map(Ok);
            }
            Some(Ok(Value::str(format!("{}{}", a, b))))
        }
        "String::chars" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let codes: Vec<Value> = s.encode_utf16().map(|c| Value::Int(i32::from(c))).collect();
            Some(Ok(Value::Stream(codes)))
        }
        "Stream::ofNullable" => {
            let value = args.first().cloned().unwrap_or(Value::Null);
            Some(Ok(Value::Stream(if matches!(value, Value::Null) { Vec::new() } else { vec![value] })))
        }
        "LongStream::range" | "LongStream::rangeClosed" => {
            let bound = |i: usize| args.get(i).and_then(Value::as_long).unwrap_or(0);
            let (start, end) = (bound(0), bound(1));
            let count = i128::from(end) - i128::from(start) + i128::from(name == "LongStream::rangeClosed");
            let count = usize::try_from(count.max(0)).unwrap_or(usize::MAX);
            try_vm!(vm.check_stream_length(count, line));
            Some(Ok(Value::Stream((0..count).map(|i| Value::Long(start + i as i64)).collect())))
        }
        "Character::toChars" => {
            let code = arg_i32(args.first());
            let Some(c) = u32::try_from(code).ok().and_then(char::from_u32) else {
                let message = format!("Not a valid Unicode code point: 0x{code:X}");
                let shown = format!("文字コード {code} に当たる文字はありません（IllegalArgumentException）");
                return Some(Err(vm.raise_and_stop("IllegalArgumentException", Some(message), shown, line)));
            };
            let units = c.encode_utf16(&mut [0; 2]).iter().map(|&u| Value::Char(u)).collect();
            Some(Ok(Value::new_array(units)))
        }
        "StringBuilder::repeat" => {
            let count = arg_i32(args.get(2));
            if count < 0 {
                let shown = format!("StringBuilder.repeat に負の回数（{count}）は指定できません（IllegalArgumentException）");
                let message = format!("count is negative: {count}");
                return Some(Err(vm.raise_and_stop("IllegalArgumentException", Some(message), shown, line)));
            }
            if let Some(Value::StringBuilder(rc)) = args.first() {
                let part = match args.get(1) {
                    // 1つ目の引数が数値なら、文字コードとして扱う
                    Some(Value::Int(code)) => u32::try_from(*code).ok().and_then(char::from_u32).map(String::from).unwrap_or_default(),
                    other => other.map(|v| vm.format_value(v)).unwrap_or_default(),
                };
                try_vm!(vm.check_stream_length(part.len().saturating_mul(count as usize), line));
                rc.borrow_mut().push_str(&part.repeat(count as usize));
            }
            Some(Ok(args[0].clone()))
        }
        "StringBuilder::setLength" => {
            if let Some(Value::StringBuilder(rc)) = args.first() {
                let requested = arg_i32(args.get(1));
                if requested < 0 {
                    let outcome = vm.raise_exception_jdk(
                        "StringIndexOutOfBoundsException",
                        Some(format!("String index out of range: {requested}")),
                        format!("StringBuilder.setLength に負の長さ（{requested}）は指定できません"),
                        line,
                    );
                    return Some(outcome.map_or(Ok(Value::Null), Err));
                }
                let new_len = arg_i32(args.get(1)).max(0) as usize;
                let mut s = rc.borrow_mut();
                let cur_chars: Vec<char> = s.chars().collect();
                if new_len < cur_chars.len() {
                    *s = cur_chars[..new_len].iter().collect();
                } else if new_len > cur_chars.len() {
                    for _ in 0..(new_len - cur_chars.len()) {
                        s.push('\0');
                    }
                }
            }
            Some(Ok(Value::Null))
        }
        "StringBuilder::withCapacity" => {
            let capacity = arg_i32(args.first());
            if capacity < 0 {
                let outcome = vm.raise_exception("NegativeArraySizeException", capacity.to_string(), line);
                return Some(outcome.map_or(Ok(Value::Null), Err));
            }
            Some(Ok(Value::StringBuilder(Rc::new(RefCell::new(String::new())))))
        }
        "MethodRef::bind" => {
            if matches!(args.first(), Some(Value::Null)) {
                let message = "null のメソッド参照は作れません（NullPointerException）".to_string();
                return Some(Err(vm.raise_and_stop("NullPointerException", None, message, line)));
            }
            args.get(1).cloned().map(Ok)
        }
        "System::getenv" => Some(Ok(Value::Null)),
        "System::getProperty" => {
            let value = match args.first().map(|v| vm.format_value(v)).as_deref() {
                Some("line.separator") => Value::str("\n".to_string()),
                Some("file.separator") => Value::str("/".to_string()),
                Some("java.version" | "java.specification.version") => Value::str("25".to_string()),
                _ => args.get(1).cloned().unwrap_or(Value::Null),
            };
            Some(Ok(value))
        }
        "StringBuilder::appendCodePoint" => {
            let code = arg_i32(args.get(1));
            let Some(c) = u32::try_from(code).ok().and_then(char::from_u32) else {
                let message = format!("{code} は文字のコードポイントではありません（IllegalArgumentException）");
                let jdk = Some(format!("Not a valid Unicode code point: 0x{code:X}"));
                return Some(Err(vm.raise_and_stop("IllegalArgumentException", jdk, message, line)));
            };
            if let Some(Value::StringBuilder(rc)) = args.first() {
                rc.borrow_mut().push(c);
            }
            args.first().cloned().map(Ok)
        }
        "StringBuilder::insert" => {
            if let Some(Value::StringBuilder(rc)) = args.first() {
                try_vm!(check_sb_range(vm, rc, arg_i32(args.get(1)), None, "insert", line));
                let offset = arg_i32(args.get(1)).max(0) as usize;
                let ins = args.get(2).map(|v| vm.format_value(v)).unwrap_or_default();
                let mut s = rc.borrow_mut();
                let mut chars: Vec<char> = s.chars().collect();
                let idx = offset.min(chars.len());
                let ins_chars: Vec<char> = ins.chars().collect();
                chars.splice(idx..idx, ins_chars);
                *s = chars.into_iter().collect();
                return Some(Ok(args[0].clone()));
            }
            Some(Ok(Value::Null))
        }
        "StringBuilder::delete" => {
            if let Some(Value::StringBuilder(rc)) = args.first() {
                let len = crate::vm::utf16_len(&rc.borrow()) as i32;
                let to = arg_i32(args.get(2)).min(len);
                try_vm!(check_sb_range(vm, rc, arg_i32(args.get(1)), Some(to), "delete", line));
                let start = arg_i32(args.get(1)).max(0) as usize;
                let end = arg_i32(args.get(2)).max(0) as usize;
                let mut s = rc.borrow_mut();
                let mut chars: Vec<char> = s.chars().collect();
                let a = start.min(chars.len());
                let b = end.min(chars.len()).max(a);
                chars.drain(a..b);
                *s = chars.into_iter().collect();
                return Some(Ok(args[0].clone()));
            }
            Some(Ok(Value::Null))
        }
        "StringBuilder::deleteCharAt" => {
            if let Some(Value::StringBuilder(rc)) = args.first() {
                try_vm!(check_sb_index(vm, rc, arg_i32(args.get(1)), "deleteCharAt", line));
                let idx = arg_i32(args.get(1)).max(0) as usize;
                let mut s = rc.borrow_mut();
                let mut chars: Vec<char> = s.chars().collect();
                if idx < chars.len() {
                    chars.remove(idx);
                    *s = chars.into_iter().collect();
                }
                return Some(Ok(args[0].clone()));
            }
            Some(Ok(Value::Null))
        }
        "StringBuilder::setCharAt" => {
            if let Some(Value::StringBuilder(rc)) = args.first() {
                try_vm!(check_sb_index(vm, rc, arg_i32(args.get(1)), "setCharAt", line));
                let idx = arg_i32(args.get(1)).max(0) as usize;
                let ch = match args.get(2) {
                    Some(Value::Char(c)) => char::from_u32(*c as u32).unwrap_or('\0'),
                    Some(Value::Int(n)) => char::from_u32(*n as u32).unwrap_or('\0'),
                    _ => '\0',
                };
                let mut chars: Vec<char> = rc.borrow().chars().collect();
                if idx < chars.len() {
                    chars[idx] = ch;
                    *rc.borrow_mut() = chars.into_iter().collect();
                }
            }
            Some(Ok(Value::Null))
        }
        "StringBuilder::replace" => {
            if let Some(Value::StringBuilder(rc)) = args.first() {
                let len = crate::vm::utf16_len(&rc.borrow()) as i32;
                let to = arg_i32(args.get(2)).min(len);
                try_vm!(check_sb_range(vm, rc, arg_i32(args.get(1)), Some(to), "replace", line));
                let start = arg_i32(args.get(1)).max(0) as usize;
                let end = arg_i32(args.get(2)).max(0) as usize;
                let rep = args.get(3).map(|v| v.to_java_string()).unwrap_or_default();
                let chars: Vec<char> = rc.borrow().chars().collect();
                let s = start.min(chars.len());
                let e = end.min(chars.len()).max(s);
                let mut out = String::new();
                for &c in &chars[..s] {
                    out.push(c);
                }
                out.push_str(&rep);
                for &c in &chars[e..] {
                    out.push(c);
                }
                *rc.borrow_mut() = out;
                return Some(Ok(args[0].clone()));
            }
            Some(Ok(Value::Null))
        }
        "StringBuilder::charAt" => {
            if let Some(Value::StringBuilder(rc)) = args.first() {
                try_vm!(check_sb_index(vm, rc, arg_i32(args.get(1)), "charAt", line));
                let idx = arg_i32(args.get(1));
                let s = rc.borrow();
                if idx >= 0 {
                    if let Some(ch) = crate::vm::utf16_char_at(&s, idx as usize) {
                        return Some(Ok(Value::Char(ch)));
                    }
                }
            }
            Some(Ok(Value::Char(0)))
        }
        "StringBuilder::substring" => {
            if let Some(Value::StringBuilder(rc)) = args.first() {
                let to = args.get(2).map(|v| arg_i32(Some(v)));
                try_vm!(check_sb_range(vm, rc, arg_i32(args.get(1)), to, "substring", line));
                let s = rc.borrow();
                let ulen = crate::vm::utf16_len(&s);
                let start = (arg_i32(args.get(1)).max(0) as usize).min(ulen);
                let end = if args.len() >= 3 {
                    (arg_i32(args.get(2)).max(0) as usize).min(ulen).max(start)
                } else {
                    ulen
                };
                if let Some(sub) = crate::vm::utf16_substring(&s, start, end) {
                    return Some(Ok(Value::str(sub)));
                }
            }
            Some(Ok(Value::str(String::new())))
        }
        "StringBuilder::isEmpty" => {
            Some(Ok(Value::Bool(matches!(args.first(), Some(Value::StringBuilder(rc)) if rc.borrow().is_empty()))))
        }
        "StringBuilder::indexOf" => {
            if let Some(Value::StringBuilder(rc)) = args.first() {
                let s = rc.borrow();
                let sub = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
                let from = if args.len() >= 3 {
                    arg_i32(args.get(2)).max(0) as usize
                } else {
                    0
                };
                return Some(Ok(Value::Int(crate::vm::utf16_index_of(&s, &sub, from))));
            }
            Some(Ok(Value::Int(-1)))
        }
        "StringBuilder::lastIndexOf" => {
            if let Some(Value::StringBuilder(rc)) = args.first() {
                let s = rc.borrow();
                let sub = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
                let from = if args.len() >= 3 {
                    Some(arg_i32(args.get(2)))
                } else {
                    None
                };
                return Some(Ok(Value::Int(crate::vm::utf16_last_index_of(&s, &sub, from))));
            }
            Some(Ok(Value::Int(-1)))
        }
        "Integer::refEq" => {
            let res = match (args.first(), args.get(1)) {
                (Some(Value::Null), Some(Value::Null)) => true,
                (Some(Value::Int(a)), Some(Value::Int(b))) => a == b && (-128..=127).contains(a),
                (Some(Value::Long(a)), Some(Value::Long(b))) => a == b && (-128..=127).contains(a),
                (Some(Value::Char(a)), Some(Value::Char(b))) => a == b && *a <= 127,
                (Some(Value::Bool(a)), Some(Value::Bool(b))) => a == b,
                // `Double` と `Float` は、値が同じでも別のオブジェクトになる
                (Some(Value::Double(_) | Value::Float(_)), _) => false,
                // 型パラメータの値などは、ラッパー型とは限らない
                (Some(a), Some(b)) => vm.values_ref_equal(a, b),
                _ => false,
            };
            Some(Ok(Value::Bool(res)))
        }
        "String::lines" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let lines: Vec<Value> = s.lines().map(|l| Value::str(l.to_string())).collect();
            Some(Ok(Value::Stream(lines)))
        }
        "String::indent" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            if s.is_empty() {
                return Some(Ok(Value::str(String::new())));
            }
            let normalized = s.replace("\r\n", "\n").replace('\r', "\n");
            let mut lines: Vec<&str> = normalized.split('\n').collect();
            if normalized.ends_with('\n') {
                lines.pop();
            }
            let mut out = String::new();
            for l in lines {
                if n > 0 {
                    for _ in 0..n {
                        out.push(' ');
                    }
                    out.push_str(l);
                } else if n < 0 {
                    let remove_max = (-n) as usize;
                    let mut removed = 0usize;
                    let mut byte_idx = 0usize;
                    for (idx, ch) in l.char_indices() {
                        if removed < remove_max && ch.is_whitespace() {
                            removed += 1;
                            byte_idx = idx + ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                    out.push_str(&l[byte_idx..]);
                } else {
                    out.push_str(l);
                }
                out.push('\n');
            }
            Some(Ok(Value::str(out)))
        }
        "String::stripIndent" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            // 最後の行は、空白だけでも字下げの幅に数える（改行で終わる文字列の最後は、空の行）
            let lines: Vec<&str> = s.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
            let indent = |l: &str| l.chars().take_while(|c| c.is_whitespace()).count();
            let counted = lines.iter().enumerate().filter(|(i, l)| i + 1 == lines.len() || !l.trim().is_empty());
            let min_indent = counted.map(|(_, l)| indent(l)).min().unwrap_or(0);
            let strip = |l: &&str| l.chars().skip(min_indent).collect::<String>().trim_end().to_string();
            let stripped: Vec<String> = lines.iter().map(strip).collect();
            Some(Ok(Value::str(stripped.join("\n"))))
        }
        "Number::doubleValue" => Some(Ok(Value::Double(number_f64(args.first())))),
        "Number::floatValue" => Some(Ok(Value::Float(match args.first() {
            Some(Value::Float(n)) => *n,
            Some(Value::Int(n)) => *n as f32,
            Some(Value::Long(n)) => *n as f32,
            other => number_f64(other) as f32,
        }))),
        "Number::intValue" => Some(Ok(Value::Int(match args.first() {
            Some(Value::Int(n)) => *n,
            Some(Value::Long(n)) => *n as i32,
            other => number_f64(other) as i32,
        }))),
        "Number::longValue" => Some(Ok(Value::Long(match args.first() {
            Some(Value::Int(n)) => i64::from(*n),
            Some(Value::Long(n)) => *n,
            other => number_f64(other) as i64,
        }))),
        "Long::parseLong" | "Long::valueOf" => {
            if let Some(Value::Long(n)) = args.first() {
                return Some(Ok(Value::Long(*n)));
            }
            if let Some(Value::Int(n)) = args.first() {
                return Some(Ok(Value::Long(*n as i64)));
            }
            let radix = args.get(1).cloned().unwrap_or(Value::Int(10));
            Some(vm.exec_native("Long::parseLongRadix", &[args.first()?.clone(), radix], line))
        }
        "Long::toString" => Some(Ok(Value::str(arg_i64(args.first()).to_string()))),
        "Long::compare" => Some(Ok(Value::Int(arg_i64(args.first()).cmp(&arg_i64(args.get(1))) as i32))),
        "Long::max" => Some(Ok(Value::Long(arg_i64(args.first()).max(arg_i64(args.get(1)))))),
        "Long::min" => Some(Ok(Value::Long(arg_i64(args.first()).min(arg_i64(args.get(1)))))),
        "Long::sum" => Some(Ok(Value::Long(arg_i64(args.first()).wrapping_add(arg_i64(args.get(1)))))),
        "Long::signum" => Some(Ok(Value::Int(arg_i64(args.first()).signum() as i32))),
        "Long::hashCode" => {
            let n = arg_i64(args.first());
            Some(Ok(Value::Int((n ^ ((n as u64) >> 32) as i64) as i32)))
        }
        "Float::parseFloat" | "Float::valueOf" => {
            if let Some(Value::Float(f)) = args.first() {
                return Some(Ok(Value::Float(*f)));
            }
            if matches!(args.first(), None | Some(Value::Null)) {
                return Some(raise_null_text(vm, ("length", "in"), "float 型の小数", line).map_or(Ok(Value::Float(0.0)), Err));
            }
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            // 10進数は、`double` を通さずに読む（2回丸めないため）
            let direct = s.trim().trim_end_matches(['f', 'F', 'd', 'D']).parse::<f32>().ok();
            match crate::format_check::parse_double(&s).map(|d| direct.filter(|_| d.is_finite()).unwrap_or(d as f32)) {
                Some(f) => Some(Ok(Value::Float(f))),
                None => Some(match vm.raise_exception_jdk(
                    "NumberFormatException",
                    Some(crate::format_check::double_error(&s)),
                    format!("文字列 '{}' を float 型に変換できません（NumberFormatException）", s),
                    line,
                ) {
                    Some(o) => Err(o),
                    None => Ok(Value::Float(0.0)),
                }),
            }
        }
        "Float::toString" => {
            let f = args.first().and_then(|v| v.as_float()).unwrap_or(0.0);
            Some(Ok(Value::str(Value::Float(f).to_java_string())))
        }
        "Float::isNaN" => Some(Ok(Value::Bool(args.first().and_then(|v| v.as_float()).unwrap_or(0.0).is_nan()))),
        "Float::isInfinite" => Some(Ok(Value::Bool(args.first().and_then(|v| v.as_float()).unwrap_or(0.0).is_infinite()))),
        "Float::isFinite" => Some(Ok(Value::Bool(args.first().and_then(|v| v.as_float()).unwrap_or(0.0).is_finite()))),
        "Float::compare" => {
            let a = args.first().and_then(|v| v.as_float()).unwrap_or(0.0);
            let b = args.get(1).and_then(|v| v.as_float()).unwrap_or(0.0);
            Some(Ok(Value::Int(a.total_cmp(&b) as i32)))
        }
        "Float::hashCode" => {
            let f = args.first().and_then(|v| v.as_float()).unwrap_or(0.0);
            Some(Ok(Value::Int(f.to_bits() as i32)))
        }
        "Integer::hashCode" => Some(Ok(Value::Int(arg_i32(args.first())))),
        "Short::parseShort" | "Byte::parseByte" => {
            let handlers = vm.handler_count();
            let parsed = try_vm!(vm.exec_native("Integer::parseIntRadix", &[args.first()?.clone(), Value::Int(10)], line));
            let (min, max, ty) = if name == "Short::parseShort" { (-32768, 32767, "short") } else { (-128, 127, "byte") };
            let n = arg_i32(Some(&parsed));
            if vm.handler_count() == handlers && !(min..=max).contains(&n) {
                let jdk = Some(format!("Value out of range. Value:\"{}\" Radix:10", vm.format_value(&args[0])));
                let message = format!("{n} は {ty} 型の範囲（{min}〜{max}）に入りません（NumberFormatException）");
                return Some(Err(vm.raise_and_stop("NumberFormatException", jdk, message, line)));
            }
            Some(Ok(parsed))
        }
        "Short::valueOf" | "Byte::valueOf" | "Short::hashCode" | "Byte::hashCode" => Some(Ok(Value::Int(arg_i32(args.first())))),
        "Short::toUnsignedInt" => Some(Ok(Value::Int(arg_i32(args.first()) & 0xffff))),
        "Byte::toUnsignedInt" => Some(Ok(Value::Int(arg_i32(args.first()) & 0xff))),
        "Short::toString" | "Byte::toString" => Some(Ok(Value::str(arg_i32(args.first()).to_string()))),
        "Short::compare" | "Byte::compare" => Some(Ok(Value::Int(arg_i32(args.first()) - arg_i32(args.get(1))))),
        "Character::forDigit" => {
            let digit = u32::try_from(arg_i32(args.first())).ok();
            let radix = u32::try_from(arg_i32(args.get(1))).ok().filter(|r| (2..=36).contains(r));
            let c = digit.zip(radix).and_then(|(d, r)| char::from_digit(d, r)).unwrap_or('\0');
            Some(Ok(Value::Char(c as u16)))
        }
        "Character::digit" => {
            let radix = u32::try_from(arg_i32(args.get(1))).ok().filter(|r| (2..=36).contains(r));
            let c = arg_char(args.first());
            let digit = radix.and_then(|r| c.to_digit(36).or_else(|| crate::value::decimal_digit(c)).filter(|d| *d < r));
            Some(Ok(Value::Int(digit.map_or(-1, |d| d as i32))))
        }
        "Integer::reverse" => Some(Ok(Value::Int(arg_i32(args.first()).reverse_bits()))),
        "Integer::reverseBytes" => Some(Ok(Value::Int(arg_i32(args.first()).swap_bytes()))),
        "Integer::highestOneBit" => {
            let n = arg_i32(args.first()) as u32;
            Some(Ok(Value::Int((if n == 0 { 0 } else { 1u32 << (31 - n.leading_zeros()) }) as i32)))
        }
        "Integer::lowestOneBit" => {
            let n = arg_i32(args.first());
            Some(Ok(Value::Int(n & n.wrapping_neg())))
        }
        "Integer::rotateLeft" => Some(Ok(Value::Int(arg_i32(args.first()).rotate_left(arg_i32(args.get(1)) as u32 & 31)))),
        "Integer::rotateRight" => Some(Ok(Value::Int(arg_i32(args.first()).rotate_right(arg_i32(args.get(1)) as u32 & 31)))),
        "Long::toBinaryString" => Some(Ok(Value::str(format!("{:b}", arg_i64(args.first()))))),
        "Long::toHexString" => Some(Ok(Value::str(format!("{:x}", arg_i64(args.first()))))),
        "Long::toOctalString" => Some(Ok(Value::str(format!("{:o}", arg_i64(args.first()))))),
        "Double::toHexString" => Some(Ok(Value::str(crate::vm::double_to_hex(number_f64(args.first()))))),
        "Long::reverse" => Some(Ok(Value::Long(arg_i64(args.first()).reverse_bits()))),
        "Long::reverseBytes" => Some(Ok(Value::Long(arg_i64(args.first()).swap_bytes()))),
        "Long::highestOneBit" => {
            let n = arg_i64(args.first()) as u64;
            Some(Ok(Value::Long((if n == 0 { 0 } else { 1u64 << (63 - n.leading_zeros()) }) as i64)))
        }
        "Long::lowestOneBit" => {
            let n = arg_i64(args.first());
            Some(Ok(Value::Long(n & n.wrapping_neg())))
        }
        "Long::rotateLeft" => Some(Ok(Value::Long(arg_i64(args.first()).rotate_left(arg_i32(args.get(1)) as u32 & 63)))),
        "Long::rotateRight" => Some(Ok(Value::Long(arg_i64(args.first()).rotate_right(arg_i32(args.get(1)) as u32 & 63)))),
        "Integer::bitCount" => Some(Ok(Value::Int(arg_i32(args.first()).count_ones() as i32))),
        "Integer::numberOfTrailingZeros" => Some(Ok(Value::Int(arg_i32(args.first()).trailing_zeros() as i32))),
        "Integer::numberOfLeadingZeros" => Some(Ok(Value::Int(arg_i32(args.first()).leading_zeros() as i32))),
        "Long::bitCount" => Some(Ok(Value::Int(arg_i64(args.first()).count_ones() as i32))),
        "Long::numberOfTrailingZeros" => Some(Ok(Value::Int(arg_i64(args.first()).trailing_zeros() as i32))),
        "Long::numberOfLeadingZeros" => Some(Ok(Value::Int(arg_i64(args.first()).leading_zeros() as i32))),
        "Math::rint" => {
            let x = args.first().and_then(|v| v.as_double()).unwrap_or(0.0);
            Some(Ok(Value::Double(x.round_ties_even())))
        }
        "Character::hashCode" => Some(Ok(Value::Int(arg_char(args.first()) as i32))),
        "Character::valueOf" => Some(Ok(args.first().cloned().unwrap_or(Value::Null))),
        "Boolean::valueOf" | "Boolean::parseBoolean" => Some(Ok(match args.first() {
            Some(Value::Str(s)) => Value::Bool(s.eq_ignore_ascii_case("true")),
            Some(v @ Value::Bool(_)) => v.clone(),
            _ => Value::Bool(false),
        })),
        "Boolean::toString" => Some(Ok(Value::str(args.first().map(|v| v.to_java_string()).unwrap_or_default()))),
        "Boolean::compare" | "Boolean::logicalAnd" | "Boolean::logicalOr" | "Boolean::logicalXor" => {
            let a = matches!(args.first(), Some(Value::Bool(true)));
            let b = matches!(args.get(1), Some(Value::Bool(true)));
            Some(Ok(match name {
                "Boolean::compare" => Value::Int(i32::from(a) - i32::from(b)),
                "Boolean::logicalAnd" => Value::Bool(a && b),
                "Boolean::logicalOr" => Value::Bool(a || b),
                _ => Value::Bool(a != b),
            }))
        }
        "Boolean::hashCode" => {
            let b = matches!(args.first(), Some(Value::Bool(true)));
            Some(Ok(Value::Int(if b { 1231 } else { 1237 })))
        }
        "Double::hashCode" => {
            let bits = number_f64(args.first()).to_bits();
            Some(Ok(Value::Int((bits ^ (bits >> 32)) as i32)))
        }
        "Math::toIntExact" => {
            let n = arg_i64(args.first());
            Some(match i32::try_from(n) {
                Ok(n) => Ok(Value::Int(n)),
                Err(_) => match vm.raise_exception("ArithmeticException", "integer overflow".to_string(), line) {
                    Some(o) => Err(o),
                    None => Ok(Value::Null),
                },
            })
        }
        "Integer::decode" => {
            if matches!(args.first(), None | Some(Value::Null)) {
                return Some(raise_null_text(vm, ("isEmpty", "nm"), "int 型の整数", line).map_or(Ok(Value::Null), Err));
            }
            let text = args.first().map(|v| v.to_java_string()).unwrap_or_default();
            let (sign, digits) = match text.strip_prefix('-') {
                Some(rest) => (-1, rest),
                None => (1, text.strip_prefix('+').unwrap_or(&text)),
            };
            let hex = ["0x", "0X", "#"].iter().find_map(|p| digits.strip_prefix(p));
            let (radix, digits) = match (hex, digits.strip_prefix('0')) {
                (Some(rest), _) => (16, rest),
                (None, Some(rest)) if !rest.is_empty() => (8, rest),
                _ => (10, digits),
            };
            let is_digits = !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix));
            let value = i64::from_str_radix(digits, radix).ok().and_then(|n| i32::try_from(sign * n).ok());
            if let Some(n) = value.filter(|_| is_digits) {
                return Some(Ok(Value::Int(n)));
            }
            let shown = if text.is_empty() {
                "Zero length string".to_string()
            } else if digits.starts_with(['-', '+']) {
                "Sign character in wrong position".to_string()
            } else {
                let suffix = if radix == 10 { String::new() } else { format!(" under radix {radix}") };
                format!("For input string: \"{}{digits}\"{suffix}", if sign < 0 { "-" } else { "" })
            };
            Some(vm.raise_exception("NumberFormatException", shown, line).map_or(Ok(Value::Null), Err))
        }
        "Integer::compareUnsigned" => {
            let (a, b) = (arg_i32(args.first()) as u32, arg_i32(args.get(1)) as u32);
            Some(Ok(Value::Int(a.cmp(&b) as i32)))
        }
        "Long::compareUnsigned" => {
            let (a, b) = (arg_i64(args.first()) as u64, arg_i64(args.get(1)) as u64);
            Some(Ok(Value::Int(a.cmp(&b) as i32)))
        }
        "Integer::divideUnsigned" | "Integer::remainderUnsigned" | "Long::divideUnsigned"
        | "Long::remainderUnsigned" => {
            let is_int = name.starts_with("Integer");
            let unsigned = |v: Option<&Value>| if is_int { arg_i32(v) as u32 as u64 } else { arg_i64(v) as u64 };
            let (a, b) = (unsigned(args.first()), unsigned(args.get(1)));
            if b == 0 {
                let message = "/ by zero".to_string();
                return Some(vm.raise_exception("ArithmeticException", message, line).map_or(Ok(Value::Null), Err));
            }
            let n = if name.ends_with("divideUnsigned") { a / b } else { a % b };
            Some(Ok(if is_int { Value::Int(n as i32) } else { Value::Long(n as i64) }))
        }
        "Double::doubleToRawLongBits" => Some(Ok(Value::Long(number_f64(args.first()).to_bits() as i64))),
        "Double::doubleToLongBits" => {
            let d = number_f64(args.first());
            Some(Ok(Value::Long(if d.is_nan() { 0x7ff8_0000_0000_0000 } else { d.to_bits() as i64 })))
        }
        "Double::longBitsToDouble" => Some(Ok(Value::Double(f64::from_bits(arg_i64(args.first()) as u64)))),
        "Float::floatToIntBits" | "Float::floatToRawIntBits" => {
            let f = number_f64(args.first()) as f32;
            Some(Ok(Value::Int(if f.is_nan() { 0x7fc0_0000 } else { f.to_bits() as i32 })))
        }
        "Float::intBitsToFloat" => Some(Ok(Value::Float(f32::from_bits(arg_i32(args.first()) as u32)))),
        "Math::fma" => {
            let [a, b, c] = [0, 1, 2].map(|i| args.get(i).and_then(|v| v.as_double()).unwrap_or(0.0));
            Some(Ok(Value::Double(a.mul_add(b, c))))
        }
        "Math::ceilDiv" | "Math::ceilMod" | "Math::ceilDivLong" | "Math::ceilModLong" => {
            let (a, b) = (arg_i64(args.first()), arg_i64(args.get(1)));
            if b == 0 {
                let message = "/ by zero".to_string();
                return Some(vm.raise_exception("ArithmeticException", message, line).map_or(Ok(Value::Null), Err));
            }
            let rem = a.wrapping_rem(b);
            // 割り切れず、答えが正なら、商を1つ大きい側へ丸める
            let adjust = rem != 0 && (rem < 0) == (b < 0);
            let res = match (name.starts_with("Math::ceilDiv"), adjust) {
                (true, _) => a.wrapping_div(b).wrapping_add(adjust as i64),
                (false, true) => rem - b,
                (false, false) => rem,
            };
            Some(Ok(if name.ends_with("Long") { Value::Long(res) } else { Value::Int(res as i32) }))
        }
        "Math::floorDiv" | "Math::floorMod" | "Math::floorDivLong" | "Math::floorModLong" => {
            let (a, b) = (arg_i64(args.first()), arg_i64(args.get(1)));
            if b == 0 {
                return Some(match vm.raise_exception("ArithmeticException", "/ by zero".to_string(), line) {
                    Some(o) => Err(o),
                    None => Ok(Value::Null),
                });
            }
            let rem = a.wrapping_rem(b);
            // 余りの符号が除数と逆なら、商を1つ小さい側へ丸める
            let adjust = rem != 0 && (rem < 0) != (b < 0);
            let res = if name.starts_with("Math::floorDiv") {
                a.wrapping_div(b) - adjust as i64
            } else if adjust {
                rem + b
            } else {
                rem
            };
            Some(Ok(if name.ends_with("Long") {
                Value::Long(res)
            } else {
                Value::Int(res as i32)
            }))
        }
        "Math::maxFloat" | "Math::minFloat" => {
            let a = args.first().and_then(|v| v.as_float()).unwrap_or(0.0);
            let b = args.get(1).and_then(|v| v.as_float()).unwrap_or(0.0);
            Some(Ok(Value::Float(if name == "Math::maxFloat" {
                crate::vm::java_max(a.into(), b.into()) as f32
            } else {
                -crate::vm::java_max((-a).into(), (-b).into()) as f32
            })))
        }
        "Math::roundFloat" => {
            let a = args.first().and_then(|v| v.as_float()).unwrap_or(0.0) as f64;
            Some(Ok(Value::Int(crate::vm::java_round(a) as i32)))
        }

        _ => None,
    }
}

fn arg_i64(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Long(n)) => *n,
        Some(Value::Int(n)) => *n as i64,
        Some(Value::Char(c)) => *c as i64,
        Some(Value::Double(d)) => *d as i64,
        Some(Value::Float(f)) => *f as i64,
        _ => 0,
    }
}

fn arg_i32(v: Option<&Value>) -> i32 {
    match v {
        Some(Value::Int(n)) => *n,
        Some(Value::Char(c)) => *c as i32,
        Some(Value::Double(d)) => *d as i32,
        _ => 0,
    }
}

fn arg_char(v: Option<&Value>) -> char {
    match v {
        Some(Value::Char(c)) => char::from_u32(*c as u32).unwrap_or('\u{FFFD}'),
        Some(Value::Int(n)) => char::from_u32(*n as u32).unwrap_or('\0'),
        _ => '\0',
    }
}

/// `Number` として扱う `Integer`・`Long`・`Float`・`Double` の値
fn number_f64(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Double(d)) => *d,
        Some(Value::Float(n)) => f64::from(*n),
        Some(Value::Long(n)) => *n as f64,
        Some(Value::Int(n)) => f64::from(*n),
        Some(Value::Char(c)) => f64::from(*c),
        _ => 0.0,
    }
}

fn check_sb_index(
    vm: &mut Vm,
    sb: &Rc<RefCell<String>>,
    index: i32,
    method: &str,
    line: u32,
) -> Result<(), VmOutcome> {
    let len = crate::vm::utf16_len(&sb.borrow()) as i32;
    if (0..len).contains(&index) {
        return Ok(());
    }
    Err(vm.raise_and_stop(
        "StringIndexOutOfBoundsException",
        Some(format!("Index {index} out of bounds for length {len}")),
        format!("StringBuilder.{method}({index}) が範囲外です（長さ: {len}）"),
        line,
    ))
}

/// `to` を省略したら、末尾までの範囲とみなす
fn check_sb_range(
    vm: &mut Vm,
    sb: &Rc<RefCell<String>>,
    from: i32,
    to: Option<i32>,
    method: &str,
    line: u32,
) -> Result<(), VmOutcome> {
    let len = crate::vm::utf16_len(&sb.borrow()) as i32;
    let to = to.unwrap_or(len);
    if 0 <= from && from <= to && to <= len {
        return Ok(());
    }
    Err(vm.raise_and_stop(
        "StringIndexOutOfBoundsException",
        Some(format!("Range [{from}, {to}) out of bounds for length {len}")),
        format!("StringBuilder.{method} の範囲 {from}〜{to} が範囲外です（長さ: {len}）"),
        line,
    ))
}

/// `groupingBy` などの1つの組を、下流のコレクター（なければ List）で集める
fn collect_group(vm: &mut Vm, downstream: Option<&Value>, group: Vec<Value>, line: u32) -> Result<Value, VmOutcome> {
    match downstream {
        Some(Value::Closure(f)) => vm.call_closure_sync(f, vec![Value::Stream(group)], line),
        _ => Ok(Value::new_list(group)),
    }
}

impl Vm {
    /// `Math.addExact` などの結果が、型の範囲を超えたときの例外
    fn raise_exact_overflow(&mut self, ty: &str, message: &str, line: u32) -> Result<Value, VmOutcome> {
        let shown = format!("{ty} の計算でオーバーフローが発生しました（{message}）");
        match self.raise_exception_jdk("ArithmeticException", Some(message.to_string()), shown, line) {
            Some(outcome) => Err(outcome),
            None => Ok(Value::Int(0)),
        }
    }
}

/// `Double.valueOf(null)` など、文字列の引数が `null` のときの例外。`call` は、JDK が最初に呼ぶメソッドと、その変数の名前
fn raise_null_text(vm: &mut Vm, call: (&str, &str), target: &str, line: u32) -> Option<VmOutcome> {
    vm.raise_exception_jdk(
        "NullPointerException",
        Some(format!("Cannot invoke \"String.{}()\" because \"{}\" is null", call.0, call.1)),
        format!("null を {target}に変換できません（NullPointerException）"),
        line,
    )
}
