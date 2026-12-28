use crate::charset::{Decoder, NamedBy};
use crate::value::{
    BitSetState, DoubleStatsState, HexFormatState, IntStatsState, NativeValue, ScannerState, Value,
};
use crate::vm::{Vm, VmOutcome};
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) fn dispatch_util_extra(
    vm: &mut Vm,
    name: &str,
    args: &[Value],
    line: u32,
) -> Option<Result<Value, VmOutcome>> {
    match name {
        "Array::toStringWithPrefix" => {
            let prefix = match args.get(1) {
                Some(Value::Str(s)) => s.as_str(),
                _ => "[Ljava.lang.Object;",
            };
            match args.first() {
                Some(Value::Null) | None => Some(Ok(Value::Str(Rc::new("null".to_string())))),
                Some(Value::Array(rc)) => Some(Ok(Value::Str(Rc::new(format!(
                    "{}@{:x}",
                    prefix,
                    crate::value::identity_hash(rc)
                ))))),
                Some(other) => Some(Ok(Value::Str(Rc::new(other.to_java_string())))),
            }
        }
        // ===== String byte/char conversions =====
        "String::fromBytesOrChars" => {
            match args.first() {
                Some(Value::Array(rc)) => {
                    let arr = rc.borrow();
                    let slice: &[Value] = if args.len() >= 3 {
                        let offset = args[1].as_int().unwrap_or(0);
                        let count = args[2].as_int().unwrap_or(0);
                        if offset < 0 || count < 0 || (offset as usize).saturating_add(count as usize) > arr.len() {
                            let len = arr.len();
                            drop(arr);
                            if let Some(o) = vm.raise_exception_jdk(
                                "StringIndexOutOfBoundsException",
                                Some(format!("Range [{}, {}) out of bounds for length {}", offset, offset.saturating_add(count), len)),
                                format!("new String(array, {}, {}) の範囲が配列の長さ（{}）を超えています", offset, count, len),
                                line,
                            ) {
                                return Some(Err(o));
                            }
                            return Some(Ok(Value::str(String::new())));
                        }
                        &arr[offset as usize..(offset as usize + count as usize)]
                    } else {
                        &arr[..]
                    };
                    if arr.first().is_some_and(|v| matches!(v, Value::Char(_))) {
                        let units: Vec<u16> = slice.iter().filter_map(|v| v.as_char_u16()).collect();
                        return Some(Ok(Value::str(String::from_utf16_lossy(&units))));
                    }
                    // `new String(codePoints, 0, n)`
                    if slice.iter().any(|v| v.as_int().is_some_and(|n| n > 0xff)) {
                        let code_points = slice.iter().filter_map(|v| char::from_u32(v.as_int()? as u32));
                        return Some(Ok(Value::str(code_points.collect::<String>())));
                    }
                    let bytes: Vec<u8> = slice.iter().map(|v| v.as_int().unwrap_or(0) as u8).collect();
                    drop(arr);
                    // 文字コードは、`new String(bytes, cs)` か `new String(bytes, off, len, cs)` の終わりにある
                    let named = args.last().filter(|_| matches!(args.len(), 2 | 4));
                    return Some(vm.charset_arg(named, NamedBy::Other, line).map(|charset| Value::str(charset.decode(&bytes))));
                }
                Some(Value::Str(s)) => return Some(Ok(Value::str((**s).clone()))),
                Some(Value::StringBuilder(text)) => return Some(Ok(Value::str(text.borrow().clone()))),
                _ => return Some(Ok(Value::str(String::new()))),
            }
        }
        "String::getBytes" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            Some(vm.charset_arg(args.get(1), NamedBy::Other, line).map(|charset| {
                Value::new_array(charset.encode(&s, true).into_iter().map(|b| Value::Int(i32::from(b as i8))).collect())
            }))
        }

        // ===== Scanner =====
        "StringTokenizer::new" => {
            let text = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let delimiters = args.get(1).map(|v| vm.format_value(v)).unwrap_or_else(|| " \t\n\r\x0C".to_string());
            let state = crate::value::StringTokenizerState {
                chars: text.chars().collect(),
                pos: 0,
                delimiters: delimiters.chars().collect(),
                returns_delimiters: matches!(args.get(2), Some(Value::Bool(true))),
            };
            Some(Ok(Value::Native(NativeValue::StringTokenizer(Rc::new(RefCell::new(state))))))
        }
        "StringTokenizer::hasMoreTokens" | "StringTokenizer::hasMoreElements" => {
            let Some(Value::Native(NativeValue::StringTokenizer(rc))) = args.first() else { return None };
            let has_next = rc.borrow().clone().next_token().is_some();
            Some(Ok(Value::Bool(has_next)))
        }
        "StringTokenizer::nextToken" | "StringTokenizer::nextElement" => {
            let Some(Value::Native(NativeValue::StringTokenizer(rc))) = args.first() else { return None };
            // `nextToken(delimiters)` は、区切り文字を変える
            if let Some(Value::Str(delimiters)) = args.get(1) {
                rc.borrow_mut().delimiters = delimiters.chars().collect();
            }
            let token = rc.borrow_mut().next_token();
            if let Some(token) = token {
                return Some(Ok(Value::str(token)));
            }
            if let Some(o) = vm.raise_exception_jdk(
                "NoSuchElementException",
                None,
                "StringTokenizer に次のトークンがありません（NoSuchElementException）".to_string(),
                line,
            ) {
                return Some(Err(o));
            }
            Some(Ok(Value::Null))
        }
        "StringTokenizer::countTokens" => {
            let Some(Value::Native(NativeValue::StringTokenizer(rc))) = args.first() else { return None };
            let mut rest = rc.borrow().clone();
            Some(Ok(Value::Int(std::iter::from_fn(|| rest.next_token()).count() as i32)))
        }
        "Scanner::new" => {
            if matches!(args.first(), Some(Value::Null)) {
                return Some(vm.reject_null(&Value::Null, "Scanner のコンストラクタ", line).map(|()| Value::Null));
            }
            let source = args.first().and_then(crate::stdlib_io::source_of);
            let text = match (&source, args.first()) {
                (None, Some(value)) => vm.format_value(value),
                _ => String::new(),
            };
            let charset = match vm.charset_arg(args.get(1), NamedBy::Scanner, line) {
                Ok(charset) => charset,
                Err(o) => return Some(Err(o)),
            };
            let decoder = Decoder::new(charset);
            let st = ScannerState { text, pos: 0, delimiter: None, source, decoder, closed: false, last_match: None };
            Some(Ok(Value::Native(NativeValue::Scanner(Rc::new(RefCell::new(st))))))
        }
        "Scanner::useDelimiter" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let delim = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
                rc.borrow_mut().delimiter = Some(delim);
                return Some(Ok(args[0].clone()));
            }
            Some(Ok(Value::Null))
        }
        "Scanner::hasNext" | "Scanner::hasNextLine" | "Scanner::hasNextInt" | "Scanner::hasNextLong" | "Scanner::hasNextDouble"
        | "Scanner::hasNextFloat" | "Scanner::hasNextBoolean" | "Scanner::next" | "Scanner::nextLine" | "Scanner::nextInt"
        | "Scanner::nextLong" | "Scanner::nextDouble" | "Scanner::nextFloat" | "Scanner::nextBoolean" | "Scanner::findInLine"
            if matches!(args.first(), Some(Value::Native(NativeValue::Scanner(rc))) if rc.borrow().closed) =>
        {
            Some(vm.raise_exception("IllegalStateException", "Scanner closed".to_string(), line).map_or(Ok(Value::Null), Err))
        }
        "Scanner::hasNext" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let st = rc.borrow();
                return Some(Ok(Value::Bool(peek_token(&st).is_some())));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Scanner::next" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if let Some(tok) = next_token(&mut st) {
                    return Some(Ok(Value::str(tok)));
                }
                drop(st);
                if let Some(o) = vm.raise_exception_jdk("NoSuchElementException", None, missing_input(vm, args, "トークン"), line) {
                    return Some(Err(o));
                }
            }
            Some(Ok(Value::str(String::new())))
        }
        "Scanner::hasNextLine" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let st = rc.borrow();
                return Some(Ok(Value::Bool(st.pos < st.text.len())));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Scanner::nextLine" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if st.pos >= st.text.len() {
                    drop(st);
                    if let Some(o) = vm.raise_exception_jdk("NoSuchElementException", Some("No line found".to_string()), missing_input(vm, args, "行"), line) {
                        return Some(Err(o));
                    }
                    return Some(Ok(Value::str(String::new())));
                }
                let rest = &st.text[st.pos..];
                if let Some(nl) = rest.find('\n') {
                    let line_str = rest[..nl].trim_end_matches('\r').to_string();
                    st.pos += nl + 1;
                    return Some(Ok(Value::str(line_str)));
                } else {
                    let line_str = rest.trim_end_matches('\r').to_string();
                    st.pos = st.text.len();
                    return Some(Ok(Value::str(line_str)));
                }
            }
            Some(Ok(Value::str(String::new())))
        }
        "Scanner::hasNextInt" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let st = rc.borrow();
                let ok = peek_token(&st).is_some_and(|t| scanner_number(&t).parse::<i32>().is_ok());
                return Some(Ok(Value::Bool(ok)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Scanner::nextInt" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if let Some(tok) = next_token(&mut st) {
                    if let Ok(n) = scanner_number(&tok).parse::<i32>() {
                        return Some(Ok(Value::Int(n)));
                    }
                    // 手前の空白は、読み飛ばしたままになる
                    st.pos -= tok.len();
                    drop(st);
                    // 整数だが範囲外なら、JDK のメッセージには入力が入る
                    let is_integer = tok.trim_start_matches(['+', '-']).bytes().all(|b| b.is_ascii_digit());
                    let jdk = is_integer.then(|| format!("For input string: \"{tok}\""));
                    if let Some(o) = vm.raise_exception_jdk("InputMismatchException", jdk, format!("整数として読み込めません: '{}'", tok), line) {
                        return Some(Err(o));
                    }
                    return Some(Ok(Value::Int(0)));
                }
                drop(st);
                if let Some(o) = vm.raise_exception_jdk("NoSuchElementException", None, missing_input(vm, args, "トークン"), line) {
                    return Some(Err(o));
                }
            }
            Some(Ok(Value::Int(0)))
        }
        "Scanner::hasNextLong" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let st = rc.borrow();
                let ok = peek_token(&st).is_some_and(|t| scanner_number(&t).parse::<i64>().is_ok());
                return Some(Ok(Value::Bool(ok)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Scanner::nextLong" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if let Some(tok) = next_token(&mut st) {
                    if let Ok(n) = scanner_number(&tok).parse::<i64>() {
                        return Some(Ok(Value::Long(n)));
                    }
                    // 手前の空白は、読み飛ばしたままになる
                    st.pos -= tok.len();
                    drop(st);
                    if let Some(o) = vm.raise_exception_jdk("InputMismatchException", None, format!("long 整数として読み込めません: '{}'", tok), line) {
                        return Some(Err(o));
                    }
                    return Some(Ok(Value::Long(0)));
                }
                drop(st);
                if let Some(o) = vm.raise_exception_jdk("NoSuchElementException", None, missing_input(vm, args, "トークン"), line) {
                    return Some(Err(o));
                }
            }
            Some(Ok(Value::Long(0)))
        }
        "Scanner::hasNextFloat" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let st = rc.borrow();
                let ok = peek_token(&st).is_some_and(|t| scanner_number(&t).parse::<f32>().is_ok());
                return Some(Ok(Value::Bool(ok)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Scanner::nextFloat" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if let Some(tok) = next_token(&mut st) {
                    if let Ok(f) = scanner_number(&tok).parse::<f32>() {
                        return Some(Ok(Value::Float(f)));
                    }
                    // 手前の空白は、読み飛ばしたままになる
                    st.pos -= tok.len();
                    drop(st);
                    if let Some(o) = vm.raise_exception_jdk("InputMismatchException", None, format!("float として読み込めません: '{}'", tok), line) {
                        return Some(Err(o));
                    }
                    return Some(Ok(Value::Float(0.0)));
                }
                drop(st);
                if let Some(o) = vm.raise_exception_jdk("NoSuchElementException", None, missing_input(vm, args, "トークン"), line) {
                    return Some(Err(o));
                }
            }
            Some(Ok(Value::Float(0.0)))
        }
        "Scanner::hasNextDouble" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let st = rc.borrow();
                let ok = peek_token(&st).is_some_and(|t| scanner_number(&t).parse::<f64>().is_ok());
                return Some(Ok(Value::Bool(ok)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Scanner::nextDouble" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if let Some(tok) = next_token(&mut st) {
                    if let Ok(d) = scanner_number(&tok).parse::<f64>() {
                        return Some(Ok(Value::Double(d)));
                    }
                    // 手前の空白は、読み飛ばしたままになる
                    st.pos -= tok.len();
                    drop(st);
                    if let Some(o) = vm.raise_exception_jdk("InputMismatchException", None, format!("実数として読み込めません: '{}'", tok), line) {
                        return Some(Err(o));
                    }
                    return Some(Ok(Value::Double(0.0)));
                }
                drop(st);
                if let Some(o) = vm.raise_exception_jdk("NoSuchElementException", None, missing_input(vm, args, "トークン"), line) {
                    return Some(Err(o));
                }
            }
            Some(Ok(Value::Double(0.0)))
        }
        "Scanner::hasNextBoolean" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let st = rc.borrow();
                let ok = peek_token(&st)
                    .is_some_and(|t| t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("false"));
                return Some(Ok(Value::Bool(ok)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Scanner::nextBoolean" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if let Some(tok) = next_token(&mut st) {
                    if tok.eq_ignore_ascii_case("true") {
                        return Some(Ok(Value::Bool(true)));
                    }
                    if tok.eq_ignore_ascii_case("false") {
                        return Some(Ok(Value::Bool(false)));
                    }
                    // 手前の空白は、読み飛ばしたままになる
                    st.pos -= tok.len();
                    drop(st);
                    if let Some(o) = vm.raise_exception_jdk("InputMismatchException", None, format!("真偽値として読み込めません: '{}'", tok), line) {
                        return Some(Err(o));
                    }
                    return Some(Ok(Value::Bool(false)));
                }
                drop(st);
                if let Some(o) = vm.raise_exception_jdk("NoSuchElementException", None, missing_input(vm, args, "トークン"), line) {
                    return Some(Err(o));
                }
            }
            Some(Ok(Value::Bool(false)))
        }
        "Scanner::close" => {
            if let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() {
                rc.borrow_mut().closed = true;
                let source = rc.borrow().source.clone();
                vm.close_source(source);
            }
            Some(Ok(Value::Null))
        }

        // ===== Base64 =====
        "Base64::getEncoder" => Some(Ok(Value::Native(NativeValue::Base64Encoder { url_safe: false, padding: true }))),
        "Base64::getUrlEncoder" => Some(Ok(Value::Native(NativeValue::Base64Encoder { url_safe: true, padding: true }))),
        "Base64::getDecoder" => Some(Ok(Value::Native(NativeValue::Base64Decoder { url_safe: false }))),
        "Base64::getUrlDecoder" => Some(Ok(Value::Native(NativeValue::Base64Decoder { url_safe: true }))),
        "Base64.Encoder::withoutPadding" => {
            if let Some(Value::Native(NativeValue::Base64Encoder { url_safe, .. })) = args.first() {
                return Some(Ok(Value::Native(NativeValue::Base64Encoder {
                    url_safe: *url_safe,
                    padding: false,
                })));
            }
            Some(Ok(Value::Null))
        }
        "Base64.Encoder::encodeToString" => {
            if let Some(Value::Native(NativeValue::Base64Encoder { url_safe, padding })) = args.first() {
                let bytes = extract_bytes(args.get(1));
                return Some(Ok(Value::str(base64_encode(&bytes, *url_safe, *padding))));
            }
            Some(Ok(Value::str(String::new())))
        }
        "Base64.Decoder::decode" => {
            if let Some(Value::Native(NativeValue::Base64Decoder { url_safe })) = args.first() {
                let s = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
                match base64_decode(&s, *url_safe) {
                    Ok(bytes) => {
                        let vals: Vec<Value> = bytes.into_iter().map(|b| Value::Int(b as i8 as i32)).collect();
                        return Some(Ok(Value::new_array(vals)));
                    }
                    Err(msg) => {
                        if let Some(o) = vm.raise_exception("IllegalArgumentException", msg, line) {
                            return Some(Err(o));
                        }
                    }
                }
            }
            Some(Ok(Value::new_array(Vec::new())))
        }

        // ===== HexFormat =====
        "HexFormat::of" => Some(Ok(Value::Native(NativeValue::HexFormat(HexFormatState {
            delimiter: String::new(),
            uppercase: false,
        })))),
        "HexFormat::ofDelimiter" => {
            let delimiter = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(Value::Native(NativeValue::HexFormat(HexFormatState {
                delimiter,
                uppercase: false,
            }))))
        }
        "HexFormat::withUpperCase" => {
            if let Some(Value::Native(NativeValue::HexFormat(st))) = args.first() {
                let mut n = st.clone();
                n.uppercase = true;
                return Some(Ok(Value::Native(NativeValue::HexFormat(n))));
            }
            Some(Ok(Value::Null))
        }
        "HexFormat::withLowerCase" => {
            if let Some(Value::Native(NativeValue::HexFormat(st))) = args.first() {
                let mut n = st.clone();
                n.uppercase = false;
                return Some(Ok(Value::Native(NativeValue::HexFormat(n))));
            }
            Some(Ok(Value::Null))
        }
        "HexFormat::formatHex" => {
            if let Some(Value::Native(NativeValue::HexFormat(st))) = args.first() {
                let bytes = extract_bytes(args.get(1));
                let parts: Vec<String> = bytes
                    .iter()
                    .map(|b| if st.uppercase { format!("{:02X}", b) } else { format!("{:02x}", b) })
                    .collect();
                return Some(Ok(Value::str(parts.join(&st.delimiter))));
            }
            Some(Ok(Value::str(String::new())))
        }
        "HexFormat::parseHex" => {
            if let Some(Value::Native(NativeValue::HexFormat(st))) = args.first() {
                let raw = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
                let cleaned = if st.delimiter.is_empty() {
                    raw
                } else {
                    raw.replace(&st.delimiter, "")
                };
                let mut out = Vec::new();
                let bytes = cleaned.as_bytes();
                let mut i = 0;
                while i + 1 < bytes.len() {
                    let s = std::str::from_utf8(&bytes[i..i + 2]).unwrap_or("00");
                    if let Ok(b) = u8::from_str_radix(s, 16) {
                        out.push(Value::Int(b as i8 as i32));
                    }
                    i += 2;
                }
                return Some(Ok(Value::new_array(out)));
            }
            Some(Ok(Value::new_array(Vec::new())))
        }
        "HexFormat::toHexDigits" => {
            if let Some(Value::Native(NativeValue::HexFormat(st))) = args.first() {
                let n = args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as u32;
                let s = if st.uppercase { format!("{:08X}", n) } else { format!("{:08x}", n) };
                return Some(Ok(Value::str(s)));
            }
            Some(Ok(Value::str(String::new())))
        }
        "HexFormat::fromHexDigits" => {
            let s = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            let n = u32::from_str_radix(s.trim(), 16).unwrap_or(0) as i32;
            Some(Ok(Value::Int(n)))
        }

        // ===== BitSet =====
        "BitSet::new" => Some(Ok(Value::Native(NativeValue::BitSet(Rc::new(RefCell::new(
            BitSetState { bits: Vec::new() },
        )))))),
        "BitSet::set" | "BitSet::clear" | "BitSet::flip" | "BitSet::get" => {
            let Some(Value::Native(NativeValue::BitSet(rc))) = args.first() else {
                return Some(Ok(Value::Null));
            };
            if args.len() == 1 {
                rc.borrow_mut().bits.clear();
                return Some(Ok(Value::Null));
            }
            // 1ビットだけの指定は、長さ1の範囲として扱う
            let from = args[1].as_int().unwrap_or(0);
            let end = args.get(2).and_then(|v| v.as_int());
            let to = end.unwrap_or(from.saturating_add(1));
            let error = match end {
                None if from < 0 => Some(format!("bitIndex < 0: {from}")),
                _ if from < 0 => Some(format!("fromIndex < 0: {from}")),
                _ if to < 0 => Some(format!("toIndex < 0: {to}")),
                _ if from > to => Some(format!("fromIndex: {from} > toIndex: {to}")),
                _ => None,
            };
            if let Some(message) = error {
                let shown = format!("BitSet の範囲が正しくありません（{message}）");
                let outcome = vm.raise_exception_jdk("IndexOutOfBoundsException", Some(message), shown, line);
                return Some(outcome.map_or(Ok(Value::Null), Err));
            }
            let (from, to) = (from as usize, to as usize);
            let value = args.last().and_then(|v| v.as_bool()).unwrap_or(true);
            let mut state = rc.borrow_mut();
            let used = to.min(state.bits.len());
            if name == "BitSet::get" {
                if end.is_none() {
                    return Some(Ok(Value::Bool(state.bits.get(from).copied().unwrap_or(false))));
                }
                let bits = state.bits.get(from..used).unwrap_or_default().to_vec();
                return Some(Ok(Value::Native(NativeValue::BitSet(Rc::new(RefCell::new(BitSetState { bits }))))));
            }
            if name == "BitSet::clear" || (name == "BitSet::set" && !value) {
                if let Some(bits) = state.bits.get_mut(from..used) {
                    bits.fill(false);
                }
                return Some(Ok(Value::Null));
            }
            if from < to && to > state.bits.len() {
                if let Err(outcome) = vm.check_length("BitSet のビット数", to, line) {
                    return Some(Err(outcome));
                }
                state.bits.resize(to, false);
            }
            for bit in state.bits.iter_mut().take(to).skip(from) {
                *bit = name == "BitSet::set" || !*bit;
            }
            Some(Ok(Value::Null))
        }
        "BitSet::cardinality" => {
            if let Some(Value::Native(NativeValue::BitSet(rc))) = args.first() {
                let c = rc.borrow().bits.iter().filter(|&&b| b).count() as i32;
                return Some(Ok(Value::Int(c)));
            }
            Some(Ok(Value::Int(0)))
        }
        "BitSet::length" => {
            if let Some(Value::Native(NativeValue::BitSet(rc))) = args.first() {
                let st = rc.borrow();
                let len = st.bits.iter().rposition(|&b| b).map(|i| (i + 1) as i32).unwrap_or(0);
                return Some(Ok(Value::Int(len)));
            }
            Some(Ok(Value::Int(0)))
        }
        "BitSet::isEmpty" => {
            if let Some(Value::Native(NativeValue::BitSet(rc))) = args.first() {
                return Some(Ok(Value::Bool(!rc.borrow().bits.iter().any(|&b| b))));
            }
            Some(Ok(Value::Bool(true)))
        }
        "BitSet::and" | "BitSet::or" | "BitSet::xor" | "BitSet::andNot" => {
            if let (Some(Value::Native(NativeValue::BitSet(a))), Some(Value::Native(NativeValue::BitSet(b)))) =
                (args.first(), args.get(1))
            {
                let other = b.borrow().bits.clone();
                let mut st = a.borrow_mut();
                let max_len = st.bits.len().max(other.len());
                st.bits.resize(max_len, false);
                for i in 0..max_len {
                    let ob = other.get(i).copied().unwrap_or(false);
                    st.bits[i] = match name {
                        "BitSet::and" => st.bits[i] && ob,
                        "BitSet::or" => st.bits[i] || ob,
                        "BitSet::xor" => st.bits[i] ^ ob,
                        "BitSet::andNot" => st.bits[i] && !ob,
                        _ => st.bits[i],
                    };
                }
            }
            Some(Ok(Value::Null))
        }
        "BitSet::nextSetBit" => {
            if let Some(Value::Native(NativeValue::BitSet(rc))) = args.first() {
                let from = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
                if from < 0 {
                    let message = format!("fromIndex < 0: {from}");
                    let shown = format!("BitSet の範囲が正しくありません（{message}）");
                    let outcome = vm.raise_exception_jdk("IndexOutOfBoundsException", Some(message), shown, line);
                    return Some(outcome.map_or(Ok(Value::Null), Err));
                }
                let st = rc.borrow();
                for i in from as usize..st.bits.len() {
                    if st.bits[i] {
                        return Some(Ok(Value::Int(i as i32)));
                    }
                }
            }
            Some(Ok(Value::Int(-1)))
        }

        // ===== IntSummaryStatistics =====
        "IntSummaryStatistics::new" => Some(Ok(Value::Native(NativeValue::IntSummaryStatistics(
            Rc::new(RefCell::new(IntStatsState::default())),
        )))),
        "IntSummaryStatistics::accept" => {
            if let Some(Value::Native(NativeValue::IntSummaryStatistics(rc))) = args.first() {
                let v = args.get(1).and_then(|x| x.as_int()).unwrap_or(0);
                rc.borrow_mut().accept(i64::from(v));
            }
            Some(Ok(Value::Null))
        }
        "IntSummaryStatistics::combine" => {
            if let (
                Some(Value::Native(NativeValue::IntSummaryStatistics(a))),
                Some(Value::Native(NativeValue::IntSummaryStatistics(b))),
            ) = (args.first(), args.get(1))
            {
                let other = b.borrow().clone();
                a.borrow_mut().combine(&other);
            }
            Some(Ok(Value::Null))
        }
        "IntSummaryStatistics::getCount" => {
            if let Some(Value::Native(NativeValue::IntSummaryStatistics(rc))) = args.first() {
                return Some(Ok(Value::Long(rc.borrow().count as i64)));
            }
            Some(Ok(Value::Int(0)))
        }
        "IntSummaryStatistics::getSum" => {
            if let Some(Value::Native(NativeValue::IntSummaryStatistics(rc))) = args.first() {
                return Some(Ok(Value::Long(rc.borrow().sum)));
            }
            Some(Ok(Value::Int(0)))
        }
        "IntSummaryStatistics::getMin" => {
            if let Some(Value::Native(NativeValue::IntSummaryStatistics(rc))) = args.first() {
                return Some(Ok(Value::Int(rc.borrow().min as i32)));
            }
            Some(Ok(Value::Int(i32::MAX)))
        }
        "IntSummaryStatistics::getMax" => {
            if let Some(Value::Native(NativeValue::IntSummaryStatistics(rc))) = args.first() {
                return Some(Ok(Value::Int(rc.borrow().max as i32)));
            }
            Some(Ok(Value::Int(i32::MIN)))
        }
        "IntSummaryStatistics::getAverage" => {
            if let Some(Value::Native(NativeValue::IntSummaryStatistics(rc))) = args.first() {
                let st = rc.borrow();
                let avg = if st.count == 0 { 0.0 } else { st.sum as f64 / st.count as f64 };
                return Some(Ok(Value::Double(avg)));
            }
            Some(Ok(Value::Double(0.0)))
        }
        "LongSummaryStatistics::new" => {
            Some(Ok(Value::Native(NativeValue::LongSummaryStatistics(Rc::new(RefCell::new(IntStatsState::long()))))))
        }
        "LongStream::summaryStatistics" => {
            let mut st = IntStatsState::long();
            if let Some(Value::Stream(items)) = args.first() {
                items.iter().filter_map(Value::as_long).for_each(|n| st.accept(n));
            }
            Some(Ok(Value::Native(NativeValue::LongSummaryStatistics(Rc::new(RefCell::new(st))))))
        }
        _ if name.starts_with("LongSummaryStatistics::") => {
            let Some(Value::Native(NativeValue::LongSummaryStatistics(rc))) = args.first() else {
                return None;
            };
            let st = rc.borrow().clone();
            Some(Ok(match name.trim_start_matches("LongSummaryStatistics::") {
                "accept" => {
                    rc.borrow_mut().accept(args.get(1).and_then(Value::as_long).unwrap_or(0));
                    Value::Null
                }
                "combine" => {
                    if let Some(Value::Native(NativeValue::LongSummaryStatistics(other))) = args.get(1) {
                        let other = other.borrow().clone();
                        rc.borrow_mut().combine(&other);
                    }
                    Value::Null
                }
                "getCount" => Value::Long(st.count as i64),
                "getSum" => Value::Long(st.sum),
                "getMin" => Value::Long(st.min),
                "getMax" => Value::Long(st.max),
                _ => Value::Double(if st.count == 0 { 0.0 } else { st.sum as f64 / st.count as f64 }),
            }))
        }
        "DoubleStream::summaryStatistics" => {
            let mut st = DoubleStatsState::default();
            if let Some(Value::Stream(items)) = args.first() {
                for value in items.iter().filter_map(Value::as_double) {
                    st.accept(value);
                }
            }
            Some(Ok(Value::Native(NativeValue::DoubleSummaryStatistics(Rc::new(RefCell::new(st))))))
        }
        "Stream::summaryStatistics" => {
            let items = match args.first() {
                Some(Value::Stream(v)) => v.clone(),
                _ => Vec::new(),
            };
            let mut st = IntStatsState::default();
            for item in items {
                if let Some(n) = item.as_int() {
                    st.accept(i64::from(n));
                }
            }
            Some(Ok(Value::Native(NativeValue::IntSummaryStatistics(Rc::new(RefCell::new(st))))))
        }

        // ===== DoubleSummaryStatistics =====
        "DoubleSummaryStatistics::new" => Some(Ok(Value::Native(NativeValue::DoubleSummaryStatistics(
            Rc::new(RefCell::new(DoubleStatsState::default())),
        )))),
        "DoubleSummaryStatistics::accept" => {
            if let Some(Value::Native(NativeValue::DoubleSummaryStatistics(rc))) = args.first() {
                let v = match args.get(1) {
                    Some(Value::Double(d)) => *d,
                    Some(Value::Int(n)) => *n as f64,
                    _ => 0.0,
                };
                rc.borrow_mut().accept(v);
            }
            Some(Ok(Value::Null))
        }
        "DoubleSummaryStatistics::getCount" => {
            if let Some(Value::Native(NativeValue::DoubleSummaryStatistics(rc))) = args.first() {
                return Some(Ok(Value::Long(rc.borrow().count as i64)));
            }
            Some(Ok(Value::Int(0)))
        }
        "DoubleSummaryStatistics::getSum" => {
            if let Some(Value::Native(NativeValue::DoubleSummaryStatistics(rc))) = args.first() {
                return Some(Ok(Value::Double(rc.borrow().sum)));
            }
            Some(Ok(Value::Double(0.0)))
        }
        "DoubleSummaryStatistics::getMin" => {
            if let Some(Value::Native(NativeValue::DoubleSummaryStatistics(rc))) = args.first() {
                return Some(Ok(Value::Double(rc.borrow().min)));
            }
            Some(Ok(Value::Double(f64::INFINITY)))
        }
        "DoubleSummaryStatistics::getMax" => {
            if let Some(Value::Native(NativeValue::DoubleSummaryStatistics(rc))) = args.first() {
                return Some(Ok(Value::Double(rc.borrow().max)));
            }
            Some(Ok(Value::Double(f64::NEG_INFINITY)))
        }
        "DoubleSummaryStatistics::getAverage" => {
            if let Some(Value::Native(NativeValue::DoubleSummaryStatistics(rc))) = args.first() {
                let st = rc.borrow();
                let avg = if st.count == 0 { 0.0 } else { st.sum / st.count as f64 };
                return Some(Ok(Value::Double(avg)));
            }
            Some(Ok(Value::Double(0.0)))
        }

        // ===== OptionalInt / OptionalDouble =====
        "OptionalInt::of" => Some(Ok(Value::Native(NativeValue::OptionalInt(Some(
            args.first().and_then(|v| v.as_int()).unwrap_or(0),
        ))))),
        "OptionalInt::from" => Some(Ok(match args.first() {
            Some(Value::Optional(v)) => {
                Value::Native(NativeValue::OptionalInt(v.as_ref().and_then(|v| v.as_int())))
            }
            other => other.cloned().unwrap_or(Value::Null),
        })),
        "OptionalLong::from" => Some(Ok(match args.first() {
            Some(Value::Optional(v)) => {
                Value::Native(NativeValue::OptionalLong(v.as_ref().and_then(|v| v.as_long())))
            }
            other => other.cloned().unwrap_or(Value::Null),
        })),
        "OptionalDouble::from" => Some(Ok(match args.first() {
            Some(Value::Optional(v)) => Value::Native(NativeValue::OptionalDouble(match v.as_deref() {
                Some(Value::Double(d)) => Some(*d),
                Some(Value::Int(n)) => Some(f64::from(*n)),
                _ => None,
            })),
            other => other.cloned().unwrap_or(Value::Null),
        })),
        "OptionalInt::toOptional" => Some(Ok(match args.first() {
            Some(Value::Native(NativeValue::OptionalInt(n))) => Value::Optional(n.map(|n| Value::Int(n).into())),
            Some(Value::Native(NativeValue::OptionalLong(n))) => Value::Optional(n.map(|n| Value::Long(n).into())),
            Some(Value::Native(NativeValue::OptionalDouble(d))) => Value::Optional(d.map(|d| Value::Double(d).into())),
            other => other.cloned().unwrap_or(Value::Null),
        })),
        "Boxed::compareTo" => match (args.first(), args.get(1)) {
            (Some(Value::Null) | None, _) | (_, Some(Value::Null) | None) => {
                match vm.raise_exception_jdk(
                    "NullPointerException",
                    None,
                    "null に対して compareTo を呼び出しました（NullPointerException）".to_string(),
                    line,
                ) {
                    Some(o) => Some(Err(o)),
                    None => Some(Ok(Value::Null)),
                }
            }
            (Some(Value::Char(a)), Some(Value::Char(b))) => {
                Some(Ok(Value::Int(i32::from(*a) - i32::from(*b))))
            }
            (Some(a), Some(b)) => {
                Some(vm.natural_compare_result(a, b, line).map(Value::Int))
            }
        },
        "OptionalInt::empty" => Some(Ok(Value::Native(NativeValue::OptionalInt(None)))),
        "OptionalInt::isPresent" => Some(Ok(Value::Bool(matches!(
            args.first(),
            Some(Value::Native(NativeValue::OptionalInt(Some(_))))
        )))),
        "OptionalInt::isEmpty" => Some(Ok(Value::Bool(matches!(
            args.first(),
            Some(Value::Native(NativeValue::OptionalInt(None)))
        )))),
        "OptionalInt::getAsInt" => match args.first() {
            Some(Value::Native(NativeValue::OptionalInt(Some(n)))) => Some(Ok(Value::Int(*n))),
            _ => {
                if let Some(o) = vm.raise_exception_jdk("NoSuchElementException", Some("No value present".to_string()), "空の OptionalInt です".to_string(), line) {
                    return Some(Err(o));
                }
                Some(Ok(Value::Int(0)))
            }
        },
        "OptionalInt::orElse" => match args.first() {
            Some(Value::Native(NativeValue::OptionalInt(Some(n)))) => Some(Ok(Value::Int(*n))),
            _ => Some(Ok(Value::Int(args.get(1).and_then(|v| v.as_int()).unwrap_or(0)))),
        },
        "OptionalDouble::of" => {
            let d = match args.first() {
                Some(Value::Double(x)) => *x,
                Some(Value::Int(n)) => *n as f64,
                _ => 0.0,
            };
            Some(Ok(Value::Native(NativeValue::OptionalDouble(Some(d)))))
        }
        "OptionalDouble::empty" => Some(Ok(Value::Native(NativeValue::OptionalDouble(None)))),
        "OptionalDouble::isPresent" => Some(Ok(Value::Bool(matches!(
            args.first(),
            Some(Value::Native(NativeValue::OptionalDouble(Some(_))))
        )))),
        "OptionalDouble::isEmpty" => Some(Ok(Value::Bool(matches!(
            args.first(),
            Some(Value::Native(NativeValue::OptionalDouble(None)))
        )))),
        "OptionalDouble::getAsDouble" => match args.first() {
            Some(Value::Native(NativeValue::OptionalDouble(Some(d)))) => Some(Ok(Value::Double(*d))),
            _ => {
                if let Some(o) = vm.raise_exception_jdk("NoSuchElementException", Some("No value present".to_string()), "空の OptionalDouble です".to_string(), line) {
                    return Some(Err(o));
                }
                Some(Ok(Value::Double(0.0)))
            }
        },
        "OptionalDouble::orElse" => match args.first() {
            Some(Value::Native(NativeValue::OptionalDouble(Some(d)))) => Some(Ok(Value::Double(*d))),
            _ => {
                let def = match args.get(1) {
                    Some(Value::Double(x)) => *x,
                    Some(Value::Int(n)) => *n as f64,
                    _ => 0.0,
                };
                Some(Ok(Value::Double(def)))
            }
        },

        _ => None,
    }
}

