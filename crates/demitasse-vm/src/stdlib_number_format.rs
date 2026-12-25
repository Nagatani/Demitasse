//! `java.text` の `DecimalFormat` と `NumberFormat`

use crate::value::{NativeValue, Value};
use crate::vm::{Vm, VmOutcome};
use std::cell::RefCell;
use std::rc::Rc;

/// 書式の設定。`set…` のメソッドで変えられる
#[derive(Debug, Clone, PartialEq)]
pub struct NumberFormatState {
    positive: (String, String),
    negative: (String, String),
    /// 桁区切りの間隔。区切らなければ 0
    grouping: usize,
    grouping_used: bool,
    min_int: usize,
    max_int: usize,
    min_frac: usize,
    max_frac: usize,
    /// `%` なら 2、`‰` なら 3 桁ずらす
    shift: i32,
    /// `E0` の `0` の数
    exponent: Option<usize>,
    always_point: bool,
    rounding: String,
    symbols: (char, char),
}

/// 0.d1d2d3… × 10^point の形の数
struct Digits {
    negative: bool,
    digits: Vec<u8>,
    point: i32,
}

impl Digits {
    /// `123.45` の形の文字列から作る
    fn parse(text: &str) -> Self {
        let (negative, text) = text.strip_prefix('-').map_or((false, text), |t| (true, t));
        let (int, frac) = text.split_once('.').unwrap_or((text, ""));
        let mut digits: Vec<u8> = int.bytes().chain(frac.bytes()).map(|b| b - b'0').collect();
        let mut point = int.len() as i32;
        let zeros = digits.iter().take_while(|&&d| d == 0).count();
        digits.drain(..zeros);
        point -= zeros as i32;
        let mut number = Self { negative, digits, point };
        number.trim();
        number
    }

    fn trim(&mut self) {
        while self.digits.last() == Some(&0) {
            self.digits.pop();
        }
        if self.digits.is_empty() {
            self.point = 0;
        }
    }

    /// 上から `keep` 桁に丸める。丸めが必要なのに `UNNECESSARY` なら `None`
    fn round(&mut self, keep: i32, mode: &str) -> Option<()> {
        if keep >= self.digits.len() as i32 {
            return Some(());
        }
        let first = if keep < 0 { 0 } else { self.digits[keep as usize] };
        let rest = keep < 0 || self.digits[keep as usize + 1..].iter().any(|&d| d != 0);
        let is_odd = keep > 0 && self.digits[keep as usize - 1] % 2 == 1;
        let up = match mode {
            "UP" => true,
            "DOWN" => false,
            "CEILING" => !self.negative,
            "FLOOR" => self.negative,
            "HALF_UP" => first >= 5,
            "HALF_DOWN" => first > 5 || first == 5 && rest,
            "UNNECESSARY" => return None,
            _ => first > 5 || first == 5 && (rest || is_odd),
        };
        let kept = keep.max(0);
        self.digits.truncate(kept as usize);
        if up {
            let mut i = kept as usize;
            loop {
                if i == 0 {
                    // 999 → 1000、0.04 を小数第1位に切り上げて 0.1
                    self.digits.insert(0, 1);
                    self.point += 1 + kept - keep;
                    break;
                }
                i -= 1;
                if self.digits[i] < 9 {
                    self.digits[i] += 1;
                    break;
                }
                self.digits[i] = 0;
            }
        }
        self.trim();
        Some(())
    }

    /// 10^`place` の位の数字
    fn at(&self, place: i32) -> char {
        let digit = usize::try_from(self.point - 1 - place).ok().and_then(|i| self.digits.get(i));
        char::from(b'0' + digit.copied().unwrap_or(0))
    }
}

