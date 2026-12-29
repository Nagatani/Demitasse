use crate::span::Span;

#[derive(Debug, Clone)]
pub struct Program {
    pub globals: Vec<FieldDecl>,
    pub static_inits: Vec<InitBlock>,
    pub methods: Vec<MethodDecl>,
    pub classes: Vec<ClassDecl>,
    pub public_top_level_types: Vec<(String, Span)>,
    pub top_level_types: Vec<(String, Span)>,
    pub is_compact_source: bool,
    /// メソッドの中で宣言された（interface などを除く）クラスの名前
    pub local_classes: Vec<String>,
    /// `List<? extends Number>` のように、要素を追加できない型で宣言した変数の位置
    pub read_only_vars: Vec<Span>,
    /// `Main.<Integer>f(...)` のように、型引数を書いた呼び出しの位置と、その型引数
    pub typed_calls: Vec<(Span, Vec<TypeAnn>)>,
    /// `ArrayList` などで宣言した変数の場所と、その型の名前
    pub declared_types: Vec<(Span, String)>,
    /// `@FunctionalInterface` を付けたインターフェースの名前
    pub functional_types: Vec<String>,
    /// `<T extends Comparable>` のように、型引数のない上限がある
    pub has_raw_comparable: bool,
    /// `<T extends Number & Comparable<T>>` のように、標準の型の上限が2つ以上ある型パラメータの名前
    pub multi_bound_params: Vec<String>,
    /// `Iterable` と `Iterator` の宣言（`prelude.java`）を加えた
    pub has_prelude: bool,
    pub uses_callable: bool,
}

#[derive(Debug, Clone)]
pub struct ClassDecl {
    pub name: String,
    pub type_params: Vec<(String, Option<String>)>,
    pub super_class: Option<String>,
    pub interfaces: Vec<String>,
    /// `extends` / `implements` に書かれた型引数（クラス名, 型引数）
    pub super_args: Vec<(String, Vec<TypeAnn>)>,
    pub is_record: bool,
    pub is_enum: bool,
    pub is_interface: bool,
    pub is_abstract: bool,
    pub is_final: bool,
    pub is_static_nested: bool,
    pub is_sealed: bool,
    pub is_non_sealed: bool,
    pub permits: Vec<String>,
    pub fields: Vec<FieldDecl>,
    pub constructors: Vec<ConstructorDecl>,
    pub methods: Vec<MethodDecl>,
    pub static_inits: Vec<InitBlock>,
    pub instance_inits: Vec<InitBlock>,
    pub private_fields: Vec<String>,
    pub enclosing_class: Option<String>,
    /// 匿名クラスを囲むクラスとメソッドの型パラメータ
    pub outer_type_params: Vec<(String, Option<String>)>,
    pub span: Span,
}

/// `static { … }` か `{ … }`
#[derive(Debug, Clone)]
pub struct InitBlock {
    pub body: Vec<Stmt>,
    /// このブロックより前に宣言したフィールドの数
    pub fields_before: usize,
}

/// クラスやオブジェクトを初期化するときに、順に実行するもの
pub enum Initializer<'a> {
    /// `fields` での番号と、その宣言
    Field(usize, &'a FieldDecl),
    Block(&'a InitBlock),
}

impl ClassDecl {
    /// フィールドと初期化ブロックを、書いた順に並べる（JLS 12.4.2、12.5）
    pub fn initializers(&self, is_static: bool) -> Vec<Initializer<'_>> {
        let blocks = if is_static { &self.static_inits } else { &self.instance_inits };
        let own = || self.fields.iter().enumerate().filter(move |(_, f)| f.is_static == is_static);
        // `__backing` のように、書かれていないフィールドは、ほかのどれよりも先に用意する
        let mut order: Vec<_> = own().filter(|(_, f)| f.is_hidden()).map(|(i, f)| Initializer::Field(i, f)).collect();
        let mut rest = blocks.iter().peekable();
        for (i, f) in own().filter(|(_, f)| !f.is_hidden()) {
            while let Some(block) = rest.next_if(|b| b.fields_before <= i) {
                order.push(Initializer::Block(block));
            }
            order.push(Initializer::Field(i, f));
        }
        order.extend(rest.map(Initializer::Block));
        order
    }
}

