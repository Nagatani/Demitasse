use crate::value::{NativeValue, Value};
use crate::vm::{Vm, VmOutcome};

pub(crate) fn dispatch_text_time(
    vm: &mut Vm,
    name: &str,
    args: &[Value],
    line: u32,
) -> Option<Result<Value, VmOutcome>> {
    match name {
        // ===== DecimalFormat & NumberFormat =====
        "DecimalFormat::new" => {
            let pat = args.first().map(|v| vm.format_value(v)).unwrap_or_else(|| "#,##0.##".to_string());
            Some(Ok(Value::Native(NativeValue::DecimalFormat(pat))))
        }
        "DecimalFormat::format" => {
            if let Some(Value::Native(NativeValue::DecimalFormat(pat))) = args.first() {
                let num = extract_number(args.get(1));
                let symbols = crate::locale::number_symbols(&vm.locale).unwrap_or((',', '.'));
                return Some(Ok(Value::str(crate::locale::localize_number(&format_decimal_pattern(num, pat), symbols))));
            }
            Some(Ok(Value::str(String::new())))
        }
        "NumberFormat::getNumberInstance"
        | "NumberFormat::getInstance"
        | "NumberFormat::getIntegerInstance"
        | "NumberFormat::getPercentInstance"
        | "NumberFormat::getCurrencyInstance" => {
            let locale = args.first().map_or_else(|| vm.locale.clone(), |v| vm.format_value(v));
            let kind = match name {
                "NumberFormat::getIntegerInstance" => Some("integer"),
                "NumberFormat::getPercentInstance" => Some("percent"),
                "NumberFormat::getCurrencyInstance" => crate::locale::currency(&locale),
                _ => Some("number"),
            };
            let is_supported = crate::locale::number_format("0", false, &locale).is_some();
            match kind.filter(|_| is_supported) {
                Some(kind) => Some(Ok(Value::Native(NativeValue::NumberFormat(kind.to_string(), locale)))),
                None => {
                    let method = name.replace("::", ".");
                    let message = format!("Demitasse の {method} は、この地域（{locale}）に対応していません");
                    Some(Err(vm.raise_and_stop("UnsupportedOperationException", None, message, line)))
                }
            }
        }
        "NumberFormat::format" => {
            if let Some(Value::Native(NativeValue::NumberFormat(kind, locale))) = args.first() {
                let num = extract_number(args.get(1));
                let is_percent = kind == "percent";
                let localize = |text: String| crate::locale::number_format(&text, is_percent, locale).unwrap_or(text);
                let s = match kind.as_str() {
                    "integer" => localize(format_decimal_pattern(num, "#,##0")),
                    "percent" => localize(format_decimal_pattern(num * 100.0, "#,##0")),
                    "number" => localize(format_decimal_pattern(num, "#,##0.###")),
                    _ => {
                        let pattern = if kind == "￥" { "#,##0" } else { "#,##0.00" };
                        let text = format_decimal_pattern(num, pattern);
                        match text.strip_prefix('-') {
                            Some(digits) => format!("-{kind}{digits}"),
                            None => format!("{kind}{text}"),
                        }
                    }
                };
                return Some(Ok(Value::str(s)));
            }
            Some(Ok(Value::str(String::new())))
        }

        // ===== Year =====
        "Year::of" => {
            let y = args.first().and_then(|v| v.as_int()).unwrap_or(2025);
            Some(Ok(Value::Native(NativeValue::Year(y))))
        }
        "Year::now" => {
            let (y, _, _) = current_ymd();
            Some(Ok(Value::Native(NativeValue::Year(y))))
        }
        "Year::isLeap" => {
            let y = match args.first() {
                Some(Value::Native(NativeValue::Year(y))) => *y,
                Some(v) => v.as_int().unwrap_or(0),
                None => 0,
            };
            Some(Ok(Value::Bool(is_leap(y))))
        }
        "Year::getValue" => {
            if let Some(Value::Native(NativeValue::Year(y))) = args.first() {
                return Some(Ok(Value::Int(*y)));
            }
            Some(Ok(Value::Int(0)))
        }
        "Year::length" => {
            if let Some(Value::Native(NativeValue::Year(y))) = args.first() {
                return Some(Ok(Value::Int(if is_leap(*y) { 366 } else { 365 })));
            }
            Some(Ok(Value::Int(365)))
        }
        "Year::plusYears" => {
            if let Some(Value::Native(NativeValue::Year(y))) = args.first() {
                let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
                return Some(Ok(Value::Native(NativeValue::Year(y + n))));
            }
            Some(Ok(Value::Null))
        }
        "Year::minusYears" => {
            if let Some(Value::Native(NativeValue::Year(y))) = args.first() {
                let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
                return Some(Ok(Value::Native(NativeValue::Year(y - n))));
            }
            Some(Ok(Value::Null))
        }

        // ===== YearMonth =====
        "YearMonth::of" => {
            let y = args.first().and_then(|v| v.as_int()).unwrap_or(2025);
            let m = match args.get(1) {
                Some(Value::Native(NativeValue::Month(mo))) => *mo,
                Some(v) => v.as_int().unwrap_or(1).clamp(1, 12) as u8,
                None => 1,
            };
            Some(Ok(Value::Native(NativeValue::YearMonth { year: y, month: m })))
        }
        "YearMonth::now" => {
            let (year, month, _) = current_ymd();
            Some(Ok(Value::Native(NativeValue::YearMonth { year, month })))
        }
        "YearMonth::parse" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let parts: Vec<&str> = s.trim().split('-').collect();
            let y = parts.first().and_then(|p| p.parse::<i32>().ok()).unwrap_or(2025);
            let m = parts.get(1).and_then(|p| p.parse::<u8>().ok()).unwrap_or(1).clamp(1, 12);
            Some(Ok(Value::Native(NativeValue::YearMonth { year: y, month: m })))
        }
        "YearMonth::getYear" => {
            if let Some(Value::Native(NativeValue::YearMonth { year, .. })) = args.first() {
                return Some(Ok(Value::Int(*year)));
            }
            Some(Ok(Value::Int(0)))
        }
        "YearMonth::getMonthValue" => {
            if let Some(Value::Native(NativeValue::YearMonth { month, .. })) = args.first() {
                return Some(Ok(Value::Int(*month as i32)));
            }
            Some(Ok(Value::Int(1)))
        }
        "YearMonth::lengthOfMonth" => {
            if let Some(Value::Native(NativeValue::YearMonth { year, month })) = args.first() {
                return Some(Ok(Value::Int(days_in_month(*year, *month) as i32)));
            }
            Some(Ok(Value::Int(30)))
        }
        "YearMonth::atDay" => {
            if let Some(Value::Native(NativeValue::YearMonth { year, month })) = args.first() {
                let d = args.get(1).and_then(|v| v.as_int()).unwrap_or(1).clamp(1, days_in_month(*year, *month) as i32) as u8;
                return Some(Ok(Value::Native(NativeValue::LocalDate { year: *year, month: *month, day: d })));
            }
            Some(Ok(Value::Null))
        }
        "YearMonth::atEndOfMonth" => {
            if let Some(Value::Native(NativeValue::YearMonth { year, month })) = args.first() {
                let d = days_in_month(*year, *month);
                return Some(Ok(Value::Native(NativeValue::LocalDate { year: *year, month: *month, day: d })));
            }
            Some(Ok(Value::Null))
        }
        "YearMonth::plusMonths" | "YearMonth::minusMonths" => {
            if let Some(Value::Native(NativeValue::YearMonth { year, month })) = args.first() {
                let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
                let delta = if name.ends_with("minusMonths") { -n } else { n };
                let total = year * 12 + (*month as i32 - 1) + delta;
                return Some(Ok(Value::Native(NativeValue::YearMonth {
                    year: total.div_euclid(12),
                    month: (total.rem_euclid(12) + 1) as u8,
                })));
            }
            Some(Ok(Value::Null))
        }

        // ===== MonthDay =====
        "MonthDay::of" => {
            let m = match args.first() {
                Some(Value::Native(NativeValue::Month(mo))) => *mo,
                Some(v) => v.as_int().unwrap_or(1).clamp(1, 12) as u8,
                None => 1,
            };
            let d = args.get(1).and_then(|v| v.as_int()).unwrap_or(1).clamp(1, 31) as u8;
            Some(Ok(Value::Native(NativeValue::MonthDay { month: m, day: d })))
        }
        "MonthDay::now" => {
            let (_, month, day) = current_ymd();
            Some(Ok(Value::Native(NativeValue::MonthDay { month, day })))
        }
        "MonthDay::getMonthValue" => {
            if let Some(Value::Native(NativeValue::MonthDay { month, .. })) = args.first() {
                return Some(Ok(Value::Int(*month as i32)));
            }
            Some(Ok(Value::Int(1)))
        }
        "MonthDay::getDayOfMonth" => {
            if let Some(Value::Native(NativeValue::MonthDay { day, .. })) = args.first() {
                return Some(Ok(Value::Int(*day as i32)));
            }
            Some(Ok(Value::Int(1)))
        }
        "MonthDay::atYear" => {
            if let Some(Value::Native(NativeValue::MonthDay { month, day })) = args.first() {
                let y = args.get(1).and_then(|v| v.as_int()).unwrap_or(2025);
                let d = (*day).min(days_in_month(y, *month));
                return Some(Ok(Value::Native(NativeValue::LocalDate { year: y, month: *month, day: d })));
            }
            Some(Ok(Value::Null))
        }

        // ===== ZoneId & ZonedDateTime =====
        "ZoneId::of" => {
            let text = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            if let Some(id) = crate::zone::zone_id(&text) {
                return Some(Ok(Value::Native(NativeValue::ZoneId(id))));
            }
            let message = format!("'{text}' は、存在しないか、Demitasse が対応していないタイムゾーンです");
            Some(Err(vm.raise_and_stop("ZoneRulesException", Some(format!("Unknown time-zone ID: {text}")), message, line)))
        }
        "ZoneId::systemDefault" => Some(Ok(Value::Native(NativeValue::ZoneId(SYSTEM_ZONE.to_string())))),
        "ZoneOffset::of" => {
            let text = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            if let Some(id) = crate::zone::zone_id(&text).filter(|id| !crate::zone::is_region(id)) {
                return Some(Ok(Value::Native(NativeValue::ZoneId(id))));
            }
            let jdk = format!("Invalid ID for ZoneOffset, invalid format: {text}");
            let message = format!("'{text}' は、+09:00 のような時差の形になっていません");
            Some(Err(vm.raise_and_stop("DateTimeException", Some(jdk), message, line)))
        }
        "ZoneOffset::ofHours" | "ZoneOffset::ofHoursMinutes" | "ZoneOffset::ofTotalSeconds" => {
            let part = |i: usize| args.get(i).and_then(Value::as_int).unwrap_or(0);
            let (hours, minutes) = (part(0), part(1));
            let error = if name == "ZoneOffset::ofTotalSeconds" {
                (!(-64_800..=64_800).contains(&hours)).then(|| "Zone offset not in valid range: -18:00 to +18:00".to_string())
            } else if !(-18..=18).contains(&hours) {
                Some(format!("Zone offset hours not in valid range: value {hours} is not in the range -18 to 18"))
            } else if hours > 0 && minutes < 0 || hours < 0 && minutes > 0 {
                let sign = if hours > 0 { "positive" } else { "negative" };
                Some(format!("Zone offset minutes and seconds must be {sign} because hours is {sign}"))
            } else if !(-59..=59).contains(&minutes) {
                Some(format!("Zone offset minutes not in valid range: value {minutes} is not in the range -59 to 59"))
            } else {
                (hours.abs() == 18 && minutes != 0).then(|| "Zone offset not in valid range: -18:00 to +18:00".to_string())
            };
            if let Some(jdk) = error {
                let message = "時差は -18:00 から +18:00 の範囲で、時と分の符号をそろえて指定してください".to_string();
                return Some(Err(vm.raise_and_stop("DateTimeException", Some(jdk), message, line)));
            }
            let seconds = if name == "ZoneOffset::ofTotalSeconds" { hours } else { hours * 3600 + minutes * 60 };
            Some(Ok(offset_value(seconds)))
        }
        "ZonedDateTime::getOffset" => {
            let Value::Native(NativeValue::ZonedDateTime { offset, .. }) = args.first()? else { return None };
            Some(Ok(offset_value(*offset)))
        }
        "ZoneOffset::getTotalSeconds" => Some(Ok(Value::Int(offset_seconds(args.first()?)?))),
        // JDK と同じく、時差の大きいほうが先
        "ZoneOffset::compareTo" => Some(Ok(Value::Int(offset_seconds(args.get(1)?)? - offset_seconds(args.first()?)?))),
        "ZonedDateTime::isBefore" => Some(Ok(Value::Bool(instant_of(args.first()?)? < instant_of(args.get(1)?)?))),
        "ZonedDateTime::isAfter" => Some(Ok(Value::Bool(instant_of(args.first()?)? > instant_of(args.get(1)?)?))),
        "ZonedDateTime::isEqual" => Some(Ok(Value::Bool(instant_of(args.first()?)? == instant_of(args.get(1)?)?))),
        "ZonedDateTime::toEpochSecond" => Some(Ok(Value::Long(instant_of(args.first()?)?.0))),
        "ZonedDateTime::withZoneSameLocal" => {
            let local = local_of(args.first()?)?;
            Some(zoned_of(vm, &local, args.get(1), line))
        }
        // 時・分・秒は実際に過ぎた時間で、日・月・年は時計の日時で数える
        _ if name.starts_with("ZonedDateTime::plus") || name.starts_with("ZonedDateTime::minus") => {
            let base = args.first()?;
            let Value::Native(NativeValue::ZonedDateTime { zone, offset, .. }) = base else { return None };
            let amount = args.get(1).and_then(Value::as_long)?;
            let (sign, unit) = match name["ZonedDateTime::".len()..].strip_prefix("plus") {
                Some(unit) => (1, unit),
                None => (-1, &name["ZonedDateTime::minus".len()..]),
            };
            let seconds = match unit {
                "Hours" => 3600,
                "Minutes" => 60,
                "Seconds" => 1,
                _ => {
                    let local = match crate::stdlib_time::dispatch_time(vm, &format!("LocalDateTime::{}", &name["ZonedDateTime::".len()..]), &[local_of(base)?, args[1].clone()], line)? {
                        Ok(local) => local,
                        Err(outcome) => return Some(Err(outcome)),
                    };
                    let moved = match zoned_of(vm, &local, Some(&Value::Native(NativeValue::ZoneId(zone.clone()))), line) {
                        Ok(moved) => moved,
                        Err(outcome) => return Some(Err(outcome)),
                    };
                    return Some(Ok(keep_offset(moved, *offset)));
                }
            };
            let (epoch, nano) = instant_of(base)?;
            Some(zoned_at(vm, epoch + sign * amount * seconds, nano, zone, line))
        }
        "ZoneId::getId" | "ZoneOffset::getId" => {
            if let Some(Value::Native(NativeValue::ZoneId(z))) = args.first() {
                return Some(Ok(Value::str(z.clone())));
            }
            Some(Ok(Value::str("UTC".to_string())))
        }
        "ZonedDateTime::of" | "LocalDateTime::atZone" => {
            let local = if args.len() == 2 {
                Ok(args[0].clone())
            } else {
                crate::stdlib_time::dispatch_time(vm, "LocalDateTime::of", &args[..args.len().checked_sub(1)?], line)?
            };
            Some(local.and_then(|local| zoned_of(vm, &local, args.last(), line)))
        }
        "ZonedDateTime::now" | "Instant::atZone" => {
            let (seconds, nano) = match args.first() {
                Some(Value::Native(NativeValue::Instant { epoch_sec, nano })) => (*epoch_sec, *nano),
                _ => {
                    let millis = crate::clock::now_millis();
                    (millis.div_euclid(1000), millis.rem_euclid(1000) as u32 * 1_000_000)
                }
            };
            let zone = match args.last() {
                Some(Value::Native(NativeValue::ZoneId(zone))) => zone.clone(),
                None => SYSTEM_ZONE.to_string(),
                _ => return Some(Err(null_zone(vm, line))),
            };
            Some(zoned_at(vm, seconds, nano, &zone, line))
        }
        "ZonedDateTime::withZoneSameInstant" => {
            let (seconds, nano) = instant_of(args.first()?)?;
            let Some(Value::Native(NativeValue::ZoneId(zone))) = args.get(1) else { return Some(Err(null_zone(vm, line))) };
            Some(zoned_at(vm, seconds, nano, zone, line))
        }
        "ZonedDateTime::toInstant" => {
            let (epoch_sec, nano) = instant_of(args.first()?)?;
            Some(Ok(Value::Native(NativeValue::Instant { epoch_sec, nano })))
        }
        "ZonedDateTime::toLocalDateTime" => {
            if let Some(Value::Native(NativeValue::ZonedDateTime { year, month, day, hour, minute, second, nano, .. })) = args.first() {
                return Some(Ok(Value::Native(NativeValue::LocalDateTime {
                    year: *year,
                    month: *month,
                    day: *day,
                    hour: *hour,
                    minute: *minute,
                    second: *second,
                    nano: *nano,
                })));
            }
            Some(Ok(Value::Null))
        }
        "ZonedDateTime::toLocalDate" => {
            if let Some(Value::Native(NativeValue::ZonedDateTime { year, month, day, .. })) = args.first() {
                return Some(Ok(Value::Native(NativeValue::LocalDate {
                    year: *year,
                    month: *month,
                    day: *day,
                })));
            }
            Some(Ok(Value::Null))
        }
        "ZonedDateTime::toLocalTime" => {
            if let Some(Value::Native(NativeValue::ZonedDateTime { hour, minute, second, nano, .. })) = args.first() {
                return Some(Ok(Value::Native(NativeValue::LocalTime {
                    hour: *hour,
                    minute: *minute,
                    second: *second,
                    nano: *nano,
                })));
            }
            Some(Ok(Value::Null))
        }
        "ZonedDateTime::getZone" => {
            if let Some(Value::Native(NativeValue::ZonedDateTime { zone, .. })) = args.first() {
                return Some(Ok(Value::Native(NativeValue::ZoneId(zone.clone()))));
            }
            Some(Ok(Value::Native(NativeValue::ZoneId("UTC".to_string()))))
        }
        // `getYear` など
        _ if name.starts_with("ZonedDateTime::get") => {
            let local = local_of(args.first()?)?;
            crate::stdlib_time::dispatch_time(vm, &format!("LocalDateTime::{}", &name["ZonedDateTime::".len()..]), &[local], line)
        }

        _ => None,
    }
}

