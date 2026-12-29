//! `String.format` の書式の検査と、文字列から小数への変換。
//!
//! JDK は、書式の全体を調べ終わってから、値を文字列にし始める。
//! そのため、誤りがあれば、その前の部分も表示しない。

/// 例外の種類と、JDK のメッセージ
type FormatError = (&'static str, String);

const FLAGS: &str = "-#+ 0,(";

struct Spec {
    /// `FLAGS` の順に並べた記号
    flags: String,
    index: String,
    width: Option<i32>,
    precision: Option<i32>,
    is_time: bool,
    conversion: char,
}

fn unknown(conversion: &str) -> FormatError {
    ("UnknownFormatConversionException", format!("Conversion = '{conversion}'"))
}

/// 大きすぎる数は、JDK と同じ `Integer.MIN_VALUE` にする
fn number(chars: &[char]) -> i32 {
    chars.iter().collect::<String>().parse().unwrap_or(i32::MIN)
}

fn count_digits(chars: &[char]) -> usize {
    chars.iter().take_while(|c| c.is_ascii_digit()).count()
}

/// 書式の誤りのうち、値を見なくても分かるもの
pub(crate) fn check_format(format: &str) -> Result<(), FormatError> {
    let chars: Vec<char> = format.chars().collect();
    let mut i = 0;
    while let Some(found) = chars[i..].iter().position(|&c| c == '%') {
        let (spec, len) = parse(&chars[i + found + 1..])?;
        spec.check()?;
        i += found + 1 + len;
    }
    Ok(())
}

/// `%` の後ろを読む
fn parse(chars: &[char]) -> Result<(Spec, usize), FormatError> {
    let Some(&first) = chars.first() else { return Err(unknown("%")) };
    let incomplete = || unknown(&first.to_string());
    let mut i = 0;
    let mut index = String::new();
    let digits = count_digits(chars);
    if digits > 0 && chars.get(digits) == Some(&'$') {
        let n = number(&chars[..digits]);
        if n <= 0 {
            let shown = if n == 0 { "Illegal format argument index = 0" } else { "Illegal format argument index = -2147483648" };
            return Err(("IllegalFormatArgumentIndexException", shown.to_string()));
        }
        index = format!("{n}$");
        i = digits + 1;
    } else if first == '<' {
        index = "<".to_string();
        i = 1;
    }
    let mut flags = String::new();
    let mut duplicate = None;
    while let Some(&c) = chars.get(i).filter(|&&c| FLAGS.contains(c)) {
        if flags.contains(c) {
            duplicate = duplicate.or(Some(c));
        }
        flags.push(c);
        i += 1;
    }
    let flags = FLAGS.chars().filter(|&c| flags.contains(c)).collect();
    let mut width = None;
    let digits = count_digits(&chars[i..]);
    if digits > 0 {
        let n = number(&chars[i..i + digits]);
        if n < 0 {
            return Err(("IllegalFormatWidthException", n.to_string()));
        }
        width = Some(n);
        i += digits;
    }
    let mut precision = None;
    if chars.get(i) == Some(&'.') {
        let digits = count_digits(&chars[i + 1..]);
        if digits == 0 {
            return Err(incomplete());
        }
        let n = number(&chars[i + 1..=i + digits]);
        if n < 0 {
            return Err(("IllegalFormatPrecisionException", n.to_string()));
        }
        precision = Some(n);
        i += digits + 1;
    }
    let mut conversion = *chars.get(i).ok_or_else(incomplete)?;
    if let Some(c) = duplicate {
        return Err(("DuplicateFormatFlagsException", format!("Flags = '{c}'")));
    }
    let is_time = matches!(conversion, 't' | 'T');
    if is_time {
        i += 1;
        let prefix = conversion;
        conversion = *chars.get(i).ok_or_else(|| unknown(&prefix.to_string()))?;
        if !"YyCmdejAaBbhFDHkIlMSLNpRTrQscZz".contains(conversion) {
            let shown = if conversion.is_ascii_alphabetic() { format!("t{conversion}") } else { "t".to_string() };
            return Err(unknown(&shown));
        }
    } else if !"bBhHsScCdoxXeEfgGaA%n".contains(conversion) {
        return Err(unknown(&conversion.to_string()));
    }
    Ok((Spec { flags, index, width, precision, is_time, conversion }, i + 1))
}

impl Spec {
    fn has(&self, flag: char) -> bool {
        self.flags.contains(flag)
    }

    fn reject_precision(&self) -> Result<(), FormatError> {
        self.precision.map_or(Ok(()), |p| Err(("IllegalFormatPrecisionException", p.to_string())))
    }

    fn reject_flags(&self, bad: &str) -> Result<(), FormatError> {
        let found: String = self.flags.chars().filter(|&c| bad.contains(c)).collect();
        if found.is_empty() { Ok(()) } else { Err(mismatch(self.shown_conversion(), &found)) }
    }

    /// `%S` などの大文字は、JDK の中では、小文字と「大文字にする」記号 `^` に分けてある
    fn shown_conversion(&self) -> char {
        if self.is_time { self.conversion } else { self.conversion.to_ascii_lowercase() }
    }

    fn illegal_flags(&self) -> FormatError {
        if self.conversion.is_ascii_uppercase() {
            let (left, rest) = self.flags.split_at(usize::from(self.has('-')));
            return ("IllegalFormatFlagsException", format!("Flags = '{left}^{rest}'"));
        }
        ("IllegalFormatFlagsException", format!("Flags = '{}'", self.flags))
    }

    /// `-` や `0` を使うには、幅も必要
    fn require_width(&self, flags: &str) -> Result<(), FormatError> {
        if self.width.is_some() || !flags.chars().any(|c| self.has(c)) {
            return Ok(());
        }
        let precision = self.precision.map(|p| format!(".{p}")).unwrap_or_default();
        let time = if self.is_time { "t" } else { "" };
        let shown = format!("%{}{}{precision}{time}{}", self.flags, self.index, self.conversion);
        Err(("MissingFormatWidthException", shown))
    }

    fn check(&self) -> Result<(), FormatError> {
        match self.conversion {
            _ if self.is_time => {
                self.reject_precision()?;
                self.reject_flags("#+ 0,(")?;
                self.require_width("-")
            }
            'b' | 'B' | 's' | 'S' | 'h' | 'H' => {
                if !matches!(self.conversion, 's' | 'S') {
                    self.reject_flags("#")?;
                }
                self.require_width("-")?;
                self.reject_flags("+ 0,(")
            }
            'c' | 'C' => {
                self.reject_precision()?;
                self.reject_flags("#+ 0,(")?;
                self.require_width("-")
            }
            '%' | 'n' => {
                self.reject_precision()?;
                if self.conversion == 'n' {
                    if let Some(width) = self.width {
                        return Err(("IllegalFormatWidthException", width.to_string()));
                    }
                    return if self.flags.is_empty() { Ok(()) } else { Err(self.illegal_flags()) };
                }
                if self.flags.chars().any(|c| c != '-') {
                    return Err(self.illegal_flags());
                }
                self.require_width("-")
            }
            conversion => {
                self.require_width("-0")?;
                if (self.has('+') && self.has(' ')) || (self.has('-') && self.has('0')) {
                    return Err(self.illegal_flags());
                }
                match conversion {
                    'd' => self.reject_precision().and_then(|()| self.reject_flags("#")),
                    'o' | 'x' | 'X' => self.reject_precision().and_then(|()| self.reject_flags(",")),
                    'e' | 'E' => self.reject_flags(","),
                    'g' | 'G' => self.reject_flags("#"),
                    'a' | 'A' => self.reject_flags("(,"),
                    _ => Ok(()),
                }
            }
        }
    }
}

/// `%,s` のように、一緒に使えない記号
pub(crate) fn mismatch(conversion: char, flags: &str) -> FormatError {
    ("FormatFlagsConversionMismatchException", format!("Conversion = {conversion}, Flags = {flags}"))
}

/// `Double.parseDouble` と同じ書き方の小数。`1.5f`・`2d`・`0x1.8p1` も読める
pub(crate) fn parse_double(text: &str) -> Option<f64> {
    let text = text.trim_matches(|c| c <= ' ');
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    let sign = if text.starts_with('-') { -1.0 } else { 1.0 };
    let value = match unsigned {
        "NaN" => return Some(f64::NAN),
        "Infinity" => f64::INFINITY,
        _ => {
            let digits = unsigned.strip_suffix(['f', 'F', 'd', 'D']).unwrap_or(unsigned);
            match digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
                Some(hex) => parse_hex(hex)?,
                // `inf` や `nan` は、Java では読めない
                None if digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') => digits.parse().ok()?,
                None => return None,
            }
        }
    };
    Some(sign * value)
}

