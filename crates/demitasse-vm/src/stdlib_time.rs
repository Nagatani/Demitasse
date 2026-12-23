use crate::value::{civil_from_days, day_of_week_name, month_name, NativeValue, Value};
use crate::vm::{Vm, VmOutcome};
use std::cmp::Ordering;

pub(crate) fn dispatch_time(
    vm: &mut Vm,
    name: &str,
    args: &[Value],
    line: u32,
) -> Option<Result<Value, VmOutcome>> {
    match name {
        // ===== DayOfWeek / Month / ChronoUnit constants & methods =====
        "DayOfWeek::const" | "DayOfWeek::of" => {
            let v = args.first().and_then(|x| x.as_int()).unwrap_or(1).clamp(1, 7) as u8;
            Some(Ok(Value::Native(NativeValue::DayOfWeek(v))))
        }
        "DayOfWeek::valueOf" | "Month::valueOf" => {
            let text = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let is_month = name == "Month::valueOf";
            let found = if is_month {
                (1..=12).find(|&v| month_name(v) == text).map(NativeValue::Month)
            } else {
                (1..=7).find(|&v| day_of_week_name(v) == text).map(NativeValue::DayOfWeek)
            };
            Some(match found {
                Some(v) => Ok(Value::Native(v)),
                None => {
                    let class = if is_month { "Month" } else { "DayOfWeek" };
                    let message = format!("No enum constant java.time.{class}.{text}");
                    vm.raise_exception("IllegalArgumentException", message, line).map_or(Ok(Value::Null), Err)
                }
            })
        }
        "DayOfWeek::getDisplayName" | "Month::getDisplayName" => {
            let (Some(Value::Native(value)), Some(Value::Native(NativeValue::TextStyle(style))), Some(Value::Native(NativeValue::Locale(locale)))) =
                (args.first(), args.get(1), args.get(2))
            else {
                let message = "getDisplayName に null は渡せません（NullPointerException）".to_string();
                return Some(Err(vm.raise_and_stop("NullPointerException", None, message, line)));
            };
            match display_name(value, usize::from(*style) / 2, locale) {
                Some(text) => Some(Ok(Value::str(text))),
                None => {
                    let message = format!("Demitasse の getDisplayName は、日本語と英語だけに対応しています（{locale}）");
                    Some(Err(vm.raise_and_stop("UnsupportedOperationException", None, message, line)))
                }
            }
        }
        "TextStyle::const" => {
            let index = args.first().and_then(Value::as_int).unwrap_or(0).clamp(0, 5);
            Some(Ok(Value::Native(NativeValue::TextStyle(index as u8))))
        }
        "TextStyle::name" => args.first().map(|v| Ok(Value::str(v.to_java_string()))),
        "TextStyle::values" => {
            let all = (0..6).map(|v| Value::Native(NativeValue::TextStyle(v))).collect();
            Some(Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(all)))))
        }
        "TextStyle::valueOf" => {
            let text = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            if let Some(index) = demitasse_core::types::TEXT_STYLES.iter().position(|s| *s == text) {
                return Some(Ok(Value::Native(NativeValue::TextStyle(index as u8))));
            }
            let message = format!("No enum constant java.time.format.TextStyle.{text}");
            Some(vm.raise_exception("IllegalArgumentException", message, line).map_or(Ok(Value::Null), Err))
        }
        "TextStyle::ordinal" | "TextStyle::compareTo" => {
            let index = |v: Option<&Value>| match v {
                Some(Value::Native(NativeValue::TextStyle(v))) => i32::from(*v),
                _ => 0,
            };
            Some(Ok(Value::Int(index(args.first()) - index(args.get(1)))))
        }

        // ===== Locale =====
        "Locale::const" => args.first().map(|v| Ok(locale_value(&vm.format_value(v), ""))),
        "Locale::getDefault" => Some(Ok(locale_value("ja", "JP"))),
        "Locale::of" => {
            if args.iter().any(|v| matches!(v, Value::Null)) {
                let message = "Locale の言語や国に null は指定できません（NullPointerException）".to_string();
                return Some(Err(vm.raise_and_stop("NullPointerException", None, message, line)));
            }
            let part = |i: usize| args.get(i).map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(locale_value(&part(0).to_lowercase(), &part(1).to_uppercase())))
        }
        "Locale::forLanguageTag" => {
            let tag = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let mut parts = tag.split(['-', '_']);
            let language = parts.next().unwrap_or_default().to_lowercase();
            let country = parts.next().unwrap_or_default().to_uppercase();
            Some(Ok(locale_value(&language, &country)))
        }
        "Locale::getLanguage" | "Locale::getCountry" | "Locale::toLanguageTag" => {
            let Some(Value::Native(NativeValue::Locale(tag))) = args.first() else { return None };
            let (language, country) = tag.split_once('_').unwrap_or((tag, ""));
            Some(Ok(Value::str(match name {
                "Locale::getLanguage" => language.to_string(),
                "Locale::getCountry" => country.to_string(),
                _ if tag.is_empty() => "und".to_string(),
                _ => tag.replace('_', "-"),
            })))
        }
        "DayOfWeek::ordinal" | "Month::ordinal" | "DayOfWeek::compareTo" | "Month::compareTo" => {
            let index = |v: Option<&Value>| match v {
                Some(Value::Native(NativeValue::DayOfWeek(v) | NativeValue::Month(v))) => i32::from(*v) - 1,
                _ => 0,
            };
            let other = if name.ends_with("compareTo") { index(args.get(1)) } else { 0 };
            Some(Ok(Value::Int(index(args.first()) - other)))
        }
        "DayOfWeek::values" => {
            let all = (1..=7).map(|v| Value::Native(NativeValue::DayOfWeek(v))).collect();
            Some(Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(all)))))
        }
        "Month::values" => {
            let all = (1..=12).map(|v| Value::Native(NativeValue::Month(v))).collect();
            Some(Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(all)))))
        }
        "DayOfWeek::plus" | "DayOfWeek::minus" | "Month::plus" | "Month::minus" => {
            let n = args.get(1).and_then(Value::as_long).unwrap_or(0);
            let n = if name.ends_with("minus") { n.wrapping_neg() } else { n };
            let shift = |v: u8, len: i64| ((i64::from(v) - 1 + n % len).rem_euclid(len) + 1) as u8;
            Some(Ok(Value::Native(match args.first() {
                Some(Value::Native(NativeValue::Month(v))) => NativeValue::Month(shift(*v, 12)),
                Some(Value::Native(NativeValue::DayOfWeek(v))) => NativeValue::DayOfWeek(shift(*v, 7)),
                _ => return None,
            })))
        }
        "DayOfWeek::getValue" => {
            if let Some(Value::Native(NativeValue::DayOfWeek(v))) = args.first() {
                return Some(Ok(Value::Int(*v as i32)));
            }
            Some(Ok(Value::Int(1)))
        }
        "DayOfWeek::name" => {
            if let Some(Value::Native(NativeValue::DayOfWeek(v))) = args.first() {
                return Some(Ok(Value::str(day_of_week_name(*v).to_string())));
            }
            Some(Ok(Value::str("MONDAY".to_string())))
        }
        "Month::const" | "Month::of" => {
            let v = args.first().and_then(|x| x.as_int()).unwrap_or(1).clamp(1, 12) as u8;
            Some(Ok(Value::Native(NativeValue::Month(v))))
        }
        "Month::getValue" => {
            if let Some(Value::Native(NativeValue::Month(v))) = args.first() {
                return Some(Ok(Value::Int(*v as i32)));
            }
            Some(Ok(Value::Int(1)))
        }
        "Month::name" => {
            if let Some(Value::Native(NativeValue::Month(v))) = args.first() {
                return Some(Ok(Value::str(month_name(*v).to_string())));
            }
            Some(Ok(Value::str("JANUARY".to_string())))
        }
        "Month::length" => {
            if let Some(Value::Native(NativeValue::Month(m))) = args.first() {
                let leap = args.get(1).and_then(|v| v.as_bool()).unwrap_or(false);
                let len = days_in_month(if leap { 2024 } else { 2023 }, *m) as i32;
                return Some(Ok(Value::Int(len)));
            }
            Some(Ok(Value::Int(30)))
        }
        "ChronoUnit::const" => {
            let u = args.first().map(|v| vm.format_value(v)).unwrap_or_else(|| "DAYS".to_string());
            Some(Ok(Value::Native(NativeValue::ChronoUnit(u))))
        }
        "ChronoUnit::name" => match args.first() {
            Some(Value::Native(NativeValue::ChronoUnit(unit))) => Some(Ok(Value::str(unit.clone()))),
            _ => None,
        },
        "ChronoUnit::between" => {
            let [Value::Native(NativeValue::ChronoUnit(unit)), a, b] = args else { return None };
            match chrono_between(unit, a, b) {
                Some(amount) => Some(Ok(Value::Long(amount))),
                None => unsupported_unit(vm, unit, line),
            }
        }

        // ===== DateTimeFormatter =====
        "DateTimeFormatter::ofPattern" => {
            let pat = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let mark = args.get(1).map_or("", |v| locale_mark(&vm.format_value(v)));
            Some(Ok(Value::Native(NativeValue::DateTimeFormatter(format!("{mark}{pat}")))))
        }
        "DateTimeFormatter::withResolverStyle" | "DateTimeFormatter::withLocale" => {
            let Some(Value::Native(NativeValue::DateTimeFormatter(pat))) = args.first() else {
                return Some(Ok(Value::Null));
            };
            let option = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            let pat = if name.ends_with("withLocale") {
                format!("{}{}", locale_mark(&option), pat.replace(JAPANESE, ""))
            } else {
                format!("{}{}", if option == "STRICT" { STRICT } else { "" }, pat.replace(STRICT, ""))
            };
            Some(Ok(Value::Native(NativeValue::DateTimeFormatter(pat))))
        }
        "DateTimeFormatter::format" => {
            if let (Some(Value::Native(NativeValue::DateTimeFormatter(pat))), Some(temporal)) =
                (args.first(), args.get(1))
            {
                return Some(Ok(Value::str(format_temporal(temporal, pat))));
            }
            Some(Ok(Value::str(String::new())))
        }

        // ===== LocalDate =====
        "LocalDate::now" => {
            let ms = crate::clock::now_millis();
            let days = ms.div_euclid(86_400_000);
            let (year, month, day) = civil_from_days(days);
            Some(Ok(Value::Native(NativeValue::LocalDate { year, month, day })))
        }
        "LocalDate::of" => {
            let y = args.first().and_then(|v| v.as_int()).unwrap_or(1970);
            let m = match args.get(1) {
                Some(Value::Native(NativeValue::Month(mo))) => i32::from(*mo),
                Some(v) => v.as_int().unwrap_or(1),
                None => 1,
            };
            let d = args.get(2).and_then(|v| v.as_int()).unwrap_or(1);
            if !(1..=12).contains(&m) || d < 1 || d > i32::from(days_in_month(y, m as u8)) {
                if let Some(o) = vm.raise_exception_jdk(
                    "DateTimeException",
                    Some(date_error(y, m, d)),
                    format!("不正な日付です: {}-{:02}-{:02}", y, m, d),
                    line,
                ) {
                    return Some(Err(o));
                }
                return Some(Ok(Value::Null));
            }
            Some(Ok(Value::Native(NativeValue::LocalDate { year: y, month: m as u8, day: d as u8 })))
        }
        "LocalDate::ofEpochDay" => {
            let ed = args.first().and_then(|v| v.as_int()).unwrap_or(0) as i64;
            let (year, month, day) = civil_from_days(ed);
            Some(Ok(Value::Native(NativeValue::LocalDate { year, month, day })))
        }
        "LocalDate::parse" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let pat = match args.get(1) {
                Some(Value::Native(NativeValue::DateTimeFormatter(p))) => Some(p.as_str()),
                _ => None,
            };
            match parse_local_date(&s, pat) {
                Ok((year, month, day)) => {
                    Some(Ok(Value::Native(NativeValue::LocalDate { year, month, day })))
                }
                Err(msg) => {
                    if let Some(o) = vm.raise_exception("DateTimeParseException", msg, line) {
                        return Some(Err(o));
                    }
                    Some(Ok(Value::Null))
                }
            }
        }
        "LocalDate::getYear" => {
            let (y, _, _) = extract_date(args.first()?)?;
            Some(Ok(Value::Int(y)))
        }
        "LocalDate::getMonthValue" => {
            let (_, m, _) = extract_date(args.first()?)?;
            Some(Ok(Value::Int(m as i32)))
        }
        "LocalDate::getMonth" => {
            let (_, m, _) = extract_date(args.first()?)?;
            Some(Ok(Value::Native(NativeValue::Month(m))))
        }
        "LocalDate::getDayOfMonth" => {
            let (_, _, d) = extract_date(args.first()?)?;
            Some(Ok(Value::Int(d as i32)))
        }
        "LocalDate::getDayOfWeek" => {
            let (y, m, d) = extract_date(args.first()?)?;
            let dow = day_of_week_from_ymd(y, m, d);
            Some(Ok(Value::Native(NativeValue::DayOfWeek(dow))))
        }
        "LocalDate::getDayOfYear" => {
            let (y, m, d) = extract_date(args.first()?)?;
            Some(Ok(Value::Int(day_of_year(y, m, d) as i32)))
        }
        "LocalDate::isLeapYear" => {
            let (y, _, _) = extract_date(args.first()?)?;
            Some(Ok(Value::Bool(is_leap_year(y))))
        }
        "LocalDate::lengthOfMonth" => {
            let (y, m, _) = extract_date(args.first()?)?;
            Some(Ok(Value::Int(days_in_month(y, m) as i32)))
        }
        "LocalDate::lengthOfYear" => {
            let (y, _, _) = extract_date(args.first()?)?;
            Some(Ok(Value::Int(if is_leap_year(y) { 366 } else { 365 })))
        }
        "LocalDate::toEpochDay" => {
            let (y, m, d) = extract_date(args.first()?)?;
            Some(Ok(Value::Long(days_from_civil(y, m, d))))
        }
        "LocalDate::plus" | "LocalDate::minus" | "LocalTime::plus" | "LocalTime::minus" | "LocalDateTime::plus"
        | "LocalDateTime::minus"
            if args.len() == 3 =>
        {
            let Some(Value::Native(NativeValue::ChronoUnit(unit))) = args.get(2) else { return None };
            let (method, times) = match unit.as_str() {
                "HOURS" => ("Hours", 1),
                "HALF_DAYS" => ("Hours", 12),
                "MINUTES" => ("Minutes", 1),
                "SECONDS" => ("Seconds", 1),
                "DAYS" => ("Days", 1),
                "WEEKS" => ("Weeks", 1),
                "MONTHS" => ("Months", 1),
                "YEARS" => ("Years", 1),
                "DECADES" => ("Years", 10),
                "CENTURIES" => ("Years", 100),
                _ => return unsupported_unit(vm, unit, line),
            };
            let is_time_unit = matches!(method, "Hours" | "Minutes" | "Seconds");
            if name.starts_with("LocalDate::") && is_time_unit || name.starts_with("LocalTime::") && !is_time_unit {
                return unsupported_unit(vm, unit, line);
            }
            let amount = args.get(1).and_then(|v| v.as_int()).unwrap_or(0).wrapping_mul(times);
            dispatch_time(vm, &format!("{name}{method}"), &[args[0].clone(), Value::Int(amount)], line)
        }
        "LocalDate::plus" | "LocalDate::minus" => {
            let (y, m, d) = extract_date(args.first()?)?;
            let (years, months, days) = extract_period(args.get(1)?)?;
            let sign = if name == "LocalDate::plus" { 1 } else { -1 };
            let (y, m, d) = add_months(y, m, d, sign * (years * 12 + months));
            let (year, month, day) = civil_from_days(days_from_civil(y, m, d) + i64::from(sign * days));
            Some(Ok(Value::Native(NativeValue::LocalDate { year, month, day })))
        }
        "LocalDate::plusDays" => {
            let (y, m, d) = extract_date(args.first()?)?;
            let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64;
            let (ny, nm, nd) = civil_from_days(days_from_civil(y, m, d) + n);
            Some(Ok(Value::Native(NativeValue::LocalDate { year: ny, month: nm, day: nd })))
        }
        "LocalDate::minusDays" => {
            let (y, m, d) = extract_date(args.first()?)?;
            let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64;
            let (ny, nm, nd) = civil_from_days(days_from_civil(y, m, d) - n);
            Some(Ok(Value::Native(NativeValue::LocalDate { year: ny, month: nm, day: nd })))
        }
        "LocalDate::plusWeeks" => {
            let (y, m, d) = extract_date(args.first()?)?;
            let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64;
            let (ny, nm, nd) = civil_from_days(days_from_civil(y, m, d) + n * 7);
            Some(Ok(Value::Native(NativeValue::LocalDate { year: ny, month: nm, day: nd })))
        }
        "LocalDate::minusWeeks" => {
            let (y, m, d) = extract_date(args.first()?)?;
            let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64;
            let (ny, nm, nd) = civil_from_days(days_from_civil(y, m, d) - n * 7);
            Some(Ok(Value::Native(NativeValue::LocalDate { year: ny, month: nm, day: nd })))
        }
        "LocalDate::plusMonths" => {
            let (y, m, d) = extract_date(args.first()?)?;
            let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            let (ny, nm, nd) = add_months(y, m, d, n);
            Some(Ok(Value::Native(NativeValue::LocalDate { year: ny, month: nm, day: nd })))
        }
        "LocalDate::minusMonths" => {
            let (y, m, d) = extract_date(args.first()?)?;
            let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            let (ny, nm, nd) = add_months(y, m, d, -n);
            Some(Ok(Value::Native(NativeValue::LocalDate { year: ny, month: nm, day: nd })))
        }
        "LocalDate::plusYears" => {
            let (y, m, d) = extract_date(args.first()?)?;
            let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            let (ny, nm, nd) = add_months(y, m, d, n * 12);
            Some(Ok(Value::Native(NativeValue::LocalDate { year: ny, month: nm, day: nd })))
        }
        "LocalDate::minusYears" => {
            let (y, m, d) = extract_date(args.first()?)?;
            let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            let (ny, nm, nd) = add_months(y, m, d, -n * 12);
            Some(Ok(Value::Native(NativeValue::LocalDate { year: ny, month: nm, day: nd })))
        }
        "LocalDate::withYear" => {
            let (_, m, d) = extract_date(args.first()?)?;
            let ny = args.get(1).and_then(|v| v.as_int()).unwrap_or(1970);
            let nd = d.min(days_in_month(ny, m));
            Some(Ok(Value::Native(NativeValue::LocalDate { year: ny, month: m, day: nd })))
        }
        "LocalDate::withMonth" => {
            let (y, _, d) = extract_date(args.first()?)?;
            let nm = args.get(1).and_then(|v| v.as_int()).unwrap_or(1).clamp(1, 12) as u8;
            let nd = d.min(days_in_month(y, nm));
            Some(Ok(Value::Native(NativeValue::LocalDate { year: y, month: nm, day: nd })))
        }
        "LocalDate::withDayOfMonth" => {
            let (y, m, _) = extract_date(args.first()?)?;
            let nd = args.get(1).and_then(|v| v.as_int()).unwrap_or(1).clamp(1, days_in_month(y, m) as i32) as u8;
            Some(Ok(Value::Native(NativeValue::LocalDate { year: y, month: m, day: nd })))
        }
        "LocalDate::isBefore" => {
            let a = extract_date(args.first()?)?;
            let b = extract_date(args.get(1)?)?;
            Some(Ok(Value::Bool(a < b)))
        }
        "LocalDate::isAfter" => {
            let a = extract_date(args.first()?)?;
            let b = extract_date(args.get(1)?)?;
            Some(Ok(Value::Bool(a > b)))
        }
        "LocalDate::isEqual" => {
            let a = extract_date(args.first()?)?;
            let b = extract_date(args.get(1)?)?;
            Some(Ok(Value::Bool(a == b)))
        }
        "LocalDate::compareTo" => {
            let a = extract_date(args.first()?)?;
            let b = extract_date(args.get(1)?)?;
            // JDK と同じく、最初に違った年・月・日の差を返す
            let days = [a.0 as i32 - b.0 as i32, a.1 as i32 - b.1 as i32, a.2 as i32 - b.2 as i32];
            Some(Ok(Value::Int(days.into_iter().find(|&d| d != 0).unwrap_or(0))))
        }
        "LocalDate::atStartOfDay" => {
            let (year, month, day) = extract_date(args.first()?)?;
            Some(Ok(Value::Native(NativeValue::LocalDateTime {
                year,
                month,
                day,
                hour: 0,
                minute: 0,
                second: 0,
                nano: 0,
            })))
        }
        "LocalDate::atTime" => {
            let (year, month, day) = extract_date(args.first()?)?;
            if let Some(Value::Native(NativeValue::LocalTime { hour, minute, second, nano })) = args.get(1) {
                return Some(Ok(Value::Native(NativeValue::LocalDateTime {
                    year,
                    month,
                    day,
                    hour: *hour,
                    minute: *minute,
                    second: *second,
                    nano: *nano,
                })));
            }
            let hour = args.get(1).and_then(|v| v.as_int()).unwrap_or(0).clamp(0, 23) as u8;
            let minute = args.get(2).and_then(|v| v.as_int()).unwrap_or(0).clamp(0, 59) as u8;
            let second = args.get(3).and_then(|v| v.as_int()).unwrap_or(0).clamp(0, 59) as u8;
            Some(Ok(Value::Native(NativeValue::LocalDateTime {
                year,
                month,
                day,
                hour,
                minute,
                second,
                nano: 0,
            })))
        }
        "LocalDate::format" | "LocalTime::format" | "LocalDateTime::format" => {
            if let (Some(temporal), Some(Value::Native(NativeValue::DateTimeFormatter(pat)))) =
                (args.first(), args.get(1))
            {
                return Some(Ok(Value::str(format_temporal(temporal, pat))));
            }
            Some(Ok(Value::str(String::new())))
        }

        // ===== LocalTime =====
        "LocalTime::now" => {
            let ms = crate::clock::now_millis();
            let secs_of_day = ms.div_euclid(1000).rem_euclid(86400);
            let hour = (secs_of_day / 3600) as u8;
            let minute = ((secs_of_day % 3600) / 60) as u8;
            let second = (secs_of_day % 60) as u8;
            let nano = (ms.rem_euclid(1000) * 1_000_000) as u32;
            Some(Ok(Value::Native(NativeValue::LocalTime { hour, minute, second, nano })))
        }
        "LocalTime::of" => {
            let hour = args.first().and_then(|v| v.as_int()).unwrap_or(0).clamp(0, 23) as u8;
            let minute = args.get(1).and_then(|v| v.as_int()).unwrap_or(0).clamp(0, 59) as u8;
            let second = args.get(2).and_then(|v| v.as_int()).unwrap_or(0).clamp(0, 59) as u8;
            let nano = args.get(3).and_then(|v| v.as_int()).unwrap_or(0).max(0) as u32;
            Some(Ok(Value::Native(NativeValue::LocalTime { hour, minute, second, nano })))
        }
        "LocalTime::parse" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let pat = match args.get(1) {
                Some(Value::Native(NativeValue::DateTimeFormatter(p))) => Some(p.as_str()),
                _ => None,
            };
            match parse_local_time(&s, pat) {
                Ok((hour, minute, second, nano)) => {
                    Some(Ok(Value::Native(NativeValue::LocalTime { hour, minute, second, nano })))
                }
                Err(msg) => {
                    if let Some(o) = vm.raise_exception("DateTimeParseException", msg, line) {
                        return Some(Err(o));
                    }
                    Some(Ok(Value::Null))
                }
            }
        }
        "LocalTime::getHour" => Some(Ok(Value::Int(extract_time(args.first()?)?.0 as i32))),
        "LocalTime::getMinute" => Some(Ok(Value::Int(extract_time(args.first()?)?.1 as i32))),
        "LocalTime::getSecond" => Some(Ok(Value::Int(extract_time(args.first()?)?.2 as i32))),
        "LocalTime::getNano" => Some(Ok(Value::Int(extract_time(args.first()?)?.3 as i32))),
        "LocalTime::toSecondOfDay" => {
            let (h, m, s, _) = extract_time(args.first()?)?;
            Some(Ok(Value::Int(h as i32 * 3600 + m as i32 * 60 + s as i32)))
        }
        "LocalTime::plusHours" => Some(Ok(shift_time(extract_time(args.first()?)?, args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64 * 3600))),
        "LocalTime::minusHours" => Some(Ok(shift_time(extract_time(args.first()?)?, -(args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64) * 3600))),
        "LocalTime::plusMinutes" => Some(Ok(shift_time(extract_time(args.first()?)?, args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64 * 60))),
        "LocalTime::minusMinutes" => Some(Ok(shift_time(extract_time(args.first()?)?, -(args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64) * 60))),
        "LocalTime::plusSeconds" => Some(Ok(shift_time(extract_time(args.first()?)?, args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64))),
        "LocalTime::minusSeconds" => Some(Ok(shift_time(extract_time(args.first()?)?, -(args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64)))),
        "LocalTime::isBefore" => Some(Ok(Value::Bool(extract_time(args.first()?)? < extract_time(args.get(1)?)?))),
        "LocalTime::isAfter" => Some(Ok(Value::Bool(extract_time(args.first()?)? > extract_time(args.get(1)?)?))),
        "LocalTime::compareTo" => Some(Ok(Value::Int(ord_to_int(extract_time(args.first()?)?.cmp(&extract_time(args.get(1)?)?))))),

        // ===== LocalDateTime =====
        "LocalDateTime::now" => {
            let ms = crate::clock::now_millis();
            let days = ms.div_euclid(86_400_000);
            let secs_of_day = ms.div_euclid(1000).rem_euclid(86400);
            let (year, month, day) = civil_from_days(days);
            let hour = (secs_of_day / 3600) as u8;
            let minute = ((secs_of_day % 3600) / 60) as u8;
            let second = (secs_of_day % 60) as u8;
            let nano = (ms.rem_euclid(1000) * 1_000_000) as u32;
            Some(Ok(Value::Native(NativeValue::LocalDateTime {
                year,
                month,
                day,
                hour,
                minute,
                second,
                nano,
            })))
        }
        "LocalDateTime::of" => {
            if args.len() == 2 {
                if let (Some((year, month, day)), Some((hour, minute, second, nano))) =
                    (extract_date(&args[0]), extract_time(&args[1]))
                {
                    return Some(Ok(Value::Native(NativeValue::LocalDateTime {
                        year,
                        month,
                        day,
                        hour,
                        minute,
                        second,
                        nano,
                    })));
                }
            }
            let year = args.first().and_then(|v| v.as_int()).unwrap_or(1970);
            let month = match args.get(1) {
                Some(Value::Native(NativeValue::Month(mo))) => *mo,
                Some(v) => v.as_int().unwrap_or(1) as u8,
                None => 1,
            };
            let day = args.get(2).and_then(|v| v.as_int()).unwrap_or(1) as u8;
            let hour = args.get(3).and_then(|v| v.as_int()).unwrap_or(0).clamp(0, 23) as u8;
            let minute = args.get(4).and_then(|v| v.as_int()).unwrap_or(0).clamp(0, 59) as u8;
            let second = args.get(5).and_then(|v| v.as_int()).unwrap_or(0).clamp(0, 59) as u8;
            let nano = args.get(6).and_then(|v| v.as_int()).unwrap_or(0).max(0) as u32;
            Some(Ok(Value::Native(NativeValue::LocalDateTime {
                year,
                month,
                day,
                hour,
                minute,
                second,
                nano,
            })))
        }
        "LocalDateTime::parse" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let pat = match args.get(1) {
                Some(Value::Native(NativeValue::DateTimeFormatter(p))) => Some(p.as_str()),
                _ => None,
            };
            match parse_local_datetime(&s, pat) {
                Ok((year, month, day, hour, minute, second, nano)) => {
                    Some(Ok(Value::Native(NativeValue::LocalDateTime {
                        year,
                        month,
                        day,
                        hour,
                        minute,
                        second,
                        nano,
                    })))
                }
                Err(msg) => {
                    if let Some(o) = vm.raise_exception("DateTimeParseException", msg, line) {
                        return Some(Err(o));
                    }
                    Some(Ok(Value::Null))
                }
            }
        }
        "LocalDateTime::toLocalDate" => {
            let (year, month, day, _, _, _, _) = extract_dt(args.first()?)?;
            Some(Ok(Value::Native(NativeValue::LocalDate { year, month, day })))
        }
        "LocalDateTime::toLocalTime" => {
            let (_, _, _, hour, minute, second, nano) = extract_dt(args.first()?)?;
            Some(Ok(Value::Native(NativeValue::LocalTime { hour, minute, second, nano })))
        }
        "LocalDateTime::getYear" => Some(Ok(Value::Int(extract_dt(args.first()?)?.0))),
        "LocalDateTime::getMonthValue" => Some(Ok(Value::Int(extract_dt(args.first()?)?.1 as i32))),
        "LocalDateTime::getMonth" => Some(Ok(Value::Native(NativeValue::Month(extract_dt(args.first()?)?.1)))),
        "LocalDateTime::getDayOfMonth" => Some(Ok(Value::Int(extract_dt(args.first()?)?.2 as i32))),
        "LocalDateTime::getDayOfWeek" => {
            let (y, m, d, _, _, _, _) = extract_dt(args.first()?)?;
            Some(Ok(Value::Native(NativeValue::DayOfWeek(day_of_week_from_ymd(y, m, d)))))
        }
        "LocalDateTime::getDayOfYear" => {
            let (y, m, d, _, _, _, _) = extract_dt(args.first()?)?;
            Some(Ok(Value::Int(day_of_year(y, m, d) as i32)))
        }
        "LocalDateTime::getHour" => Some(Ok(Value::Int(extract_dt(args.first()?)?.3 as i32))),
        "LocalDateTime::getMinute" => Some(Ok(Value::Int(extract_dt(args.first()?)?.4 as i32))),
        "LocalDateTime::getSecond" => Some(Ok(Value::Int(extract_dt(args.first()?)?.5 as i32))),
        "LocalDateTime::getNano" => Some(Ok(Value::Int(extract_dt(args.first()?)?.6 as i32))),
        "LocalDateTime::plusDays" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64 * 86400))),
        "LocalDateTime::minusDays" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, -(args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64) * 86400))),
        "LocalDateTime::plusWeeks" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64 * 7 * 86400))),
        "LocalDateTime::minusWeeks" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, -(args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64) * 7 * 86400))),
        "LocalDateTime::plusHours" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64 * 3600))),
        "LocalDateTime::minusHours" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, -(args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64) * 3600))),
        "LocalDateTime::plusMinutes" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64 * 60))),
        "LocalDateTime::minusMinutes" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, -(args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64) * 60))),
        "LocalDateTime::plusSeconds" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64))),
        "LocalDateTime::minusSeconds" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, -(args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i64)))),
        "LocalDateTime::plusMonths" => {
            let (y, m, d, h, mi, s, n) = extract_dt(args.first()?)?;
            let delta = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            let (ny, nm, nd) = add_months(y, m, d, delta);
            Some(Ok(Value::Native(NativeValue::LocalDateTime { year: ny, month: nm, day: nd, hour: h, minute: mi, second: s, nano: n })))
        }
        "LocalDateTime::minusMonths" => {
            let (y, m, d, h, mi, s, n) = extract_dt(args.first()?)?;
            let delta = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            let (ny, nm, nd) = add_months(y, m, d, -delta);
            Some(Ok(Value::Native(NativeValue::LocalDateTime { year: ny, month: nm, day: nd, hour: h, minute: mi, second: s, nano: n })))
        }
        "LocalDateTime::plusYears" => {
            let (y, m, d, h, mi, s, n) = extract_dt(args.first()?)?;
            let delta = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            let (ny, nm, nd) = add_months(y, m, d, delta * 12);
            Some(Ok(Value::Native(NativeValue::LocalDateTime { year: ny, month: nm, day: nd, hour: h, minute: mi, second: s, nano: n })))
        }
        "LocalDateTime::minusYears" => {
            let (y, m, d, h, mi, s, n) = extract_dt(args.first()?)?;
            let delta = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            let (ny, nm, nd) = add_months(y, m, d, -delta * 12);
            Some(Ok(Value::Native(NativeValue::LocalDateTime { year: ny, month: nm, day: nd, hour: h, minute: mi, second: s, nano: n })))
        }
        "LocalDateTime::isBefore" => Some(Ok(Value::Bool(extract_dt(args.first()?)? < extract_dt(args.get(1)?)?))),
        "LocalDateTime::isAfter" => Some(Ok(Value::Bool(extract_dt(args.first()?)? > extract_dt(args.get(1)?)?))),
        "LocalDateTime::isEqual" => Some(Ok(Value::Bool(extract_dt(args.first()?)? == extract_dt(args.get(1)?)?))),
        "LocalDateTime::compareTo" => Some(Ok(Value::Int(ord_to_int(extract_dt(args.first()?)?.cmp(&extract_dt(args.get(1)?)?))))),

        // ===== Instant =====
        "Instant::now" => {
            let ms = crate::clock::now_millis();
            let epoch_sec = ms.div_euclid(1000);
            let nano = (ms.rem_euclid(1000) * 1_000_000) as u32;
            Some(Ok(Value::Native(NativeValue::Instant { epoch_sec, nano })))
        }
        "Instant::ofEpochSecond" => {
            let epoch_sec = args.first().and_then(Value::as_long).unwrap_or(0);
            Some(Ok(Value::Native(NativeValue::Instant { epoch_sec, nano: 0 })))
        }
        "Instant::ofEpochMilli" => {
            let ms = args.first().and_then(Value::as_long).unwrap_or(0);
            let epoch_sec = ms.div_euclid(1000);
            let nano = (ms.rem_euclid(1000) * 1_000_000) as u32;
            Some(Ok(Value::Native(NativeValue::Instant { epoch_sec, nano })))
        }
        "Instant::parse" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let trimmed = s.trim().trim_end_matches('Z');
            match parse_local_datetime(trimmed, None) {
                Ok((y, m, d, h, mi, sec, nano)) => {
                    let epoch_sec = days_from_civil(y, m, d) * 86400 + h as i64 * 3600 + mi as i64 * 60 + sec as i64;
                    Some(Ok(Value::Native(NativeValue::Instant { epoch_sec, nano })))
                }
                Err(msg) => {
                    if let Some(o) = vm.raise_exception("DateTimeParseException", msg, line) {
                        return Some(Err(o));
                    }
                    Some(Ok(Value::Null))
                }
            }
        }
        "Instant::getEpochSecond" => {
            let (sec, _) = extract_instant(args.first()?)?;
            Some(Ok(Value::Long(sec)))
        }
        "Instant::toEpochMilli" => {
            let (sec, nano) = extract_instant(args.first()?)?;
            Some(Ok(Value::Long(sec * 1000 + i64::from(nano / 1_000_000))))
        }
        "Instant::plusSeconds" => {
            let (sec, nano) = extract_instant(args.first()?)?;
            let n = args.get(1).and_then(Value::as_long).unwrap_or(0);
            Some(Ok(Value::Native(NativeValue::Instant { epoch_sec: sec + n, nano })))
        }
        "Instant::minusSeconds" => {
            let (sec, nano) = extract_instant(args.first()?)?;
            let n = args.get(1).and_then(Value::as_long).unwrap_or(0);
            Some(Ok(Value::Native(NativeValue::Instant { epoch_sec: sec - n, nano })))
        }
        "Instant::plusMillis" => {
            let (sec, nano) = extract_instant(args.first()?)?;
            let n = args.get(1).and_then(Value::as_long).unwrap_or(0);
            let total_ms = sec * 1000 + (nano / 1_000_000) as i64 + n;
            Some(Ok(Value::Native(NativeValue::Instant {
                epoch_sec: total_ms.div_euclid(1000),
                nano: (total_ms.rem_euclid(1000) * 1_000_000) as u32,
            })))
        }
        "Instant::minusMillis" => {
            let (sec, nano) = extract_instant(args.first()?)?;
            let n = args.get(1).and_then(Value::as_long).unwrap_or(0);
            let total_ms = sec * 1000 + (nano / 1_000_000) as i64 - n;
            Some(Ok(Value::Native(NativeValue::Instant {
                epoch_sec: total_ms.div_euclid(1000),
                nano: (total_ms.rem_euclid(1000) * 1_000_000) as u32,
            })))
        }
        "Instant::isBefore" => Some(Ok(Value::Bool(extract_instant(args.first()?)? < extract_instant(args.get(1)?)?))),
        "Instant::isAfter" => Some(Ok(Value::Bool(extract_instant(args.first()?)? > extract_instant(args.get(1)?)?))),
        "Instant::compareTo" => Some(Ok(Value::Int(ord_to_int(extract_instant(args.first()?)?.cmp(&extract_instant(args.get(1)?)?))))),

        // ===== Duration =====
        "Duration::ofDays" | "Duration::ofHours" | "Duration::ofMinutes" | "Duration::ofSeconds" | "Duration::ofMillis"
        | "Duration::ofNanos" => {
            let n = args.first().and_then(|v| v.as_long()).unwrap_or(0);
            let (seconds, nanos) = match name {
                "Duration::ofDays" => (n.wrapping_mul(86_400), 0),
                "Duration::ofHours" => (n.wrapping_mul(3_600), 0),
                "Duration::ofMinutes" => (n.wrapping_mul(60), 0),
                "Duration::ofMillis" => (n.div_euclid(1_000), n.rem_euclid(1_000) * 1_000_000),
                "Duration::ofNanos" => (0, n),
                _ => (n, args.get(1).and_then(|v| v.as_long()).unwrap_or(0)),
            };
            let seconds = seconds.wrapping_add(nanos.div_euclid(1_000_000_000));
            Some(Ok(Value::Native(NativeValue::Duration { seconds, nanos: nanos.rem_euclid(1_000_000_000) as i32 })))
        }
        "Duration::between" => {
            let (s1, n1) = temporal_to_epoch_sec_nano(args.first()?)?;
            let (s2, n2) = temporal_to_epoch_sec_nano(args.get(1)?)?;
            let mut sec = s2 - s1;
            let mut ns = n2 as i32 - n1 as i32;
            if ns < 0 {
                sec -= 1;
                ns += 1_000_000_000;
            }
            Some(Ok(Value::Native(NativeValue::Duration { seconds: sec, nanos: ns })))
        }
        "Duration::toDays" => Some(Ok(Value::Long(extract_dur(args.first()?)?.0 / 86400))),
        "Duration::toHours" => Some(Ok(Value::Long(extract_dur(args.first()?)?.0 / 3600))),
        "Duration::toMinutes" => Some(Ok(Value::Long(extract_dur(args.first()?)?.0 / 60))),
        "Duration::toSeconds" | "Duration::getSeconds" => Some(Ok(Value::Long(extract_dur(args.first()?)?.0))),
        "Duration::toMillis" => {
            let (s, n) = extract_dur(args.first()?)?;
            Some(Ok(Value::Long(s * 1000 + i64::from(n / 1_000_000))))
        }
        "Duration::toNanos" => Some(Ok(Value::Long(dur_nanos(args.first()?)? as i64))),
        "Duration::getNano" | "Duration::toNanosPart" => Some(Ok(Value::Int(extract_dur(args.first()?)?.1))),
        "Duration::toDaysPart" => Some(Ok(Value::Long(extract_dur(args.first()?)?.0 / 86_400))),
        "Duration::toHoursPart" => Some(Ok(Value::Int((extract_dur(args.first()?)?.0 / 3_600 % 24) as i32))),
        "Duration::toMinutesPart" => Some(Ok(Value::Int((extract_dur(args.first()?)?.0 / 60 % 60) as i32))),
        "Duration::toSecondsPart" => Some(Ok(Value::Int((extract_dur(args.first()?)?.0 % 60) as i32))),
        "Duration::toMillisPart" => Some(Ok(Value::Int(extract_dur(args.first()?)?.1 / 1_000_000))),
        "Duration::compareTo" => {
            let ((s1, n1), (s2, n2)) = (extract_dur(args.first()?)?, extract_dur(args.get(1)?)?);
            Some(Ok(Value::Int(if s1 == s2 { n1 - n2 } else { ord_to_int(s1.cmp(&s2)) })))
        }
        "Duration::negated" => Some(Ok(duration_of(-dur_nanos(args.first()?)?))),
        "Duration::multipliedBy" => {
            let by = args.get(1).and_then(Value::as_long).unwrap_or(1);
            Some(Ok(duration_of(dur_nanos(args.first()?)? * i128::from(by))))
        }
        "Duration::plusDays" | "Duration::plusHours" | "Duration::plusMinutes" | "Duration::plusSeconds"
        | "Duration::plusMillis" | "Duration::plusNanos" | "Duration::minusDays" | "Duration::minusHours"
        | "Duration::minusMinutes" | "Duration::minusSeconds" | "Duration::minusMillis" | "Duration::minusNanos" => {
            let (sign, unit) = match name.strip_prefix("Duration::plus") {
                Some(unit) => (1, unit),
                None => (-1, name.trim_start_matches("Duration::minus")),
            };
            let nanos: i128 = match unit {
                "Days" => 86_400_000_000_000,
                "Hours" => 3_600_000_000_000,
                "Minutes" => 60_000_000_000,
                "Seconds" => 1_000_000_000,
                "Millis" => 1_000_000,
                _ => 1,
            };
            let count = i128::from(args.get(1).and_then(Value::as_long).unwrap_or(0));
            Some(Ok(duration_of(dur_nanos(args.first()?)? + sign * count * nanos)))
        }
        "Duration::isNegative" => Some(Ok(Value::Bool(extract_dur(args.first()?)?.0 < 0))),
        "Duration::isZero" => {
            let (s, n) = extract_dur(args.first()?)?;
            Some(Ok(Value::Bool(s == 0 && n == 0)))
        }
        "Duration::abs" => {
            let (s, n) = extract_dur(args.first()?)?;
            Some(Ok(Value::Native(NativeValue::Duration { seconds: s.abs(), nanos: n.abs() })))
        }
        "Duration::plus" => {
            let (s1, n1) = extract_dur(args.first()?)?;
            let (s2, n2) = extract_dur(args.get(1)?)?;
            let mut s = s1 + s2;
            let mut n = n1 + n2;
            if n >= 1_000_000_000 {
                s += 1;
                n -= 1_000_000_000;
            }
            Some(Ok(Value::Native(NativeValue::Duration { seconds: s, nanos: n })))
        }
        "Duration::minus" => {
            let (s1, n1) = extract_dur(args.first()?)?;
            let (s2, n2) = extract_dur(args.get(1)?)?;
            let mut s = s1 - s2;
            let mut n = n1 - n2;
            if n < 0 {
                s -= 1;
                n += 1_000_000_000;
            }
            Some(Ok(Value::Native(NativeValue::Duration { seconds: s, nanos: n })))
        }

        // ===== Period =====
        "Period::of" => {
            let y = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            let m = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            let d = args.get(2).and_then(|v| v.as_int()).unwrap_or(0);
            Some(Ok(Value::Native(NativeValue::Period { years: y, months: m, days: d })))
        }
        "Period::ofYears" => Some(Ok(Value::Native(NativeValue::Period { years: args.first().and_then(|v| v.as_int()).unwrap_or(0), months: 0, days: 0 }))),
        "Period::ofMonths" => Some(Ok(Value::Native(NativeValue::Period { years: 0, months: args.first().and_then(|v| v.as_int()).unwrap_or(0), days: 0 }))),
        "Period::ofDays" => Some(Ok(Value::Native(NativeValue::Period { years: 0, months: 0, days: args.first().and_then(|v| v.as_int()).unwrap_or(0) }))),
        "Period::ofWeeks" => {
            let weeks = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            Some(Ok(Value::Native(NativeValue::Period { years: 0, months: 0, days: weeks * 7 })))
        }
        "Period::between" => {
            let (y1, m1, d1) = extract_date(args.first()?)?;
            let (y2, m2, d2) = extract_date(args.get(1)?)?;
            let mut total_months = (y2 - y1) * 12 + (m2 as i32 - m1 as i32);
            let mut days = d2 as i32 - d1 as i32;
            if total_months > 0 && days < 0 {
                total_months -= 1;
                let (py, pm, _) = add_months(y1, m1, 1, total_months);
                days = (days_from_civil(y2, m2, d2) - days_from_civil(py, pm, d1.min(days_in_month(py, pm)))) as i32;
            } else if total_months < 0 && days > 0 {
                total_months += 1;
                days -= days_in_month(y2, m2) as i32;
            }
            let years = total_months / 12;
            let months = total_months % 12;
            Some(Ok(Value::Native(NativeValue::Period { years, months, days })))
        }
        "Period::getYears" => Some(Ok(Value::Int(extract_period(args.first()?)?.0))),
        "Period::getMonths" => Some(Ok(Value::Int(extract_period(args.first()?)?.1))),
        "Period::getDays" => Some(Ok(Value::Int(extract_period(args.first()?)?.2))),
        "Period::toTotalMonths" => {
            let (y, m, _) = extract_period(args.first()?)?;
            Some(Ok(Value::Long(i64::from(y) * 12 + i64::from(m))))
        }
        "Period::plusDays" | "Period::minusDays" | "Period::plusMonths" | "Period::minusMonths" | "Period::plusYears"
        | "Period::minusYears" | "Period::multipliedBy" | "Period::negated" | "Period::normalized" => {
            let (mut years, mut months, mut days) = extract_period(args.first()?)?;
            let n = args.get(1).and_then(Value::as_long).unwrap_or(0) as i32;
            let step = if name.starts_with("Period::minus") { -n } else { n };
            match name.trim_start_matches("Period::") {
                "plusDays" | "minusDays" => days += step,
                "plusMonths" | "minusMonths" => months += step,
                "plusYears" | "minusYears" => years += step,
                "normalized" => {
                    let total = years * 12 + months;
                    (years, months) = (total / 12, total % 12);
                }
                method => {
                    let by = if method == "negated" { -1 } else { n };
                    (years, months, days) = (years * by, months * by, days * by);
                }
            }
            Some(Ok(Value::Native(NativeValue::Period { years, months, days })))
        }
        "Period::isZero" => {
            let (y, m, d) = extract_period(args.first()?)?;
            Some(Ok(Value::Bool(y == 0 && m == 0 && d == 0)))
        }
        "Period::isNegative" => {
            let (y, m, d) = extract_period(args.first()?)?;
            Some(Ok(Value::Bool(y < 0 || m < 0 || d < 0)))
        }

        _ => None,
    }
}

