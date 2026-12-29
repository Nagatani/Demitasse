use demitasse_core::bytecode::{ArrayBase, ArrayType};
use demitasse_core::types::BuiltinClass;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// VM の実行時値
#[derive(Debug, Clone)]
pub enum Value {
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Char(u16),
    Bool(bool),
    Str(Rc<String>),
    Array(Rc<Fields>),
    List(Rc<Fields>),
    Set(Rc<RefCell<crate::hash_table::JavaHashSet>>),
    Map(Rc<RefCell<crate::hash_table::JavaHashMap>>),
    Optional(Option<Box<Value>>),
    Stream(Vec<Value>),
    /// 中間操作をまだ実行していない Stream
    LazyStream(Rc<crate::stdlib_stream::LazyStream>),
    StringBuilder(Rc<RefCell<String>>),
    Closure(Rc<ClosureValue>),
    Native(NativeValue),
    Object {
        class_id: u16,
        fields: Rc<Fields>,
    },
    Exception {
        ex_type: String,
        message: Option<String>,
        cause: Option<Box<Value>>,
        /// あとから変わる状態。同じ例外オブジェクトかどうかも、これで見分ける
        state: Rc<RefCell<ThrowableState>>,
    },
    Null,
}

/// オブジェクトのフィールドの値と、配列・リストの要素。
///
/// 自作の連結リストや木のように長くつながったオブジェクトや、深い入れ子のリストを片付けるときに、
/// Rust のスタックがあふれないように、つながった先は順番待ちに入れて1つずつ片付ける
#[derive(Debug, Default)]
pub struct Fields {
    values: RefCell<Vec<Value>>,
    /// 配列を作ったときの型。分からなければ `None`
    array_type: Cell<Option<ArrayType>>,
    /// `getClass()` で見える、リストのクラス
    list_class: Cell<ListClass>,
    /// 変更できるかなど、リストの種類。普通のリストなら `None`
    pub(crate) list_kind: Cell<Option<crate::vm::ListMutability>>,
    /// 要素の数が変わった回数。たどっている途中の変更を見つけるために使う
    pub(crate) mod_count: Cell<u32>,
    /// `Set` をたどるために写したリストの、元の `Set`
    pub(crate) backing_set: std::cell::OnceCell<Rc<RefCell<crate::hash_table::JavaHashSet>>>,
}

/// `ArrayList` として扱うが、JDK では別のクラスのリスト
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ListClass {
    #[default]
    Plain,
    Linked,
    Vector,
    Empty,
    Singleton,
    Copies,
    /// `unmodifiableList` で、元のリストが `LinkedList` か
    Unmodifiable { is_linked: bool },
    Sub,
    /// `Map.values()`
    Values(&'static str),
}

impl ListClass {
    /// 普通の `ArrayList` なら `None`
    pub(crate) fn name(self) -> Option<&'static str> {
        Some(match self {
            Self::Plain => return None,
            Self::Linked => "java.util.LinkedList",
            Self::Vector => "java.util.Vector",
            Self::Empty => "java.util.Collections$EmptyList",
            Self::Singleton => "java.util.Collections$SingletonList",
            Self::Copies => "java.util.Collections$CopiesList",
            Self::Unmodifiable { is_linked: true } => "java.util.Collections$UnmodifiableList",
            Self::Unmodifiable { is_linked: false } => "java.util.Collections$UnmodifiableRandomAccessList",
            Self::Sub => "java.util.ArrayList$SubList",
            Self::Values(name) => name,
        })
    }
}

