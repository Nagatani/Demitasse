//! `java.time` の細かいメソッドと、使う機会の少ない標準ライブラリのメソッド。

use crate::fdlibm;
use crate::stdlib_time::{
    date_error, day_of_year, days_from_civil, days_in_month, dispatch_time, duration_of, extract_date, extract_dur,
    extract_period, extract_time, is_leap_year, join_date_time, split_date_time, time_nanos, time_of_nanos,
};
use crate::value::{civil_from_days, NativeValue, Value};
use crate::vm::{Vm, VmOutcome};
use std::rc::Rc;

type Outcome = Result<Value, VmOutcome>;

const DATE_TIME: &str = "DateTimeException";
const UNSUPPORTED: &str = "UnsupportedTemporalTypeException";
const SECOND: i128 = 1_000_000_000;

fn raise(vm: &mut Vm, exception: &str, message: String, line: u32) -> VmOutcome {
    vm.raise_and_stop(exception, Some(message.clone()), message, line)
}

fn date_value((year, month, day): (i32, u8, u8)) -> Value {
    Value::Native(NativeValue::LocalDate { year, month, day })
}

fn year_month(value: &Value) -> Option<(i32, u8)> {
    match value {
        Value::Native(NativeValue::YearMonth { year, month }) => Some((*year, *month)),
        Value::Native(NativeValue::ZonedDateTime { .. }) => year_month(&crate::stdlib_text_time::local_of(value)?),
        _ => split_date_time(value).map(|((y, m, _), _)| (y, m)),
    }
}

/// `YearMonth` を、その月の1日にしたもの
pub(crate) fn first_day(value: &Value) -> Option<Value> {
    match value {
        Value::Native(NativeValue::YearMonth { year, month }) => Some(date_value((*year, *month, 1))),
        _ => None,
    }
}

