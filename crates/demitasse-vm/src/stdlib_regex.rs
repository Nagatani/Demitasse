use crate::value::{MatcherState, NativeValue, Value};
use crate::vm::{Vm, VmOutcome};
use std::cell::RefCell;
use std::rc::Rc;

pub const FLAG_CASE_INSENSITIVE: i32 = 2;
pub const FLAG_MULTILINE: i32 = 8;
pub const FLAG_DOTALL: i32 = 32;
/// 空白と `#` からのコメントを読み飛ばす
const FLAG_COMMENTS: i32 = 4;
/// すべての文字を、そのままの文字として扱う
const FLAG_LITERAL: i32 = 16;
/// `CASE_INSENSITIVE` を、ASCII 以外の文字にも効かせる
const FLAG_UNICODE_CASE: i32 = 64;
/// `\\w` や `\\d` などを、ASCII 以外の文字にも一致させる
const FLAG_UNICODE_CLASS: i32 = 256;

/// 正しくない正規表現なら `PatternSyntaxException` を起こす（`raise_exception_jdk` の結果を返す）
pub(crate) fn check_pattern(vm: &mut Vm, pattern: &str, flags: i32, line: u32) -> Option<Option<VmOutcome>> {
    // `","` のような、記号のない区切り文字は調べない
    if !pattern.contains(|c: char| c.is_ascii_punctuation() && c != ',') {
        return None;
    }
    let error = parse_regex(pattern, flags).err()?;
    let jdk = error.jdk_message(pattern);
    Some(vm.raise_exception_jdk("PatternSyntaxException", Some(jdk), error.message, line))
}