/// `getClass()` で見えるクラスの名前。写したものには付かない
#[derive(Debug, Default)]
pub struct ClassLabel(pub(crate) Option<&'static str>);

impl Clone for ClassLabel {
    fn clone(&self) -> Self {
        Self(None)
    }
}

thread_local! {
    /// 片付けの途中なら、順番待ちのフィールド
    static WAITING_FIELDS: RefCell<Option<Vec<Vec<Value>>>> = const { RefCell::new(None) };
}

impl Fields {
    pub fn new(values: Vec<Value>) -> Self {
        Self {
            values: RefCell::new(values),
            array_type: Cell::new(None),
            list_class: Cell::default(),
            list_kind: Cell::new(None),
            mod_count: Cell::new(0),
            backing_set: std::cell::OnceCell::new(),
        }
    }

    pub(crate) fn list_class(&self) -> ListClass {
        self.list_class.get()
    }

    /// `ArrayDeque` か。`LinkedList` は含まない
    pub(crate) fn is_deque(&self) -> bool {
        self.list_kind.get() == Some(crate::vm::ListMutability::Deque)
    }

    pub(crate) fn set_list_class(&self, class: ListClass) {
        self.list_class.set(class);
    }

    pub(crate) fn array_type(&self) -> Option<ArrayType> {
        self.array_type.get()
    }

    /// 配列の型を覚える。すでに分かっていれば変えない
    pub(crate) fn tag(&self, array_type: ArrayType) {
        if self.array_type.get().is_some() {
            return;
        }
        self.array_type.set(Some(array_type));
        if array_type.dims > 1 {
            let inner = ArrayType { dims: array_type.dims - 1, ..array_type };
            for value in self.values.borrow().iter() {
                if let Value::Array(row) = value {
                    row.tag(inner);
                }
            }
        }
    }
}

impl std::ops::Deref for Fields {
    type Target = RefCell<Vec<Value>>;

    fn deref(&self) -> &Self::Target {
        &self.values
    }
}

impl Drop for Fields {
    fn drop(&mut self) {
        if !self.values.get_mut().iter().all(is_flat) {
            release(std::mem::take(self.values.get_mut()));
        }
    }
}

/// ほかの値とつながることのない値か
pub(crate) fn is_flat(value: &Value) -> bool {
    matches!(
        value,
        Value::Int(_)
            | Value::Long(_)
            | Value::Float(_)
            | Value::Double(_)
            | Value::Char(_)
            | Value::Bool(_)
            | Value::Str(_)
            | Value::Null
    )
}

/// 値を、Rust の再帰を使わずに片付ける
pub(crate) fn release(values: Vec<Value>) {
    let is_first = WAITING_FIELDS.with_borrow_mut(|waiting| match waiting {
        Some(waiting) => {
            waiting.push(values);
            false
        }
        None => {
            *waiting = Some(vec![values]);
            true
        }
    });
    if !is_first {
        return;
    }
    // 値を片付けると順番待ちが増えることがあるので、借りたままにしない
    while let Some(values) = WAITING_FIELDS.with_borrow_mut(|waiting| waiting.as_mut().and_then(Vec::pop)) {
        drop(values);
    }
    WAITING_FIELDS.set(None);
}

#[derive(Debug, Clone, Default)]
pub struct ThrowableState {
    pub suppressed: Vec<Value>,
    /// `initCause` で設定した原因
    pub cause: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct StringJoinerState {
    pub delimiter: String,
    pub prefix: String,
    pub suffix: String,
    pub empty_value: Option<String>,
    pub items: Vec<String>,
}

impl StringJoinerState {
    pub fn render(&self) -> String {
        if self.items.is_empty() {
            if let Some(ref ev) = self.empty_value {
                return ev.clone();
            }
        }
        let mut s = String::new();
        s.push_str(&self.prefix);
        s.push_str(&self.items.join(&self.delimiter));
        s.push_str(&self.suffix);
        s
    }
}

/// `Scanner` や `InputStreamReader` が読むところ
#[derive(Debug, Clone)]
pub enum Source {
    StdIn,
    Bytes(Rc<RefCell<ByteInState>>),
    Reader(Rc<RefCell<StringReaderState>>),
}

#[derive(Debug, Clone, Default)]
pub struct StringReaderState {
    /// UTF-16 の文字
    pub chars: Vec<u16>,
    /// `BufferedReader` で包まれていて、まとめて先に読むか
    pub buffers: bool,
    pub pos: usize,
    /// 足りなくなったら読むところ。`StringReader` なら `None`
    pub source: Option<Source>,
    pub decoder: crate::charset::Decoder,
    /// `mark()` で覚えた位置
    pub mark: Option<usize>,
    pub closed: bool,
}

#[derive(Debug, Clone)]
pub struct ByteInState {
    pub bytes: Vec<u8>,
    pub mark: usize,
    pub pos: usize,
}

#[derive(Debug, Clone)]
pub struct ScannerState {
    pub text: String,
    pub pos: usize,
    pub delimiter: Option<String>,
    /// 足りなくなったら読むところ
    pub source: Option<Source>,
    pub decoder: crate::charset::Decoder,
    pub closed: bool,
    /// 直前の `findInLine` で一致した部分（`match()` で返す）
    pub last_match: Option<Rc<MatcherState>>,
}

#[derive(Debug, Clone)]
pub struct HexFormatState {
    pub delimiter: String,
    pub uppercase: bool,
}

#[derive(Debug, Clone)]
pub struct BitSetState {
    pub bits: Vec<bool>,
}

#[derive(Debug, Clone)]
pub struct IntStatsState {
    pub count: u64,
    pub sum: i64,
    pub min: i64,
    pub max: i64,
}

impl Default for IntStatsState {
    fn default() -> Self {
        Self {
            count: 0,
            sum: 0,
            min: i64::from(i32::MAX),
            max: i64::from(i32::MIN),
        }
    }
}

impl IntStatsState {
    /// `LongSummaryStatistics` の最初の状態
    pub fn long() -> Self {
        Self { min: i64::MAX, max: i64::MIN, ..Self::default() }
    }
    pub fn accept(&mut self, v: i64) {
        self.count += 1;
        self.sum = self.sum.wrapping_add(v);
        if v < self.min {
            self.min = v;
        }
        if v > self.max {
            self.max = v;
        }
    }
    pub fn combine(&mut self, other: &Self) {
        if other.count == 0 {
            return;
        }
        self.count += other.count;
        self.sum += other.sum;
        if other.min < self.min {
            self.min = other.min;
        }
        if other.max > self.max {
            self.max = other.max;
        }
    }
}

#[derive(Debug, Clone)]
pub struct DoubleStatsState {
    pub count: u64,
    pub sum: f64,
    pub min: f64,
    pub max: f64,
}

impl Default for DoubleStatsState {
    fn default() -> Self {
        Self {
            count: 0,
            sum: 0.0,
            min: f64::INFINITY,
            max: f64::NEG_INFINITY,
        }
    }
}

impl DoubleStatsState {
    pub fn accept(&mut self, v: f64) {
        self.count += 1;
        self.sum += v;
        if v < self.min {
            self.min = v;
        }
        if v > self.max {
            self.max = v;
        }
    }
}

#[derive(Debug, Clone)]
pub struct MatcherState {
    pub pattern: String,
    pub flags: i32,
    pub input: String,
    pub search_pos: usize,
    pub last_groups: Option<Vec<Option<(usize, usize)>>>,
}

#[derive(Debug, Clone)]
pub struct IteratorState {
    pub backing: Rc<Fields>,
    pub index: usize,
    pub can_remove: bool,
    /// Set を走査しているとき、remove() で要素を取り除く先
    pub source_set: Option<Rc<RefCell<crate::hash_table::JavaHashSet>>>,
    /// PriorityQueue を走査しているとき
    pub queue: Option<QueueCursor>,
    /// 作ったときの、たどっているコレクションの変更回数
    pub expected_mod_count: u64,
}

/// PriorityQueue をたどるときの状態。`remove()` で並べ直したときに、もうたどった場所へ動いた要素は、最後に取り出す
#[derive(Debug, Clone)]
pub struct QueueCursor {
    pub queue: Rc<RefCell<PriorityQueueState>>,
    pub forgotten: Vec<Value>,
    /// 直前の `next()` が `forgotten` から取り出した要素
    pub taken: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct PriorityQueueState {
    /// `List` として扱うときにも、写さずに同じものを使う
    pub items: Rc<Fields>,
    pub comparator: Option<Rc<ClosureValue>>,
}

#[derive(Debug, Clone)]
pub struct StringTokenizerState {
    pub chars: Vec<char>,
    pub pos: usize,
    pub delimiters: Vec<char>,
    /// 区切り文字も、1文字のトークンとして返すか
    pub returns_delimiters: bool,
}

impl StringTokenizerState {
    /// 次のトークン。なければ `None`
    pub fn next_token(&mut self) -> Option<String> {
        let is_delimiter = |c: &char| self.delimiters.contains(c);
        let skipped = self.chars[self.pos..].iter().take_while(|c| !self.returns_delimiters && is_delimiter(c)).count();
        let start = self.pos + skipped;
        let len = match self.chars.get(start)? {
            c if is_delimiter(c) => 1,
            _ => self.chars[start..].iter().take_while(|c| !is_delimiter(c)).count(),
        };
        self.pos = start + len;
        Some(self.chars[start..self.pos].iter().collect())
    }
}

/// `Map.Entry`
#[derive(Debug)]
pub struct MapEntry {
    pub key: Value,
    pub value: RefCell<Value>,
    /// `entrySet()` から得たものなら、元の Map（`setValue` で書き換える）
    pub map: Option<Rc<RefCell<crate::hash_table::JavaHashMap>>>,
    /// 最後に見たときの、`map` の版
    pub seen: Cell<u64>,
    pub is_immutable: bool,
}

impl MapEntry {
    /// 今の値。`put` で書き換えられていれば、元の Map の値を取り込む
    pub fn value(&self) -> Value {
        if let Some(map) = self.map.as_ref().and_then(|m| m.try_borrow().ok()) {
            if self.seen.replace(map.version) != map.version {
                // 順序付きの Map は、並べ方が分からないので順に探す
                let found = if map.is_sorted() {
                    map.iter().find(|(k, _)| k.equals(&self.key)).map(|(_, v)| v)
                } else {
                    map.get_with(&self.key, |a, b| a.equals(b))
                };
                if let Some(value) = found {
                    self.value.replace(value.clone());
                }
            }
        }
        self.value.borrow().clone()
    }
}

#[derive(Debug, Clone)]
pub enum NativeValue {
    Random(Rc<RefCell<crate::random::JavaRandom>>),
    Uuid(String),
    StringJoiner(Rc<RefCell<StringJoinerState>>),
    BigDecimal {
        /// 正規化されていない絶対値の10進数字列（例: "12345"）
        digits: String,
        scale: i32,
        negative: bool,
    },
    BigInteger {
        /// 絶対値の10進数字列（先頭0なし、"0" は負でない）
        digits: String,
        negative: bool,
    },
    RoundingMode(String),
    LocalDate {
        year: i32,
        month: u8,
        day: u8,
    },
    LocalTime {
        hour: u8,
        minute: u8,
        second: u8,
        nano: u32,
    },
    LocalDateTime {
        year: i32,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
        nano: u32,
    },
    Instant {
        epoch_sec: i64,
        nano: u32,
    },
    Duration {
        seconds: i64,
        nanos: i32,
    },
    Period {
        years: i32,
        months: i32,
        days: i32,
    },
    DateTimeFormatter(Rc<crate::stdlib_time::DateFormat>),
    DayOfWeek(u8),
    /// 一度使った Stream の変数に残る値
    UsedStream,
    /// 複数の変数で共有している Stream
    SharedStream(Rc<RefCell<Value>>),
    /// `Class` オブジェクト（`getName()` の値）
    Class(String),
    Month(u8),
    ChronoUnit(String),
    /// `TextStyle` の定数の番号
    TextStyle(u8),
    /// `FormatStyle` の定数の番号
    FormatStyle(u8),
    /// `ja_JP` のような、`toString()` の値
    Locale(String),
    Pattern {
        pattern: String,
        flags: i32,
    },
    Matcher(Rc<RefCell<MatcherState>>),
    /// 対話中の `System.in`
    StdIn,
    Scanner(Rc<RefCell<ScannerState>>),
    Base64Encoder {
        url_safe: bool,
        padding: bool,
    },
    Base64Decoder {
        url_safe: bool,
    },
    HexFormat(HexFormatState),
    BitSet(Rc<RefCell<BitSetState>>),
    IntSummaryStatistics(Rc<RefCell<IntStatsState>>),
    LongSummaryStatistics(Rc<RefCell<IntStatsState>>),
    DoubleSummaryStatistics(Rc<RefCell<DoubleStatsState>>),
    OptionalLong(Option<i64>),
    OptionalInt(Option<i32>),
    OptionalDouble(Option<f64>),
    StringReader(Rc<RefCell<StringReaderState>>),
    BufferedReader(Rc<RefCell<StringReaderState>>),
    StringWriter(Rc<RefCell<String>>),
    /// `PrintWriter`・`PrintStream`・`BufferedWriter` など
    Output(Rc<crate::stdlib_output::Output>),
    ByteArrayInputStream(Rc<RefCell<ByteInState>>),
    ByteArrayOutputStream(Rc<RefCell<Vec<u8>>>),
    Charset(String),
    /// 種類と地域
    NumberFormat(Rc<RefCell<crate::stdlib_number_format::NumberFormatState>>),
    Year(i32),
    YearMonth { year: i32, month: u8 },
    MonthDay { month: u8, day: u8 },
    ZoneId(String),
    ZonedDateTime {
        year: i32,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
        nano: u32,
        zone: String,
        /// UTC との時差（秒）
        offset: i32,
    },
    MapEntry(Rc<MapEntry>),
    Iterator(Rc<RefCell<IteratorState>>),
    PriorityQueue(Rc<RefCell<PriorityQueueState>>),
    StringTokenizer(Rc<RefCell<StringTokenizerState>>),
}

impl NativeValue {
    pub fn builtin_class(&self) -> BuiltinClass {
        match self {
            NativeValue::Random(_) => BuiltinClass::Random,
            NativeValue::Uuid(_) => BuiltinClass::Uuid,
            NativeValue::StringJoiner(_) => BuiltinClass::StringJoiner,
            NativeValue::BigDecimal { .. } => BuiltinClass::BigDecimal,
            NativeValue::BigInteger { .. } => BuiltinClass::BigInteger,
            NativeValue::RoundingMode(_) => BuiltinClass::RoundingMode,
            NativeValue::LocalDate { .. } => BuiltinClass::LocalDate,
            NativeValue::LocalTime { .. } => BuiltinClass::LocalTime,
            NativeValue::LocalDateTime { .. } => BuiltinClass::LocalDateTime,
            NativeValue::Instant { .. } => BuiltinClass::Instant,
            NativeValue::Duration { .. } => BuiltinClass::Duration,
            NativeValue::Period { .. } => BuiltinClass::Period,
            NativeValue::DateTimeFormatter(_) => BuiltinClass::DateTimeFormatter,
            NativeValue::DayOfWeek(_) => BuiltinClass::DayOfWeek,
            NativeValue::Class(_) => BuiltinClass::Class,
            NativeValue::UsedStream | NativeValue::SharedStream(_) => BuiltinClass::Iterator,
            NativeValue::Month(_) => BuiltinClass::Month,
            NativeValue::ChronoUnit(_) => BuiltinClass::ChronoUnit,
            NativeValue::TextStyle(_) => BuiltinClass::TextStyle,
            NativeValue::FormatStyle(_) => BuiltinClass::FormatStyle,
            NativeValue::Locale(_) => BuiltinClass::Locale,
            NativeValue::Pattern { .. } => BuiltinClass::Pattern,
            NativeValue::Matcher(_) => BuiltinClass::Matcher,
            NativeValue::Scanner(_) => BuiltinClass::Scanner,
            NativeValue::Base64Encoder { .. } => BuiltinClass::Base64Encoder,
            NativeValue::Base64Decoder { .. } => BuiltinClass::Base64Decoder,
            NativeValue::HexFormat(_) => BuiltinClass::HexFormat,
            NativeValue::BitSet(_) => BuiltinClass::BitSet,
            NativeValue::IntSummaryStatistics(_) => BuiltinClass::IntSummaryStatistics,
            NativeValue::LongSummaryStatistics(_) => BuiltinClass::LongSummaryStatistics,
            NativeValue::DoubleSummaryStatistics(_) => BuiltinClass::DoubleSummaryStatistics,
            NativeValue::OptionalInt(_) => BuiltinClass::OptionalInt,
            NativeValue::OptionalLong(_) => BuiltinClass::OptionalLong,
            NativeValue::OptionalDouble(_) => BuiltinClass::OptionalDouble,
            NativeValue::StdIn => BuiltinClass::InputStream,
            NativeValue::StringReader(_) => BuiltinClass::StringReader,
            NativeValue::BufferedReader(_) => BuiltinClass::BufferedReader,
            NativeValue::StringWriter(_) => BuiltinClass::StringWriter,
            NativeValue::Output(o) => o.class,
            NativeValue::ByteArrayInputStream(_) => BuiltinClass::ByteArrayInputStream,
            NativeValue::ByteArrayOutputStream(_) => BuiltinClass::ByteArrayOutputStream,
            NativeValue::Charset(_) => BuiltinClass::Charset,
            NativeValue::NumberFormat(_) => BuiltinClass::DecimalFormat,
            NativeValue::Year(_) => BuiltinClass::Year,
            NativeValue::YearMonth { .. } => BuiltinClass::YearMonth,
            NativeValue::MonthDay { .. } => BuiltinClass::MonthDay,
            NativeValue::ZoneId(id) if !crate::zone::is_region(id) => BuiltinClass::ZoneOffset,
            NativeValue::ZoneId(_) => BuiltinClass::ZoneId,
            NativeValue::ZonedDateTime { .. } => BuiltinClass::ZonedDateTime,
            NativeValue::MapEntry(_) => BuiltinClass::MapEntry,
            NativeValue::Iterator(_) => BuiltinClass::Iterator,
            NativeValue::PriorityQueue(_) => BuiltinClass::PriorityQueue,
            NativeValue::StringTokenizer(_) => BuiltinClass::StringTokenizer,
        }
    }

    pub fn to_java_string(&self) -> String {
        match self {
            NativeValue::Random(_) => "java.util.Random".to_string(),
            NativeValue::Uuid(s) => s.clone(),
            NativeValue::StringJoiner(rc) => rc.borrow().render(),
            NativeValue::BigDecimal { digits, scale, negative } => {
                big_decimal_string(digits, *scale, *negative)
            }
            NativeValue::BigInteger { digits, negative } => {
                if *negative && digits != "0" {
                    format!("-{}", digits)
                } else {
                    digits.clone()
                }
            }
            NativeValue::RoundingMode(name) => name.clone(),
            NativeValue::LocalDate { year, month, day } => {
                format!("{}-{:02}-{:02}", iso_year(*year), month, day)
            }
            NativeValue::LocalTime { hour, minute, second, nano } => {
                format_local_time(*hour, *minute, *second, *nano)
            }
            NativeValue::LocalDateTime { year, month, day, hour, minute, second, nano } => {
                format!(
                    "{}-{:02}-{:02}T{}",
                    iso_year(*year),
                    month,
                    day,
                    format_local_time(*hour, *minute, *second, *nano)
                )
            }
            NativeValue::Instant { epoch_sec, nano } => {
                format_instant(*epoch_sec, *nano)
            }
            NativeValue::Duration { seconds, nanos } => format_duration(*seconds, *nanos),
            NativeValue::Period { years, months, days } => format_period(*years, *months, *days),
            NativeValue::DateTimeFormatter(format) => format!("DateTimeFormatter({})", format.pattern),
            NativeValue::DayOfWeek(d) => day_of_week_name(*d).to_string(),
            NativeValue::Class(name) => match name.as_str() {
                "int" | "long" | "short" | "byte" | "float" | "double" | "char" | "boolean" | "void" => name.clone(),
                _ => format!("class {name}"),
            },
            NativeValue::UsedStream | NativeValue::SharedStream(_) => "<Stream>".to_string(),
            NativeValue::Month(m) => month_name(*m).to_string(),
            NativeValue::ChronoUnit(u) => crate::stdlib_time::unit_display_name(u),
            NativeValue::TextStyle(s) => demitasse_core::types::TEXT_STYLES[usize::from(*s)].to_string(),
            NativeValue::FormatStyle(s) => demitasse_core::types::FORMAT_STYLES[usize::from(*s)].to_string(),
            NativeValue::Locale(tag) => tag.clone(),
            NativeValue::Pattern { pattern, .. } => pattern.clone(),
            NativeValue::Matcher(rc) => format!("Matcher[pattern={}]", rc.borrow().pattern),
            NativeValue::Scanner(_) => "java.util.Scanner".to_string(),
            NativeValue::Base64Encoder { .. } => "Base64.Encoder".to_string(),
            NativeValue::Base64Decoder { .. } => "Base64.Decoder".to_string(),
            NativeValue::HexFormat(_) => "HexFormat".to_string(),
            NativeValue::BitSet(rc) => {
                let st = rc.borrow();
                let indices: Vec<String> = st
                    .bits
                    .iter()
                    .enumerate()
                    .filter(|&(_, &b)| b)
                    .map(|(i, _)| i.to_string())
                    .collect();
                format!("{{{}}}", indices.join(", "))
            }
            NativeValue::IntSummaryStatistics(rc) | NativeValue::LongSummaryStatistics(rc) => {
                let st = rc.borrow();
                let avg = if st.count == 0 { 0.0 } else { st.sum as f64 / st.count as f64 };
                format!(
                    "{}{{count={}, sum={}, min={}, average={:.6}, max={}}}",
                    if matches!(self, NativeValue::IntSummaryStatistics(_)) { "IntSummaryStatistics" } else { "LongSummaryStatistics" },
                    st.count, st.sum, st.min, avg, st.max
                )
            }
            NativeValue::DoubleSummaryStatistics(rc) => {
                let st = rc.borrow();
                let avg = if st.count == 0 { 0.0 } else { st.sum / st.count as f64 };
                format!(
                    "DoubleSummaryStatistics{{count={}, sum={:.6}, min={:.6}, average={:.6}, max={:.6}}}",
                    st.count, st.sum, st.min, avg, st.max
                )
            }
            NativeValue::OptionalLong(opt) => match opt {
                Some(n) => format!("OptionalLong[{}]", n),
                None => "OptionalLong.empty".to_string(),
            },
            NativeValue::OptionalInt(opt) => match opt {
                Some(n) => format!("OptionalInt[{}]", n),
                None => "OptionalInt.empty".to_string(),
            },
            NativeValue::OptionalDouble(opt) => match opt {
                Some(d) => format!("OptionalDouble[{}]", format_java_double(*d)),
                None => "OptionalDouble.empty".to_string(),
            },
            NativeValue::StringReader(_) => "java.io.StringReader".to_string(),
            NativeValue::StdIn => "java.io.BufferedInputStream".to_string(),
            NativeValue::BufferedReader(_) => "java.io.BufferedReader".to_string(),
            NativeValue::StringWriter(rc) => rc.borrow().clone(),
            NativeValue::Output(o) => format!("java.io.{}@{:x}", o.class.display_name(), identity_hash(o)),
            NativeValue::ByteArrayInputStream(_) => "java.io.ByteArrayInputStream".to_string(),
            NativeValue::ByteArrayOutputStream(rc) => String::from_utf8_lossy(&rc.borrow()).into_owned(),
            NativeValue::Charset(s) => s.clone(),
            NativeValue::NumberFormat(rc) => format!("java.text.DecimalFormat@{:x}", identity_hash(rc)),
            NativeValue::Year(y) => format!("{:04}", y),
            NativeValue::YearMonth { year, month } => format!("{:04}-{:02}", year, month),
            NativeValue::MonthDay { month, day } => format!("--{:02}-{:02}", month, day),
            NativeValue::ZoneId(z) => z.clone(),
            NativeValue::ZonedDateTime { year, month, day, hour, minute, second, nano, zone, offset } => {
                let offset = if *offset == 0 { "Z".to_string() } else { crate::zone::offset_text(*offset, ":") };
                let zone = if crate::zone::is_region(zone) { format!("[{zone}]") } else { String::new() };
                let time = format_local_time(*hour, *minute, *second, *nano);
                format!("{}-{month:02}-{day:02}T{time}{offset}{zone}", iso_year(*year))
            }
            NativeValue::MapEntry(pair) => {
                format!("{}={}", pair.key.to_java_string(), pair.value().to_java_string())
            }
            NativeValue::Iterator(_) => "Iterator".to_string(),
            NativeValue::PriorityQueue(rc) => {
                let items = &rc.borrow().items;
                let parts: Vec<String> = items.borrow().iter().map(|v| v.to_java_string()).collect();
                format!("[{}]", parts.join(", "))
            }
            NativeValue::StringTokenizer(_) => "StringTokenizer".to_string(),
        }
    }

    pub fn equals(&self, other: &NativeValue) -> bool {
        match (self, other) {
            (NativeValue::Random(a), NativeValue::Random(b)) => Rc::ptr_eq(a, b),
            (NativeValue::PriorityQueue(a), NativeValue::PriorityQueue(b)) => Rc::ptr_eq(a, b),
            (NativeValue::Uuid(a), NativeValue::Uuid(b)) => a == b,
            (NativeValue::StringJoiner(a), NativeValue::StringJoiner(b)) => Rc::ptr_eq(a, b),
            (NativeValue::Output(a), NativeValue::Output(b)) => Rc::ptr_eq(a, b),
            (
                NativeValue::BigDecimal { digits: d1, scale: s1, negative: n1 },
                NativeValue::BigDecimal { digits: d2, scale: s2, negative: n2 },
            ) => d1 == d2 && s1 == s2 && n1 == n2,
            (
                NativeValue::BigInteger { digits: d1, negative: n1 },
                NativeValue::BigInteger { digits: d2, negative: n2 },
            ) => d1 == d2 && n1 == n2,
            (NativeValue::RoundingMode(a), NativeValue::RoundingMode(b)) => a == b,
            (
                NativeValue::LocalDate { year: y1, month: m1, day: d1 },
                NativeValue::LocalDate { year: y2, month: m2, day: d2 },
            ) => y1 == y2 && m1 == m2 && d1 == d2,
            (
                NativeValue::LocalTime { hour: h1, minute: m1, second: s1, nano: n1 },
                NativeValue::LocalTime { hour: h2, minute: m2, second: s2, nano: n2 },
            ) => h1 == h2 && m1 == m2 && s1 == s2 && n1 == n2,
            (
                NativeValue::LocalDateTime { year: y1, month: mo1, day: d1, hour: h1, minute: mi1, second: s1, nano: n1 },
                NativeValue::LocalDateTime { year: y2, month: mo2, day: d2, hour: h2, minute: mi2, second: s2, nano: n2 },
            ) => y1 == y2 && mo1 == mo2 && d1 == d2 && h1 == h2 && mi1 == mi2 && s1 == s2 && n1 == n2,
            (
                NativeValue::Instant { epoch_sec: s1, nano: n1 },
                NativeValue::Instant { epoch_sec: s2, nano: n2 },
            ) => s1 == s2 && n1 == n2,
            (
                NativeValue::Duration { seconds: s1, nanos: n1 },
                NativeValue::Duration { seconds: s2, nanos: n2 },
            ) => s1 == s2 && n1 == n2,
            (
                NativeValue::Period { years: y1, months: m1, days: d1 },
                NativeValue::Period { years: y2, months: m2, days: d2 },
            ) => y1 == y2 && m1 == m2 && d1 == d2,
            (NativeValue::DateTimeFormatter(a), NativeValue::DateTimeFormatter(b)) => a == b,
            (NativeValue::DayOfWeek(a), NativeValue::DayOfWeek(b)) => a == b,
            (NativeValue::Class(a), NativeValue::Class(b)) => a == b,
            (NativeValue::Month(a), NativeValue::Month(b)) => a == b,
            (NativeValue::ChronoUnit(a), NativeValue::ChronoUnit(b)) => a == b,
            (NativeValue::TextStyle(a), NativeValue::TextStyle(b)) => a == b,
            (NativeValue::FormatStyle(a), NativeValue::FormatStyle(b)) => a == b,
            (NativeValue::Locale(a), NativeValue::Locale(b)) => a == b,
            (
                NativeValue::Pattern { pattern: p1, flags: f1 },
                NativeValue::Pattern { pattern: p2, flags: f2 },
            ) => p1 == p2 && f1 == f2,
            (NativeValue::Matcher(a), NativeValue::Matcher(b)) => Rc::ptr_eq(a, b),
            (NativeValue::Scanner(a), NativeValue::Scanner(b)) => Rc::ptr_eq(a, b),
            (NativeValue::NumberFormat(a), NativeValue::NumberFormat(b)) => *a.borrow() == *b.borrow(),
            (NativeValue::MapEntry(a), NativeValue::MapEntry(b)) => {
                a.key.equals(&b.key) && a.value().equals(&b.value())
            }
            (NativeValue::BitSet(a), NativeValue::BitSet(b)) => {
                // 末尾の 0 の数は、比較に関係しない
                let (a, b) = (a.borrow(), b.borrow());
                let used = |bits: &[bool]| bits.iter().rposition(|&bit| bit).map_or(0, |i| i + 1);
                a.bits[..used(&a.bits)] == b.bits[..used(&b.bits)]
            }
            (NativeValue::OptionalInt(a), NativeValue::OptionalInt(b)) => a == b,
            (NativeValue::OptionalLong(a), NativeValue::OptionalLong(b)) => a == b,
            (NativeValue::OptionalDouble(a), NativeValue::OptionalDouble(b)) => a == b,
            (NativeValue::Charset(a), NativeValue::Charset(b)) => a == b,
            (NativeValue::Year(a), NativeValue::Year(b)) => a == b,
            (NativeValue::YearMonth { year: y1, month: m1 }, NativeValue::YearMonth { year: y2, month: m2 }) => y1 == y2 && m1 == m2,
            (NativeValue::MonthDay { month: m1, day: d1 }, NativeValue::MonthDay { month: m2, day: d2 }) => m1 == m2 && d1 == d2,
            (NativeValue::ZoneId(a), NativeValue::ZoneId(b)) => a == b,
            (NativeValue::ZonedDateTime { .. }, NativeValue::ZonedDateTime { .. }) => self.to_java_string() == other.to_java_string(),
            _ => false,
        }
    }
}

pub fn day_of_week_name(d: u8) -> &'static str {
    match d {
        1 => "MONDAY",
        2 => "TUESDAY",
        3 => "WEDNESDAY",
        4 => "THURSDAY",
        5 => "FRIDAY",
        6 => "SATURDAY",
        7 => "SUNDAY",
        _ => "MONDAY",
    }
}

pub fn month_name(m: u8) -> &'static str {
    match m {
        1 => "JANUARY",
        2 => "FEBRUARY",
        3 => "MARCH",
        4 => "APRIL",
        5 => "MAY",
        6 => "JUNE",
        7 => "JULY",
        8 => "AUGUST",
        9 => "SEPTEMBER",
        10 => "OCTOBER",
        11 => "NOVEMBER",
        12 => "DECEMBER",
        _ => "JANUARY",
    }
}

/// `BigDecimal.toString()`。指数を使うかどうかは JDK と同じ規則で決める
fn big_decimal_string(digits: &str, scale: i32, negative: bool) -> String {
    let exponent = digits.len() as i64 - 1 - i64::from(scale);
    if scale >= 0 && exponent >= -6 {
        return format_big_decimal(digits, scale, negative);
    }
    let sign = if negative && digits != "0" { "-" } else { "" };
    let (first, rest) = digits.split_at(1);
    let point = if rest.is_empty() { "" } else { "." };
    let exponent = if exponent == 0 { String::new() } else { format!("E{exponent:+}") };
    format!("{sign}{first}{point}{rest}{exponent}")
}

/// 小数点だけを使って表す（`toPlainString`）
pub fn format_big_decimal(digits: &str, scale: i32, negative: bool) -> String {
    let sign = if negative && digits != "0" { "-" } else { "" };
    if scale == 0 || (scale < 0 && digits == "0") {
        return format!("{}{}", sign, digits);
    }
    if scale > 0 {
        let sc = scale as usize;
        if digits.len() <= sc {
            let zeros = "0".repeat(sc - digits.len());
            format!("{}0.{}{}", sign, zeros, digits)
        } else {
            let split = digits.len() - sc;
            format!("{}{}.{}", sign, &digits[..split], &digits[split..])
        }
    } else {
        let zeros = "0".repeat((-scale) as usize);
        format!("{}{}{}", sign, digits, zeros)
    }
}

/// ISO 8601 の年。5桁以上なら `+` を付ける
fn iso_year(year: i32) -> String {
    match year {
        10_000.. => format!("+{year}"),
        0.. => format!("{year:04}"),
        _ => format!("{year:05}"),
    }
}

/// 秒の小数部。3桁・6桁・9桁のうち、足りる最も短いもの
fn fraction(nano: u32) -> String {
    match nano {
        _ if nano % 1_000_000 == 0 => format!("{:03}", nano / 1_000_000),
        _ if nano % 1000 == 0 => format!("{:06}", nano / 1000),
        _ => format!("{nano:09}"),
    }
}

fn format_local_time(hour: u8, minute: u8, second: u8, nano: u32) -> String {
    if nano > 0 {
        format!("{hour:02}:{minute:02}:{second:02}.{}", fraction(nano))
    } else if second > 0 {
        format!("{:02}:{:02}:{:02}", hour, minute, second)
    } else {
        format!("{:02}:{:02}", hour, minute)
    }
}

fn format_instant(epoch_sec: i64, nano: u32) -> String {
    let days = epoch_sec.div_euclid(86400);
    let secs_of_day = epoch_sec.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    let hour = (secs_of_day / 3600) as u8;
    let minute = ((secs_of_day % 3600) / 60) as u8;
    let second = (secs_of_day % 60) as u8;
    if nano > 0 {
        format!("{y:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}.{}Z", fraction(nano))
    } else {
        format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", y, m, d, hour, minute, second)
    }
}

pub fn civil_from_days(z: i64) -> (i32, u8, u8) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u8, d as u8)
}