/// `ChronoField` の値。その日付や時刻にないものは `None`
fn field_value(value: &Value, field: &str) -> Option<i64> {
    let is_month_only = matches!(value, Value::Native(NativeValue::YearMonth { .. }));
    let local = crate::stdlib_text_time::local_of(value).or_else(|| first_day(value));
    let value = local.as_ref().unwrap_or(value);
    let split = split_date_time(value);
    let date = split.map(|(date, _)| date);
    let time = split.and_then(|(_, time)| time).or_else(|| extract_time(value));
    if let (Some((year, month, _)), true) = (date, matches!(field, "MONTH_OF_YEAR" | "PROLEPTIC_MONTH" | "YEAR_OF_ERA" | "YEAR" | "ERA")) {
        return Some(match field {
            "MONTH_OF_YEAR" => i64::from(month),
            "PROLEPTIC_MONTH" => i64::from(year) * 12 + i64::from(month) - 1,
            "YEAR" => i64::from(year),
            "ERA" => i64::from(year >= 1),
            _ => i64::from(if year >= 1 { year } else { 1 - year }),
        });
    }
    if let Some((year, month, day)) = date.filter(|_| !is_month_only) {
        let of_year = i64::from(day_of_year(year, month, day));
        let of_month = i64::from(day);
        let epoch_day = days_from_civil(year, month, day);
        let found = match field {
            "DAY_OF_WEEK" => Some((epoch_day + 3).rem_euclid(7) + 1),
            "ALIGNED_DAY_OF_WEEK_IN_MONTH" => Some((of_month - 1) % 7 + 1),
            "ALIGNED_DAY_OF_WEEK_IN_YEAR" => Some((of_year - 1) % 7 + 1),
            "DAY_OF_MONTH" => Some(of_month),
            "DAY_OF_YEAR" => Some(of_year),
            "EPOCH_DAY" => Some(epoch_day),
            "ALIGNED_WEEK_OF_MONTH" => Some((of_month - 1) / 7 + 1),
            "ALIGNED_WEEK_OF_YEAR" => Some((of_year - 1) / 7 + 1),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
    }
    let time = time?;
    let nanos = time_nanos(time) as i64;
    let (hour, minute, second, nano) = (i64::from(time.0), i64::from(time.1), i64::from(time.2), i64::from(time.3));
    Some(match field {
        "NANO_OF_SECOND" => nano,
        "NANO_OF_DAY" => nanos,
        "MICRO_OF_SECOND" => nano / 1_000,
        "MICRO_OF_DAY" => nanos / 1_000,
        "MILLI_OF_SECOND" => nano / 1_000_000,
        "MILLI_OF_DAY" => nanos / 1_000_000,
        "SECOND_OF_MINUTE" => second,
        "SECOND_OF_DAY" => nanos / 1_000_000_000,
        "MINUTE_OF_HOUR" => minute,
        "MINUTE_OF_DAY" => hour * 60 + minute,
        "HOUR_OF_AMPM" => hour % 12,
        "CLOCK_HOUR_OF_AMPM" => (hour + 11) % 12 + 1,
        "HOUR_OF_DAY" => hour,
        "CLOCK_HOUR_OF_DAY" => (hour + 23) % 24 + 1,
        "AMPM_OF_DAY" => hour / 12,
        _ => return None,
    })
}

/// `with(field, n)` に渡せる最大値（最小値は、名前が時刻の一部なら 0）と、JDK での範囲の書き方
fn field_range(field: &str) -> Option<(i64, i64, &'static str)> {
    Some(match field {
        "MONTH_OF_YEAR" => (1, 12, "1 - 12"),
        "DAY_OF_MONTH" => (1, 31, "1 - 28/31"),
        "DAY_OF_YEAR" => (1, 366, "1 - 365/366"),
        "DAY_OF_WEEK" => (1, 7, "1 - 7"),
        "HOUR_OF_DAY" => (0, 23, "0 - 23"),
        "MINUTE_OF_HOUR" | "SECOND_OF_MINUTE" => (0, 59, "0 - 59"),
        "MINUTE_OF_DAY" => (0, 1439, "0 - 1439"),
        "SECOND_OF_DAY" => (0, 86_399, "0 - 86399"),
        "MILLI_OF_SECOND" => (0, 999, "0 - 999"),
        "MICRO_OF_SECOND" => (0, 999_999, "0 - 999999"),
        "NANO_OF_SECOND" => (0, 999_999_999, "0 - 999999999"),
        "MILLI_OF_DAY" => (0, 86_399_999, "0 - 86399999"),
        "MICRO_OF_DAY" => (0, 86_399_999_999, "0 - 86399999999"),
        "NANO_OF_DAY" => (0, 86_399_999_999_999, "0 - 86399999999999"),
        "YEAR" => (-999_999_999, 999_999_999, "-999999999 - 999999999"),
        "EPOCH_DAY" => (-365_243_219_162, 365_241_780_471, "-365243219162 - 365241780471"),
        _ => return None,
    })
}

fn with_field(vm: &mut Vm, value: &Value, field: &str, label: &str, n: i64, line: u32) -> Option<Outcome> {
    let Some((min, max, shown)) = field_range(field).filter(|_| field_value(value, field).is_some()) else {
        return Some(Err(raise(vm, UNSUPPORTED, format!("Unsupported field: {label}"), line)));
    };
    if n < min || n > max {
        return Some(Err(raise(vm, DATE_TIME, format!("Invalid value for {label} (valid values {shown}): {n}"), line)));
    }
    if let Some((year, month)) = first_day(value).and_then(|_| year_month(value)) {
        let (year, month) = if field == "YEAR" { (n as i32, month) } else { (year, n as u8) };
        return Some(Ok(Value::Native(NativeValue::YearMonth { year, month })));
    }
    let parts = split_date_time(value);
    let time = parts.and_then(|(_, time)| time).or_else(|| extract_time(value));
    if let (Some(((year, month, day), _)), true) = (parts, field.contains("YEAR") || field.starts_with("DAY") || field == "EPOCH_DAY") {
        let epoch_day = days_from_civil(year, month, day);
        let date = match field {
            "YEAR" => (n as i32, month, day.min(days_in_month(n as i32, month))),
            "MONTH_OF_YEAR" => (year, n as u8, day.min(days_in_month(year, n as u8))),
            "DAY_OF_MONTH" if n > i64::from(days_in_month(year, month)) => {
                return Some(Err(raise(vm, DATE_TIME, date_error(year, i32::from(month), n as i32), line)));
            }
            "DAY_OF_MONTH" => (year, month, n as u8),
            "DAY_OF_YEAR" => match date_of_year_day(vm, year, n as i32, line) {
                Ok(date) => date,
                Err(outcome) => return Some(Err(outcome)),
            },
            "DAY_OF_WEEK" => civil_from_days(epoch_day + n - field_value(value, field)?),
            _ => civil_from_days(n),
        };
        return Some(Ok(join_date_time(date, time)));
    }
    let nanos = time_nanos(time?);
    let old = i128::from(field_value(value, field)?);
    let unit = match field {
        "NANO_OF_SECOND" | "NANO_OF_DAY" => 1,
        "MICRO_OF_SECOND" | "MICRO_OF_DAY" => 1_000,
        "MILLI_OF_SECOND" | "MILLI_OF_DAY" => 1_000_000,
        "SECOND_OF_MINUTE" | "SECOND_OF_DAY" => SECOND,
        "MINUTE_OF_HOUR" | "MINUTE_OF_DAY" => 60 * SECOND,
        _ => 3600 * SECOND,
    };
    // ミリ秒やマイクロ秒を変えると、それより細かい部分は 0 になる
    let rest = if field.starts_with("MI") && !field.starts_with("MINUTE") { nanos % unit } else { 0 };
    let changed = time_of_nanos(nanos - rest + (i128::from(n) - old) * unit);
    Some(Ok(match parts {
        Some((date, _)) => join_date_time(date, Some(changed)),
        None => {
            let (hour, minute, second, nano) = changed;
            Value::Native(NativeValue::LocalTime { hour, minute, second, nano })
        }
    }))
}

fn date_of_year_day(vm: &mut Vm, year: i32, n: i32, line: u32) -> Result<(i32, u8, u8), VmOutcome> {
    if !(1..=366).contains(&n) {
        let message = format!("Invalid value for DayOfYear (valid values 1 - 365/366): {n}");
        return Err(raise(vm, DATE_TIME, message, line));
    }
    if n == 366 && !is_leap_year(year) {
        let message = format!("Invalid date 'DayOfYear 366' as '{year}' is not a leap year");
        return Err(raise(vm, DATE_TIME, message, line));
    }
    Ok(civil_from_days(days_from_civil(year, 1, 1) + i64::from(n) - 1))
}

/// 符号と数字。なければ `None`（`text` は進めない）
fn take_number<'a>(text: &mut &'a str) -> Option<&'a str> {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let len = digits.bytes().take_while(u8::is_ascii_digit).count();
    let end = text.len() - digits.len() + len;
    let (number, rest) = text.split_at(end);
    (len > 0).then(|| {
        *text = rest;
        number
    })
}

