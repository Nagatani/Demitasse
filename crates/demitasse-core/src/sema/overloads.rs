//! `println(x.collect(…))` のように、引数の型が決まらず、どのメソッドを呼ぶのか決められない呼び出し

use super::*;

/// `Integer` と `Double` など、違う種類の数を同じ型引数に渡したときの型。Java のコードには書けない
pub(super) const NUMBER_COMPARABLE: &str = "Number & Comparable";

/// `Type` では区別しない型の違い
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Shade {
    /// 区別しなくてよいか、分からない
    #[default]
    Unknown,
    /// `byte`(8)・`short`(16)・`int`(32) と、そのラッパー型
    Width(u8),
    Object,
    Number,
    /// `Integer` と `Double` の両方を受けられる、`Number & Comparable`
    NumberComparable,
    Comparable,
    CharSequence,
    /// `int[]` など。整数なら幅も
    Primitives(u8),
    /// `Integer[]` など
    Boxes(u8),
    /// `T[]`・`Object[]`・`String[]` など
    References,
}

impl Shade {
    pub(super) fn of_array(kind: ArrayKind, width: u8) -> Self {
        match kind {
            ArrayKind::Primitive => Self::Primitives(width),
            ArrayKind::Boxed => Self::Boxes(width),
        }
    }

    /// メソッドを区別する名前に使う型名。`int` や `Object` のように、`Type` の名前でよければ `None`
    pub(super) fn name(self, is_reference: bool) -> Option<&'static str> {
        Some(match self {
            Self::Width(8) if is_reference => "Byte",
            Self::Width(16) if is_reference => "Short",
            Self::Width(8) => "byte",
            Self::Width(16) => "short",
            Self::Boxes(8) => "Byte[]",
            Self::Boxes(16) => "Short[]",
            Self::Boxes(32) => "Integer[]",
            Self::Number | Self::NumberComparable => "Number",
            Self::Comparable => "Comparable",
            Self::CharSequence => "CharSequence",
            Self::Primitives(8) => "byte[]",
            Self::Primitives(16) => "short[]",
            _ => return None,
        })
    }

    /// `Type` では `Object` や `String` と同じになる型か
    pub(super) fn is_named(self) -> bool {
        matches!(self, Self::Number | Self::NumberComparable | Self::Comparable | Self::CharSequence)
    }

    /// `Type` では `Object` になる値の、`Number` の仲間か
    pub(super) fn is_number(self) -> bool {
        matches!(self, Self::Number | Self::NumberComparable)
    }
}

/// 型を書いた場所
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum WrittenPlace {
    Field(u16, String),
    Static(u16),
    Return(u16),
}

/// switch 式の値の1つ
#[derive(Debug, Clone, Copy)]
pub(super) struct ArmValue {
    pub(super) ty: Type,
    pub(super) shade: Shade,
    pub(super) compared: Option<Type>,
    pub(super) is_boxed: bool,
    pub(super) span: Span,
}

/// オーバーロードを選ぶときに見る、引数の式の性質
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ArgKind {
    /// `Integer` のように、箱に入った基本型
    is_boxed: bool,
    /// `true ? id(1) : 0` のように、渡す先の型が決まるまで `int` か `Integer` か決まらない
    is_open: bool,
    shade: Shade,
    /// 配列なら、その要素の型
    element: Shade,
    /// `Comparable<Integer>` の引数なら、その型引数
    compared: Option<Type>,
}

/// 引数の型 `Type` と、その性質
#[derive(Clone, Copy)]
struct Given {
    ty: Type,
    kind: ArgKind,
}

fn is_lambda(e: &Expr) -> bool {
    matches!(e.kind, ExprKind::Lambda { is_class: false, .. })
}

/// 引数の型を書いていないラムダ式
fn is_implicit_lambda(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Lambda { param_types, is_class: false, .. }
        if !param_types.is_empty() && param_types.iter().all(Option::is_none))
}

/// `name` が、型 `ty` の中に出てくるか
fn mentions(ty: &TypeAnn, name: &str) -> bool {
    match ty {
        TypeAnn::Named(n) => n == name,
        // 入れ子の型引数は、書き方によらず文字列で調べる
        other => format!("{other:?}").contains(&format!("\"{name}\"")),
    }
}

/// 型引数の `List<Number>` を、変数の宣言に書いたときと同じ形にする
fn flatten(ty: TypeRef) -> TypeRef {
    match ty.base {
        TypeAnn::Parameterized(base, type_args) if ty.type_args.is_empty() => TypeRef { base: *base, type_args, ..ty },
        TypeAnn::Array(base, dims) => flatten(TypeRef { base: *base, dims: ty.dims + dims, ..ty }),
        _ => ty,
    }
}

/// 違う種類の値に共通の型を決めるときに見る、型の性質
#[derive(Debug, Clone, Copy, Default)]
struct Traits {
    /// `Number` の仲間
    is_number: bool,
    /// `Comparable` を実装している
    is_comparable: bool,
    /// `CharSequence` の仲間
    is_text: bool,
    /// 自作のクラス
    class: Option<u16>,
}

/// 型パラメータに当てはまりそうな型
#[derive(Default)]
struct Found {
    /// `List<T>` に `List<Number>` を渡したときの `Number`
    exact: Vec<TypeAnn>,
    /// `T` に渡した値の型
    lower: Vec<TypeAnn>,
    /// 型の分からない引数があった
    is_open: bool,
}

/// 可変長引数にまとめた値を、書かれた引数と1つずつ対応させる
fn unpack_varargs<'a>(args: &'a [TypedExpr], params: &[TypeRef], sources: &[Expr]) -> (Vec<&'a TypedExpr>, Vec<TypeRef>) {
    let as_is = || (args.iter().collect(), params.to_vec());
    let (Some((last, fixed)), Some((rest, _))) = (args.split_last(), params.split_last()) else { return as_is() };
    let array = if let TypedExprKind::TagArray { array, .. } = &last.kind { array } else { last };
    let TypedExprKind::BuildArray(values) = &array.kind else { return as_is() };
    let is_written = matches!(sources.last().map(|s| &s.kind), Some(ExprKind::NewArray { .. } | ExprKind::ArrayLiteral { .. }));
    if args.len() != params.len() || fixed.len() + values.len() != sources.len() || (is_written && values.len() == 1) {
        return as_is();
    }
    let element = TypeRef { dims: rest.dims.saturating_sub(1), ..rest.clone() };
    let params = params[..fixed.len()].iter().cloned().chain(values.iter().map(|_| element.clone())).collect();
    (fixed.iter().chain(values).collect(), params)
}

/// `Type` を、型引数の中に書ける形にする
fn as_type_arg(ty: TypeRef) -> TypeAnn {
    let base = match ty.base {
        // `int[]` の要素は、箱に入らない
        base if ty.dims > 0 => base,
        TypeAnn::Int => TypeAnn::BoxedInt,
        TypeAnn::Long => TypeAnn::BoxedLong,
        TypeAnn::Double => TypeAnn::BoxedDouble,
        TypeAnn::Float => TypeAnn::BoxedFloat,
        TypeAnn::Short => TypeAnn::BoxedShort,
        TypeAnn::Byte => TypeAnn::BoxedByte,
        TypeAnn::Char => TypeAnn::BoxedChar,
        TypeAnn::Boolean => TypeAnn::BoxedBoolean,
        // `? super T` の値は、`Object` としてだけ取り出せる
        TypeAnn::SuperOf(_) => TypeAnn::Object,
        base => base,
    };
    let base = if ty.type_args.is_empty() { base } else { TypeAnn::Parameterized(Box::new(base), ty.type_args) };
    if ty.dims > 0 { TypeAnn::Array(Box::new(base), ty.dims) } else { base }
}

/// `Map<K, V>` の要素の型
pub(super) fn entry_of(args: Vec<TypeAnn>) -> TypeAnn {
    TypeAnn::Parameterized(Box::new(TypeAnn::Named("Map.Entry".to_string())), args)
}