fn format_duration(seconds: i64, nanos: i32) -> String {
    if seconds == 0 && nanos == 0 {
        return "PT0S".to_string();
    }
    // -5秒と3ナノ秒は、-4.999999997秒と表す
    let is_borrowed = seconds < 0 && nanos > 0;
    let (seconds, nanos) = if is_borrowed { (seconds + 1, 1_000_000_000 - nanos) } else { (seconds, nanos) };
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    let mut s = String::from("PT");
    if hours != 0 {
        s.push_str(&format!("{}H", hours));
    }
    if minutes != 0 {
        s.push_str(&format!("{}M", minutes));
    }
    if secs != 0 || nanos != 0 || (hours == 0 && minutes == 0) {
        if nanos == 0 {
            s.push_str(&format!("{}S", secs));
        } else {
            let frac = format!("{:09}", nanos.abs());
            let trimmed = frac.trim_end_matches('0');
            let sign = if is_borrowed && secs == 0 { "-" } else { "" };
            s.push_str(&format!("{sign}{secs}.{trimmed}S"));
        }
    }
    s
}

fn format_period(years: i32, months: i32, days: i32) -> String {
    if years == 0 && months == 0 && days == 0 {
        return "P0D".to_string();
    }
    let mut s = String::from("P");
    if years != 0 {
        s.push_str(&format!("{}Y", years));
    }
    if months != 0 {
        s.push_str(&format!("{}M", months));
    }
    if days != 0 {
        s.push_str(&format!("{}D", days));
    }
    s
}

