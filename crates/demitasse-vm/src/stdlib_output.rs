//! `PrintStream`・`PrintWriter`・`BufferedWriter` などの、出力のクラス。
//!
//! 出力先（`Sink`）をつなげて表す。JDK と同じところに文字をためるので、`flush()` を忘れると出力されない。

use crate::charset::{Charset, NamedBy};
use crate::value::{NativeValue, Value};
use crate::vm::{Vm, VmOutcome};
use demitasse_core::types::BuiltinClass;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// `BufferedWriter` などが、書き出さずにためておく大きさ（JDK の既定の値）
const BUFFER_SIZE: usize = 8192;

/// 文字やバイトの行き先
#[derive(Debug, Clone)]
pub enum Sink {
    Stdout,
    Stderr,
    Text(Rc<RefCell<String>>),
    Bytes(Rc<RefCell<Vec<u8>>>),
    Output(Rc<Output>),
}

/// ほかの出力先を包む、出力のクラス
#[derive(Debug)]
pub struct Output {
    pub class: BuiltinClass,
    sink: Sink,
    buffer: RefCell<Vec<u8>>,
    /// ためている量。`BufferedWriter` は文字（UTF-16）、ほかはバイトで数える
    used: Cell<usize>,
    /// ためられる量。0 なら、ためずに書き出す
    capacity: usize,
    auto_flush: bool,
    closed: Cell<bool>,
    /// 文字をバイトにするときの文字コード
    charset: Charset,
    /// 文字を書いたことがあるか。`UTF-16` は、先頭にだけ印を付ける
    started: Cell<bool>,
}

/// 元の `System.out` と `System.err`
pub(crate) fn standard_streams() -> [Rc<Output>; 2] {
    [Sink::Stdout, Sink::Stderr].map(|sink| Output::new(BuiltinClass::PrintStream, sink, 0, true))
}

impl Output {
    fn new(class: BuiltinClass, sink: Sink, capacity: usize, auto_flush: bool) -> Rc<Self> {
        Self::encoding(class, sink, capacity, auto_flush, Charset::Utf8)
    }

    fn encoding(class: BuiltinClass, sink: Sink, capacity: usize, auto_flush: bool, charset: Charset) -> Rc<Self> {
        Rc::new(Self {
            class,
            sink,
            buffer: RefCell::default(),
            used: Cell::new(0),
            capacity,
            auto_flush,
            closed: Cell::new(false),
            charset,
            started: Cell::new(false),
        })
    }

    /// UTF-8 の `text` を、この出力先の文字コードにする
    fn encode(&self, text: Vec<u8>) -> Vec<u8> {
        if self.charset == Charset::Utf8 || text.is_empty() {
            return text;
        }
        let is_start = !self.started.replace(true);
        self.charset.encode(&String::from_utf8_lossy(&text), is_start)
    }
}

fn sink_of(value: Option<&Value>) -> Option<Sink> {
    Some(match value? {
        Value::Native(NativeValue::Output(o)) => Sink::Output(o.clone()),
        Value::Native(NativeValue::StringWriter(text)) => Sink::Text(text.clone()),
        Value::Native(NativeValue::ByteArrayOutputStream(bytes)) => Sink::Bytes(bytes.clone()),
        _ => return None,
    })
}

fn is_byte_stream(sink: &Sink) -> bool {
    match sink {
        Sink::Stdout | Sink::Stderr | Sink::Bytes(_) => true,
        Sink::Text(_) => false,
        Sink::Output(o) => matches!(o.class, BuiltinClass::PrintStream | BuiltinClass::BufferedOutputStream),
    }
}

/// `off` から `len` 個。範囲の外なら `None`
fn part<T: Clone>(items: &[T], range: Option<(i32, i32)>) -> Option<Vec<T>> {
    let Some((off, len)) = range else { return Some(items.to_vec()) };
    let start = usize::try_from(off).ok()?;
    let end = start.checked_add(usize::try_from(len).ok()?)?;
    items.get(start..end).map(<[T]>::to_vec)
}