impl NumberFormatState {
    /// `#,##0.00` などのパターンを読む。形がおかしければ、JDK と同じメッセージを返す
    fn parse(pattern: &str, symbols: (char, char), currency: &str) -> Result<Self, String> {
        let malformed = |what: &str| format!("{what} \"{pattern}\"");
        let chars: Vec<char> = pattern.chars().collect();
        let mut affixes: Vec<(String, String)> = Vec::new();
        let mut state = Self {
            positive: Default::default(),
            negative: Default::default(),
            grouping: 0,
            grouping_used: false,
            min_int: 0,
            max_int: usize::MAX,
            min_frac: 0,
            max_frac: 0,
            shift: 0,
            exponent: None,
            always_point: false,
            rounding: "HALF_EVEN".to_string(),
            symbols,
        };
        let mut i = 0;
        for part in 0..2 {
            let prefix = read_affix(&chars, &mut i, currency, &mut state.shift);
            let start = i;
            while i < chars.len() && matches!(chars[i], '#' | '0' | ',' | '.') {
                i += 1;
            }
            let number = &chars[start..i];
            if number.iter().filter(|&&c| c == '.').count() > 1 {
                return Err(malformed("Multiple decimal separators in pattern"));
            }
            if part == 0 {
                state.read_number(number).ok_or_else(|| malformed("Unexpected '0' in pattern"))?;
                if chars.get(i) == Some(&'E') {
                    i += 1;
                    let zeros = chars[i..].iter().take_while(|&&c| c == '0').count();
                    if zeros == 0 {
                        return Err(malformed("Malformed exponential pattern"));
                    }
                    state.exponent = Some(zeros);
                    i += zeros;
                }
            } else if chars.get(i) == Some(&'E') {
                i += 1 + chars[i + 1..].iter().take_while(|&&c| c == '0').count();
            }
            let suffix = read_affix(&chars, &mut i, currency, &mut state.shift);
            affixes.push((prefix, suffix));
            match chars.get(i) {
                None => break,
                Some(';') if part == 0 => i += 1,
                Some(';') => return Err(malformed("Unquoted special character ';' in pattern")),
                Some(c) => return Err(malformed(&format!("Unquoted special character '{c}' in pattern"))),
            }
        }
        state.positive = affixes[0].clone();
        state.negative = match affixes.get(1) {
            Some(negative) if *negative != affixes[0] => negative.clone(),
            _ => (format!("-{}", affixes[0].0), affixes[0].1.clone()),
        };
        Ok(state)
    }

    fn read_number(&mut self, number: &[char]) -> Option<()> {
        let point = number.iter().position(|&c| c == '.');
        let int = &number[..point.unwrap_or(number.len())];
        if let Some(comma) = int.iter().rposition(|&c| c == ',') {
            self.grouping = int.len() - comma - 1;
            self.grouping_used = self.grouping > 0;
        }
        let digits: Vec<char> = number.iter().copied().filter(|c| matches!(c, '#' | '0')).collect();
        let before_point = int.iter().filter(|c| matches!(c, '#' | '0')).count();
        let (mut left, mut zeros) = match digits.iter().position(|&c| c == '0') {
            Some(first) => (first, digits.iter().filter(|&&c| c == '0').count()),
            None => (digits.len(), 0),
        };
        if digits.iter().skip(left).take(zeros).any(|&c| c != '0') {
            return None;
        }
        if zeros == 0 && left > 0 && point.is_some() {
            // `#.##` は `0.##`、`.##` は `.0#` と同じ
            let n = before_point.max(1);
            left = n - 1;
            zeros = 1;
        }
        let total = digits.len();
        let int_total = if point.is_some() { before_point } else { total };
        self.min_int = int_total.saturating_sub(left);
        self.max_frac = if point.is_some() { total - before_point } else { 0 };
        self.min_frac = if point.is_some() { (left + zeros).saturating_sub(before_point) } else { 0 };
        self.always_point = point == Some(0) && total == 0 || point.is_some_and(|p| p + 1 == number.len());
        // 指数の書式では、`#` も含めた整数の桁数を使う
        self.max_int = left + self.min_int;
        Some(())
    }

