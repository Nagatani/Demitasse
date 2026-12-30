//! コンパイル時に値が決まる `final` フィールド（JLS 4.12.4、15.29）

use super::*;

/// 定数の値
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Value {
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Char(u16),
    Bool(bool),
    Str(String),
    /// 定数だが、値は計算していない（`"" + 1.5` など）
    Unknown,
}

impl Value {
    fn as_int(&self) -> Option<i32> {
        match *self {
            Self::Int(n) => Some(n),
            Self::Char(c) => Some(i32::from(c)),
            _ => None,
        }
    }

    fn as_long(&self) -> Option<i64> {
        match *self {
            Self::Long(n) => Some(n),
            _ => self.as_int().map(i64::from),
        }
    }

    fn as_double(&self) -> Option<f64> {
        match *self {
            Self::Double(x) => Some(x),
            Self::Float(x) => Some(f64::from(x)),
            _ => self.as_long().map(|n| n as f64),
        }
    }

    fn as_float(&self) -> Option<f32> {
        match *self {
            Self::Float(x) => Some(x),
            Self::Double(x) => Some(x as f32),
            _ => self.as_long().map(|n| n as f32),
        }
    }

    /// 文字列につなげたときの表記
    fn text(&self) -> Option<String> {
        match self {
            Self::Int(n) => Some(n.to_string()),
            Self::Long(n) => Some(n.to_string()),
            Self::Bool(b) => Some(b.to_string()),
            Self::Char(c) => char::from_u32(u32::from(*c)).map(String::from),
            Self::Str(s) => Some(s.clone()),
            Self::Float(_) | Self::Double(_) | Self::Unknown => None,
        }
    }

    /// 型 `ty` に変換した値（JLS 5.1.3）
    fn cast(&self, ty: &TypeAnn) -> Self {
        let is_real = matches!(self, Self::Float(_) | Self::Double(_));
        let to_int = || match self.as_double().filter(|_| is_real) {
            Some(x) => Some(x as i32),
            None => self.as_long().map(|n| n as i32),
        };
        let found = match ty {
            TypeAnn::Int => to_int().map(Self::Int),
            TypeAnn::Short => to_int().map(|n| Self::Int(i32::from(n as i16))),
            TypeAnn::Byte => to_int().map(|n| Self::Int(i32::from(n as i8))),
            TypeAnn::Char => to_int().map(|n| Self::Char(n as u16)),
            TypeAnn::Long if is_real => self.as_double().map(|x| Self::Long(x as i64)),
            TypeAnn::Long => self.as_long().map(Self::Long),
            TypeAnn::Float => self.as_float().map(Self::Float),
            TypeAnn::Double => self.as_double().map(Self::Double),
            _ => Some(self.clone()),
        };
        found.unwrap_or(Self::Unknown)
    }

    fn unary(op: UnaryOp, value: &Self) -> Self {
        match (op, value) {
            (UnaryOp::Not, Self::Bool(b)) => Self::Bool(!b),
            (UnaryOp::Neg, Self::Double(x)) => Self::Double(-x),
            (UnaryOp::Neg, Self::Float(x)) => Self::Float(-x),
            (UnaryOp::Neg, Self::Long(n)) => Self::Long(n.wrapping_neg()),
            (UnaryOp::BitNot, Self::Long(n)) => Self::Long(!n),
            (UnaryOp::Pos, Self::Double(_) | Self::Float(_) | Self::Long(_)) => value.clone(),
            _ => match (op, value.as_int()) {
                (UnaryOp::Neg, Some(n)) => Self::Int(n.wrapping_neg()),
                (UnaryOp::BitNot, Some(n)) => Self::Int(!n),
                (UnaryOp::Pos, Some(n)) => Self::Int(n),
                _ => Self::Unknown,
            },
        }
    }

    /// 計算の結果。整数を 0 で割るなら `None`
    fn binary(op: BinaryOp, left: &Self, right: &Self) -> Option<Self> {
        Some(Self::compute(op, left, right)?.unwrap_or(Self::Unknown))
    }