fn extract_number(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Native(NativeValue::BigDecimal { digits, scale, negative })) => {
            let s = crate::value::format_big_decimal(digits, *scale, *negative);
            s.parse::<f64>().unwrap_or(0.0)
        }
        Some(Value::Native(n @ NativeValue::BigInteger { .. })) => n.to_java_string().parse().unwrap_or(0.0),
        Some(number) => number.as_double().unwrap_or(0.0),
        None => 0.0,
    }
}

fn format_decimal_pattern(num: f64, pat: &str) -> String {
    let is_percent = pat.ends_with('%');
    let clean_pat = pat.trim_end_matches('%');
    let val = if is_percent { num * 100.0 } else { num };
    let has_grouping = clean_pat.contains(',');
    let (int_pat, frac_pat) = if let Some(dot) = clean_pat.find('.') {
        (&clean_pat[..dot], &clean_pat[dot + 1..])
    } else {
        (clean_pat, "")
    };
    let min_frac = frac_pat.chars().filter(|&c| c == '0').count();
    let max_frac = frac_pat.chars().filter(|&c| c == '0' || c == '#').count();
    let min_int = int_pat.chars().filter(|&c| c == '0').count().max(1);

    let neg = val < 0.0;
    let abs_val = val.abs();
    let formatted = format!("{:.*}", max_frac, abs_val);
    let (raw_int, raw_frac) = if let Some(dot) = formatted.find('.') {
        (&formatted[..dot], &formatted[dot + 1..])
    } else {
        (formatted.as_str(), "")
    };

    let mut int_str = raw_int.to_string();
    while int_str.len() < min_int {
        int_str.insert(0, '0');
    }
    if has_grouping && int_str.len() > 3 {
        let chars: Vec<char> = int_str.chars().collect();
        let mut grouped = String::new();
        for (i, ch) in chars.iter().enumerate() {
            if i > 0 && (chars.len() - i) % 3 == 0 {
                grouped.push(',');
            }
            grouped.push(*ch);
        }
        int_str = grouped;
    }

    let mut frac_str = raw_frac.to_string();
    while frac_str.len() > min_frac && frac_str.ends_with('0') {
        frac_str.pop();
    }

    let mut out = String::new();
    if neg {
        out.push('-');
    }
    out.push_str(&int_str);
    if !frac_str.is_empty() {
        out.push('.');
        out.push_str(&frac_str);
    }
    if is_percent {
        out.push('%');
    }
    out
}

fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

fn days_in_month(y: i32, m: u8) -> u8 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap(y) { 29 } else { 28 },
        _ => 30,
    }
}

fn current_ymd() -> (i32, u8, u8) {
    crate::value::civil_from_days(crate::clock::now_millis().div_euclid(86_400_000))
}

/// `ZoneId.systemDefault()`
const SYSTEM_ZONE: &str = "Asia/Tokyo";

fn null_zone(vm: &mut Vm, line: u32) -> VmOutcome {
    let message = "タイムゾーンに null は指定できません（NullPointerException）".to_string();
    vm.raise_and_stop("NullPointerException", Some("zone".to_string()), message, line)
}

fn unknown_offset(vm: &mut Vm, zone: &str, line: u32) -> VmOutcome {
    let message = format!("Demitasse は、古い年の {zone} の時差に対応していません");
    vm.raise_and_stop("UnsupportedOperationException", None, message, line)
}

fn offset_value(seconds: i32) -> Value {
    let id = if seconds == 0 { "Z".to_string() } else { crate::zone::offset_text(seconds, ":") };
    Value::Native(NativeValue::ZoneId(id))
}

fn offset_seconds(value: &Value) -> Option<i32> {
    let Value::Native(NativeValue::ZoneId(id)) = value else { return None };
    crate::zone::offset_at(id, 0)
}