    /// 地域ごとの `NumberFormat`
    fn of_kind(kind: &str, locale: &str) -> Option<Self> {
        let localize = |text: &str| crate::locale::number_format(text, kind == "percent", locale);
        let symbols = crate::locale::number_symbols(locale)?;
        let pattern = match kind {
            "integer" | "percent" => "#,##0",
            "number" => "#,##0.###",
            "￥" => "#,##0",
            _ => "#,##0.00",
        };
        let mut state = Self::parse(pattern, symbols, "").ok()?;
        let around = |text: String| text.split_once('1').map(|(p, s)| (p.to_string(), s.to_string()));
        state.positive = around(localize("1")?)?;
        state.negative = around(localize("-1")?)?;
        match kind {
            "integer" | "number" => {}
            "percent" => state.shift = 2,
            currency => {
                state.positive = (currency.to_string(), String::new());
                state.negative = (format!("-{currency}"), String::new());
            }
        }
        Some(state)
    }

    /// 丸めが必要なのに `UNNECESSARY` なら `None`
    fn format(&self, value: &Value) -> Option<String> {
        let mut number = match value {
            Value::Double(_) | Value::Float(_) => {
                let d = value.as_double().unwrap_or(0.0) * 10f64.powi(self.shift);
                if d.is_nan() {
                    return Some("NaN".to_string());
                }
                if d.is_infinite() {
                    return Some(self.with_affixes(d < 0.0, "∞"));
                }
                // 2進数の値をそのまま10進数にする。ちょうど真ん中かどうかを正しく判定するため
                let mut text = format!("{d:.*}", self.max_frac.min(330) + 60);
                if d.is_sign_negative() && !text.starts_with('-') {
                    text.insert(0, '-');
                }
                Digits::parse(&text)
            }
            Value::Native(n @ (NativeValue::BigDecimal { .. } | NativeValue::BigInteger { .. })) => {
                let text = match n {
                    NativeValue::BigDecimal { digits, scale, negative } => {
                        crate::value::format_big_decimal(digits, *scale, *negative)
                    }
                    _ => n.to_java_string(),
                };
                let mut number = Digits::parse(&text);
                number.point += if number.digits.is_empty() { 0 } else { self.shift };
                number
            }
            other => {
                let mut number = Digits::parse(&other.as_long().unwrap_or(0).to_string());
                number.point += if number.digits.is_empty() { 0 } else { self.shift };
                number
            }
        };
        if let Some(width) = self.exponent {
            return self.format_exponent(number, width, matches!(value, Value::Double(_) | Value::Float(_)));
        }
        number.round(number.point + self.max_frac as i32, &self.rounding)?;
        let mut out = String::new();
        let int_len = usize::try_from(number.point).unwrap_or(0).max(self.min_int);
        for place in (0..int_len as i32).rev() {
            out.push(number.at(place));
            if self.grouping_used && self.grouping > 0 && place > 0 && place as usize % self.grouping == 0 {
                out.push(self.symbols.0);
            }
        }
        let frac_len = (number.digits.len() as i32 - number.point).max(self.min_frac as i32);
        if out.is_empty() && frac_len <= 0 {
            out.push('0');
        }
        if frac_len > 0 || self.always_point {
            out.push(self.symbols.1);
        }
        out.extend((1..=frac_len).map(|k| number.at(-k)));
        Some(self.with_affixes(number.negative, &out))
    }

