use crate::value::{ByteInState, Fields, NativeValue, StringReaderState, Value};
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
            let cs = args.first().map(|v| vm.format_value(v)).unwrap_or_else(|| "UTF-8".to_string());
            Some(Ok(Value::Native(NativeValue::Charset(cs))))
        }
        "Charset::defaultCharset" => Some(Ok(Value::Native(NativeValue::Charset("UTF-8".to_string())))),
        "Charset::name" => {
            if let Some(Value::Native(NativeValue::Charset(cs))) = args.first() {
                return Some(Ok(Value::str(cs.clone())));
            }
            Some(Ok(Value::str("UTF-8".to_string())))
        }

        "StringReader::new" | "InputStreamReader::new" => {
            let live = matches!(args.first(), Some(Value::Native(NativeValue::StdIn))) && !vm.has_given_input();
            let text = match vm.stream_text(args.first()) {
                Some(text) => text,
                None => match args.first() {
                    Some(Value::Str(s)) => s.to_string(),
                    _ => return Some(vm.reject_null(&Value::Null, "Reader のコンストラクタ", line).map(|()| Value::Null)),
                },
            };
            let state = StringReaderState { chars: text.chars().collect(), pos: 0, live, mark: 0, closed: false };
            Some(Ok(Value::Native(NativeValue::StringReader(Rc::new(RefCell::new(state))))))
        }
        "BufferedReader::new" => match args.first() {
            Some(Value::Native(NativeValue::StringReader(rc) | NativeValue::BufferedReader(rc))) => {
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

/// 1行を取り出す。入力の終わりなら `None`
fn next_line(st: &mut StringReaderState) -> Option<String> {
    if st.pos >= st.chars.len() {
        return None;
    }
    let rest = &st.chars[st.pos..];
    let len = rest.iter().position(|c| matches!(c, '\n' | '\r')).unwrap_or(rest.len());
    let line = rest[..len].iter().collect();
    let is_crlf = rest.get(len) == Some(&'\r') && rest.get(len + 1) == Some(&'\n');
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
                    items[off + i] = Value::Char(st.chars[st.pos + i] as u16);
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
                Value::Int(st.chars[st.pos - 1] as i32)
            }
        },
        "readLine" => next_line(&mut st).map_or(Value::Null, Value::str),
        "lines" => Value::Stream(std::iter::from_fn(|| next_line(&mut st).map(Value::str)).collect()),
        "readAllLines" => Value::new_list(std::iter::from_fn(|| next_line(&mut st).map(Value::str)).collect()),
        "readAllAsString" => {
            let text: String = st.chars[st.pos..].iter().collect();
            st.pos = st.chars.len();
            Value::str(text)
        }
        "ready" => Value::Bool(left > 0 || !st.live),
        "mark" => {
            st.mark = st.pos;
            Value::Null
        }
        "reset" => {
            st.pos = st.mark;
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
            None => (0..count.min(left)).filter_map(|_| vm.read_stdin_byte()).collect(),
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
        "close" => Value::Null,
        _ => return None,
    }))
}