/// `Consumer<T>` などを受け取る引数に渡した、ラムダ式の引数の型。分からなければ空
fn functional_args(param: &TypeRef) -> Vec<TypeAnn> {
    let (base, args) = match &param.base {
        TypeAnn::Parameterized(base, args) => (&**base, args),
        base => (base, &param.type_args),
    };
    let count = match base {
        TypeAnn::Consumer | TypeAnn::Predicate | TypeAnn::Function | TypeAnn::UnaryOperator => 1,
        TypeAnn::BiFunction => 2,
        TypeAnn::BinaryOperator | TypeAnn::Comparator => return args.iter().cycle().take(args.len() * 2).cloned().collect(),
        TypeAnn::Named(name) => match name.as_str() {
            "ToIntFunction" | "ToLongFunction" | "ToDoubleFunction" => 1,
            "BiConsumer" | "BiPredicate" | "ToIntBiFunction" | "ToLongBiFunction" | "ToDoubleBiFunction" => 2,
            _ => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    args.iter().take(count).cloned().collect()
}

/// 型 `ty` の中に、`type_params` のどれかが出てくるか
pub(super) fn mentions_any(ty: &TypeRef, type_params: &[(String, Option<String>)]) -> bool {
    type_params.iter().any(|(name, _)| mentions(&ty.base, name) || ty.type_args.iter().any(|a| mentions(a, name)))
}

impl Analyzer {
    pub(super) fn param_shade(&self, func_id: u16, index: usize) -> Shade {
        self.param_shades.get(&(func_id, index)).copied().unwrap_or_default()
    }

    /// 配列の引数の、要素の型
    pub(super) fn element_shade(&self, func_id: u16, index: usize) -> Shade {
        self.element_shades.get(&(func_id, index)).copied().unwrap_or_default()
    }

    /// `Integer...` のように、可変長引数の要素が参照型か
    pub(super) fn takes_boxed_elements(&self, func_id: u16, index: usize) -> bool {
        !matches!(self.param_shade(func_id, index), Shade::Primitives(_)) || matches!(self.element_shade(func_id, index), Shade::Primitives(_))
    }

    /// 書かれた型の、`Type` では区別しない違い
    pub(super) fn shade_of(&self, ty: &TypeRef) -> Shade {
        let mut base = &ty.base;
        while let TypeAnn::Parameterized(inner, _) = base {
            base = inner;
        }
        let width = checks::int_width(ty);
        match base {
            _ if ty.dims > 0 && base.is_primitive() => Shade::Primitives(width),
            _ if ty.dims > 0 && base.is_boxed_primitive() => Shade::Boxes(width),
            _ if ty.dims > 0 => Shade::References,
            _ if width > 0 => Shade::Width(width),
            TypeAnn::Object => Shade::Object,
            TypeAnn::Named(n) if n == NUMBER_COMPARABLE => Shade::NumberComparable,
            TypeAnn::Named(n) if self.is_object_like(n) => match n.as_str() {
                "Number" => Shade::Number,
                "Comparable" => Shade::Comparable,
                _ => Shade::Unknown,
            },
            TypeAnn::Named(n) if n == "CharSequence" && !self.class_name_to_id.contains_key(n) => Shade::CharSequence,
            _ => Shade::Unknown,
        }
    }

    /// `Integer` のように、箱に入った値か
    pub(super) fn is_boxed_arg(&self, arg: &TypedExpr, source: &Expr) -> bool {
        self.arg_kinds(std::slice::from_ref(arg), std::slice::from_ref(source))[0].is_boxed
    }

    pub(super) fn arg_shade(&self, arg: &TypedExpr, source: Option<&Expr>) -> Shade {
        match arg.ty {
            Type::Int => match self.int_width_of(arg) {
                0 => Shade::Unknown,
                width => Shade::Width(width),
            },
            // `(String) c` は、`c` をどう宣言していても `String`。型だけを見るキャストは `arg` に残らない
            Type::Object | Type::String if matches!(source.map(|s| &s.kind), Some(ExprKind::Cast { .. })) => {
                let Some(ExprKind::Cast { target_ty, .. }) = source.map(|s| &s.kind) else { return Shade::Unknown };
                self.shade_of(&TypeRef::scalar(target_ty.clone()))
            }
            // `String` は、`CharSequence` のこともある
            Type::Object | Type::String => {
                if let (TypedExprKind::Ternary { then_expr, else_expr, .. }, Some(ExprKind::Ternary { then_expr: a, else_expr: b, .. })) =
                    (&arg.kind, source.map(|s| &s.kind))
                {
                    return self.choice_shade([(then_expr, a), (else_expr, b)]).0;
                }
                if let Some(arms) = source.and_then(|s| self.arms_of(s)) {
                    return self.common_shade(arms.iter().map(|a| (a.ty, a.shade, a.compared))).0;
                }
                let returned = self.called_method(arg).and_then(|id| self.return_shades.get(&id)).copied();
                if let Some(shade) = returned.filter(|&s| s != Shade::Unknown) {
                    return shade;
                }
                let field = match &arg.kind {
                    TypedExprKind::GetField { target, field_idx } => self.field_shade(target.ty, *field_idx),
                    TypedExprKind::GlobalGet(slot) => self.global_shades.get(slot).copied().unwrap_or_default(),
                    _ => Shade::Unknown,
                };
                if field != Shade::Unknown {
                    return field;
                }
                match source.map(|s| &s.kind) {
                    Some(ExprKind::NewObject { class_name, .. }) if class_name == "Object" => Shade::Object,
                    _ => self.written_shade(arg, source),
                }
            }
            // `Map<String, Number>` の `get` の値など
            Type::Any => self.written_shade(arg, source),
            Type::Array(..) => {
                let kind = source.map_or_else(|| self.array_kind(arg), |s| self.inferred_array_kind(s, arg));
                let width = source.map_or(0, |s| self.array_width(arg, s));
                match kind {
                    Some(ArrayKind::Primitive) => Shade::Primitives(width),
                    Some(ArrayKind::Boxed) => Shade::Boxes(width),
                    None => Shade::Unknown,
                }
            }
            _ => Shade::Unknown,
        }
    }

    /// 書かれた型から分かる、値の型
    fn written_shade(&self, value: &TypedExpr, source: Option<&Expr>) -> Shade {
        self.declared_ref(value, source).map_or(Shade::Unknown, |written| self.value_shade(&written))
    }

    /// 型パラメータ `T` と書いた型か
    pub(super) fn is_type_param(&self, ty: &TypeRef) -> bool {
        matches!(&ty.base, TypeAnn::Named(name) if ty.dims == 0 && self.lookup_type_param(name).is_some())
    }

    /// 書かれた型の値を引数にしたときの型。型パラメータ `T` なら、その上限。上限がなければ `Object`
    fn value_shade(&self, ty: &TypeRef) -> Shade {
        let TypeAnn::Named(name) = &ty.base else { return self.shade_of(ty) };
        if !self.is_type_param(ty) {
            return self.shade_of(ty);
        }
        let frame = self.active_type_params.iter().rev().find(|f| f.contains_key(name));
        match frame.and_then(|f| f.get(&declared::bound_key(name))) {
            Some(Type::Object) => Shade::Object,
            Some(Type::Double) => Shade::Number,
            Some(Type::Int) => Shade::Comparable,
            _ => Shade::Unknown,
        }
    }

    fn choice_shade(&self, values: [(&TypedExpr, &Expr); 2]) -> (Shade, Option<Type>) {
        self.common_shade(values.map(|(v, source)| (v.ty, self.arg_shade(v, Some(source)), self.arg_compared(v, Some(source)))))
    }

    pub(super) fn called_method(&self, call: &TypedExpr) -> Option<u16> {
        match &call.kind {
            TypedExprKind::CallUser { func_id, .. } => Some(*func_id),
            TypedExprKind::CallVirtual { receiver, method_name, .. } => match receiver.ty {
                Type::Class(cid) => {
                    let mut methods = self.classes[cid as usize].methods.values().flatten();
                    methods.find(|m| &m.key == method_name).map(|m| m.func_id)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// `条件 ? c : "a"` や switch 式の、全体の型と、`Comparable` として見たときの、比べる相手の型。
    /// `values` は、それぞれの値の、同じもの
    pub(super) fn common_shade(&self, values: impl IntoIterator<Item = (Type, Shade, Option<Type>)>) -> (Shade, Option<Type>) {
        let values: Vec<_> = values.into_iter().filter(|v| v.0 != Type::Null).collect();
        let Some(&first) = values.first() else { return (Shade::Unknown, None) };
        let has = |shade: Shade| values.iter().any(|v| v.1 == shade);
        let all = |fits: &dyn Fn(Type, Shade) -> bool| values.iter().all(|v| fits(v.0, v.1));
        let compared = first.2.filter(|&c| values.iter().all(|v| v.2 == Some(c)));
        let is_mixed = compared.is_none() && values.iter().all(|v| v.2.is_some());
        let is_ordered = |ty: Type, shade: Shade| (ty == Type::String && shade != Shade::CharSequence) || boxing::is_value_type(ty) || ty == Type::Char;
        let shade = if all(&|ty, shade| (ty, shade) == (first.0, first.1)) {
            first.1
        } else if has(Shade::Object) {
            Shade::Object
        } else if has(Shade::CharSequence) && all(&|ty, _| ty == Type::String) {
            Shade::CharSequence
        } else if (has(Shade::Number) || has(Shade::NumberComparable)) && all(&|ty, shade| shade.is_number() || self.fits_number(ty)) {
            Shade::Number
        } else if has(Shade::Comparable) && all(&|ty, shade| shade == Shade::Comparable || is_ordered(ty, shade)) {
            Shade::Comparable
        } else {
            Shade::Unknown
        };
        // `Comparable<String>` と `Comparable<Integer>` の両方があると、どちらの引数にも渡せない
        let shade = if shade == Shade::Comparable && is_mixed { Shade::Unknown } else { shade };
        (shade, compared)
    }

    pub(super) fn note_written_place(&mut self, place: WrittenPlace, ty: &TypeRef) {
        let is_named_array = ty.dims > 0 && self.shade_of(&TypeRef::scalar(ty.base.clone())).is_named();
        if is_named_array || !conversions::type_args_of(ty).is_empty() {
            self.written_places.insert(place, ty.clone());
        }
    }

    /// switch 式の、それぞれの値
    pub(super) fn arms_of(&self, source: &Expr) -> Option<Vec<ArmValue>> {
        matches!(source.kind, ExprKind::SwitchExpr { .. }).then(|| self.switch_arms.get(&source.span).cloned()).flatten()
    }

    /// 値がすべて `Integer` のように、全体もラッパー型になる switch 式か
    fn is_boxed_switch(&self, source: &Expr) -> bool {
        let Some(arms) = self.arms_of(source) else { return false };
        let has_null = arms.iter().any(|a| a.ty == Type::Null);
        let mut values = arms.iter().filter(|a| a.ty != Type::Null);
        let Some(first) = values.clone().next() else { return false };
        boxing::is_value_type(first.ty) && values.all(|a| a.ty == first.ty && a.shade == first.shade && (a.is_boxed || has_null))
    }

    /// `var q = 条件 ? d : d;` の `q` が、`Double` のようなラッパー型になるか
    pub(super) fn is_wrapper_init(&self, value: &TypedExpr, source: &Expr) -> bool {
        match value.ty {
            Type::Int | Type::Char => self.is_wrapper_object(value, source) || self.is_boxed_switch(source),
            ty => boxing::is_value_type(ty) && self.is_boxed_arg(value, source),
        }
    }

    /// `Integer[]` の要素か
    pub(super) fn is_boxed_item(&self, items: &TypedExpr) -> bool {
        matches!(items.ty, Type::Array(_, 1)) && self.array_kind(items) == Some(ArrayKind::Boxed)
    }

    /// `List<Number>` の `get(0)` など、コレクションから取り出した値の、書かれた型
    fn element_ref(&self, value: &TypedExpr, source: &Expr) -> Option<TypeRef> {
        let ExprKind::MethodCall { target: Some(target), name, .. } = &source.kind else { return None };
        let is_applied = name == "apply" && matches!(value.kind, TypedExprKind::CallClosure { .. });
        if !boxing::returns_element(name) && !is_applied {
            return None;
        }
        // 自作のメソッドは、宣言に書いた戻り値の型を使う
        let args = match &value.kind {
            _ if self.called_method(value).is_some() => return None,
            TypedExprKind::CallBuiltin { args, .. } | TypedExprKind::CallNative { args, .. } if !args.is_empty() => {
                self.collection_type_args(&args[0], target)
            }
            TypedExprKind::CallClosure { callee, .. } => self.collection_type_args(callee, target),
            _ => self.written_type_args(target),
        };
        if let ([key, _], true) = (args.as_slice(), name.ends_with("Key")) {
            return Some(flatten(TypeRef::scalar(key.clone())));
        }
        if args.len() == 2 && name.ends_with("Entry") {
            return Some(flatten(TypeRef::scalar(entry_of(args))));
        }
        args.last().cloned().map(|ty| flatten(TypeRef::scalar(ty)))
    }

    /// 自作のメソッドが返す値の、書かれた型。`Pair<String, Number>` の `B getSecond()` なら `Number`
    fn returned_ref(&self, call: &TypedExpr, source: Option<&Expr>) -> Option<TypeRef> {
        if let Some(either) = self.either_ref(call, source) {
            return Some(either);
        }
        let id = self.called_method(call)?;
        let TypedExprKind::CallVirtual { receiver, .. } = &call.kind else {
            return self.generic_ret(id, call, source);
        };
        let Type::Class(class) = receiver.ty else { return None };
        let class = self.origin(class);
        let declared = self.ancestors(class).into_iter().find_map(|c| {
            let decl = self.generic_decls.get(&c)?;
            decl.written_return(id).map(|written| (c, decl, written))
        });
        let Some((owner, decl, (own, params, ret))) = declared else {
            return self.generic_ret(id, call, source);
        };
        let ret = if mentions_any(ret, own) { self.inferred_ret(own, params, ret, call, source?)? } else { ret.clone() };
        if !mentions_any(&ret, decl.type_params()) {
            return Some(ret);
        }
        let given = match source.map(|s| &s.kind) {
            Some(ExprKind::MethodCall { target: Some(target), .. }) if !matches!(target.kind, ExprKind::This | ExprKind::Super) => {
                self.collection_type_args(receiver, target)
            }
            // 自分のクラスのメソッドなら、型パラメータのまま
            _ => {
                let own = self.generic_decls.get(&class).map_or(&[][..], |d| d.type_params());
                own.iter().map(|(name, _)| TypeAnn::Named(name.clone())).collect()
            }
        };
        let args: Option<Vec<TypeAnn>> = decl.type_params().iter().map(|(name, _)| self.type_arg_in(class, &given, owner, name)).collect();
        let bind = |ty: &TypeAnn| declared::substitute(ty, decl.type_params(), args.as_deref().unwrap_or_default());
        args.as_ref()?;
        Some(flatten(TypeRef { base: bind(&ret.base), type_args: ret.type_args.iter().map(bind).collect(), dims: ret.dims }))
    }

    /// 型パラメータを持つクラスのものでないメソッドが返す値の、書かれた型
    fn generic_ret(&self, id: u16, call: &TypedExpr, source: Option<&Expr>) -> Option<TypeRef> {
        let sig = source.and_then(|s| self.generic_calls.get(&s.span)).filter(|sig| mentions_any(sig.ret(), sig.type_params()));
        match (sig, source) {
            (Some(sig), Some(source)) => self.inferred_ret(sig.type_params(), sig.params(), sig.ret(), call, source),
            _ => self.written_places.get(&WrittenPlace::Return(id)).cloned(),
        }
    }

    /// `<T> T first(List<T> l)` の `first(numbers)` のように、引数から型引数が決まる呼び出しの、戻り値の型
    fn inferred_ret(
        &self,
        type_params: &[(String, Option<String>)],
        params: &[TypeRef],
        ret: &TypeRef,
        call: &TypedExpr,
        source: &Expr,
    ) -> Option<TypeRef> {
        let ExprKind::MethodCall { args: sources, .. } = &source.kind else { return None };
        let (TypedExprKind::CallUser { args, .. } | TypedExprKind::CallVirtual { args, .. }) = &call.kind else { return None };
        let given = match self.typed_calls.get(&source.span) {
            Some(written) if written.len() == type_params.len() => written.clone(),
            _ => self.inferred_args(type_params, params, args, sources, ret)?,
        };
        let bind = |ty: &TypeAnn| declared::substitute(ty, type_params, &given);
        Some(flatten(TypeRef { base: bind(&ret.base), type_args: ret.type_args.iter().map(bind).collect(), dims: ret.dims }))
    }

    /// `type_params` に当てはまる型を、引数の書かれた型から決める。`ret` に出てくるものが決まらなければ `None`
    fn inferred_args(
        &self,
        type_params: &[(String, Option<String>)],
        params: &[TypeRef],
        args: &[TypedExpr],
        sources: &[Expr],
        ret: &TypeRef,
    ) -> Option<Vec<TypeAnn>> {
        // 外側のオブジェクトなどで、引数の数が変わったものは調べない
        let (args, params) = unpack_varargs(args, params, sources);
        if args.len() != sources.len() || params.len() != sources.len() {
            return None;
        }
        let mut given = Vec::with_capacity(type_params.len());
        for param in type_params {
            let own = std::slice::from_ref(param);
            if !mentions_any(ret, own) {
                given.push(TypeAnn::Named(param.0.clone()));
                continue;
            }
            let mut found = Found::default();
            for ((p, arg), source) in params.iter().zip(args.iter().copied()).zip(sources).filter(|((p, _), _)| mentions_any(p, own)) {
                if let Some(ty) = self.lambda_result_for(p, &param.0, source) {
                    found.lower.push(ty);
                    continue;
                }
                match self.value_ref(arg, source) {
                    // `null` は、型引数を決めるときに見ない
                    None if arg.ty == Type::Null || matches!(source.kind, ExprKind::NullLit) => {}
                    Some(ty) => self.match_ref(p, &ty, &param.0, true, &mut found),
                    None => found.is_open = true,
                }
            }
            given.push(self.settle(&found)?);
        }
        Some(given)
    }

    /// 見つかった型から、型引数を1つに決める
    fn settle(&self, found: &Found) -> Option<TypeAnn> {
        let is_wide = |ty: &TypeAnn| {
            let shade = self.shade_of(&TypeRef::scalar(ty.clone()));
            shade == Shade::Object || shade.is_named()
        };
        let (first, rest) = match found.exact.split_first() {
            Some((first, rest)) => (first, rest),
            None if found.is_open => return None,
            None => return self.join(&found.lower),
        };
        let agrees = rest.iter().all(|ty| ty == first) && (found.exact.is_empty() || is_wide(first) || found.lower.iter().all(|ty| ty == first));
        agrees.then(|| first.clone())
    }

    /// 同じ型引数に渡した値の型 `types` をすべて受けられる型（JLS 4.10.4）。1つに決められなければ `None`
    fn join(&self, types: &[TypeAnn]) -> Option<TypeAnn> {
        let first = types.first()?;
        if types.iter().all(|ty| ty == first) {
            return Some(first.clone());
        }
        if types.contains(&TypeAnn::Object) {
            return Some(TypeAnn::Object);
        }
        if let Some(joined) = self.join_containers(types) {
            return Some(joined);
        }
        let traits = types.iter().map(|ty| self.traits_of(ty)).collect::<Option<Vec<Traits>>>()?;
        let is_shared = |has: fn(&Traits) -> bool| traits.iter().all(has);
        let name = match (is_shared(|t| t.is_number), is_shared(|t| t.is_comparable), is_shared(|t| t.is_text)) {
            _ if is_shared(|t| t.class.is_some()) => {
                return self.common_class(&traits.iter().filter_map(|t| t.class).collect::<Vec<u16>>());
            }
            (true, true, _) => NUMBER_COMPARABLE,
            (true, false, _) => "Number",
            (_, _, true) => "CharSequence",
            (_, true, _) => "Comparable",
            _ => return Some(TypeAnn::Object),
        };
        Some(TypeAnn::Named(name.to_string()))
    }

    /// `List` や配列が混ざっているときの、共通の型。どれも混ざっていなければ `None`
    fn join_containers(&self, types: &[TypeAnn]) -> Option<TypeAnn> {
        let split = |ty: &TypeAnn| match ty {
            TypeAnn::Parameterized(base, args) => ((**base).clone(), args.clone()),
            base => (base.clone(), Vec::new()),
        };
        let parts: Vec<(TypeAnn, Vec<TypeAnn>)> = types.iter().map(split).collect();
        let is_items = |ty: &TypeAnn| matches!(ty, TypeAnn::List | TypeAnn::Set | TypeAnn::Collection);
        let is_container = |ty: &TypeAnn| is_items(ty) || matches!(ty, TypeAnn::Map | TypeAnn::Optional);
        let base = match &parts.first()?.0 {
            // `Integer[]` と `String[]` なら `Object[]`。`int[]` の仲間は、`Object` としてだけ扱える
            TypeAnn::Array(_, dims) => {
                let is_same = |ty: &TypeAnn| matches!(ty, TypeAnn::Array(e, d) if d == dims && !e.is_primitive());
                if parts.iter().all(|(ty, _)| is_same(ty)) {
                    return Some(TypeAnn::Array(Box::new(TypeAnn::Object), *dims));
                }
                return Some(TypeAnn::Object);
            }
            base if is_container(base) && parts.iter().all(|(ty, _)| ty == base) => base.clone(),
            _ if parts.iter().all(|(ty, _)| is_items(ty)) => TypeAnn::Collection,
            _ => {
                let is_plain = |ty: &TypeAnn| is_container(ty) || matches!(ty, TypeAnn::Array(..) | TypeAnn::Stream | TypeAnn::Runnable);
                return parts.iter().any(|(ty, _)| is_plain(ty)).then_some(TypeAnn::Object);
            }
        };
        // `new ArrayList<>()` のように、型引数の分からないものは、ほかの値に合わせる
        let known: Vec<&Vec<TypeAnn>> = parts.iter().map(|(_, args)| args).filter(|a| !a.is_empty()).collect();
        let count = known.first().map_or(0, |a| a.len());
        if count == 0 || known.iter().any(|a| a.len() != count) {
            return Some(base);
        }
        let column = |i: usize| known.iter().map(|a| a[i].clone()).collect::<Vec<TypeAnn>>();
        let args = (0..count).map(|i| self.join(&column(i)).unwrap_or(TypeAnn::Object)).collect();
        Some(TypeAnn::Parameterized(Box::new(base), args))
    }

    /// 型引数に当てはめる型の性質。分からなければ `None`
    fn traits_of(&self, ty: &TypeAnn) -> Option<Traits> {
        let shade = self.shade_of(&TypeRef::scalar(ty.clone()));
        let base = if let TypeAnn::Parameterized(base, _) = ty { base } else { ty };
        let class = match base {
            TypeAnn::Named(n) => self.class_name_to_id.get(n).copied(),
            _ => None,
        };
        let known = Traits { class, ..Traits::default() };
        Some(match base {
            TypeAnn::BoxedChar | TypeAnn::BoxedBoolean => Traits { is_comparable: true, ..known },
            _ if base.is_boxed_primitive() => Traits { is_number: true, is_comparable: true, ..known },
            TypeAnn::String | TypeAnn::StringBuilder => Traits { is_comparable: true, is_text: true, ..known },
            TypeAnn::Named(n) if class.is_none() && matches!(n.as_str(), "BigDecimal" | "BigInteger") => {
                Traits { is_number: true, is_comparable: true, ..known }
            }
            _ => match (class, shade) {
                (Some(c), _) => {
                    let ty = Type::Class(c);
                    Traits { is_number: self.fits_number(ty), is_comparable: self.may_be_comparable(ty), ..known }
                }
                (None, Shade::Number) => Traits { is_number: true, ..known },
                (None, Shade::NumberComparable) => Traits { is_number: true, is_comparable: true, ..known },
                (None, Shade::Comparable) => Traits { is_comparable: true, ..known },
                (None, Shade::CharSequence) => Traits { is_text: true, ..known },
                _ => return None,
            },
        })
    }

    /// `classes` に共通の親のうち、ほかの共通の親を継承していないもの
    pub(super) fn nearest_common(&self, classes: &[u16]) -> Vec<u16> {
        let Some(&first) = classes.first() else { return Vec::new() };
        let shared: Vec<u16> = self.static_owners(first).into_iter().filter(|&s| classes.iter().all(|&c| self.is_subclass(c, s))).collect();
        shared.iter().copied().filter(|&s| !shared.iter().any(|&t| t != s && self.is_subclass(t, s))).collect()
    }

    /// 自作のクラスをすべて受けられる型。`Shape` と `Comparable` の両方のように、1つに決まらなければ `None`
    fn common_class(&self, classes: &[u16]) -> Option<TypeAnn> {
        if classes.iter().any(|&c| self.is_generic(c)) {
            return None;
        }
        let nearest = self.nearest_common(classes);
        if classes.iter().all(|&c| self.may_be_comparable(Type::Class(c))) {
            return nearest.is_empty().then(|| TypeAnn::Named("Comparable".to_string()));
        }
        match nearest.as_slice() {
            [] if classes.iter().all(|&c| !self.is_throwable_type(Type::Class(c))) => Some(TypeAnn::Object),
            [only] if !self.is_generic(*only) => Some(TypeAnn::Named(self.classes[*only as usize].name.clone())),
            _ => None,
        }
    }

    /// `List.of(n)` や `Arrays.asList(1, n)` の、要素の型
    pub(super) fn listed_args(&self, value: &TypedExpr, source: &Expr) -> Option<Vec<TypeAnn>> {
        let ExprKind::MethodCall { target: Some(target), name, args: sources } = &source.kind else { return None };
        let ExprKind::Ident(class) = &target.kind else { return None };
        let values = match &value.kind {
            TypedExprKind::BuildList(values) | TypedExprKind::BuildSet(values) | TypedExprKind::BuildMap(values) => values,
            TypedExprKind::CallNative { name, args } if name == "Arrays::asList" => args,
            TypedExprKind::CallBuiltin { builtin: BuiltinId::OptOf | BuiltinId::OptOfNullable, args } => args,
            // `Stream.of(1, 2)` は、配列から作ったストリームにしてある
            TypedExprKind::CallBuiltin { builtin: BuiltinId::StreamFromCollection, args } => match args.as_slice() {
                [TypedExpr { kind: TypedExprKind::BuildArray(values), .. }] => values,
                _ => return None,
            },
            _ => return None,
        };
        let is_map = (class.as_str(), name.as_str()) == ("Map", "of");
        let is_listing = is_map || matches!((class.as_str(), name.as_str()), ("List" | "Set" | "Optional" | "Stream", "of") | ("Optional", "ofNullable") | ("Arrays", "asList"));
        // 配列を1つだけ渡すと、その要素を並べたものになる
        if !is_listing || values.len() != sources.len() || (values.len() == 1 && values[0].ty.is_array()) {
            return None;
        }
        // `Map.of` なら、キーと値が交互に並んでいる
        let count = if is_map { 2 } else { 1 };
        let element = |first: usize| {
            let places = values.iter().zip(sources).skip(first).step_by(count).filter(|(v, _)| v.ty != Type::Null);
            let types: Option<Vec<TypeAnn>> = places.map(|(v, s)| self.value_ref(v, s).map(|ty| as_type_arg(flatten(ty)))).collect();
            self.join(&types?)
        };
        (0..count).map(element).collect()
    }

    /// 引数の型 `param` に出てくる `name` に、渡した値の型 `given` のどこが当てはまるか
    fn match_ref(&self, param: &TypeRef, given: &TypeRef, name: &str, is_value: bool, found: &mut Found) {
        let (param, given) = (flatten(param.clone()), flatten(given.clone()));
        if matches!(&param.base, TypeAnn::Named(n) if n == name) {
            let Some(dims) = given.dims.checked_sub(param.dims) else { return };
            let ty = as_type_arg(TypeRef { dims, ..given });
            let list = if is_value { &mut found.lower } else { &mut found.exact };
            return list.push(ty);
        }
        let class_of = |ty: &TypeRef| match &ty.base {
            TypeAnn::Named(n) => self.class_name_to_id.get(n).map(|&c| self.origin(c)),
            _ => None,
        };
        let is_items = |ty: &TypeRef| match &ty.base {
            TypeAnn::List | TypeAnn::Set | TypeAnn::Collection => true,
            TypeAnn::Named(n) => matches!(n.as_str(), "Iterable" | "Queue" | "Deque" | "SortedSet" | "NavigableSet"),
            _ => false,
        };
        let args = match (class_of(&param), class_of(&given)) {
            (Some(owner), Some(class)) if owner != class => {
                let params = self.generic_decls.get(&owner).map_or(&[][..], |d| d.type_params());
                params.iter().filter_map(|(n, _)| self.type_arg_in(class, &given.type_args, owner, n)).collect()
            }
            _ if param.base == given.base || (is_items(&param) && is_items(&given)) => given.type_args.clone(),
            _ => Vec::new(),
        };
        if args.len() != param.type_args.len() {
            found.is_open = true;
            return;
        }
        for (p, a) in param.type_args.iter().zip(&args) {
            self.match_ref(&TypeRef::scalar(p.clone()), &TypeRef::scalar(a.clone()), name, false, found);
        }
    }

    /// 値の型を、型引数として書いた形で返す。`1` なら `Integer`。分からなければ `None`
    fn value_ref(&self, value: &TypedExpr, source: &Expr) -> Option<TypeRef> {
        if let Some(written) = self.declared_ref(value, Some(source)).filter(|t| !matches!(t.base, TypeAnn::Var | TypeAnn::Void)) {
            return Some(written);
        }
        // ジェネリックなメソッドの結果は、もう調べてある。入れ子の呼び出しで、同じものを何度も調べないようにする
        let shade = match self.generic_calls.contains_key(&source.span) {
            true => Shade::Unknown,
            false => self.arg_shade(value, Some(source)),
        };
        let base = match (value.ty, shade) {
            // `Map.of(1, 2.5, 2, 3)` の値は、`Object` に直してある
            (Type::Object, _) if matches!(source.kind, ExprKind::IntLit(_)) => TypeAnn::BoxedInt,
            (Type::Object, _) if matches!(source.kind, ExprKind::DoubleLit(_)) => TypeAnn::BoxedDouble,
            (Type::Object, _) if matches!(source.kind, ExprKind::StringLit(_)) => TypeAnn::String,
            (Type::Object | Type::Any, Shade::Object) => TypeAnn::Object,
            (Type::Object | Type::Any, Shade::Number) => TypeAnn::Named("Number".to_string()),
            (Type::Object | Type::Any, Shade::NumberComparable) => TypeAnn::Named(NUMBER_COMPARABLE.to_string()),
            (Type::Object | Type::Any, Shade::Comparable) => TypeAnn::Named("Comparable".to_string()),
            (Type::String, Shade::CharSequence) => TypeAnn::Named("CharSequence".to_string()),
            (Type::Int, Shade::Width(8)) => TypeAnn::BoxedByte,
            (Type::Int, Shade::Width(16)) => TypeAnn::BoxedShort,
            (Type::List(_) | Type::Set(_) | Type::Map(..) | Type::Collection(_) | Type::Optional(_), _) => {
                let mut type_args = self.collection_type_args(value, source);
                if type_args.is_empty() {
                    type_args = self.element_names(value.ty);
                }
                let base = match value.ty {
                    Type::List(_) => TypeAnn::List,
                    Type::Set(_) => TypeAnn::Set,
                    Type::Map(..) => TypeAnn::Map,
                    Type::Optional(_) => TypeAnn::Optional,
                    _ => TypeAnn::Collection,
                };
                return Some(TypeRef { base, dims: 0, type_args });
            }
            (Type::Array(element, dims), shade) => {
                let base = match (&source.kind, element) {
                    (ExprKind::NewArray { elem_ty, .. }, _) => elem_ty.clone(),
                    (ExprKind::ArrayLiteral { elem_ty: Some(ty), .. }, _) => ty.base.clone(),
                    (_, ElemType::Int) if shade == Shade::Primitives(32) => TypeAnn::Int,
                    (_, ElemType::Double) if matches!(shade, Shade::Primitives(_)) => TypeAnn::Double,
                    (_, ElemType::Char) if matches!(shade, Shade::Primitives(_)) => TypeAnn::Char,
                    (_, ElemType::Int) if shade == Shade::Boxes(32) => TypeAnn::BoxedInt,
                    (_, ElemType::String | ElemType::Class(_)) => self.type_name_of(element.to_type())?,
                    _ => return None,
                };
                return Some(TypeRef { base, dims, type_args: Vec::new() });
            }
            (ty, _) => self.type_name_of(ty)?,
        };
        let type_args = if matches!(value.ty, Type::Class(_)) { self.collection_type_args(value, source) } else { Vec::new() };
        Some(TypeRef { base, dims: 0, type_args })
    }

    /// `Type` だけから分かる、`List<Integer>` などの型引数。分からなければ空
    fn element_names(&self, ty: Type) -> Vec<TypeAnn> {
        let elements = match ty {
            Type::List(e) | Type::Set(e) | Type::Collection(e) | Type::Optional(e) => vec![e],
            Type::Map(key, value) => vec![key, value],
            _ => return Vec::new(),
        };
        elements.into_iter().map(|e| self.type_name_of(e.to_type())).collect::<Option<_>>().unwrap_or_default()
    }

    /// 型引数として書いたときの、型の名前
    fn type_name_of(&self, ty: Type) -> Option<TypeAnn> {
        Some(match ty {
            Type::Int => TypeAnn::BoxedInt,
            Type::Long => TypeAnn::BoxedLong,
            Type::Double => TypeAnn::BoxedDouble,
            Type::Float => TypeAnn::BoxedFloat,
            Type::Char => TypeAnn::BoxedChar,
            Type::Boolean => TypeAnn::BoxedBoolean,
            Type::String => TypeAnn::String,
            Type::StringBuilder => TypeAnn::StringBuilder,
            Type::Runnable => TypeAnn::Runnable,
            Type::Builtin(b) if matches!(b.display_name(), "BigDecimal" | "BigInteger") => TypeAnn::Named(b.display_name().to_string()),
            Type::Class(cid) => TypeAnn::Named(self.classes[self.origin(cid) as usize].name.clone()),
            _ => return None,
        })
    }

    /// `new Box<>(n)` の型引数を、コンストラクタの引数から決める
    pub(super) fn inferred_ctor_args(&self, object: &TypedExpr, source: &Expr) -> Option<Vec<TypeAnn>> {
        let (TypedExprKind::NewObject { class_id, ctor_func_id, args, .. }, ExprKind::NewObject { args: sources, .. }) = (&object.kind, &source.kind) else {
            return None;
        };
        let decl = self.generic_decls.get(class_id)?;
        let index = self.classes[*class_id as usize].constructors.iter().position(|c| c.func_id == *ctor_func_id)?;
        let type_args = decl.type_params().iter().map(|(name, _)| TypeAnn::Named(name.clone())).collect();
        let all = TypeRef { base: TypeAnn::Object, dims: 0, type_args };
        self.inferred_args(decl.type_params(), &decl.ctor_params(index)?, args, sources, &all)
    }

    /// `orElse(numbers, 2)` のように、`Type` では `int` に見えても、書かれた型引数では `Number` になる呼び出しの型を直す
    pub(super) fn widen_result(&self, call: TypedExpr, source: &Expr) -> TypedExpr {
        // `head(new Dog(), new Cat())` は `Animal`、`head(list, set)` は `Collection` を返す
        if call.ty == Type::Any {
            let ty = self.returned_ref(&call, Some(source)).and_then(|t| self.joined_type(&t));
            return ty.map_or(call.clone(), |ty| TypedExpr { ty, ..call });
        }
        let is_narrow = !matches!(call.ty, Type::Any | Type::Object | Type::Void | Type::Error);
        let is_either = matches!(&call.kind, TypedExprKind::CallNative { name, .. } if name == "Objects::requireNonNullElse");
        if !is_narrow || !(is_either || self.generic_calls.contains_key(&source.span)) {
            return call;
        }
        let shade = self.returned_ref(&call, Some(source)).map_or(Shade::Unknown, |t| self.value_shade(&t));
        match shade {
            Shade::Object | Shade::Number | Shade::NumberComparable | Shade::Comparable => TypedExpr { ty: Type::Any, ..call },
            _ => call,
        }
    }

    /// `join` で決めた型の `Type`。`Any` のままでよければ `None`
    fn joined_type(&self, ty: &TypeRef) -> Option<Type> {
        let any = ElemType::Object;
        match &ty.base {
            TypeAnn::Object if ty.dims > 0 => Some(Type::Array(any, ty.dims)),
            _ if ty.dims > 0 => None,
            TypeAnn::List => Some(Type::List(any)),
            TypeAnn::Set => Some(Type::Set(any)),
            TypeAnn::Collection => Some(Type::Collection(any)),
            TypeAnn::Map => Some(Type::Map(any, any)),
            TypeAnn::Optional => Some(Type::Optional(any)),
            TypeAnn::Named(n) if ty.type_args.is_empty() && self.lookup_type_param(n).is_none() => {
                self.class_name_to_id.get(n).copied().filter(|&c| !self.is_generic(c)).map(Type::Class)
            }
            _ => None,
        }
    }

    /// 書かれた型。`a.items[0]` のように、名前だけでは分からないものは、解析した式から探す
    pub(super) fn declared_ref(&self, value: &TypedExpr, source: Option<&Expr>) -> Option<TypeRef> {
        if let Some(written) = source.and_then(|s| self.written_type(s)) {
            return Some(written);
        }
        if let Some(element) = source.and_then(|s| self.element_ref(value, s)) {
            return Some(element);
        }
        let place = match &value.kind {
            TypedExprKind::GetField { target, field_idx } => {
                let Type::Class(cid) = target.ty else { return None };
                let field = self.classes[cid as usize].fields.iter().find(|f| f.idx == *field_idx)?;
                let place = WrittenPlace::Field(field.owner, field.name.clone());
                match source.map(|s| &s.kind) {
                    // `new Box<>(1, 2.5).value`
                    Some(ExprKind::FieldAccess { target: object, .. }) if !self.written_places.contains_key(&place) => {
                        let decl = self.generic_decls.get(&field.owner).filter(|_| field.owner == self.origin(cid))?;
                        let args = self.collection_type_args(target, object);
                        let written = decl.field_type(&field.name).filter(|_| args.len() == decl.type_params().len())?;
                        return Some(flatten(TypeRef { base: declared::substitute(&written.base, decl.type_params(), &args), ..written.clone() }));
                    }
                    _ => place,
                }
            }
            TypedExprKind::GlobalGet(slot) => WrittenPlace::Static(*slot),
            TypedExprKind::ArrayGet { target, .. } => {
                let array = match source.map(|s| &s.kind) {
                    Some(ExprKind::Index { target, .. }) => Some(&**target),
                    _ => None,
                };
                let array = self.declared_ref(target, array)?;
                return Some(TypeRef { dims: array.dims.checked_sub(1)?, ..array });
            }
            _ => return self.returned_ref(value, source),
        };
        self.written_places.get(&place).cloned()
    }

    /// `for (var c : items)` の `c` は、`items` の要素の型で宣言したものとして扱う
    pub(super) fn note_var_item(&mut self, name: &str, ty: Type, items: &TypedExpr, source: &Expr) {
        let items = match &items.kind {
            TypedExprKind::CallBuiltin { builtin: BuiltinId::SetToList, args } if !args.is_empty() => &args[0],
            _ => items,
        };
        let element = match items.ty {
            Type::Array(..) => self.declared_ref(items, Some(source)).map(|t| TypeRef { dims: t.dims.saturating_sub(1), ..t }),
            _ => self.collection_type_args(items, source).first().map(|a| TypeRef::scalar(a.clone())),
        };
        if let Some(element) = element {
            self.note_item(name, ty, element);
        }
    }

    /// 要素を受け取る変数 `name` を、`element` と書いて宣言したものとして扱う
    pub(super) fn note_item(&mut self, name: &str, ty: Type, element: TypeRef) {
        // `List<List<Number>>` の要素から取り出した値も、区別できるようにしておく
        let is_useful = |e: &TypeRef| (ty == Type::Any && e.dims == 0 && e.base == TypeAnn::Object) || self.shade_of(&TypeRef::scalar(e.base.clone())).is_named() || self.is_type_param(e) || self.holds_numbers(e);
        let Some(element) = Some(flatten(element)).filter(is_useful) else { return };
        if matches!(ty, Type::Any | Type::MapEntry(..) | Type::List(_) | Type::Set(_) | Type::Map(..) | Type::Object | Type::String | Type::Array(..) | Type::Class(_)) {
            self.note_written(name, element);
        }
    }

    /// `numbers.forEach(n -> …)` の `n` のように、要素を受け取るラムダ式の引数の型を、書かれた型引数から決めておく
    pub(super) fn note_lambda_items(&mut self, target: &TypedExpr, source: &Expr, name: &str, args: &[Expr]) {
        if let Type::Class(cid) = target.ty {
            return self.note_own_lambda_items(cid, target, source, name, args);
        }
        if name == "collect" && matches!(target.ty, Type::Stream(_)) {
            if let ([element], [collector]) = (self.collection_type_args(target, source).as_slice(), args) {
                self.note_collector_items(collector, element);
            }
            return;
        }
        let is_map = matches!(target.ty, Type::Map(..));
        let is_items = matches!(target.ty, Type::List(_) | Type::Set(_) | Type::Collection(_) | Type::Stream(_) | Type::Optional(_));
        let takes_items = matches!(
            name,
            "forEach" | "forEachOrdered" | "filter" | "map" | "mapToInt" | "mapToLong" | "mapToDouble" | "mapToObj" | "flatMap" | "peek"
                | "anyMatch" | "allMatch" | "noneMatch" | "takeWhile" | "dropWhile" | "removeIf" | "replaceAll" | "ifPresent"
                | "ifPresentOrElse" | "sort" | "sorted" | "min" | "max" | "reduce"
        );
        if !(is_items && takes_items || is_map && name == "forEach") || !args.iter().any(is_lambda) {
            return;
        }
        let items = self.collection_type_args(target, source);
        for lambda in args.iter().filter(|a| is_lambda(a)) {
            let ExprKind::Lambda { params, .. } = &lambda.kind else { continue };
            let types: Vec<TypeRef> = match items.as_slice() {
                [element] if !is_map => params.iter().map(|_| TypeRef::scalar(element.clone())).collect(),
                [_, _] if is_map => items.iter().cloned().map(TypeRef::scalar).collect(),
                _ => continue,
            };
            self.lambda_items.insert(lambda.span, types);
        }
    }

    /// `Collectors.groupingBy(q -> …)` のように、ストリームの要素 `element` を受け取るラムダ式
    fn note_collector_items(&mut self, collector: &Expr, element: &TypeAnn) {
        let ExprKind::MethodCall { target: Some(target), name, args } = &collector.kind else { return };
        if !matches!(&target.kind, ExprKind::Ident(n) if n == "Collectors") {
            return;
        }
        // 要素を受け取る引数の数と、同じ要素を集める `Collector` の引数の範囲
        let (count, inner) = match name.as_str() {
            "groupingBy" | "partitioningBy" | "filtering" => (1, 1..args.len()),
            "toMap" => (2, 0..0),
            "mapping" | "flatMapping" | "summingInt" | "summingLong" | "summingDouble" | "averagingInt" | "averagingLong"
            | "averagingDouble" | "summarizingInt" | "summarizingLong" | "summarizingDouble" => (1, 0..0),
            "collectingAndThen" => (0, 0..1),
            "teeing" => (0, 0..2),
            _ => return,
        };
        for lambda in args.iter().take(count).filter(|a| is_lambda(a)) {
            self.lambda_items.insert(lambda.span, vec![TypeRef::scalar(element.clone())]);
        }
        for collector in args.get(inner).unwrap_or_default() {
            self.note_collector_items(collector, element);
        }
    }

    /// `void each(Consumer<T> c)` のような自作のメソッドに渡した、ラムダ式の引数の型
    fn note_own_lambda_items(&mut self, class: u16, target: &TypedExpr, source: &Expr, name: &str, args: &[Expr]) {
        let class = self.origin(class);
        if !args.iter().any(is_lambda) {
            return;
        }
        let ids: Vec<u16> = self.classes[class as usize].methods.get(name).into_iter().flatten().filter(|m| m.params.len() == args.len()).map(|m| m.func_id).collect();
        let [id] = ids[..] else { return };
        let found = self.ancestors(class).into_iter().find_map(|c| {
            let decl = self.generic_decls.get(&c)?;
            decl.written_return(id).map(|(own, params, _)| (c, decl, own, params))
        });
        let Some((owner, decl, own, params)) = found.filter(|f| !f.1.type_params().is_empty()) else { return };
        let given = match source.kind {
            ExprKind::This | ExprKind::Super => return,
            _ => self.collection_type_args(target, source),
        };
        let bound: Option<Vec<TypeAnn>> = decl.type_params().iter().map(|(n, _)| self.type_arg_in(class, &given, owner, n)).collect();
        let Some(bound) = bound else { return };
        let mut items = Vec::new();
        for (lambda, param) in args.iter().zip(params).filter(|(a, _)| is_lambda(a)) {
            let types = functional_args(param);
            if types.is_empty() || types.iter().any(|t| mentions_any(&TypeRef::scalar(t.clone()), own)) {
                continue;
            }
            // `Predicate<? super T>` に渡したラムダ式の引数は、`T`
            let types = types.iter().map(|t| if let TypeAnn::SuperOf(inner) = t { &**inner } else { t });
            let types = types.map(|t| flatten(TypeRef::scalar(declared::substitute(t, decl.type_params(), &bound)))).collect();
            items.push((lambda.span, types));
        }
        self.lambda_items.extend(items);
    }

    /// 式を1つだけ書いたラムダ式の、結果の型を覚えておく
    pub(super) fn note_lambda_result(&mut self, lambda: Span, value: &TypedExpr, source: &Expr) {
        let ty = self.value_ref(value, source).filter(|t| !self.is_type_param(t));
        let args = self.collection_type_args(value, source);
        self.lambda_results.insert(lambda, (ty, args));
    }

    /// `Function<T, R>` の引数 `param` に渡したラムダ式の結果が、型引数 `name` に当てはまるなら、その型
    fn lambda_result_for(&self, param: &TypeRef, name: &str, lambda: &Expr) -> Option<TypeAnn> {
        let (TypeAnn::Function | TypeAnn::BiFunction | TypeAnn::Supplier, Some(TypeAnn::Named(ret))) = (&param.base, param.type_args.last()) else { return None };
        let (ty, _) = self.lambda_results.get(&lambda.span).filter(|_| ret == name && is_lambda(lambda))?;
        ty.clone().map(|ty| as_type_arg(flatten(ty)))
    }

    /// `stream.map(q -> …)` の要素の型。`flatMap` なら、結果のストリームの要素の型
    pub(super) fn mapped_args(&self, name: &str, lambda: &Expr) -> Vec<TypeAnn> {
        match (self.lambda_results.get(&lambda.span), name) {
            (Some((Some(ty), _)), "map" | "mapToObj") => vec![as_type_arg(flatten(ty.clone()))],
            (Some((_, args)), "flatMap") if args.len() == 1 => args.clone(),
            _ => Vec::new(),
        }
    }

    /// `T` の引数に渡した変数の、書かれた型 `Object` や `Number` が、上限に合うか。`Type` では分からないものだけを調べる
    pub(super) fn check_written_bounds(&mut self, call: &TypedExpr, source: &Expr) {
        let ExprKind::MethodCall { args: sources, .. } = &source.kind else { return };
        let (TypedExprKind::CallUser { args, .. } | TypedExprKind::CallVirtual { args, .. }) = &call.kind else { return };
        let Some(sig) = self.generic_calls.get(&source.span).filter(|_| !self.typed_calls.contains_key(&source.span)) else { return };
        let (args, params) = unpack_varargs(args, sig.params(), sources);
        if args.len() != sources.len() || params.len() != sources.len() {
            return;
        }
        let mut found = None;
        for ((param, arg), source) in params.iter().zip(args).zip(sources) {
            let TypeAnn::Named(name) = &param.base else { continue };
            let bound = sig.type_params().iter().find(|(n, _)| n == name).and_then(|(_, bound)| bound.as_deref());
            // `<T, U extends T>` の `T` は、ほかの引数から決まる。`T` に上限があれば、それと比べる
            let bound = bound.and_then(|b| sig.outermost_bound(b));
            let Some(bound) = bound.filter(|&b| b != "Object" && param.dims == 0 && param.type_args.is_empty()) else { continue };
            if !matches!(source.kind, ExprKind::Ident(_) | ExprKind::FieldAccess { .. }) || !matches!(arg.ty, Type::Object | Type::Any) {
                continue;
            }
            let shown = match self.arg_shade(arg, Some(source)) {
                Shade::Object => "Object",
                Shade::Number if bound != "Number" => "Number",
                Shade::Comparable if bound == "Number" || bound == "CharSequence" => "Comparable",
                _ => continue,
            };
            found = Some((format!("{shown} 型は、型パラメータ {name} の上限（extends {bound}）に合いません"), source.span));
            break;
        }
        if let Some((message, span)) = found {
            self.error(message, span);
        }
    }

    /// `Objects.requireNonNullElse(1, 'c')` の、2つの値に共通の型
    fn either_ref(&self, call: &TypedExpr, source: Option<&Expr>) -> Option<TypeRef> {
        let TypedExprKind::CallNative { name, args } = &call.kind else { return None };
        let ExprKind::MethodCall { args: sources, .. } = &source?.kind else { return None };
        let ([a, b], [x, y]) = (args.as_slice(), sources.as_slice()) else { return None };
        if name != "Objects::requireNonNullElse" {
            return None;
        }
        let places = [(a, x), (b, y)].into_iter().filter(|(value, _)| value.ty != Type::Null);
        let types: Option<Vec<TypeAnn>> = places.map(|(value, source)| self.value_ref(value, source).map(|ty| as_type_arg(flatten(ty)))).collect();
        self.join(&types?).map(|ty| flatten(TypeRef::scalar(ty)))
    }

    fn note_written(&mut self, name: &str, ty: TypeRef) {
        if let Some(v) = self.scopes.last_mut().and_then(|s| s.get_mut(name)) {
            v.written = Some(self.written_types.len() as u32);
            self.written_types.push(ty);
        }
    }

    /// 値を `Comparable` として見たときの、比べる相手の型。分からなければ `None`
    pub(super) fn arg_compared(&self, arg: &TypedExpr, source: Option<&Expr>) -> Option<Type> {
        match (&arg.kind, source.map(|s| (&s.kind, s.span))) {
            (_, Some((ExprKind::SwitchExpr { .. }, span))) => {
                self.common_shade(self.switch_arms.get(&span)?.iter().map(|a| (a.ty, a.shade, a.compared))).1
            }
            (TypedExprKind::Ternary { then_expr, else_expr, .. }, Some((ExprKind::Ternary { then_expr: a, else_expr: b, .. }, _)))
                if arg.ty == Type::Object =>
            {
                self.choice_shade([(then_expr, a), (else_expr, b)]).1
            }
            _ if matches!(arg.ty, Type::Object | Type::Any) => self.compared_type(&self.declared_ref(arg, source)?),
            _ => Some(arg.ty),
        }
    }

    /// `Comparable<Integer>` の `Integer`。`Integer` や `String` のように、比べる相手が決まっているものだけ
    pub(super) fn compared_type(&self, ty: &TypeRef) -> Option<Type> {
        let (base, args) = match &ty.base {
            TypeAnn::Parameterized(base, args) => (&**base, args),
            base => (base, &ty.type_args),
        };
        if ty.dims > 0 || !matches!(base, TypeAnn::Named(n) if n == "Comparable" && self.is_object_like(n)) {
            return None;
        }
        Some(match args.first()? {
            TypeAnn::String => Type::String,
            TypeAnn::BoxedInt => Type::Int,
            _ => return None,
        })
    }

    /// `Comparable<Integer>` に入れられるか。分からなければ `true`
    pub(super) fn fits_compared(ty: Type, compared: Type) -> bool {
        ty == compared || !(boxing::is_value_type(ty) || matches!(ty, Type::Char | Type::String | Type::Builtin(_)))
    }

    pub(super) fn report_compared(&mut self, given: &str, compared: Type, span: Span, context: &str) {
        self.error(
            format!("型が一致しません。{context} には Comparable<{}> 型が必要ですが、{} 型が渡されました", conversions::wrapper_name(compared, 0), given),
            span,
        );
    }

    /// `var n = number();` の変数は、`Number` と書いて宣言したものとして扱う
    pub(super) fn note_inferred_shade(&mut self, name: &str, value: &TypedExpr, source: Option<&Expr>) {
        if let Some(written) = self.declared_ref(value, source).filter(|t| value.ty == Type::Any && self.is_type_param(t)) {
            return self.note_written(name, written);
        }
        let ty = match self.arg_shade(value, source) {
            Shade::Number if matches!(value.ty, Type::Object | Type::Any) => "Number",
            Shade::NumberComparable if matches!(value.ty, Type::Object | Type::Any) => NUMBER_COMPARABLE,
            Shade::Comparable if matches!(value.ty, Type::Object | Type::Any) => "Comparable",
            Shade::Object if value.ty == Type::Any => {
                return self.note_written(name, TypeRef::scalar(TypeAnn::Object));
            }
            Shade::CharSequence if value.ty == Type::String => "CharSequence",
            _ if value.ty.is_array() => {
                let array = self.declared_ref(value, source);
                if let Some(ty) = array.filter(|t| self.shade_of(&TypeRef::scalar(t.base.clone())).is_named()) {
                    self.note_written(name, ty);
                }
                return;
            }
            _ if matches!(value.ty, Type::List(_) | Type::Set(_) | Type::Map(..) | Type::Collection(_) | Type::MapEntry(..) | Type::Class(_)) => {
                let type_args = source.map_or_else(Vec::new, |s| self.collection_type_args(value, s));
                let base = match value.ty {
                    Type::Set(_) => TypeAnn::Set,
                    Type::Map(..) => TypeAnn::Map,
                    Type::List(_) => TypeAnn::List,
                    Type::MapEntry(..) => TypeAnn::Named("Map.Entry".to_string()),
                    Type::Class(cid) => TypeAnn::Named(self.classes[self.origin(cid) as usize].name.clone()),
                    _ => TypeAnn::Collection,
                };
                if !type_args.is_empty() {
                    self.note_written(name, TypeRef { base, dims: 0, type_args });
                }
                return;
            }
            _ => return,
        };
        // `Comparable<String>` なら、比べる相手の型も覚えておく
        let compared = if ty == "Comparable" { self.arg_compared(value, source) } else { None };
        let type_args = match compared {
            Some(Type::String) => vec![TypeAnn::String],
            Some(Type::Int) => vec![TypeAnn::BoxedInt],
            _ => Vec::new(),
        };
        self.note_written(name, TypeRef { base: TypeAnn::Named(ty.to_string()), dims: 0, type_args });
    }

    /// `byte[]` や `int[]` の要素の幅。分からなければ 0
    fn array_width(&self, array: &TypedExpr, source: &Expr) -> u8 {
        match (&array.kind, &source.kind) {
            (_, ExprKind::NewArray { elem_ty, .. }) => checks::int_width(&TypeRef::scalar(elem_ty.clone())),
            (_, ExprKind::ArrayLiteral { elem_ty: Some(ty), .. }) => checks::int_width(ty),
            _ => self.int_width_of(array),
        }
    }

    /// `true ? id(1) : 0` のように、ジェネリックなメソッドの結果を含む式か
    fn is_open_choice(&self, source: &Expr, typed: &TypedExpr) -> bool {
        let is_generic = |e: &Expr| match &e.kind {
            ExprKind::MethodCall { .. } => self.generic_calls.get(&e.span).is_some_and(|sig| {
                matches!(&sig.ret().base, TypeAnn::Named(n) if sig.type_params().iter().any(|(t, _)| t == n))
            }),
            _ => false,
        };
        if !boxing::is_value_type(typed.ty) {
            return false;
        }
        let results: Vec<&Expr> = match &source.kind {
            ExprKind::Ternary { then_expr, else_expr, .. } => vec![then_expr, else_expr],
            ExprKind::SwitchExpr { arms, .. } => {
                arms.iter().filter_map(|a| if let SwitchExprBody::Expr(e) = &a.body { Some(e) } else { None }).collect()
            }
            _ => return false,
        };
        results.iter().any(|e| is_generic(e)) && !results.iter().all(|e| is_generic(e))
    }

    pub(super) fn arg_kinds(&self, args: &[TypedExpr], sources: &[Expr]) -> Vec<ArgKind> {
        // 外側のオブジェクトのように、書かれていない引数が前に付くことがある
        let hidden = args.len().saturating_sub(sources.len());
        let source_of = |i: usize| sources.get(i.checked_sub(hidden)?);
        let is_boxed = |a: &TypedExpr, source: Option<&Expr>| match (&a.kind, source) {
            // `(Integer) x`
            (TypedExprKind::CheckCast { .. }, _) => true,
            (TypedExprKind::CallNative { name, .. }, _) if name.ends_with("::valueOf") => true,
            (TypedExprKind::ArrayGet { target, .. }, _) => self.array_kind(target) == Some(ArrayKind::Boxed),
            (TypedExprKind::Ternary { .. } | TypedExprKind::GlobalGet(_), Some(source)) => self.is_wrapper_value(a, source),
            _ => self.is_nullable_boxed(a) || Self::is_boxed_int_element(a),
        };
        let kind = |(i, a): (usize, &TypedExpr)| {
            let source = source_of(i);
            ArgKind {
                is_boxed: is_boxed(a, source) || source.is_some_and(|s| self.is_wrapper_result(a, s) || self.is_boxed_switch(s)),
                is_open: source.is_some_and(|s| self.is_open_choice(s, a)),
                shade: self.arg_shade(a, source),
                element: source.map_or(Shade::Unknown, |s| self.array_element_shade(a, s)),
                compared: self.arg_compared(a, source),
            }
        };
        args.iter().enumerate().map(kind).collect()
    }

    /// JDK と同じ順でオーバーロードを選ぶ。
    /// 1. 箱に入れたり出したりせずに呼べるもの  2. それも含めて呼べるもの  3. 可変長引数
    pub(super) fn pick_overload<'a, T>(
        &self,
        candidates: &'a [T],
        signature: impl Fn(&'a T) -> (u16, &'a [Type], bool),
        args: &[Type],
        kinds: &[ArgKind],
    ) -> Option<&'a T> {
        // `Map<String, Number>` の `get` の値は、型が決まっていなくても、参照型と分かる
        let is_known = |i: usize| matches!(kinds.get(i).map(|k| k.shade), Some(Shade::Object | Shade::Number | Shade::NumberComparable | Shade::Comparable));
        let is_text = |i: usize| kinds.get(i).is_some_and(|k| k.shade == Shade::CharSequence);
        let known_type = |(i, &ty): (usize, &Type)| match ty {
            Type::Any if is_known(i) => Type::Object,
            // `CharSequence` は、`Type` では `String` と同じ
            Type::Any if is_text(i) => Type::String,
            _ => ty,
        };
        let args: Vec<Type> = args.iter().enumerate().map(known_type).collect();
        let args = args.as_slice();
        let given = |i: usize| Given { ty: args[i], kind: kinds.get(i).copied().unwrap_or_default() };
        let param = |id: u16, params: &[Type], i: usize| Given {
            ty: params[i],
            kind: ArgKind {
                is_boxed: self.reference_params.contains(&(id, i)),
                is_open: false,
                shade: self.param_shade(id, i),
                element: self.element_shade(id, i),
                compared: self.compared_params.get(&(id, i)).copied(),
            },
        };
        // `f(int...)` の、`i` 番目の引数の型
        let nth = |id: u16, params: &[Type], i: usize| {
            let last = params.len() - 1;
            if i < last {
                return param(id, params, i);
            }
            Given {
                ty: params[last].array_element_type().unwrap_or(Type::Object),
                kind: ArgKind {
                    is_boxed: self.takes_boxed_elements(id, last),
                    is_open: false,
                    shade: self.element_shade(id, last),
                    element: Shade::Unknown,
                    compared: None,
                },
            }
        };
        // `<T extends Comparable<T>> void f(T t)` と `f(Object)` の `f(new int[0])` では、`f(Object)` を選ぶ
        let fits_bounds = |c: &&'a T| {
            let id = signature(c).0;
            (0..args.len()).all(|i| match self.param_bounds.get(&(id, i)) {
                // `Comparable<String>` の値は、`T extends Comparable<T>` には合わない
                Some(bound) if matches!(args[i], Type::Object) => bound == "Object" || (bound == "Number" && given(i).kind.shade.is_number()),
                Some(bound) if given(i).kind.shade == Shade::CharSequence => bound == "CharSequence" || bound == "Object",
                // 値の型が混ざった switch 式
                Some(bound) if bound == "Comparable" && boxing::is_value_type(args[i]) && kinds.get(i).is_some_and(|k| k.compared.is_none()) => false,
                Some(bound) => self.fits_bound(args[i], bound, false) && (bound != "Comparable" || self.may_be_comparable(args[i])),
                None => true,
            })
        };
        let same_count: Vec<&T> = candidates.iter().filter(|&c| signature(c).1.len() == args.len()).collect();
        let bounded: Vec<&T> = same_count.iter().copied().filter(fits_bounds).collect();
        let same_count = if bounded.is_empty() { same_count } else { bounded };
        let is_open = kinds.iter().any(|k| k.is_open);
        // 式の型がはっきりしないときや、呼べるものがないときは、細かい違いを見ずに選ぶ（エラーは引数の検査で出す）
        // `f(Long)` と `f(int...)` の `f(1)` のように、可変長引数のほうだけが呼べる
        let fits_varargs = |c: &'a T| {
            let (id, params, is_varargs) = signature(c);
            is_varargs
                && args.len() + 1 >= params.len()
                && (0..args.len()).all(|i| self.fits_param(given(i), nth(id, params, i), true, true))
        };
        let is_plain = (0..args.len()).all(|i| match args[i] {
            Type::Object => given(i).kind.shade != Shade::Unknown,
            Type::Any | Type::Null => false,
            ty => is_clear(ty),
        });
        for (is_strict, allow_boxing) in [(true, false), (true, true), (false, false), (false, true)] {
            if !is_strict && !allow_boxing && is_plain && candidates.iter().any(fits_varargs) {
                break;
            }
            let fits = |a: Given, p: Given, allow_boxing: bool| self.fits_param(a, p, allow_boxing, is_strict);
            let fitting: Vec<&T> = same_count
                .iter()
                .copied()
                .filter(|&c| {
                    let (id, params, _) = signature(c);
                    (0..args.len()).all(|i| fits(given(i), param(id, params, i), allow_boxing))
                })
                .collect();
            // ほかのどの候補よりも具体的なもの
            let is_best = |&m: &&'a T| {
                let (mid, mine, _) = signature(m);
                fitting.iter().copied().all(|n| {
                    let (nid, theirs, _) = signature(n);
                    (0..args.len()).all(|i| fits(param(mid, mine, i), param(nid, theirs, i), false))
                })
            };
            // `f(T)` と `f(String)` では、型パラメータでないほうを選ぶ
            // `f(T)` と `f(Object)` があるなら、`T` には上限があるので、`f(T)` のほうが具体的
            let type_params = |&m: &&'a T| -> usize {
                let (id, params, _) = signature(m);
                let rank = |(i, &p): (usize, &Type)| match p {
                    Type::Any => 1,
                    Type::Object if self.param_shade(id, i) == Shade::Object => 2,
                    _ => 0,
                };
                params.iter().enumerate().map(rank).sum()
            };
            let best = fitting.iter().copied().filter(is_best).min_by_key(type_params);
            let exact = || fitting.iter().copied().find(|&c| signature(c).1.iter().zip(args).all(|(p, a)| p == a));
            if best.is_none() && args.contains(&Type::Null) && fitting.len() > 1 && exact().is_none() {
                self.is_ambiguous.set(true);
            }
            if best.is_none() && fitting.len() > 1 && (allow_boxing || exact().is_none()) {
                let is_value = |t: &Type| boxing::is_value_type(*t) || matches!(t, Type::String | Type::Object);
                self.is_boxing_ambiguous.set(is_open || fitting.iter().all(|&c| signature(c).1.iter().all(is_value)));
            }
            if let Some(found) = best.or_else(exact).or(fitting.first().copied()) {
                return Some(found);
            }
        }
        let fitting: Vec<&T> = candidates
            .iter()
            .filter(|&c| {
                let (_, params, is_varargs) = signature(c);
                is_varargs && self.matches_varargs(params, args) && (!is_plain || fits_varargs(c) || !candidates.iter().any(fits_varargs))
            })
            .collect();
        let count = args.len().max(1);
        let is_specific = |m: &'a T, n: &'a T| {
            let ((mid, mine, _), (nid, theirs, _)) = (signature(m), signature(n));
            (0..count.max(mine.len()).max(theirs.len())).all(|i| {
                let (a, b) = (nth(mid, mine, i), nth(nid, theirs, i));
                self.fits_param(a, b, false, true) || (a.ty == Type::StringBuilder && b.kind.shade == Shade::CharSequence)
            })
        };
        // `f(String, String...)` と `f(String...)` のように、引数の数だけが違い、どちらが具体的とも言えないもの
        let is_tied = |m: &'a T, n: &'a T| {
            let ((mid, mine, _), (nid, theirs, _)) = (signature(m), signature(n));
            mine.len() != theirs.len()
                && (0..count.max(mine.len()).max(theirs.len())).all(|i| {
                    let (a, b) = (nth(mid, mine, i), nth(nid, theirs, i));
                    let is_known = a.ty != Type::Object || a.kind.shade != Shade::Unknown;
                    a.ty == b.ty && a.kind.is_boxed == b.kind.is_boxed && a.kind.shade == b.kind.shade && is_known
                })
        };
        // 型がはっきりしていれば、確かに渡せるものだけから選ぶ
        let sure: Vec<&T> = candidates.iter().filter(|&c| fits_varargs(c)).collect();
        let is_all_clear = !is_open && args.iter().all(|&a| is_clear(a) && a != Type::Any);
        if is_all_clear {
            let has_best = sure.iter().any(|&m| sure.iter().all(|&n| is_specific(m, n) && !is_tied(m, n)));
            let is_ambiguous = sure.len() > 1 && !has_best && sure.iter().all(|&c| signature(c).1.iter().all(|&p| is_clear(p)));
            self.is_varargs_ambiguous.set(is_ambiguous);
        }
        let fitting = if is_all_clear && !sure.is_empty() { sure } else { fitting };
        // `f(T, T...)` と `f(List<T>, T...)` では、型パラメータでないほうを選ぶ
        let type_params = |&m: &&'a T| signature(m).1.iter().filter(|&&p| p == Type::Any).count();
        let best = fitting.iter().copied().filter(|&m| fitting.iter().all(|&n| is_specific(m, n))).min_by_key(type_params);
        best.or(fitting.first().copied())
    }

    fn fits_param(&self, arg: Given, param: Given, allow_boxing: bool, is_strict: bool) -> bool {
        let is_primitive = |t: Type| t.is_numeric() || t == Type::Boolean;
        if arg.ty == Type::Error {
            return true;
        }
        let reference = param.kind.is_boxed;
        if arg.ty != param.ty && !self.is_assignable(arg.ty, param.ty) && !(arg.ty == Type::Null && reference) {
            return false;
        }
        if is_strict && !self.fits_shade(arg, param) {
            return false;
        }
        if allow_boxing {
            return true;
        }
        let param_is_primitive = is_primitive(param.ty) && !reference;
        match arg.ty {
            Type::Null => !param_is_primitive,
            _ if arg.kind.is_open => false,
            _ if is_primitive(arg.ty) => arg.kind.is_boxed != param_is_primitive,
            _ => true,
        }
    }

    /// `Type` では区別しない違いも含めて、`arg` を `param` に渡せるか
    fn fits_shade(&self, arg: Given, param: Given) -> bool {
        if matches!(arg.ty, Type::Null | Type::Any) {
            return true;
        }
        let width = |g: Given| match g.kind.shade {
            Shade::Width(w) => w,
            _ => 32,
        };
        // `int` から `Double`、`Integer` から `Long` のような変換はない
        if param.kind.is_boxed && boxing::is_value_type(param.ty) {
            return arg.ty == param.ty && (param.ty != Type::Int || width(arg) == width(param));
        }
        match (param.kind.shade, arg.ty) {
            (Shade::Width(w), Type::Int) => width(arg) <= w,
            (Shade::Width(w), Type::Char) => w == 32,
            (Shade::Number, Type::Object) => arg.kind.shade.is_number(),
            (Shade::Number, ty) => self.fits_number(ty),
            (Shade::Comparable, Type::Object) => {
                let is_same = arg.kind.compared.is_none() || param.kind.compared.is_none() || arg.kind.compared == param.kind.compared;
                matches!(arg.kind.shade, Shade::Comparable | Shade::NumberComparable) && is_same
            }
            (Shade::Comparable, ty) if param.kind.compared.is_some_and(|c| !Self::fits_compared(ty, c)) => false,
            (Shade::Comparable, Type::String) => arg.kind.shade != Shade::CharSequence,
            (Shade::Comparable, ty) => self.may_be_comparable(ty),
            (shade, Type::String) => arg.kind.shade != Shade::CharSequence || shade == Shade::CharSequence || param.ty != Type::String,
            (shade, Type::Array(_, dims)) => {
                let is_nested = matches!(param.ty, Type::Array(_, d) if d < dims);
                match (arg.kind.shade, shade) {
                    (Shade::Primitives(a), Shade::Primitives(b)) | (Shade::Boxes(a), Shade::Boxes(b)) => a == b || a == 0 || b == 0,
                    (Shade::Primitives(_), Shade::Boxes(_) | Shade::References) => is_nested,
                    (Shade::Boxes(_) | Shade::References, Shade::Primitives(_)) => false,
                    _ => self.fits_element(arg.ty, arg.kind.element, param.ty, param.kind.element),
                }
            }
            _ => true,
        }
    }

    /// `String[]` を `Number[]` に渡すなど、要素の型が合わないものを除く
    fn fits_element(&self, given: Type, given_shade: Shade, needed: Type, needed_shade: Shade) -> bool {
        let (Type::Array(given, 1), Type::Array(needed, 1)) = (given, needed) else { return true };
        let given = given.to_type();
        match needed_shade {
            Shade::Number | Shade::Comparable if given == Type::Object => matches!(given_shade, Shade::Unknown) || given_shade == needed_shade,
            Shade::Number => given == Type::Any || self.fits_number(given),
            Shade::Comparable => given_shade != Shade::CharSequence && self.may_be_comparable(given),
            _ => given_shade != Shade::CharSequence || needed_shade == Shade::CharSequence || needed.to_type() != Type::String,
        }
    }

    /// `Number[]` の変数や `new Number[]{…}` の、要素の型
    fn array_element_shade(&self, array: &TypedExpr, source: &Expr) -> Shade {
        if !matches!(array.ty, Type::Array(_, 1)) {
            return Shade::Unknown;
        }
        match &source.kind {
            ExprKind::NewArray { elem_ty, .. } => self.shade_of(&TypeRef::scalar(elem_ty.clone())),
            ExprKind::ArrayLiteral { elem_ty: Some(ty), .. } => self.shade_of(&TypeRef::scalar(ty.base.clone())),
            _ => self.declared_ref(array, Some(source)).filter(|t| t.dims == 1).map_or(Shade::Unknown, |t| self.shade_of(&TypeRef::scalar(t.base))),
        }
    }

    /// `Number...` に `String[]` を渡していないか
    pub(super) fn check_element_shade(&mut self, arg: &TypedExpr, source: &Expr, param: Type, needed: Shade, context: &str) {
        let given = self.array_element_shade(arg, source);
        if matches!(arg.ty, Type::Array(..)) && !self.fits_element(arg.ty, given, param, needed) {
            let shown = |ty: Type, shade: Shade| shade.name(true).map_or_else(|| self.format_type(ty), |n| format!("{n}[]"));
            let (needed, given) = (shown(param, needed), shown(arg.ty, given));
            self.error(format!("型が一致しません。{context} には {needed} 型が必要ですが、{given} 型が渡されました"), source.span);
        }
    }

    /// `Number` に入れられる型か。`AtomicInteger` などは、クラスとして用意してある
    pub(super) fn fits_number(&self, ty: Type) -> bool {
        match ty {
            Type::Class(cid) => matches!(self.classes[cid as usize].name.as_str(), "AtomicInteger" | "AtomicLong"),
            _ => is_number(ty),
        }
    }

    pub(super) fn may_be_comparable(&self, ty: Type) -> bool {
        match ty {
            Type::Class(cid) => {
                let info = &self.classes[cid as usize];
                info.is_comparable || info.is_enum || info.name.contains(crate::ast::INTERSECTION)
            }
            Type::Array(..) | Type::List(_) | Type::Set(_) | Type::Collection(_) | Type::Map(..) | Type::Optional(_) => false,
            _ => true,
        }
    }

    /// `Number` の引数に `Object` 型の値を渡すなど、書かれた型を見ないと分からない間違い
    pub(super) fn check_object_arg(&mut self, arg: &TypedExpr, source: &Expr, func_id: u16, index: usize, context: &str) {
        let needed = self.param_shade(func_id, index);
        let is_char_sequence = arg.ty == Type::String && needed == Shade::Comparable && self.arg_shade(arg, Some(source)) == Shade::CharSequence;
        if is_char_sequence {
            self.error(format!("型が一致しません。{context} には Comparable 型が必要ですが、CharSequence 型が渡されました"), source.span);
        } else if matches!(arg.ty, Type::Object | Type::Any) {
            self.check_shade_value(arg, source, needed, context);
        }
    }

    /// `Number` の引数に文字列を渡すなど、`Type` では見分けられない間違い
    pub(super) fn check_arg_shade(&mut self, arg: &TypedExpr, func_id: u16, index: usize, span: Span, context: &str) {
        if let Some(&compared) = self.compared_params.get(&(func_id, index)).filter(|&&c| !Self::fits_compared(arg.ty, c)) {
            return self.report_compared(&conversions::wrapper_name(arg.ty, 0), compared, span, context);
        }
        let needed = match self.param_shade(func_id, index) {
            Shade::Number if arg.ty != Type::Object && arg.ty != Type::Any && !self.fits_number(arg.ty) => "Number",
            Shade::Comparable if !self.may_be_comparable(arg.ty) => "Comparable",
            shade => return self.check_width_arg(arg, shade, self.reference_params.contains(&(func_id, index)), span, context),
        };
        if matches!(arg.ty, Type::Error | Type::Null | Type::Void) {
            return;
        }
        let given = self.format_type(arg.ty);
        self.error(format!("型が一致しません。{context} には {needed} 型が必要ですが、{given} 型が渡されました"), span);
    }

    /// `Integer` の引数に `byte` の値を渡していないか
    pub(super) fn check_width_arg(&mut self, arg: &TypedExpr, needed: Shade, is_boxed: bool, span: Span, context: &str) {
        let Shade::Width(w) = needed else { return };
        let from = self.int_width_of(arg);
        if !is_boxed && w < 32 && matches!(arg.ty, Type::Int | Type::Char) && from > w {
            self.error(checks::narrowing_message(arg.ty, from, if w == 8 { "byte" } else { "short" }), span);
        }
        if !is_boxed || arg.ty != Type::Int {
            return;
        }
        let (needed, given) = match (from, w) {
            (8, 32) => ("Integer", "byte"),
            (16, 32) => ("Integer", "short"),
            (8, 16) => ("Short", "byte"),
            _ => return,
        };
        self.error(format!("型が一致しません。{context} には {needed} 型が必要ですが、{given} 型が渡されました"), span);
    }

    /// `println` や `append` のように、`char[]`・`String`・`Object` を受け取るものがあるメソッドの引数を検査する
    pub(super) fn check_overload_target(&mut self, arg: &Expr, method: &str, span: Span) {
        if self.is_undetermined(arg) {
            self.error(
                format!("引数の型が決まらないため、どの {method} を呼ぶのか決められません（いったん変数に入れてから渡してください）"),
                span,
            );
        }
    }

    /// 渡す先の型が決まらないと、型を決められない式か
    fn is_undetermined(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Ternary { then_expr, else_expr, .. } => self.is_undetermined(then_expr) || self.is_undetermined(else_expr),
            ExprKind::MethodCall { .. } if self.typed_calls.contains_key(&e.span) => false,
            ExprKind::MethodCall { name, args, .. } => match self.generic_calls.get(&e.span) {
                Some(sig) => self.is_undetermined_call(sig, args),
                None => match (name.as_str(), args.as_slice()) {
                    ("collect", [collector]) => self.is_undetermined_collector(collector),
                    ("collect", [supplier, _, _]) => self.is_inexact_ref(supplier),
                    _ => false,
                },
            },
            _ => false,
        }
    }

    /// 戻り値の型パラメータが、ラムダ式の結果だけから決まる呼び出しか
    fn is_undetermined_call(&self, sig: &GenericSig, args: &[Expr]) -> bool {
        let ret = sig.ret();
        let TypeAnn::Named(name) = &ret.base else { return false };
        let is_free = ret.dims == 0 && sig.type_params().iter().any(|(n, bound)| n == name && bound.is_none());
        if !is_free || sig.params().len() != args.len() {
            return false;
        }
        let mut is_used = false;
        for (param, arg) in sig.params().iter().zip(args) {
            let is_same = param.dims == 0 && matches!(&param.base, TypeAnn::Named(n) if n == name);
            if !is_same && !mentions(&param.base, name) && !param.type_args.iter().any(|a| mentions(a, name)) {
                continue;
            }
            is_used = true;
            let is_open = if is_same { self.is_undetermined(arg) } else { is_implicit_lambda(arg) || self.is_inexact_ref(arg) };
            if !is_open {
                return false;
            }
        }
        is_used
    }

    fn is_undetermined_collector(&self, e: &Expr) -> bool {
        let ExprKind::MethodCall { target: Some(target), name, args } = &e.kind else { return false };
        if !matches!(&target.kind, ExprKind::Ident(c) if c == "Collectors") {
            return false;
        }
        match (name.as_str(), args.as_slice()) {
            ("toCollection", [supplier]) | ("groupingBy", [_, supplier, _]) | ("toMap", [_, _, _, supplier]) => {
                self.is_inexact_ref(supplier)
            }
            ("collectingAndThen", [_, finisher]) | ("teeing", [_, _, finisher]) => {
                is_implicit_lambda(finisher) || self.is_inexact_ref(finisher)
            }
            ("mapping" | "filtering" | "flatMapping", [_, downstream]) => self.is_undetermined_collector(downstream),
            _ => false,
        }
    }

    /// `ArrayList::new` のように、渡す先の型が決まらないと、どれを指すのか決まらないメソッド参照
    fn is_inexact_ref(&self, e: &Expr) -> bool {
        let ExprKind::MethodRef { target, method, receiver: None } = &e.kind else { return false };
        let [class] = target.as_slice() else { return false };
        if self.lookup_var(class).is_some() {
            return false;
        }
        if let Some(&cid) = self.class_name_to_id.get(class) {
            return match method.as_str() {
                "new" => self.classes[cid as usize].constructors.len() > 1 || self.is_generic(cid),
                _ => {
                    let found = self.method_overloads(cid, method);
                    found.len() > 1
                        || self.is_generic(cid) && !found.is_empty()
                        || found.iter().any(|m| m.generic.as_ref().is_some_and(|g| g.has_type_params()))
                }
            };
        }
        match method.as_str() {
            "new" => matches!(
                class.as_str(),
                "ArrayList" | "LinkedList" | "Vector" | "Stack" | "ArrayDeque" | "PriorityQueue" | "HashSet" | "LinkedHashSet"
                    | "TreeSet" | "HashMap" | "LinkedHashMap" | "TreeMap" | "StringBuilder" | "String"
            ),
            "valueOf" => class == "String",
            _ => matches!(class.as_str(), "List" | "Set" | "Map" | "Collection" | "Collections" | "Optional"),
        }
    }
}

/// `Number` に入れられる型か
/// オーバーロードを選ぶときに、型の違いがはっきり分かるか（ラムダ式を受け取る型は、式の中身しだいで変わる）
fn is_clear(ty: Type) -> bool {
    !is_functional_interface(ty) && ty != Type::Error
}

fn is_number(ty: Type) -> bool {
    let is_builtin = |b: BuiltinClass| matches!(b.display_name(), "BigDecimal" | "BigInteger");
    (ty.is_numeric() && ty != Type::Char) || matches!(ty, Type::Builtin(b) if is_builtin(b))
}