#[derive(Debug, Clone)]
pub enum ClosureValue {
    Function {
        func_id: u16,
        captures: Vec<Value>,
    },
    /// 関数型インターフェースを実装したオブジェクトのメソッド
    Method {
        receiver: Value,
        func_id: u16,
    },
    /// 同じ引数で順に呼ぶ（`Consumer.andThen`）
    Sequence(Rc<ClosureValue>, Rc<ClosureValue>),
    Negate(Rc<ClosureValue>),
    And(Rc<ClosureValue>, Rc<ClosureValue>),
    Or(Rc<ClosureValue>, Rc<ClosureValue>),
    AndThen(Rc<ClosureValue>, Rc<ClosureValue>),
    Compose(Rc<ClosureValue>, Rc<ClosureValue>),
    Comparing(Rc<ClosureValue>),
    ComparingWith(Rc<ClosureValue>, Rc<ClosureValue>),
    Reversed(Rc<ClosureValue>),
    ReverseNatural,
    Natural,
    CaseInsensitiveOrder,
    ThenComparing(Rc<ClosureValue>, Rc<ClosureValue>),
    /// `Comparator.nullsFirst` / `nullsLast`
    NullsOrder { order: Rc<ClosureValue>, nulls_first: bool },
    /// `BinaryOperator.maxBy` / `minBy`
    PickBy { order: Rc<ClosureValue>, max: bool },
}