    /// 計算できない式なら `Some(None)`
    fn compute(op: BinaryOp, left: &Self, right: &Self) -> Option<Option<Self>> {
        use BinaryOp::*;
        if let (Self::Bool(a), Self::Bool(b)) = (left, right) {
            let found = match op {
                And | BitAnd => a & b,
                Or | BitOr => a | b,
                BitXor | Ne => a ^ b,
                Eq => a == b,
                _ => return Some(None),
            };
            return Some(Some(Self::Bool(found)));
        }
        if matches!(left, Self::Str(_)) || matches!(right, Self::Str(_)) {
            return Some(match (op, left.text(), right.text()) {
                (Add, Some(a), Some(b)) => Some(Self::Str(a + &b)),
                // `"a" == 1` は、型の誤り
                (Eq | Ne, ..) if std::mem::discriminant(left) != std::mem::discriminant(right) => None,
                (Eq, Some(a), Some(b)) => Some(Self::Bool(a == b)),
                (Ne, Some(a), Some(b)) => Some(Self::Bool(a != b)),
                _ => None,
            });
        }
        if matches!(op, Shl | Shr | Ushr) {
            let Some(count) = right.as_long() else { return Some(None) };
            return Some(match (left, op) {
                (Self::Long(n), Shl) => Some(Self::Long(n << (count & 63))),
                (Self::Long(n), Shr) => Some(Self::Long(n >> (count & 63))),
                (Self::Long(n), _) => Some(Self::Long(((*n as u64) >> (count & 63)) as i64)),
                _ => left.as_int().map(|n| match op {
                    Shl => Self::Int(n << (count & 31)),
                    Shr => Self::Int(n >> (count & 31)),
                    _ => Self::Int(((n as u32) >> (count & 31)) as i32),
                }),
            });
        }
        if let (Some(a), Some(b)) = (left.as_int(), right.as_int()) {
            return Some(Some(match op {
                Add => Self::Int(a.wrapping_add(b)),
                Sub => Self::Int(a.wrapping_sub(b)),
                Mul => Self::Int(a.wrapping_mul(b)),
                Div | Mod if b == 0 => return None,
                Div => Self::Int(a.wrapping_div(b)),
                Mod => Self::Int(a.wrapping_rem(b)),
                BitAnd => Self::Int(a & b),
                BitOr => Self::Int(a | b),
                BitXor => Self::Int(a ^ b),
                _ => return Some(Self::compare(op, &a, &b)),
            }));
        }
        if let (Some(a), Some(b)) = (left.as_long(), right.as_long()) {
            return Some(Some(match op {
                Add => Self::Long(a.wrapping_add(b)),
                Sub => Self::Long(a.wrapping_sub(b)),
                Mul => Self::Long(a.wrapping_mul(b)),
                Div | Mod if b == 0 => return None,
                Div => Self::Long(a.wrapping_div(b)),
                Mod => Self::Long(a.wrapping_rem(b)),
                BitAnd => Self::Long(a & b),
                BitOr => Self::Long(a | b),
                BitXor => Self::Long(a ^ b),
                _ => return Some(Self::compare(op, &a, &b)),
            }));
        }
        if !matches!(left, Self::Double(_)) && !matches!(right, Self::Double(_)) {
            let (Some(a), Some(b)) = (left.as_float(), right.as_float()) else { return Some(None) };
            return Some(match op {
                Add => Some(Self::Float(a + b)),
                Sub => Some(Self::Float(a - b)),
                Mul => Some(Self::Float(a * b)),
                Div => Some(Self::Float(a / b)),
                Mod => Some(Self::Float(a % b)),
                _ => Self::compare(op, &a, &b),
            });
        }
        let (Some(a), Some(b)) = (left.as_double(), right.as_double()) else { return Some(None) };
        Some(match op {
            Add => Some(Self::Double(a + b)),
            Sub => Some(Self::Double(a - b)),
            Mul => Some(Self::Double(a * b)),
            Div => Some(Self::Double(a / b)),
            Mod => Some(Self::Double(a % b)),
            _ => Self::compare(op, &a, &b),
        })
    }

    fn compare<T: PartialOrd>(op: BinaryOp, a: &T, b: &T) -> Option<Self> {
        Some(Self::Bool(match op {
            BinaryOp::Eq => a == b,
            BinaryOp::Ne => a != b,
            BinaryOp::Lt => a < b,
            BinaryOp::Le => a <= b,
            BinaryOp::Gt => a > b,
            BinaryOp::Ge => a >= b,
            _ => return None,
        }))
    }
}

/// フィールドの場所。クラスの番号（トップレベルなら `None`）と、宣言の番号
type Place = (Option<usize>, usize);

/// プログラムの中の定数。`static` でないものも含む
#[derive(Default)]
pub(super) struct Constants {
    /// 定数でなければ `None`
    found: HashMap<Place, Option<Value>>,
    /// 初期化する順番
    order: HashMap<Place, usize>,
}

