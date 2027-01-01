//! `java.io` の、読み書きのクラスのメソッド。

use super::*;

use BuiltinClass::{
    BufferedInputStream, BufferedReader, BufferedWriter, ByteArrayInputStream, ByteArrayOutputStream, FileInputStream, FileOutputStream,
    FileReader, FileWriter, InputStream, OutputStream, PrintStream, PrintWriter,
    Reader, StringReader, StringWriter, Writer,
};

/// 仮想ファイルの表を持つ、`files.java` のクラス
pub(super) const FILE_STORE: &str = "__ExtraFileStore";

/// 文字かバイトを読み書きするクラスか
pub(super) fn is_stream(bc: BuiltinClass) -> bool {
    is_abstract(bc) || bc.parent().is_some_and(is_abstract)
}

pub(super) fn is_abstract(bc: BuiltinClass) -> bool {
    matches!(bc, Reader | Writer | InputStream | OutputStream)
}

/// メソッドの戻り値の型と、投げることのある検査例外の有無。なければ `None`
pub(super) fn method_of(bc: BuiltinClass, method: &str, args: usize) -> Option<(Type, bool)> {
    let is_writer = bc == Writer || bc.parent() == Some(Writer);
    let is_output = bc == OutputStream || bc.parent() == Some(OutputStream);
    let is_reader = bc == Reader || bc.parent() == Some(Reader);
    let is_input = bc == InputStream || bc.parent() == Some(InputStream);
    let is_print = matches!(bc, PrintWriter | PrintStream);
    let own = Type::Builtin(bc);
    let bytes = Type::Array(ElemType::Int, 1);
    let ty = match method {
        "print" if is_print && args == 1 => Type::Void,
        "println" if is_print && args <= 1 => Type::Void,
        "printf" | "format" if is_print && args > 0 => own,
        "checkError" if is_print => Type::Boolean,
        "write" | "flush" | "close" if is_writer || is_output => Type::Void,
        "append" if is_writer || bc == PrintStream => own,
        "newLine" if bc == BufferedWriter => Type::Void,
        "getBuffer" if bc == StringWriter => Type::StringBuilder,
        "size" if bc == ByteArrayOutputStream => Type::Int,
        "reset" | "writeTo" if bc == ByteArrayOutputStream => Type::Void,
        "writeBytes" if matches!(bc, ByteArrayOutputStream | PrintStream) => Type::Void,
        "toByteArray" if bc == ByteArrayOutputStream => bytes,
        "toString" if bc == ByteArrayOutputStream => Type::String,
        "readLine" if bc == BufferedReader => Type::String,
        "lines" if bc == BufferedReader => Type::Stream(ElemType::String),
        "readAllLines" if is_reader => Type::List(ElemType::String),
        "readAllAsString" if is_reader => Type::String,
        "ready" | "markSupported" if is_reader => Type::Boolean,
        "markSupported" if is_input => Type::Boolean,
        "read" if is_reader || is_input => Type::Int,
        "skip" if is_reader || is_input => Type::Long,
        "mark" | "reset" | "close" if is_reader || is_input => Type::Void,
        "available" if is_input => Type::Int,
        "readAllBytes" if is_input => bytes,
        "readNBytes" if is_input && args == 1 => bytes,
        _ => return None,
    };
    let throws = match bc {
        PrintWriter => false,
        // `write(byte[])` だけは、親クラスのメソッド
        PrintStream => method == "write" && args == 1,
        StringWriter => method == "close",
        ByteArrayOutputStream => matches!(method, "close" | "writeTo") || (method == "write" && args == 1),
        ByteArrayInputStream => method == "close" || (method == "read" && args == 1),
        StringReader => method != "close",
        InputStream | FileInputStream | BufferedInputStream => !matches!(method, "mark" | "markSupported"),
        _ => !matches!(method, "lines" | "markSupported"),
    };
    Some((ty, throws))
}

/// ファイルを読み書きするクラスは、VM では、メモリーを読み書きするクラスと同じもの
fn vm_class(bc: BuiltinClass) -> &'static str {
    match bc {
        FileReader => "InputStreamReader",
        FileWriter => "OutputStreamWriter",
        FileInputStream | BufferedInputStream => "InputStream",
        FileOutputStream => "OutputStream",
        _ => bc.display_name(),
    }
}

