//! `Integer` の値を `int` として使う場所（アンボクシング）。
//! `null` かもしれない値には、`NullPointerException` を起こす検査を付ける。

use super::*;

/// 配列の要素が基本型か、`Integer` などのラッパー型か
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ArrayKind {
    Primitive,
    Boxed,
}

impl ArrayKind {
    pub(super) fn of(ty: &TypeRef) -> Option<Self> {
        match &ty.base {
            _ if ty.dims == 0 => None,
            base if base.is_primitive() => Some(Self::Primitive),
            base if base.is_boxed_primitive() => Some(Self::Boxed),
            _ => None,
        }
    }
}

/// ラムダ式が基本型の値を返す、標準の関数型インターフェースか
fn returns_primitive(interface: &str) -> bool {
    let to_primitive = ["ToInt", "ToLong", "ToDouble"].iter().any(|s| interface.starts_with(s));
    to_primitive
        || interface.ends_with("Predicate")
        || interface.ends_with("ToIntFunction")
        || interface.ends_with("ToLongFunction")
        || interface.ends_with("ToDoubleFunction")
        || interface == "BooleanSupplier"
        || ["Int", "Long", "Double"].iter().any(|p| {
            interface.strip_prefix(p).is_some_and(|rest| matches!(rest, "Supplier" | "UnaryOperator" | "BinaryOperator"))
        })
}

/// `IntConsumer` のように、ラムダ式の引数がすべて基本型になる、標準の関数型インターフェースか
pub(super) fn takes_primitive(ty: &TypeRef) -> bool {
    let TypeAnn::Named(name) = &ty.base else { return false };
    ["Int", "Long", "Double"].iter().any(|p| name.strip_prefix(p).is_some_and(|rest| rest.starts_with(char::is_uppercase)))
        && ["Consumer", "Function", "Predicate", "UnaryOperator", "BinaryOperator"].iter().any(|s| name.ends_with(s))
}

/// 渡したラムダ式の結果を、基本型として使うメソッドか
fn uses_primitive_result(method: &str) -> bool {
    let kinds = ["Int", "Long", "Double"];
    let prefixes = ["mapTo", "summing", "averaging", "summarizing", "comparing", "thenComparing"];
    prefixes.iter().any(|p| method.strip_prefix(p).is_some_and(|kind| kinds.contains(&kind)))
}

/// 要素を `Integer` などのラッパー型で持つ、標準ライブラリの型か（`OptionalInt` は `int` で持つ）
fn holds_elements(ty: Type) -> bool {
    match ty {
        Type::List(_) | Type::Collection(_) | Type::Set(_) | Type::Map(..) | Type::MapEntry(..) | Type::Optional(_) => true,
        Type::Builtin(bc) => matches!(bc, BuiltinClass::Iterator | BuiltinClass::PriorityQueue),
        _ => false,
    }
}

/// `size` や `indexOf` のような `int` ではなく、入れておいた要素を返すメソッドか
pub(super) fn returns_element(method: &str) -> bool {
    let prefixes = ["get", "peek", "poll", "remove", "first", "last", "orElse", "compute", "floor", "ceiling", "higher", "lower"];
    let names = [
        "pop", "push", "element", "next", "previous", "max", "min", "merge",
        "put", "putIfAbsent", "replace", "set", "elementAt",
    ];
    prefixes.iter().any(|p| method.starts_with(p)) && method != "lastIndexOf" || names.contains(&method)
}

/// `map.putIfAbsent(k, v)` や `queue.poll()` のように、入れておいた要素（なければ `null`）を返す呼び出しか。
/// `list.remove(値)` や `set.remove(値)` のように、`boolean` を返すものは含めない
pub(super) fn is_element_result(expr: &TypedExpr) -> bool {
    let (args, is_named) = match &expr.kind {
        TypedExprKind::CallNative { name, args } => {
            let method = name.rsplit("::").next().unwrap_or(name);
            (args, returns_element(method) && !method.starts_with("getAs"))
        }
        TypedExprKind::CallBuiltin { builtin, args } => {
            use BuiltinId::*;
            (args, matches!(builtin, ListGet | ListSet | ListRemove | MapGet | MapGetOrDefault | MapPut | MapRemove | OptGet))
        }
        _ => return false,
    };
    let holds = |ty: Type| match ty {
        Type::List(e) | Type::Collection(e) | Type::Set(e) | Type::Optional(e) => e.to_type() == expr.ty,
        Type::Map(k, v) => k.to_type() == expr.ty || v.to_type() == expr.ty,
        Type::MapEntry(k, v) => k.to_elem().to_type() == expr.ty || v.to_elem().to_type() == expr.ty,
        _ => holds_elements(ty),
    };
    is_named && is_value_type(expr.ty) && args.first().is_some_and(|a| holds(a.ty))
}

pub(super) fn is_value_type(ty: Type) -> bool {
    ty.is_numeric() || ty == Type::Boolean
}

/// 呼ぶたびに違う要素を取り出すメソッドの呼び出しか（`stack.pop() == stack.pop()` は、違う要素の比較になる）
fn takes_out(expr: &TypedExpr) -> bool {
    let is_taking = |method: &str| ["pop", "poll", "remove", "next", "previous", "dequeue"].iter().any(|p| method.starts_with(p));
    match &expr.kind {
        TypedExprKind::CallNative { name, .. } => is_taking(name.rsplit("::").next().unwrap_or(name)),
        TypedExprKind::CallVirtual { method_name, .. } => is_taking(method_name),
        TypedExprKind::CallBuiltin { builtin, .. } => matches!(builtin, BuiltinId::ListRemove | BuiltinId::MapRemove),
        _ => false,
    }
}

/// `set.first() == set.last()` のように、同じ値が2つ入らないところの要素か。値が同じなら、同じオブジェクトになる
fn are_unique_elements(a: &TypedExpr, b: &TypedExpr) -> bool {
    let source = |e: &TypedExpr| match &e.kind {
        TypedExprKind::CallNative { name, args } => {
            let owner = args.first()?;
            let is_unique = matches!(owner.ty, Type::Set(_)) || (matches!(owner.ty, Type::Map(..)) && name.ends_with("Key"));
            is_unique.then(|| format!("{:?}", owner.kind))
        }
        _ => None,
    };
    source(a).is_some_and(|s| Some(s) == source(b))
}

/// ラッパー型のオブジェクトを、どこから持ってきたか
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// 変数（`boxed_int_group` の番号）
    Var(u32),
    /// フィールド・配列やコレクションの要素・メソッドの戻り値
    Place,
    /// `Integer.valueOf(…)`
    New,
}

/// ラッパー型の変数の番号。`(スコープ, 名前, 番号)`
pub(super) type BoxedGroups = Vec<(usize, String, u32)>;

/// 変数 `b` の `b.v` か、static フィールド
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BoxedPlace {
    Field { owner: u16, field_idx: u16 },
    Global(u16),
}