impl Constants {
    pub(super) fn value(&self, class: Option<usize>, field: usize) -> Option<&Value> {
        self.found.get(&(class, field))?.as_ref()
    }

    /// 定数なら、値を入れる順番
    pub(super) fn order_of(&self, class: Option<usize>, field: usize) -> Option<usize> {
        self.order.get(&(class, field)).copied()
    }
}

/// メソッドの中で宣言した変数。最後は、定数なら、その値
pub(super) struct Local {
    pub(super) name: String,
    /// 初期値のない final 変数か
    pub(super) is_blank: bool,
    pub(super) value: Option<Value>,
}

/// 名前だけで使えるもの
enum Visible {
    Field(Place),
    Local(Option<Value>),
}

/// 式を書いたクラス（トップレベルなら `None`）と、`static` フィールドの初期値か
pub(super) type Scope = (Option<usize>, bool);

pub(super) struct Finder<'a> {
    program: &'a Program,
    class_ids: &'a HashMap<String, u16>,
    constants: Constants,
    /// 匿名クラスやローカルクラスを書いたところで使える変数と、その値
    pub(super) outer_locals: HashMap<usize, HashMap<String, Option<Value>>>,
}

/// `Integer.MAX_VALUE` や `Math.PI` など、標準クラスの定数の値
fn library_constant(class: &str, name: &str) -> Option<Value> {
    let int = |min: i32, max: i32, size: i32| {
        Some(match name {
            "MIN_VALUE" => Value::Int(min),
            "MAX_VALUE" => Value::Int(max),
            "SIZE" => Value::Int(size),
            "BYTES" => Value::Int(size / 8),
            _ => return None,
        })
    };
    match (class, name) {
        ("Math" | "StrictMath", "PI") => Some(Value::Double(std::f64::consts::PI)),
        ("Math" | "StrictMath", "E") => Some(Value::Double(std::f64::consts::E)),
        ("Math" | "StrictMath", "TAU") => Some(Value::Double(std::f64::consts::TAU)),
        ("Double", "NaN") => Some(Value::Double(f64::NAN)),
        ("Double", "POSITIVE_INFINITY") => Some(Value::Double(f64::INFINITY)),
        ("Double", "NEGATIVE_INFINITY") => Some(Value::Double(f64::NEG_INFINITY)),
        ("Double", "MIN_NORMAL") => Some(Value::Double(f64::MIN_POSITIVE)),
        ("Double", "MAX_VALUE") => Some(Value::Double(f64::MAX)),
        ("Double", "MIN_VALUE") => Some(Value::Double(f64::from_bits(1))),
        ("Float", "NaN") => Some(Value::Float(f32::NAN)),
        ("Float", "POSITIVE_INFINITY") => Some(Value::Float(f32::INFINITY)),
        ("Float", "NEGATIVE_INFINITY") => Some(Value::Float(f32::NEG_INFINITY)),
        ("Float", "MIN_NORMAL") => Some(Value::Float(f32::MIN_POSITIVE)),
        ("Float", "MAX_VALUE") => Some(Value::Float(f32::MAX)),
        ("Float", "MIN_VALUE") => Some(Value::Float(f32::from_bits(1))),
        ("Long", "MAX_VALUE") => Some(Value::Long(i64::MAX)),
        ("Long", "MIN_VALUE") => Some(Value::Long(i64::MIN)),
        ("Character", "MAX_VALUE") => Some(Value::Char(u16::MAX)),
        ("Character", "MIN_VALUE") => Some(Value::Char(0)),
        ("Integer" | "Float", _) => int(i32::MIN, i32::MAX, 32),
        ("Long" | "Double", _) => int(0, 0, 64),
        ("Short", _) => int(i32::from(i16::MIN), i32::from(i16::MAX), 16),
        ("Byte", _) => int(i32::from(i8::MIN), i32::from(i8::MAX), 8),
        ("Character", _) => int(0, 0, 16),
        _ => None,
    }
}

impl<'a> Finder<'a> {
    pub(super) fn new(program: &'a Program, class_ids: &'a HashMap<String, u16>) -> Self {
        Self { program, class_ids, constants: Constants::default(), outer_locals: HashMap::new() }
    }

    pub(super) fn find(program: &'a Program, class_ids: &'a HashMap<String, u16>) -> Constants {
        let mut finder = Self::new(program, class_ids);
        for g in 0..program.globals.len() {
            finder.field((None, g));
        }
        for (c, class) in program.classes.iter().enumerate() {
            for f in 0..class.fields.len() {
                finder.field((Some(c), f));
            }
        }
        finder.constants
    }