fn is_leap_year(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

/// 存在しない日付を作ろうとしたときの、JDK の例外メッセージ
fn date_error(year: i32, month: i32, day: i32) -> String {
    const NAMES: [&str; 12] = [
        "JANUARY", "FEBRUARY", "MARCH", "APRIL", "MAY", "JUNE", "JULY", "AUGUST", "SEPTEMBER", "OCTOBER",
        "NOVEMBER", "DECEMBER",
    ];
    if !(1..=12).contains(&month) {
        return format!("Invalid value for MonthOfYear (valid values 1 - 12): {month}");
    }
    if !(1..=31).contains(&day) {
        return format!("Invalid value for DayOfMonth (valid values 1 - 28/31): {day}");
    }
    if (month, day) == (2, 29) {
        return format!("Invalid date 'February 29' as '{year}' is not a leap year");
    }
    format!("Invalid date '{} {day}'", NAMES[month as usize - 1])
}

fn days_in_month(y: i32, m: u8) -> u8 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap_year(y) { 29 } else { 28 },
        _ => 30,
    }
}

fn day_of_year(y: i32, m: u8, d: u8) -> u16 {
    let mut sum = 0u16;
    for mo in 1..m {
        sum += days_in_month(y, mo) as u16;
    }
    sum + d as u16
}

