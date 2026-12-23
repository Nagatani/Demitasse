use crate::value::{ByteInState, NativeValue, StringReaderState, Value};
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

        // ===== StringReader =====
        "StringReader::new" => {
            let live = matches!(args.first(), Some(Value::Native(NativeValue::StdIn)));
            let s = if live { vm.take_typed_input() } else { args.first().map(|v| vm.format_value(v)).unwrap_or_default() };
            let st = StringReaderState {
                chars: s.chars().collect(),
                pos: 0,
                live,
            };
            Some(Ok(Value::Native(NativeValue::StringReader(Rc::new(RefCell::new(st))))))
        }
        "StringReader::read" => {
            if let Some(Value::Native(NativeValue::StringReader(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if st.pos < st.chars.len() {
                    let ch = st.chars[st.pos];
                    st.pos += 1;
                    return Some(Ok(Value::Int(ch as i32)));
                }
            }
            Some(Ok(Value::Int(-1)))
        }
        "StringReader::close" => Some(Ok(Value::Null)),

        // ===== BufferedReader =====
        "BufferedReader::new" => {
            let reader_rc = match args.first() {
                Some(Value::Native(NativeValue::StringReader(rc))) => rc.clone(),
                Some(Value::Str(s)) => Rc::new(RefCell::new(StringReaderState {
                    chars: s.chars().collect(),
                    pos: 0,
                    live: false,
                })),
                _ => Rc::new(RefCell::new(StringReaderState {
                    chars: Vec::new(),
                    pos: 0,
                    live: false,
                })),
            };
            Some(Ok(Value::Native(NativeValue::BufferedReader(reader_rc))))
        }
        "BufferedReader::read" => {
            if let Some(Value::Native(NativeValue::BufferedReader(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if st.pos < st.chars.len() {
                    let ch = st.chars[st.pos];
                    st.pos += 1;
                    return Some(Ok(Value::Int(ch as i32)));
                }
            }
            Some(Ok(Value::Int(-1)))
        }
        "BufferedReader::readLine" => {
            if let Some(Value::Native(NativeValue::BufferedReader(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if st.pos >= st.chars.len() {
                    return Some(Ok(Value::Null));
                }
                let mut out = String::new();
                while st.pos < st.chars.len() {
                    let ch = st.chars[st.pos];
                    st.pos += 1;
                    if ch == '\n' {
                        break;
                    }
                    if ch == '\r' {
                        if st.pos < st.chars.len() && st.chars[st.pos] == '\n' {
                            st.pos += 1;
                        }
                        break;
                    }
                    out.push(ch);
                }
                return Some(Ok(Value::str(out)));
            }
            Some(Ok(Value::Null))
        }
        "BufferedReader::lines" => {
            if let Some(Value::Native(NativeValue::BufferedReader(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                let mut lines = Vec::new();
                while st.pos < st.chars.len() {
                    let mut out = String::new();
                    while st.pos < st.chars.len() {
                        let ch = st.chars[st.pos];
                        st.pos += 1;
                        if ch == '\n' {
                            break;
                        }
                        if ch == '\r' {
                            if st.pos < st.chars.len() && st.chars[st.pos] == '\n' {
                                st.pos += 1;
                            }
                            break;
                        }
                        out.push(ch);
                    }
                    lines.push(Value::str(out));
                }
                return Some(Ok(Value::Stream(lines)));
            }
            Some(Ok(Value::Stream(Vec::new())))
        }
        "BufferedReader::close" => Some(Ok(Value::Null)),

        // ===== StringWriter =====
        "StringWriter::new" => Some(Ok(Value::Native(NativeValue::StringWriter(Rc::new(
            RefCell::new(String::new()),
        ))))),
        "StringWriter::write" => {
            if let Some(Value::Native(NativeValue::StringWriter(rc))) = args.first() {
                match args.get(1) {
                    Some(Value::Int(ch)) => {
                        if let Some(c) = char::from_u32(*ch as u32) {
                            rc.borrow_mut().push(c);
                        }
                    }
                    Some(other) => rc.borrow_mut().push_str(&vm.format_value(other)),
                    None => {}
                }
            }
            Some(Ok(Value::Null))
        }
        "StringWriter::append" => {
            if let Some(Value::Native(NativeValue::StringWriter(rc))) = args.first() {
                if let Some(other) = args.get(1) {
                    rc.borrow_mut().push_str(&vm.format_value(other));
                }
                return Some(Ok(args[0].clone()));
            }
            Some(Ok(Value::Null))
        }
        "StringWriter::flush" | "StringWriter::close" => Some(Ok(Value::Null)),

        // ===== PrintWriter =====
        "PrintWriter::new" => {
            let buf = match args.first() {
                Some(Value::Native(NativeValue::StringWriter(rc))) => rc.clone(),
                _ => Rc::new(RefCell::new(String::new())),
            };
            Some(Ok(Value::Native(NativeValue::PrintWriter(buf))))
        }
        "PrintWriter::toStdout" => {
            let auto_flush = matches!(args.first(), Some(Value::Bool(true)));
            Some(Ok(Value::Native(NativeValue::StdoutWriter { buffer: Default::default(), auto_flush })))
        }
        "PrintWriter::print" | "PrintWriter::println" | "PrintWriter::write" | "PrintWriter::printf"
        | "PrintWriter::format" | "PrintWriter::flush" | "PrintWriter::close" => {
            let method = &name["PrintWriter::".len()..];
            let mut text = match (method, args.get(1)) {
                ("printf" | "format", Some(format)) => {
                    let format = vm.format_value(format);
                    let values = match vm.printf_args(&args[2..], line) {
                        Ok(values) => values,
                        Err(o) => return Some(Err(o)),
                    };
                    match crate::vm::format_java_printf(&format, &values, &vm.locale, |v| vm.format_value(v)) {
                        Ok(text) => text,
                        Err((_, ex_type, message)) => {
                            return Some(vm.raise_exception(ex_type, message, line).map_or(Ok(Value::Null), Err));
                        }
                    }
                }
                ("write", Some(Value::Int(unit))) => String::from_utf16_lossy(&[*unit as u16]),
                (_, Some(v)) => vm.format_value(v),
                _ => String::new(),
            };
            if method == "println" {
                text.push('\n');
            }
            match args.first() {
                Some(Value::Native(NativeValue::PrintWriter(buffer))) => buffer.borrow_mut().push_str(&text),
                Some(Value::Native(NativeValue::StdoutWriter { buffer, auto_flush })) => {
                    buffer.borrow_mut().push_str(&text);
                    let flushes = matches!(method, "flush" | "close")
                        || (*auto_flush && matches!(method, "println" | "printf" | "format"));
                    if flushes {
                        let text = std::mem::take(&mut *buffer.borrow_mut());
                        if let Some(o) = vm.append_output(&text, false, line) {
                            return Some(Err(o));
                        }
                    }
                }
                _ => {}
            }
            Some(Ok(args.first().cloned().unwrap_or(Value::Null)))
        }

        // ===== ByteArrayInputStream =====
        "ByteArrayInputStream::new" => {
            let bytes = match args.first() {
                Some(Value::Array(rc)) => rc
                    .borrow()
                    .iter()
                    .map(|v| v.as_int().unwrap_or(0) as u8)
                    .collect(),
                _ => Vec::new(),
            };
            Some(Ok(Value::Native(NativeValue::ByteArrayInputStream(Rc::new(
                RefCell::new(ByteInState { bytes, pos: 0 }),
            )))))
        }
        "ByteArrayInputStream::read" => {
            if let Some(Value::Native(NativeValue::ByteArrayInputStream(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if st.pos < st.bytes.len() {
                    let b = st.bytes[st.pos];
                    st.pos += 1;
                    return Some(Ok(Value::Int(b as i32)));
                }
            }
            Some(Ok(Value::Int(-1)))
        }
        "ByteArrayInputStream::available" => {
            if let Some(Value::Native(NativeValue::ByteArrayInputStream(rc))) = args.first() {
                let st = rc.borrow();
                return Some(Ok(Value::Int((st.bytes.len() - st.pos) as i32)));
            }
            Some(Ok(Value::Int(0)))
        }
        "ByteArrayInputStream::readAllBytes" => {
            if let Some(Value::Native(NativeValue::ByteArrayInputStream(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                let rest: Vec<Value> = st.bytes[st.pos..]
                    .iter()
                    .map(|&b| Value::Int(b as i8 as i32))
                    .collect();
                st.pos = st.bytes.len();
                return Some(Ok(Value::new_array(rest)));
            }
            Some(Ok(Value::new_array(Vec::new())))
        }
        "ByteArrayInputStream::reset" => {
            if let Some(Value::Native(NativeValue::ByteArrayInputStream(rc))) = args.first() {
                rc.borrow_mut().pos = 0;
            }
            Some(Ok(Value::Null))
        }
        "ByteArrayInputStream::close" => Some(Ok(Value::Null)),

        // ===== ByteArrayOutputStream =====
        "ByteArrayOutputStream::new" => Some(Ok(Value::Native(NativeValue::ByteArrayOutputStream(
            Rc::new(RefCell::new(Vec::new())),
        )))),
        "ByteArrayOutputStream::write" => {
            if let Some(Value::Native(NativeValue::ByteArrayOutputStream(rc))) = args.first() {
                match args.get(1) {
                    Some(Value::Int(b)) => rc.borrow_mut().push(*b as u8),
                    Some(Value::Array(arr)) => {
                        let mut out = rc.borrow_mut();
                        for el in arr.borrow().iter() {
                            out.push(el.as_int().unwrap_or(0) as u8);
                        }
                    }
                    _ => {}
                }
            }
            Some(Ok(Value::Null))
        }
        "ByteArrayOutputStream::toByteArray" => {
            if let Some(Value::Native(NativeValue::ByteArrayOutputStream(rc))) = args.first() {
                let vals: Vec<Value> = rc
                    .borrow()
                    .iter()
                    .map(|&b| Value::Int(b as i8 as i32))
                    .collect();
                return Some(Ok(Value::new_array(vals)));
            }
            Some(Ok(Value::new_array(Vec::new())))
        }
        "ByteArrayOutputStream::size" => {
            if let Some(Value::Native(NativeValue::ByteArrayOutputStream(rc))) = args.first() {
                return Some(Ok(Value::Int(rc.borrow().len() as i32)));
            }
            Some(Ok(Value::Int(0)))
        }
        "ByteArrayOutputStream::reset" => {
            if let Some(Value::Native(NativeValue::ByteArrayOutputStream(rc))) = args.first() {
                rc.borrow_mut().clear();
            }
            Some(Ok(Value::Null))
        }
        "ByteArrayOutputStream::toString" => {
            if let Some(Value::Native(NativeValue::ByteArrayOutputStream(rc))) = args.first() {
                return Some(Ok(Value::str(String::from_utf8_lossy(&rc.borrow()).into_owned())));
            }
            Some(Ok(Value::str(String::new())))
        }
        "ByteArrayOutputStream::close" => Some(Ok(Value::Null)),

        _ => None,
    }
}