impl Vm {
    /// `System.out` か `System.err`
    fn standard_stream(&self, to_stderr: bool) -> Value {
        let slot = usize::from(to_stderr);
        let output = self.replaced_streams[slot].as_ref().unwrap_or(&self.standard_streams[slot]);
        Value::Native(NativeValue::Output(output.clone()))
    }

    /// `System.setOut` で変えた出力先に書く
    pub(crate) fn print_to(&mut self, output: &Rc<Output>, text: &str, line: u32) -> Result<(), VmOutcome> {
        let bytes = output.encode(text.as_bytes().to_vec());
        self.write_output(output, &bytes, line)?;
        if output.auto_flush && text.contains('\n') {
            self.flush_output(output, line)?;
        }
        Ok(())
    }

    fn write_sink(&mut self, sink: &Sink, bytes: &[u8], line: u32) -> Result<(), VmOutcome> {
        match sink {
            Sink::Stdout | Sink::Stderr => {
                let text = String::from_utf8_lossy(bytes);
                return self.append_standard(&text, matches!(sink, Sink::Stderr), line).map_or(Ok(()), Err);
            }
            Sink::Text(text) => text.borrow_mut().push_str(&String::from_utf8_lossy(bytes)),
            Sink::Bytes(out) => out.borrow_mut().extend_from_slice(bytes),
            Sink::Output(o) => return self.write_output(o, bytes, line),
        }
        Ok(())
    }

    fn write_output(&mut self, o: &Rc<Output>, bytes: &[u8], line: u32) -> Result<(), VmOutcome> {
        if o.closed.get() {
            return Ok(());
        }
        if o.capacity == 0 {
            return self.write_sink(&o.sink, bytes, line);
        }
        if o.class == BuiltinClass::BufferedOutputStream {
            if o.used.get() + bytes.len() > o.capacity {
                self.drain_output(o, line)?;
            }
            if bytes.len() >= o.capacity {
                return self.write_sink(&o.sink, bytes, line);
            }
            o.buffer.borrow_mut().extend_from_slice(bytes);
            o.used.set(o.used.get() + bytes.len());
            return Ok(());
        }
        let counts_chars = o.class == BuiltinClass::BufferedWriter;
        for c in String::from_utf8_lossy(bytes).chars() {
            let size = match o.charset {
                _ if counts_chars => c.len_utf16(),
                Charset::Utf8 => c.len_utf8(),
                Charset::Ascii | Charset::Latin1 => 1,
                Charset::Utf16 | Charset::Utf16Be | Charset::Utf16Le => c.len_utf16() * 2,
            };
            // 変換した文字が入りきらなければ、先に書き出す
            if !counts_chars && o.used.get() + size > o.capacity {
                self.drain_output(o, line)?;
            }
            o.buffer.borrow_mut().extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            o.used.set(o.used.get() + size);
            if counts_chars && o.used.get() >= o.capacity {
                self.drain_output(o, line)?;
            }
        }
        Ok(())
    }

    /// たまっている分を、次の出力先に渡す
    fn drain_output(&mut self, o: &Rc<Output>, line: u32) -> Result<(), VmOutcome> {
        let bytes = std::mem::take(&mut *o.buffer.borrow_mut());
        let bytes = if o.class == BuiltinClass::OutputStreamWriter { o.encode(bytes) } else { bytes };
        o.used.set(0);
        if bytes.is_empty() { Ok(()) } else { self.write_sink(&o.sink, &bytes, line) }
    }

    fn flush_output(&mut self, o: &Rc<Output>, line: u32) -> Result<(), VmOutcome> {
        self.drain_output(o, line)?;
        match &o.sink {
            Sink::Output(next) => self.flush_output(next, line),
            Sink::Stdout | Sink::Stderr => self.append_standard("", matches!(o.sink, Sink::Stderr), line).map_or(Ok(()), Err),
            _ => Ok(()),
        }
    }