fn days_from_civil(y: i32, m: u8, d: u8) -> i64 {
    let y = y as i64 - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = m as u64;
    let d = d as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + (doe as i64) - 719468
}

fn day_of_week_from_ymd(y: i32, m: u8, d: u8) -> u8 {
    // 1970-01-01 was Thursday (4)
    let days = days_from_civil(y, m, d);
    ((days + 3).rem_euclid(7) + 1) as u8
}

fn add_months(y: i32, m: u8, d: u8, delta: i32) -> (i32, u8, u8) {
    let total = y * 12 + (m as i32 - 1) + delta;
    let ny = total.div_euclid(12);
    let nm = (total.rem_euclid(12) + 1) as u8;
    let nd = d.min(days_in_month(ny, nm));
    (ny, nm, nd)
}

fn shift_time(t: (u8, u8, u8, u32), delta_secs: i64) -> Value {
    let cur = t.0 as i64 * 3600 + t.1 as i64 * 60 + t.2 as i64;
    let next = (cur + delta_secs).rem_euclid(86400);
    Value::Native(NativeValue::LocalTime {
        hour: (next / 3600) as u8,
        minute: ((next % 3600) / 60) as u8,
        second: (next % 60) as u8,
        nano: t.3,
    })
}

fn shift_dt_seconds(dt: (i32, u8, u8, u8, u8, u8, u32), delta_secs: i64) -> Value {
    let base_secs = days_from_civil(dt.0, dt.1, dt.2) * 86400
        + dt.3 as i64 * 3600
        + dt.4 as i64 * 60
        + dt.5 as i64
        + delta_secs;
    let days = base_secs.div_euclid(86400);
    let rem = base_secs.rem_euclid(86400);
    let (year, month, day) = civil_from_days(days);
    Value::Native(NativeValue::LocalDateTime {
        year,
        month,
        day,
        hour: (rem / 3600) as u8,
        minute: ((rem % 3600) / 60) as u8,
        second: (rem % 60) as u8,
        nano: dt.6,
    })
}

