//! 文字コード。UTF-8・US-ASCII・ISO-8859-1・UTF-16 だけを扱う。
//!
//! `Shift_JIS` などは変換表が大きくなるので扱わず、JDK で知らない名前を渡したときと同じ例外にする。

use crate::value::{NativeValue, Value};
use crate::vm::{Vm, VmOutcome};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Charset {
    #[default]
    Utf8,
    Ascii,
    Latin1,
    /// 読むときは先頭の印で並びを決め、書くときは先頭に印を付ける
    Utf16,
    Utf16Be,
    Utf16Le,
}

/// 文字コードの名前を渡したところ。JDK では、起きる例外が違う
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum NamedBy {
    /// `Charset.forName`
    ForName,
    /// `new Scanner(in, "UTF-8")`
    Scanner,
    /// `getBytes("UTF-8")` など
    Other,
}

/// JDK にはあるが、扱っていない文字コードの、名前の始まり
const KNOWN: &[&str] = &[
    "shift", "sjis", "ms932", "ms_kanji", "windows-", "cp", "euc", "iso-2022", "iso-8859", "iso8859", "big5", "gb", "utf-32", "utf32",
    "utf_32", "koi8", "ibm", "x-", "jis", "tis-620",
];

impl Charset {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "utf-8" | "utf8" | "unicode-1-1-utf-8" => Self::Utf8,
            "us-ascii" | "ascii" | "ascii7" | "iso646-us" | "646" | "cp367" | "ansi_x3.4-1968" => Self::Ascii,
            "iso-8859-1" | "iso8859_1" | "iso8859-1" | "iso_8859-1" | "iso_8859_1" | "8859_1" | "latin1" | "l1" | "cp819" => Self::Latin1,
            "utf-16" | "utf16" | "utf_16" | "unicode" | "unicodebig" => Self::Utf16,
            "utf-16be" | "utf_16be" | "x-utf-16be" | "unicodebigunmarked" => Self::Utf16Be,
            "utf-16le" | "utf_16le" | "x-utf-16le" | "unicodelittleunmarked" => Self::Utf16Le,
            _ => return None,
        })
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Ascii => "US-ASCII",
            Self::Latin1 => "ISO-8859-1",
            Self::Utf16 => "UTF-16",
            Self::Utf16Be => "UTF-16BE",
            Self::Utf16Le => "UTF-16LE",
        }
    }

    /// 表せない文字は `?` にする。`is_start` なら、`UTF-16` の先頭に印を付ける
    pub(crate) fn encode(self, text: &str, is_start: bool) -> Vec<u8> {
        let single = |max: u32| text.chars().map(|c| if u32::from(c) <= max { c as u8 } else { b'?' }).collect();
        match self {
            Self::Utf8 => text.as_bytes().to_vec(),
            Self::Ascii => single(0x7f),
            Self::Latin1 => single(0xff),
            Self::Utf16Le => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Self::Utf16 | Self::Utf16Be => {
                let mark = (self == Self::Utf16 && is_start && !text.is_empty()).then_some(0xfeff);
                mark.into_iter().chain(text.encode_utf16()).flat_map(u16::to_be_bytes).collect()
            }
        }
    }

    pub(crate) fn decode(self, bytes: &[u8]) -> String {
        Decoder::new(self).decode(bytes, true)
    }
}

/// 少しずつ読むときの、文字の途中で切れたバイトを覚えておく
#[derive(Debug, Clone, Default)]
pub struct Decoder {
    charset: Charset,
    rest: Vec<u8>,
}

impl Decoder {
    pub(crate) fn new(charset: Charset) -> Self {
        Self { charset, rest: Vec::new() }
    }