    /// `PrintStream.write(int)`。標準出力に書いた1バイトは、改行か、次の `print` などまで表示されない
    fn write_byte(&mut self, o: &Rc<Output>, byte: u8, line: u32) -> Result<(), VmOutcome> {
        let slot = match &o.sink {
            Sink::Stdout => 0,
            Sink::Stderr => 1,
            Sink::Output(next) if next.class == BuiltinClass::PrintStream => return self.write_byte(next, byte, line),
            _ => return self.write_output(o, &[byte], line),
        };
        if self.pending_bytes[slot].len() >= BUFFER_SIZE {
            self.flush_output(o, line)?;
        }
        self.pending_bytes[slot].push(byte);
        if byte == b'\n' { self.flush_output(o, line) } else { Ok(()) }
    }

    fn close_output(&mut self, o: &Rc<Output>, line: u32) -> Result<(), VmOutcome> {
        if o.closed.get() {
            return Ok(());
        }
        self.flush_output(o, line)?;
        o.closed.set(true);
        match &o.sink {
            Sink::Stdout | Sink::Stderr => self.closed_streams[usize::from(matches!(o.sink, Sink::Stderr))] = true,
            Sink::Output(next) => self.close_output(next, line)?,
            _ => {}
        }
        Ok(())
    }

    fn new_output(&mut self, class: &str, args: &[Value], line: u32) -> Result<Value, VmOutcome> {
        let Some(sink) = sink_of(args.first()) else {
            return Err(self.raise_and_stop("NullPointerException", None, format!("null を {class} に渡しました（NullPointerException）"), line));
        };
        let auto_flush = matches!(args.get(1), Some(Value::Bool(true)));
        let named = match class {
            "OutputStreamWriter" => args.get(1),
            "PrintStream" | "PrintWriter" => args.get(2),
            _ => None,
        };
        let charset = self.charset_arg(named, NamedBy::Other, line)?;
        let wrap = |class, sink, capacity| Output::new(class, sink, capacity, auto_flush);
        let output = match class {
            "PrintStream" => Output::encoding(BuiltinClass::PrintStream, sink, 0, auto_flush, charset),
            // バイトの出力先なら、JDK の中で BufferedWriter と OutputStreamWriter を使う
            "PrintWriter" if is_byte_stream(&sink) => {
                let encoder = Output::encoding(BuiltinClass::OutputStreamWriter, sink, BUFFER_SIZE, auto_flush, charset);
                let buffered = wrap(BuiltinClass::BufferedWriter, Sink::Output(encoder), BUFFER_SIZE);
                wrap(BuiltinClass::PrintWriter, Sink::Output(buffered), 0)
            }
            "PrintWriter" => wrap(BuiltinClass::PrintWriter, sink, 0),
            "OutputStreamWriter" => Output::encoding(BuiltinClass::OutputStreamWriter, sink, BUFFER_SIZE, auto_flush, charset),
            _ => {
                let class = BuiltinClass::from_name(class).unwrap_or(BuiltinClass::BufferedWriter);
                let capacity = match args.get(1) {
                    Some(Value::Int(n)) if *n <= 0 => {
                        let message = "Buffer size <= 0".to_string();
                        return self.raise_exception("IllegalArgumentException", message, line).map_or(Ok(Value::Null), Err);
                    }
                    Some(Value::Int(n)) => *n as usize,
                    _ => BUFFER_SIZE,
                };
                wrap(class, sink, capacity)
            }
        };
        Ok(Value::Native(NativeValue::Output(output)))
    }