    fn format_exponent(&self, mut number: Digits, width: usize, is_double: bool) -> Option<String> {
        let (repeat, mut min_int) = (self.max_int as i32, self.min_int as i32);
        // JDK は、`double` の整数を有効桁に丸めるとき、ちょうど真ん中なら切り上げる
        let is_whole = is_double && number.digits.len() as i32 <= number.point;
        let mode = if is_whole && self.rounding == "HALF_EVEN" { "HALF_UP" } else { &self.rounding };
        number.round((self.max_int + self.max_frac) as i32, mode)?;
        let mut exponent = number.point;
        if repeat > 1 && repeat > min_int {
            exponent = if exponent >= 1 { (exponent - 1) / repeat } else { (exponent - repeat) / repeat } * repeat;
            min_int = 1;
        } else {
            exponent -= min_int;
        }
        let is_zero = number.digits.is_empty();
        let int_digits = if is_zero { min_int } else { number.point - exponent };
        let total = ((self.min_int + self.min_frac) as i32).max(int_digits).max(number.digits.len() as i32);
        if is_zero {
            exponent = 0;
        }
        let mut out = String::new();
        for i in 0..total {
            if i == int_digits {
                out.push(self.symbols.1);
            }
            out.push(char::from(b'0' + number.digits.get(i as usize).copied().unwrap_or(0)));
        }
        if self.always_point && total == int_digits {
            out.push(self.symbols.1);
        }
        let sign = if exponent < 0 { "-" } else { "" };
        out.push_str(&format!("E{sign}{:0width$}", exponent.abs()));
        Some(self.with_affixes(number.negative, &out))
    }

    fn with_affixes(&self, is_negative: bool, digits: &str) -> String {
        let (prefix, suffix) = if is_negative { &self.negative } else { &self.positive };
        format!("{prefix}{digits}{suffix}")
    }
}

/// 数字の前後に付ける文字を読む。`'` で囲んだ文字は、そのまま使う
fn read_affix(chars: &[char], i: &mut usize, currency: &str, shift: &mut i32) -> String {
    let mut out = String::new();
    let mut quoted = false;
    while let Some(&c) = chars.get(*i) {
        match c {
            '\'' if chars.get(*i + 1) == Some(&'\'') => {
                out.push('\'');
                *i += 1;
            }
            '\'' => quoted = !quoted,
            _ if quoted => out.push(c),
            '#' | '0' | ',' | '.' | ';' => break,
            '%' | '‰' => {
                *shift = if c == '%' { 2 } else { 3 };
                out.push(c);
            }
            '\u{a4}' => out.push_str(currency),
            _ => out.push(c),
        }
        *i += 1;
    }
    out
}

fn new_format(state: NumberFormatState) -> Value {
    Value::Native(NativeValue::NumberFormat(Rc::new(RefCell::new(state))))
}