/// 対話中の `Scanner` で、次の値の終わりがまだ入力されていないか
pub(crate) fn scanner_needs_input(st: &ScannerState, method: &str) -> bool {
    if st.source.is_none() || st.closed {
        return false;
    }
    match method {
        "nextLine" | "hasNextLine" | "findInLine" => !st.text[st.pos..].contains('\n'),
        _ if method.starts_with("next") || method.starts_with("hasNext") => {
            let (token, end) = token_at(st);
            token.is_none() || end >= st.text.len()
        }
        _ => false,
    }
}

/// 入力が足りないときのメッセージ。別の `Scanner` のせいで読めないなら、それも伝える
fn missing_input(vm: &Vm, args: &[Value], what: &str) -> String {
    let text = format!("Scanner に次の{what}がありません");
    let Some(Value::Native(NativeValue::Scanner(rc))) = args.first() else { return text };
    let st = rc.borrow();
    if !matches!(st.source, Some(crate::value::Source::StdIn)) || !st.text.is_empty() {
        return text;
    }
    if vm.stdin_closed {
        return text + "。System.in は、前に使ったものの close() で閉じられています";
    }
    if vm.has_read_stdin() {
        return text + "。残りの入力は、前に System.in を読んだものが先に読み込んでいます。Scanner は1つだけ作って、使い回してください";
    }
    text
}