fn extract_date(v: &Value) -> Option<(i32, u8, u8)> {
    match v {
        Value::Native(NativeValue::LocalDate { year, month, day }) => Some((*year, *month, *day)),
        _ => None,
    }
}

fn extract_time(v: &Value) -> Option<(u8, u8, u8, u32)> {
    match v {
        Value::Native(NativeValue::LocalTime { hour, minute, second, nano }) => {
            Some((*hour, *minute, *second, *nano))
        }
        _ => None,
    }
}

fn extract_dt(v: &Value) -> Option<(i32, u8, u8, u8, u8, u8, u32)> {
    match v {
        Value::Native(NativeValue::LocalDateTime { year, month, day, hour, minute, second, nano }) => {
            Some((*year, *month, *day, *hour, *minute, *second, *nano))
        }
        _ => None,
    }
}

fn extract_instant(v: &Value) -> Option<(i64, u32)> {
    match v {
        Value::Native(NativeValue::Instant { epoch_sec, nano }) => Some((*epoch_sec, *nano)),
        _ => None,
    }
}

fn dur_nanos(v: &Value) -> Option<i128> {
    extract_dur(v).map(|(s, n)| i128::from(s) * 1_000_000_000 + i128::from(n))
}

fn duration_of(nanos: i128) -> Value {
    let (seconds, nanos) = (nanos.div_euclid(1_000_000_000) as i64, nanos.rem_euclid(1_000_000_000) as i32);
    Value::Native(NativeValue::Duration { seconds, nanos })
}