pub(crate) fn dispatch(vm: &mut Vm, name: &str, args: &[Value], line: u32) -> Option<Result<Value, VmOutcome>> {
    let method = name.strip_prefix("DecimalFormat::").or_else(|| name.strip_prefix("NumberFormat::"))?;
    if matches!(args.first(), Some(Value::Null)) && !method.starts_with("get") {
        let (class, _) = name.split_once("::")?;
        let shown = format!("null に対して {method}() を呼び出しました（NullPointerException）");
        let jdk = match method {
            "new" => None,
            _ => Some(format!("Cannot invoke \"java.text.{class}.{method}()\"")),
        };
        return Some(Err(vm.raise_and_stop("NullPointerException", jdk, shown, line)));
    }
    let kind = match method {
        "new" => {
            let pattern = args.first().map_or_else(|| "#,##0.###".to_string(), |v| vm.format_value(v));
            let symbols = crate::locale::number_symbols(&vm.locale).unwrap_or((',', '.'));
            let currency = crate::locale::currency(&vm.locale).unwrap_or("\u{a4}");
            return Some(match NumberFormatState::parse(&pattern, symbols, currency) {
                Ok(state) => Ok(new_format(state)),
                Err(message) => Err(vm.raise_and_stop("IllegalArgumentException", Some(message), format!("DecimalFormat のパターン \"{pattern}\" の形が正しくありません（IllegalArgumentException）"), line)),
            });
        }
        "getNumberInstance" | "getInstance" => Some("number"),
        "getIntegerInstance" => Some("integer"),
        "getPercentInstance" => Some("percent"),
        "getCurrencyInstance" => Some("currency"),
        _ => None,
    };
    if let Some(kind) = kind {
        let locale = args.first().map_or_else(|| vm.locale.clone(), |v| vm.format_value(v));
        let kind = if kind == "currency" { crate::locale::currency(&locale) } else { Some(kind) };
        return Some(match kind.and_then(|kind| NumberFormatState::of_kind(kind, &locale)) {
            Some(state) => Ok(new_format(state)),
            None => {
                let message = format!("Demitasse の NumberFormat.{method} は、この地域（{locale}）に対応していません");
                Err(vm.raise_and_stop("UnsupportedOperationException", None, message, line))
            }
        });
    }
    let Some(Value::Native(NativeValue::NumberFormat(format))) = args.first() else { return None };
    if method == "format" {
        let value = args.get(1).cloned().unwrap_or(Value::Null);
        let is_number = matches!(value, Value::Int(_) | Value::Long(_) | Value::Float(_) | Value::Double(_) | Value::Char(_))
            || matches!(value, Value::Native(NativeValue::BigDecimal { .. } | NativeValue::BigInteger { .. }));
        if !is_number {
            let shown = "数ではない値は書式にできません（IllegalArgumentException）".to_string();
            let jdk = Some("Cannot format given Object as a Number".to_string());
            return Some(Err(vm.raise_and_stop("IllegalArgumentException", jdk, shown, line)));
        }
        let value = if let Value::Char(c) = value { Value::Int(i32::from(c)) } else { value };
        let text = format.borrow().format(&value);
        return Some(match text {
            Some(text) => Ok(Value::str(text)),
            None => {
                let shown = "RoundingMode.UNNECESSARY なのに、丸めが必要です（ArithmeticException）".to_string();
                let jdk = Some("Rounding needed with the rounding mode being set to RoundingMode.UNNECESSARY".to_string());
                Err(vm.raise_and_stop("ArithmeticException", jdk, shown, line))
            }
        });
    }
    let mut state = format.borrow_mut();
    let count = args.get(1).and_then(Value::as_int).unwrap_or(0).max(0) as usize;
    let text = |v: Option<&Value>| v.map(Value::to_java_string).unwrap_or_default();
    match method {
        "setMaximumFractionDigits" => {
            state.max_frac = count;
            state.min_frac = state.min_frac.min(count);
        }
        "setMinimumFractionDigits" => {
            state.min_frac = count;
            state.max_frac = state.max_frac.max(count);
        }
        "setMinimumIntegerDigits" => {
            state.min_int = count;
            state.max_int = state.max_int.max(count);
        }
        "setGroupingUsed" => state.grouping_used = args.get(1).and_then(Value::as_bool).unwrap_or(false),
        "setGroupingSize" => state.grouping = count,
        "setDecimalSeparatorAlwaysShown" => state.always_point = args.get(1).and_then(Value::as_bool).unwrap_or(false),
        "setPositivePrefix" => state.positive.0 = text(args.get(1)),
        "setPositiveSuffix" => state.positive.1 = text(args.get(1)),
        "setNegativePrefix" => state.negative.0 = text(args.get(1)),
        "setNegativeSuffix" => state.negative.1 = text(args.get(1)),
        "setRoundingMode" => match args.get(1) {
            Some(Value::Native(NativeValue::RoundingMode(mode))) => state.rounding = mode.clone(),
            _ => {
                drop(state);
                let shown = "RoundingMode に null は指定できません（NullPointerException）".to_string();
                return Some(Err(vm.raise_and_stop("NullPointerException", None, shown, line)));
            }
        },
        "getMaximumFractionDigits" => return Some(Ok(Value::Int(state.max_frac as i32))),
        "getMinimumFractionDigits" => return Some(Ok(Value::Int(state.min_frac as i32))),
        "getMinimumIntegerDigits" => return Some(Ok(Value::Int(state.min_int as i32))),
        "isGroupingUsed" => return Some(Ok(Value::Bool(state.grouping_used))),
        "getRoundingMode" => return Some(Ok(Value::Native(NativeValue::RoundingMode(state.rounding.clone())))),
        _ => return None,
    }
    Some(Ok(Value::Null))
}