/// 夏時間の終わりに2回ある時刻は、できれば元と同じ時差のほうにする
fn keep_offset(moved: Value, offset: i32) -> Value {
    let Some((epoch, nano)) = instant_of(&moved) else { return moved };
    let Value::Native(NativeValue::ZonedDateTime { zone, offset: found, .. }) = &moved else { return moved };
    let local = epoch + i64::from(*found);
    if crate::zone::offset_at(zone, local - i64::from(offset)) == Some(offset) {
        return zoned_value(local, nano, zone, offset);
    }
    moved
}

/// `ZonedDateTime` の、地域の時計での日時
pub(crate) fn local_of(value: &Value) -> Option<Value> {
    let Value::Native(NativeValue::ZonedDateTime { year, month, day, hour, minute, second, nano, .. }) = value else {
        return None;
    };
    Some(Value::Native(NativeValue::LocalDateTime {
        year: *year,
        month: *month,
        day: *day,
        hour: *hour,
        minute: *minute,
        second: *second,
        nano: *nano,
    }))
}

fn local_seconds(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> i64 {
    let days = crate::stdlib_time::days_from_civil(year, month, day);
    days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second)
}

/// `ZonedDateTime` の、1970年からの秒とナノ秒
fn instant_of(value: &Value) -> Option<(i64, u32)> {
    let Value::Native(NativeValue::ZonedDateTime { year, month, day, hour, minute, second, nano, offset, .. }) = value else {
        return None;
    };
    Some((local_seconds(*year, *month, *day, *hour, *minute, *second) - i64::from(*offset), *nano))
}