impl BoxedPlace {
    fn field(target: &TypedExpr, field_idx: u16) -> Option<Self> {
        match target.kind {
            TypedExprKind::LocalGet(owner) => Some(Self::Field { owner, field_idx }),
            _ => None,
        }
    }
}

/// `Integer` や `Object`、型パラメータの値のように、ラッパー型のオブジェクトが入る型か
fn may_hold_wrapper(ty: Type) -> bool {
    is_value_type(ty) || matches!(ty, Type::Any | Type::Object)
}

/// フィールドの持ち主や、メソッドを呼ぶ相手
fn owner_of(expr: &TypedExpr) -> Option<&TypedExpr> {
    match &expr.kind {
        TypedExprKind::GetField { target, .. } => Some(target),
        TypedExprKind::CallVirtual { receiver, .. } => Some(receiver),
        TypedExprKind::CallUser { args, .. } => args.first(),
        _ => None,
    }
}

/// `x.v == x.v` や `x.getV() == x.v` のように、同じオブジェクトを2回読んでいるかもしれないか
fn may_read_same_place(a: &TypedExpr, b: &TypedExpr) -> bool {
    let shown = |e: &TypedExpr| format!("{:?}", e.kind);
    if takes_out(a) {
        return false;
    }
    let (left, right) = (shown(a), shown(b));
    let is_field = |e: &TypedExpr| matches!(e.kind, TypedExprKind::GetField { .. });
    match (owner_of(a), owner_of(b)) {
        _ if left.contains("NewObject") => false,
        _ if left == right => true,
        (Some(x), Some(y)) => is_field(a) != is_field(b) && shown(x) == shown(y),
        _ => are_unique_elements(a, b),
    }
}

/// 渡した値を、しまっておくかもしれないメソッドか
fn may_store_args(method: &str) -> bool {
    let reads = ["print", "format", "equals", "compare", "contains", "indexOf", "lastIndexOf", "get", "valueOf", "toString", "hash"];
    !reads.iter().any(|p| method.starts_with(p))
}

impl Analyzer {
    /// 変数の型が `Object`・`Number`・`Comparable` か、型パラメータか（ラッパー型のオブジェクトも入る）
    pub(super) fn is_open_type(&self, ty: &TypeRef) -> bool {
        let base = match &ty.base {
            TypeAnn::Parameterized(base, _) => base,
            base => base,
        };
        ty.dims == 0
            && match base {
                TypeAnn::Object => true,
                TypeAnn::Named(n) if self.lookup_type_param(n).is_some() => true,
                TypeAnn::Named(n) => matches!(n.as_str(), "Number" | "Comparable") && !self.class_name_to_id.contains_key(n),
                _ => false,
            }
    }

    fn wrapper_origin(&self, expr: &TypedExpr, source: &Expr) -> Option<Origin> {
        if let TypedExprKind::LocalGet(_) = expr.kind {
            return self.boxed_int_group_of(expr).flatten().map(Origin::Var);
        }
        if let Some(None) = self.boxed_int_group_of(expr) {
            return Some(Origin::New);
        }
        let is_place = match &expr.kind {
            TypedExprKind::GetField { .. } | TypedExprKind::GlobalGet(_) | TypedExprKind::CallUser { .. } | TypedExprKind::CallVirtual { .. } => {
                !is_value_type(expr.ty) || self.is_boxed_value(expr)
            }
            TypedExprKind::ArrayGet { target, .. } if is_value_type(expr.ty) => self.array_kind(target) == Some(ArrayKind::Boxed),
            TypedExprKind::ArrayGet { .. } => self.written_type(source).is_some_and(|t| self.is_open_type(&t)),
            TypedExprKind::CallBuiltin { builtin, .. } if !is_value_type(expr.ty) => {
                matches!(builtin, BuiltinId::ListGet | BuiltinId::ListRemove | BuiltinId::MapGet | BuiltinId::OptGet)
            }
            _ => is_element_result(expr) || Self::is_boxed_int_element(expr),
        };
        is_place.then_some(Origin::Place)
    }

    /// 変数の値が、ほかの場所にも入っているかもしれないか
    fn is_shared(&self, group: u32) -> bool {
        self.boxed_shared.contains(&group)
            || self.boxed_aliases.get(&group).into_iter().flatten().any(|g| self.boxed_shared.contains(g))
    }

    /// `list.add(a)` や `new Box(a)` のように、変数の値をほかの場所にも入れる式なら、覚えておく
    pub(super) fn note_shared_args(&mut self, expr: &Expr) {
        let args: &[Expr] = match &expr.kind {
            ExprKind::MethodCall { name, args, .. } if may_store_args(name) => args,
            ExprKind::NewObject { args, .. } | ExprKind::SuperCtorCall { args } | ExprKind::ThisCtorCall { args } => args,
            ExprKind::ArrayLiteral { elements, .. } => elements,
            ExprKind::FieldAssign { value, .. } | ExprKind::IndexAssign { value, .. } | ExprKind::Assign { value, .. } => {
                std::slice::from_ref(value)
            }
            _ => return,
        };
        // 変数どうしの代入は、`note_boxed_alias` で調べる
        let is_local = |a: &Self, e: &Expr| matches!(&e.kind, ExprKind::Assign { name, .. } if a.lookup_var(name).is_some());
        if is_local(self, expr) {
            return;
        }
        for arg in args {
            let ExprKind::Ident(name) = &arg.kind else { continue };
            if let Some(group) = self.lookup_var(name).and_then(|v| v.boxed_int_group) {
                self.share(group);
            }
        }
    }

    /// `group` の変数と、同じオブジェクトを指すかもしれない変数の値が、ほかの場所にも入った
    fn share(&mut self, group: u32) {
        if !self.capture_stack.is_empty() {
            // ラムダ式の外の変数の番号は変えられない
            self.boxed_shared.insert(group);
            return;
        }
        let related = |a: &Self, g: u32| a.may_be_same_object(Some(g), Some(group));
        for (i, name, old) in self.boxed_groups() {
            if related(self, old) && !self.is_shared(old) {
                let new = self.merged_group(old, old);
                self.boxed_shared.insert(new);
                self.set_boxed_group(i, &name, new);
            }
        }
    }

    /// ラッパー型の変数の、今の番号。`(スコープ, 名前, 番号)`
    pub(super) fn boxed_groups(&self) -> BoxedGroups {
        let vars = self.scopes.iter().enumerate().flat_map(|(i, s)| s.iter().map(move |(n, v)| (i, n, v)));
        vars.filter_map(|(i, n, v)| Some((i, n.clone(), v.boxed_int_group?))).collect()
    }

    fn set_boxed_group(&mut self, scope: usize, name: &str, group: u32) {
        if let Some(v) = self.scopes.get_mut(scope).and_then(|s| s.get_mut(name)) {
            v.boxed_int_group = Some(group);
        }
    }

    pub(super) fn restore_boxed_groups(&mut self, groups: &BoxedGroups) {
        for (i, name, group) in groups {
            self.set_boxed_group(*i, name, *group);
        }
    }

