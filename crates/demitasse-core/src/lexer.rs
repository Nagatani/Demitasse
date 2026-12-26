use crate::diagnostic::Diagnostic;
use crate::span::Span;

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Literals
    IntLit(i32),
    LongLit(i64),
    FloatLit(f32),
    DoubleLit(f64),
    CharLit(u16),
    StringLit(String),
    Ident(String),

    // Keywords
    KwInt,
    KwLong,
    KwShort,
    KwByte,
    KwDouble,
    KwFloat,
    KwChar,
    KwBoolean,
    KwVoid,
    KwVar,
    KwFinal,
    KwTrue,
    KwFalse,
    KwNull,
    KwIf,
    KwElse,
    KwSwitch,
    KwCase,
    KwDefault,
    KwFor,
    KwWhile,
    KwDo,
    KwBreak,
    KwContinue,
    KwReturn,
    KwTry,
    KwCatch,
    KwFinally,
    KwThrow,
    KwThrows,
    KwInstanceof,
    KwNew,
    KwClass,
    KwInterface,
    KwRecord,
    KwEnum,
    KwExtends,
    KwImplements,
    KwAbstract,
    KwSealed,
    KwPermits,
    KwThis,
    KwSuper,
    KwPublic,
    KwPrivate,
    KwProtected,
    KwStatic,
    KwPackage,
    KwImport,

    // Operators
    Plus,         // +
    Minus,        // -
    Star,         // *
    Slash,        // /
    Percent,      // %
    PlusPlus,     // ++
    MinusMinus,   // --
    Eq,           // =
    PlusEq,       // +=
    MinusEq,      // -=
    StarEq,       // *=
    SlashEq,      // /=
    PercentEq,    // %=
    AmpEq,        // &=
    PipeEq,       // |=
    CaretEq,      // ^=
    EqEq,         // ==
    BangEq,       // !=
    Lt,           // <
    LtEq,         // <=
    Gt,           // >
    GtEq,         // >=
    AmpAmp,       // &&
    PipePipe,     // ||
    Amp,          // &
    Pipe,         // |
    Caret,        // ^
    Tilde,        // ~
    Bang,         // !
    Question,     // ?
    Colon,        // :
    ColonColon,   // ::
    Arrow,        // ->

    // Delimiters
    LParen,       // (
    RParen,       // )
    LBrace,       // {
    RBrace,       // }
    LBracket,     // [
    RBracket,     // ]
    Semicolon,    // ;
    Comma,        // ,
    Dot,          // .
    At,           // @

    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