fn extract_dur(v: &Value) -> Option<(i64, i32)> {
    match v {
        Value::Native(NativeValue::Duration { seconds, nanos }) => Some((*seconds, *nanos)),
        _ => None,
    }
}

fn extract_period(v: &Value) -> Option<(i32, i32, i32)> {
    match v {
        Value::Native(NativeValue::Period { years, months, days }) => Some((*years, *months, *days)),
        _ => None,
    }
}

/// 日付・時刻・期間どうしの大小。比べられない組み合わせなら None
pub(crate) fn compare_temporals(a: &NativeValue, b: &NativeValue) -> Option<Ordering> {
    let (a, b) = (Value::Native(a.clone()), Value::Native(b.clone()));
    if let (Some(x), Some(y)) = (extract_dur(&a), extract_dur(&b)) {
        return Some(x.cmp(&y));
    }
    Some(temporal_to_epoch_sec_nano(&a)?.cmp(&temporal_to_epoch_sec_nano(&b)?))
}

fn temporal_to_epoch_sec_nano(v: &Value) -> Option<(i64, u32)> {
    match v {
        Value::Native(NativeValue::Instant { epoch_sec, nano }) => Some((*epoch_sec, *nano)),
        Value::Native(NativeValue::LocalTime { hour, minute, second, nano }) => {
            Some((*hour as i64 * 3600 + *minute as i64 * 60 + *second as i64, *nano))
        }
        Value::Native(NativeValue::LocalDateTime { year, month, day, hour, minute, second, nano }) => {
            Some((
                days_from_civil(*year, *month, *day) * 86400
                    + *hour as i64 * 3600
                    + *minute as i64 * 60
                    + *second as i64,
                *nano,
            ))
        }
        Value::Native(NativeValue::LocalDate { year, month, day }) => {
            Some((days_from_civil(*year, *month, *day) * 86400, 0))
        }
        _ => None,
    }
}