    /// 2つの通り道が合わさったところ。変数の値は、今のものか `other` のもの
    pub(super) fn join_boxed_groups(&mut self, other: &BoxedGroups) {
        for (i, name, old) in other {
            let now = self.scopes.get(*i).and_then(|s| s.get(name)).and_then(|v| v.boxed_int_group);
            if let Some(now) = now.filter(|g| g != old) {
                let new = self.merged_group(now, *old);
                self.set_boxed_group(*i, name, new);
            }
        }
    }

    /// `a` か `b` のオブジェクトを指す変数の、新しい番号
    fn merged_group(&mut self, a: u32, b: u32) -> u32 {
        let new = self.alloc_boxed_group();
        let mut sources = HashSet::from([a, b]);
        for g in [a, b] {
            sources.extend(self.boxed_aliases.get(&g).into_iter().flatten());
            if self.is_shared(g) {
                self.boxed_shared.insert(new);
            }
            if self.boxed_items.contains(&g) {
                self.boxed_items.insert(new);
            }
        }
        self.boxed_aliases.insert(new, sources);
        new
    }

    /// 文として書いた `a = 1000;` の代入先に、新しい番号を付ける。前の値を入れた変数とは、別のオブジェクトになる
    pub(super) fn replace_boxed_group(&mut self, name: &str, value: Option<&TypedExpr>) {
        let new = self.alloc_boxed_group();
        if let Some(value) = value {
            self.note_boxed_alias(new, value);
        }
        if let Some(v) = self.lookup_var_mut(name) {
            v.boxed_int_group = Some(new);
        }
    }

    /// `b.v = 1000;` のように、文として代入したところを調べる
    pub(super) fn note_replaced(&mut self, stmt: &Expr, done: &TypedExpr) {
        if self.replace_disabled > 0 {
            return;
        }
        // `a = …` は、代入のところで番号を変えている
        if let ExprKind::Update { name, .. } | ExprKind::Assign { name, .. } = &stmt.kind {
            let is_plain = matches!(stmt.kind, ExprKind::Assign { op: AssignOp::Assign, .. });
            if !is_plain && self.lookup_var(name).is_some_and(|v| v.boxed_int_group.is_some()) {
                self.replace_boxed_group(name, None);
            }
        }
        let is_new = |a: &Self, e: &TypedExpr| {
            is_value_type(e.ty) && (!a.is_boxed_value(e) || matches!(a.boxed_int_group_of(e), Some(None)))
        };
        let place = match &done.kind {
            TypedExprKind::SetField { target, field_idx, value } if is_new(self, value) => BoxedPlace::field(target, *field_idx),
            TypedExprKind::GlobalSet { slot, value } if is_new(self, value) => Some(BoxedPlace::Global(*slot)),
            TypedExprKind::CompoundAssign { place: TypedPlace::Field { target, field_idx }, .. } => BoxedPlace::field(target, *field_idx),
            TypedExprKind::CompoundAssign { place: TypedPlace::Global(slot), .. } => Some(BoxedPlace::Global(*slot)),
            _ => None,
        };
        if let Some(place) = place {
            let stamp = self.next_boxed_group;
            self.new_places.push((place, stamp));
        }
    }

    /// 代入やメソッドの呼び出しのあとは、`new_places` のところに、前からあったオブジェクトが入っているかもしれない
    pub(super) fn forget_new_places(&mut self, done: &TypedExpr) {
        let may_write = matches!(
            done.kind,
            TypedExprKind::Assign { .. }
                | TypedExprKind::Update { .. }
                | TypedExprKind::CompoundAssign { .. }
                | TypedExprKind::SetField { .. }
                | TypedExprKind::GlobalSet { .. }
                | TypedExprKind::CallUser { .. }
                | TypedExprKind::CallVirtual { .. }
                | TypedExprKind::CallClosure { .. }
                | TypedExprKind::NewObject { .. }
        );
        if may_write {
            self.new_places.clear();
        }
    }

    /// `place` の値は、変数 `group` に値を入れたあとで作ったものか
    fn is_newer_place(&self, place: &TypedExpr, group: u32) -> bool {
        let place = match &place.kind {
            TypedExprKind::GetField { target, field_idx } => BoxedPlace::field(target, *field_idx),
            TypedExprKind::GlobalGet(slot) => Some(BoxedPlace::Global(*slot)),
            _ => None,
        };
        place.is_some_and(|p| self.new_places.iter().any(|(q, stamp)| *q == p && group < *stamp))
    }

    /// 拡張 for 文の変数には、いつも要素が入っている
    pub(super) fn note_loop_item(&mut self, name: &str, ty: &TypeRef, is_boxed: bool) {
        let is_named = self.shade_of(&TypeRef { dims: 0, ..ty.clone() }).is_named();
        if is_named || self.is_object_like_ref(ty) || self.is_type_param(ty) || self.holds_numbers(ty) {
            if let Some(v) = self.scopes.last_mut().and_then(|s| s.get_mut(name)) {
                v.written = Some(self.written_types.len() as u32);
                self.written_types.push(ty.clone());
            }
        }
        if ty.dims > 0 || !(is_boxed || self.is_open_type(ty)) {
            return;
        }
        let group = self.alloc_boxed_group();
        self.boxed_shared.insert(group);
        self.boxed_items.insert(group);
        if let Some(v) = self.scopes.last_mut().and_then(|s| s.get_mut(name)) {
            v.boxed_int_group = Some(group);
        }
    }

    /// ラッパー型のオブジェクトどうしの `==`。別々に作ったものと考えられるなら、`-128`〜`127` の整数だけを同じとみなす。
    /// 同じオブジェクトかもしれないなら、値で比べる。当てはまらなければ `None`
    pub(super) fn wrapper_identity(
        &mut self,
        op: BinaryOp,
        left: (&TypedExpr, &Expr),
        right: (&TypedExpr, &Expr),
        span: Span,
    ) -> Option<TypedExpr> {
        if !may_hold_wrapper(left.0.ty) || !may_hold_wrapper(right.0.ty) {
            return None;
        }
        for (choice, other, is_left) in [(left, right, true), (right, left, false)] {
            if let Some(call) = self.choice_identity(op, choice, other, is_left, span) {
                return Some(call);
            }
        }
        let (a, b) = (self.wrapper_origin(left.0, left.1)?, self.wrapper_origin(right.0, right.1)?);
        if is_value_type(left.0.ty) && is_value_type(right.0.ty) && left.0.ty != right.0.ty {
            return None;
        }
        let may_be_same = match (a, b) {
            (Origin::New, _) | (_, Origin::New) => false,
            (Origin::Var(x), Origin::Var(y)) => {
                let is_item = |g| self.boxed_items.contains(&g);
                self.may_be_same_object(Some(x), Some(y))
                    || (is_item(x) && self.is_shared(y))
                    || (is_item(y) && self.is_shared(x))
            }
            (Origin::Var(x), Origin::Place) => self.is_shared(x) && !self.is_newer_place(right.0, x),
            (Origin::Place, Origin::Var(x)) => self.is_shared(x) && !self.is_newer_place(left.0, x),
            (Origin::Place, Origin::Place) => may_read_same_place(left.0, right.0),
        };
        let line = span.line;
        let (tl, tr) = (left.0.clone(), right.0.clone());
        if may_be_same {
            let is_same_type = tl.ty == tr.ty;
            let kind = TypedExprKind::Binary { op, left: Box::new(tl), right: Box::new(tr) };
            return is_same_type.then_some(TypedExpr { kind, ty: Type::Boolean, line });
        }
        let call = TypedExprKind::CallNative { name: "Integer::refEq".to_string(), args: vec![tl, tr] };
        let call = TypedExpr { kind: call, ty: Type::Boolean, line };
        Some(match op {
            BinaryOp::Ne => TypedExpr { kind: TypedExprKind::Unary { op: UnaryOp::Not, operand: Box::new(call) }, ty: Type::Boolean, line },
            _ => call,
        })
    }

