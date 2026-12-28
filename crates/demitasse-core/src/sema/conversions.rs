//! 代入・キャスト・複合代入で、基本型とラッパー型、配列、型パラメータの値を変換できるかの検査（JLS 5章）

use super::*;

/// 計算の結果などではなく、値の型が確かに分かる式か
pub(super) fn is_known(value: &TypedExpr) -> bool {
    match &value.kind {
        TypedExprKind::NullLit
        | TypedExprKind::IntLit(_)
        | TypedExprKind::LongLit(_)
        | TypedExprKind::DoubleLit(_)
        | TypedExprKind::FloatLit(_)
        | TypedExprKind::CharLit(_)
        | TypedExprKind::LocalGet(_)
        | TypedExprKind::GlobalGet(_)
        | TypedExprKind::GetField { .. }
        | TypedExprKind::ArrayGet { .. }
        | TypedExprKind::ArrayLen(_)
        | TypedExprKind::CallUser { .. }
        | TypedExprKind::CallVirtual { .. }
        | TypedExprKind::Assign { .. }
        | TypedExprKind::Update { .. }
        | TypedExprKind::CompoundAssign { .. }
        | TypedExprKind::IntToByte(_)
        | TypedExprKind::IntToShort(_)
        | TypedExprKind::CallBuiltin {
            builtin: BuiltinId::StrLength | BuiltinId::ListSize | BuiltinId::SetSize | BuiltinId::MapSize,
            ..
        } => true,
        TypedExprKind::Unary { operand: e, .. }
        | TypedExprKind::UnboxCheck(e)
        | TypedExprKind::CheckCast { expr: e, .. }
        | TypedExprKind::ConvertNum { expr: e, .. }
        | TypedExprKind::IntToDouble(e)
        | TypedExprKind::DoubleToInt(e)
        | TypedExprKind::CharToInt(e) => is_known(e),
        TypedExprKind::Binary { left, right, .. } => is_known(left) && is_known(right),
        TypedExprKind::Ternary { then_expr, else_expr, .. } => is_known(then_expr) && is_known(else_expr),
        _ => false,
    }
}

/// 基本型を広げる変換か（JLS 5.1.2）
fn is_widening(from: Type, to: Type) -> bool {
    let rank = |t: Type| match t {
        Type::Char => 0,
        Type::Int => 1,
        Type::Long => 2,
        Type::Float => 3,
        Type::Double => 4,
        _ => 5,
    };
    rank(from) < rank(to) && rank(to) < 5
}

fn is_number(ty: Type) -> bool {
    ty.is_numeric() || ty == Type::Char
}

fn number_name(ty: Type, width: u8) -> String {
    match (ty, width) {
        (Type::Int, 8) => "byte".to_string(),
        (Type::Int, 16) => "short".to_string(),
        _ => ty.to_string(),
    }
}

fn wrapper_name(ty: Type, width: u8) -> String {
    match (ty, width) {
        (Type::Int, 8) => "Byte".to_string(),
        (Type::Int, 16) => "Short".to_string(),
        _ => ElemType::from_type(ty).map_or_else(String::new, |e| e.boxed_display_name()),
    }
}

/// `null` になることがある、ラッパー型の `switch` 式の中身
fn nullable_switch(value: &TypedExpr) -> Option<&TypedExpr> {
    match &value.kind {
        TypedExprKind::CheckCast { expr, .. } | TypedExprKind::UnboxCheck(expr) => {
            matches!(expr.kind, TypedExprKind::SwitchExpr { .. }).then_some(&**expr).or_else(|| nullable_switch(expr))
        }
        _ => None,
    }
}