/// `ChronoUnit.HALF_DAYS` を表示したときの `HalfDays`
pub(crate) fn unit_display_name(unit: &str) -> String {
    let word = |w: &str| format!("{}{}", &w[..1], w[1..].to_lowercase());
    unit.split('_').map(word).collect()
}

/// 日付と、その日の0時からのナノ秒。日付を持たない型では `None`
fn date_and_nanos(v: &Value) -> Option<((i32, u8, u8), i128)> {
    let nanos = |h: u8, m: u8, s: u8, n: u32| {
        (i128::from(h) * 3600 + i128::from(m) * 60 + i128::from(s)) * 1_000_000_000 + i128::from(n)
    };
    match v {
        Value::Native(NativeValue::LocalDate { year, month, day }) => Some(((*year, *month, *day), 0)),
        Value::Native(
            NativeValue::LocalDateTime { year, month, day, hour, minute, second, nano }
            | NativeValue::ZonedDateTime { year, month, day, hour, minute, second, nano, .. },
        ) => Some(((*year, *month, *day), nanos(*hour, *minute, *second, *nano))),
        _ => None,
    }
}

/// 2つの日時の間の月数。1か月に満たない分は切り捨てる
fn months_between(a: &Value, b: &Value) -> Option<i64> {
    let index = |year: i32, month: u8| i64::from(year) * 12 + i64::from(month);
    if let (
        Value::Native(NativeValue::YearMonth { year: y1, month: m1 }),
        Value::Native(NativeValue::YearMonth { year: y2, month: m2 }),
    ) = (a, b)
    {
        return Some(index(*y2, *m2) - index(*y1, *m1));
    }
    let (((y1, m1, d1), t1), ((y2, m2, d2), t2)) = (date_and_nanos(a)?, date_and_nanos(b)?);
    let months = index(y2, m2) - index(y1, m1);
    Some(if months > 0 && (d2, t2) < (d1, t1) {
        months - 1
    } else if months < 0 && (d2, t2) > (d1, t1) {
        months + 1
    } else {
        months
    })
}