fn zoned_value(local: i64, nano: u32, zone: &str, offset: i32) -> Value {
    let (year, month, day) = crate::value::civil_from_days(local.div_euclid(86_400));
    let seconds = local.rem_euclid(86_400);
    Value::Native(NativeValue::ZonedDateTime {
        year,
        month,
        day,
        hour: (seconds / 3600) as u8,
        minute: (seconds / 60 % 60) as u8,
        second: (seconds % 60) as u8,
        nano,
        zone: zone.to_string(),
        offset,
    })
}

fn zoned_at(vm: &mut Vm, seconds: i64, nano: u32, zone: &str, line: u32) -> Result<Value, VmOutcome> {
    match crate::zone::offset_at(zone, seconds) {
        Some(offset) => Ok(zoned_value(seconds + i64::from(offset), nano, zone, offset)),
        None => Err(unknown_offset(vm, zone, line)),
    }
}

fn zoned_of(vm: &mut Vm, local: &Value, zone: Option<&Value>, line: u32) -> Result<Value, VmOutcome> {
    let Some(Value::Native(NativeValue::ZoneId(zone))) = zone else { return Err(null_zone(vm, line)) };
    let Value::Native(NativeValue::LocalDateTime { year, month, day, hour, minute, second, nano }) = local else {
        let message = "日時に null は指定できません（NullPointerException）".to_string();
        return Err(vm.raise_and_stop("NullPointerException", Some("localDateTime".to_string()), message, line));
    };
    match crate::zone::resolve(zone, local_seconds(*year, *month, *day, *hour, *minute, *second)) {
        Some((local, offset)) => Ok(zoned_value(local, *nano, zone, offset)),
        None => Err(unknown_offset(vm, zone, line)),
    }
}

/// `value` を、`base` と同じタイムゾーンの日時に直す
pub(crate) fn in_zone_of(value: &Value, base: &Value) -> Option<Value> {
    let Value::Native(NativeValue::ZonedDateTime { zone, .. }) = base else { return None };
    let (seconds, nano) = instant_of(value)?;
    let offset = crate::zone::offset_at(zone, seconds)?;
    Some(zoned_value(seconds + i64::from(offset), nano, zone, offset))
}