    fn decl(&self, (class, index): Place) -> &'a FieldDecl {
        match class {
            Some(c) => &self.program.classes[c].fields[index],
            None => &self.program.globals[index],
        }
    }

    fn field(&mut self, place: Place) -> Option<Value> {
        if let Some(known) = self.constants.found.get(&place) {
            return known.clone();
        }
        // `A.x = B.y`、`B.y = A.x` のように、互いに使っているものは定数ではない
        self.constants.found.insert(place, None);
        let field = self.decl(place);
        let value = match &field.init {
            Some(init) if is_constant_type(field) => self.expr((place.0, field.is_static), &[], init),
            _ => None,
        };
        let value = value.map(|v| v.cast(&field.ty.base));
        self.constants.found.insert(place, value.clone());
        if value.is_some() {
            let next = self.constants.order.len();
            self.constants.order.insert(place, next);
        }
        value
    }

    /// `final` の変数の初期値が定数なら、その値
    pub(super) fn local(&mut self, scope: Scope, locals: &[Local], ty: &TypeRef, init: &Expr) -> Option<Value> {
        let may_be_constant = ty.dims == 0 && (ty.base.is_primitive() || matches!(ty.base, TypeAnn::String | TypeAnn::Var));
        self.expr(scope, locals, init).filter(|_| may_be_constant).map(|v| v.cast(&ty.base))
    }

    /// 定数式の値。定数式でなければ `None`。`locals` は、そこで使える変数
    pub(super) fn expr(&mut self, scope: Scope, locals: &[Local], expr: &Expr) -> Option<Value> {
        match &expr.kind {
            ExprKind::IntLit(n) => Some(Value::Int(*n)),
            ExprKind::LongLit(n) => Some(Value::Long(*n)),
            ExprKind::FloatLit(x) => Some(Value::Float(*x)),
            ExprKind::DoubleLit(x) => Some(Value::Double(*x)),
            ExprKind::CharLit(c) => Some(Value::Char(*c)),
            ExprKind::BoolLit(b) => Some(Value::Bool(*b)),
            ExprKind::StringLit(s) => Some(Value::Str(s.clone())),
            ExprKind::Ident(name) => {
                if let Some(local) = locals.iter().rev().find(|l| l.name == *name) {
                    return local.value.clone();
                }
                match self.visible(scope, name)? {
                    Visible::Field(place) => self.field(place),
                    Visible::Local(value) => value,
                }
            }
            ExprKind::FieldAccess { target, name } => {
                let (ExprKind::Ident(owner) | ExprKind::FieldAccess { name: owner, .. }) = &target.kind else { return None };
                match self.class_ids.get(owner) {
                    Some(&c) => {
                        let place = self.inherited(c as usize, name)?;
                        self.field(place)
                    }
                    None => library_constant(owner, name),
                }
            }
            ExprKind::Unary { op, operand } => self.expr(scope, locals, operand).map(|v| Value::unary(*op, &v)),
            // 整数を 0 で割る式は、定数ではない
            ExprKind::Binary { .. } => {
                // `a + b + c + ...` は左に深くなるので、再帰せずにたどる
                let (mut first, mut rest) = (expr, Vec::new());
                while let ExprKind::Binary { op, left, right } = &first.kind {
                    rest.push((*op, right));
                    first = left;
                }
                let mut value = self.expr(scope, locals, first)?;
                for (op, right) in rest.into_iter().rev() {
                    value = Value::binary(op, &value, &self.expr(scope, locals, right)?)?;
                }
                Some(value)
            }
            ExprKind::Ternary { cond, then_expr, else_expr } => {
                let (cond, a, b) = (self.expr(scope, locals, cond)?, self.expr(scope, locals, then_expr)?, self.expr(scope, locals, else_expr)?);
                Some(match cond {
                    // `true ? 1 : 2.5` のように、両方の型を合わせるものは計算しない
                    _ if std::mem::discriminant(&a) != std::mem::discriminant(&b) => Value::Unknown,
                    Value::Bool(true) => a,
                    Value::Bool(false) => b,
                    _ => Value::Unknown,
                })
            }
            ExprKind::Cast { target_ty, expr } if target_ty.is_primitive() || *target_ty == TypeAnn::String => {
                self.expr(scope, locals, expr).map(|v| v.cast(target_ty))
            }
            _ => None,
        }
    }

    fn is_local(&self, class: usize) -> bool {
        let name = &self.program.classes[class].name;
        closures::is_anon_class_name(name) || self.program.local_classes.contains(name)
    }

    /// `class` の中で、名前だけで使えるフィールド。内側のクラスから順に探し、最後にトップレベルを見る
    fn visible(&self, (class, is_static): Scope, name: &str) -> Option<Visible> {
        let mut next = class;
        let mut depth = 0;
        while let Some(c) = next.filter(|_| depth < 64) {
            if let Some(found) = self.inherited(c, name) {
                return Some(Visible::Field(found));
            }
            if self.is_local(c) {
                match self.outer_locals.get(&c) {
                    Some(locals) => if let Some(value) = locals.get(name) {
                        return Some(Visible::Local(value.clone()));
                    },
                    // 外側に、同じ名前のローカル変数があるかもしれない
                    None if !is_static => return None,
                    None => {}
                }
            }
            let outer = self.program.classes[c].enclosing_class.as_ref();
            next = outer.and_then(|o| self.class_ids.get(o)).map(|&o| o as usize);
            depth += 1;
        }
        self.program.globals.iter().position(|g| g.name == name).map(|g| Visible::Field((None, g)))
    }

    /// 継承したものも含めた、クラスのフィールド
    fn inherited(&self, class: usize, name: &str) -> Option<Place> {
        let mut queue = vec![class];
        let mut i = 0;
        while i < queue.len() {
            let decl = &self.program.classes[queue[i]];
            if let Some(f) = decl.fields.iter().position(|f| f.name == name) {
                return Some((Some(queue[i]), f));
            }
            for parent in decl.super_class.iter().chain(&decl.interfaces) {
                if let Some(p) = self.class_ids.get(parent).map(|&p| p as usize).filter(|p| !queue.contains(p)) {
                    queue.push(p);
                }
            }
            i += 1;
        }
        None
    }
}