/// `ChronoUnit.between` の結果。その型で使えない単位では `None`
fn chrono_between(unit: &str, a: &Value, b: &Value) -> Option<i64> {
    let months = match unit {
        "MONTHS" => 1,
        "YEARS" => 12,
        "DECADES" => 120,
        "CENTURIES" => 1200,
        _ => 0,
    };
    if months > 0 {
        if let (Value::Native(NativeValue::Year(y1)), Value::Native(NativeValue::Year(y2))) = (a, b) {
            return (months >= 12).then(|| i64::from(y2 - y1) / (months / 12));
        }
        return Some(months_between(a, b)? / months);
    }
    let seconds: i128 = match unit {
        "WEEKS" => 7 * 86400,
        "DAYS" => 86400,
        "HALF_DAYS" => 12 * 3600,
        "HOURS" => 3600,
        "MINUTES" => 60,
        "SECONDS" => 1,
        _ => 0,
    };
    let unit_nanos = match unit {
        "MILLIS" => 1_000_000,
        "MICROS" => 1000,
        "NANOS" => 1,
        _ => seconds * 1_000_000_000,
    };
    let is_date_unit = matches!(unit, "WEEKS" | "DAYS");
    let is_supported = match a {
        Value::Native(NativeValue::LocalDate { .. }) => is_date_unit,
        Value::Native(NativeValue::LocalTime { .. }) => !is_date_unit,
        Value::Native(NativeValue::Instant { .. }) => unit != "WEEKS",
        _ => true,
    };
    if !is_supported {
        return None;
    }
    let total = |v: &Value| match date_and_nanos(v) {
        Some(((y, m, d), nanos)) => Some(i128::from(days_from_civil(y, m, d)) * 86_400_000_000_000 + nanos),
        None => temporal_to_epoch_sec_nano(v).map(|(s, n)| i128::from(s) * 1_000_000_000 + i128::from(n)),
    };
    i64::try_from((total(b)? - total(a)?) / unit_nanos).ok()
}

/// 使えない単位を渡したときの例外
fn unsupported_unit(vm: &mut Vm, unit: &str, line: u32) -> Option<Result<Value, VmOutcome>> {
    let message = format!("Unsupported unit: {}", unit_display_name(unit));
    let outcome = vm.raise_exception("UnsupportedTemporalTypeException", message, line);
    Some(outcome.map_or(Ok(Value::Null), Err))
}

/// `DateTimeFormatter` の設定。書式の文字列の先頭に付けて持ち運ぶ
const JAPANESE: &str = "\u{1}";
const STRICT: &str = "\u{2}";

fn locale_value(language: &str, country: &str) -> Value {
    let separator = if country.is_empty() { "" } else { "_" };
    Value::Native(NativeValue::Locale(format!("{language}{separator}{country}")))
}

/// `DayOfWeek` と `Month` の `getDisplayName`。`width` は 0 が FULL、1 が SHORT、2 が NARROW。日本語と英語だけに対応する
fn display_name(value: &NativeValue, width: usize, locale: &str) -> Option<String> {
    let language = locale.split('_').next().unwrap_or_default();
    let name = title_case(match value {
        NativeValue::DayOfWeek(day) => day_of_week_name(*day),
        NativeValue::Month(month) => month_name(*month),
        _ => return None,
    });
    Some(match (language, value) {
        ("ja", NativeValue::DayOfWeek(day)) => {
            let day = "月火水木金土日".chars().nth(usize::from(*day) - 1)?;
            format!("{day}{}", if width == 0 { "曜日" } else { "" })
        }
        ("ja", NativeValue::Month(month)) => format!("{month}{}", if width == 2 { "" } else { "月" }),
        ("", NativeValue::Month(month)) if width == 2 => month.to_string(),
        ("en" | "", _) if width == 2 => name[..1].to_string(),
        ("en", NativeValue::Month(9)) if width == 1 && matches!(locale, "en_GB" | "en_AU") => "Sept".to_string(),
        ("en", _) if width == 0 => name,
        ("en" | "", _) => name[..3].to_string(),
        _ => return None,
    })
}

fn locale_mark(locale: &str) -> &'static str {
    if locale.starts_with("ja") { JAPANESE } else { "" }
}

/// 書式の文字列に沿って読み取った値（年・月・日・時・分・秒・ナノ秒）
struct ParsedTemporal {
    date: (i32, u8, u8),
    time: (u8, u8, u8, u32),
}

