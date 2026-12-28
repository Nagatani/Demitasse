use std::fmt;

use crate::span::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticKind {
    Lex,
    Parse,
    Type,
    Runtime,
}

impl DiagnosticKind {
    pub fn label(self) -> &'static str {
        match self {
            DiagnosticKind::Lex => "字句エラー",
            DiagnosticKind::Parse => "構文エラー",
            DiagnosticKind::Type => "型エラー",
            DiagnosticKind::Runtime => "実行時エラー",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            DiagnosticKind::Lex => "lex",
            DiagnosticKind::Parse => "parse",
            DiagnosticKind::Type => "type",
            DiagnosticKind::Runtime => "runtime",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub kind: DiagnosticKind,
    pub message: String,
    pub span: Span,
    pub file: Option<String>,
    pub exception: Option<String>,
}

impl Diagnostic {
    pub fn new(kind: DiagnosticKind, message: impl Into<String>, span: Span) -> Self {
        Self {
            kind,
            message: message.into(),
            span,
            file: None,
            exception: None,
        }
    }

    pub fn with_file(mut self, file: impl Into<String>) -> Self {
        if self.file.is_none() {
            self.file = Some(file.into());
        }
        self
    }

    /// 行番号に入れておいた番号（[`crate::span::mark_file`]）を、ファイル名に戻す
    ///
    /// Java で書いた標準ライブラリの中なら、それを呼んだ、利用者のコードの行にする。`callers` は、呼び出し元の行
    pub fn resolve_file(mut self, files: &[String], mut callers: impl Iterator<Item = u32>) -> Self {
        let is_library = |line: u32| crate::span::split_line(line).0 > files.len();
        if is_library(self.span.line) {
            self.span.line = callers.find(|line| !is_library(*line)).unwrap_or(self.span.line);
        }
        let (number, line) = crate::span::split_line(self.span.line);
        self.span.line = line;
        match number {
            0 => self,
            n if n <= files.len() => self.with_file(files[n - 1].clone()),
            // Java で書いた標準ライブラリの中の行番号は、見せても意味がない
            _ => {
                self.span.line = 0;
                self
            }
        }
    }

    pub fn with_exception(mut self, exception: impl Into<String>) -> Self {
        if self.exception.is_none() {
            self.exception = Some(exception.into());
        }
        self
    }

    pub fn lex(message: impl Into<String>, span: Span) -> Self {
        Self::new(DiagnosticKind::Lex, message, span)
    }

    pub fn parse(message: impl Into<String>, span: Span) -> Self {
        Self::new(DiagnosticKind::Parse, message, span)
    }

    pub fn type_err(message: impl Into<String>, span: Span) -> Self {
        Self::new(DiagnosticKind::Type, message, span)
    }

    pub fn runtime(message: impl Into<String>, line: u32) -> Self {
        Self::new(DiagnosticKind::Runtime, message, Span::new(0, 0, line, 1))
    }

    pub fn to_json(&self) -> String {
        let file_json = match &self.file {
            Some(f) => format!(r#""{}""#, escape_json(f)),
            None => "null".to_string(),
        };
        let exc_json = match &self.exception {
            Some(e) => format!(r#""{}""#, escape_json(e)),
            None => "null".to_string(),
        };
        format!(
            r#"{{"kind":"{}","label":"{}","file":{},"line":{},"column":{},"message":"{}","exception":{}}}"#,
            self.kind.code(),
            escape_json(self.kind.label()),
            file_json,
            self.span.line,
            self.span.column,
            escape_json(&self.message),
            exc_json,
        )
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let file_prefix = match &self.file {
            Some(name) => format!("{}: ", name),
            None => String::new(),
        };
        if self.span.line > 0 {
            write!(
                f,
                "[{}] {}{}行目 {}列目: {}",
                self.kind.label(),
                file_prefix,
                self.span.line,
                self.span.column,
                self.message
            )
        } else {
            write!(f, "[{}] {}{}", self.kind.label(), file_prefix, self.message)
        }
    }
}

pub fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}