#[derive(Debug, Clone)]
pub struct FieldDecl {
    pub is_static: bool,
    pub is_final: bool,
    pub ty: TypeRef,
    pub name: String,
    pub init: Option<Expr>,
    pub span: Span,
}

impl FieldDecl {
    /// 元のコードに書かれていないフィールドか
    pub fn is_hidden(&self) -> bool {
        self.name.starts_with("__")
    }
}

#[derive(Debug, Clone)]
pub struct ConstructorDecl {
    pub is_private: bool,
    pub params: Vec<Param>,
    pub throws: Vec<String>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct MethodDecl {
    pub name: String,
    pub type_params: Vec<(String, Option<String>)>,
    pub params: Vec<Param>,
    pub return_type: TypeRef,
    pub throws: Vec<String>,
    pub body: Vec<Stmt>,
    pub access: Access,
    pub is_static: bool,
    pub is_override: bool,
    pub is_final: bool,
    pub is_abstract: bool,
    pub enclosing_class: Option<String>,
    pub span: Span,
}

/// アクセス修飾子（弱い順）
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Access {
    Private,
    Package,
    Protected,
    Public,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: TypeRef,
    pub is_varargs: bool,
    pub is_final: bool,
    /// 型引数に `?` を含む
    pub has_wildcard: bool,
    /// 書かれているとおりの型の名前（`List` と `ArrayList` を区別するため）
    pub type_name: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeRef {
    pub base: TypeAnn,
    pub dims: u8,
    pub type_args: Vec<TypeAnn>,
}

impl TypeRef {
    /// 型引数の位置に置ける形にする
    pub fn into_ann(self) -> TypeAnn {
        let ann = if self.type_args.is_empty() {
            self.base
        } else {
            TypeAnn::Parameterized(Box::new(self.base), self.type_args)
        };
        if self.dims > 0 {
            TypeAnn::Array(Box::new(ann), self.dims)
        } else {
            ann
        }
    }

    pub fn scalar(base: TypeAnn) -> Self {
        Self {
            base,
            dims: 0,
            type_args: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeAnn {
    Int,
    BoxedInt,
    Long,
    BoxedLong,
    Short,
    BoxedShort,
    Byte,
    BoxedByte,
    Double,
    BoxedDouble,
    Float,
    BoxedFloat,
    Char,
    BoxedChar,
    Boolean,
    BoxedBoolean,
    String,
    Object,
    List,
    Collection,
    Set,
    Map,
    Optional,
    Stream,
    StringBuilder,
    Predicate,
    Function,
    BiFunction,
    UnaryOperator,
    BinaryOperator,
    Consumer,
    Supplier,
    Comparator,
    Runnable,
    Named(String),
    Array(Box<TypeAnn>, u8),
    Parameterized(Box<TypeAnn>, Vec<TypeAnn>),
    /// `Function<? super T, R>` の `? super T`。ラムダ式の引数の型を決めるときだけ `T` として使う
    SuperOf(Box<TypeAnn>),
    Void,
    Var,
}

/// `<T extends A & B>` のために作った型の名前（`A & B`）の区切り
pub const INTERSECTION: &str = " & ";

impl TypeAnn {
    /// 引数にラムダ式を渡せる型かもしれないもの
    pub fn is_functional(&self) -> bool {
        matches!(
            self,
            Self::Predicate
                | Self::Function
                | Self::BiFunction
                | Self::UnaryOperator
                | Self::BinaryOperator
                | Self::Consumer
                | Self::Comparator
                | Self::Named(_)
        )
    }

    /// `? super T` を、型が分からない `Object` として扱う
    pub fn without_lower_bound(self) -> Self {
        match self {
            Self::SuperOf(_) => Self::Object,
            other => other,
        }
    }

    /// `? super T` を `T` に置き換える
    pub fn with_lower_bound(&self) -> Self {
        match self {
            Self::SuperOf(bound) => bound.with_lower_bound(),
            Self::Parameterized(base, args) => {
                Self::Parameterized(base.clone(), args.iter().map(Self::with_lower_bound).collect())
            }
            other => other.clone(),
        }
    }

    pub fn is_boxed_primitive(&self) -> bool {
        matches!(
            self,
            TypeAnn::BoxedInt
                | TypeAnn::BoxedLong
                | TypeAnn::BoxedShort
                | TypeAnn::BoxedByte
                | TypeAnn::BoxedDouble
                | TypeAnn::BoxedFloat
                | TypeAnn::BoxedChar
                | TypeAnn::BoxedBoolean
        )
    }

    pub fn is_primitive(&self) -> bool {
        matches!(
            self,
            TypeAnn::Int
                | TypeAnn::Long
                | TypeAnn::Short
                | TypeAnn::Byte
                | TypeAnn::Double
                | TypeAnn::Float
                | TypeAnn::Char
                | TypeAnn::Boolean
        )
    }
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum StmtKind {
    VarDecl {
        is_final: bool,
        ty: TypeRef,
        name: String,
        init: Option<Expr>,
    },
    Block(Vec<Stmt>),
    Multi(Vec<Stmt>),
    ExprStmt(Expr),
    If {
        cond: Expr,
        then_branch: Box<Stmt>,
        else_branch: Option<Box<Stmt>>,
    },
    While {
        cond: Expr,
        body: Box<Stmt>,
    },
    DoWhile {
        body: Box<Stmt>,
        cond: Expr,
    },
    For {
        init: Vec<Stmt>,
        cond: Option<Expr>,
        update: Vec<Expr>,
        body: Box<Stmt>,
    },
    ForEach {
        is_final: bool,
        ty: TypeRef,
        name: String,
        iterable: Expr,
        body: Box<Stmt>,
    },
    Switch {
        selector: Expr,
        arms: Vec<SwitchArm>,
    },
    TryCatch {
        try_body: Vec<Stmt>,
        catches: Vec<CatchClause>,
        finally_body: Option<Vec<Stmt>>,
    },
    Throw(Expr),
    /// `assert 条件 : メッセージ;`。JDK の既定と同じく、実行はしない
    Assert {
        cond: Expr,
        message: Option<Expr>,
    },
    Labeled {
        label: String,
        stmt: Box<Stmt>,
    },
    Break(Option<String>),
    Continue(Option<String>),
    Return(Option<Expr>),
    Yield(Expr),
    /// メソッドの中のクラス宣言（本体は `Program::classes` にある）
    LocalClass(String),
    Empty,
}

#[derive(Debug, Clone)]
pub enum Pattern {
    Binding {
        ty: Option<TypeRef>,
        var_name: String,
    },
    Record {
        record_ty: TypeRef,
        components: Vec<Pattern>,
    },
}

#[derive(Debug, Clone)]
pub enum SwitchLabel {
    Expr(Expr),
    TypePattern {
        ty: TypeRef,
        var_name: String,
        guard: Option<Expr>,
    },
    RecordPattern {
        pattern: Pattern,
        guard: Option<Expr>,
    },
    Default,
}

#[derive(Debug, Clone)]
pub struct SwitchArm {
    pub labels: Vec<SwitchLabel>,
    pub is_arrow: bool,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct SwitchExprArm {
    pub labels: Vec<SwitchLabel>,
    pub body: SwitchExprBody,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum SwitchExprBody {
    Expr(Expr),
    Block(Vec<Stmt>),
}

#[derive(Debug, Clone)]
pub struct CatchClause {
    pub exception_type: String,
    pub var_name: String,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    IntLit(i32),
    LongLit(i64),
    FloatLit(f32),
    DoubleLit(f64),
    CharLit(u16),
    BoolLit(bool),
    StringLit(String),
    /// `Foo.class`
    ClassLit(String),
    NullLit,
    This,
    Super,
    Ident(String),
    Cast {
        target_ty: TypeAnn,
        expr: Box<Expr>,
    },
    InstanceOf {
        expr: Box<Expr>,
        target_ty: TypeRef,
        binding: Option<String>,
        record_pattern: Option<Pattern>,
    },
    Unary {
        op: UnaryOp,
        operand: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Assign {
        name: String,
        name_span: Span,
        op: AssignOp,
        value: Box<Expr>,
    },
    Update {
        name: String,
        name_span: Span,
        op: UpdateOp,
        is_prefix: bool,
    },
    /// `a[i]++` / `--obj.field` のように、変数名以外を対象とする `++` / `--`
    UpdatePlace {
        target: Box<Expr>,
        op: UpdateOp,
        is_prefix: bool,
    },
    Ternary {
        cond: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
    },
    FieldAccess {
        target: Box<Expr>,
        name: String,
    },
    FieldAssign {
        target: Box<Expr>,
        name: String,
        op: AssignOp,
        value: Box<Expr>,
    },
    MethodCall {
        target: Option<Box<Expr>>,
        name: String,
        args: Vec<Expr>,
    },
    SuperCtorCall {
        args: Vec<Expr>,
    },
    ThisCtorCall {
        args: Vec<Expr>,
    },
    NewArray {
        elem_ty: TypeAnn,
        sizes: Vec<Expr>,
        empty_dims: u8,
    },
    NewList {
        elem_ty: Option<TypeAnn>,
        init: Option<Box<Expr>>,
        /// `java.util.Stack` なら true（末尾が先頭要素になる）
        stack: bool,
        /// `java.util.ArrayDeque` なら true（null を入れられない）
        deque: bool,
        /// `LinkedList` か `Vector` なら、その名前
        named: Option<&'static str>,
    },
    NewSet {
        elem_ty: Option<TypeAnn>,
        init: Option<Box<Expr>>,
        linked: bool,
        sorted: bool,
    },
    NewMap {
        /// `new LinkedHashMap<>(16, 0.75f, true)` の3番目の引数
        access_order: Option<Box<Expr>>,
        key_ty: Option<TypeAnn>,
        val_ty: Option<TypeAnn>,
        init: Option<Box<Expr>>,
        linked: bool,
        sorted: bool,
        /// `Hashtable`（HashMap とは並び順が違う）
        legacy: bool,
        /// `ConcurrentHashMap`（たどっている途中で変更できる）
        concurrent: bool,
        is_enum_map: bool,
    },
    NewStringBuilder {
        init: Option<Box<Expr>>,
    },
    SwitchExpr {
        selector: Box<Expr>,
        arms: Vec<SwitchExprArm>,
    },
    Lambda {
        params: Vec<String>,
        param_types: Vec<Option<TypeRef>>,
        /// `new Runnable() { ... }` を置き換えたもの（外側と同じ名前の変数を宣言できる）
        is_class: bool,
        body: LambdaBody,
    },
    MethodRef {
        target: Vec<String>,
        method: String,
        /// `"abc"::length` のように、名前で書けない対象
        receiver: Option<Box<Expr>>,
    },
    NewObject {
        class_name: String,
        args: Vec<Expr>,
        /// 明示された型引数（`new Box<String>(...)`）
        type_args: Vec<TypeAnn>,
    },
    ArrayLiteral {
        elem_ty: Option<TypeRef>,
        elements: Vec<Expr>,
    },
    Index {
        target: Box<Expr>,
        index: Box<Expr>,
    },
    IndexAssign {
        target: Box<Expr>,
        index: Box<Expr>,
        op: AssignOp,
        value: Box<Expr>,
    },
}

#[derive(Debug, Clone)]
pub enum LambdaBody {
    Expr(Box<Expr>),
    Block(Vec<Stmt>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Pos,
    Not,
    BitNot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateOp {
    Inc,
    Dec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Assign,
    AddAssign,
    SubAssign,
    MulAssign,
    DivAssign,
    ModAssign,
    ShlAssign,
    ShrAssign,
    UShrAssign,
    BitAndAssign,
    BitOrAssign,
    BitXorAssign,
}

impl AssignOp {
    /// 複合代入に対応する二項演算子（単純代入なら `None`）
    pub fn binary_op(self) -> Option<BinaryOp> {
        Some(match self {
            AssignOp::Assign => return None,
            AssignOp::AddAssign => BinaryOp::Add,
            AssignOp::SubAssign => BinaryOp::Sub,
            AssignOp::MulAssign => BinaryOp::Mul,
            AssignOp::DivAssign => BinaryOp::Div,
            AssignOp::ModAssign => BinaryOp::Mod,
            AssignOp::ShlAssign => BinaryOp::Shl,
            AssignOp::ShrAssign => BinaryOp::Shr,
            AssignOp::UShrAssign => BinaryOp::Ushr,
            AssignOp::BitAndAssign => BinaryOp::BitAnd,
            AssignOp::BitOrAssign => BinaryOp::BitOr,
            AssignOp::BitXorAssign => BinaryOp::BitXor,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Ushr,
}
