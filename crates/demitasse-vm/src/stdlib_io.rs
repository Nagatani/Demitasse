use crate::charset::{Decoder, NamedBy};
use crate::value::{ByteInState, Fields, NativeValue, Source, StringReaderState, Value};
use crate::vm::{Vm, VmOutcome};
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) fn dispatch_io(
    vm: &mut Vm,
    name: &str,
    args: &[Value],
    line: u32,
) -> Option<Result<Value, VmOutcome>> {
    match name {
        // ===== Charset / StandardCharsets =====
        "Charset::const" | "Charset::forName" => {
            if matches!(args.first(), Some(Value::Null)) {
                let message = "Null charset name".to_string();
                return Some(vm.raise_exception("IllegalArgumentException", message, line).map_or(Ok(Value::Null), Err));
            }
            let charset = vm.charset_arg(args.first(), NamedBy::ForName, line);
            Some(charset.map(|c| Value::Native(NativeValue::Charset(c.name().to_string()))))
        }
        "Charset::defaultCharset" => Some(Ok(Value::Native(NativeValue::Charset("UTF-8".to_string())))),
        "Charset::name" => {
            if let Some(Value::Native(NativeValue::Charset(cs))) = args.first() {
                return Some(Ok(Value::str(cs.clone())));
            }
            Some(Ok(Value::str("UTF-8".to_string())))
        }

        "StringReader::new" => match args.first() {
            Some(Value::Str(text)) => {
                let mut state = StringReaderState::default();
                state.chars = text.encode_utf16().collect();
                Some(Ok(Value::Native(NativeValue::StringReader(Rc::new(RefCell::new(state))))))
            }
            _ => Some(vm.reject_null(&Value::Null, "Reader のコンストラクタ", line).map(|()| Value::Null)),
        },
        "InputStreamReader::new" => {
            let Some(source) = args.first().and_then(source_of) else {
                return Some(vm.reject_null(&Value::Null, "Reader のコンストラクタ", line).map(|()| Value::Null));
            };
            let charset = match vm.charset_arg(args.get(1), NamedBy::Other, line) {
                Ok(charset) => charset,
                Err(o) => return Some(Err(o)),
            };
            let state = StringReaderState::reading(source, Decoder::new(charset));
            Some(Ok(Value::Native(NativeValue::StringReader(Rc::new(RefCell::new(state))))))
        }
        "BufferedReader::new" => match args.first() {
            Some(Value::Native(NativeValue::StringReader(rc) | NativeValue::BufferedReader(rc))) => {
                rc.borrow_mut().buffers = true;
                Some(Ok(Value::Native(NativeValue::BufferedReader(rc.clone()))))
            }
            _ => Some(vm.reject_null(&Value::Null, "BufferedReader のコンストラクタ", line).map(|()| Value::Null)),
        },
        _ if ["Reader::", "StringReader::", "InputStreamReader::", "BufferedReader::"].iter().any(|p| name.starts_with(p)) => {
            let Some(Value::Native(NativeValue::StringReader(rc) | NativeValue::BufferedReader(rc))) = args.first() else { return None };
            let rc = rc.clone();
            read_text(vm, name.rsplit("::").next().unwrap_or_default(), &rc, args, line)
        }

        // ===== ByteArrayInputStream =====
        "ByteArrayInputStream::new" => {
            let bytes: Vec<u8> = match args.first() {
                Some(Value::Array(rc)) => rc
                    .borrow()
                    .iter()
                    .map(|v| v.as_int().unwrap_or(0) as u8)
                    .collect(),
                _ => Vec::new(),
            };
            Some(Ok(Value::Native(NativeValue::ByteArrayInputStream(Rc::new(
                RefCell::new(ByteInState { bytes, pos: 0, mark: 0 }),
            )))))
        }
        _ if name.starts_with("ByteArrayInputStream::") || name.starts_with("InputStream::") => {
            read_bytes(vm, name.rsplit("::").next().unwrap_or_default(), args, line)
        }

        _ => None,
    }
}