/// 先頭の符号と `P` を読み飛ばす。負なら -1
fn take_sign(text: &mut &str) -> Option<i64> {
    let sign = if text.starts_with('-') { -1 } else { 1 };
    *text = text.strip_prefix(['+', '-']).unwrap_or(text).strip_prefix('P')?;
    Some(sign)
}

fn parse_duration(text: &str) -> Option<i128> {
    let upper = text.to_ascii_uppercase();
    let mut rest = upper.as_str();
    let sign = i128::from(take_sign(&mut rest)?);
    let (mut total, mut count, mut in_time) = (0i128, 0, false);
    let mut units = [('D', 86_400), ('H', 3600), ('M', 60), ('S', 1)].iter();
    while !rest.is_empty() {
        if !in_time && rest.starts_with('T') {
            in_time = true;
            rest = &rest[1..];
            count = 0;
            continue;
        }
        let number = take_number(&mut rest)?;
        let mut nanos = number.parse::<i128>().ok()? * SECOND;
        if let Some(fraction) = rest.strip_prefix(['.', ',']) {
            let len = fraction.bytes().take_while(u8::is_ascii_digit).count();
            rest = &fraction[len..];
            if len > 9 || !rest.starts_with('S') {
                return None;
            }
            let part = format!("{:0<9}", &fraction[..len]).parse::<i128>().ok()?;
            nanos += if number.starts_with('-') { -part } else { part };
        }
        let unit = rest.chars().next()?;
        let (_, seconds) = units.find(|(u, _)| *u == unit)?;
        if in_time == (unit == 'D') {
            return None;
        }
        rest = &rest[1..];
        total += nanos * seconds;
        count += 1;
    }
    (count > 0).then_some(sign * total)
}