    /// `(c ? a : b) == x` を `c ? a == x : b == x` として調べる
    fn choice_identity(
        &mut self,
        op: BinaryOp,
        (choice, source): (&TypedExpr, &Expr),
        other: (&TypedExpr, &Expr),
        is_left: bool,
        span: Span,
    ) -> Option<TypedExpr> {
        let TypedExprKind::Ternary { cond, then_expr, else_expr } = &choice.kind else { return None };
        let ExprKind::Ternary { then_expr: then_source, else_expr: else_source, .. } = &source.kind else { return None };
        if !matches!(other.0.kind, TypedExprKind::LocalGet(_)) || !self.is_wrapper_value(choice, source) {
            return None;
        }
        self.wrapper_origin(other.0, other.1)?;
        let mut compare = |value: &TypedExpr, value_source: &Expr| {
            let (l, r) = if is_left { ((value, value_source), other) } else { (other, (value, value_source)) };
            let found = self.wrapper_identity(op, l, r, span);
            Box::new(found.unwrap_or_else(|| self.combine_binary(op, l.0.clone(), r.0.clone(), span)))
        };
        let (then_expr, else_expr) = (compare(then_expr, then_source), compare(else_expr, else_source));
        let kind = TypedExprKind::Ternary { cond: cond.clone(), then_expr, else_expr };
        Some(TypedExpr { kind, ty: Type::Boolean, line: span.line })
    }

    /// `==` の両辺が、コレクションか `Integer[]` などから取り出した、別々のオブジェクトか
    pub(super) fn are_distinct_elements(&self, a: &TypedExpr, b: &TypedExpr) -> bool {
        let is_element = |e: &TypedExpr| {
            Self::is_boxed_int_element(e)
                || is_element_result(e)
                || matches!(&e.kind, TypedExprKind::ArrayGet { target, .. }
                    if is_value_type(e.ty) && self.array_kind(target) == Some(ArrayKind::Boxed))
        };
        is_element(a)
            && is_element(b)
            && (takes_out(a) || format!("{:?}", a.kind) != format!("{:?}", b.kind))
            && !are_unique_elements(a, b)
    }

    /// ラッパー型の変数 `group` に `value` を入れたので、`value` の変数と同じオブジェクトを指すかもしれない
    pub(super) fn note_boxed_alias(&mut self, group: u32, value: &TypedExpr) {
        match &value.kind {
            TypedExprKind::LocalGet(slot) => {
                let source = match self.boxed_int_group_of(value) {
                    Some(Some(g)) => g,
                    // 拡張 for 文の変数などには番号がないので、変数の場所で見分ける
                    _ => u32::MAX - u32::from(*slot),
                };
                let mut found = self.boxed_aliases.get(&source).cloned().unwrap_or_default();
                found.insert(source);
                self.boxed_aliases.entry(group).or_default().extend(found);
            }
            TypedExprKind::Assign { value, .. } => self.note_boxed_alias(group, value),
            TypedExprKind::Ternary { then_expr, else_expr, .. } => {
                self.note_boxed_alias(group, then_expr);
                self.note_boxed_alias(group, else_expr);
            }
            TypedExprKind::CheckCast { expr, .. } => self.note_boxed_alias(group, expr),
            _ if matches!(value.ty, Type::Any | Type::Object) || self.is_boxed_value(value) => {
                self.boxed_shared.insert(group);
            }
            _ => {}
        }
    }

    /// ラッパー型の変数2つが、同じオブジェクトを指すかもしれないか
    pub(super) fn may_be_same_object(&self, a: Option<u32>, b: Option<u32>) -> bool {
        let (Some(a), Some(b)) = (a, b) else { return false };
        let sources = |g: u32| self.boxed_aliases.get(&g).into_iter().flatten().copied().chain([g]);
        sources(a).any(|x| sources(b).any(|y| x == y))
    }

    /// `String.format(Locale.US, "%tA", date)` を `String.format(Locale.$format(Locale.US, "%tA"), date)` に直す。
    /// 最初の引数が `Locale` でなければ `None`
    pub(super) fn localized_format_args(&mut self, name: &str, args: &[Expr]) -> Option<Vec<Expr>> {
        let [locale, format, rest @ ..] = args else { return None };
        if !matches!(name, "format" | "printf") || !self.is_locale(locale) {
            return None;
        }
        let span = format.span;
        let owner = Expr { kind: ExprKind::Ident("Locale".to_string()), span };
        let marked = ExprKind::MethodCall {
            target: Some(Box::new(owner)),
            name: "$format".to_string(),
            args: vec![locale.clone(), format.clone()],
        };
        Some(std::iter::once(Expr { kind: marked, span }).chain(rest.iter().cloned()).collect())
    }

    /// 書式 `args[format]` に、その後ろの引数のうち `byte` と `short` のものの印を付ける（`%x` で表示する桁数が違う）
    pub(super) fn mark_small_args(&self, args: &mut [TypedExpr], format: usize) {
        let widths = args[format + 1..].iter().map(|a| match if a.ty == Type::Int { self.int_width_of(a) } else { 0 } {
            8 => 'B',
            16 => 'S',
            _ => '-',
        });
        let widths: String = widths.collect();
        if args[format].ty != Type::String || widths.chars().all(|w| w == '-') {
            return;
        }
        let line = args[format].line;
        let text = |kind| TypedExpr { kind, ty: Type::String, line };
        let original = std::mem::replace(&mut args[format], text(TypedExprKind::NullLit));
        let marked = vec![text(TypedExprKind::StringLit(widths)), original];
        args[format] = text(TypedExprKind::CallNative { name: "Locale::$widths".to_string(), args: marked });
    }

    /// `String.format(Locale.US, "%.1f", x)` の `Locale` か
    pub(super) fn is_locale(&mut self, arg: &Expr) -> bool {
        if !matches!(arg.kind, ExprKind::Ident(_) | ExprKind::FieldAccess { .. } | ExprKind::MethodCall { .. } | ExprKind::Cast { .. }) {
            return false;
        }
        let reported = self.diagnostics.len();
        let ty = self.analyze_expr(arg).ty;
        self.diagnostics.truncate(reported);
        ty == Type::Builtin(BuiltinClass::Locale)
    }