impl Value {
    pub fn str(s: impl Into<String>) -> Self {
        Value::Str(Rc::new(s.into()))
    }

    pub fn new_array(elems: Vec<Value>) -> Self {
        Value::Array(Rc::new(Fields::new(elems)))
    }

    /// `source` と同じ型の配列
    pub(crate) fn array_like(source: &Fields, elems: Vec<Value>) -> Self {
        let array = Fields::new(elems);
        array.array_type.set(source.array_type());
        Value::Array(Rc::new(array))
    }

    pub fn new_list(elems: Vec<Value>) -> Self {
        Value::List(Rc::new(Fields::new(elems)))
    }

    pub fn new_set(elems: Vec<Value>) -> Self {
        Value::Set(Rc::new(RefCell::new(crate::hash_table::JavaHashSet::from_elems(elems))))
    }

    pub fn new_map(entries: Vec<(Value, Value)>) -> Self {
        Value::Map(Rc::new(RefCell::new(crate::hash_table::JavaHashMap::from_entries(entries))))
    }

    pub fn new_sb(initial: String) -> Self {
        Value::StringBuilder(Rc::new(RefCell::new(initial)))
    }

    pub fn new_object(class_id: u16, fields: Vec<Value>) -> Self {
        Value::Object {
            class_id,
            fields: Rc::new(Fields::new(fields)),
        }
    }