fn parse_period(text: &str) -> Option<(i32, i32, i32)> {
    let upper = text.to_ascii_uppercase();
    let mut rest = upper.as_str();
    let sign = take_sign(&mut rest)?;
    if rest.is_empty() {
        return None;
    }
    let mut parts = [0i64; 4];
    let mut next = 0;
    while !rest.is_empty() {
        let number: i64 = take_number(&mut rest)?.parse().ok()?;
        let index = "YMWD".find(rest.chars().next()?).filter(|&i| i >= next)?;
        rest = &rest[1..];
        parts[index] = sign * number;
        next = index + 1;
    }
    let [years, months, weeks, days] = parts;
    Some((i32::try_from(years).ok()?, i32::try_from(months).ok()?, i32::try_from(weeks * 7 + days).ok()?))
}

/// `2024-02` の形の年月。読み取れなければ、JDK の例外メッセージの後半
fn parse_year_month(text: &str) -> Result<(i32, u8), String> {
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let at = |index: usize| Err(format!("could not be parsed at index {index}"));
    if digits(text) != 4 {
        return at(0);
    }
    let Some(month) = text[4..].strip_prefix('-') else { return at(4) };
    if digits(month) < 2 {
        return at(5);
    }
    if month.len() > 2 {
        return Err("could not be parsed, unparsed text found at index 7".to_string());
    }
    let year = text[..4].parse().unwrap_or(0);
    match month.parse().unwrap_or(0) {
        month @ 1..=12 => Ok((year, month)),
        month => Err(format!(
            "could not be parsed: Unable to obtain YearMonth from TemporalAccessor: {{Year={year}, MonthOfYear={month}}},ISO of type java.time.format.Parsed"
        )),
    }
}

/// `Character.getType`。よく使う文字だけを正しく分類する
fn char_type(code: u32) -> i32 {
    let Some(c) = char::from_u32(code) else { return 19 };
    match c {
        '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' => 15,
        ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' => 12,
        '\u{2028}' => 13,
        '\u{2029}' => 14,
        '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{feff}' => 16,
        '_' | '\u{203f}' | '\u{2040}' | '\u{ff3f}' => 23,
        '-' | '\u{2010}'..='\u{2015}' | '\u{301c}' | '\u{3030}' | '\u{ff0d}' => 20,
        '(' | '[' | '{' | '（' | '［' | '｛' | '〝' | '｢' | '‚' | '„' => 21,
        ')' | ']' | '}' | '）' | '］' | '｝' | '〞' | '〟' | '｣' => 22,
        '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301b}' => if code % 2 == 0 { 21 } else { 22 },
        '«' | '‘' | '“' | '‹' => 29,
        '»' | '’' | '”' | '›' => 30,
        '+' | '<' | '=' | '>' | '|' | '~' | '¬' | '±' | '×' | '÷' | '←'..='↔' | '⇒' | '⇔' | '\u{2200}'..='\u{22ff}' | '＋' | '＜' | '＝'
        | '＞' | '｜' | '～' => 25,
        '$' | '¢'..='¥' | '\u{20a0}'..='\u{20c0}' | '＄' | '￠' | '￡' | '￥' => 26,
        '^' | '`' | '¨' | '¯' | '´' | '¸' | '゛' | '゜' | '＾' | '｀' | '￣' => 27,
        '¦' | '©' | '®' | '°' => 28,
        '§' | '¶' | '·' | '¿' | '¡' | '\u{2016}' | '\u{2017}' | '\u{2020}'..='\u{2027}' | '\u{2030}'..='\u{2038}' | '、' | '。' | '〃'
        | '・' | '､' | '｡' | '･' => 24,
        _ if c.is_ascii_punctuation() => 24,
        _ if ('！'..='～').contains(&c) && char::from_u32(code - 0xfee0).is_some_and(|a| a.is_ascii_punctuation()) => 24,
        '\u{300}'..='\u{36f}' | '\u{3099}' | '\u{309a}' | '\u{fe00}'..='\u{fe0f}' => 6,
        '\u{2b0}'..='\u{2c1}' | '々' | '〱'..='〵' | 'ゝ' | 'ゞ' | 'ー'..='ヾ' | 'ｰ' | 'ﾞ' | 'ﾟ' => 4,
        '\u{2160}'..='\u{2182}' | '〇' | '\u{3021}'..='\u{3029}' => 10,
        _ if crate::value::decimal_digit(c).is_some() => 9,
        _ if c.is_uppercase() && c.is_alphabetic() && !('Ⓐ'..='Ⓩ').contains(&c) => 1,
        _ if c.is_lowercase() && c.is_alphabetic() && !matches!(c, 'ª' | 'º' | 'ⓐ'..='ⓩ') => 2,
        _ if c.is_alphabetic() && !('Ⓐ'..='ⓩ').contains(&c) => 5,
        _ if c.is_numeric() => 11,
        '\u{2190}'..='\u{2bff}' | '〒' | '\u{3200}'..='\u{33ff}' | '\u{1f000}'..='\u{1faff}' => 28,
        '\u{e000}'..='\u{f8ff}' => 18,
        _ => 0,
    }
}

