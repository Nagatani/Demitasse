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
                return Some(Ok(Value::str(format_decimal_pattern(num, pat))));
            }
            Some(Ok(Value::str(String::new())))
        }
        "NumberFormat::getNumberInstance"
        | "NumberFormat::getInstance"
        | "NumberFormat::getIntegerInstance"
        | "NumberFormat::getPercentInstance"
        | "NumberFormat::getCurrencyInstance" => {
            let locale = args.first().map_or_else(|| "ja_JP".to_string(), |v| vm.format_value(v));
            let kind = match name {
                "NumberFormat::getIntegerInstance" => Some("integer"),
                "NumberFormat::getPercentInstance" => Some("percent"),
                "NumberFormat::getCurrencyInstance" => match locale.as_str() {
                    "ja_JP" => Some("￥"),
                    "en_US" => Some("$"),
                    "en_GB" => Some("£"),
                    _ => None,
                },
                _ => Some("number"),
            };
            // 数の区切り方が、日本や米国と違う地域には対応しない
            let is_supported = locale.is_empty() || ["ja", "en", "zh", "ko"].iter().any(|l| locale.starts_with(l));
            match kind.filter(|_| is_supported) {
                Some(kind) => Some(Ok(Value::Native(NativeValue::NumberFormat(kind.to_string())))),
                None => {
                    let method = name.replace("::", ".");
                    let message = format!("Demitasse の {method} は、この地域（{locale}）に対応していません");
                    Some(Err(vm.raise_and_stop("UnsupportedOperationException", None, message, line)))
                }
            }
        }
        "NumberFormat::format" => {
            if let Some(Value::Native(NativeValue::NumberFormat(kind))) = args.first() {
                let num = extract_number(args.get(1));
                let s = match kind.as_str() {
                    "integer" => format_decimal_pattern(num, "#,##0"),
                    "percent" => format!("{}%", format_decimal_pattern(num * 100.0, "#,##0")),
                    "￥" | "$" | "£" => {
                        let pattern = if kind == "￥" { "#,##0" } else { "#,##0.00" };
                        let text = format_decimal_pattern(num, pattern);
                        match text.strip_prefix('-') {
                            Some(digits) => format!("-{kind}{digits}"),
                            None => format!("{kind}{text}"),
                        }
                    }
                    _ => format_decimal_pattern(num, "#,##0.###"),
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
            let z = args.first().map(|v| vm.format_value(v)).unwrap_or_else(|| "UTC".to_string());
            Some(Ok(Value::Native(NativeValue::ZoneId(z))))
        }
        "ZoneId::systemDefault" => Some(Ok(Value::Native(NativeValue::ZoneId("Asia/Tokyo".to_string())))),
        "ZoneId::getId" => {
            if let Some(Value::Native(NativeValue::ZoneId(z))) = args.first() {
                return Some(Ok(Value::str(z.clone())));
            }
            Some(Ok(Value::str("UTC".to_string())))
        }
        "ZonedDateTime::of" => {
            let (year, month, day, hour, minute, second, nano, zone) = if args.len() == 2 {
                let zone = match &args[1] {
                    Value::Native(NativeValue::ZoneId(z)) => z.clone(),
                    other => vm.format_value(other),
                };
                match &args[0] {
                    Value::Native(NativeValue::LocalDateTime { year, month, day, hour, minute, second, nano }) => {
                        (*year, *month, *day, *hour, *minute, *second, *nano, zone)
                    }
                    _ => (2025, 1, 1, 0, 0, 0, 0, zone),
                }
            } else {
                let y = args.first().and_then(|v| v.as_int()).unwrap_or(2025);
                let mo = args.get(1).and_then(|v| v.as_int()).unwrap_or(1) as u8;
                let d = args.get(2).and_then(|v| v.as_int()).unwrap_or(1) as u8;
                let h = args.get(3).and_then(|v| v.as_int()).unwrap_or(0) as u8;
                let mi = args.get(4).and_then(|v| v.as_int()).unwrap_or(0) as u8;
                let s = args.get(5).and_then(|v| v.as_int()).unwrap_or(0) as u8;
                let ns = args.get(6).and_then(|v| v.as_int()).unwrap_or(0) as u32;
                let z = match args.get(7) {
                    Some(Value::Native(NativeValue::ZoneId(z))) => z.clone(),
                    Some(other) => vm.format_value(other),
                    None => "UTC".to_string(),
                };
                (y, mo, d, h, mi, s, ns, z)
            };
            Some(Ok(Value::Native(NativeValue::ZonedDateTime {
                year,
                month,
                day,
                hour,
                minute,
                second,
                nano,
                zone,
            })))
        }
        "ZonedDateTime::now" => {
            let (year, month, day) = current_ymd();
            let zone = match args.first() {
                Some(Value::Native(NativeValue::ZoneId(z))) => z.clone(),
                _ => "UTC".to_string(),
            };
            Some(Ok(Value::Native(NativeValue::ZonedDateTime {
                year,
                month,
                day,
                hour: 0,
                minute: 0,
                second: 0,
                nano: 0,
                zone,
            })))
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

        _ => None,
    }
}

fn extract_number(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Double(d)) => *d,
        Some(Value::Int(n)) => *n as f64,
        Some(Value::Native(NativeValue::BigDecimal { digits, scale, negative })) => {
            let s = crate::value::format_big_decimal(digits, *scale, *negative);
            s.parse::<f64>().unwrap_or(0.0)
        }
        _ => 0.0,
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
