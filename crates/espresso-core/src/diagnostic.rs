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
}

impl Diagnostic {
    pub fn new(kind: DiagnosticKind, message: impl Into<String>, span: Span) -> Self {
        Self {
            kind,
            message: message.into(),
            span,
        }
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
        format!(
            r#"{{"kind":"{}","label":"{}","line":{},"column":{},"message":"{}"}}"#,
            self.kind.code(),
            escape_json(self.kind.label()),
            self.span.line,
            self.span.column,
            escape_json(&self.message),
        )
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.span.line > 0 {
            write!(
                f,
                "[{}] {}行目 {}列目: {}",
                self.kind.label(),
                self.span.line,
                self.span.column,
                self.message
            )
        } else {
            write!(f, "[{}] {}", self.kind.label(), self.message)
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