    pub(crate) fn decode(&mut self, bytes: &[u8], is_end: bool) -> String {
        let mut all = std::mem::take(&mut self.rest);
        all.extend_from_slice(bytes);
        let complete = if is_end { all.len() } else { self.complete_len(&all) };
        self.rest = all.split_off(complete);
        match self.charset {
            Charset::Utf8 => String::from_utf8_lossy(&all).into_owned(),
            Charset::Ascii => all.iter().map(|&b| if b < 0x80 { char::from(b) } else { char::REPLACEMENT_CHARACTER }).collect(),
            Charset::Latin1 => all.iter().map(|&b| char::from(b)).collect(),
            Charset::Utf16 | Charset::Utf16Be | Charset::Utf16Le => {
                let mut start = 0;
                if self.charset == Charset::Utf16 && all.len() >= 2 {
                    start = if matches!(all[..2], [0xfe, 0xff] | [0xff, 0xfe]) { 2 } else { 0 };
                    self.charset = if all[..2] == [0xff, 0xfe] { Charset::Utf16Le } else { Charset::Utf16Be };
                }
                let (pairs, odd) = all[start..].as_chunks::<2>();
                let is_little = self.charset == Charset::Utf16Le;
                let units: Vec<u16> =
                    pairs.iter().map(|&p| if is_little { u16::from_le_bytes(p) } else { u16::from_be_bytes(p) }).collect();
                let mut text = String::from_utf16_lossy(&units);
                if !odd.is_empty() {
                    text.push(char::REPLACEMENT_CHARACTER);
                }
                text
            }
        }
    }

    /// 文字の途中で切れていない長さ
    fn complete_len(&self, bytes: &[u8]) -> usize {
        match self.charset {
            Charset::Ascii | Charset::Latin1 => bytes.len(),
            Charset::Utf8 => {
                // 1文字は4バイトまでなので、終わりの3バイトに、続きを待つ文字の始まりがあるか
                let from = bytes.len().saturating_sub(3);
                let cut = (from..bytes.len()).find(|&i| {
                    let need = match bytes[i] {
                        0xc2..=0xdf => 2,
                        0xe0..=0xef => 3,
                        0xf0..=0xf4 => 4,
                        _ => return false,
                    };
                    i + need > bytes.len()
                });
                cut.unwrap_or(bytes.len())
            }
            Charset::Utf16 | Charset::Utf16Be | Charset::Utf16Le => {
                let even = bytes.len() & !1;
                let is_little = self.charset == Charset::Utf16Le || bytes.starts_with(&[0xff, 0xfe]);
                let high = |i: usize| bytes[if is_little { i + 1 } else { i }];
                // 2つで1文字の、前半だけで切れている
                if even >= 2 && matches!(high(even - 2), 0xd8..=0xdb) { even - 2 } else { even }
            }
        }
    }
}

impl Vm {
    /// 文字コードの引数。書いていなければ UTF-8
    pub(crate) fn charset_arg(&mut self, arg: Option<&Value>, named_by: NamedBy, line: u32) -> Result<Charset, VmOutcome> {
        let name = match arg {
            None => return Ok(Charset::Utf8),
            Some(Value::Native(NativeValue::Charset(name))) => name.clone(),
            Some(Value::Str(name)) => name.to_string(),
            Some(_) => {
                self.reject_null(&Value::Null, "文字コード", line)?;
                return Ok(Charset::Utf8);
            }
        };
        if let Some(charset) = Charset::parse(&name) {
            return Ok(charset);
        }
        let is_legal = name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "-+.:_".contains(c));
        let lower = name.to_ascii_lowercase();
        let shown = if KNOWN.iter().any(|k| lower.starts_with(k)) {
            format!("文字コード '{name}' には対応していません（使えるのは UTF-8・US-ASCII・ISO-8859-1・UTF-16 です）")
        } else {
            format!("文字コード '{name}' は存在しません")
        };
        let class = if is_legal { "UnsupportedCharsetException" } else { "IllegalCharsetNameException" };
        let (class, message) = match named_by {
            NamedBy::Other => ("UnsupportedEncodingException", name),
            NamedBy::ForName => (class, name),
            NamedBy::Scanner => ("IllegalArgumentException", format!("java.nio.charset.{class}: {name}")),
        };
        Err(self.raise_and_stop(class, Some(message), shown, line))
    }
}
