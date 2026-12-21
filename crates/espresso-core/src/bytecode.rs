use crate::types::ElemType;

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
}

/// 定数プールに格納される値
#[derive(Debug, Clone, PartialEq)]
pub enum Constant {
    Int(i32),
    Double(f64),
    String(String),
}

/// instanceof / キャスト検査用の型タグ
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeTag {
    String,
    Class(u16),
    Array,
    List,
    Object,
}

/// スタックマシン VM 命令セット
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpCode {
    PushConst(u16),
    PushInt(i32),
    PushChar(char),
    PushTrue,
    PushFalse,
    PushNull,
    Pop,
    Dup,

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

    AddDouble,
    SubDouble,
    MulDouble,
    DivDouble,
    ModDouble,
    NegDouble,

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
    /// 例外を送出（例外型名の定数インデックス; スタックトップにメッセージ文字列）
    Throw(u16),
    /// 実行時型チェック（instanceof）
    InstanceOf(TypeTag),
    /// 参照型キャストの実行時チェック（失敗時 ClassCastException）
    CheckCast(TypeTag),

    Call(u16, u8),
    /// 動的ディスパッチ（method_name の定数プールインデックス, 引数数（this 含む））
    CallVirtual(u16, u8),
    /// クロージャ生成（func_id, キャプチャ変数数）
    MakeClosure(u16, u8),
    /// クロージャ呼び出し（スタック上に [closure, arg0, ..., argN-1]）
    CallClosure(u8),
    CallBuiltin(BuiltinId, u8),
    NewObject(u16),
    GetField(u16),
    SetField(u16),
    NewArray(ElemType),
    NewArray2D(ElemType),
    BuildArray(u16),
    BuildList(u16),
    BuildSet(u16),
    BuildMap(u16),
    ArrayGet,
    ArraySet,
    ArrayLen,
    Return,
    ReturnVoid,
}

/// 1つの関数に対応するバイトコードチャンク
#[derive(Debug, Clone)]
pub struct FunctionChunk {
    pub name: String,
    pub param_count: u8,
    pub local_count: u16,
    pub code: Vec<OpCode>,
    /// 各命令に対応するソース行番号（実行時エラー表示用）
    pub lines: Vec<u32>,
}

/// クラス実行時メタデータ（VM での動的ディスパッチ・toString・equals 用）
#[derive(Debug, Clone)]
pub struct ClassMeta {
    pub name: String,
    pub parent: Option<u16>,
    pub interfaces: Vec<u16>,
    pub is_record: bool,
    pub field_names: Vec<String>,
    pub field_defaults: Vec<ElemType>,
    /// メソッド名 -> func_id の vtable（親クラスのメソッドも継承済み）
    pub vtable: Vec<(String, u16)>,
}

/// コンパイル済みプログラム全体
#[derive(Debug, Clone)]
pub struct BytecodeProgram {
    pub constants: Vec<Constant>,
    pub functions: Vec<FunctionChunk>,
    pub classes: Vec<ClassMeta>,
    pub global_count: u16,
    pub init_function: Option<u16>,
    pub entry_function: u16,
}