    /// `Integer` など、`null` かもしれない値か。普通の `int` の計算を遅くしないように、分かるものだけを答える
    pub(super) fn is_boxed_value(&self, expr: &TypedExpr) -> bool {
        if !is_value_type(expr.ty) {
            return false;
        }
        match &expr.kind {
            TypedExprKind::NullLit | TypedExprKind::CheckCast { .. } => true,
            TypedExprKind::GlobalGet(slot) => self.boxed_globals.contains(slot),
            TypedExprKind::ArrayGet { target, .. } => self.array_kind(target) == Some(ArrayKind::Boxed),
            TypedExprKind::CallClosure { .. } => true,
            // `(x = queue.poll()) != null` の型は、代入先と同じ
            TypedExprKind::Assign { slot, op: AssignOp::Assign, .. } => {
                self.is_boxed_var_expr(&TypedExpr { kind: TypedExprKind::LocalGet(*slot), ty: expr.ty, line: expr.line })
            }
            TypedExprKind::GlobalSet { slot, .. } => self.boxed_globals.contains(slot),
            TypedExprKind::ArraySet { target, .. } => self.array_kind(target) == Some(ArrayKind::Boxed),
            TypedExprKind::SetField { target, field_idx, .. } => {
                let Type::Class(cid) = target.ty else { return false };
                self.classes[cid as usize].fields.iter().any(|f| f.idx == *field_idx && f.is_boxed)
            }
            TypedExprKind::Ternary { then_expr, else_expr, .. } => {
                [then_expr, else_expr].iter().any(|e| e.ty == Type::Null || self.is_boxed_value(e))
            }
            TypedExprKind::CallBuiltin { builtin: BuiltinId::OptOrElse | BuiltinId::OptOrElseGet, .. } => true,
            _ => self.is_nullable_boxed(expr) || Self::is_boxed_int_element(expr),
        }
    }

    /// `list.remove(x)` の `x` が、`int`（番号）ではなく `Integer`（値）か。`char` と `Character` も同じように見分ける。
    /// `is_boxed_value` と違い、`int` を返すものを「かもしれない」で含めない。`source` は `expr` の元のコード
    pub(super) fn is_wrapper_object(&self, expr: &TypedExpr, source: &Expr) -> bool {
        matches!(expr.ty, Type::Int | Type::Char) && self.is_wrapper_value(expr, source)
    }