/// `Scanner` などに渡した入力元。`null` なら `None`
pub(crate) fn source_of(value: &Value) -> Option<Source> {
    match value {
        Value::Native(NativeValue::StdIn) => Some(Source::StdIn),
        Value::Native(NativeValue::ByteArrayInputStream(rc)) => Some(Source::Bytes(rc.clone())),
        Value::Native(NativeValue::StringReader(rc) | NativeValue::BufferedReader(rc)) => Some(Source::Reader(rc.clone())),
        _ => None,
    }
}

impl StringReaderState {
    pub(crate) fn reading(source: Source, decoder: Decoder) -> Self {
        Self { source: Some(source), decoder, ..Self::default() }
    }
}

/// 1行を取り出す。入力の終わりなら `None`
pub(crate) fn next_line(st: &mut StringReaderState) -> Option<String> {
    if st.pos >= st.chars.len() {
        return None;
    }
    let rest = &st.chars[st.pos..];
    let len = rest.iter().position(|c| matches!(char::from_u32(u32::from(*c)), Some('\n' | '\r'))).unwrap_or(rest.len());
    let line = String::from_utf16_lossy(&rest[..len]);
    let is_crlf = rest[len..].starts_with(&[13, 10]);
    st.pos = (st.pos + len + if is_crlf { 2 } else { 1 }).min(st.chars.len());
    Some(line)
}

/// `read(array, off, len)` で読む範囲。配列からはみ出すなら `None`
fn read_range(array: &Fields, args: &[Value]) -> Option<(usize, usize)> {
    let size = array.borrow().len();
    let int = |i: usize| args.get(i).and_then(Value::as_int);
    let (off, len) = match int(2).zip(int(3)) {
        Some((off, len)) => (usize::try_from(off).ok()?, usize::try_from(len).ok()?),
        None => (0, size),
    };
    (off.checked_add(len)? <= size).then_some((off, len))
}

fn read_text(
    vm: &mut Vm,
    method: &str,
    rc: &Rc<RefCell<StringReaderState>>,
    args: &[Value],
    line: u32,
) -> Option<Result<Value, VmOutcome>> {
    let mut st = rc.borrow_mut();
    if st.closed && method != "close" {
        drop(st);
        let raised = if method == "lines" {
            vm.raise_exception("UncheckedIOException", "java.io.IOException: Stream closed".to_string(), line)
        } else {
            vm.raise_exception("IOException", "Stream closed".to_string(), line)
        };
        return Some(raised.map_or(Ok(Value::Null), Err));
    }
    let left = st.chars.len() - st.pos;
    Some(Ok(match method {
        "read" => match args.get(1) {
            Some(Value::Array(array)) => {
                let Some((off, len)) = read_range(array, args) else { return Some(out_of_range(vm, line)) };
                let count = len.min(left);
                let mut items = array.borrow_mut();
                for i in 0..count {
                    items[off + i] = Value::Char(st.chars[st.pos + i]);
                }
                st.pos += count;
                Value::Int(if count == 0 && len > 0 { -1 } else { count as i32 })
            }
            Some(Value::Null) => {
                drop(st);
                return Some(vm.reject_null(&Value::Null, "read", line).map(|()| Value::Null));
            }
            _ if left == 0 => Value::Int(-1),
            _ => {
                st.pos += 1;
                Value::Int(i32::from(st.chars[st.pos - 1]))
            }
        },
        "readLine" => next_line(&mut st).map_or(Value::Null, Value::str),
        "lines" => Value::Stream(std::iter::from_fn(|| next_line(&mut st).map(Value::str)).collect()),
        "readAllLines" => Value::new_list(std::iter::from_fn(|| next_line(&mut st).map(Value::str)).collect()),
        "readAllAsString" => {
            let text = String::from_utf16_lossy(&st.chars[st.pos..]);
            st.pos = st.chars.len();
            Value::str(text)
        }
        "ready" => Value::Bool(match &st.source {
            None => true,
            Some(Source::StdIn) => left > 0 || vm.waiting_bytes() > 0,
            Some(Source::Bytes(input)) => left > 0 || input.borrow().pos < input.borrow().bytes.len(),
            Some(Source::Reader(_)) => left > 0,
        }),
        "mark" => {
            st.mark = Some(st.pos);
            Value::Null
        }
        "reset" if st.mark.is_none() && st.source.is_some() => {
            drop(st);
            return Some(vm.raise_exception("IOException", "Stream not marked".to_string(), line).map_or(Ok(Value::Null), Err));
        }
        "reset" => {
            st.pos = st.mark.unwrap_or(0);
            Value::Null
        }
        "markSupported" => Value::Bool(true),
        "skip" => {
            let count = args.get(1).and_then(Value::as_long).unwrap_or(0).clamp(0, left as i64);
            st.pos += count as usize;
            Value::Long(count)
        }
        "close" => {
            st.closed = true;
            let source = st.source.clone();
            drop(st);
            vm.close_source(source);
            Value::Null
        }
        _ => return None,
    }))
}

