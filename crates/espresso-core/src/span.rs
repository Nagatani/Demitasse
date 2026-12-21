/// ソースコード上の位置情報
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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