fn is_constant_type(field: &FieldDecl) -> bool {
    field.is_final && field.ty.dims == 0 && (field.ty.base.is_primitive() || field.ty.base == TypeAnn::String)
}

impl Analyzer {
    /// 値の決まっている static フィールドを覚えておく
    pub(super) fn note_constant(&mut self, slot: u16, value: Option<&Value>) {
        self.constant_slots.insert(slot);
        self.static_constants.extend(value.and_then(Value::text).map(|text| (slot, text)));
    }

    /// 定数で初期化した `final` のフィールドを、名前だけで読んだときの値。
    /// コンストラクタで値を入れる前に読んでも、初期値になる（JLS 4.12.4）
    pub(super) fn constant_field(&self, field: &FieldInfo, line: u32) -> Option<TypedExpr> {
        let (value, width) = self.constant_fields.get(&(field.owner, field.name.clone()))?;
        let kind = match value {
            Value::Int(n) => TypedExprKind::IntLit(*n),
            Value::Long(n) => TypedExprKind::LongLit(*n),
            Value::Float(x) => TypedExprKind::FloatLit(*x),
            Value::Double(x) => TypedExprKind::DoubleLit(*x),
            Value::Char(c) => TypedExprKind::CharLit(*c),
            Value::Bool(b) => TypedExprKind::BoolLit(*b),
            Value::Str(s) => TypedExprKind::StringLit(s.clone()),
            Value::Unknown => return None,
        };
        let literal = TypedExpr { kind, ty: field.ty, line };
        let kind = match width {
            8 => TypedExprKind::IntToByte(Box::new(literal)),
            16 => TypedExprKind::IntToShort(Box::new(literal)),
            _ => return Some(literal),
        };
        Some(TypedExpr { kind, ty: field.ty, line })
    }

    /// `this.max` も、初期値を読む。ただし、定数式ではない（JLS 15.29）ので、`case` などには書けないままにする
    pub(super) fn constant_of_this(&self, field: TypedExpr) -> TypedExpr {
        let TypedExprKind::GetField { target, field_idx } = &field.kind else { return field };
        let Type::Class(cid) = target.ty else { return field };
        let info = self.classes[cid as usize].fields.iter().find(|f| f.idx == *field_idx);
        match info.and_then(|f| self.constant_field(f, field.line)) {
            Some(value) => TypedExpr { ty: value.ty, line: value.line, kind: TypedExprKind::Discard(target.clone(), Box::new(value)) },
            None => field,
        }
    }
}