impl Analyzer {
    /// 書かれた型 `written` の変数・フィールド・戻り値に、`value` を入れられるか
    pub(super) fn check_conversion(&mut self, value: &TypedExpr, source: &Expr, written: &TypeRef, ty: Type, context: &str) {
        if written.dims == 0 && written.base.is_boxed_primitive() {
            self.check_boxing(value, source, ty, checks::int_width(written), context);
        }
        if written.dims == 0 && written.base.is_primitive() && nullable_switch(value).is_some() {
            self.error(format!("{context} は基本型なので、null になることがある switch 式の値は入れられません"), source.span);
        }
        if written.dims > 0 {
            self.check_array_value(value, source, ty, self.shade_of(written), context);
        }
        self.check_shade_value(value, source, self.shade_of(written), context);
        if let Some(compared) = self.compared_type(written).filter(|&c| !Self::fits_compared(value.ty, c)) {
            self.report_compared(value.ty, compared, source.span, context);
        }
        self.check_char_sequence(value, source, ty, self.shade_of(written), context);
        self.check_type_param_value(value, source, ty, context);
        let TypeAnn::Named(name) = &written.base else { return };
        let is_value = boxing::is_value_type(value.ty) || value.ty == Type::String;
        if written.dims == 0 && ty == Type::Any && is_value && self.lookup_type_param(name).is_some() {
            let given = self.format_type(value.ty);
            self.error(format!("型が一致しません。{context} には型パラメータ {name} 型が必要ですが、{given} 型が渡されました"), source.span);
        }
    }

    /// `Number` や `Comparable` と書いた変数・フィールド・戻り値に、入れられない値か
    pub(super) fn check_shade_value(&mut self, value: &TypedExpr, source: &Expr, needed: Shade, context: &str) {
        let shown = match needed {
            Shade::Number => "Number",
            Shade::Comparable => "Comparable",
            _ => return,
        };
        let given = match value.ty {
            Type::Error | Type::Null | Type::Void | Type::Any => return,
            Type::Object => match self.arg_shade(value, Some(source)) {
                Shade::Object => "Object".to_string(),
                Shade::Number if needed == Shade::Comparable => "Number".to_string(),
                Shade::Comparable if needed == Shade::Number => "Comparable".to_string(),
                _ => return,
            },
            ty if needed == Shade::Number && self.fits_number(ty) => return,
            Type::String if needed == Shade::Comparable && self.arg_shade(value, Some(source)) == Shade::CharSequence => "CharSequence".to_string(),
            ty if needed == Shade::Comparable && self.may_be_comparable(ty) => return,
            ty => self.format_type(ty),
        };
        self.error(format!("型が一致しません。{context} には {shown} 型が必要ですが、{given} 型が渡されました"), source.span);
    }

    /// `CharSequence` の値を、キャストせずに `String` に入れていないか
    pub(super) fn check_char_sequence(&mut self, value: &TypedExpr, source: &Expr, target: Type, needed: Shade, context: &str) {
        if value.ty == Type::String
            && target == Type::String
            && needed != Shade::CharSequence
            && self.arg_shade(value, Some(source)) == Shade::CharSequence
        {
            self.error(format!("型が一致しません。{context} には String 型が必要ですが、CharSequence 型が渡されました"), source.span);
        }
    }

    /// `new G<String>(c)` や `g.set(c)` で、型パラメータ `T` の引数に、型引数と合わない値を渡していないか。
    /// `Type` では、`G<String>` と `G<CharSequence>` を区別しないので、書かれた型引数を使う
    pub(super) fn check_type_arg_values(
        &mut self,
        (class, func_id): (u16, u16),
        type_args: &[TypeAnn],
        args: &[TypedExpr],
        sources: &[Expr],
        context: &str,
    ) {
        // 外側のオブジェクトのように、書かれていない引数が前に付くことがある
        let hidden = args.len().saturating_sub(sources.len());
        for ((i, arg), source) in args.iter().enumerate().skip(hidden).zip(sources) {
            let Some((Some(owner), name)) = self.type_var_params.get(&(func_id, i)) else { continue };
            let Some(written) = self.type_arg_in(self.origin(class), type_args, *owner, name) else { continue };
            if written == TypeAnn::String {
                self.check_char_sequence(arg, source, Type::String, Shade::Unknown, context);
            } else if !matches!(arg.ty, Type::Array(..)) {
                self.check_shade_value(arg, source, self.shade_of(&TypeRef::scalar(written)), context);
            }
        }
    }