fn out_of_range(vm: &mut Vm, line: u32) -> Result<Value, VmOutcome> {
    let shown = "読み込む範囲が、配列の長さを超えています（IndexOutOfBoundsException）".to_string();
    vm.raise_exception_jdk("IndexOutOfBoundsException", None, shown, line).map_or(Ok(Value::Null), Err)
}

fn read_bytes(vm: &mut Vm, method: &str, args: &[Value], line: u32) -> Option<Result<Value, VmOutcome>> {
    let signed = |bytes: Vec<u8>| Value::new_array(bytes.into_iter().map(|b| Value::Int(i32::from(b as i8))).collect());
    let source = match args.first() {
        Some(Value::Native(NativeValue::ByteArrayInputStream(rc))) => Some(rc.clone()),
        Some(Value::Native(NativeValue::StdIn)) => None,
        _ => return None,
    };
    if source.is_none() && vm.stdin_closed && !matches!(method, "close" | "mark" | "markSupported") {
        return Some(vm.raise_exception("IOException", "Stream closed".to_string(), line).map_or(Ok(Value::Null), Err));
    }
    let left = match &source {
        Some(rc) => rc.borrow().bytes.len() - rc.borrow().pos,
        None => vm.waiting_bytes(),
    };
    let take = |vm: &mut Vm, count: usize| -> Vec<u8> {
        match &source {
            Some(rc) => {
                let mut st = rc.borrow_mut();
                let start = st.pos;
                st.pos += count.min(left);
                st.bytes[start..st.pos].to_vec()
            }
            None => vm.take_stdin(count),
        }
    };
    Some(Ok(match method {
        "read" => match args.get(1) {
            Some(Value::Array(array)) => {
                let Some((off, len)) = read_range(array, args) else { return Some(out_of_range(vm, line)) };
                let bytes = take(vm, len);
                let mut items = array.borrow_mut();
                for (i, b) in bytes.iter().enumerate() {
                    items[off + i] = Value::Int(i32::from(*b as i8));
                }
                Value::Int(if bytes.is_empty() && len > 0 { -1 } else { bytes.len() as i32 })
            }
            Some(Value::Null) => return Some(vm.reject_null(&Value::Null, "read", line).map(|()| Value::Null)),
            _ => Value::Int(take(vm, 1).first().map_or(-1, |&b| i32::from(b))),
        },
        "available" => Value::Int(left as i32),
        "readAllBytes" => signed(take(vm, left)),
        "readNBytes" => signed(take(vm, args.get(1).and_then(Value::as_int).unwrap_or(0).max(0) as usize)),
        "skip" => {
            let count = args.get(1).and_then(Value::as_long).unwrap_or(0).clamp(0, left as i64);
            take(vm, count as usize);
            Value::Long(count)
        }
        "mark" | "reset" => {
            if let Some(rc) = &source {
                let mut st = rc.borrow_mut();
                if method == "mark" {
                    st.mark = st.pos;
                } else {
                    st.pos = st.mark;
                }
            }
            Value::Null
        }
        "markSupported" => Value::Bool(true),
        "close" => {
            vm.stdin_closed |= source.is_none();
            Value::Null
        }
        _ => return None,
    }))
}
