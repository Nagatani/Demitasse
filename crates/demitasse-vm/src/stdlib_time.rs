use crate::locale;
use crate::value::{civil_from_days, day_of_week_name, month_name, NativeValue, Value};
use crate::vm::{Vm, VmOutcome};
use std::cmp::Ordering;
use std::rc::Rc;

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
            match locale::display_name(value, usize::from(*style) / 2, locale) {
                Some(text) => Some(Ok(Value::str(text))),
                None => {
                    let message = format!("Demitasse の getDisplayName は、日本語と英語だけに対応しています（{locale}）");
                    Some(Err(vm.raise_and_stop("UnsupportedOperationException", None, message, line)))
                }
            }
        }
        "TextStyle::const" | "FormatStyle::const" => {
            let index = args.first().and_then(Value::as_int).unwrap_or(0);
            Some(Ok(style_constant(name, index as u8)))
        }
        "TextStyle::name" | "FormatStyle::name" => args.first().map(|v| Ok(Value::str(v.to_java_string()))),
        "TextStyle::values" | "FormatStyle::values" => {
            let all = (0..style_names(name).len()).map(|v| style_constant(name, v as u8)).collect();
            Some(Ok(Value::new_array(all)))
        }
        "TextStyle::valueOf" | "FormatStyle::valueOf" => {
            let text = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            if let Some(index) = style_names(name).iter().position(|s| *s == text) {
                return Some(Ok(style_constant(name, index as u8)));
            }
            let class = name.trim_end_matches("::valueOf");
            let message = format!("No enum constant java.time.format.{class}.{text}");
            Some(vm.raise_exception("IllegalArgumentException", message, line).map_or(Ok(Value::Null), Err))
        }
        "TextStyle::ordinal" | "TextStyle::compareTo" | "FormatStyle::ordinal" | "FormatStyle::compareTo" => {
            let index = |v: Option<&Value>| match v {
                Some(Value::Native(NativeValue::TextStyle(v) | NativeValue::FormatStyle(v))) => i32::from(*v),
                _ => 0,
            };
            Some(Ok(Value::Int(index(args.first()) - index(args.get(1)))))
        }

        // ===== Locale =====
        "Locale::const" => args.first().map(|v| Ok(locale_value(&vm.format_value(v), ""))),
        "Locale::getDefault" => Some(Ok(Value::Native(NativeValue::Locale(vm.locale.clone())))),
        "Locale::setDefault" => {
            let Some(Value::Native(NativeValue::Locale(tag))) = args.first() else {
                let message = "Locale.setDefault に null は渡せません（NullPointerException）".to_string();
                return Some(Err(vm.raise_and_stop("NullPointerException", None, message, line)));
            };
            vm.locale = tag.clone();
            Some(Ok(Value::Null))
        }
        // `String.format(locale, format, …)` の書式に、地域の印を付ける
        "Locale::$widths" => {
            let (Some(widths), Some(format)) = (args.first(), args.get(1)) else { return None };
            if matches!(format, Value::Null) {
                return Some(Ok(Value::Null));
            }
            let mark = crate::vm::FORMAT_WIDTHS;
            Some(Ok(Value::str(format!("{mark}{}{mark}{}", vm.format_value(widths), vm.format_value(format)))))
        }
        "Locale::$format" => {
            let [locale, format] = args else { return None };
            let locale = if matches!(locale, Value::Null) { String::new() } else { vm.format_value(locale) };
            let format = vm.format_value(format);
            Some(Ok(Value::str(format!("{FORMAT_LOCALE}{locale}{FORMAT_LOCALE}{format}"))))
        }
        "Locale::getDisplayLanguage" | "Locale::getDisplayCountry" | "Locale::getDisplayName" => {
            let (tag, shown_in) = match args {
                [Value::Native(NativeValue::Locale(tag))] => (tag, vm.locale.clone()),
                [Value::Native(NativeValue::Locale(tag)), Value::Native(NativeValue::Locale(shown_in))] => (tag, shown_in.clone()),
                _ => {
                    let message = "Locale の名前を表示する言語に null は指定できません（NullPointerException）".to_string();
                    return Some(Err(vm.raise_and_stop("NullPointerException", None, message, line)));
                }
            };
            let method = &name["Locale::".len()..];
            match locale::locale_name(method, tag, &shown_in) {
                Some(text) => Some(Ok(Value::str(text))),
                None => {
                    let what = format!("{method}（{tag} を {shown_in} で表示）");
                    Some(Err(unsupported_locale(vm, &what, line)))
                }
            }
        }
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
            Some(Ok(Value::Array(std::rc::Rc::new(crate::value::Fields::new(all)))))
        }
        "Month::values" => {
            let all = (1..=12).map(|v| Value::Native(NativeValue::Month(v))).collect();
            Some(Ok(Value::Array(std::rc::Rc::new(crate::value::Fields::new(all)))))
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
            // 年月どうしは、1日の日付で比べる
            let (first, second) = (crate::stdlib_more::first_day(a), crate::stdlib_more::first_day(b));
            if first.is_some() && !matches!(unit.as_str(), "MONTHS" | "YEARS" | "DECADES" | "CENTURIES") {
                return unsupported_unit(vm, unit, line);
            }
            let (a, b) = (first.as_ref().unwrap_or(a), second.as_ref().unwrap_or(b));
            match chrono_between(unit, a, b) {
                Some(amount) => Some(Ok(Value::Long(amount))),
                None => unsupported_unit(vm, unit, line),
            }
        }

        // ===== DateTimeFormatter =====
        "DateTimeFormatter::ofPattern" => {
            let pattern = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let locale = args.get(1).map_or_else(|| vm.locale.clone(), |v| vm.format_value(v));
            Some(Ok(formatter_value(DateFormat {
                is_strict: pattern.starts_with(STRICT),
                pattern: pattern.trim_start_matches(STRICT).to_string(),
                styles: None,
                locale,
            })))
        }
        "DateTimeFormatter::ofLocalizedDate" | "DateTimeFormatter::ofLocalizedTime" | "DateTimeFormatter::ofLocalizedDateTime" => {
            let style = |i: usize| match args.get(i) {
                Some(Value::Native(NativeValue::FormatStyle(style))) => Some(*style),
                _ => None,
            };
            if args.is_empty() || (0..args.len()).any(|i| style(i).is_none()) {
                let message = "FormatStyle に null は指定できません（NullPointerException）".to_string();
                return Some(Err(vm.raise_and_stop("NullPointerException", None, message, line)));
            }
            let styles = match name {
                "DateTimeFormatter::ofLocalizedDate" => (style(0), None),
                "DateTimeFormatter::ofLocalizedTime" => (None, style(0)),
                _ => (style(0), style(args.len() - 1)),
            };
            let locale = vm.locale.clone();
            Some(with_locale(vm, DateFormat { pattern: String::new(), styles: Some(styles), locale, is_strict: false }, line))
        }
        "DateTimeFormatter::withResolverStyle" | "DateTimeFormatter::withLocale" => {
            let Some(Value::Native(NativeValue::DateTimeFormatter(format))) = args.first() else {
                return Some(Ok(Value::Null));
            };
            let option = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            let mut format = (**format).clone();
            if name.ends_with("withLocale") {
                format.locale = option;
                return Some(with_locale(vm, format, line));
            }
            format.is_strict = option == "STRICT";
            Some(Ok(formatter_value(format)))
        }
        "DateTimeFormatter::format" => {
            let [Value::Native(NativeValue::DateTimeFormatter(format)), temporal] = args else { return None };
            Some(format_or_raise(vm, temporal, format, line))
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
                let message = format!("不正な日付です: {}-{:02}-{:02}", y, m, d);
                return Some(Err(vm.raise_and_stop("DateTimeException", Some(date_error(y, m, d)), message, line)));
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
                Some(Value::Native(NativeValue::DateTimeFormatter(p))) => Some(&**p),
                _ => None,
            };
            match parse_local_date(&s, pat) {
                Ok((year, month, day)) => {
                    Some(Ok(Value::Native(NativeValue::LocalDate { year, month, day })))
                }
                Err(jdk) => {
                    let message = format!("日付を解析できません: '{s}'");
                    if let Some(o) = vm.raise_exception_jdk("DateTimeParseException", Some(jdk), message, line) {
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
            let amount = args.get(1).and_then(Value::as_long).unwrap_or(0);
            let (method, times) = match unit.as_str() {
                "DAYS" => ("Days", 1),
                "WEEKS" => ("Weeks", 1),
                "MONTHS" => ("Months", 1),
                "YEARS" => ("Years", 1),
                "DECADES" => ("Years", 10),
                "CENTURIES" => ("Years", 100),
                _ => {
                    return match unit_nanos(unit) {
                        Some(nanos) if !name.starts_with("LocalDate::") => {
                            shift_nanos(name, args.first()?, i128::from(amount) * nanos)
                        }
                        _ => unsupported_unit(vm, unit, line),
                    }
                }
            };
            if name.starts_with("LocalTime::") {
                return unsupported_unit(vm, unit, line);
            }
            let amount = amount.wrapping_mul(times);
            let amount = if matches!(method, "Months" | "Years") { Value::Int(amount as i32) } else { Value::Long(amount) };
            dispatch_time(vm, &format!("{name}{method}"), &[args[0].clone(), amount], line)
        }
        "LocalDate::plus" | "LocalDate::minus" | "LocalTime::plus" | "LocalTime::minus" | "LocalDateTime::plus"
        | "LocalDateTime::minus" => {
            let amount = args.get(1)?;
            if let Some(nanos) = dur_nanos(amount) {
                if name.starts_with("LocalDate::") && nanos != 0 {
                    let unit = if nanos.div_euclid(1_000_000_000) != 0 { "SECONDS" } else { "NANOS" };
                    return unsupported_unit(vm, unit, line);
                }
                return shift_nanos(name, args.first()?, nanos).or_else(|| args.first().cloned().map(Ok));
            }
            let (years, months, days) = extract_period(amount)?;
            if name.starts_with("LocalTime::") {
                let unit = match (years, months, days) {
                    (0, 0, 0) => return args.first().cloned().map(Ok),
                    (0, 0, _) => "DAYS",
                    (_, 0, _) => "YEARS",
                    _ => "MONTHS",
                };
                return unsupported_unit(vm, unit, line);
            }
            let sign = if name.ends_with("::plus") { 1 } else { -1 };
            let (date, time) = split_date_time(args.first()?)?;
            let (y, m, d) = add_months(date.0, date.1, date.2, sign * (years * 12 + months));
            Some(Ok(join_date_time(civil_from_days(days_from_civil(y, m, d) + i64::from(sign * days)), time)))
        }
        "LocalTime::plusNanos" | "LocalTime::minusNanos" | "LocalDateTime::plusNanos" | "LocalDateTime::minusNanos" => {
            shift_nanos(name, args.first()?, i128::from(args.get(1).and_then(Value::as_long).unwrap_or(0)))
        }
        "LocalTime::withHour" | "LocalTime::withMinute" | "LocalTime::withSecond" | "LocalTime::withNano" => {
            let (hour, minute, second, nano) = extract_time(args.first()?)?;
            let mut parts = [i32::from(hour), i32::from(minute), i32::from(second), nano as i32].map(Value::Int);
            let index = ["Hour", "Minute", "Second", "Nano"].iter().position(|f| name.ends_with(f))?;
            parts[index] = args.get(1)?.clone();
            dispatch_time(vm, "LocalTime::of", &parts, line)
        }
        "LocalDateTime::withHour" | "LocalDateTime::withMinute" | "LocalDateTime::withSecond"
        | "LocalDateTime::withNano" | "LocalDateTime::withYear" | "LocalDateTime::withMonth"
        | "LocalDateTime::withDayOfMonth" | "LocalDateTime::truncatedTo" => {
            let (date, time) = split_date_time(args.first()?)?;
            let time = time?;
            let method = &name["LocalDateTime::".len()..];
            let is_date = matches!(method, "withYear" | "withMonth" | "withDayOfMonth");
            let (owner, part) = if is_date {
                ("LocalDate", join_date_time(date, None))
            } else {
                let (hour, minute, second, nano) = time;
                ("LocalTime", Value::Native(NativeValue::LocalTime { hour, minute, second, nano }))
            };
            let changed = match dispatch_time(vm, &format!("{owner}::{method}"), &[part, args.get(1)?.clone()], line)? {
                Ok(value) => value,
                Err(outcome) => return Some(Err(outcome)),
            };
            Some(Ok(if is_date {
                join_date_time(extract_date(&changed)?, Some(time))
            } else {
                join_date_time(date, Some(extract_time(&changed)?))
            }))
        }
        "LocalTime::truncatedTo" => {
            let Some(Value::Native(NativeValue::ChronoUnit(unit))) = args.get(1) else { return None };
            let Some(size) = unit_nanos(unit).or((unit == "DAYS").then_some(DAY_NANOS)) else {
                let message = "Unit is too large to be used for truncation".to_string();
                return Some(Err(vm.raise_and_stop("UnsupportedTemporalTypeException", Some(message.clone()), message, line)));
            };
            let nanos = time_nanos(extract_time(args.first()?)?);
            let (hour, minute, second, nano) = time_of_nanos(nanos - nanos % size);
            Some(Ok(Value::Native(NativeValue::LocalTime { hour, minute, second, nano })))
        }
        "LocalDate::plusDays" => {
            let (y, m, d) = extract_date(args.first()?)?;
            let n = args.get(1).and_then(Value::as_long).unwrap_or(0);
            let (ny, nm, nd) = civil_from_days(days_from_civil(y, m, d) + n);
            Some(Ok(Value::Native(NativeValue::LocalDate { year: ny, month: nm, day: nd })))
        }
        "LocalDate::minusDays" => {
            let (y, m, d) = extract_date(args.first()?)?;
            let n = args.get(1).and_then(Value::as_long).unwrap_or(0);
            let (ny, nm, nd) = civil_from_days(days_from_civil(y, m, d) - n);
            Some(Ok(Value::Native(NativeValue::LocalDate { year: ny, month: nm, day: nd })))
        }
        "LocalDate::plusWeeks" => {
            let (y, m, d) = extract_date(args.first()?)?;
            let n = args.get(1).and_then(Value::as_long).unwrap_or(0);
            let (ny, nm, nd) = civil_from_days(days_from_civil(y, m, d) + n * 7);
            Some(Ok(Value::Native(NativeValue::LocalDate { year: ny, month: nm, day: nd })))
        }
        "LocalDate::minusWeeks" => {
            let (y, m, d) = extract_date(args.first()?)?;
            let n = args.get(1).and_then(Value::as_long).unwrap_or(0);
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
            let nm = args.get(1).and_then(|v| v.as_int()).unwrap_or(1);
            let nd = if (1..=12).contains(&nm) { d.min(days_in_month(y, nm as u8)) } else { d };
            dispatch_time(vm, "LocalDate::of", &[y, nm, i32::from(nd)].map(Value::Int), line)
        }
        "LocalDate::withDayOfMonth" => {
            let (y, m, _) = extract_date(args.first()?)?;
            let nd = args.get(1).and_then(|v| v.as_int()).unwrap_or(1);
            dispatch_time(vm, "LocalDate::of", &[y, i32::from(m), nd].map(Value::Int), line)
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
            let time = match dispatch_time(vm, "LocalTime::of", &args[1..], line)? {
                Ok(time) => time,
                Err(outcome) => return Some(Err(outcome)),
            };
            Some(Ok(join_date_time((year, month, day), extract_time(&time))))
        }
        "YearMonth::format" | "LocalDate::format" | "LocalTime::format" | "LocalDateTime::format" | "ZonedDateTime::format" => {
            let [temporal, Value::Native(NativeValue::DateTimeFormatter(format))] = args else {
                let message = "format に null は渡せません（NullPointerException）".to_string();
                return Some(Err(vm.raise_and_stop("NullPointerException", Some("formatter".to_string()), message, line)));
            };
            Some(format_or_raise(vm, temporal, format, line))
        }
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
            let mut parts = [0; 4];
            let limits = [("HourOfDay", 23), ("MinuteOfHour", 59), ("SecondOfMinute", 59), ("NanoOfSecond", 999_999_999)];
            for (i, (field, max)) in limits.into_iter().enumerate() {
                let value = args.get(i).and_then(|v| v.as_int()).unwrap_or(0);
                if !(0..=max).contains(&value) {
                    let jdk = format!("Invalid value for {field} (valid values 0 - {max}): {value}");
                    let message = format!("不正な時刻です: {value} は 0〜{max} の範囲にありません");
                    return Some(Err(vm.raise_and_stop("DateTimeException", Some(jdk), message, line)));
                }
                parts[i] = value as u32;
            }
            let [hour, minute, second, nano] = parts;
            Some(Ok(Value::Native(NativeValue::LocalTime { hour: hour as u8, minute: minute as u8, second: second as u8, nano })))
        }
        "LocalTime::parse" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let pat = match args.get(1) {
                Some(Value::Native(NativeValue::DateTimeFormatter(p))) => Some(&**p),
                _ => None,
            };
            match parse_local_time(&s, pat) {
                Ok((hour, minute, second, nano)) => {
                    Some(Ok(Value::Native(NativeValue::LocalTime { hour, minute, second, nano })))
                }
                Err(jdk) => {
                    let message = format!("時刻を解析できません: '{s}'");
                    if let Some(o) = vm.raise_exception_jdk("DateTimeParseException", Some(jdk), message, line) {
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
        "LocalTime::plusHours" => Some(Ok(shift_time(extract_time(args.first()?)?, args.get(1).and_then(Value::as_long).unwrap_or(0) * 3600))),
        "LocalTime::minusHours" => Some(Ok(shift_time(extract_time(args.first()?)?, -(args.get(1).and_then(Value::as_long).unwrap_or(0)) * 3600))),
        "LocalTime::plusMinutes" => Some(Ok(shift_time(extract_time(args.first()?)?, args.get(1).and_then(Value::as_long).unwrap_or(0) * 60))),
        "LocalTime::minusMinutes" => Some(Ok(shift_time(extract_time(args.first()?)?, -(args.get(1).and_then(Value::as_long).unwrap_or(0)) * 60))),
        "LocalTime::plusSeconds" => Some(Ok(shift_time(extract_time(args.first()?)?, args.get(1).and_then(Value::as_long).unwrap_or(0)))),
        "LocalTime::minusSeconds" => Some(Ok(shift_time(extract_time(args.first()?)?, -(args.get(1).and_then(Value::as_long).unwrap_or(0))))),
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
            let date = match dispatch_time(vm, "LocalDate::of", args.get(..3)?, line)? {
                Ok(date) => date,
                Err(outcome) => return Some(Err(outcome)),
            };
            let time = match dispatch_time(vm, "LocalTime::of", &args[3..], line)? {
                Ok(time) => time,
                Err(outcome) => return Some(Err(outcome)),
            };
            dispatch_time(vm, name, &[date, time], line)
        }
        "LocalDateTime::parse" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let pat = match args.get(1) {
                Some(Value::Native(NativeValue::DateTimeFormatter(p))) => Some(&**p),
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
                Err(jdk) => {
                    let message = format!("日時を解析できません: '{s}'");
                    if let Some(o) = vm.raise_exception_jdk("DateTimeParseException", Some(jdk), message, line) {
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
        "LocalDateTime::plusDays" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, args.get(1).and_then(Value::as_long).unwrap_or(0) * 86400))),
        "LocalDateTime::minusDays" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, -(args.get(1).and_then(Value::as_long).unwrap_or(0)) * 86400))),
        "LocalDateTime::plusWeeks" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, args.get(1).and_then(Value::as_long).unwrap_or(0) * 7 * 86400))),
        "LocalDateTime::minusWeeks" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, -(args.get(1).and_then(Value::as_long).unwrap_or(0)) * 7 * 86400))),
        "LocalDateTime::plusHours" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, args.get(1).and_then(Value::as_long).unwrap_or(0) * 3600))),
        "LocalDateTime::minusHours" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, -(args.get(1).and_then(Value::as_long).unwrap_or(0)) * 3600))),
        "LocalDateTime::plusMinutes" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, args.get(1).and_then(Value::as_long).unwrap_or(0) * 60))),
        "LocalDateTime::minusMinutes" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, -(args.get(1).and_then(Value::as_long).unwrap_or(0)) * 60))),
        "LocalDateTime::plusSeconds" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, args.get(1).and_then(Value::as_long).unwrap_or(0)))),
        "LocalDateTime::minusSeconds" => Some(Ok(shift_dt_seconds(extract_dt(args.first()?)?, -(args.get(1).and_then(Value::as_long).unwrap_or(0))))),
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
            let seconds = args.first().and_then(Value::as_long).unwrap_or(0);
            let nanos = args.get(1).and_then(Value::as_long).unwrap_or(0);
            let epoch_sec = seconds + nanos.div_euclid(1_000_000_000);
            Some(Ok(Value::Native(NativeValue::Instant { epoch_sec, nano: nanos.rem_euclid(1_000_000_000) as u32 })))
        }
        "Instant::ofEpochMilli" => {
            let ms = args.first().and_then(Value::as_long).unwrap_or(0);
            let epoch_sec = ms.div_euclid(1000);
            let nano = (ms.rem_euclid(1000) * 1_000_000) as u32;
            Some(Ok(Value::Native(NativeValue::Instant { epoch_sec, nano })))
        }
        "Instant::parse" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let parsed = match s.strip_suffix(['Z', 'z']) {
                Some(rest) => parse_local_datetime(rest, None).map_err(|jdk| jdk.replacen(rest, &s, 1)),
                None => Err(match parse_local_datetime(&s, None) {
                    Ok(_) => format!("Text '{s}' could not be parsed at index {}", s.chars().count()),
                    Err(jdk) => jdk,
                }),
            };
            match parsed {
                Ok((y, m, d, h, mi, sec, nano)) => {
                    let epoch_sec = days_from_civil(y, m, d) * 86400 + h as i64 * 3600 + mi as i64 * 60 + sec as i64;
                    Some(Ok(Value::Native(NativeValue::Instant { epoch_sec, nano })))
                }
                Err(jdk) => {
                    let message = format!("日時を解析できません: '{s}'");
                    if let Some(o) = vm.raise_exception_jdk("DateTimeParseException", Some(jdk), message, line) {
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

pub(crate) fn is_leap_year(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

/// 存在しない日付を作ろうとしたときの、JDK の例外メッセージ
pub(crate) fn date_error(year: i32, month: i32, day: i32) -> String {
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

pub(crate) fn days_in_month(y: i32, m: u8) -> u8 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap_year(y) { 29 } else { 28 },
        _ => 30,
    }
}

pub(crate) fn day_of_year(y: i32, m: u8, d: u8) -> u16 {
    let mut sum = 0u16;
    for mo in 1..m {
        sum += days_in_month(y, mo) as u16;
    }
    sum + d as u16
}

pub(crate) fn days_from_civil(y: i32, m: u8, d: u8) -> i64 {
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

pub(crate) fn add_months(y: i32, m: u8, d: u8, delta: i32) -> (i32, u8, u8) {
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

pub(crate) fn extract_date(v: &Value) -> Option<(i32, u8, u8)> {
    match v {
        Value::Native(NativeValue::LocalDate { year, month, day }) => Some((*year, *month, *day)),
        _ => None,
    }
}

pub(crate) fn extract_time(v: &Value) -> Option<(u8, u8, u8, u32)> {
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

pub(crate) fn duration_of(nanos: i128) -> Value {
    let (seconds, nanos) = (nanos.div_euclid(1_000_000_000) as i64, nanos.rem_euclid(1_000_000_000) as i32);
    Value::Native(NativeValue::Duration { seconds, nanos })
}

pub(crate) fn extract_dur(v: &Value) -> Option<(i64, i32)> {
    match v {
        Value::Native(NativeValue::Duration { seconds, nanos }) => Some((*seconds, *nanos)),
        _ => None,
    }
}

pub(crate) fn extract_period(v: &Value) -> Option<(i32, i32, i32)> {
    match v {
        Value::Native(NativeValue::Period { years, months, days }) => Some((*years, *months, *days)),
        _ => None,
    }
}

const DAY_NANOS: i128 = 86_400_000_000_000;

pub(crate) type Date = (i32, u8, u8);
pub(crate) type Time = (u8, u8, u8, u32);

/// 1日より短い単位の長さ
fn unit_nanos(unit: &str) -> Option<i128> {
    Some(match unit {
        "NANOS" => 1,
        "MICROS" => 1_000,
        "MILLIS" => 1_000_000,
        "SECONDS" => 1_000_000_000,
        "MINUTES" => 60_000_000_000,
        "HOURS" => 3_600_000_000_000,
        "HALF_DAYS" => DAY_NANOS / 2,
        _ => return None,
    })
}

pub(crate) fn time_nanos((hour, minute, second, nano): Time) -> i128 {
    (i128::from(hour) * 3600 + i128::from(minute) * 60 + i128::from(second)) * 1_000_000_000 + i128::from(nano)
}

pub(crate) fn time_of_nanos(nanos: i128) -> Time {
    let seconds = nanos / 1_000_000_000;
    ((seconds / 3600) as u8, (seconds / 60 % 60) as u8, (seconds % 60) as u8, (nanos % 1_000_000_000) as u32)
}

/// `LocalDate` か `LocalDateTime` を、日付と時刻に分ける
pub(crate) fn split_date_time(value: &Value) -> Option<(Date, Option<Time>)> {
    if let Some(date) = extract_date(value) {
        return Some((date, None));
    }
    let (y, m, d, hour, minute, second, nano) = extract_dt(value)?;
    Some(((y, m, d), Some((hour, minute, second, nano))))
}

pub(crate) fn join_date_time((year, month, day): Date, time: Option<Time>) -> Value {
    Value::Native(match time {
        Some((hour, minute, second, nano)) => {
            NativeValue::LocalDateTime { year, month, day, hour, minute, second, nano }
        }
        None => NativeValue::LocalDate { year, month, day },
    })
}

/// `name` が `minus` で始まるメソッドなら引き、そうでなければ足す。`LocalDate` なら None
fn shift_nanos(name: &str, value: &Value, nanos: i128) -> Option<Result<Value, VmOutcome>> {
    let nanos = if name.contains("::minus") { -nanos } else { nanos };
    if let Some(time) = extract_time(value) {
        let (hour, minute, second, nano) = time_of_nanos((time_nanos(time) + nanos).rem_euclid(DAY_NANOS));
        return Some(Ok(Value::Native(NativeValue::LocalTime { hour, minute, second, nano })));
    }
    let ((y, m, d), time) = split_date_time(value)?;
    let total = time_nanos(time?) + nanos;
    let date = civil_from_days(days_from_civil(y, m, d) + total.div_euclid(DAY_NANOS) as i64);
    Some(Ok(join_date_time(date, Some(time_of_nanos(total.rem_euclid(DAY_NANOS))))))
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
        Value::Native(NativeValue::YearMonth { year, month }) => Some((i64::from(*year) * 12 + i64::from(*month), 0)),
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
    let same_zone = crate::stdlib_text_time::in_zone_of(b, a);
    let b = same_zone.as_ref().unwrap_or(b);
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
pub(crate) fn unsupported_unit(vm: &mut Vm, unit: &str, line: u32) -> Option<Result<Value, VmOutcome>> {
    let message = format!("Unsupported unit: {}", unit_display_name(unit));
    let outcome = vm.raise_exception("UnsupportedTemporalTypeException", message, line);
    Some(outcome.map_or(Ok(Value::Null), Err))
}

/// `ISO_LOCAL_DATE` などの書式の先頭に付いている、厳密に読み取ることを表す印
const STRICT: char = '\u{2}';

/// `ISO_LOCAL_TIME` などの書式の、必要なときだけ付ける部分。秒の小数部、時差、`[Asia/Tokyo]` のような地域
const OPTIONAL_FRACTION: char = '\u{3}';
const OPTIONAL_OFFSET: char = '\u{4}';
const OPTIONAL_ZONE: char = '\u{5}';

/// `String.format` に渡された地域を、書式の先頭に付けて渡すための区切り
pub(crate) const FORMAT_LOCALE: char = '\u{1}';

/// `DateTimeFormatter`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateFormat {
    pub pattern: String,
    /// `ofLocalizedDate` などで作ったときの、日付と時刻の `FormatStyle`
    pub styles: Option<(Option<u8>, Option<u8>)>,
    pub locale: String,
    pub is_strict: bool,
}

fn formatter_value(format: DateFormat) -> Value {
    Value::Native(NativeValue::DateTimeFormatter(Rc::new(format)))
}

/// `ofLocalizedDate` などで作った書式を、地域に合わせて決める
fn with_locale(vm: &mut Vm, mut format: DateFormat, line: u32) -> Result<Value, VmOutcome> {
    if let Some((date, time)) = format.styles {
        match locale::localized_pattern(&format.locale, date, time) {
            Some(pattern) => format.pattern = pattern,
            None => {
                let what = format!("地域に合わせた日付の書式（{}）", format.locale);
                return Err(unsupported_locale(vm, &what, line));
            }
        }
    }
    Ok(formatter_value(format))
}

/// 対応していない地域を使ったときの例外
fn unsupported_locale(vm: &mut Vm, what: &str, line: u32) -> VmOutcome {
    let message = format!("Demitasse は、{what}に対応していません");
    vm.raise_and_stop("UnsupportedOperationException", None, message, line)
}

fn style_names(name: &str) -> &'static [&'static str] {
    if name.starts_with("TextStyle") { &demitasse_core::types::TEXT_STYLES } else { &demitasse_core::types::FORMAT_STYLES }
}

fn style_constant(name: &str, index: u8) -> Value {
    Value::Native(if name.starts_with("TextStyle") { NativeValue::TextStyle(index) } else { NativeValue::FormatStyle(index) })
}

fn locale_value(language: &str, country: &str) -> Value {
    Value::Native(NativeValue::Locale(locale::locale_tag(language, country)))
}

/// 日付や時刻を文字列にできない理由
enum FormatFailure {
    /// その値が持っていない項目
    Field(&'static str),
    Zone,
    Locale,
}

fn format_or_raise(vm: &mut Vm, temporal: &Value, format: &DateFormat, line: u32) -> Result<Value, VmOutcome> {
    let (exception, message) = match format_temporal(temporal, format) {
        Ok(text) => return Ok(Value::str(text)),
        Err(FormatFailure::Field(field)) => ("UnsupportedTemporalTypeException", format!("Unsupported field: {field}")),
        Err(FormatFailure::Zone) => {
            ("DateTimeException", format!("Unable to extract ZoneId from temporal {}", temporal.to_java_string()))
        }
        Err(FormatFailure::Locale) => {
            let what = format!("月や曜日などの名前の表示（{}）", format.locale);
            return Err(unsupported_locale(vm, &what, line));
        }
    };
    vm.raise_exception(exception, message, line).map_or(Ok(Value::Null), Err)
}

/// 書式の文字列に沿って読み取った値（年・月・日・時・分・秒・ナノ秒）
struct ParsedTemporal {
    date: Option<(i32, u8, u8)>,
    time: Option<(u8, u8, u8, u32)>,
}

/// 読み取った項目
#[derive(Default)]
struct ParsedFields {
    year: Option<i32>,
    month: Option<i32>,
    day: Option<i32>,
    hour: Option<i32>,
    /// 1〜12 で書いた時（`h`）
    hour_of_half: Option<i32>,
    minute: Option<i32>,
    second: Option<i32>,
    nano: Option<i32>,
    is_pm: Option<bool>,
    day_of_week: Option<u8>,
}

impl ParsedFields {
    /// 項目の値を調べて、日付と時刻にする。`Err` は、JDK の例外のメッセージの続き
    fn resolve(self, is_strict: bool) -> Result<ParsedTemporal, String> {
        let check = |field: &str, value: Option<i32>, min: i32, max: i32| match value {
            Some(v) if !(min..=max).contains(&v) => Err(format!("Invalid value for {field} (valid values {min} - {max}): {v}")),
            value => Ok(value),
        };
        let mut date = None;
        if let (Some(year), Some(month), Some(day)) = (self.year, self.month, self.day) {
            let is_plausible = (1..=12).contains(&month) && (1..=31).contains(&day);
            let last = if is_plausible { i32::from(days_in_month(year, month as u8)) } else { 0 };
            // 既定（SMART）では、2月30日のような日を月末に丸める
            if !is_plausible || (is_strict && day > last) {
                return Err(date_error(year, month, day));
            }
            date = Some((year, month as u8, day.min(last) as u8));
        }
        check("ClockHourOfAmPm", self.hour_of_half, 1, 12)?;
        let half = self.hour_of_half.zip(self.is_pm).map(|(hour, is_pm)| hour % 12 + if is_pm { 12 } else { 0 });
        let mut hour = self.hour.or(half);
        let minute = check("MinuteOfHour", self.minute, 0, 59);
        let rest = [self.minute, self.second, self.nano];
        // `24:00` は、次の日の 0 時
        if !is_strict && hour == Some(24) && rest.iter().all(|v| v.unwrap_or(0) == 0) {
            hour = Some(0);
            date = date.map(|(y, m, d)| civil_from_days(days_from_civil(y, m, d) + 1));
        }
        check("HourOfDay", hour, 0, 23)?;
        let (minute, second) = (minute?, check("SecondOfMinute", self.second, 0, 59)?);
        let time = hour.map(|h| {
            (h as u8, minute.unwrap_or(0) as u8, second.unwrap_or(0) as u8, self.nano.unwrap_or(0) as u32)
        });
        if let (Some((y, m, d)), Some(given)) = (date, self.day_of_week) {
            let actual = day_of_week_from_ymd(y, m, d);
            if given != actual {
                let shown = NativeValue::LocalDate { year: y, month: m, day: d };
                let shown = Value::Native(shown).to_java_string();
                return Err(format!("Conflict found: Field DayOfWeek {actual} differs from DayOfWeek {given} derived from {shown}"));
            }
        }
        Ok(ParsedTemporal { date, time })
    }
}

/// `text` を `pattern` に沿って読み取る。`uuuu-MM-dd` のように文字を重ねた部分は、桁数も一致する必要がある。
/// `Err` は、JDK の例外のメッセージ
fn parse_temporal(text: &str, format: &DateFormat) -> Result<ParsedTemporal, String> {
    let shown = match text.char_indices().nth(64) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_string(),
    };
    let fields = read_fields(text, format).map_err(|reason| format!("Text '{shown}' could not be parsed{reason}"))?;
    fields.resolve(format.is_strict).map_err(|reason| format!("Text '{shown}' could not be parsed: {reason}"))
}

/// 書式に沿って、項目の値を読む。値の範囲は、まだ調べない
fn read_fields(text: &str, format: &DateFormat) -> Result<ParsedFields, String> {
    let chars: Vec<char> = text.chars().collect();
    // ISO の書式では、秒と小数部を省略できる
    let iso_time = format!("HH:mm:ss{OPTIONAL_FRACTION}");
    let mut pattern = format.pattern.replace([OPTIONAL_OFFSET, OPTIONAL_ZONE], "");
    if pattern.contains(&iso_time) {
        pattern = pattern.replace(&iso_time, &iso_time_pattern(text));
    }
    let pat: Vec<char> = pattern.chars().collect();
    // `names` のうち、`i` 文字目から始まるものの番号と文字数
    let find_name = |i: usize, names: &[Option<String>]| {
        let is_here = |name: &str| name.chars().enumerate().all(|(k, c)| chars.get(i + k) == Some(&c));
        let found = names.iter().enumerate().filter_map(|(n, name)| Some((n, name.as_deref()?)));
        found.filter(|(_, name)| is_here(name)).map(|(n, name)| (n, name.chars().count())).max_by_key(|(_, len)| *len)
    };
    let width_of = |count: usize| match count {
        0..=3 => 1,
        4 => 0,
        _ => 2,
    };
    let mut fields = ParsedFields::default();
    let (mut i, mut p) = (0, 0);
    while p < pat.len() {
        let c = pat[p];
        let failed = || format!(" at index {i}");
        if c == '\'' {
            let literal: Vec<char> = pat[p + 1..].iter().copied().take_while(|&c| c != '\'').collect();
            // `''` は、1つの `'`
            let expected = if literal.is_empty() { vec!['\''] } else { literal.clone() };
            if !chars[i..].starts_with(&expected) {
                return Err(failed());
            }
            i += expected.len();
            p += literal.len() + 2;
            continue;
        }
        let count = pat[p..].iter().take_while(|&&x| x == c).count();
        if c == 'a' {
            let names = locale::am_pm(&format.locale).ok_or_else(failed)?.map(|name| Some(name.to_string()));
            let (index, len) = find_name(i, &names).ok_or_else(failed)?;
            fields.is_pm = Some(index == 1);
            i += len;
        } else if c == 'E' {
            let names: Vec<_> =
                (1..=7).map(|d| locale::display_name(&NativeValue::DayOfWeek(d), width_of(count), &format.locale)).collect();
            let (index, len) = find_name(i, &names).ok_or_else(failed)?;
            fields.day_of_week = Some(index as u8 + 1);
            i += len;
        } else if matches!(c, 'M' | 'L') && count >= 3 {
            let names: Vec<_> =
                (1..=12).map(|m| locale::display_name(&NativeValue::Month(m), width_of(count), &format.locale)).collect();
            let (index, len) = find_name(i, &names).ok_or_else(failed)?;
            fields.month = Some(index as i32 + 1);
            i += len;
        } else if c.is_ascii_alphabetic() {
            let digits = chars[i..].iter().take_while(|x| x.is_ascii_digit()).count();
            // 次の書式文字が続くとき（yyyyMMdd など）は、その分を残す
            let width = if count == 1 { digits.min(if c == 'y' || c == 'u' { 9 } else { 2 }) } else { count };
            if width == 0 || digits < width {
                return Err(failed());
            }
            let num: String = chars[i..i + width].iter().collect();
            let n: i32 = num.parse().map_err(|_| failed())?;
            match c {
                // STRICT では、紀元のない年（y）から日付を決められない
                'y' if format.is_strict => {}
                'y' | 'u' => fields.year = Some(if count == 2 { 2000 + n } else { n }),
                'M' | 'L' => fields.month = Some(n),
                'd' => fields.day = Some(n),
                'H' => fields.hour = Some(n),
                'h' => fields.hour_of_half = Some(n),
                'm' => fields.minute = Some(n),
                's' => fields.second = Some(n),
                'S' if width <= 9 => fields.nano = Some(n * 10i32.pow(9 - width as u32)),
                _ => return Err(failed()),
            }
            i += width;
        } else {
            if chars.get(i) != Some(&c) {
                return Err(failed());
            }
            i += 1;
            p += 1;
            continue;
        }
        p += count;
    }
    if i < chars.len() {
        return Err(format!(", unparsed text found at index {i}"));
    }
    Ok(fields)
}

/// 読み取った項目から `class` の値を作れないときの、JDK の例外のメッセージ
fn unobtainable(text: &str, class: &str, parsed: &ParsedTemporal) -> String {
    let date = parsed.date.map(|(year, month, day)| Value::Native(NativeValue::LocalDate { year, month, day }).to_java_string());
    let time = parsed.time.map(|(hour, minute, second, nano)| {
        Value::Native(NativeValue::LocalTime { hour, minute, second, nano }).to_java_string()
    });
    let resolved = date.or(time).map_or(String::new(), |v| format!(" resolved to {v}"));
    format!(
        "Text '{text}' could not be parsed: Unable to obtain {class} from TemporalAccessor: {{}},ISO{resolved} of type java.time.format.Parsed"
    )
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

fn iso_format(pattern: String) -> DateFormat {
    DateFormat { pattern, styles: None, locale: String::new(), is_strict: true }
}

pub(crate) fn parse_local_date(s: &str, pat: Option<&DateFormat>) -> Result<(i32, u8, u8), String> {
    let parsed = parse_temporal(s, pat.unwrap_or(&iso_format("uuuu-MM-dd".to_string())))?;
    parsed.date.ok_or_else(|| unobtainable(s, "LocalDate", &parsed))
}

fn parse_local_time(s: &str, pat: Option<&DateFormat>) -> Result<(u8, u8, u8, u32), String> {
    let parsed = parse_temporal(s, pat.unwrap_or(&iso_format(iso_time_pattern(s))))?;
    parsed.time.ok_or_else(|| unobtainable(s, "LocalTime", &parsed))
}

fn parse_local_datetime(s: &str, pat: Option<&DateFormat>) -> Result<(i32, u8, u8, u8, u8, u8, u32), String> {
    let iso = iso_format(format!("uuuu-MM-dd'T'{}", iso_time_pattern(s)));
    let parsed = parse_temporal(s, pat.unwrap_or(&iso))?;
    let Some(((y, mo, d), (h, mi, sec, nano))) = parsed.date.zip(parsed.time) else {
        return Err(unobtainable(s, "LocalDateTime", &parsed));
    };
    Ok((y, mo, d, h, mi, sec, nano))
}

fn format_temporal(v: &Value, format: &DateFormat) -> Result<String, FormatFailure> {
    let zone = match v {
        Value::Native(NativeValue::ZonedDateTime { zone, offset, .. }) => Some((zone.as_str(), *offset)),
        _ => None,
    };
    let first_day = crate::stdlib_more::first_day(v);
    let is_month_only = first_day.is_some();
    let local = crate::stdlib_text_time::local_of(v).or(first_day);
    let v = local.as_ref().unwrap_or(v);
    let (date, time) = match extract_dt(v) {
        Some((year, month, day, hour, minute, second, nano)) => {
            (Some((year, month, day)), Some((hour, minute, second, nano)))
        }
        None => (extract_date(v), extract_time(v)),
    };
    if date.is_none() && time.is_none() {
        return Ok(v.to_java_string());
    }
    let mut out = String::new();
    let chars: Vec<char> = format.pattern.chars().collect();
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
        let count = chars[i..].iter().take_while(|&&next| next == c).count();
        i += count;
        let of_date = |field: &'static str| {
            let missing = is_month_only && field.starts_with("Day");
            date.filter(|_| !missing).ok_or(FormatFailure::Field(field))
        };
        let of_time = |field| time.ok_or(FormatFailure::Field(field));
        let name = |value: NativeValue| {
            let width = match count {
                0..=3 => 1,
                4 => 0,
                _ => 2,
            };
            locale::display_name(&value, width, &format.locale).ok_or(FormatFailure::Locale)
        };
        let number = match c {
            'y' | 'u' => {
                let (year, ..) = of_date(if c == 'y' { "YearOfEra" } else { "Year" })?;
                if count == 2 { year.rem_euclid(100) } else { year }
            }
            'M' | 'L' => {
                let (_, month, _) = of_date("MonthOfYear")?;
                if count >= 3 {
                    out.push_str(&name(NativeValue::Month(month))?);
                    continue;
                }
                i32::from(month)
            }
            'd' => i32::from(of_date("DayOfMonth")?.2),
            'E' => {
                let (year, month, day) = of_date("DayOfWeek")?;
                out.push_str(&name(NativeValue::DayOfWeek(day_of_week_from_ymd(year, month, day)))?);
                continue;
            }
            'a' => {
                let (hour, ..) = of_time("AmPmOfDay")?;
                out.push_str(locale::am_pm(&format.locale).ok_or(FormatFailure::Locale)?[usize::from(hour >= 12)]);
                continue;
            }
            'H' => i32::from(of_time("HourOfDay")?.0),
            'h' => i32::from((of_time("ClockHourOfAmPm")?.0 + 11) % 12 + 1),
            'm' => i32::from(of_time("MinuteOfHour")?.1),
            's' => i32::from(of_time("SecondOfMinute")?.2),
            'S' => {
                let nanos = format!("{:09}", of_time("NanoOfSecond")?.3);
                out.push_str(&nanos[..count.min(9)]);
                continue;
            }
            OPTIONAL_FRACTION => {
                let nanos = format!("{:09}", of_time("NanoOfSecond")?.3);
                let digits = nanos.trim_end_matches('0');
                if !digits.is_empty() {
                    out.push_str(&format!(".{digits}"));
                }
                continue;
            }
            OPTIONAL_OFFSET | OPTIONAL_ZONE if zone.is_none() => continue,
            OPTIONAL_ZONE => {
                let (id, _) = zone.ok_or(FormatFailure::Zone)?;
                if crate::zone::is_region(id) {
                    out.push_str(&format!("[{id}]"));
                }
                continue;
            }
            'V' => {
                out.push_str(zone.ok_or(FormatFailure::Zone)?.0);
                continue;
            }
            'z' => {
                let (id, offset) = zone.ok_or(FormatFailure::Zone)?;
                let name = crate::zone::zone_name(id, offset, count >= 4, &format.locale);
                out.push_str(&name.ok_or(FormatFailure::Locale)?);
                continue;
            }
            'x' | 'X' | 'Z' | 'O' | OPTIONAL_OFFSET => {
                let (_, offset) = zone.ok_or(FormatFailure::Field("OffsetSeconds"))?;
                out.push_str(&offset_pattern(c, count, offset));
                continue;
            }
            _ => {
                out.extend(std::iter::repeat_n(c, count));
                continue;
            }
        };
        out.push_str(&format!("{number:0count$}"));
    }
    Ok(out)
}

/// 書式の `x`・`X`・`Z`・`O`
fn offset_pattern(letter: char, count: usize, offset: i32) -> String {
    let is_gmt = letter == 'O' || (letter == 'Z' && count == 4);
    // 秒まで表示するのは、一部の書式だけ
    let has_seconds = is_gmt || letter == OPTIONAL_OFFSET || count >= 4;
    let offset = if has_seconds { offset } else { offset / 60 * 60 };
    if offset == 0 {
        match letter {
            _ if is_gmt => return "GMT".to_string(),
            'X' | OPTIONAL_OFFSET => return "Z".to_string(),
            'Z' if count == 5 => return "Z".to_string(),
            _ => {}
        }
    }
    let text = crate::zone::offset_text(offset, ":");
    if is_gmt {
        let short = text.replacen("+0", "+", 1).replacen("-0", "-", 1);
        return format!("GMT{}", if count == 1 { short.trim_end_matches(":00") } else { &text });
    }
    match (letter, count) {
        (OPTIONAL_OFFSET, _) | (_, 3 | 5) if letter != 'Z' || count == 5 => text,
        ('x' | 'X', 1) => text.trim_end_matches(":00").replace(':', ""),
        _ => text.replace(':', ""),
    }
}

fn ord_to_int(o: Ordering) -> i32 {
    match o {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}