pub(crate) fn dispatch_regex(
    vm: &mut Vm,
    name: &str,
    args: &[Value],
    line: u32,
) -> Option<Result<Value, VmOutcome>> {
    // 正しくない（または対応していない）正規表現は、一致しない扱いにせず例外にする
    let regex_arg = match name {
        "Pattern::compile" | "Pattern::matches" => args.first(),
        "String::matches" | "String::replaceAll" | "String::replaceFirst" | "String::splitLimit" => args.get(1),
        _ => None,
    };
    if let Some(Value::Str(pat)) = regex_arg {
        let flags = args.get(1).filter(|_| name == "Pattern::compile").and_then(|v| v.as_int()).unwrap_or(0);
        if let Some(raised) = check_pattern(vm, pat, flags, line) {
            return Some(raised.map_or(Ok(Value::Null), Err));
        }
    }
    match name {
        "PatternSyntaxException::getDescription" | "PatternSyntaxException::getIndex" | "PatternSyntaxException::getPattern" => {
            let Some(Value::Exception { message, .. }) = args.first() else { return None };
            let message = message.clone().unwrap_or_default();
            let (first, rest) = message.split_once('\n').unwrap_or((&message, ""));
            let (reason, index) = first.rsplit_once(" near index ").unwrap_or((first, "-1"));
            let index: i32 = index.parse().unwrap_or(-1);
            Some(Ok(match name {
                "PatternSyntaxException::getDescription" => Value::str(reason.to_string()),
                "PatternSyntaxException::getIndex" => Value::Int(index),
                _ => {
                    let mark = format!("\n{}^", " ".repeat(index.max(0) as usize));
                    Value::str(rest.strip_suffix(&mark).unwrap_or(rest).to_string())
                }
            }))
        }
        // ===== Pattern =====
        "Pattern::compile" => {
            let pat = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let flags = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            Some(Ok(Value::Native(NativeValue::Pattern { pattern: pat, flags })))
        }
        "Pattern::matches" => {
            let pat = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let input = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            let matched = regex_full_match(&pat, 0, &input).is_some();
            Some(Ok(Value::Bool(matched)))
        }
        "Pattern::quote" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(Value::str(format!("\\Q{}\\E", s.replace("\\E", "\\E\\\\E\\Q")))))
        }
        "Pattern::pattern" => {
            if let Some(Value::Native(NativeValue::Pattern { pattern, .. })) = args.first() {
                return Some(Ok(Value::str(pattern.clone())));
            }
            Some(Ok(Value::str(String::new())))
        }
        "Pattern::flags" => {
            if let Some(Value::Native(NativeValue::Pattern { flags, .. })) = args.first() {
                return Some(Ok(Value::Int(*flags)));
            }
            Some(Ok(Value::Int(0)))
        }
        "Pattern::matcher" => {
            if let Some(Value::Native(NativeValue::Pattern { pattern, flags })) = args.first() {
                let input = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
                let st = MatcherState {
                    pattern: pattern.clone(),
                    flags: *flags,
                    input,
                    search_pos: 0,
                    last_groups: None,
                };
                return Some(Ok(Value::Native(NativeValue::Matcher(Rc::new(RefCell::new(st))))));
            }
            Some(Ok(Value::Null))
        }
        "Pattern::split" => {
            if let Some(Value::Native(NativeValue::Pattern { pattern, flags })) = args.first() {
                let input = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
                let parts = regex_split(pattern, *flags, &input);
                return Some(Ok(Value::new_array(parts.into_iter().map(Value::str).collect())));
            }
            Some(Ok(Value::new_array(Vec::new())))
        }

        "Pattern::splitAsStream" => {
            let Some(Value::Native(NativeValue::Pattern { pattern, flags })) = args.first() else { return None };
            let input = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(Value::Stream(regex_split(pattern, *flags, &input).into_iter().map(Value::str).collect())))
        }

        // ===== Matcher =====
        "Matcher::results" => {
            let Some(Value::Native(NativeValue::Matcher(rc))) = args.first() else { return None };
            let found = match_results(&rc.borrow(), usize::MAX);
            Some(Ok(Value::Stream(found.into_iter().map(|st| matcher_value(&st)).collect())))
        }
        "Matcher::replaceAll" | "Matcher::replaceFirst" if matches!(args.get(1), Some(Value::Closure(_))) => {
            let (Some(Value::Native(NativeValue::Matcher(rc))), Some(Value::Closure(func))) = (args.first(), args.get(1)) else {
                return None;
            };
            let limit = if name == "Matcher::replaceFirst" { 1 } else { usize::MAX };
            let found = match_results(&rc.borrow(), limit);
            let (pattern, chars) = (rc.borrow().pattern.clone(), rc.borrow().input.chars().collect::<Vec<char>>());
            let (mut out, mut pos) = (String::new(), 0);
            for st in found {
                let groups = st.last_groups.clone().unwrap_or_default();
                let Some(&Some((start, end))) = groups.first() else { continue };
                let replacement = try_vm!(vm.call_closure_sync(func, vec![matcher_value(&st)], line));
                out.extend(&chars[pos..start]);
                let text = vm.format_value(&replacement);
                match expand_replacement(&pattern, &text, &chars, &groups) {
                    Ok(text) => out.push_str(&text),
                    failed => return Some(replaced(vm, failed, line)),
                }
                pos = end;
            }
            out.extend(&chars[pos..]);
            Some(Ok(Value::str(out)))
        }
        "Matcher::matches" => {
            if let Some(Value::Native(NativeValue::Matcher(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if let Some(groups) = regex_full_match(&st.pattern, st.flags, &st.input) {
                    st.last_groups = Some(groups);
                    return Some(Ok(Value::Bool(true)));
                }
                st.last_groups = None;
                return Some(Ok(Value::Bool(false)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Matcher::lookingAt" => {
            if let Some(Value::Native(NativeValue::Matcher(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if let Some(groups) = regex_match_at(&st.pattern, st.flags, &st.input, 0) {
                    st.last_groups = Some(groups);
                    return Some(Ok(Value::Bool(true)));
                }
                st.last_groups = None;
                return Some(Ok(Value::Bool(false)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Matcher::find" => {
            if let Some(Value::Native(NativeValue::Matcher(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                let start_from = if let Some(s) = args.get(1).and_then(|v| v.as_int()) {
                    s.max(0) as usize
                } else {
                    st.search_pos
                };
                // `find(位置)` は、初めからやり直すのと同じ
                let last_end = match (&st.last_groups, args.len()) {
                    (Some(groups), 1) => groups[0].map_or(start_from, |(_, end)| end),
                    _ => start_from,
                };
                if let Some(groups) = regex_find_after(&st.pattern, st.flags, &st.input, start_from, last_end) {
                    let (start, end) = groups[0].unwrap_or((start_from, start_from));
                    st.search_pos = if end == start { end + 1 } else { end };
                    st.last_groups = Some(groups);
                    return Some(Ok(Value::Bool(true)));
                }
                st.last_groups = None;
                return Some(Ok(Value::Bool(false)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Matcher::group" => {
            if let Some(Value::Native(NativeValue::Matcher(rc))) = args.first() {
                let idx = match args.get(1) {
                    Some(Value::Str(group_name)) => {
                        let found = group_index(&rc.borrow().pattern, group_name);
                        let Some(idx) = found else {
                            return Some(match vm.raise_exception(
                                "IllegalArgumentException",
                                format!("No group with name <{}>", group_name),
                                line,
                            ) {
                                Some(o) => Err(o),
                                None => Ok(Value::Null),
                            });
                        };
                        idx
                    }
                    other => other.and_then(|v| v.as_int()).unwrap_or(0) as usize,
                };
                let st = rc.borrow();
                if let Some(ref groups) = st.last_groups {
                    if let Some(Some((s, e))) = groups.get(idx) {
                        let chars: Vec<char> = st.input.chars().collect();
                        let sub: String = chars[*s..*e].iter().collect();
                        return Some(Ok(Value::str(sub)));
                    }
                    return Some(Ok(Value::Null));
                }
                if let Some(o) = vm.raise_exception_jdk(
                    "IllegalStateException",
                    Some("No match found".to_string()),
                    "マッチが成立していない状態で group() が呼ばれました".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
            }
            Some(Ok(Value::Null))
        }
        "Matcher::groupCount" => {
            if let Some(Value::Native(NativeValue::Matcher(rc))) = args.first() {
                let st = rc.borrow();
                let cnt = st
                    .last_groups
                    .as_ref()
                    .map(|g| g.len().saturating_sub(1) as i32)
                    .unwrap_or_else(|| {
                        parse_regex(&st.pattern, st.flags).map_or(0, |(_, g)| g as i32)
                    });
                return Some(Ok(Value::Int(cnt)));
            }
            Some(Ok(Value::Int(0)))
        }
        "Matcher::start" => {
            if let Some(Value::Native(NativeValue::Matcher(rc))) = args.first() {
                let idx = args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as usize;
                let st = rc.borrow();
                if let Some(ref groups) = st.last_groups {
                    let pos = groups.get(idx).and_then(|g| g.map(|(s, _)| s as i32)).unwrap_or(-1);
                    return Some(Ok(Value::Int(pos)));
                }
            }
            Some(Ok(Value::Int(-1)))
        }
        "Matcher::end" => {
            if let Some(Value::Native(NativeValue::Matcher(rc))) = args.first() {
                let idx = args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as usize;
                let st = rc.borrow();
                if let Some(ref groups) = st.last_groups {
                    let pos = groups.get(idx).and_then(|g| g.map(|(_, e)| e as i32)).unwrap_or(-1);
                    return Some(Ok(Value::Int(pos)));
                }
            }
            Some(Ok(Value::Int(-1)))
        }
        "Matcher::replaceAll" => {
            if let Some(Value::Native(NativeValue::Matcher(rc))) = args.first() {
                let repl = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
                let st = rc.borrow();
                let result = regex_replace_all(&st.pattern, st.flags, &st.input, &repl);
                drop(st);
                return Some(replaced(vm, result, line));
            }
            Some(Ok(Value::str(String::new())))
        }
        "Matcher::replaceFirst" => {
            if let Some(Value::Native(NativeValue::Matcher(rc))) = args.first() {
                let repl = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
                let st = rc.borrow();
                let result = regex_replace_first(&st.pattern, st.flags, &st.input, &repl);
                drop(st);
                return Some(replaced(vm, result, line));
            }
            Some(Ok(Value::str(String::new())))
        }
        "Matcher::reset" => {
            if let Some(Value::Native(NativeValue::Matcher(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if let Some(new_in) = args.get(1) {
                    st.input = vm.format_value(new_in);
                }
                st.search_pos = 0;
                st.last_groups = None;
                return Some(Ok(args[0].clone()));
            }
            Some(Ok(Value::Null))
        }

        // ===== String regex methods =====
        "String::splitLimit" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let pat = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            let limit = args.get(2).and_then(|v| v.as_int()).unwrap_or(0);
            let parts: Vec<Value> = regex_split_limit(&pat, 0, &s, limit)
                .into_iter()
                .map(Value::str)
                .collect();
            Some(Ok(Value::new_array(parts)))
        }
        "String::matches" => {
            let input = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let pat = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(Value::Bool(regex_full_match(&pat, 0, &input).is_some())))
        }
        "String::replaceAll" => {
            let input = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let pat = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            let repl = args.get(2).map(|v| vm.format_value(v)).unwrap_or_default();
            let result = regex_replace_all(&pat, 0, &input, &repl);
            if result.as_ref() == Ok(&input) {
                return args.first().cloned().map(Ok);
            }
            Some(replaced(vm, result, line))
        }
        "String::replaceFirst" => {
            let input = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let pat = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            let repl = args.get(2).map(|v| vm.format_value(v)).unwrap_or_default();
            let result = regex_replace_first(&pat, 0, &input, &repl);
            if result.as_ref() == Ok(&input) {
                return args.first().cloned().map(Ok);
            }
            Some(replaced(vm, result, line))
        }

        _ => None,
    }
}

// ===== Compact Pure-Rust Regex Engine =====

#[derive(Debug, Clone)]
enum Node {
    Alt(Vec<Node>),
    Seq(Vec<Node>),
    Lit(char),
    Dot,
    AnchorStart,
    AnchorEnd,
    /// `\\A`
    InputStart,
    /// `\\z`
    InputEnd,
    /// `\\G`（直前に一致した場所の終わり）
    LastMatch,
    WordBoundary(bool),
    Class { negated: bool, items: Vec<ClassItem> },
    Group { index: Option<usize>, inner: Box<Node> },
    Repeat { inner: Box<Node>, min: usize, max: Option<usize>, lazy: bool },
    /// `(?i)` などで有効にしたフラグのもとで評価する
    WithFlags { flags: i32, inner: Box<Node> },
    /// 先読み・後読み
    Look { behind: bool, negated: bool, inner: Box<Node> },
    /// 一度決めた一致を変えない `(?>…)` と `X*+`
    Atomic(Box<Node>),
    /// 後方参照（`\1`、`\k<name>`）
    BackRef(usize),
}

#[derive(Debug, Clone)]
enum ClassItem {
    Single(char),
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
    /// `\\h`（空白とタブ）
    Blank(bool),
    /// `\\p{Alpha}` など
    Property(Property, bool),
    /// `[a-c[x-z]]` の内側
    Set { negated: bool, items: Vec<ClassItem> },
    /// `[a-z&&[^b]]` の、すべてに当てはまるもの
    All(Vec<Vec<ClassItem>>),
}

/// `\\p{…}` で調べる、文字の種類
#[derive(Debug, Clone, Copy)]
enum Property {
    Ascii(fn(&u8) -> bool),
    Letter,
    Upper,
    Lower,
    Number,
    DecimalDigit,
    Punctuation,
    Space,
    Ranges(&'static [(u32, u32)]),
}

const HAN: &[(u32, u32)] = &[
    (0x2E80, 0x2FD5), (0x3005, 0x3005), (0x3007, 0x3007), (0x3021, 0x3029), (0x3038, 0x303B),
    (0x3400, 0x4DBF), (0x4E00, 0x9FFF), (0xF900, 0xFAFF), (0x20000, 0x3FFFF),
];
const HIRAGANA: &[(u32, u32)] = &[(0x3041, 0x3096), (0x309D, 0x309F)];
const KATAKANA: &[(u32, u32)] = &[(0x30A1, 0x30FA), (0x30FD, 0x30FF), (0x31F0, 0x31FF), (0x32D0, 0x3357), (0xFF66, 0xFF6F), (0xFF71, 0xFF9D)];
/// `P`（句読点・かっこ・線など）。英語と日本語でよく使う範囲
const PUNCTUATION: &[(u32, u32)] = &[
    (0x21, 0x23), (0x25, 0x2A), (0x2C, 0x2F), (0x3A, 0x3B), (0x3F, 0x40), (0x5B, 0x5D), (0x5F, 0x5F), (0x7B, 0x7B),
    (0x7D, 0x7D), (0xA1, 0xA1), (0xA7, 0xA7), (0xAB, 0xAB), (0xB6, 0xB7), (0xBB, 0xBB), (0xBF, 0xBF),
    (0x2010, 0x2027), (0x2030, 0x2043), (0x2045, 0x2051), (0x2053, 0x205E), (0x3001, 0x3003), (0x3008, 0x3011),
    (0x3014, 0x301F), (0x3030, 0x3030), (0x303D, 0x303D), (0x30A0, 0x30A0), (0x30FB, 0x30FB), (0xFF01, 0xFF03),
    (0xFF05, 0xFF0A), (0xFF0C, 0xFF0F), (0xFF1A, 0xFF1B), (0xFF1F, 0xFF20), (0xFF3B, 0xFF3D), (0xFF3F, 0xFF3F),
    (0xFF5B, 0xFF5B), (0xFF5D, 0xFF5D), (0xFF5F, 0xFF65),
];

impl Property {
    fn of(name: &str) -> Option<Self> {
        let script = name.strip_prefix("script=").or_else(|| name.strip_prefix("sc=")).or_else(|| name.strip_prefix("Is"));
        if let Some(found) = script.and_then(|script| match script {
            "Hiragana" => Some(HIRAGANA),
            "Katakana" => Some(KATAKANA),
            "Han" => Some(HAN),
            _ => None,
        }) {
            return Some(Self::Ranges(found));
        }
        Some(match name {
            "Lower" => Self::Ascii(u8::is_ascii_lowercase),
            "Upper" => Self::Ascii(u8::is_ascii_uppercase),
            "ASCII" => Self::Ascii(|_| true),
            "Alpha" => Self::Ascii(u8::is_ascii_alphabetic),
            "Digit" => Self::Ascii(u8::is_ascii_digit),
            "Alnum" => Self::Ascii(u8::is_ascii_alphanumeric),
            "Punct" => Self::Ascii(u8::is_ascii_punctuation),
            "Graph" => Self::Ascii(u8::is_ascii_graphic),
            "Print" => Self::Ascii(|b| (0x20..0x7F).contains(b)),
            "Blank" => Self::Ascii(|b| matches!(b, b' ' | b'\t')),
            "Cntrl" => Self::Ascii(u8::is_ascii_control),
            "XDigit" => Self::Ascii(u8::is_ascii_hexdigit),
            "Space" => Self::Ascii(|b| matches!(b, b' ' | 9..=13)),
            "L" | "IsL" | "IsAlphabetic" | "javaLetter" => Self::Letter,
            "Lu" | "IsLu" | "IsUppercase" | "javaUpperCase" => Self::Upper,
            "Ll" | "IsLl" | "IsLowercase" | "javaLowerCase" => Self::Lower,
            "N" | "IsN" => Self::Number,
            "Nd" | "IsNd" | "IsDigit" | "javaDigit" => Self::DecimalDigit,
            "P" | "IsP" | "IsPunctuation" => Self::Punctuation,
            "IsWhite_Space" => Self::Space,
            "InHiragana" => Self::Ranges(&[(0x3040, 0x309F)]),
            "InKatakana" => Self::Ranges(&[(0x30A0, 0x30FF)]),
            "InCJKUnifiedIdeographs" | "InCJK_Unified_Ideographs" => Self::Ranges(&[(0x4E00, 0x9FFF)]),
            _ => return None,
        })
    }

    /// `UNICODE_CHARACTER_CLASS` のときの、`\\p{Alpha}` など
    fn widened(self) -> Self {
        let Self::Ascii(test) = self else { return self };
        match (test(&b'a'), test(&b'A'), test(&b'1'), test(&b'!'), test(&b'\n')) {
            (true, true, false, false, _) => Self::Letter,
            (true, false, false, false, _) => Self::Lower,
            (false, true, false, false, _) => Self::Upper,
            (false, false, true, false, _) => Self::DecimalDigit,
            (false, false, false, true, _) => Self::Punctuation,
            (false, false, false, false, true) if test(&b' ') => Self::Space,
            _ => self,
        }
    }

    fn matches(self, c: char) -> bool {
        let within = |ranges: &[(u32, u32)]| ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&(c as u32)));
        match self {
            Self::Ascii(test) => u8::try_from(c).is_ok_and(|b| b < 0x80 && test(&b)),
            Self::Letter => c.is_alphabetic(),
            Self::Upper => c.is_uppercase(),
            Self::Lower => c.is_lowercase(),
            Self::Number => c.is_numeric(),
            Self::DecimalDigit => crate::value::decimal_digit(c).is_some(),
            Self::Punctuation => within(PUNCTUATION),
            Self::Space => c.is_whitespace(),
            Self::Ranges(ranges) => within(ranges),
        }
    }
}

/// 正しくない（または対応していない）正規表現
struct RegexError {
    /// JDK での理由と、場所
    jdk: Option<(String, Option<usize>)>,
    message: String,
}

impl RegexError {
    fn new(reason: &str, index: Option<usize>, message: &str) -> Self {
        Self { jdk: Some((reason.to_string(), index)), message: message.to_string() }
    }

    fn unsupported(syntax: &str) -> Self {
        Self { jdk: None, message: format!("対応していない正規表現の構文です: '{syntax}'") }
    }

    /// `PatternSyntaxException` の `getMessage()`
    fn jdk_message(&self, pattern: &str) -> String {
        let Some((reason, index)) = &self.jdk else { return self.message.clone() };
        let chars: Vec<char> = pattern.chars().collect();
        // 場所は、UTF-16 の単位で数える
        let index = index.map(|i| {
            let width: usize = chars[..i.min(chars.len())].iter().map(|c| c.len_utf16()).sum();
            width + i.saturating_sub(chars.len())
        });
        let near = index.map_or(String::new(), |i| format!(" near index {i}"));
        let length = chars.iter().map(|c| c.len_utf16()).sum();
        let mark = index.filter(|&i| i < length).map_or(String::new(), |i| format!("\n{}^", " ".repeat(i)));
        format!("{reason}{near}\n{pattern}{mark}")
    }
}

struct RegexParser {
    chars: Vec<char>,
    pos: usize,
    group_count: usize,
    /// 名前付きグループ（名前, グループ番号）
    names: Vec<(String, usize)>,
    /// `(?i)` などで有効にしたフラグ
    inline_flags: i32,
    /// `Pattern.compile` に渡したフラグ
    base_flags: i32,
}

impl RegexParser {
    /// `COMMENTS` のとき、空白とコメントを読み飛ばす
    fn skip_comments(&mut self) {
        if (self.base_flags | self.inline_flags) & FLAG_COMMENTS == 0 {
            return;
        }
        while let Some(c) = self.peek() {
            if c == '#' {
                while self.peek().is_some_and(|c| c != '\n') {
                    self.pos += 1;
                }
            } else if matches!(c, ' ' | '\t'..='\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn new(pat: &str, flags: i32) -> Self {
        Self {
            base_flags: flags,
            chars: pat.chars().collect(),
            pos: 0,
            group_count: 0,
            names: Vec::new(),
            inline_flags: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }

    fn parse_alt(&mut self) -> Result<Node, RegexError> {
        let mut branches = vec![self.parse_seq()?];
        while self.peek() == Some('|') {
            self.next();
            branches.push(self.parse_seq()?);
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap())
        } else {
            Ok(Node::Alt(branches))
        }
    }

    fn parse_seq(&mut self) -> Result<Node, RegexError> {
        let mut items = Vec::new();
        self.skip_comments();
        while let Some(c) = self.peek() {
            if c == ')' || c == '|' {
                break;
            }
            items.push(self.parse_quantified()?);
            self.skip_comments();
        }
        if items.len() == 1 {
            Ok(items.pop().unwrap())
        } else {
            Ok(Node::Seq(items))
        }
    }

    /// `>` までの名前を読む
    fn parse_name(&mut self) -> Result<String, RegexError> {
        let mut name = String::new();
        loop {
            match self.next() {
                Some(c) if c.is_ascii_digit() && name.is_empty() => {
                    let reason = "capturing group name does not start with a Latin letter";
                    return Err(self.error_at_last(reason, "正規表現のグループ名は、英字で始めてください"));
                }
                Some('>') if !name.is_empty() => return Ok(name),
                Some(c) if c.is_ascii_alphanumeric() => name.push(c),
                last => return Err({
                    // 終わりまで読んだときも、JDK は1文字進んだものとして場所を数える
                    self.pos += usize::from(last.is_none());
                    let reason = if name.is_empty() {
                        "capturing group name does not start with a Latin letter"
                    } else {
                        "named capturing group is missing trailing '>'"
                    };
                    self.error_at_last(reason, "正規表現のグループ名が正しくありません")
                }),
            }
        }
    }

    /// `(` に続く部分を読む
    fn parse_group(&mut self) -> Result<Node, RegexError> {
        let outer_flags = self.inline_flags;
        let mut index = None;
        let mut look = None;
        if self.peek() == Some('?') {
            self.next();
            match self.next() {
                Some(':') => {}
                Some('=') => look = Some((false, false)),
                Some('!') => look = Some((false, true)),
                Some('<') if self.peek() == Some('=') || self.peek() == Some('!') => {
                    look = Some((true, self.next() == Some('!')));
                }
                Some('<') => {
                    let name = self.parse_name()?;
                    if self.names.iter().any(|(n, _)| *n == name) {
                        let reason = format!("Named capturing group <{name}> is already defined");
                        return Err(self.error_at_last(&reason, "正規表現に、同じ名前のグループが2つあります"));
                    }
                    self.group_count += 1;
                    self.names.push((name, self.group_count));
                    index = Some(self.group_count);
                }
                Some('>') => {
                    let inner = self.parse_alt()?;
                    if self.next() != Some(')') {
                        return Err(self.unclosed_group());
                    }
                    self.inline_flags = outer_flags;
                    return Ok(Node::Atomic(Box::new(inner)));
                }
                first => {
                    let mut cur = first;
                    loop {
                        match cur {
                            Some('i') => self.inline_flags |= FLAG_CASE_INSENSITIVE,
                            Some('s') => self.inline_flags |= FLAG_DOTALL,
                            Some('m') => self.inline_flags |= FLAG_MULTILINE,
                            Some('x') => self.inline_flags |= FLAG_COMMENTS,
                            Some('u') => self.inline_flags |= FLAG_UNICODE_CASE,
                            Some('U') => self.inline_flags |= FLAG_UNICODE_CLASS | FLAG_UNICODE_CASE,
                            // `(?i)`：いまのグループの残りすべてに効く
                            Some(')') => return Ok(Node::Seq(Vec::new())),
                            Some(':') => break,
                            Some('d' | '-') => return Err(RegexError::unsupported("(?...")),
                            _ => return Err(self.error_at_last("Unknown inline modifier", "正規表現の '(?' に続く文字が正しくありません")),
                        }
                        cur = self.next();
                    }
                }
            }
        } else {
            self.group_count += 1;
            index = Some(self.group_count);
        }
        let inner = Box::new(self.parse_alt()?);
        if self.next() != Some(')') {
            return Err(self.unclosed_group());
        }
        self.inline_flags = outer_flags;
        Ok(match look {
            Some((behind, negated)) => Node::Look { behind, negated, inner },
            None => Node::Group { index, inner },
        })
    }

    fn parse_quantified(&mut self) -> Result<Node, RegexError> {
        let flags = self.inline_flags;
        let mut atom = self.parse_atom()?;
        if flags != 0 {
            atom = Node::WithFlags {
                flags,
                inner: Box::new(atom),
            };
        }
        self.skip_comments();
        let (min, max) = match self.peek() {
            Some('*') => {
                self.next();
                (0, None)
            }
            Some('+') => {
                self.next();
                (1, None)
            }
            Some('?') => {
                self.next();
                (0, Some(1))
            }
            Some('{') => {
                self.next();
                self.parse_brace_quant()?
            }
            _ => return Ok(atom),
        };
        self.skip_comments();
        let lazy = if self.peek() == Some('?') {
            self.next();
            true
        } else {
            false
        };
        let repeat = Node::Repeat {
            inner: Box::new(atom),
            min,
            max,
            lazy,
        };
        if !lazy && self.peek() == Some('+') {
            self.next();
            return Ok(Node::Atomic(Box::new(repeat)));
        }
        Ok(repeat)
    }

    fn parse_number(&mut self) -> Option<usize> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        self.chars[start..self.pos].iter().collect::<String>().parse().ok()
    }

    /// `{` に続く、繰り返しの回数
    fn parse_brace_quant(&mut self) -> Result<(usize, Option<usize>), RegexError> {
        let Some(min) = self.parse_number() else {
            self.pos += 1;
            return Err(self.error_at_last("Illegal repetition", "正規表現の '{' の後に、繰り返しの回数がありません"));
        };
        let mut max = Some(min);
        if self.peek() == Some(',') {
            self.next();
            max = match self.peek() {
                Some('}') => None,
                _ => Some(self.parse_number().unwrap_or(0)),
            };
        }
        self.pos += 1;
        if self.chars.get(self.pos - 1) != Some(&'}') {
            return Err(self.error_at_last("Unclosed counted closure", "正規表現の '{' が閉じていません"));
        }
        if max.is_some_and(|max| max < min) {
            return Err(self.error_at_last("Illegal repetition range", "正規表現の繰り返しの回数は、少ないほうを先に書いてください"));
        }
        Ok((min, max))
    }

    fn unclosed_group(&self) -> RegexError {
        RegexError::new("Unclosed group", Some(self.chars.len()), "正規表現の ')' が閉じていません")
    }

    /// 最後に読んだ文字を指すエラー
    fn error_at_last(&self, reason: &str, message: &str) -> RegexError {
        RegexError::new(reason, self.pos.checked_sub(1), message)
    }

    /// 英数字のエスケープのうち、使えないもの。JDK にあるものは、対応していないことを伝える
    fn unknown_escape(&self, esc: char) -> RegexError {
        if matches!(esc, '0' | 'c' | 'N' | 'v' | 'V' | 'X' | 'E') {
            return RegexError::unsupported(&format!("\\{esc}"));
        }
        let message = format!("正規表現で '\\{esc}' は使えません");
        self.error_at_last("Illegal/unsupported escape sequence", &message)
    }

    fn parse_atom(&mut self) -> Result<Node, RegexError> {
        let c = self.next().ok_or_else(|| self.unclosed_group())?;
        match c {
            '.' => Ok(Node::Dot),
            '^' => Ok(Node::AnchorStart),
            '$' => Ok(Node::AnchorEnd),
            '(' => self.parse_group(),
            '*' | '+' | '?' => {
                let message = format!("正規表現の '{c}' の前に、繰り返す対象がありません");
                Err(self.error_at_last(&format!("Dangling meta character '{c}'"), &message))
            }
            '{' => {
                self.pos += 1;
                Err(self.error_at_last("Illegal repetition", "正規表現の '{' の前に、繰り返す対象がありません"))
            }
            '[' => self.parse_class(),
            '\\' => {
                let esc = self.next().ok_or_else(|| {
                    RegexError::new("Unescaped trailing backslash", Some(self.chars.len()), "正規表現が '\\' で終わっています")
                })?;
                match esc {
                    'd' => Ok(Node::Class { negated: false, items: vec![ClassItem::Digit(false)] }),
                    'D' => Ok(Node::Class { negated: false, items: vec![ClassItem::Digit(true)] }),
                    'w' => Ok(Node::Class { negated: false, items: vec![ClassItem::Word(false)] }),
                    'W' => Ok(Node::Class { negated: false, items: vec![ClassItem::Word(true)] }),
                    's' => Ok(Node::Class { negated: false, items: vec![ClassItem::Space(false)] }),
                    'S' => Ok(Node::Class { negated: false, items: vec![ClassItem::Space(true)] }),
                    'b' => Ok(Node::WordBoundary(false)),
                    'B' => Ok(Node::WordBoundary(true)),
                    'h' => Ok(Node::Class { negated: false, items: vec![ClassItem::Blank(false)] }),
                    'H' => Ok(Node::Class { negated: false, items: vec![ClassItem::Blank(true)] }),
                    'p' | 'P' => Ok(Node::Class { negated: false, items: vec![self.parse_property(esc == 'P')?] }),
                    'A' => Ok(Node::InputStart),
                    'z' => Ok(Node::InputEnd),
                    'Z' => Ok(Node::AnchorEnd),
                    'G' => Ok(Node::LastMatch),
                    'R' => {
                        // 改行。`\r\n` は2文字でひとまとまり
                        let single = ['\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'];
                        let items = single.into_iter().map(ClassItem::Single).collect();
                        let pair = Node::Seq(vec![Node::Lit('\r'), Node::Lit('\n')]);
                        Ok(Node::Alt(vec![pair, Node::Class { negated: false, items }]))
                    }
                    'Q' => {
                        let mut quoted = Vec::new();
                        while let Some(c) = self.next() {
                            if c == '\\' && self.peek() == Some('E') {
                                self.next();
                                break;
                            }
                            quoted.push(Node::Lit(c));
                        }
                        Ok(match quoted.len() {
                            1 => quoted.remove(0),
                            _ => Node::Group { index: None, inner: Box::new(Node::Seq(quoted)) },
                        })
                    }
                    'n' | 'r' | 't' | 'f' | 'e' | 'a' | 'x' | 'u' => Ok(Node::Lit(self.parse_char_escape(esc)?)),
                    '1'..='9' => {
                        let index = esc as usize - '0' as usize;
                        if index > self.group_count {
                            let message = format!("正規表現の後方参照 '\\{index}' に当たるグループがありません");
                            return Err(RegexError { jdk: None, message });
                        }
                        Ok(Node::BackRef(index))
                    }
                    'k' if self.peek() != Some('<') => {
                        self.pos += 1;
                        let reason = "\\k is not followed by '<' for named capturing group";
                        Err(self.error_at_last(reason, "正規表現の '\\k' の後には、<グループ名> を書いてください"))
                    }
                    'k' => {
                        self.next();
                        let name = self.parse_name()?;
                        match self.names.iter().find(|(n, _)| *n == name) {
                            Some((_, index)) => Ok(Node::BackRef(*index)),
                            None => {
                                let reason = format!("named capturing group <{name}> does not exist");
                                let message = format!("正規表現に、名前付きグループ '{name}' がありません");
                                Err(self.error_at_last(&reason, &message))
                            }
                        }
                    }
                    other if other.is_ascii_alphanumeric() => Err(self.unknown_escape(other)),
                    other => Ok(Node::Lit(other)),
                }
            }
            other => Ok(Node::Lit(other)),
        }
    }

    /// `\\p` に続く `{Alpha}` や `L`
    fn parse_property(&mut self, negated: bool) -> Result<ClassItem, RegexError> {
        let mut name = String::new();
        match self.next() {
            Some('{') => loop {
                match self.next() {
                    Some('}') => break,
                    Some(c) => name.push(c),
                    None => {
                        let end = Some(self.chars.len());
                        return Err(RegexError::new("Unclosed character family", end, "正規表現の '\\p{' が閉じていません"));
                    }
                }
            },
            Some(c) => name.push(c),
            None => {
                self.pos += 1;
                let reason = "Unknown character property name {\0}";
                return Err(self.error_at_last(reason, "正規表現が '\\p' で終わっています"));
            }
        }
        match Property::of(&name) {
            Some(property) => Ok(ClassItem::Property(property, negated)),
            // 名前が正しくても、対応していないだけのことがあるもの
            None if name.chars().count() == 2 || name.contains('=') || ["Is", "In", "java"].iter().any(|p| name.starts_with(p)) => {
                Err(RegexError::unsupported(&format!("\\p{{{name}}}")))
            }
            None => {
                let message = format!("正規表現の '\\p{{{name}}}' という文字の種類はありません");
                Err(self.error_at_last(&format!("Unknown character property name {{{name}}}"), &message))
            }
        }
    }

    /// `\\n`・`\\x41`・`\\u3042` など、1文字を表すもの
    fn parse_char_escape(&mut self, esc: char) -> Result<char, RegexError> {
        let digits = match esc {
            'n' => return Ok('\n'),
            'r' => return Ok('\r'),
            't' => return Ok('\t'),
            'f' => return Ok('\u{c}'),
            'e' => return Ok('\u{1b}'),
            'a' => return Ok('\u{7}'),
            'x' => 2,
            _ => 4,
        };
        let mut code = 0;
        for _ in 0..digits {
            if esc == 'x' && self.peek() == Some('{') {
                return Err(RegexError::unsupported("\\x{...}"));
            }
            let digit = self.peek().and_then(|c| c.to_digit(16));
            self.pos += 1;
            let Some(digit) = digit else {
                let kind = if esc == 'x' { "hexadecimal" } else { "Unicode" };
                let message = format!("正規表現の '\\{esc}' の後には、16進数を{digits}桁書いてください");
                return Err(self.error_at_last(&format!("Illegal {kind} escape sequence"), &message));
            };
            code = code * 16 + digit;
        }
        char::from_u32(code).ok_or_else(|| {
            let message = format!("正規表現の '\\{esc}' の文字コードが正しくありません");
            RegexError { jdk: None, message }
        })
    }

    fn parse_class(&mut self) -> Result<Node, RegexError> {
        let (negated, items) = self.parse_class_items()?;
        Ok(Node::Class { negated, items })
    }

    fn parse_class_items(&mut self) -> Result<(bool, Vec<ClassItem>), RegexError> {
        let negated = if self.peek() == Some('^') {
            self.next();
            true
        } else {
            false
        };
        let mut items = Vec::new();
        // `&&` で区切られた、前の部分
        let mut parts = Vec::new();
        while let Some(c) = {
            self.skip_comments();
            self.next()
        } {
            if c == ']' && !(items.is_empty() && parts.is_empty()) {
                if !parts.is_empty() {
                    parts.push(items);
                    items = vec![ClassItem::All(parts)];
                }
                return Ok((negated, items));
            }
            if c == '[' {
                let (negated, items_in) = self.parse_class_items()?;
                items.push(ClassItem::Set { negated, items: items_in });
                continue;
            }
            if c == '&' && self.peek() == Some('&') {
                self.next();
                parts.push(std::mem::take(&mut items));
                continue;
            }
            if c == '\\' {
                let esc = self.next().ok_or_else(|| self.unclosed_class(self.chars.len()))?;
                match esc {
                    'd' => items.push(ClassItem::Digit(false)),
                    'D' => items.push(ClassItem::Digit(true)),
                    'w' => items.push(ClassItem::Word(false)),
                    'W' => items.push(ClassItem::Word(true)),
                    's' => items.push(ClassItem::Space(false)),
                    'S' => items.push(ClassItem::Space(true)),
                    'h' => items.push(ClassItem::Blank(false)),
                    'H' => items.push(ClassItem::Blank(true)),
                    'p' | 'P' => items.push(self.parse_property(esc == 'P')?),
                    'n' | 'r' | 't' | 'f' | 'e' | 'a' | 'x' | 'u' => {
                        let lo = self.parse_char_escape(esc)?;
                        if self.peek() == Some('-') && self.chars.get(self.pos + 1).is_some_and(|&n| n != ']') {
                            self.next(); // '-'
                            let hi = match self.next() {
                                Some('\\') => {
                                    let esc = self.next().unwrap_or('x');
                                    self.parse_char_escape(esc)?
                                }
                                other => other.unwrap_or(lo),
                            };
                            self.check_range(lo, hi)?;
                            items.push(ClassItem::Range(lo, hi));
                        } else {
                            items.push(ClassItem::Single(lo));
                        }
                    }
                    other if other.is_ascii_alphanumeric() => {
                        return Err(self.unknown_escape(other));
                    }
                    other => items.push(ClassItem::Single(other)),
                }
                continue;
            }
            if self.peek() == Some('-') && self.pos + 1 == self.chars.len() {
                self.pos += 2;
                return Err(self.illegal_range());
            }
            if self.peek() == Some('-') && self.chars.get(self.pos + 1).is_some_and(|&n| n != ']') {
                self.next(); // '-'
                let end = match self.next() {
                    Some('\\') => match self.next() {
                        Some(esc @ ('n' | 'r' | 't' | 'f' | 'e' | 'a' | 'x' | 'u')) => self.parse_char_escape(esc)?,
                        other => other.unwrap_or('\0'),
                    },
                    other => other.unwrap_or('\0'),
                };
                self.check_range(c, end)?;
                items.push(ClassItem::Range(c, end));
            } else {
                items.push(ClassItem::Single(c));
            }
        }
        Err(self.unclosed_class(self.chars.len() - 1))
    }

    fn unclosed_class(&self, index: usize) -> RegexError {
        RegexError::new("Unclosed character class", Some(index), "文字クラス '[...]' が閉じていません")
    }

    fn illegal_range(&self) -> RegexError {
        self.error_at_last("Illegal character range", "文字クラスの範囲は、文字コードの小さいほうを先に書いてください")
    }

    fn check_range(&self, from: char, to: char) -> Result<(), RegexError> {
        if from > to { Err(self.illegal_range()) } else { Ok(()) }
    }
}

fn parse_regex(pat: &str, flags: i32) -> Result<(Node, usize), RegexError> {
    if flags & FLAG_LITERAL != 0 {
        return Ok((Node::Seq(pat.chars().map(Node::Lit).collect()), 0));
    }
    let mut p = RegexParser::new(pat, flags);
    let node = p.parse_alt()?;
    if p.pos < p.chars.len() {
        // 残るのは、対応する `(` のない `)` だけ
        return Err(RegexError::new("Unmatched closing ')'", p.pos.checked_sub(1), "正規表現の ')' に対応する '(' がありません"));
    }
    Ok((node, p.group_count))
}

fn group_index(pat: &str, name: &str) -> Option<usize> {
    let mut p = RegexParser::new(pat, 0);
    if p.parse_alt().is_err() {
        // コメントの中のかっこなど、`COMMENTS` を付けないと読めないもの
        p = RegexParser::new(pat, FLAG_COMMENTS);
        p.parse_alt().ok()?;
    }
    p.names.iter().find(|(n, _)| n == name).map(|(_, i)| *i)
}

#[derive(Clone)]
struct MatchState {
    pos: usize,
    groups: Vec<Option<(usize, usize)>>,
    /// `\\G` の場所
    last_end: usize,
}

fn eval_node(
    node: &Node,
    chars: &[char],
    flags: i32,
    state: MatchState,
    steps: &mut usize,
) -> Vec<MatchState> {
    if *steps > 50_000 {
        return Vec::new();
    }
    *steps += 1;
    let ci = (flags & FLAG_CASE_INSENSITIVE) != 0;
    let dotall = (flags & FLAG_DOTALL) != 0;
    let multiline = (flags & FLAG_MULTILINE) != 0;

    match node {
        Node::Lit(target) => {
            if let Some(&c) = chars.get(state.pos) {
                let ok = c == *target || (ci && same_ignoring_case(c, *target, flags));
                if ok {
                    let mut next = state;
                    next.pos += 1;
                    return vec![next];
                }
            }
            Vec::new()
        }
        Node::Dot => {
            if let Some(&c) = chars.get(state.pos) {
                if dotall || (c != '\n' && c != '\r') {
                    let mut next = state;
                    next.pos += 1;
                    return vec![next];
                }
            }
            Vec::new()
        }
        Node::AnchorStart => {
            let ok = state.pos == 0 || (multiline && state.pos > 0 && chars[state.pos - 1] == '\n');
            if ok { vec![state] } else { Vec::new() }
        }
        Node::AnchorEnd => {
            // 最後の改行の前にも一致する
            let ok = state.pos == chars.len()
                || (chars.get(state.pos) == Some(&'\n') && (multiline || state.pos + 1 == chars.len()));
            if ok { vec![state] } else { Vec::new() }
        }
        Node::InputStart if state.pos == 0 => vec![state],
        Node::InputEnd if state.pos == chars.len() => vec![state],
        Node::LastMatch if state.pos == state.last_end => vec![state],
        Node::InputStart | Node::InputEnd | Node::LastMatch => Vec::new(),
        Node::Atomic(inner) => {
            let mut states = eval_node(inner, chars, flags, state, steps);
            states.truncate(1);
            states
        }
        Node::WordBoundary(neg) => {
            let prev_w = state.pos > 0 && is_boundary_char(chars[state.pos - 1], flags);
            let next_w = state.pos < chars.len() && is_boundary_char(chars[state.pos], flags);
            let is_b = prev_w != next_w;
            if is_b != *neg { vec![state] } else { Vec::new() }
        }
        Node::Class { negated, items } => {
            if let Some(&c) = chars.get(state.pos) {
                let matched = items.iter().any(|it| match_class_item(it, c, flags));
                if matched != *negated {
                    let mut next = state;
                    next.pos += 1;
                    return vec![next];
                }
            }
            Vec::new()
        }
        Node::Seq(nodes) => {
            let mut states = vec![state];
            for n in nodes {
                let mut next_states = Vec::new();
                for st in states {
                    next_states.extend(eval_node(n, chars, flags, st, steps));
                }
                states = next_states;
                if states.is_empty() {
                    break;
                }
            }
            states
        }
        Node::Alt(branches) => {
            let mut out = Vec::new();
            for b in branches {
                out.extend(eval_node(b, chars, flags, state.clone(), steps));
            }
            out
        }
        Node::Group { index, inner } => {
            let start = state.pos;
            let mut out = eval_node(inner, chars, flags, state, steps);
            if let Some(idx) = *index {
                for st in &mut out {
                    if idx < st.groups.len() {
                        st.groups[idx] = Some((start, st.pos));
                    }
                }
            }
            out
        }
        Node::WithFlags { flags: added, inner } => eval_node(inner, chars, flags | added, state, steps),
        Node::BackRef(index) => {
            let Some(Some((s, e))) = state.groups.get(*index).copied() else {
                return Vec::new();
            };
            let end = state.pos + (e - s);
            let same = chars.get(state.pos..end).is_some_and(|text| {
                text.iter().zip(&chars[s..e]).all(|(a, b)| {
                    a == b || (ci && same_ignoring_case(*a, *b, flags))
                })
            });
            if same {
                let mut next = state;
                next.pos = end;
                vec![next]
            } else {
                Vec::new()
            }
        }
        Node::Look { behind, negated, inner } => {
            let here = state.pos;
            let starts = if *behind { 0..=here } else { here..=here };
            let mut found = None;
            for start in starts.rev() {
                let mut from = state.clone();
                from.pos = start;
                found = eval_node(inner, chars, flags, from, steps)
                    .into_iter()
                    .find(|st| !*behind || st.pos == here);
                if found.is_some() {
                    break;
                }
            }
            match found {
                Some(_) if *negated => Vec::new(),
                None if *negated => vec![state],
                Some(mut st) => {
                    st.pos = here;
                    vec![st]
                }
                None => Vec::new(),
            }
        }
        Node::Repeat { inner, min, max, lazy } => {
            let mut layers: Vec<Vec<MatchState>> = vec![vec![state]];
            let limit = max.unwrap_or(chars.len() + 1);
            for _ in 0..limit {
                let prev = layers.last().unwrap();
                let mut next_layer = Vec::new();
                for st in prev {
                    let results = eval_node(inner, chars, flags, st.clone(), steps);
                    for r in results {
                        // Avoid infinite loop on zero-width repeat
                        if r.pos == st.pos && layers.len() > *min {
                            continue;
                        }
                        next_layer.push(r);
                    }
                }
                if next_layer.is_empty() {
                    break;
                }
                layers.push(next_layer);
            }
            let mut out = Vec::new();
            if *lazy {
                for (count, layer) in layers.into_iter().enumerate() {
                    if count >= *min {
                        out.extend(layer);
                    }
                }
            } else {
                for (count, layer) in layers.into_iter().enumerate().rev() {
                    if count >= *min {
                        out.extend(layer);
                    }
                }
            }
            out
        }
    }
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn is_boundary_char(c: char, flags: i32) -> bool {
    is_word_char(c) || (flags & FLAG_UNICODE_CLASS != 0 && is_unicode_word(c))
}

fn is_unicode_word(c: char) -> bool {
    c == '_' || c.is_alphanumeric() || matches!(c, '\u{300}'..='\u{36f}' | '\u{3099}' | '\u{309a}' | '\u{203f}' | '\u{ff3f}')
}

/// 大文字と小文字を区別しない比較。`UNICODE_CASE` がなければ、ASCII の文字だけに効く
fn same_ignoring_case(a: char, b: char, flags: i32) -> bool {
    if flags & (FLAG_UNICODE_CASE | FLAG_UNICODE_CLASS) == 0 {
        return a.eq_ignore_ascii_case(&b);
    }
    a.to_lowercase().eq(b.to_lowercase())
}

fn match_class_item(item: &ClassItem, c: char, flags: i32) -> bool {
    let ci = flags & FLAG_CASE_INSENSITIVE != 0;
    let is_unicode = flags & FLAG_UNICODE_CLASS != 0;
    match item {
        ClassItem::Single(t) => c == *t || (ci && same_ignoring_case(c, *t, flags)),
        ClassItem::Range(lo, hi) => {
            if ci {
                let cl = c.to_ascii_lowercase();
                cl >= lo.to_ascii_lowercase() && cl <= hi.to_ascii_lowercase()
            } else {
                c >= *lo && c <= *hi
            }
        }
        ClassItem::Digit(neg) if is_unicode => crate::value::decimal_digit(c).is_some() != *neg,
        ClassItem::Word(neg) if is_unicode => is_unicode_word(c) != *neg,
        ClassItem::Digit(neg) => c.is_ascii_digit() != *neg,
        ClassItem::Word(neg) => is_word_char(c) != *neg,
        ClassItem::Space(neg) if is_unicode => c.is_whitespace() != *neg,
        ClassItem::Space(neg) => matches!(c, ' ' | '\t'..='\r') != *neg,
        ClassItem::Blank(neg) => matches!(c, ' ' | '\t' | '\u{a0}' | '\u{1680}' | '\u{180e}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}') != *neg,
        ClassItem::Property(property, neg) => (if is_unicode { property.widened() } else { *property }).matches(c) != *neg,
        ClassItem::Set { negated, items } => items.iter().any(|it| match_class_item(it, c, flags)) != *negated,
        ClassItem::All(parts) => parts.iter().all(|items| items.iter().any(|it| match_class_item(it, c, flags))),
    }
}

fn regex_match_at(
    pat: &str,
    flags: i32,
    input: &str,
    start: usize,
) -> Option<Vec<Option<(usize, usize)>>> {
    let (node, gcount) = parse_regex(pat, flags).ok()?;
    let chars: Vec<char> = input.chars().collect();
    if start > chars.len() {
        return None;
    }
    let init = MatchState {
        pos: start,
        groups: vec![None; gcount + 1],
        last_end: start,
    };
    let mut steps = 0;
    let results = eval_node(&node, &chars, flags, init, &mut steps);
    results.into_iter().next().map(|mut st| {
        st.groups[0] = Some((start, st.pos));
        st.groups
    })
}

fn regex_full_match(pat: &str, flags: i32, input: &str) -> Option<Vec<Option<(usize, usize)>>> {
    let (node, gcount) = parse_regex(pat, flags).ok()?;
    let chars: Vec<char> = input.chars().collect();
    let init = MatchState {
        pos: 0,
        groups: vec![None; gcount + 1],
        last_end: 0,
    };
    let mut steps = 0;
    let results = eval_node(&node, &chars, flags, init, &mut steps);
    results.into_iter().find(|st| st.pos == chars.len()).map(|mut st| {
        st.groups[0] = Some((0, chars.len()));
        st.groups
    })
}

fn regex_find_from(pat: &str, flags: i32, input: &str, from: usize) -> Option<Vec<Option<(usize, usize)>>> {
    regex_find_after(pat, flags, input, from, from)
}

/// `from` から先で、最初に一致する場所。`last_end` は、直前に一致した場所の終わり
fn regex_find_after(
    pat: &str,
    flags: i32,
    input: &str,
    from: usize,
    last_end: usize,
) -> Option<Vec<Option<(usize, usize)>>> {
    let (node, gcount) = parse_regex(pat, flags).ok()?;
    let chars: Vec<char> = input.chars().collect();
    for start in from..=chars.len() {
        let init = MatchState {
            pos: start,
            groups: vec![None; gcount + 1],
            last_end,
        };
        let mut steps = 0;
        let results = eval_node(&node, &chars, flags, init, &mut steps);
        if let Some(mut st) = results.into_iter().next() {
            st.groups[0] = Some((start, st.pos));
            return Some(st.groups);
        }
    }
    None
}

/// `text` の中で最初に一致した部分と、その終わりのバイト位置
pub(crate) fn find_first(pattern: &str, flags: i32, text: &str) -> Option<(MatcherState, usize)> {
    let groups = regex_find_from(pattern, flags, text, 0)?;
    let (_, end) = (*groups.first()?)?;
    let offset = text.char_indices().nth(end).map_or(text.len(), |(i, _)| i);
    let input = text.to_string();
    let matched = MatcherState { pattern: pattern.to_string(), flags, input, search_pos: end, last_groups: Some(groups) };
    Some((matched, offset))
}

/// 一致した部分全体の文字列
pub(crate) fn matched_text(st: &MatcherState) -> String {
    let (start, end) = st.last_groups.as_ref().and_then(|g| *g.first()?).unwrap_or((0, 0));
    st.input.chars().skip(start).take(end - start).collect()
}

pub(crate) fn matcher_value(st: &MatcherState) -> Value {
    Value::Native(NativeValue::Matcher(Rc::new(RefCell::new(st.clone()))))
}

/// 先頭から順に、一致した場所ごとの結果を `limit` 個まで求める
fn match_results(st: &MatcherState, limit: usize) -> Vec<MatcherState> {
    let mut found = Vec::new();
    let (mut from, mut last_end) = (0, 0);
    while found.len() < limit {
        let Some(groups) = regex_find_after(&st.pattern, st.flags, &st.input, from, last_end) else { break };
        let Some((start, end)) = groups[0] else { break };
        last_end = end;
        from = if end == start { end + 1 } else { end };
        found.push(MatcherState { last_groups: Some(groups), search_pos: from, ..st.clone() });
    }
    found
}

/// 置き換える文字列の書き方の間違い（例外のクラスとメッセージ）
type BadReplacement = (&'static str, String);

fn expand_replacement(pat: &str, repl: &str, chars: &[char], groups: &[Option<(usize, usize)>]) -> Result<String, BadReplacement> {
    let illegal = |message: &str| ("IllegalArgumentException", message.to_string());
    let mut out = String::new();
    let group = |out: &mut String, idx: usize| {
        if let Some(Some((s, e))) = groups.get(idx) {
            out.extend(&chars[*s..*e]);
        }
    };
    let rchars: Vec<char> = repl.chars().collect();
    let mut i = 0;
    while i < rchars.len() {
        let next = rchars.get(i + 1).copied();
        match (rchars[i], next) {
            ('\\', None) => return Err(illegal("character to be escaped is missing")),
            ('\\', Some(c)) => {
                out.push(c);
                i += 2;
            }
            ('$', None) => return Err(illegal("Illegal group reference: group index is missing")),
            ('$', Some('{')) => {
                let name: String = rchars[i + 2..].iter().take_while(|c| c.is_ascii_alphanumeric()).collect();
                i += name.len() + 3;
                if name.is_empty() {
                    return Err(illegal("named capturing group has 0 length name"));
                }
                if rchars.get(i - 1) != Some(&'}') {
                    return Err(illegal("named capturing group is missing trailing '}'"));
                }
                if name.starts_with(|c: char| c.is_ascii_digit()) {
                    return Err(illegal(&format!("capturing group name {{{name}}} starts with digit character")));
                }
                let Some(idx) = group_index(pat, &name) else {
                    return Err(illegal(&format!("No group with name {{{name}}}")));
                };
                group(&mut out, idx);
            }
            ('$', Some(c)) => {
                let Some(first) = c.to_digit(10) else { return Err(illegal("Illegal group reference")) };
                let mut idx = first as usize;
                if idx >= groups.len() {
                    return Err(("IndexOutOfBoundsException", format!("No group {idx}")));
                }
                i += 2;
                // `$12` は、12番のグループがなければ、1番と `2`
                while let Some(d) = rchars.get(i).and_then(|c| c.to_digit(10)) {
                    let longer = idx * 10 + d as usize;
                    if longer >= groups.len() {
                        break;
                    }
                    idx = longer;
                    i += 1;
                }
                group(&mut out, idx);
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    Ok(out)
}

/// 置き換えた結果。書き方の間違いなら、例外を発生させる
fn replaced(vm: &mut Vm, result: Result<String, BadReplacement>, line: u32) -> Result<Value, VmOutcome> {
    match result {
        Ok(text) => Ok(Value::str(text)),
        Err((class, message)) => vm.raise_exception(class, message, line).map_or(Ok(Value::Null), Err),
    }
}

fn regex_replace_all(pat: &str, flags: i32, input: &str, repl: &str) -> Result<String, BadReplacement> {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::new();
    let (mut pos, mut copied) = (0, 0);
    while pos <= chars.len() {
        let Some(groups) = regex_find_after(pat, flags, input, pos, copied) else { break };
        let (s, e) = groups[0].unwrap();
        out.extend(&chars[copied..s]);
        out.push_str(&expand_replacement(pat, repl, &chars, &groups)?);
        copied = e;
        pos = if e == s { e + 1 } else { e };
    }
    out.extend(&chars[copied..]);
    Ok(out)
}

fn regex_replace_first(pat: &str, flags: i32, input: &str, repl: &str) -> Result<String, BadReplacement> {
    let chars: Vec<char> = input.chars().collect();
    if let Some(groups) = regex_find_from(pat, flags, input, 0) {
        let (s, e) = groups[0].unwrap();
        let mut out: String = chars[..s].iter().collect();
        out.push_str(&expand_replacement(pat, repl, &chars, &groups)?);
        out.extend(chars[e..].iter());
        Ok(out)
    } else {
        Ok(input.to_string())
    }
}

pub(crate) fn regex_split_limit(pat: &str, flags: i32, input: &str, limit: i32) -> Vec<String> {
    let chars: Vec<char> = input.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let match_limited = limit > 0;
    let mut index = 0usize;
    let mut search_pos = 0usize;
    let mut last_end = 0usize;
    while search_pos <= chars.len() {
        if let Some(groups) = regex_find_after(pat, flags, input, search_pos, last_end) {
            let (s, e) = groups[0].unwrap();
            last_end = e;
            if !match_limited || out.len() < (limit as usize - 1) {
                if index == 0 && s == 0 && e == 0 {
                    search_pos = 1;
                    continue;
                }
                out.push(chars[index..s].iter().collect());
                index = e;
                search_pos = if e == s { e + 1 } else { e };
            } else {
                out.push(chars[index..].iter().collect());
                index = chars.len();
                break;
            }
        } else {
            break;
        }
    }
    if index == 0 && out.is_empty() {
        return vec![input.to_string()];
    }
    if !match_limited || out.len() < limit as usize {
        out.push(chars[index..].iter().collect());
    }
    if limit == 0 {
        while out.last().is_some_and(|s| s.is_empty()) {
            out.pop();
        }
    }
    out
}

/// `Scanner` の区切り。`text` の `from` 文字目から先で、最初に一致する範囲（バイト位置）
pub(crate) fn find_delimiter(pat: &str, text: &str, from: usize) -> Option<(usize, usize)> {
    let (start, end) = (*regex_find_from(pat, 0, text, from)?.first()?)?;
    let offset = |n: usize| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
    Some((offset(start), offset(end)))
}

fn regex_split(pat: &str, flags: i32, input: &str) -> Vec<String> {
    regex_split_limit(pat, flags, input, 0)
}