fn peek_token(st: &ScannerState) -> Option<String> {
    token_at(st).0
}

fn next_token(st: &mut ScannerState) -> Option<String> {
    let (token, end) = token_at(st);
    st.pos = end;
    token
}

/// `1,000` のような桁区切りと全角の数字も、数として読む
fn scanner_number(token: &str) -> std::borrow::Cow<'_, str> {
    let token = crate::vm::ascii_digits(token);
    if !token.contains(',') {
        return token;
    }
    let digits = token.trim_start_matches(['+', '-']);
    let whole = &digits[..digits.find('.').unwrap_or(digits.len())];
    let mut groups = whole.split(',');
    let first = groups.next().unwrap_or_default();
    let is_digits = |g: &str| g.bytes().all(|b| b.is_ascii_digit());
    let is_grouped = (1..=3).contains(&first.len()) && !first.starts_with('0') && is_digits(first)
        && groups.all(|g| g.len() == 3 && is_digits(g));
    let has_extra = digits[whole.len()..].contains(',');
    if is_grouped && !has_extra { token.replace(',', "").into() } else { token }
}

/// 次の値と、その終わりの位置
fn token_at(st: &ScannerState) -> (Option<String>, usize) {
    let mut pos = st.pos;
    if pos >= st.text.len() {
        return (None, pos);
    }
    if let Some(delim) = &st.delimiter {
        use crate::stdlib_regex::find_delimiter;
        // 先頭の区切りを1つだけ読み飛ばす。区切りが続いていれば、その間は空の文字列になる
        if let Some((0, end)) = find_delimiter(delim, &st.text[pos..], 0) {
            pos += end;
        }
        let rest = &st.text[pos..];
        if rest.is_empty() {
            return (None, pos);
        }
        let next = find_delimiter(delim, rest, 0);
        let next = next.filter(|&(_, end)| end > 0).or_else(|| find_delimiter(delim, rest, 1).filter(|_| next.is_some()));
        let token = rest[..next.map_or(rest.len(), |(start, _)| start)].to_string();
        pos += token.len();
        return (Some(token), pos);
    }
    // 既定では、空白で区切る
    let rest = &st.text[pos..];
    pos += rest.len() - rest.trim_start().len();
    if pos >= st.text.len() {
        return (None, pos);
    }
    let rest = &st.text[pos..];
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    (Some(rest[..end].to_string()), pos + end)
}