    /// `class C<T> extends A<List<T>>` の `C<String>` を、親の `owner`（`A<U>`）として見たときの、`name`（`U`）の型引数
    fn type_arg_in(&self, class: u16, type_args: &[TypeAnn], owner: u16, name: &str) -> Option<TypeAnn> {
        let mut queue = vec![(class, type_args.to_vec())];
        let mut i = 0;
        while i < queue.len() && i < 64 {
            let (class, args) = queue[i].clone();
            if class == owner {
                let params = self.generic_decls.get(&class)?.type_params();
                return args.get(params.iter().position(|(n, _)| n == name)?).cloned();
            }
            if let Some(decl) = self.super_args.get(&class) {
                queue.extend(decl.1.iter().map(|(sup, written)| {
                    (*sup, written.iter().map(|a| super::declared::substitute(a, &decl.0, &args)).collect())
                }));
            }
            i += 1;
        }
        None
    }

    /// `new G<String>()` や `G<String>` の変数の、書かれた型引数
    pub(super) fn written_type_args(&self, source: &Expr) -> Vec<TypeAnn> {
        if let ExprKind::NewObject { type_args, .. } = &source.kind {
            return type_args.clone();
        }
        match self.written_type(source) {
            Some(TypeRef { base: TypeAnn::Parameterized(_, args), dims: 0, .. }) => args,
            Some(TypeRef { type_args, dims: 0, .. }) => type_args,
            _ => Vec::new(),
        }
    }

    /// `(Byte) i` のように、中身の違うラッパー型へのキャストや、`Number` から `char` へのキャストか
    pub(super) fn check_wrapper_cast(&mut self, value: &TypedExpr, source: &Expr, target_ty: &TypeAnn, target: Type, span: Span) {
        let is_number = self.shade_of(&TypeRef::scalar(target_ty.clone())) == Shade::Number;
        if value.ty == Type::String && is_number && self.arg_shade(value, Some(source)) != Shade::CharSequence {
            self.error("String 型の値を Number 型にキャストすることはできません", span);
            return;
        }
        if is_number && matches!(value.ty, Type::Char | Type::Boolean) {
            self.error(format!("{} 型の値を Number 型にキャストすることはできません", self.format_type(value.ty)), span);
            return;
        }
        if value.ty == Type::Object && target_ty.is_primitive() {
            let shown = match (self.arg_shade(value, Some(source)), target) {
                (Shade::Number, Type::Char | Type::Boolean) => "Number",
                (Shade::Comparable, _) => "Comparable",
                _ => return,
            };
            self.error(format!("{shown} 型を {target} 型にキャストできません"), span);
            return;
        }
        if !target_ty.is_boxed_primitive() || value.ty != Type::Int || target != Type::Int || !is_known(value) {
            return;
        }
        let (from, to) = (self.int_width_of(value), checks::int_width(&TypeRef::scalar(target_ty.clone())));
        if from != 0 && from != to {
            let given = match self.is_boxed_arg(value, source) {
                true => wrapper_name(Type::Int, from),
                false => number_name(Type::Int, from),
            };
            self.error(format!("{given} 型の値を {} 型にキャストすることはできません", wrapper_name(Type::Int, to)), span);
        }
    }

    /// 複合代入の左側の、`Type` では区別しない型
    pub(super) fn place_shade(&self, place: &TypedPlace) -> Shade {
        match place {
            TypedPlace::Local(slot) => {
                let mut vars = self.scopes.iter().rev().flat_map(|s| s.values());
                let written = vars.find(|v| v.slot == *slot).and_then(|v| v.written);
                written.and_then(|i| self.written_types.get(i as usize)).map_or(Shade::Unknown, |t| self.shade_of(t))
            }
            TypedPlace::Global(slot) => self.global_shades.get(slot).copied().unwrap_or_default(),
            TypedPlace::Field { target, field_idx } => self.field_shade(target.ty, *field_idx),
            TypedPlace::Array { .. } => Shade::Unknown,
        }
    }

    pub(super) fn field_shade(&self, owner: Type, field_idx: u16) -> Shade {
        let Type::Class(cid) = owner else { return Shade::Unknown };
        let field = self.classes[cid as usize].fields.iter().find(|f| f.idx == field_idx);
        field.and_then(|f| self.field_shades.get(&(f.owner, f.name.clone()))).copied().unwrap_or_default()
    }

