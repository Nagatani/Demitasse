use crate::types::{BuiltinClass, ElemType};

/// 組み込み（ホスト）関数 ID
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinId {
    IoPrintln,
    IoPrintlnEmpty,
    IoPrint,
    IoPrintf,
    IoReadln,
    IoReadlnPrompt,
    IntegerParseInt,
    DoubleParseDouble,
    MathAbsInt,
    MathAbsDouble,
    MathMaxInt,
    MathMaxDouble,
    MathMinInt,
    MathMinDouble,
    MathSqrt,
    MathPow,
    MathFloor,
    MathCeil,
    MathRound,
    MathRandom,
    ArraysToString,
    ArraysDeepToString,
    ArraysSort,
    StrLength,
    StrCharAt,
    StrSubstring1,
    StrSubstring2,
    StrEquals,
    StrEqualsIgnoreCase,
    StrContains,
    StrIndexOf,
    StrReplace,
    StrToUpperCase,
    StrToLowerCase,
    StrTrim,
    StrSplit,
    StrIsEmpty,
    StrFormat,
    StrStrip,
    StrStripLeading,
    StrStripTrailing,
    StrIsBlank,
    StrStartsWith,
    StrEndsWith,
    StrRepeat,
    ListNew,
    ListCopy,
    ListAdd,
    ListAddAt,
    ListGet,
    ListSet,
    ListRemove,
    ListRemoveValue,
    ListSize,
    ListIsEmpty,
    ListContains,
    ListClear,
    ListModCount,
    ListCheckModCount,
    SetNew,
    SetCopy,
    SetAdd,
    SetRemove,
    SetContains,
    SetSize,
    SetIsEmpty,
    SetClear,
    SetToList,
    MapNew,
    MapPut,
    MapGet,
    MapGetOrDefault,
    MapContainsKey,
    MapContainsValue,
    MapRemove,
    MapSize,
    MapIsEmpty,
    MapClear,
    MapKeySet,
    MapValues,
    SbNew,
    SbNewFromStr,
    SbAppend,
    SbToString,
    SbLength,
    SbReverse,
    FuncNegate,
    FuncAnd,
    FuncOr,
    FuncAndThen,
    FuncCompose,
    OptOf,
    OptEmpty,
    OptOfNullable,
    OptIsPresent,
    OptIsEmpty,
    OptGet,
    OptOrElse,
    OptOrElseGet,
    OptIfPresent,
    OptIfPresentOrElse,
    OptMap,
    OptFlatMap,
    OptFilter,
    StreamFromCollection,
    StreamRange,
    StreamRangeClosed,
    StreamFilter,
    StreamMap,
    StreamFlatMap,
    StreamDistinct,
    StreamSorted,
    StreamSortedBy,
    StreamLimit,
    StreamSkip,
    StreamPeek,
    StreamToList,
    StreamToUnmodifiableList,
    StreamToSet,
    StreamJoining,
    StreamForEach,
    StreamCount,
    StreamReduceWithIdentity,
    StreamReduceOptional,
    StreamFindFirst,
    StreamAnyMatch,
    StreamAllMatch,
    StreamNoneMatch,
    StreamSum,
    StreamAverage,
    StreamMin,
    StreamMax,
    StreamMinBy,
    StreamMaxBy,
    ListForEach,
    ListRemoveIf,
    ListSortBy,
    CompComparing,
    CompReversed,
    CompThenComparing,
}

/// 定数プールに格納される値
#[derive(Debug, Clone, PartialEq)]
pub enum Constant {
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    String(String),
}

/// instanceof / キャスト検査用の型タグ
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeTag {
    String,
    Int,
    Byte,
    Short,
    Long,
    Float,
    Double,
    Char,
    Boolean,
    Class(u16),
    Builtin(BuiltinClass),
    /// 組み込み例外（`exceptions::BUILTIN_EXCEPTIONS` での位置）
    Exception(u8),
    /// 配列。要素の型が分からなければ `None`
    Array(Option<ArrayType>),
    List,
    Collection,
    Set,
    Map,
    Optional,
    Object,
    Number,
    Comparable,
    CharSequence,
    StringBuilder,
    Stream,
    /// 列挙型と record の、どれか
    Enum,
    Record,
    /// 標準の関数型インターフェース（`functional::kind_of` の番号）
    Functional(u8),
}

/// 配列の型。`int[][]` なら、`int` と 2
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArrayType {
    pub base: ArrayBase,
    pub dims: u8,
}

/// 配列の要素の型。基本型とラッパー型は、JVM の1文字の名前（`I` など）で表す
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrayBase {
    Primitive(u8),
    Boxed(u8),
    String,
    Object,
    Class(u16),
    Exception(u8),
    Builtin(BuiltinClass),
    /// `List` など、区別しない参照型
    Other,
}