fn extract_bytes(v: Option<&Value>) -> Vec<u8> {
    match v {
        Some(Value::Array(rc)) => rc
            .borrow()
            .iter()
            .map(|el| el.as_int().unwrap_or(0) as u8)
            .collect(),
        Some(Value::Str(s)) => s.as_bytes().to_vec(),
        _ => Vec::new(),
    }
}

fn base64_encode(input: &[u8], url_safe: bool, padding: bool) -> String {
    let table: &[u8; 64] = if url_safe {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
    } else {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
    };
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(table[((n >> 18) & 63) as usize] as char);
        out.push(table[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(table[((n >> 6) & 63) as usize] as char);
        } else if padding {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(table[(n & 63) as usize] as char);
        } else if padding {
            out.push('=');
        }
    }
    out
}

fn base64_decode(input: &str, url_safe: bool) -> Result<Vec<u8>, String> {
    let mut buf = Vec::with_capacity(input.len() * 3 / 4);
    let mut vals = Vec::with_capacity(4);
    for b in input.bytes() {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' if !url_safe => 62,
            b'/' if !url_safe => 63,
            b'-' if url_safe => 62,
            b'_' if url_safe => 63,
            _ => return Err(format!("不正な Base64 文字です: '{}'", b as char)),
        };
        vals.push(v);
        if vals.len() == 4 {
            buf.push((vals[0] << 2) | (vals[1] >> 4));
            buf.push((vals[1] << 4) | (vals[2] >> 2));
            buf.push((vals[2] << 6) | vals[3]);
            vals.clear();
        }
    }
    if vals.len() == 2 {
        buf.push((vals[0] << 2) | (vals[1] >> 4));
    } else if vals.len() == 3 {
        buf.push((vals[0] << 2) | (vals[1] >> 4));
        buf.push((vals[1] << 4) | (vals[2] >> 2));
    }
    Ok(buf)
}