    /// `Short` か `Byte` として宣言した変数や、`Short.valueOf(…)` の、型の名前
    pub(super) fn narrow_wrapper(&self, expr: &TypedExpr, source: &Expr) -> Option<&'static str> {
        if expr.ty != Type::Int || !self.is_wrapper_value(expr, source) {
            return None;
        }
        match &source.kind {
            ExprKind::Ident(name) => match self.lookup_var(name)?.int_width {
                8 => Some("Byte"),
                16 => Some("Short"),
                _ => None,
            },
            ExprKind::MethodCall { target: Some(owner), name, .. } if name == "valueOf" => match &owner.kind {
                ExprKind::Ident(class) if class == "Byte" => Some("Byte"),
                ExprKind::Ident(class) if class == "Short" => Some("Short"),
                _ => None,
            },
            _ => None,
        }
    }

    /// `Integer` や `Double` など、ラッパー型の値か（`x.getClass()` は、ラッパー型でだけ使える）
    pub(super) fn is_wrapper_value(&self, expr: &TypedExpr, source: &Expr) -> bool {
        if !is_value_type(expr.ty) {
            return false;
        }
        match (&expr.kind, &source.kind) {
            (TypedExprKind::UnboxCheck(_), _) => false,
            // `Integer` の変数への代入や `++` は、式の型も `Integer`
            (TypedExprKind::Assign { slot, .. } | TypedExprKind::Update { slot, .. }, _) => {
                self.is_boxed_var_expr(&TypedExpr { kind: TypedExprKind::LocalGet(*slot), ty: expr.ty, line: expr.line })
            }
            (_, ExprKind::Cast { target_ty, .. }) => target_ty.is_boxed_primitive(),
            // 片方が `int` なら、全体も `int` になる
            (
                TypedExprKind::Ternary { then_expr, else_expr, .. },
                ExprKind::Ternary { then_expr: then_source, else_expr: else_source, .. },
            ) => {
                // `z ? i : null` は、`i` が `int` でも `Integer` になる
                let has_null = [then_source, else_source].iter().any(|s| matches!(s.kind, ExprKind::NullLit));
                has_null || (self.is_wrapper_value(then_expr, then_source) && self.is_wrapper_value(else_expr, else_source))
            }
            (_, ExprKind::MethodCall { name, args, .. }) => match &expr.kind {
                TypedExprKind::CallClosure { .. } => matches!(name.as_str(), "get" | "call" | "apply"),
                TypedExprKind::CallBuiltin { args: typed, .. } | TypedExprKind::CallNative { args: typed, .. } => {
                    let receiver = typed.first().map(|a| a.ty);
                    match name.as_str() {
                        "valueOf" | "decode" => true,
                        "requireNonNull" | "requireNonNullElse" | "requireNonNullElseGet" => true,
                        "reduce" => args.len() > 1 && !typed.first().is_some_and(is_primitive_stream),
                        _ => receiver.is_some_and(holds_elements) && returns_element(name),
                    }
                }
                _ => self.is_boxed_value(expr),
            },
            _ => self.is_boxed_value(expr),
        }
    }

    /// `optional.get()` や `Collections.max(list)` のように、`Integer` などを返す標準ライブラリの呼び出しか。
    /// `int` を返す `list.size()` などと区別して、オーバーロードを選ぶときに使う
    pub(super) fn is_wrapper_result(&self, expr: &TypedExpr, source: &Expr) -> bool {
        if !is_value_type(expr.ty) {
            return false;
        }
        // どちらかが `int` なら、全体も `int` になる
        if let (
            TypedExprKind::Ternary { then_expr, else_expr, .. },
            ExprKind::Ternary { then_expr: then_source, else_expr: else_source, .. },
        ) = (&expr.kind, &source.kind)
        {
            return self.is_wrapper_result(then_expr, then_source) && self.is_wrapper_result(else_expr, else_source);
        }
        // `Integer` の変数の `q++`
        if let TypedExprKind::Update { slot, .. } = expr.kind {
            return self.is_boxed_var_expr(&TypedExpr { kind: TypedExprKind::LocalGet(slot), ty: expr.ty, line: expr.line });
        }
        let ExprKind::MethodCall { name, args, .. } = &source.kind else { return false };
        let typed = match &expr.kind {
            // `counting()` は、数えた結果を `long` に変換する式になる
            TypedExprKind::ConvertNum { .. } => return name == "collect",
            TypedExprKind::CallClosure { .. } => return matches!(name.as_str(), "get" | "call" | "apply"),
            TypedExprKind::CallBuiltin { args, .. } | TypedExprKind::CallNative { args, .. } => args,
            _ => return false,
        };
        let holds = |ty: Type| match ty {
            Type::List(e) | Type::Collection(e) | Type::Set(e) | Type::Optional(e) => e.to_type() == expr.ty,
            // `map.remove(k, v)` は `boolean` を返す
            _ => holds_elements(ty) && (expr.ty != Type::Boolean || name == "getOrDefault"),
        };
        match name.as_str() {
            "requireNonNull" | "requireNonNullElse" | "collect" => true,
            "reduce" => args.len() > 1 && !typed.first().is_some_and(is_primitive_stream),
            // `set.remove(x)` は `boolean` を返す
            "remove" if typed.first().is_some_and(|a| matches!(a.ty, Type::Set(_))) => false,
            _ => returns_element(name) && typed.first().is_some_and(|a| holds(a.ty)),
        }
    }

    /// `Integer`・`Short`・`Byte` のどれか。`List<Short>` の要素なども `Type::Int` になるので、
    /// `Integer` と言い切れるのは変数と `Integer.valueOf` だけ
    fn wrapper_kind(&self, value: &TypedExpr, source: &Expr) -> Option<&'static str> {
        let is_integer = match &source.kind {
            ExprKind::Ident(name) => self.lookup_var(name).is_some_and(|v| v.int_width == 32),
            _ => matches!(&value.kind, TypedExprKind::CallNative { name, .. } if name == "Integer::valueOf"),
        };
        self.narrow_wrapper(value, source).or(is_integer.then_some("Integer"))
    }

    /// `Comparable<Integer>` と `Long`、`Number` と `String` のように、同じオブジェクトになることがない型を比べていないか
    pub(super) fn check_open_types(&mut self, left: (&TypedExpr, &Expr), right: (&TypedExpr, &Expr), span: Span) -> bool {
        let (open, (value, source)) = if left.0.ty == Type::Object { (left, right) } else { (right, left) };
        // `Number` になることがない型
        let is_other = matches!(value.ty, Type::String | Type::Char | Type::Boolean);
        if open.0.ty != Type::Object || !(value.ty == Type::String || self.is_wrapper_value(value, source)) {
            return true;
        }
        let Some(written) = self.written_type(open.1).filter(|t| self.is_open_type(t)) else { return true };
        let (base, args) = match &written.base {
            TypeAnn::Parameterized(base, args) => (&**base, args),
            base => (base, &written.type_args),
        };
        let shown = match (base, &args[..]) {
            (TypeAnn::Named(n), _) if n == "Number" && is_other => "Number".to_string(),
            (TypeAnn::Named(n), [arg]) if n == "Comparable" => {
                let compared = match arg {
                    TypeAnn::String => "String",
                    TypeAnn::BoxedInt => "Integer",
                    TypeAnn::BoxedLong => "Long",
                    TypeAnn::BoxedShort => "Short",
                    TypeAnn::BoxedByte => "Byte",
                    TypeAnn::BoxedDouble => "Double",
                    TypeAnn::BoxedFloat => "Float",
                    TypeAnn::BoxedChar => "Character",
                    TypeAnn::BoxedBoolean => "Boolean",
                    _ => return true,
                };
                let is_same = match (value.ty, self.wrapper_kind(value, source)) {
                    (Type::Int, None) => matches!(compared, "Integer" | "Short" | "Byte"),
                    (Type::Int, Some(kind)) => kind == compared,
                    (ty, _) => ElemType::from_type(ty).is_some_and(|e| e.boxed_display_name() == compared),
                };
                if is_same {
                    return true;
                }
                format!("Comparable<{compared}>")
            }
            _ => return true,
        };
        let kind = self.wrapper_kind(value, source).map(str::to_string);
        let given = kind.or_else(|| Some(ElemType::from_type(value.ty)?.boxed_display_name())).unwrap_or_default();
        self.error(format!("{shown} 型と {given} 型は比較できません"), span);
        false
    }

    /// `Long` と `Integer` のように、違うラッパー型の値を `==` で比べていないか。
    /// 片方が `int` などの基本型なら、もう片方も基本型にして比べるので、誤りではない
    pub(super) fn check_wrapper_kinds(&mut self, left: (&TypedExpr, &Expr), right: (&TypedExpr, &Expr), span: Span) {
        if !self.is_wrapper_value(left.0, left.1) || !self.is_wrapper_value(right.0, right.1) {
            return;
        }
        let (a, b) = (self.wrapper_kind(left.0, left.1), self.wrapper_kind(right.0, right.1));
        let is_same = match (a, b) {
            _ if left.0.ty != right.0.ty => false,
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        if !is_same {
            let shown = |kind: Option<&str>, ty: Type| match kind {
                Some(name) => name.to_string(),
                None => ElemType::from_type(ty).map_or_else(String::new, |e| e.boxed_display_name()),
            };
            let (a, b) = (shown(a, left.0.ty), shown(b, right.0.ty));
            self.error(format!("{a} 型と {b} 型は == や != で比較できません（値を比べるには、longValue() などで基本型にしてください）"), span);
        }
    }

    /// `Object o` や `Number n` と、`Integer` などのラッパー型の値の `==`。当てはまらなければ `None`。
    /// 同じオブジェクトかもしれないので、値で比べる。`o == 1` のように基本型と比べるのは、JDK でもエラーになる
    pub(super) fn object_comparison(
        &self,
        op: BinaryOp,
        left: (&TypedExpr, &Expr),
        right: (&TypedExpr, &Expr),
        line: u32,
    ) -> Option<TypedExpr> {
        let (object, (value, source)) = if left.0.ty == Type::Object { (left, right) } else { (right, left) };
        if object.0.ty != Type::Object || !self.is_wrapper_value(value, source) {
            return None;
        }
        let is_number = || self.written_type(object.1).is_some_and(|t| checks::is_number_type(&t));
        if matches!(value.ty, Type::Char | Type::Boolean) && is_number() {
            return None;
        }
        let args = vec![left.0.clone(), right.0.clone()];
        let call = TypedExprKind::CallNative { name: "Objects::equals".to_string(), args };
        let call = TypedExpr { kind: call, ty: Type::Boolean, line };
        Some(match op {
            BinaryOp::Ne => TypedExpr { kind: TypedExprKind::Unary { op: UnaryOp::Not, operand: Box::new(call) }, ty: Type::Boolean, line },
            _ => call,
        })
    }

    /// `int` として使う値。`null` なら `NullPointerException` にする
    pub(super) fn unbox(&self, expr: TypedExpr) -> TypedExpr {
        if !self.is_boxed_value(&expr) {
            return expr;
        }
        TypedExpr { ty: expr.ty, line: expr.line, kind: TypedExprKind::UnboxCheck(Box::new(expr)) }
    }

    /// 基本型の変数・引数・添字などに入れる値
    pub(super) fn coerce_to_primitive(&mut self, expr: TypedExpr, target: Type, span: Span, context: &str) -> TypedExpr {
        let expr = if is_value_type(target) { self.unbox(expr) } else { expr };
        self.coerce_for_assignment(expr, target, span, context)
    }

    /// 宣言が `int` か `Integer` か分かっている場所に入れる値
    pub(super) fn coerce_declared(
        &mut self,
        expr: TypedExpr,
        target: Type,
        is_boxed: bool,
        span: Span,
        context: &str,
    ) -> TypedExpr {
        if is_boxed && expr.ty == Type::Null {
            TypedExpr { ty: target, ..expr }
        } else if is_boxed {
            self.coerce_for_assignment(expr, target, span, context)
        } else {
            self.coerce_to_primitive(expr, target, span, context)
        }
    }

    /// 配列の式が、`int[]` と `Integer[]` のどちらで宣言されたものか。分からなければ `None`
    pub(super) fn array_kind(&self, expr: &TypedExpr) -> Option<ArrayKind> {
        match &expr.kind {
            TypedExprKind::LocalGet(slot) => {
                let mut vars = self.scopes.iter().rev().flat_map(|s| s.values());
                vars.find(|v| v.slot == *slot)?.array_kind
            }
            TypedExprKind::GlobalGet(slot) => self.global_arrays.get(slot).copied(),
            TypedExprKind::GetField { target, field_idx } => {
                let Type::Class(cid) = target.ty else { return None };
                let field = self.classes[cid as usize].fields.iter().find(|f| f.idx == *field_idx)?;
                self.field_arrays.get(&(field.owner, field.name.clone())).copied()
            }
            TypedExprKind::ArrayGet { target, .. } => self.array_kind(target),
            TypedExprKind::CallUser { func_id, .. } => self.func_arrays.get(func_id).copied(),
            TypedExprKind::CallVirtual { receiver, method_name, .. } => {
                let Type::Class(cid) = receiver.ty else { return None };
                let mut methods = self.classes[cid as usize].methods.values().flatten();
                let func_id = methods.find(|m| &m.key == method_name)?.func_id;
                self.func_arrays.get(&func_id).copied()
            }
            TypedExprKind::CallNative { name, args } if name == "Array::clone" => self.array_kind(args.first()?),
            TypedExprKind::TagArray { array_type, .. } => match array_type.base {
                ArrayBase::Primitive(_) => Some(ArrayKind::Primitive),
                ArrayBase::Boxed(_) => Some(ArrayKind::Boxed),
                _ => None,
            },
            _ => None,
        }
    }

    /// `Object...` に渡した `int[]` か。要素を並べるのではなく、配列を1つの値として渡す
    pub(super) fn is_single_element(&self, arg: &TypedExpr, params: Type) -> bool {
        matches!(params, Type::Array(ElemType::Object, 1)) && self.is_primitive_array(arg)
    }

    /// `String.format("%s %s", array)` のように、書式の引数を1つの配列で渡しているか
    pub(super) fn passes_array(&self, args: &[TypedExpr]) -> bool {
        matches!(args, [_, array] if matches!(array.ty, Type::Array(..)) && !self.is_primitive_array(array))
    }

    /// `int[]` など、基本型の1次元の配列か
    pub(super) fn is_primitive_array(&self, array: &TypedExpr) -> bool {
        matches!(array.ty, Type::Array(elem, 1) if is_value_type(elem.to_type()))
            && self.array_kind(array) != Some(ArrayKind::Boxed)
    }

    /// 実行時に覚えさせる配列の型。`int[]` か `Integer[]` かが分からなければ `None`
    pub(super) fn array_type(&self, ty: Type, kind: Option<ArrayKind>, width: u8) -> Option<ArrayType> {
        let Type::Array(elem, mut dims) = ty else { return None };
        let mut elem = elem.to_type();
        while let Type::Array(e, d) = elem {
            dims += d;
            elem = e.to_type();
        }
        let letter = match (elem, width) {
            (Type::Int, 8) => b'B',
            (Type::Int, 16) => b'S',
            (Type::Int, 32) => b'I',
            (Type::Int, _) => 0,
            (Type::Long, _) => b'J',
            (Type::Float, _) => b'F',
            (Type::Double, _) => b'D',
            (Type::Char, _) => b'C',
            (Type::Boolean, _) => b'Z',
            _ => {
                let base = match elem {
                    Type::Any | Type::Error => return None,
                    Type::String => ArrayBase::String,
                    Type::Object => ArrayBase::Object,
                    Type::Class(cid) => ArrayBase::Class(self.origin(cid)),
                    Type::Exception(i) => ArrayBase::Exception(i),
                    Type::Builtin(bc) => ArrayBase::Builtin(bc),
                    _ => ArrayBase::Other,
                };
                return Some(ArrayType { base, dims });
            }
        };
        let base = match kind? {
            _ if letter == 0 => return None,
            ArrayKind::Primitive => ArrayBase::Primitive(letter),
            ArrayKind::Boxed => ArrayBase::Boxed(letter),
        };
        Some(ArrayType { base, dims })
    }

    /// 書かれた配列の型。`Number[]` などは `Object[]` と区別しないので、`ArrayBase::Other` にする
    pub(super) fn written_array_type(&self, written: &TypeAnn, ty: Type) -> Option<ArrayType> {
        let mut base = written;
        while let TypeAnn::Array(inner, _) | TypeAnn::Parameterized(inner, _) = base {
            base = inner;
        }
        let scalar = TypeRef { dims: 1, ..TypeRef::scalar(base.clone()) };
        let mut found = self.array_type(ty, ArrayKind::of(&scalar), int_width(&scalar))?;
        if found.base == ArrayBase::Object && *base != TypeAnn::Object {
            found.base = ArrayBase::Other;
        }
        Some(found)
    }

    pub(super) fn tag_array(array: TypedExpr, array_type: Option<ArrayType>) -> TypedExpr {
        let (ty, line) = (array.ty, array.line);
        match array_type {
            Some(array_type) => TypedExpr { kind: TypedExprKind::TagArray { array: Box::new(array), array_type }, ty, line },
            None => array,
        }
    }

    /// `var a = new int[3];` のように、`var` で宣言した変数の配列の種類
    pub(super) fn inferred_array_kind(&self, init: &Expr, value: &TypedExpr) -> Option<ArrayKind> {
        match &init.kind {
            ExprKind::NewArray { elem_ty, .. } => ArrayKind::of(&TypeRef { dims: 1, ..TypeRef::scalar(elem_ty.clone()) }),
            ExprKind::ArrayLiteral { elem_ty: Some(ty), .. } => ArrayKind::of(ty),
            _ => self.array_kind(value),
        }
    }

    /// 宣言した型に合わせて、ラムダ式の結果を検査する
    pub(super) fn check_declared_lambda(&mut self, declared: &TypeRef, value: &TypedExpr) {
        if matches!(&declared.base, TypeAnn::Named(name) if returns_primitive(name)) {
            self.unbox_lambda_result(value);
        }
    }

    /// `mapToInt(x -> x)` のように、結果を基本型として使うメソッドに渡したラムダ式を検査する
    pub(super) fn check_lambda_args(&mut self, method: &str, call: &TypedExpr) {
        let (method, args) = match &call.kind {
            // `collect(Collectors.summingInt(...))` は、1つの呼び出しにまとめられている
            TypedExprKind::CallNative { name, args } => (name.strip_prefix("Collectors::").unwrap_or(method), args),
            TypedExprKind::CallBuiltin { args, .. } => (method, args),
            _ => return,
        };
        let is_number = method == "averaging" || uses_primitive_result(method);
        if is_number || (method == "map" && args.first().is_some_and(is_primitive_stream)) {
            for arg in args {
                self.unbox_lambda_result(arg);
            }
        }
    }

    /// `Predicate` や、`int` を返す自作のインターフェースとして使うラムダ式か
    pub(super) fn is_primitive_lambda(&self, target: Type) -> bool {
        match target {
            Type::Predicate(_) | Type::Comparator(_) => true,
            Type::Class(cid) => {
                let mut methods = self.classes[cid as usize].methods.values().flatten();
                methods.find(|m| m.is_abstract).is_some_and(|m| !m.returns_boxed)
            }
            _ => false,
        }
    }

    /// 自作のインターフェースで、`index` 番目の引数が `int` などの基本型か
    pub(super) fn takes_primitive_param(&self, target: Type, index: usize) -> bool {
        let Type::Class(cid) = target else { return false };
        let mut methods = self.classes[cid as usize].methods.values().flatten();
        methods.find(|m| m.is_abstract).is_some_and(|m| self.primitive_params.contains(&(m.func_id, index)))
    }

    /// ラムダ式が返す値を基本型として扱い、`null` なら `NullPointerException` にする
    pub(super) fn unbox_lambda_result(&mut self, lambda: &TypedExpr) {
        let TypedExprKind::MakeClosure { func_id, .. } = lambda.kind else { return };
        let name = format!("<lambda#{func_id}>");
        let mut nulls = Vec::new();
        if let Some(function) = self.lambda_functions.iter_mut().rev().find(|f| f.name == name) {
            function.body.iter_mut().for_each(|s| unbox_returns(s, &mut nulls));
        }
        for line in nulls {
            self.error("基本型を返すラムダ式で、null を返すことはできません", Span::new(0, 0, line, 1));
        }
    }

    /// 自作のメソッドやコンストラクタの、`index` 番目の引数。
    /// `null` を `int` の引数に渡せないことは、オーバーロードを選ぶときに調べている
    pub(super) fn coerce_argument(
        &mut self,
        arg: TypedExpr,
        param: Type,
        (func_id, index): (u16, usize),
        span: Span,
        context: &str,
    ) -> TypedExpr {
        if arg.ty == Type::Null {
            return arg;
        }
        self.check_arg_shade(&arg, func_id, index, span, context);
        let is_boxed = !self.primitive_params.contains(&(func_id, index));
        // `int...` は両方に入っているので、要素が基本型かどうかも見る
        if is_boxed && self.reference_params.contains(&(func_id, index)) && self.rejects_primitive(&arg, param, span, context) {
            return arg;
        }
        self.coerce_declared(arg, param, is_boxed, span, context)
    }

    /// `List<Integer>` に `char` を入れるなど、ラッパー型の中身と違う基本型の値ならエラーにする
    pub(super) fn rejects_primitive(&mut self, value: &TypedExpr, target: Type, span: Span, context: &str) -> bool {
        if !self.is_other_primitive(value, target) {
            return false;
        }
        let given = self.format_type(value.ty);
        let wrapper = ElemType::from_type(target).map_or_else(String::new, |e| e.boxed_display_name());
        self.error(
            format!("{context} には {wrapper} 型が必要ですが、{given} 型が渡されました（{given} から {wrapper} へは自動で変換されません）"),
            span,
        );
        true
    }

    /// 比較や論理演算で、`int` や `boolean` として扱われる値の検査。
    /// 足し算などの計算は、VM が調べている
    pub(super) fn unbox_operands(&self, op: BinaryOp, left: TypedExpr, right: TypedExpr) -> (TypedExpr, TypedExpr) {
        match op {
            BinaryOp::Eq | BinaryOp::Ne => {
                let is_plain = |e: &TypedExpr| is_value_type(e.ty) && !self.may_be_null_boxed(e);
                match (is_plain(&left), is_plain(&right)) {
                    (true, false) => (left, self.unbox(right)),
                    (false, true) => (self.unbox(left), right),
                    _ => (left, right),
                }
            }
            BinaryOp::Add if !is_value_type(left.ty) || !is_value_type(right.ty) => (left, right),
            _ => (self.unbox(left), self.unbox(right)),
        }
    }
}