    /// Java 互換の文字列表現へ変換する
    pub fn to_java_string(&self) -> String {
        match self {
            Value::Int(n) => n.to_string(),
            Value::Long(n) => n.to_string(),
            Value::Float(f) => format_java_float(*f),
            Value::Double(d) => format_java_double(*d),
            Value::Char(c) => char::from_u32(*c as u32).unwrap_or('\u{FFFD}').to_string(),
            Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            Value::Str(s) => (**s).clone(),
            Value::Array(rc) => {
                let prefix = array_class_name(rc);
                format!("{}@{:x}", prefix, identity_hash(rc))
            }
            Value::List(rc) => {
                let borrow = rc.borrow();
                let mut out = String::from("[");
                for (i, el) in borrow.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&el.to_java_string());
                }
                out.push(']');
                out
            }
            Value::Set(rc) => {
                let borrow = rc.borrow();
                let mut out = String::from("[");
                for (i, el) in borrow.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&el.to_java_string());
                }
                out.push(']');
                out
            }
            Value::Map(rc) => {
                let borrow = rc.borrow();
                let mut out = String::from("{");
                for (i, (k, v)) in borrow.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&k.to_java_string());
                    out.push('=');
                    out.push_str(&v.to_java_string());
                }
                out.push('}');
                out
            }
            Value::Optional(opt) => match opt {
                Some(v) => format!("Optional[{}]", v.to_java_string()),
                None => "Optional.empty".to_string(),
            },
            Value::Stream(_) | Value::LazyStream(_) => "<Stream>".to_string(),
            Value::StringBuilder(rc) => rc.borrow().clone(),
            Value::Closure(_) => "<lambda>".to_string(),
            Value::Native(n) => n.to_java_string(),
            Value::Object { class_id, .. } => format!("Object#{}", class_id),
            Value::Exception { ex_type, message, .. } => match message {
                Some(m) => format!("{}: {}", ex_type, m),
                None => ex_type.clone(),
            },
            Value::Null => "null".to_string(),
        }
    }

    /// Arrays.toString 形式
    pub fn array_to_string(&self, deep: bool) -> String {
        match self {
            Value::Null => "null".to_string(),
            Value::Array(rc) => {
                let borrow = rc.borrow();
                let mut out = String::from("[");
                for (i, el) in borrow.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    if deep && matches!(el, Value::Array(_)) {
                        out.push_str(&el.array_to_string(true));
                    } else {
                        out.push_str(&el.to_java_string());
                    }
                }
                out.push(']');
                out
            }
            other => other.to_java_string(),
        }
    }

    pub fn as_int(&self) -> Option<i32> {
        match self {
            Value::Int(n) => Some(*n),
            Value::Long(n) => Some(*n as i32),
            Value::Char(c) => Some(*c as i32),
            _ => None,
        }
    }

    pub fn as_long(&self) -> Option<i64> {
        match self {
            Value::Long(n) => Some(*n),
            Value::Int(n) => Some(*n as i64),
            _ => None,
        }
    }

    pub fn as_float(&self) -> Option<f32> {
        match self {
            Value::Float(f) => Some(*f),
            Value::Double(d) => Some(*d as f32),
            Value::Long(n) => Some(*n as f32),
            Value::Int(n) => Some(*n as f32),
            _ => None,
        }
    }

    pub fn as_double(&self) -> Option<f64> {
        match self {
            Value::Double(d) => Some(*d),
            Value::Float(f) => Some(*f as f64),
            Value::Long(n) => Some(*n as f64),
            Value::Int(n) => Some(*n as f64),
            _ => None,
        }
    }

    pub fn as_char(&self) -> Option<char> {
        match self {
            Value::Char(c) => char::from_u32(*c as u32),
            _ => None,
        }
    }

    pub fn as_char_u16(&self) -> Option<u16> {
        match self {
            Value::Char(c) => Some(*c),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn equals(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Long(a), Value::Long(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            (Value::Double(a), Value::Double(b)) => a == b,
            (Value::Char(a), Value::Char(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => **a == **b,
            (Value::Array(a), Value::Array(b)) => Rc::ptr_eq(a, b),
            (Value::List(a), Value::List(b)) => Rc::ptr_eq(a, b),
            (Value::Set(a), Value::Set(b)) => Rc::ptr_eq(a, b),
            (Value::Map(a), Value::Map(b)) => Rc::ptr_eq(a, b),
            (Value::Optional(a), Value::Optional(b)) => match (a, b) {
                (None, None) => true,
                (Some(x), Some(y)) => x.equals(y),
                _ => false,
            },
            (Value::StringBuilder(a), Value::StringBuilder(b)) => Rc::ptr_eq(a, b),
            (Value::Closure(a), Value::Closure(b)) => Rc::ptr_eq(a, b),
            (Value::Native(a), Value::Native(b)) => a.equals(b),
            (
                Value::Object {
                    class_id: ca,
                    fields: fa,
                },
                Value::Object {
                    class_id: cb,
                    fields: fb,
                },
            ) => ca == cb && Rc::ptr_eq(fa, fb),
            (
                Value::Exception { state: a, .. },
                Value::Exception { state: b, .. },
            ) => Rc::ptr_eq(a, b),
            (Value::Null, Value::Null) => true,
            _ => false,
        }
    }

    /// Reference equality for Java `==` operator (`String` uses `Rc::ptr_eq`).
    pub fn ref_equals(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Str(a), Value::Str(b)) => Rc::ptr_eq(a, b),
            _ => self.equals(other),
        }
    }
}

/// 同じオブジェクトなら常に同じ値になる、`Object.hashCode()` の値
pub fn identity_hash<T: ?Sized>(rc: &Rc<T>) -> i32 {
    ((Rc::as_ptr(rc) as *const () as usize >> 3) & 0x7fff_ffff) as i32
}

/// 最も短い表記が1桁なら、JDK は2桁までのうち、元の値に最も近いものを使う（`1.4E-45`）
fn scientific<T: std::fmt::LowerExp + std::str::FromStr + PartialEq>(value: T) -> String {
    let shortest = format!("{value:e}");
    let two_digits = format!("{value:.1e}");
    match two_digits.parse::<T>() {
        Ok(parsed) if !shortest.contains('.') && !two_digits.contains(".0e") && parsed == value => two_digits,
        _ => shortest,
    }
}

/// `[I` や `[Ljava.lang.String;` など、`getClass().getName()` の形の配列の型
fn array_class_name(array: &Fields) -> String {
    let object = |name: &str| format!("Ljava.lang.{name};");
    if let Some(ArrayType { base, dims }) = array.array_type() {
        let elem = match base {
            ArrayBase::Primitive(letter) => char::from(letter).to_string(),
            ArrayBase::Boxed(letter) => object(match letter {
                b'I' => "Integer",
                b'J' => "Long",
                b'F' => "Float",
                b'D' => "Double",
                b'C' => "Character",
                b'Z' => "Boolean",
                b'B' => "Byte",
                _ => "Short",
            }),
            ArrayBase::String => object("String"),
            _ => object("Object"),
        };
        return "[".repeat(usize::from(dims)) + &elem;
    }
    let elem = match array.borrow().first() {
        Some(Value::Int(_)) => "I".to_string(),
        Some(Value::Long(_)) => "J".to_string(),
        Some(Value::Double(_)) => "D".to_string(),
        Some(Value::Float(_)) => "F".to_string(),
        Some(Value::Bool(_)) => "Z".to_string(),
        Some(Value::Char(_)) => "C".to_string(),
        Some(Value::Str(_)) => object("String"),
        Some(Value::Array(inner)) => array_class_name(inner),
        _ => object("Object"),
    };
    format!("[{elem}")
}

/// 全角数字なども含めた、10進数の数字の値
pub(crate) fn decimal_digit(c: char) -> Option<u32> {
    // 各文字体系の `0` の文字コード
    const ZEROS: [u32; 24] = [
        0x30, 0x660, 0x6F0, 0x7C0, 0x966, 0x9E6, 0xA66, 0xAE6, 0xB66, 0xBE6, 0xC66, 0xCE6, 0xD66, 0xDE6, 0xE50, 0xED0,
        0xF20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0xA620, 0xFF10,
    ];
    ZEROS.iter().find_map(|zero| (c as u32).checked_sub(*zero).filter(|d| *d < 10))
}

fn format_java_float(f: f32) -> String {
    if f.is_nan() {
        return "NaN".to_string();
    }
    if f.is_infinite() {
        return if f.is_sign_positive() {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    if f == 0.0 {
        return if f.is_sign_negative() {
            "-0.0".to_string()
        } else {
            "0.0".to_string()
        };
    }
    let neg = f.is_sign_negative();
    let abs = f.abs();
    let sci = scientific(abs);
    let (mantissa, exp_str) = match sci.split_once('e') {
        Some(pair) => pair,
        None => return format!("{}", f),
    };
    let exp: i32 = exp_str.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(|&c| c != '.').collect();
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if (-3..7).contains(&exp) {
        if exp >= 0 {
            let int_len = (exp + 1) as usize;
            if digits.len() <= int_len {
                out.push_str(&digits);
                for _ in 0..(int_len - digits.len()) {
                    out.push('0');
                }
                out.push_str(".0");
            } else {
                out.push_str(&digits[..int_len]);
                out.push('.');
                out.push_str(&digits[int_len..]);
            }
        } else {
            out.push_str("0.");
            for _ in 0..((-exp - 1) as usize) {
                out.push('0');
            }
            out.push_str(&digits);
        }
    } else {
        let mut chars = digits.chars();
        if let Some(first) = chars.next() {
            out.push(first);
            out.push('.');
            let rest: String = chars.collect();
            if rest.is_empty() {
                out.push('0');
            } else {
                out.push_str(&rest);
            }
            out.push('E');
            out.push_str(&exp.to_string());
        }
    }
    out
}

fn format_java_double(d: f64) -> String {
    if d.is_nan() {
        return "NaN".to_string();
    }
    if d.is_infinite() {
        return if d.is_sign_positive() {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    if d == 0.0 {
        return if d.is_sign_negative() {
            "-0.0".to_string()
        } else {
            "0.0".to_string()
        };
    }
    let neg = d.is_sign_negative();
    let abs = d.abs();
    if abs.to_bits() == 1 {
        return if neg {
            "-4.9E-324".to_string()
        } else {
            "4.9E-324".to_string()
        };
    }
    let sci = scientific(abs);
    let (mantissa, exp_str) = match sci.split_once('e') {
        Some(pair) => pair,
        None => return format!("{}", d),
    };
    let exp: i32 = exp_str.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(|&c| c != '.').collect();
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if (-3..7).contains(&exp) {
        if exp >= 0 {
            let int_len = (exp + 1) as usize;
            if digits.len() <= int_len {
                out.push_str(&digits);
                for _ in 0..(int_len - digits.len()) {
                    out.push('0');
                }
                out.push_str(".0");
            } else {
                out.push_str(&digits[..int_len]);
                out.push('.');
                out.push_str(&digits[int_len..]);
            }
        } else {
            out.push_str("0.");
            for _ in 0..((-exp - 1) as usize) {
                out.push('0');
            }
            out.push_str(&digits);
        }
    } else {
        let mut chars = digits.chars();
        if let Some(first) = chars.next() {
            out.push(first);
            out.push('.');
            let rest: String = chars.collect();
            if rest.is_empty() {
                out.push('0');
            } else {
                out.push_str(&rest);
            }
            out.push('E');
            out.push_str(&exp.to_string());
        }
    }
    out
}