    /// `write`・`append` で書く内容。範囲が正しくなければ `None`
    fn written_bytes(&mut self, method: &str, is_bytes: bool, args: &[Value], line: u32) -> Result<Option<Vec<u8>>, VmOutcome> {
        let int = |i: usize| args.get(i).and_then(Value::as_int);
        let range = int(1).zip(int(2));
        let text = |units: Option<Vec<u16>>| units.map(|u| String::from_utf16_lossy(&u).into_bytes());
        Ok(match args.first() {
            Some(Value::Int(b)) if is_bytes => Some(vec![*b as u8]),
            Some(Value::Char(c)) if is_bytes && method == "write" => Some(vec![*c as u8]),
            Some(Value::Int(unit)) => text(Some(vec![*unit as u16])),
            Some(Value::Array(items)) => {
                let items = items.borrow();
                let chars: Vec<u16> = items.iter().filter_map(|v| if let Value::Char(c) = v { Some(*c) } else { None }).collect();
                if !is_bytes || (!items.is_empty() && chars.len() == items.len()) {
                    text(part(&chars, range))
                } else {
                    let bytes: Vec<u8> = items.iter().map(|v| v.as_int().unwrap_or(0) as u8).collect();
                    part(&bytes, range)
                }
            }
            Some(value) => {
                let shown = self.format_element_with_tostring(value, line)?;
                // `append(text, start, end)` は、終わりの位置を渡す
                let range = range.map(|(from, n)| if method == "append" { (from, n - from) } else { (from, n) });
                match range {
                    Some(_) => text(part(&shown.encode_utf16().collect::<Vec<_>>(), range)),
                    None => Some(shown.into_bytes()),
                }
            }
            None => Some(Vec::new()),
        })
    }

    fn call_output(&mut self, method: &str, args: &[Value], line: u32) -> Option<Result<Value, VmOutcome>> {
        let receiver = args.first()?;
        let sink = sink_of(Some(receiver))?;
        let output = if let Sink::Output(o) = &sink { Some(o.clone()) } else { None };
        let class = output.as_ref().map(|o| o.class);
        let is_bytes = is_byte_stream(&sink);
        let is_open = output.as_ref().is_none_or(|o| !o.closed.get());
        let mut run = || -> Result<Value, VmOutcome> {
            let is_checked = matches!(class, Some(BuiltinClass::BufferedWriter | BuiltinClass::OutputStreamWriter));
            if !is_open && is_checked && method != "close" {
                return self.raise_exception("IOException", "Stream closed".to_string(), line).map_or(Ok(Value::Null), Err);
            }
            let bytes = match method {
                "flush" => {
                    if let Some(o) = &output {
                        self.flush_output(o, line)?;
                    }
                    return Ok(Value::Null);
                }
                "close" => {
                    if let Some(o) = &output {
                        self.close_output(o, line)?;
                    }
                    return Ok(Value::Null);
                }
                "checkError" => {
                    if let Some(o) = &output {
                        self.flush_output(o, line)?;
                    }
                    return Ok(Value::Bool(!is_open));
                }
                "newLine" => vec![b'\n'],
                "printf" | "format" => {
                    let format = args.get(1).unwrap_or(&Value::Null);
                    if matches!(format, Value::Null) {
                        return self.reject_null(format, "printf の書式", line).map(|()| Value::Null);
                    }
                    let format = self.format_value(format);
                    let values = match &args[2..] {
                        [Value::Array(items)] => items.borrow().clone(),
                        rest => rest.to_vec(),
                    };
                    let values = self.printf_args(&format, &values, line)?;
                    match crate::vm::format_java_printf(&format, &values, &self.locale, |v| self.format_value(v)) {
                        Ok(text) => text.into_bytes(),
                        Err((partial, class, message)) => {
                            self.write_sink(&sink, partial.as_bytes(), line)?;
                            return self.raise_exception(class, message, line).map_or(Ok(Value::Null), Err);
                        }
                    }
                }
                "print" | "println" => {
                    let mut text = match args.get(1) {
                        Some(value) => self.format_element_with_tostring(value, line)?,
                        None => String::new(),
                    };
                    if method == "println" {
                        text.push('\n');
                    }
                    text.into_bytes()
                }
                _ => {
                    if let (false, Some(Value::Null)) = (method == "append", args.get(1)) {
                        return self.reject_null(&Value::Null, "write", line).map(|()| Value::Null);
                    }
                    match self.written_bytes(method, is_bytes, &args[1..], line)? {
                        Some(bytes) => bytes,
                        None => {
                            let shown = "書き出す範囲が、長さを超えています（IndexOutOfBoundsException）".to_string();
                            return self.raise_exception_jdk("IndexOutOfBoundsException", None, shown, line).map_or(Ok(Value::Null), Err);
                        }
                    }
                }
            };
            let bytes = match &output {
                Some(o) if class == Some(BuiltinClass::PrintStream) && !method.starts_with("write") => o.encode(bytes),
                Some(o) if class == Some(BuiltinClass::PrintStream) && matches!(args[1..], [Value::Int(_) | Value::Char(_)]) => {
                    self.write_byte(o, bytes[0], line)?;
                    return Ok(receiver.clone());
                }
                _ => bytes,
            };
            self.write_sink(&sink, &bytes, line)?;
            if let Some(o) = output.as_ref().filter(|o| o.auto_flush) {
                let flushes = match class {
                    Some(BuiltinClass::PrintStream) => bytes.contains(&b'\n') || (method == "write" && args.len() != 2),
                    _ => matches!(method, "println" | "printf" | "format"),
                };
                if flushes {
                    self.flush_output(o, line)?;
                }
            }
            Ok(receiver.clone())
        };
        Some(run())
    }
}