impl Analyzer {
    /// `new FileReader("a.txt")` などを、仮想ファイルを開く `files.java` のメソッドの呼び出しに直す
    pub(super) fn analyze_file_open(&mut self, bc: BuiltinClass, args: &[Expr], typed: &[TypedExpr], span: Span) -> Option<TypedExpr> {
        let is_file = |names: &[&str]| match typed.first()?.ty {
            Type::Class(cid) => names.contains(&self.classes[cid as usize].name.as_str()).then_some(()),
            _ => None,
        };
        let method = match bc {
            FileReader => "reader",
            FileWriter => "writer",
            FileInputStream => "input",
            FileOutputStream => "output",
            PrintWriter | PrintStream if is_file(&["File"]).is_some() || typed.first().is_some_and(|a| a.ty == Type::String) => {
                if bc == PrintWriter { "printWriter" } else { "printStream" }
            }
            BuiltinClass::Scanner if is_file(&["File", "Path"]).is_some() => "scanner",
            _ => return None,
        };
        let reported = self.diagnostics.len();
        self.check_exception_args(bc.display_name(), typed, span);
        if self.diagnostics.len() > reported {
            return Some(error_typed_expr(span.line));
        }
        let target = Some(Box::new(Expr { kind: ExprKind::Ident(FILE_STORE.to_string()), span }));
        let opened = self.analyze_expr(&Expr { kind: ExprKind::MethodCall { target, name: method.to_string(), args: args.to_vec() }, span });
        Some(if opened.ty == Type::Error { opened } else { TypedExpr { ty: Type::Builtin(bc), ..opened } })
    }

    /// `args` の先頭は、呼び出す対象
    pub(super) fn analyze_stream_call(
        &mut self,
        bc: BuiltinClass,
        method: &str,
        mut args: Vec<TypedExpr>,
        raw_args: &[Expr],
        span: Span,
    ) -> TypedExpr {
        let line = span.line;
        let Some((ty, throws)) = method_of(bc, method, raw_args.len()) else {
            self.error(format!("{} 型にメソッド '.{method}' は存在しません", bc.display_name()), span);
            return error_typed_expr(line);
        };
        // `write(int)` は、検査例外を投げない
        let is_int_write = method == "write" && args.get(1).is_some_and(|a| matches!(a.ty, Type::Int | Type::Char));
        if throws && !(is_int_write && matches!(bc, PrintStream | ByteArrayOutputStream)) {
            self.check_thrown_exception("IOException", span);
        }
        if method == "toString" && args.get(1).is_some_and(|a| a.ty == Type::String) {
            self.check_thrown_exception("UnsupportedEncodingException", span);
        }
        match method {
            "printf" | "format" => self.mark_small_args(&mut args, 1),
            "print" | "println" => {
                if let [only] = raw_args {
                    self.check_overload_target(only, method, span);
                }
                if let Some(value) = args.pop_if(|_| !raw_args.is_empty()) {
                    if value.ty == Type::Void {
                        self.error(format!("{}.{method} の引数に void 型の式は渡せません", bc.display_name()), raw_args[0].span);
                    }
                    let is_chars = value.ty == Type::Array(ElemType::Char, 1);
                    args.push(if is_chars {
                        let kind = TypedExprKind::CallNative { name: "String::fromBytesOrChars".to_string(), args: vec![value] };
                        TypedExpr { kind, ty: Type::String, line }
                    } else {
                        value
                    });
                }
            }
            _ => {}
        }
        let kind = TypedExprKind::CallNative { name: format!("{}::{method}", vm_class(bc)), args };
        TypedExpr { kind, ty, line }
    }

    /// `e.printStackTrace(new PrintWriter(writer))` を、`println(e)` に直す（`at …` の行は表示しない）
    pub(super) fn analyze_stack_trace_output(&mut self, exception: &Expr, output: &Expr, span: Span) -> Option<TypedExpr> {
        let reported = self.diagnostics.len();
        let types = (self.analyze_expr(exception).ty, self.analyze_expr(output).ty);
        self.diagnostics.truncate(reported);
        let (thrown, Type::Builtin(PrintWriter | PrintStream)) = types else { return None };
        if !self.is_throwable_type(thrown) {
            return None;
        }
        let target = Some(Box::new(output.clone()));
        let kind = ExprKind::MethodCall { target, name: "println".to_string(), args: vec![exception.clone()] };
        Some(self.analyze_expr(&Expr { kind, span }))
    }
}
