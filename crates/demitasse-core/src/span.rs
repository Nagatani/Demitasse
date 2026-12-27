/// ソースコード上の位置情報
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Span {
    /// 開始バイトオフセット
    pub start: usize,
    /// 終了バイトオフセット（排他）
    pub end: usize,
    /// 1始まりの行番号
    pub line: u32,
    /// 1始まりの列番号（文字単位）
    pub column: u32,
}

impl Span {
    pub fn new(start: usize, end: usize, line: u32, column: u32) -> Self {
        Self {
            start,
            end,
            line,
            column,
        }
    }

    pub fn merge(self, other: Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
            line: self.line,
            column: self.column,
        }
    }
}

/// 複数ファイルのとき、行番号の上位に「何番目のファイルか」（1始まり）を入れておくための桁数
const LINE_BITS: u32 = 20;

/// トークンの行番号に、ファイルの番号を入れる。大きすぎて入らないときは、何もしない
pub(crate) fn mark_file(tokens: &mut [crate::lexer::Token], number: usize) {
    if number >= 1 << (u32::BITS - LINE_BITS) {
        return;
    }
    for token in tokens.iter_mut().filter(|t| t.span.line < 1 << LINE_BITS) {
        token.span.line |= (number as u32) << LINE_BITS;
    }
}

/// （ファイルの番号, 元の行番号）。番号が 0 なら、ファイルは分からない
pub(crate) fn split_line(line: u32) -> (usize, u32) {
    ((line >> LINE_BITS) as usize, line & ((1 << LINE_BITS) - 1))
}