    /// `Double d = 1;` のように、別の基本型からラッパー型へは変換できない
    pub(super) fn check_boxing(&mut self, value: &TypedExpr, source: &Expr, target: Type, width: u8, context: &str) {
        let value = nullable_switch(value).unwrap_or(value);
        if let (TypedExprKind::SwitchExpr { arms, .. }, ExprKind::SwitchExpr { arms: sources, .. }) = (&value.kind, &source.kind) {
            for (arm, source) in arms.iter().zip(sources) {
                let (TypedSwitchExprBody::Expr(value), SwitchExprBody::Expr(source)) = (&arm.body, &source.body) else { continue };
                let is_cast = matches!(source.kind, ExprKind::Cast { .. });
                let value = match &value.kind {
                    // 代入先の型に合わせて変換してある
                    TypedExprKind::ConvertNum { expr, .. } | TypedExprKind::IntToDouble(expr) if !is_cast => expr,
                    _ => value,
                };
                self.check_boxing(value, source, target, width, context);
            }
            return;
        }
        if !is_number(value.ty) || !is_number(target) {
            return;
        }
        // `Byte b = 5;` や `Character c = 97;` は、定数なら変換できる
        let takes_constant = target == Type::Char || matches!(width, 8 | 16);
        if takes_constant && matches!(value.ty, Type::Int | Type::Char) && self.const_value(value).is_some() {
            return;
        }
        let from = self.int_width_of(value);
        let is_mismatch = if value.ty == target {
            target == Type::Int && matches!((from, width), (8 | 16, 32) | (8, 16))
        } else {
            is_widening(value.ty, target) && is_known(value)
        };
        if is_mismatch {
            let (given, wrapper) = (number_name(value.ty, from), wrapper_name(target, width));
            self.error(
                format!("{context} には {wrapper} 型が必要ですが、{given} 型が渡されました（{given} から {wrapper} へは自動で変換されません）"),
                source.span,
            );
        }
    }

    /// `int[]` と `Integer[]`、`byte[]` と `int[]` のように、変換できない配列か
    pub(super) fn check_array_value(&mut self, value: &TypedExpr, source: &Expr, target: Type, needed: Shade, context: &str) {
        let (Type::Array(_, given_dims), Type::Array(_, dims)) = (value.ty, target) else { return };
        let given = self.arg_shade(value, Some(source));
        let is_mismatch = match (given, needed) {
            (Shade::Primitives(a), Shade::Primitives(b)) | (Shade::Boxes(a), Shade::Boxes(b)) => a != b && a != 0 && b != 0,
            (Shade::Primitives(_), Shade::Boxes(_)) | (Shade::Boxes(_), Shade::Primitives(_)) => true,
            (Shade::Primitives(_), Shade::References) => given_dims == dims,
            _ => false,
        };
        if !is_mismatch {
            return;
        }
        let show = |ty: Type, shade: Shade| {
            let (Type::Array(elem, dims), brackets) = (ty, "[]") else { return String::new() };
            let base = match shade {
                Shade::Primitives(w) => number_name(elem.to_type(), w),
                Shade::Boxes(w) => wrapper_name(elem.to_type(), w),
                _ => elem.to_type().to_string(),
            };
            base + &brackets.repeat(usize::from(dims))
        };
        let (needed, given) = (show(target, needed), show(value.ty, given));
        self.error(format!("型が一致しません。{context} には {needed} 型が必要ですが、{given} 型が渡されました"), source.span);
    }

    /// 型パラメータ `T` の値を、`Integer` や `String` としてそのまま使っていないか
    pub(super) fn check_type_param_value(&mut self, value: &TypedExpr, source: &Expr, target: Type, context: &str) {
        if value.ty != Type::Any || !(boxing::is_value_type(target) || target == Type::String) {
            return;
        }
        let Some(TypeRef { base: TypeAnn::Named(name), dims: 0, .. }) = self.written_type(source) else { return };
        if self.lookup_type_param(&name) == Some(Type::Any) {
            let needed = self.format_type(target);
            self.error(format!("型が一致しません。{context} には {needed} 型が必要ですが、型パラメータ {name} の値が渡されました"), source.span);
        }
    }