/// スタックマシン VM 命令セット
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpCode {
    PushConst(u16),
    PushInt(i32),
    PushChar(u16),
    PushTrue,
    PushFalse,
    PushNull,
    Pop,
    Dup,
    /// スタック上位2要素を複製する（[a, b] -> [a, b, a, b]）
    Dup2,

    LoadLocal(u16),
    StoreLocal(u16),
    LoadGlobal(u16),
    StoreGlobal(u16),

    AddInt,
    SubInt,
    MulInt,
    DivInt,
    ModInt,
    NegInt,
    BitAnd,
    BitOr,
    BitXor,
    BitNot,
    ShlInt,
    ShrInt,
    UshrInt,

    AddLong,
    SubLong,
    MulLong,
    DivLong,
    ModLong,
    NegLong,
    BitAndLong,
    BitOrLong,
    BitXorLong,
    BitNotLong,
    ShlLong,
    ShrLong,
    UshrLong,

    AddFloat,
    SubFloat,
    MulFloat,
    DivFloat,
    ModFloat,
    NegFloat,

    AddDouble,
    SubDouble,
    MulDouble,
    DivDouble,
    ModDouble,
    NegDouble,

    IntToLong,
    LongToInt,
    IntToFloat,
    LongToFloat,
    LongToDouble,
    FloatToDouble,
    DoubleToFloat,
    FloatToInt,
    FloatToLong,
    DoubleToLong,
    IntToDouble,
    DoubleToInt,
    IntToByte,
    IntToShort,
    CharToInt,
    IntToChar,
    ToString,
    ConcatStr,

    Eq,
    Ne,
    LtInt,
    LeInt,
    GtInt,
    GeInt,
    LtLong,
    LeLong,
    GtLong,
    GeLong,
    LtFloat,
    LeFloat,
    GtFloat,
    GeFloat,
    LtDouble,
    LeDouble,
    GtDouble,
    GeDouble,
    Not,

    /// 相対オフセットジャンプ（現在命令の次の IP を基準に加算）
    Jump(i32),
    /// スタックトップをポップし、false ならジャンプ
    JumpIfFalse(i32),
    /// スタックトップをポップし、true ならジャンプ
    JumpIfTrue(i32),
    /// 例外ハンドラを登録（例外型名の定数インデックス, catch 先頭への相対オフセット）
    EnterTry(u16, i32),
    /// 直近の例外ハンドラを解除（pop する個数）
    LeaveTry(u8),
    /// スタックトップの例外オブジェクトを送出する
    Throw,
    /// 実行時型チェック（instanceof）
    InstanceOf(TypeTag),
    /// 参照型キャストの実行時チェック（失敗時 ClassCastException）
    CheckCast(TypeTag),
    /// switch の対象が null なら NullPointerException
    SwitchNullCheck,
    /// 基本型へのアンボクシング時の null チェック（null なら NullPointerException）
    UnboxCheck,

    Call(u16, u8),
    /// 動的ディスパッチ（method_name の定数プールインデックス, 引数数（this 含む）,
    /// レシーバがラムダのときに呼ぶ default メソッドの func_id（なければ `NO_DEFAULT_METHOD`））
    CallVirtual(u16, u8, u16),
    /// クラスの static 初期化を（未実行なら）実行する
    InitClass(u16),
    /// クロージャ生成（func_id, キャプチャ変数数）
    MakeClosure(u16, u8),
    /// クロージャ呼び出し（スタック上に [closure, arg0, ..., argN-1]）
    CallClosure(u8),
    CallBuiltin(BuiltinId, u8),
    /// 汎用標準ライブラリ呼び出し（関数名の定数プールインデックス, 引数数）
    CallNative(u16, u8),
    NewObject(u16),
    GetField(u16),
    SetField(u16),
    NewArray(ElemType),
    NewArray2D(ElemType),
    BuildArray(u16),
    /// スタックの先頭の配列に、作ったときの型を覚えさせる
    TagArray(ArrayType),
    BuildList(u16),
    BuildSet(u16),
    BuildMap(u16),
    ArrayGet,
    ArraySet,
    ArrayLen,
    Return,
    ReturnVoid,

    // ===== ループ高速化用スーパー命令 =====
    IncLocalInt(u16, i32),
    IncLocalLong(u16, i32),
    AddAssignLocalInt(u16),
    AddAssignLocalLong(u16),
    AddAssignLocalDouble(u16),
    JumpIfGeLocalInt(u16, u16, i32),
    JumpIfGtLocalInt(u16, u16, i32),
    JumpIfGeLocalIntConst(u16, i32, i32),
    JumpIfGtLocalIntConst(u16, i32, i32),
    JumpIfGeLocalLong(u16, u16, i32),
    JumpIfGtLocalLong(u16, u16, i32),
    LoadLocalModIntConst(u16, i32),
    LoadLocalModLongConst(u16, i32),
    ArrayGetLocal(u16, u16),
    ArraySetLocalPop(u16, u16),
}