pub struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: u32,
    column: u32,
    /// 直前のトークンが、単項の `-` なら true
    after_unary_minus: bool,
    diagnostics: Vec<Diagnostic>,
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            line: 1,
            column: 1,
            after_unary_minus: false,
            diagnostics: Vec::new(),
        }
    }

    pub fn tokenize(mut self) -> Result<Vec<Token>, Vec<Diagnostic>> {
        let mut tokens = Vec::new();
        loop {
            self.skip_whitespace_and_comments();
            if self.is_eof() {
                tokens.push(Token {
                    kind: TokenKind::Eof,
                    span: Span::new(self.pos, self.pos, self.line, self.column),
                });
                break;
            }
            self.after_unary_minus = match tokens.as_slice() {
                [.., before, minus] => {
                    minus.kind == TokenKind::Minus
                        && !matches!(
                            before.kind,
                            TokenKind::Ident(_)
                                | TokenKind::IntLit(_)
                                | TokenKind::LongLit(_)
                                | TokenKind::DoubleLit(_)
                                | TokenKind::FloatLit(_)
                                | TokenKind::CharLit(_)
                                | TokenKind::StringLit(_)
                                | TokenKind::RParen
                                | TokenKind::RBracket
                                | TokenKind::PlusPlus
                                | TokenKind::MinusMinus
                        )
                }
                _ => false,
            };
            if let Some(tok) = self.next_token() {
                tokens.push(tok);
            }
        }
        if self.diagnostics.is_empty() {
            Ok(tokens)
        } else {
            Err(self.diagnostics)
        }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek_char(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn peek_byte(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_byte_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn advance_char(&mut self) -> Option<char> {
        let ch = self.peek_char()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(ch)
    }

    fn skip_whitespace_and_comments(&mut self) {
        loop {
            while let Some(ch) = self.peek_char() {
                if matches!(ch, ' ' | '\t' | '\r' | '\n' | '\x0C') {
                    self.advance_char();
                } else {
                    break;
                }
            }
            // Line comment //
            if self.peek_byte() == Some(b'/') && self.peek_byte_at(1) == Some(b'/') {
                while let Some(ch) = self.advance_char() {
                    if ch == '\n' {
                        break;
                    }
                }
                continue;
            }
            // Block comment /* ... */
            if self.peek_byte() == Some(b'/') && self.peek_byte_at(1) == Some(b'*') {
                let start = self.pos;
                let line = self.line;
                let col = self.column;
                self.advance_char();
                self.advance_char();
                let mut closed = false;
                while !self.is_eof() {
                    if self.peek_byte() == Some(b'*') && self.peek_byte_at(1) == Some(b'/') {
                        self.advance_char();
                        self.advance_char();
                        closed = true;
                        break;
                    }
                    self.advance_char();
                }
                if !closed {
                    self.diagnostics.push(Diagnostic::lex(
                        "ブロックコメント '/*' が閉じられていません",
                        Span::new(start, self.pos, line, col),
                    ));
                    return;
                }
                continue;
            }
            break;
        }
    }

    fn next_token(&mut self) -> Option<Token> {
        let start = self.pos;
        let line = self.line;
        let col = self.column;
        let ch = self.peek_char()?;

        if ch == '"' {
            return self.lex_string();
        }
        if ch == '\'' {
            return self.lex_char();
        }
        if ch.is_ascii_digit() || (ch == '.' && self.peek_byte_at(1).is_some_and(|b| b.is_ascii_digit())) {
            return self.lex_number();
        }
        if ch.is_alphabetic() || ch == '_' || ch == '$' || self.peek_unicode_escape().is_some() {
            return Some(self.lex_ident_or_keyword());
        }

        self.advance_char();
        let kind = match ch {
            '(' => TokenKind::LParen,
            ')' => TokenKind::RParen,
            '{' => TokenKind::LBrace,
            '}' => TokenKind::RBrace,
            '[' => TokenKind::LBracket,
            ']' => TokenKind::RBracket,
            ';' => TokenKind::Semicolon,
            ',' => TokenKind::Comma,
            '.' => TokenKind::Dot,
            '@' => TokenKind::At,
            '?' => TokenKind::Question,
            ':' => {
                if self.peek_byte() == Some(b':') {
                    self.advance_char();
                    TokenKind::ColonColon
                } else {
                    TokenKind::Colon
                }
            }
            '+' => {
                if self.peek_byte() == Some(b'+') {
                    self.advance_char();
                    TokenKind::PlusPlus
                } else if self.peek_byte() == Some(b'=') {
                    self.advance_char();
                    TokenKind::PlusEq
                } else {
                    TokenKind::Plus
                }
            }
            '-' => {
                if self.peek_byte() == Some(b'-') {
                    self.advance_char();
                    TokenKind::MinusMinus
                } else if self.peek_byte() == Some(b'=') {
                    self.advance_char();
                    TokenKind::MinusEq
                } else if self.peek_byte() == Some(b'>') {
                    self.advance_char();
                    TokenKind::Arrow
                } else {
                    TokenKind::Minus
                }
            }
            '*' => {
                if self.peek_byte() == Some(b'=') {
                    self.advance_char();
                    TokenKind::StarEq
                } else {
                    TokenKind::Star
                }
            }
            '/' => {
                if self.peek_byte() == Some(b'=') {
                    self.advance_char();
                    TokenKind::SlashEq
                } else {
                    TokenKind::Slash
                }
            }
            '%' => {
                if self.peek_byte() == Some(b'=') {
                    self.advance_char();
                    TokenKind::PercentEq
                } else {
                    TokenKind::Percent
                }
            }
            '=' => {
                if self.peek_byte() == Some(b'=') {
                    self.advance_char();
                    TokenKind::EqEq
                } else {
                    TokenKind::Eq
                }
            }
            '!' => {
                if self.peek_byte() == Some(b'=') {
                    self.advance_char();
                    TokenKind::BangEq
                } else {
                    TokenKind::Bang
                }
            }
            '<' => {
                if self.peek_byte() == Some(b'=') {
                    self.advance_char();
                    TokenKind::LtEq
                } else {
                    TokenKind::Lt
                }
            }
            '>' => {
                if self.peek_byte() == Some(b'=') {
                    self.advance_char();
                    TokenKind::GtEq
                } else {
                    TokenKind::Gt
                }
            }
            '&' => {
                if self.peek_byte() == Some(b'&') {
                    self.advance_char();
                    TokenKind::AmpAmp
                } else if self.peek_byte() == Some(b'=') {
                    self.advance_char();
                    TokenKind::AmpEq
                } else {
                    TokenKind::Amp
                }
            }
            '|' => {
                if self.peek_byte() == Some(b'|') {
                    self.advance_char();
                    TokenKind::PipePipe
                } else if self.peek_byte() == Some(b'=') {
                    self.advance_char();
                    TokenKind::PipeEq
                } else {
                    TokenKind::Pipe
                }
            }
            '^' => {
                if self.peek_byte() == Some(b'=') {
                    self.advance_char();
                    TokenKind::CaretEq
                } else {
                    TokenKind::Caret
                }
            }
            '~' => TokenKind::Tilde,
            '\u{3000}' => {
                self.diagnostics.push(Diagnostic::lex(
                    "全角スペース（'　'）が含まれています。半角スペースに修正してください",
                    Span::new(start, self.pos, line, col),
                ));
                return None;
            }
            _ => {
                self.diagnostics.push(Diagnostic::lex(
                    format!("認識できない文字 '{}' があります", ch),
                    Span::new(start, self.pos, line, col),
                ));
                return None;
            }
        };

        Some(Token {
            kind,
            span: Span::new(start, self.pos, line, col),
        })
    }

    fn lex_string(&mut self) -> Option<Token> {
        let start = self.pos;
        let line = self.line;
        let col = self.column;
        // Text block: """ ... """
        if self.peek_byte() == Some(b'"')
            && self.peek_byte_at(1) == Some(b'"')
            && self.peek_byte_at(2) == Some(b'"')
        {
            return self.lex_text_block();
        }
        self.advance_char(); // opening '"'
        let mut value = String::new();
        while let Some(ch) = self.peek_char() {
            if ch == '"' {
                self.advance_char();
                return Some(Token {
                    kind: TokenKind::StringLit(value),
                    span: Span::new(start, self.pos, line, col),
                });
            }
            if ch == '\n' {
                self.diagnostics.push(Diagnostic::lex(
                    "文字列リテラルが閉じられていません（末尾に '\"' が必要です）",
                    Span::new(start, self.pos, line, col),
                ));
                return None;
            }
            self.advance_char();
            if ch == '\\' {
                match self.advance_char() {
                    Some('n') => value.push('\n'),
                    Some('r') => value.push('\r'),
                    Some('t') => value.push('\t'),
                    Some('s') => value.push(' '),
                    Some('\\') => value.push('\\'),
                    Some('"') => value.push('"'),
                    Some('\'') => value.push('\''),
                    Some(d @ '0'..='7') => value.extend(char::from_u32(self.lex_octal_escape(d))),
                    Some('b') => value.push('\x08'),
                    Some('f') => value.push('\x0C'),
                    Some('u') => {
                        if let Some(c) = self.lex_unicode_escape(start, line, col) {
                            value.push(c);
                        }
                    }
                    Some(other) => {
                        self.diagnostics.push(Diagnostic::lex(
                            format!("不明なエスケープシーケンス '\\{}' です", other),
                            Span::new(start, self.pos, line, col),
                        ));
                    }
                    None => {
                        self.diagnostics.push(Diagnostic::lex(
                            "文字列リテラルが閉じられていません",
                            Span::new(start, self.pos, line, col),
                        ));
                        return None;
                    }
                }
            } else {
                value.push(ch);
            }
        }
        self.diagnostics.push(Diagnostic::lex(
            "文字列リテラルが閉じられていません（末尾に '\"' が必要です）",
            Span::new(start, self.pos, line, col),
        ));
        None
    }

    fn lex_text_block(&mut self) -> Option<Token> {
        let start = self.pos;
        let line = self.line;
        let col = self.column;
        self.advance_char();
        self.advance_char();
        self.advance_char();
        let mut has_newline = false;
        // Skip trailing whitespace and first newline after opening """
        while let Some(ch) = self.peek_char() {
            if ch == '\n' {
                self.advance_char();
                has_newline = true;
                break;
            } else if ch.is_whitespace() {
                self.advance_char();
            } else {
                break;
            }
        }
        if !has_newline {
            self.diagnostics.push(Diagnostic::lex(
                "テキストブロックの開始の \"\"\" の後ろでは、改行する必要があります",
                Span::new(start, self.pos, line, col),
            ));
        }
        let mut raw = String::new();
        let mut closed = false;
        while !self.is_eof() {
            if self.peek_byte() == Some(b'"')
                && self.peek_byte_at(1) == Some(b'"')
                && self.peek_byte_at(2) == Some(b'"')
            {
                self.advance_char();
                self.advance_char();
                self.advance_char();
                closed = true;
                break;
            }
            let ch = self.advance_char().unwrap();
            if ch == '\\' {
                // エスケープの展開は字下げを取り除いた後に行う（JLS 3.10.6）
                match self.advance_char() {
                    Some('u') => {
                        if let Some(c) = self.lex_unicode_escape(start, line, col) {
                            raw.push(c);
                        }
                    }
                    Some('\r') => raw.push_str("\\\n"),
                    Some(other) => {
                        raw.push('\\');
                        raw.push(other);
                    }
                    None => break,
                }
            } else if ch != '\r' {
                raw.push(ch);
            }
        }
        if !closed {
            self.diagnostics.push(Diagnostic::lex(
                "テキストブロック '\"\"\"' が閉じられていません",
                Span::new(start, self.pos, line, col),
            ));
            return None;
        }
        // Strip common incidental indentation (Java text block rule).
        // The last line counts even when blank: the position of the closing delimiter matters.
        let lines: Vec<&str> = raw.split('\n').collect();
        let last = lines.len() - 1;
        let indent_of = |l: &str| l.len() - l.trim_start_matches([' ', '\t']).len();
        let min_indent = lines
            .iter()
            .enumerate()
            .filter(|(i, l)| *i == last || !l.trim().is_empty())
            .map(|(_, l)| indent_of(l))
            .min()
            .unwrap_or(0);
        let stripped: Vec<&str> = lines
            .iter()
            .map(|l| l[min_indent.min(indent_of(l))..].trim_end_matches([' ', '\t']))
            .collect();
        let result = match unescape_text_block(&stripped.join("\n")) {
            Ok(s) => s,
            Err(bad) => {
                self.diagnostics.push(Diagnostic::lex(
                    format!("不明なエスケープシーケンス '\\{}' です", bad),
                    Span::new(start, self.pos, line, col),
                ));
                return None;
            }
        };
        Some(Token {
            kind: TokenKind::StringLit(result),
            span: Span::new(start, self.pos, line, col),
        })
    }

    fn lex_unicode_escape_u16(&mut self, start: usize, line: u32, col: u32) -> Option<u16> {
        // JLS §3.3 allows multiple 'u' characters (e.g. \uu0041)
        while self.peek_char() == Some('u') {
            self.advance_char();
        }
        let mut hex = String::with_capacity(4);
        for _ in 0..4 {
            match self.advance_char() {
                Some(h) if h.is_ascii_hexdigit() => hex.push(h),
                _ => {
                    self.diagnostics.push(Diagnostic::lex(
                        "Unicode エスケープ '\\u' には4桁の16進数が必要です",
                        Span::new(start, self.pos, line, col),
                    ));
                    return None;
                }
            }
        }
        u16::from_str_radix(&hex, 16).ok()
    }

    fn lex_unicode_escape(&mut self, start: usize, line: u32, col: u32) -> Option<char> {
        let code = self.lex_unicode_escape_u16(start, line, col)?;
        // `\uD83D\uDE00` のように、2つで1文字を表す書き方
        if matches!(code, 0xd800..=0xdbff) && self.src[self.pos..].starts_with("\\u") {
            self.advance_char();
            self.advance_char();
            let low = self.lex_unicode_escape_u16(start, line, col)?;
            if let Some(Ok(c)) = char::decode_utf16([code, low]).next() {
                return Some(c);
            }
        }
        match char::from_u32(code as u32) {
            Some(c) => Some(c),
            None => {
                self.diagnostics.push(Diagnostic::lex(
                    format!("無効な Unicode エスケープ '\\u{:04X}' です", code),
                    Span::new(start, self.pos, line, col),
                ));
                None
            }
        }
    }

    fn lex_char(&mut self) -> Option<Token> {
        let start = self.pos;
        let line = self.line;
        let col = self.column;
        self.advance_char(); // opening '\''
        let ch: u16 = match self.advance_char() {
            None | Some('\n') => {
                self.diagnostics.push(Diagnostic::lex(
                    "文字リテラルが閉じられていません",
                    Span::new(start, self.pos, line, col),
                ));
                return None;
            }
            Some('\'') => {
                self.diagnostics.push(Diagnostic::lex(
                    "空の文字リテラル '' は指定できません",
                    Span::new(start, self.pos, line, col),
                ));
                return None;
            }
            Some('\\') => match self.advance_char() {
                Some('n') => b'\n' as u16,
                Some('r') => b'\r' as u16,
                Some('t') => b'\t' as u16,
                Some('s') => b' ' as u16,
                Some('\\') => b'\\' as u16,
                Some('\'') => b'\'' as u16,
                Some('"') => b'"' as u16,
                Some(d @ '0'..='7') => self.lex_octal_escape(d) as u16,
                Some('b') => 0x08,
                Some('f') => 0x0C,
                Some('u') => match self.lex_unicode_escape_u16(start, line, col) {
                    Some(u) => u,
                    None => return None,
                },
                Some(other) => {
                    self.diagnostics.push(Diagnostic::lex(
                        format!("不明なエスケープシーケンス '\\{}' です", other),
                        Span::new(start, self.pos, line, col),
                    ));
                    other as u16
                }
                None => {
                    self.diagnostics.push(Diagnostic::lex(
                        "文字リテラルが閉じられていません",
                        Span::new(start, self.pos, line, col),
                    ));
                    return None;
                }
            },
            Some(c) => c as u32 as u16,
        };

        if self.peek_char() == Some('\'') {
            self.advance_char();
            Some(Token {
                kind: TokenKind::CharLit(ch),
                span: Span::new(start, self.pos, line, col),
            })
        } else {
            self.diagnostics.push(Diagnostic::lex(
                "文字リテラルには1文字のみ指定できます（末尾に '\'' が必要です）",
                Span::new(start, self.pos, line, col),
            ));
            while let Some(c) = self.peek_char() {
                if c == '\'' {
                    self.advance_char();
                    break;
                }
                if c == '\n' {
                    break;
                }
                self.advance_char();
            }
            None
        }
    }

    /// `'\101'` の `101`。`first` は、読み終えた最初の数字
    fn lex_octal_escape(&mut self, first: char) -> u32 {
        let mut value = first.to_digit(8).unwrap_or(0);
        for _ in 1..(if first <= '3' { 3 } else { 2 }) {
            let Some(digit) = self.peek_char().and_then(|c| c.to_digit(8)) else { break };
            self.advance_char();
            value = value * 8 + digit;
        }
        value
    }

    /// `0x1.8p3` のような、16進の浮動小数点リテラル。`0x` と整数部は読み終えている
    /// 数の `_` は、数字と数字の間にだけ書ける
    fn check_underscores(&mut self, start: usize, line: u32, col: u32, is_hex: bool) {
        let raw = &self.src[start..self.pos];
        let is_digit = |c: Option<char>| c.is_some_and(|c| if is_hex { c.is_ascii_hexdigit() } else { c.is_ascii_digit() });
        let is_bad = raw.split('_').collect::<Vec<_>>().windows(2).any(|w| {
            (!w[0].is_empty() && !is_digit(w[0].chars().last())) || (!w[1].is_empty() && !is_digit(w[1].chars().next()))
        });
        if is_bad || raw.starts_with('_') || raw.ends_with('_') {
            let message = format!("数の中の '_' は、数字と数字の間にだけ書けます: '{raw}'");
            self.diagnostics.push(Diagnostic::lex(message, Span::new(start, self.pos, line, col)));
        }
    }

    fn lex_hex_float(&mut self, start: usize, line: u32, col: u32) -> Option<Token> {
        while self.peek_byte().is_some_and(|b| b.is_ascii_hexdigit() || matches!(b, b'.' | b'_')) {
            self.advance_char();
        }
        let mantissa = self.src[start + 2..self.pos].replace('_', "");
        let mut exponent = String::new();
        if matches!(self.peek_byte(), Some(b'p' | b'P')) {
            self.advance_char();
            while let Some(b) = self.peek_byte().filter(|b| b.is_ascii_digit() || (exponent.is_empty() && matches!(b, b'+' | b'-'))) {
                exponent.push(b as char);
                self.advance_char();
            }
        }
        let is_float = matches!(self.peek_byte(), Some(b'f' | b'F'));
        if is_float || matches!(self.peek_byte(), Some(b'd' | b'D')) {
            self.advance_char();
        }
        let span = Span::new(start, self.pos, line, col);
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((&mantissa, ""));
        let digits = format!("{whole}{fraction}");
        let parsed = u64::from_str_radix(&digits, 16).ok().zip(exponent.parse::<i32>().ok());
        let Some((value, exponent)) = parsed else {
            self.diagnostics.push(Diagnostic::lex("16進の小数リテラルが正しくありません（0x1.8p3 のように、p と指数が必要です）", span));
            return None;
        };
        let value = value as f64 * 2f64.powi(exponent.saturating_sub(fraction.len() as i32 * 4));
        let kind = if is_float { TokenKind::FloatLit(value as f32) } else { TokenKind::DoubleLit(value) };
        Some(Token { kind, span })
    }

    fn lex_number(&mut self) -> Option<Token> {
        let start = self.pos;
        let line = self.line;
        let col = self.column;
        let mut is_float = false;

        // Hex (`0x...`) or Binary (`0b...`) integer literals
        if self.peek_byte() == Some(b'0')
            && matches!(self.peek_byte_at(1), Some(b'x' | b'X' | b'b' | b'B'))
        {
            self.advance_char(); // '0'
            let prefix = self.advance_char().unwrap();
            let radix = if prefix == 'x' || prefix == 'X' { 16 } else { 2 };
            let digits_start = self.pos;
            while let Some(b) = self.peek_byte() {
                if (radix == 16 && b.is_ascii_hexdigit())
                    || (radix == 2 && (b == b'0' || b == b'1'))
                    || b == b'_'
                {
                    self.advance_char();
                } else {
                    break;
                }
            }
            if radix == 16 && matches!(self.peek_byte(), Some(b'.' | b'p' | b'P')) {
                return self.lex_hex_float(start, line, col);
            }
            self.check_underscores(digits_start, line, col, radix == 16);
            let raw = self.src[digits_start..self.pos].replace('_', "");
            let is_long = if matches!(self.peek_byte(), Some(b'l' | b'L')) {
                self.advance_char();
                true
            } else {
                false
            };
            let span = Span::new(start, self.pos, line, col);
            let parsed = u64::from_str_radix(&raw, radix).unwrap_or(0);
            return Some(Token {
                kind: if is_long {
                    TokenKind::LongLit(parsed as i64)
                } else {
                    TokenKind::IntLit(parsed as i32)
                },
                span,
            });
        }

        while let Some(b) = self.peek_byte() {
            if b.is_ascii_digit() || b == b'_' {
                self.advance_char();
            } else {
                break;
            }
        }

        // Fractional part
        // `1.` や `1.f` も小数。`1.method()` のような名前は続かない
        let after_dot = |b: u8| match b {
            b'0'..=b'9' => true,
            b'e' | b'E' => self.peek_byte_at(2).is_some_and(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-')),
            b'f' | b'F' | b'd' | b'D' => !self.peek_byte_at(2).is_some_and(|b| b.is_ascii_alphanumeric()),
            _ => !b.is_ascii_alphabetic() && !matches!(b, b'.' | b'_' | b'$'),
        };
        if self.peek_byte() == Some(b'.') && self.peek_byte_at(1).is_none_or(after_dot) {
            is_float = true;
            self.advance_char();
            while let Some(b) = self.peek_byte() {
                if b.is_ascii_digit() || b == b'_' {
                    self.advance_char();
                } else {
                    break;
                }
            }
        }

        // Exponent part
        if matches!(self.peek_byte(), Some(b'e' | b'E')) {
            is_float = true;
            self.advance_char();
            if matches!(self.peek_byte(), Some(b'+' | b'-')) {
                self.advance_char();
            }
            while let Some(b) = self.peek_byte() {
                if b.is_ascii_digit() || b == b'_' {
                    self.advance_char();
                } else {
                    break;
                }
            }
        }

        self.check_underscores(start, line, col, false);
        let raw = &self.src[start..self.pos];
        let mut suffix = None;
        if matches!(self.peek_byte(), Some(b'd' | b'D' | b'f' | b'F' | b'l' | b'L')) {
            let s = self.advance_char().unwrap();
            suffix = Some(s);
            if matches!(s, 'd' | 'D' | 'f' | 'F') {
                is_float = true;
            }
        }
        let cleaned: String = raw.chars().filter(|&c| c != '_').collect();
        let span = Span::new(start, self.pos, line, col);

        // `017` のように 0 で始まる整数は 8 進数
        if !is_float && cleaned.len() > 1 && cleaned.starts_with('0') {
            let is_long = suffix.is_some();
            if cleaned.contains(['8', '9']) {
                self.diagnostics.push(Diagnostic::lex(
                    format!("0 で始まる整数は 8 進数なので、8 と 9 は使えません: '{raw}'（10 進数なら先頭の 0 を取ってください）"),
                    span,
                ));
                return None;
            }
            let kind = match u64::from_str_radix(&cleaned, 8) {
                Ok(v) if is_long => TokenKind::LongLit(v as i64),
                Ok(v) if v <= u64::from(u32::MAX) => TokenKind::IntLit(v as u32 as i32),
                _ => {
                    self.diagnostics.push(Diagnostic::lex(format!("整数リテラル '{raw}' は範囲を超えています"), span));
                    return None;
                }
            };
            return Some(Token { kind, span });
        }

        if matches!(suffix, Some('f' | 'F')) {
            match cleaned.parse::<f32>() {
                Ok(v) if v.is_infinite() || (v == 0.0 && has_nonzero_digit(&cleaned)) => {
                    let size = if v == 0.0 { "小さ" } else { "大き" };
                    let message = format!("float の小数リテラルとしては{size}すぎる値です: '{raw}'");
                    self.diagnostics.push(Diagnostic::lex(message, span));
                    None
                }
                Ok(v) => Some(Token {
                    kind: TokenKind::FloatLit(v),
                    span,
                }),
                Err(_) => {
                    self.diagnostics.push(Diagnostic::lex(
                        format!("不正な float リテラル '{}' です", raw),
                        span,
                    ));
                    None
                }
            }
        } else if is_float {
            match cleaned.parse::<f64>() {
                Ok(v) if v.is_infinite() || (v == 0.0 && has_nonzero_digit(&cleaned)) => {
                    let size = if v == 0.0 { "小さ" } else { "大き" };
                    let message = format!("double の小数リテラルとしては{size}すぎる値です: '{raw}'");
                    self.diagnostics.push(Diagnostic::lex(message, span));
                    None
                }
                Ok(v) => Some(Token {
                    kind: TokenKind::DoubleLit(v),
                    span,
                }),
                Err(_) => {
                    self.diagnostics.push(Diagnostic::lex(
                        format!("不正な小数リテラル '{}' です", raw),
                        span,
                    ));
                    None
                }
            }
        } else if matches!(suffix, Some('l' | 'L')) {
            match cleaned.parse::<i64>().or_else(|_| cleaned.parse::<u64>().map(|u| u as i64)) {
                Ok(v) => Some(Token {
                    kind: TokenKind::LongLit(v),
                    span,
                }),
                Err(_) => {
                    self.diagnostics.push(Diagnostic::lex(
                        format!("整数リテラル '{}' は範囲を超えています", raw),
                        span,
                    ));
                    None
                }
            }
        } else {
            // `-2147483648` は、符号と合わせて初めて int に収まる
            let parsed = cleaned
                .parse::<i32>()
                .or_else(|e| if cleaned == "2147483648" && self.after_unary_minus { Ok(i32::MIN) } else { Err(e) });
            match parsed {
                Ok(v) => Some(Token {
                    kind: TokenKind::IntLit(v),
                    span,
                }),
                Err(_) => {
                    self.diagnostics.push(Diagnostic::lex(
                        format!(
                            "整数リテラル '{}' は int 型の範囲（-2147483648〜2147483647）を超えています",
                            raw
                        ),
                        span,
                    ));
                    None
                }
            }
        }
    }

    /// 識別子の中に書いた `\u0061` の文字と、その長さ
    fn peek_unicode_escape(&self) -> Option<(char, usize)> {
        let rest = self.src[self.pos..].strip_prefix("\\u")?;
        let digits = rest.trim_start_matches('u');
        let code = u32::from_str_radix(digits.get(..4)?, 16).ok()?;
        let ch = char::from_u32(code).filter(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))?;
        Some((ch, 2 + (rest.len() - digits.len()) + 4))
    }

    fn lex_ident_or_keyword(&mut self) -> Token {
        let start = self.pos;
        let line = self.line;
        let col = self.column;

        let mut decoded = String::new();
        while let Some(ch) = self.peek_char() {
            if ch.is_alphanumeric() || ch == '_' || ch == '$' {
                self.advance_char();
                decoded.push(ch);
            } else if let Some((ch, len)) = self.peek_unicode_escape() {
                for _ in 0..len {
                    self.advance_char();
                }
                decoded.push(ch);
            } else {
                break;
            }
        }

        let text = decoded.as_str();
        let kind = match text {
            "int" => TokenKind::KwInt,
            "long" => TokenKind::KwLong,
            "short" => TokenKind::KwShort,
            "byte" => TokenKind::KwByte,
            "double" => TokenKind::KwDouble,
            "float" => TokenKind::KwFloat,
            "char" => TokenKind::KwChar,
            "boolean" => TokenKind::KwBoolean,
            "void" => TokenKind::KwVoid,
            "var" => TokenKind::KwVar,
            "final" => TokenKind::KwFinal,
            "true" => TokenKind::KwTrue,
            "false" => TokenKind::KwFalse,
            "null" => TokenKind::KwNull,
            "if" => TokenKind::KwIf,
            "else" => TokenKind::KwElse,
            "switch" => TokenKind::KwSwitch,
            "case" => TokenKind::KwCase,
            "default" => TokenKind::KwDefault,
            "for" => TokenKind::KwFor,
            "while" => TokenKind::KwWhile,
            "do" => TokenKind::KwDo,
            "break" => TokenKind::KwBreak,
            "continue" => TokenKind::KwContinue,
            "return" => TokenKind::KwReturn,
            "try" => TokenKind::KwTry,
            "catch" => TokenKind::KwCatch,
            "finally" => TokenKind::KwFinally,
            "throw" => TokenKind::KwThrow,
            "throws" => TokenKind::KwThrows,
            "instanceof" => TokenKind::KwInstanceof,
            "new" => TokenKind::KwNew,
            "class" => TokenKind::KwClass,
            "interface" => TokenKind::KwInterface,
            "record" => TokenKind::KwRecord,
            "enum" => TokenKind::KwEnum,
            "extends" => TokenKind::KwExtends,
            "implements" => TokenKind::KwImplements,
            "abstract" => TokenKind::KwAbstract,
            "sealed" => TokenKind::KwSealed,
            "permits" => TokenKind::KwPermits,
            "this" => TokenKind::KwThis,
            "super" => TokenKind::KwSuper,
            "public" => TokenKind::KwPublic,
            "private" => TokenKind::KwPrivate,
            "protected" => TokenKind::KwProtected,
            "static" => TokenKind::KwStatic,
            "package" => TokenKind::KwPackage,
            "import" => TokenKind::KwImport,
            _ => TokenKind::Ident(text.to_string()),
        };

        Token {
            kind,
            span: Span::new(start, self.pos, line, col),
        }
    }
}

/// テキストブロックのエスケープシーケンスを展開する（不明なものは `Err` で返す）
pub fn unescape_text_block(s: &str) -> Result<String, char> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('s') => out.push(' '),
            Some('b') => out.push('\x08'),
            Some('f') => out.push('\x0C'),
            Some(c @ ('\\' | '"' | '\'')) => out.push(c),
            Some('\n') => {} // line continuation
            Some(d @ '0'..='7') => {
                let max_len = if d <= '3' { 3 } else { 2 };
                let mut v = d.to_digit(8).unwrap_or(0);
                let mut len = 1;
                while len < max_len {
                    match chars.peek().and_then(|c| c.to_digit(8)) {
                        Some(n) => {
                            v = v * 8 + n;
                            chars.next();
                            len += 1;
                        }
                        None => break,
                    }
                }
                out.extend(char::from_u32(v));
            }
            Some(other) => return Err(other),
            None => {}
        }
    }
    Ok(out)
}

/// 指数より前に、0 でない数字があるか
fn has_nonzero_digit(number: &str) -> bool {
    number.bytes().take_while(|b| !matches!(b, b'e' | b'E')).any(|b| matches!(b, b'1'..=b'9'))
}