fn parse_hex(text: &str) -> Option<f64> {
    let (digits, exponent) = text.split_once(['p', 'P'])?;
    let mut exponent: i64 = exponent.parse().ok()?;
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let mut mantissa: u64 = 0;
    let mut has_rest = false;
    for (n, c) in whole.chars().chain(fraction.chars()).enumerate() {
        let digit = u64::from(c.to_digit(16)?);
        // 入りきらない桁は、四捨五入に使う印だけを残す
        if mantissa >> 59 == 0 {
            mantissa = mantissa * 16 + digit;
            exponent -= if n >= whole.len() { 4 } else { 0 };
        } else {
            has_rest |= digit != 0;
            exponent += if n < whole.len() { 4 } else { 0 };
        }
    }
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    let scale = |value: f64, exponent: i64| value * 2f64.powi(exponent.clamp(-2000, 2000) as i32);
    let value = (mantissa | u64::from(has_rest)) as f64;
    // 一度に掛けると、途中で 0 や無限大になることがある
    let half = exponent.clamp(-4000, 4000) / 2;
    Some(scale(scale(value, half), exponent.clamp(-4000, 4000) - half))
}

/// `1.2.3` のように、数字のあとに2つ目の小数点があるか。`1.2e3.4` や `1x.2.3` は、その前の文字で止まる
fn has_two_points(text: &str) -> bool {
    let text = text.strip_prefix(['+', '-']).unwrap_or(text);
    let hex = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"));
    let radix = if hex.is_some() { 16 } else { 10 };
    hex.unwrap_or(text).chars().take_while(|&c| c == '.' || c.is_digit(radix)).filter(|&c| c == '.').count() > 1
}

/// `parse_double` で読めなかったときの、JDK のメッセージ
pub(crate) fn double_error(text: &str) -> String {
    match text.trim_matches(|c| c <= ' ') {
        "" => "empty String".to_string(),
        shown if has_two_points(shown) => "multiple points".to_string(),
        shown => format!("For input string: \"{shown}\""),
    }
}