/// 文の中の `return` の値に、`null` の検査を付ける。`return null` の行は `nulls` に加える
fn unbox_returns(stmt: &mut TypedStmt, nulls: &mut Vec<u32>) {
    match &mut stmt.kind {
        TypedStmtKind::Return(Some(value)) => {
            let is_safe = matches!(
                value.kind,
                TypedExprKind::UnboxCheck(_)
                    | TypedExprKind::IntLit(_)
                    | TypedExprKind::BoolLit(_)
                    | TypedExprKind::Binary { .. }
                    | TypedExprKind::Unary { .. }
                    | TypedExprKind::InstanceOf { .. }
            );
            if !is_safe {
                let line = value.line;
                if value.ty == Type::Null {
                    nulls.push(line);
                }
                let inner = std::mem::replace(value, error_typed_expr(line));
                *value = TypedExpr { ty: inner.ty, line, kind: TypedExprKind::UnboxCheck(Box::new(inner)) };
            }
        }
        TypedStmtKind::Block(body) => body.iter_mut().for_each(|s| unbox_returns(s, nulls)),
        TypedStmtKind::If { then_branch, else_branch, .. } => {
            unbox_returns(then_branch, nulls);
            else_branch.iter_mut().for_each(|b| unbox_returns(b, nulls));
        }
        TypedStmtKind::While { body, .. }
        | TypedStmtKind::DoWhile { body, .. }
        | TypedStmtKind::For { body, .. }
        | TypedStmtKind::ForEach { body, .. }
        | TypedStmtKind::Labeled { stmt: body, .. } => unbox_returns(body, nulls),
        TypedStmtKind::Switch { arms, .. } => {
            arms.iter_mut().flat_map(|arm| &mut arm.body).for_each(|s| unbox_returns(s, nulls));
        }
        TypedStmtKind::TryCatch { try_body, catches, finally_body } => {
            try_body.iter_mut().for_each(|s| unbox_returns(s, nulls));
            catches.iter_mut().flat_map(|c| &mut c.body).for_each(|s| unbox_returns(s, nulls));
            finally_body.iter_mut().flatten().for_each(|s| unbox_returns(s, nulls));
        }
        _ => {}
    }
}