    /// `(int) d` の `d` が `Double` のように、ラッパー型の値を、中身と違う基本型にキャストしていないか
    pub(super) fn check_unboxing_cast(&mut self, value: &TypedExpr, source: &Expr, target_ty: &TypeAnn, target: Type, span: Span) {
        // ラムダ式の引数には、どちらか分からないものがある
        if matches!(&source.kind, ExprKind::Ident(name) if self.unsure_params.contains(name)) {
            return;
        }
        let is_cast = matches!(&source.kind, ExprKind::Cast { target_ty, .. } if target_ty.is_primitive());
        if !is_number(value.ty) || !is_number(target) || is_cast || !self.is_boxed_arg(value, source) {
            return;
        }
        let from = self.int_width_of(value);
        let to = checks::int_width(&TypeRef::scalar(target_ty.clone()));
        let fits = if value.ty == target {
            target != Type::Int || from <= to
        } else {
            is_widening(value.ty, target) && !(value.ty == Type::Char && to != 32 && target == Type::Int)
        };
        if !fits {
            let (wrapper, to) = (wrapper_name(value.ty, from), number_name(target, to));
            let inner = number_name(value.ty, from);
            self.error(format!("{wrapper} 型を {to} 型にキャストできません（({to}) ({inner}) のように、先に {inner} にしてください）"), span);
        }
    }

    /// `Integer i` の `i *= 0.5` のように、計算した結果をラッパー型に戻せない複合代入か
    pub(super) fn check_boxed_compound(&mut self, place: &TypedPlace, place_ty: Type, calc_ty: Type, line: u32, span: Span) {
        if !is_number(place_ty) {
            return;
        }
        let kind = match place {
            TypedPlace::Local(slot) => TypedExprKind::LocalGet(*slot),
            TypedPlace::Global(slot) => TypedExprKind::GlobalGet(*slot),
            TypedPlace::Field { target, field_idx } => TypedExprKind::GetField { target: target.clone(), field_idx: *field_idx },
            TypedPlace::Array { target, index } => TypedExprKind::ArrayGet { target: target.clone(), index: index.clone() },
        };
        let read = TypedExpr { kind, ty: place_ty, line };
        let width = self.int_width_of(&read);
        if self.is_boxed_value(&read) && (calc_ty != place_ty || (place_ty == Type::Int && matches!(width, 8 | 16))) {
            let wrapper = wrapper_name(place_ty, width);
            self.error(format!("計算した結果の {calc_ty} 型の値を、{wrapper} 型の変数に入れることはできません"), span);
        }
    }

    /// `hashCode` や `toString` の、`Object` での宣言と合わない戻り値の型
    pub(super) fn check_object_method(&mut self, m: &MethodDecl) {
        let is_object = |p: &Param| p.ty.dims == 0 && p.ty.base == TypeAnn::Object;
        let needed = match (m.name.as_str(), &m.params[..]) {
            ("hashCode", []) => TypeAnn::Int,
            ("toString", []) => TypeAnn::String,
            ("equals", [p]) if is_object(p) => TypeAnn::Boolean,
            ("getClass" | "notify" | "notifyAll" | "wait", []) => {
                self.error(format!("Object の final メソッド '{}' はオーバーライドできません", m.name), m.span);
                return;
            }
            _ => return,
        };
        if m.is_static || m.return_type.dims > 0 || m.return_type.base != needed {
            let shown = match needed {
                TypeAnn::Int => "int",
                TypeAnn::String => "String",
                _ => "boolean",
            };
            self.error(format!("メソッド '{}' は、Object での宣言と同じ {shown} 型を返す、static でないメソッドにしてください", m.name), m.span);
        }
    }

    /// 定数の `case` の型が、`switch` の対象に合うか
    pub(super) fn check_case_type(&mut self, selector: &TypedExpr, source: &Expr, label: &TypedExpr, span: Span) {
        let constant = is_number(label.ty) || matches!(label.ty, Type::String | Type::Boolean);
        if constant && selector.ty == Type::Object && (self.is_declared_object(source) || self.written_type(source).is_some()) {
            self.error("Object 型などの値の case に、定数は書けません（case Integer i when i == 1 のように書いてください）", span);
            return;
        }
        if selector.ty != Type::Int {
            return;
        }
        let width = self.int_width_of(selector);
        if matches!(width, 8 | 16) {
            self.check_narrowing(label, width, span);
        } else if width == 32 && label.ty == Type::Char && self.is_boxed_value(selector) {
            self.error("型が一致しません。case ラベル には Integer 型が必要ですが、char 型が渡されました", span);
        }
    }
}