/// `text` を `pattern` に沿って読み取る。`uuuu-MM-dd` のように文字を重ねた部分は、桁数も一致する必要がある
fn parse_temporal(text: &str, pattern: &str) -> Option<ParsedTemporal> {
    let is_strict = pattern.contains(STRICT);
    let chars: Vec<char> = text.chars().collect();
    let pat: Vec<char> = pattern.chars().filter(|c| !c.is_control()).collect();
    // STRICT では、紀元のない年（y）から日付を決められない
    if is_strict && pat.contains(&'y') {
        return None;
    }
    let mut parsed = ParsedTemporal {
        date: (1970, 1, 1),
        time: (0, 0, 0, 0),
    };
    let mut pm = None;
    let (mut i, mut p) = (0, 0);
    while p < pat.len() {
        let c = pat[p];
        if c == '\'' {
            p += 1;
            while p < pat.len() && pat[p] != '\'' {
                if chars.get(i) != Some(&pat[p]) {
                    return None;
                }
                i += 1;
                p += 1;
            }
            p += 1;
            continue;
        }
        let count = pat[p..].iter().take_while(|&&x| x == c).count();
        if c == 'a' {
            let word: String = chars.get(i..i + 2)?.iter().collect();
            pm = Some(match word.as_str() {
                "AM" => false,
                "PM" => true,
                _ => return None,
            });
            i += 2;
        } else if c.is_ascii_alphabetic() {
            let digits = chars[i..].iter().take_while(|x| x.is_ascii_digit()).count();
            // 次の書式文字が続くとき（yyyyMMdd など）は、その分を残す
            let width = if count == 1 { digits.min(if c == 'y' || c == 'u' { 9 } else { 2 }) } else { count };
            if width == 0 || digits < width {
                return None;
            }
            let num: String = chars[i..i + width].iter().collect();
            let n: u32 = num.parse().ok()?;
            match c {
                'y' | 'u' => parsed.date.0 = if count == 2 { 2000 + n as i32 } else { n as i32 },
                'M' | 'L' => parsed.date.1 = u8::try_from(n).ok()?,
                'd' => parsed.date.2 = u8::try_from(n).ok()?,
                'H' | 'h' => parsed.time.0 = u8::try_from(n).ok()?,
                'm' => parsed.time.1 = u8::try_from(n).ok()?,
                's' => parsed.time.2 = u8::try_from(n).ok()?,
                'S' => parsed.time.3 = n.checked_mul(10u32.checked_pow(9u32.checked_sub(width as u32)?)?)?,
                _ => return None,
            }
            i += width;
        } else {
            for _ in 0..count {
                if chars.get(i) != Some(&c) {
                    return None;
                }
                i += 1;
            }
        }
        p += count;
    }
    if let Some(pm) = pm {
        parsed.time.0 = parsed.time.0 % 12 + if pm { 12 } else { 0 };
    }
    // 既定（SMART）では、2月30日のような日を月末に丸める
    if !is_strict && (1..=12).contains(&parsed.date.1) && (29..=31).contains(&parsed.date.2) {
        parsed.date.2 = parsed.date.2.min(days_in_month(parsed.date.0, parsed.date.1));
    }
    let (y, m, d) = parsed.date;
    let (h, mi, s, _) = parsed.time;
    let valid = i == chars.len()
        && (1..=12).contains(&m)
        && (1..=days_in_month(y, m)).contains(&d)
        && h <= 23
        && mi <= 59
        && s <= 59;
    valid.then_some(parsed)
}

/// ISO 形式の時刻（秒と小数部は省略できる）の書式
fn iso_time_pattern(text: &str) -> String {
    let fraction = text.split_once('.').map_or(0, |(_, f)| f.len());
    match (text.matches(':').count(), fraction) {
        (1, _) => "HH:mm".to_string(),
        (_, 0) => "HH:mm:ss".to_string(),
        (_, n) => format!("HH:mm:ss.{}", "S".repeat(n)),
    }
}

fn parse_local_date(s: &str, pat: Option<&str>) -> Result<(i32, u8, u8), String> {
    parse_temporal(s, pat.unwrap_or(&format!("{STRICT}uuuu-MM-dd")))
        .map(|p| p.date)
        .ok_or_else(|| format!("日付を解析できません: '{}'", s))
}

fn parse_local_time(s: &str, pat: Option<&str>) -> Result<(u8, u8, u8, u32), String> {
    parse_temporal(s, pat.unwrap_or(&iso_time_pattern(s)))
        .map(|p| p.time)
        .ok_or_else(|| format!("時刻を解析できません: '{}'", s))
}

fn parse_local_datetime(s: &str, pat: Option<&str>) -> Result<(i32, u8, u8, u8, u8, u8, u32), String> {
    let iso = format!("{STRICT}uuuu-MM-dd'T'{}", iso_time_pattern(s));
    parse_temporal(s, pat.unwrap_or(&iso))
        .map(|p| {
            let ((y, mo, d), (h, mi, sec, nano)) = (p.date, p.time);
            (y, mo, d, h, mi, sec, nano)
        })
        .ok_or_else(|| format!("日時を解析できません: '{}'", s))
}

/// `MONDAY` を `Monday` にする
fn title_case(name: &str) -> String {
    let (first, rest) = name.split_at(1);
    format!("{first}{}", rest.to_lowercase())
}

fn format_temporal(v: &Value, pattern: &str) -> String {
    let (year, month, day, hour, minute, second) = match v {
        Value::Native(NativeValue::LocalDate { year, month, day }) => (*year, *month, *day, 0, 0, 0),
        Value::Native(NativeValue::LocalTime { hour, minute, second, .. }) => {
            (1970, 1, 1, *hour, *minute, *second)
        }
        Value::Native(NativeValue::LocalDateTime { year, month, day, hour, minute, second, .. }) => {
            (*year, *month, *day, *hour, *minute, *second)
        }
        _ => return v.to_java_string(),
    };

    let mut out = String::new();
    let is_japanese = pattern.contains(JAPANESE);
    let chars: Vec<char> = pattern.chars().filter(|c| !c.is_control()).collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                out.push(chars[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        let mut count = 1;
        while i + count < chars.len() && chars[i + count] == c {
            count += 1;
        }
        match c {
            'y' | 'u' => {
                if count == 2 {
                    out.push_str(&format!("{:02}", year.rem_euclid(100)));
                } else {
                    out.push_str(&format!("{:04}", year));
                }
            }
            'M' => {
                if count >= 3 {
                    let name = title_case(month_name(month));
                    out.push_str(&match (is_japanese, count) {
                        (true, _) => format!("{month}月"),
                        (_, 3) => name[..3].to_string(),
                        _ => name,
                    });
                } else if count == 2 {
                    out.push_str(&format!("{:02}", month));
                } else {
                    out.push_str(&format!("{}", month));
                }
            }
            'd' => {
                if count >= 2 {
                    out.push_str(&format!("{:02}", day));
                } else {
                    out.push_str(&format!("{}", day));
                }
            }
            'H' => {
                if count >= 2 {
                    out.push_str(&format!("{:02}", hour));
                } else {
                    out.push_str(&format!("{}", hour));
                }
            }
            'h' => {
                let hour12 = (hour + 11) % 12 + 1;
                if count >= 2 {
                    out.push_str(&format!("{:02}", hour12));
                } else {
                    out.push_str(&format!("{}", hour12));
                }
            }
            'a' if is_japanese => out.push_str(if hour < 12 { "午前" } else { "午後" }),
            'a' => out.push_str(if hour < 12 { "AM" } else { "PM" }),
            'm' => {
                if count >= 2 {
                    out.push_str(&format!("{:02}", minute));
                } else {
                    out.push_str(&format!("{}", minute));
                }
            }
            's' => {
                if count >= 2 {
                    out.push_str(&format!("{:02}", second));
                } else {
                    out.push_str(&format!("{}", second));
                }
            }
            'E' => {
                let dow = title_case(day_of_week_name(day_of_week_from_ymd(year, month, day)));
                if is_japanese {
                    let index = usize::from(day_of_week_from_ymd(year, month, day)) - 1;
                    out.extend("月火水木金土日".chars().nth(index));
                    out.push_str(if count >= 4 { "曜日" } else { "" });
                } else if count >= 4 {
                    out.push_str(&dow);
                } else {
                    out.push_str(&dow[..3]);
                }
            }
            _ => {
                for _ in 0..count {
                    out.push(c);
                }
            }
        }
        i += count;
    }
    out
}

fn ord_to_int(o: Ordering) -> i32 {
    match o {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}