impl OpCode {
    /// ローカル変数のスロット番号を `f` で付け替える
    pub(crate) fn remap_locals(&mut self, f: impl Fn(u16) -> u16) {
        match self {
            OpCode::LoadLocal(s)
            | OpCode::StoreLocal(s)
            | OpCode::IncLocalInt(s, _)
            | OpCode::IncLocalLong(s, _)
            | OpCode::AddAssignLocalInt(s)
            | OpCode::AddAssignLocalLong(s)
            | OpCode::AddAssignLocalDouble(s)
            | OpCode::JumpIfGeLocalIntConst(s, _, _)
            | OpCode::JumpIfGtLocalIntConst(s, _, _)
            | OpCode::LoadLocalModIntConst(s, _)
            | OpCode::LoadLocalModLongConst(s, _) => *s = f(*s),
            OpCode::JumpIfGeLocalInt(a, b, _)
            | OpCode::JumpIfGtLocalInt(a, b, _)
            | OpCode::JumpIfGeLocalLong(a, b, _)
            | OpCode::JumpIfGtLocalLong(a, b, _)
            | OpCode::ArrayGetLocal(a, b)
            | OpCode::ArraySetLocalPop(a, b) => {
                *a = f(*a);
                *b = f(*b);
            }
            _ => {}
        }
    }
}

/// `OpCode::CallVirtual` で、ラムダに対して呼べる default メソッドがないことを表す値
pub const NO_DEFAULT_METHOD: u16 = u16::MAX;

/// 1つの関数に対応するバイトコードチャンク
#[derive(Debug, Clone)]
pub struct FunctionChunk {
    pub name: String,
    pub param_count: u8,
    pub local_count: u16,
    pub code: Vec<OpCode>,
    /// 各命令に対応するソース行番号（実行時エラー表示用）
    pub lines: Vec<u32>,
    /// `null` を使ってしまう命令の説明（命令の番号の順）
    pub null_notes: Vec<NullNote>,
}

/// 命令 `pc` で `null` を使ったときの、`NullPointerException` のメッセージの材料
#[derive(Debug, Clone)]
pub struct NullNote {
    pub pc: u32,
    /// `Cannot invoke "String.length()"`。空なら、JDK のメッセージは `null`
    pub action: String,
    /// `"<local1>"` や `the return value of "Main$P.getName()"`。分からなければ空
    pub reason: String,
}

/// `NullNote` の中で、標準ライブラリのメソッドを `LIBRARY_CALL List.add(String) LIBRARY_CALL_END` の形で書く
pub const LIBRARY_CALL: char = '\u{1}';
pub const LIBRARY_CALL_END: char = '\u{2}';

/// クラス実行時メタデータ（VM での動的ディスパッチ・toString・equals 用）
#[derive(Debug, Clone)]
pub struct ClassMeta {
    pub name: String,
    pub jvm_name: String,
    /// 同じ名前のクラスも区別できる名前。`catch` に書かれた型と比べる
    pub unique_name: String,
    pub parent: Option<u16>,
    pub interfaces: Vec<u16>,
    pub is_record: bool,
    pub is_enum: bool,
    pub is_interface: bool,
    pub is_comparable: bool,
    pub field_names: Vec<String>,
    pub field_defaults: Vec<ElemType>,
    /// メソッド名 -> func_id の vtable（親クラスのメソッドも継承済み）
    pub vtable: Vec<(String, u16)>,
    /// クラス固有の遅延 <clinit> 関数 ID（JLS 12.4.1）
    pub clinit_func_id: Option<u16>,
    /// 組み込み例外を直接継承する自作例外なら、その親の名前。
    /// 自作例外のフィールド 0・1 は、メッセージと原因（`Throwable` の状態）になる
    pub super_exception: Option<String>,
    /// `ArrayList` などを継承したクラスなら、中身のコレクションを持つフィールドの番号
    pub collection_field: Option<u16>,
    /// 実装している標準の関数型インターフェース（`functional::kind_of` の番号）と、そのメソッド
    pub functional: Vec<(u8, String)>,
}

/// コンパイル済みプログラム全体
#[derive(Debug, Clone)]
pub struct BytecodeProgram {
    pub constants: Vec<Constant>,
    pub functions: Vec<FunctionChunk>,
    pub classes: Vec<ClassMeta>,
    pub global_count: u16,
    /// ラムダ式の関数の番号ごとの、関数型インターフェース（`functional::kind_of` の番号）
    pub closure_kinds: std::collections::HashMap<u16, u8>,
    pub primitive_globals: Vec<(u16, ElemType)>,
    pub global_owner_class: Vec<Option<u16>>,
    pub init_function: Option<u16>,
    pub entry_function: u16,
    /// 複数ファイルのときのファイル名。実行時エラーが起きたファイルを示すのに使う
    pub files: Vec<String>,
}
