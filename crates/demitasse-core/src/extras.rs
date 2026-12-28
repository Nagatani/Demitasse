//! 使う機会の少ない標準ライブラリのメソッドを、Java で書いて補う仕組み。
//!
//! `extras/*.java` の `__ExtraMath` が `Math` のメソッドを持つ。使うプログラムにだけ加える。
//! static メソッドは、`Math.ulp(x)` を `__ExtraMath.ulp(x)` に書き換えてから構文解析する。
//! インスタンスメソッドは、`d.ulp()` を `__ExtraBigDecimal.ulp(d)` として意味解析する（`sema/extra_calls.rs`）。

use crate::lexer::{Token, TokenKind};

/// 補助のクラスの名前の、先頭に付けるもの。エラーに表示するときに取り除く
pub(crate) const PREFIX: &str = "__Extra";

/// (元のクラス, static メソッド, ソース)
const STATIC: [(&str, &[&str], usize); 15] = [
    (
        "Math",
        &[
            "copySign", "nextUp", "nextDown", "nextAfter", "ulp", "getExponent", "IEEEremainder", "multiplyFull", "multiplyHigh",
            "unsignedMultiplyHigh", "absExact", "powExact", "divideExact", "floorDivExact", "ceilDivExact",
        ],
        0,
    ),
    ("Collections", &["emptyIterator"], 3),
    ("HashMap", &["newHashMap"], 3),
    ("LinkedHashMap", &["newLinkedHashMap"], 3),
    ("HashSet", &["newHashSet"], 3),
    ("LinkedHashSet", &["newLinkedHashSet"], 3),
    ("Integer", &["toUnsignedLong", "parseUnsignedInt"], 1),
    ("Long", &["parseUnsignedLong", "decode"], 1),
    (
        "Character",
        &[
            "isHighSurrogate", "isLowSurrogate", "isSurrogate", "charCount", "toCodePoint", "isJavaIdentifierStart",
            "isJavaIdentifierPart", "reverseBytes",
        ],
        2,
    ),
    ("Objects", &["checkFromToIndex", "checkFromIndexSize", "requireNonNullElseGet"], 3),
    ("IntUnaryOperator", &["identity"], 3),
    ("LongUnaryOperator", &["identity"], 3),
    ("DoubleUnaryOperator", &["identity"], 3),
    ("LocalTime", &["ofSecondOfDay", "ofNanoOfDay"], 5),
    ("ZonedDateTime", &["ofInstant"], 5),
];

/// (インスタンスメソッド, ソース)。レシーバーの型は、意味解析で調べる
const INSTANCE: [(&[&str], usize); 3] = [
    (&["ulp", "scaleByPowerOfTen", "toBigIntegerExact", "setBit", "clearBit", "flipBit", "getLowestSetBit", "sqrtAndRemainder"], 4),
    (&["toNanoOfDay", "atDate", "toEpochSecond", "toInstant", "isPositive", "withDays", "withMonths", "withYears"], 5),
    (&["nextBigDecimal", "nextBigInteger", "codePointAt", "asPredicate", "asMatchPredicate"], 6),
];

const SOURCES: [&str; 7] = [
    include_str!("extras/math.java"),
    include_str!("extras/numbers.java"),
    include_str!("extras/character.java"),
    include_str!("extras/utilities.java"),
    include_str!("extras/big_numbers.java"),
    include_str!("extras/times.java"),
    include_str!("extras/text.java"),
];

/// 使っているソースの印
pub(crate) type Used = [bool; SOURCES.len()];

fn ident(token: Option<&Token>) -> Option<&str> {
    match &token?.kind {
        TokenKind::Ident(name) => Some(name),
        _ => None,
    }
}

/// static メソッドの呼び出しを補助のクラスに向け、必要なソースに印を付ける。`declared` は、自作のクラスの名前
pub(crate) fn rename(tokens: &mut [Token], declared: &std::collections::HashSet<String>, used: &mut Used) {
    for i in 0..tokens.len() {
        let Some(method) = ident(tokens.get(i + 2)) else { continue };
        let owner = ident(tokens.get(i)).filter(|o| !declared.contains(*o)).unwrap_or_default();
        let is_call = tokens.get(i + 3).is_some_and(|t| t.kind == TokenKind::LParen);
        let is_member = match tokens[i + 1].kind {
            TokenKind::Dot => is_call,
            TokenKind::ColonColon => true,
            _ => false,
        };
        if !is_member {
            continue;
        }
        // 同じ働きのメソッド
        let same = match (owner, method) {
            ("Arrays", "parallelSetAll") => Some("setAll"),
            ("Collections", "unmodifiableSortedSet" | "unmodifiableNavigableSet") => Some("unmodifiableSet"),
            ("Collections", "unmodifiableSortedMap" | "unmodifiableNavigableMap") => Some("unmodifiableMap"),
            _ => None,
        };
        if let Some(same) = same {
            tokens[i + 2].kind = TokenKind::Ident(same.to_string());
            continue;
        }
        let found = STATIC.iter().find(|(o, methods, _)| *o == owner && methods.contains(&method));
        if let Some((owner, _, source)) = found {
            used[*source] = true;
            tokens[i].kind = TokenKind::Ident(format!("{PREFIX}{owner}"));
            continue;
        }
        for (methods, source) in INSTANCE {
            used[source] |= methods.contains(&method);
        }
    }
}

pub(crate) fn sources(used: Used) -> impl Iterator<Item = &'static str> {
    SOURCES.into_iter().zip(used).filter(|(_, is_used)| *is_used).map(|(source, _)| source)
}