pub(crate) fn dispatch_output(vm: &mut Vm, name: &str, args: &[Value], line: u32) -> Option<Result<Value, VmOutcome>> {
    let (class, method) = name.split_once("::")?;
    match (class, method) {
        ("System", "out" | "err") if vm.null_streams[usize::from(method == "err")] => Some(Ok(Value::Null)),
        ("System", "out" | "err") => Some(Ok(vm.standard_stream(method == "err"))),
        ("System", "setOut" | "setErr") => {
            let slot = usize::from(method == "setErr");
            vm.null_streams[slot] = matches!(args.first(), Some(Value::Null));
            vm.replaced_streams[slot] = match args.first() {
                Some(Value::Native(NativeValue::Output(o))) if !Rc::ptr_eq(o, &vm.standard_streams[slot]) => Some(o.clone()),
                // 元の `System.out` に戻した
                _ => None,
            };
            Some(Ok(Value::Null))
        }
        ("StringWriter", "new") => Some(Ok(Value::Native(NativeValue::StringWriter(Rc::default())))),
        ("ByteArrayOutputStream", "new") => Some(Ok(Value::Native(NativeValue::ByteArrayOutputStream(Rc::default())))),
        ("PrintWriter" | "PrintStream" | "BufferedWriter" | "OutputStreamWriter" | "BufferedOutputStream", "new") => {
            Some(vm.new_output(class, args, line))
        }
        ("StringWriter", "getBuffer") => match args.first() {
            Some(Value::Native(NativeValue::StringWriter(text))) => Some(Ok(Value::StringBuilder(text.clone()))),
            _ => None,
        },
        ("ByteArrayOutputStream", "size" | "reset" | "toByteArray" | "toString" | "writeTo") => {
            let Some(Value::Native(NativeValue::ByteArrayOutputStream(bytes))) = args.first() else { return None };
            Some(Ok(match method {
                "size" => Value::Int(bytes.borrow().len() as i32),
                "reset" => {
                    bytes.borrow_mut().clear();
                    Value::Null
                }
                "toByteArray" => Value::new_array(bytes.borrow().iter().map(|&b| Value::Int(i32::from(b as i8))).collect()),
                "toString" => match vm.charset_arg(args.get(1), NamedBy::Other, line) {
                    Ok(charset) => Value::str(charset.decode(&bytes.borrow())),
                    Err(o) => return Some(Err(o)),
                },
                _ => {
                    let bytes = bytes.borrow().clone();
                    let Some(sink) = sink_of(args.get(1)) else {
                        return Some(vm.reject_null(&Value::Null, "writeTo", line).map(|()| Value::Null));
                    };
                    if let Err(o) = vm.write_sink(&sink, &bytes, line) {
                        return Some(Err(o));
                    }
                    Value::Null
                }
            }))
        }
        (
            "Writer" | "OutputStream" | "StringWriter" | "ByteArrayOutputStream" | "PrintWriter" | "PrintStream" | "BufferedWriter"
            | "OutputStreamWriter" | "BufferedOutputStream",
            _,
        ) => vm.call_output(method, args, line),
        _ => None,
    }
}