pub(crate) fn dispatch_more(vm: &mut Vm, name: &str, args: &[Value], line: u32) -> Option<Outcome> {
    let int = |i: usize| args.get(i).and_then(|v| v.as_int()).unwrap_or(0);
    let long = |i: usize| args.get(i).and_then(Value::as_long).unwrap_or(0);
    let text = |i: usize| args.get(i).map(|v| v.to_java_string()).unwrap_or_default();
    Some(Ok(match name {
        // ===== java.time =====
        "LocalDate::datesUntil" => {
            let start = extract_date(args.first()?)?;
            let end = extract_date(args.get(1)?)?;
            let epoch = |(y, m, d)| days_from_civil(y, m, d);
            let (years, months, days) = match args.get(2) {
                Some(step) => extract_period(step)?,
                None => (0, 0, 1),
            };
            let months = years * 12 + months;
            if (months, days) == (0, 0) {
                return Some(Err(raise(vm, "IllegalArgumentException", "step is zero".to_string(), line)));
            }
            let is_back = months < 0 || days < 0;
            let (from, to) = (epoch(start), epoch(end));
            if if is_back { to > from } else { to < from } {
                let sign = if is_back { '>' } else { '<' };
                let message = format!("{} {sign} {}", args[1].to_java_string(), args[0].to_java_string());
                return Some(Err(raise(vm, "IllegalArgumentException", message, line)));
            }
            let mut dates = Vec::new();
            for n in 0.. {
                let (y, m, d) = crate::stdlib_time::add_months(start.0, start.1, start.2, months * n);
                let day = days_from_civil(y, m, d) + i64::from(days) * i64::from(n);
                if if is_back { day <= to } else { day >= to } {
                    break;
                }
                if let Err(outcome) = vm.check_stream_length(dates.len() + 1, line) {
                    return Some(Err(outcome));
                }
                dates.push(date_value(civil_from_days(day)));
            }
            Value::Stream(dates)
        }
        "LocalDate::ofYearDay" => match date_of_year_day(vm, int(0), int(1), line) {
            Ok(date) => date_value(date),
            Err(outcome) => return Some(Err(outcome)),
        },
        "LocalDate::withDayOfYear" | "LocalDateTime::withDayOfYear" => {
            let ((year, ..), time) = split_date_time(args.first()?)?;
            match date_of_year_day(vm, year, int(1), line) {
                Ok(date) => join_date_time(date, time),
                Err(outcome) => return Some(Err(outcome)),
            }
        }
        // 引数は、日付や時刻・`ChronoField` の名前・表示名・（`with` では）新しい値
        "ChronoField::isSupported" => Value::Bool(field_value(args.first()?, &text(1)).is_some()),
        "ChronoField::get" | "ChronoField::getLong" => {
            let (field, label) = (text(1), text(2));
            let Some(value) = field_value(args.first()?, &field) else {
                return Some(Err(raise(vm, UNSUPPORTED, format!("Unsupported field: {label}"), line)));
            };
            if name == "ChronoField::getLong" {
                return Some(Ok(Value::Long(value)));
            }
            if matches!(field.as_str(), "EPOCH_DAY" | "PROLEPTIC_MONTH" | "NANO_OF_DAY" | "MICRO_OF_DAY") {
                let message = format!("Invalid field '{label}' for get() method, use getLong() instead");
                return Some(Err(raise(vm, UNSUPPORTED, message, line)));
            }
            Value::Int(value as i32)
        }
        "ChronoField::with" => return with_field(vm, args.first()?, &text(1), &text(2), long(3), line),
        "ChronoUnit::isSupported" => {
            let Some(Value::Native(NativeValue::ChronoUnit(unit))) = args.get(1) else { return Some(Ok(Value::Bool(false))) };
            let is_time = matches!(unit.as_str(), "NANOS" | "MICROS" | "MILLIS" | "SECONDS" | "MINUTES" | "HOURS" | "HALF_DAYS");
            let is_month = matches!(unit.as_str(), "MONTHS" | "YEARS" | "DECADES" | "CENTURIES" | "MILLENNIA" | "ERAS");
            Value::Bool(match args.first()? {
                Value::Native(NativeValue::LocalDate { .. }) => !is_time && unit != "FOREVER",
                Value::Native(NativeValue::LocalTime { .. }) => is_time,
                Value::Native(NativeValue::YearMonth { .. }) => is_month,
                _ => unit != "FOREVER",
            })
        }

        "YearMonth::of" => {
            let month = match args.get(1) {
                Some(Value::Native(NativeValue::Month(month))) => i32::from(*month),
                _ => int(1),
            };
            if !(1..=12).contains(&month) {
                return Some(Err(raise(vm, DATE_TIME, date_error(int(0), month, 1), line)));
            }
            Value::Native(NativeValue::YearMonth { year: int(0), month: month as u8 })
        }
        "YearMonth::from" => {
            let (year, month) = year_month(args.first()?)?;
            Value::Native(NativeValue::YearMonth { year, month })
        }
        "YearMonth::parse" => {
            let given = text(0);
            let parsed = match args.get(1) {
                // 日を補って、日付として読む
                Some(Value::Native(NativeValue::DateTimeFormatter(format))) => {
                    let mut format = (**format).clone();
                    format.pattern.push_str("-dd");
                    crate::stdlib_time::parse_local_date(&format!("{given}-01"), Some(&format))
                        .map(|(year, month, _)| (year, month))
                        .map_err(|jdk| jdk.split_once("-01' ").map_or(jdk.clone(), |(_, reason)| reason.to_string()))
                }
                _ => parse_year_month(&given),
            };
            match parsed {
                Ok((year, month)) => Value::Native(NativeValue::YearMonth { year, month }),
                Err(reason) => {
                    return Some(Err(raise(vm, "DateTimeParseException", format!("Text '{given}' {reason}"), line)));
                }
            }
        }
        "YearMonth::atDay" => {
            let (year, month) = year_month(args.first()?)?;
            return dispatch_time(vm, "LocalDate::of", &[year, i32::from(month), int(1)].map(Value::Int), line);
        }
        "YearMonth::getMonth" => Value::Native(NativeValue::Month(year_month(args.first()?)?.1)),
        "YearMonth::isLeapYear" => Value::Bool(is_leap_year(year_month(args.first()?)?.0)),
        "YearMonth::lengthOfYear" => Value::Int(if is_leap_year(year_month(args.first()?)?.0) { 366 } else { 365 }),
        "YearMonth::isValidDay" => {
            let (year, month) = year_month(args.first()?)?;
            Value::Bool((1..=i32::from(days_in_month(year, month))).contains(&int(1)))
        }
        "YearMonth::isBefore" => Value::Bool(year_month(args.first()?)? < year_month(args.get(1)?)?),
        "YearMonth::isAfter" => Value::Bool(year_month(args.first()?)? > year_month(args.get(1)?)?),
        "YearMonth::compareTo" => {
            let ((y1, m1), (y2, m2)) = (year_month(args.first()?)?, year_month(args.get(1)?)?);
            Value::Int(if y1 == y2 { i32::from(m1) - i32::from(m2) } else { y1 - y2 })
        }
        "YearMonth::withMonth" => {
            let (year, _) = year_month(args.first()?)?;
            return dispatch_more(vm, "YearMonth::of", &[Value::Int(year), args.get(1)?.clone()], line);
        }
        "YearMonth::withYear" | "YearMonth::plusYears" | "YearMonth::minusYears" => {
            let (year, month) = year_month(args.first()?)?;
            let n = long(1) as i32;
            let year = match name {
                "YearMonth::withYear" => n,
                "YearMonth::plusYears" => year + n,
                _ => year - n,
            };
            Value::Native(NativeValue::YearMonth { year, month })
        }
        "YearMonth::plus" | "YearMonth::minus" => {
            let (year, month) = year_month(args.first()?)?;
            let Some(Value::Native(NativeValue::ChronoUnit(unit))) = args.get(2) else { return None };
            let months = match unit.as_str() {
                "MONTHS" => 1,
                "YEARS" => 12,
                "DECADES" => 120,
                "CENTURIES" => 1200,
                _ => return crate::stdlib_time::unsupported_unit(vm, unit, line),
            };
            let step = if name.ends_with("minus") { -long(1) } else { long(1) } * months;
            let total = i64::from(year) * 12 + i64::from(month) - 1 + step;
            Value::Native(NativeValue::YearMonth { year: total.div_euclid(12) as i32, month: (total.rem_euclid(12) + 1) as u8 })
        }
        "Year::atMonth" => {
            let Some(Value::Native(NativeValue::Year(year))) = args.first() else { return None };
            return dispatch_more(vm, "YearMonth::of", &[Value::Int(*year), args.get(1)?.clone()], line);
        }
        "Year::atDay" => {
            let Some(Value::Native(NativeValue::Year(year))) = args.first() else { return None };
            return dispatch_more(vm, "LocalDate::ofYearDay", &[Value::Int(*year), args.get(1)?.clone()], line);
        }
        "Month::maxLength" | "Month::minLength" | "Month::firstMonthOfQuarter" => {
            let Some(Value::Native(NativeValue::Month(month))) = args.first() else { return None };
            match name {
                "Month::firstMonthOfQuarter" => Value::Native(NativeValue::Month((month - 1) / 3 * 3 + 1)),
                _ => Value::Int(i32::from(days_in_month(if name.ends_with("maxLength") { 2024 } else { 2023 }, *month))),
            }
        }
        "Duration::dividedBy" => {
            let nanos = |v: &Value| extract_dur(v).map(|(s, n)| i128::from(s) * SECOND + i128::from(n));
            let total = nanos(args.first()?)?;
            let (divisor, is_duration) = match nanos(args.get(1)?) {
                Some(divisor) => (divisor, true),
                None => (i128::from(long(1)), false),
            };
            if divisor == 0 {
                return Some(Err(match is_duration {
                    true if total == 0 => raise(vm, "ArithmeticException", "Division undefined".to_string(), line),
                    true => raise(vm, "ArithmeticException", "Division by zero".to_string(), line),
                    false => raise(vm, "ArithmeticException", "Cannot divide by zero".to_string(), line),
                }));
            }
            if is_duration { Value::Long((total / divisor) as i64) } else { duration_of(total / divisor) }
        }
        "Duration::parse" => match parse_duration(&text(0)) {
            Some(nanos) => duration_of(nanos),
            None => {
                return Some(Err(raise(vm, "DateTimeParseException", "Text cannot be parsed to a Duration".to_string(), line)));
            }
        },
        "Period::parse" => match parse_period(&text(0)) {
            Some((years, months, days)) => Value::Native(NativeValue::Period { years, months, days }),
            None => {
                return Some(Err(raise(vm, "DateTimeParseException", "Text cannot be parsed to a Period".to_string(), line)));
            }
        },

        // ===== java.lang =====
        "BigInteger::fromBytes" => {
            let Some(Value::Array(bytes)) = args.first() else { return None };
            let bytes: Vec<i32> = bytes.borrow().iter().filter_map(|b| b.as_int()).collect();
            if bytes.is_empty() {
                let message = "Zero length BigInteger".to_string();
                return Some(Err(raise(vm, "NumberFormatException", message, line)));
            }
            crate::stdlib_bigint::from_bytes(&bytes)
        }
        "String::codePoints" => Value::Stream(text(0).chars().map(|c| Value::Int(c as i32)).collect()),
        "String::getChars" => {
            let units: Vec<u16> = text(0).encode_utf16().collect();
            let (begin, end, at) = (int(1), int(2), int(4));
            let Some(Value::Array(target)) = args.get(3) else { return None };
            if begin < 0 || end < begin || end as usize > units.len() {
                let message = format!("Range [{begin}, {end}) out of bounds for length {}", units.len());
                return Some(Err(raise(vm, "StringIndexOutOfBoundsException", message, line)));
            }
            let (count, len) = (end - begin, target.borrow().len());
            if at < 0 || at as usize + count as usize > len {
                let message = format!("Range [{at}, {at} + {count}) out of bounds for length {len}");
                return Some(Err(raise(vm, "StringIndexOutOfBoundsException", message, line)));
            }
            let part = units[begin as usize..end as usize].iter().map(|&u| Value::Char(u));
            for (slot, value) in target.borrow_mut()[at as usize..].iter_mut().zip(part) {
                *slot = value;
            }
            Value::Null
        }
        "Character::isSpaceChar" => Value::Bool(matches!(char_type(code_of(args)), 12..=14)),
        "Character::isTitleCase" => Value::Bool(matches!(code_of(args), 0x1c5 | 0x1c8 | 0x1cb | 0x1f2)),
        "Character::isDefined" => Value::Bool(char_type(code_of(args)) != 0),
        "Character::isISOControl" => Value::Bool(char_type(code_of(args)) == 15),
        "Character::isIdeographic" => Value::Bool(matches!(code_of(args),
            0x3006 | 0x3007 | 0x3021..=0x3029 | 0x3038..=0x303a | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfad9 | 0x20000..=0x323af)),
        "Character::getType" => Value::Int(char_type(code_of(args))),
        "Math::sinh" => Value::Double(fdlibm::sinh(double(args))),
        "Math::cosh" => Value::Double(fdlibm::cosh(double(args))),
        "Math::tanh" => Value::Double(fdlibm::tanh(double(args))),
        "Math::log1p" => Value::Double(fdlibm::log1p(double(args))),
        "Math::expm1" => Value::Double(fdlibm::expm1(double(args))),

        // ===== java.util =====
        "Random::nextBytes" => {
            let [Value::Native(NativeValue::Random(random)), Value::Array(bytes)] = args else { return None };
            let mut word = 0;
            for (i, slot) in bytes.borrow_mut().iter_mut().enumerate() {
                if i % 4 == 0 {
                    word = random.borrow_mut().next_int();
                }
                *slot = Value::Int(i32::from(word as i8));
                word >>= 8;
            }
            Value::Null
        }
        // 中身の配列の大きさは見えないので、何もしない
        "List::trimToSize" => Value::Null,
        "Collectors::into" => {
            let [Value::Stream(items), Value::Closure(supplier), Value::Closure(accumulate), _] = args else { return None };
            let container = match vm.call_closure_sync(supplier, Vec::new(), line) {
                Ok(container) => container,
                Err(outcome) => return Some(Err(outcome)),
            };
            for item in items {
                if let Err(outcome) = vm.call_closure_sync(accumulate, vec![container.clone(), item.clone()], line) {
                    return Some(Err(outcome));
                }
            }
            container
        }
        "Scanner::findInLine" => {
            let Some(Value::Native(NativeValue::Scanner(scanner))) = args.first() else { return None };
            let (pattern, flags) = match args.get(1)? {
                Value::Native(NativeValue::Pattern { pattern, flags }) => (pattern.clone(), *flags),
                other => (other.to_java_string(), 0),
            };
            let mut state = scanner.borrow_mut();
            let rest = &state.text[state.pos..];
            let current = rest.split(['\n', '\r']).next().unwrap_or_default().to_string();
            let found = crate::stdlib_regex::find_first(&pattern, flags, &current);
            let Some((matched, end)) = found else {
                state.last_match = None;
                return Some(Ok(Value::Null));
            };
            state.pos += end;
            let shown = crate::stdlib_regex::matched_text(&matched);
            state.last_match = Some(Rc::new(matched));
            Value::str(shown)
        }
        "Scanner::match" => {
            let Some(Value::Native(NativeValue::Scanner(scanner))) = args.first() else { return None };
            let found = scanner.borrow().last_match.clone();
            match found {
                Some(found) => crate::stdlib_regex::matcher_value(&found),
                None => {
                    let message = "No match result available".to_string();
                    return Some(Err(raise(vm, "IllegalStateException", message, line)));
                }
            }
        }
        _ => return None,
    }))
}

fn code_of(args: &[Value]) -> u32 {
    match args.first() {
        Some(Value::Char(c)) => u32::from(*c),
        other => other.and_then(|v| v.as_int()).unwrap_or(0) as u32,
    }
}

fn double(args: &[Value]) -> f64 {
    args.first().and_then(|v| v.as_double()).unwrap_or(0.0)
}
