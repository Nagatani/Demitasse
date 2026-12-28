//! `println(x.collect(…))` のように、引数の型が決まらず、どのメソッドを呼ぶのか決められない呼び出し

use super::*;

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
            Self::Number => "Number",
            Self::Comparable => "Comparable",
            Self::CharSequence => "CharSequence",
            Self::Primitives(8) => "byte[]",
            Self::Primitives(16) => "short[]",
            _ => return None,
        })
    }

    /// `Type` では `Object` や `String` と同じになる型か
    pub(super) fn is_named(self) -> bool {
        matches!(self, Self::Number | Self::Comparable | Self::CharSequence)
    }
}

/// 配列の型を書いた場所
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum ArrayPlace {
    Field(u16, String),
    Static(u16),
    Return(u16),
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
                if let Some(Expr { kind: ExprKind::SwitchExpr { .. }, span }) = source {
                    return self.switch_shades.get(span).map(|s| s.0).unwrap_or_default();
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
                    // `List<Number>` の `get(0)` など
                    Some(ExprKind::MethodCall { target: Some(target), name, .. }) if boxing::returns_element(name) => {
                        let element = self.written_type(target).and_then(|t| match t.base {
                            TypeAnn::Parameterized(_, args) => args.last().cloned(),
                            _ => t.type_args.last().cloned(),
                        });
                        element.map_or(Shade::Unknown, |e| self.shade_of(&TypeRef::scalar(e)))
                    }
                    _ => self.declared_ref(arg, source).map_or(Shade::Unknown, |t| self.shade_of(&t)),
                }
            }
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

    fn choice_shade(&self, values: [(&TypedExpr, &Expr); 2]) -> (Shade, Option<Type>) {
        self.common_shade(values.map(|(v, source)| (v.ty, self.arg_shade(v, Some(source)), self.arg_compared(v, Some(source)))))
    }

    fn called_method(&self, call: &TypedExpr) -> Option<u16> {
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
        } else if has(Shade::Number) && all(&|ty, shade| shade == Shade::Number || self.fits_number(ty)) {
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

    pub(super) fn note_named_array(&mut self, place: ArrayPlace, ty: &TypeRef) {
        if ty.dims > 0 && self.shade_of(&TypeRef::scalar(ty.base.clone())).is_named() {
            self.named_arrays.insert(place, ty.clone());
        }
    }

    /// 書かれた型。`a.items[0]` のように、名前だけでは分からないものは、解析した式から探す
    fn declared_ref(&self, value: &TypedExpr, source: Option<&Expr>) -> Option<TypeRef> {
        if let Some(written) = source.and_then(|s| self.written_type(s)) {
            return Some(written);
        }
        let place = match &value.kind {
            TypedExprKind::GetField { target, field_idx } => {
                let Type::Class(cid) = target.ty else { return None };
                let field = self.classes[cid as usize].fields.iter().find(|f| f.idx == *field_idx)?;
                ArrayPlace::Field(field.owner, field.name.clone())
            }
            TypedExprKind::GlobalGet(slot) => ArrayPlace::Static(*slot),
            TypedExprKind::ArrayGet { target, .. } => {
                let array = match source.map(|s| &s.kind) {
                    Some(ExprKind::Index { target, .. }) => Some(&**target),
                    _ => None,
                };
                let array = self.declared_ref(target, array)?;
                return Some(TypeRef { dims: array.dims.checked_sub(1)?, ..array });
            }
            _ => ArrayPlace::Return(self.called_method(value)?),
        };
        self.named_arrays.get(&place).cloned()
    }

    /// `for (var c : items)` の `c` は、`items` の要素の型で宣言したものとして扱う
    pub(super) fn note_var_item(&mut self, name: &str, ty: Type, items: &TypedExpr, source: &Expr) {
        let element = match items.ty {
            Type::Array(..) => self.declared_ref(items, Some(source)).map(|t| TypeRef { dims: t.dims.saturating_sub(1), ..t }),
            _ => self.written_type_args(source).first().map(|a| TypeRef::scalar(a.clone())),
        };
        let Some(element) = element.filter(|e| self.shade_of(&TypeRef::scalar(e.base.clone())).is_named()) else { return };
        if matches!(ty, Type::Object | Type::String | Type::Array(..)) {
            self.note_written(name, element);
        }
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
            (_, Some((ExprKind::SwitchExpr { .. }, span))) => self.switch_shades.get(&span)?.1,
            (TypedExprKind::Ternary { then_expr, else_expr, .. }, Some((ExprKind::Ternary { then_expr: a, else_expr: b, .. }, _)))
                if arg.ty == Type::Object =>
            {
                self.choice_shade([(then_expr, a), (else_expr, b)]).1
            }
            _ if arg.ty == Type::Object => self.compared_type(&self.declared_ref(arg, source)?),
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

    pub(super) fn report_compared(&mut self, given: Type, compared: Type, span: Span, context: &str) {
        let boxed = |ty: Type| ElemType::from_type(ty).map_or_else(|| ty.to_string(), |e| e.boxed_display_name());
        self.error(
            format!("型が一致しません。{context} には Comparable<{}> 型が必要ですが、{} 型が渡されました", boxed(compared), boxed(given)),
            span,
        );
    }

    /// `var n = number();` の変数は、`Number` と書いて宣言したものとして扱う
    pub(super) fn note_inferred_shade(&mut self, name: &str, value: &TypedExpr, source: Option<&Expr>) {
        let ty = match self.arg_shade(value, source) {
            Shade::Number if value.ty == Type::Object => "Number",
            Shade::Comparable if value.ty == Type::Object => "Comparable",
            Shade::CharSequence if value.ty == Type::String => "CharSequence",
            _ if value.ty.is_array() => {
                let array = self.declared_ref(value, source);
                if let Some(ty) = array.filter(|t| self.shade_of(&TypeRef::scalar(t.base.clone())).is_named()) {
                    self.note_written(name, ty);
                }
                return;
            }
            _ => return,
        };
        self.note_written(name, TypeRef::scalar(TypeAnn::Named(ty.to_string())));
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
                is_boxed: is_boxed(a, source) || source.is_some_and(|s| self.is_wrapper_result(a, s)),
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
                Some(bound) if matches!(args[i], Type::Object) => bound == "Object" || (bound == "Number" && given(i).kind.shade == Shade::Number),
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
            (Shade::Number, Type::Object) => arg.kind.shade == Shade::Number,
            (Shade::Number, ty) => self.fits_number(ty),
            (Shade::Comparable, Type::Object) => {
                let is_same = arg.kind.compared.is_none() || param.kind.compared.is_none() || arg.kind.compared == param.kind.compared;
                arg.kind.shade == Shade::Comparable && is_same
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
            Type::Array(..) | Type::List(_) | Type::Set(_) | Type::Map(..) | Type::Optional(_) => false,
            _ => true,
        }
    }

    /// `Number` の引数に `Object` 型の値を渡すなど、書かれた型を見ないと分からない間違い
    pub(super) fn check_object_arg(&mut self, arg: &TypedExpr, source: &Expr, func_id: u16, index: usize, context: &str) {
        let needed = self.param_shade(func_id, index);
        let is_char_sequence = arg.ty == Type::String && needed == Shade::Comparable && self.arg_shade(arg, Some(source)) == Shade::CharSequence;
        if is_char_sequence {
            self.error(format!("型が一致しません。{context} には Comparable 型が必要ですが、CharSequence 型が渡されました"), source.span);
        } else if arg.ty == Type::Object {
            self.check_shade_value(arg, source, needed, context);
        }
    }

    /// `Number` の引数に文字列を渡すなど、`Type` では見分けられない間違い
    pub(super) fn check_arg_shade(&mut self, arg: &TypedExpr, func_id: u16, index: usize, span: Span, context: &str) {
        if let Some(&compared) = self.compared_params.get(&(func_id, index)).filter(|&&c| !Self::fits_compared(arg.ty, c)) {
            return self.report_compared(arg.ty, compared, span, context);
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
            ExprKind::MethodCall { .. } if self.typed_calls.contains(&e.span) => false,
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
