//! 宣言に書かれた型と、宣言の順番から分かる誤りの検査。
//!
//! `Type` では、型パラメータ `T` の値を `Any` として扱うので、推論できなかった式と区別できない。
//! `T` の変数で呼べないメソッドを見つけるには、宣言に書かれた型を使う。

use super::closures::{Bindings, GenericSig};
use super::*;

/// 型パラメータの上限の種類を、`active_type_params` に入れておくときの名前
pub(super) fn bound_key(name: &str) -> String {
    format!("{name} extends")
}

/// 上限の種類の代わりに使う型。上限があっても、使えるメソッドが分からなければ `None`
pub(super) fn bound_kind(bound: Option<&str>) -> Option<Type> {
    match bound {
        None | Some("Object") => Some(Type::Object),
        Some("Comparable") => Some(Type::Int),
        Some("Number") => Some(Type::Double),
        _ => None,
    }
}

/// 読んでいるフィールドの初期化子よりも後ろにある、同じクラスのフィールド
#[derive(Default)]
pub(super) struct LaterFields {
    class: Option<u16>,
    names: Vec<String>,
}

impl LaterFields {
    /// `fields` の `from` 番目以降にあるフィールド。その前に書いた初期化子や初期化ブロックからは、名前だけでは読めない
    pub(super) fn from(class: u16, fields: &[FieldDecl], from: usize, is_static: bool) -> Self {
        let rest = fields.iter().skip(from).filter(|f| f.is_static == is_static && !f.is_hidden());
        Self { class: Some(class), names: rest.map(|f| f.name.clone()).collect() }
    }

    /// トップレベルのフィールド `current` の初期化子から、名前だけでは読めないフィールド。自分自身も含む
    pub(super) fn of_global(fields: &[FieldDecl], current: &str, is_static: bool) -> Self {
        let rest = fields.iter().skip_while(|f| f.name != current).filter(|f| f.is_static == is_static);
        Self { class: None, names: rest.map(|f| f.name.clone()).collect() }
    }
}

pub(super) fn substitute(ty: &TypeAnn, params: &[(String, Option<String>)], args: &[TypeAnn]) -> TypeAnn {
    match ty {
        TypeAnn::Named(n) => match params.iter().position(|(p, _)| p == n) {
            Some(i) => args.get(i).cloned().unwrap_or_else(|| ty.clone()),
            None => ty.clone(),
        },
        TypeAnn::Parameterized(base, inner) => {
            TypeAnn::Parameterized(base.clone(), inner.iter().map(|a| substitute(a, params, args)).collect())
        }
        _ => ty.clone(),
    }
}

impl Analyzer {
    /// 変数やフィールドの、宣言に書かれた型
    pub(super) fn written_type(&self, expr: &Expr) -> Option<TypeRef> {
        match &expr.kind {
            ExprKind::Ident(name) => match self.lookup_var(name) {
                Some(_) => {
                    let frames = self.capture_stack.iter().rev().map(|f| &f.scopes);
                    let mut scopes = std::iter::once(&self.scopes).chain(frames).flat_map(|s| s.iter().rev());
                    let index = scopes.find_map(|s| s.get(name))?.written?;
                    self.written_types.get(index as usize).cloned()
                }
                None => self.written_field(self.current_class?, name),
            },
            ExprKind::FieldAccess { target, name } if matches!(target.kind, ExprKind::This) => {
                self.written_field(self.current_class?, name)
            }
            ExprKind::FieldAccess { target, name } => {
                let owner = self.written_type(target).filter(|t| t.dims == 0)?;
                let (base, args) = match &owner.base {
                    TypeAnn::Parameterized(base, args) => (&**base, args),
                    base => (base, &owner.type_args),
                };
                let TypeAnn::Named(class) = base else { return None };
                if self.lookup_type_param(class).is_some() {
                    return None;
                }
                let cid = *self.class_name_to_id.get(class)?;
                let field = self.written_field(cid, name)?;
                let Some(decl) = self.generic_decls.get(&cid) else { return Some(field) };
                let params = decl.type_params();
                if args.len() != params.len() {
                    return None;
                }
                let type_args = field.type_args.iter().map(|a| substitute(a, params, args)).collect();
                Some(TypeRef { base: substitute(&field.base, params, args), type_args, dims: field.dims })
            }
            ExprKind::Index { target, .. } => {
                let array = self.written_type(target)?;
                Some(TypeRef { dims: array.dims.checked_sub(1)?, ..array })
            }
            _ => None,
        }
    }

    fn written_field(&self, cid: u16, name: &str) -> Option<TypeRef> {
        let cid = self.origin(cid);
        let decl = self.generic_decls.get(&cid).or_else(|| self.inner_decls.get(&cid))?;
        decl.field_type(name).cloned()
    }

    /// `T a` の `a.length()` のように、型パラメータの上限にないメソッドを呼んでいないか
    pub(super) fn check_type_var_call(&mut self, target: &Expr, method: &str, span: Span) -> bool {
        let Some(written) = self.written_type(target).filter(|t| t.dims == 0) else { return true };
        let TypeAnn::Named(name) = &written.base else { return true };
        let frame = self.active_type_params.iter().rev().find(|f| f.contains_key(name));
        let Some(&bound) = frame.and_then(|f| f.get(&bound_key(name))) else { return true };
        let is_known = match method {
            "toString" | "equals" | "hashCode" | "getClass" | "notify" | "notifyAll" | "wait" => true,
            "compareTo" => bound == Type::Int,
            "intValue" | "longValue" | "floatValue" | "doubleValue" | "byteValue" | "shortValue" => bound == Type::Double,
            _ => false,
        };
        if !is_known {
            let hint = match method {
                "compareTo" => format!("（使うには、<{name} extends Comparable<{name}>> と宣言してください）"),
                _ => "（どの型になるか分からないので、上限の型にあるメソッドだけを使えます）".to_string(),
            };
            self.error(format!("型パラメータ {name} の値にメソッド '.{method}' は存在しません{hint}"), span);
        }
        is_known
    }

    /// `int a = b + 1; int b = 2;` のように、後ろで宣言したフィールドを読んでいないか。`this.b` は読める
    pub(super) fn check_later_field(&mut self, name: &str, span: Span) {
        let later = &self.later_fields;
        if later.class != self.current_class
            || !later.names.iter().any(|n| n == name)
            || self.capture_stack.iter().any(|f| f.is_class)
        {
            return;
        }
        self.error(format!("フィールド '{name}' は、宣言より前では使えません（初期化の順番は、書いた順です）"), span);
    }

    /// 自作のジェネリックメソッドに渡した値が、型パラメータの上限に合うか
    pub(super) fn check_method_bounds(&mut self, g: &GenericSig, bindings: &Bindings, args: &[Type], span: Span) {
        for (name, bound) in g.type_params() {
            let bound = bound.as_deref().and_then(|b| g.outermost_bound(b));
            let (Some(bound), Some(&found)) = (bound, bindings.get(name)) else { continue };
            // 可変長引数には、2つ以上の値を渡せる
            let rest = g.params().last().filter(|p| p.dims > 0);
            let places: Vec<(&TypeRef, Type)> = g.params().iter().chain(std::iter::repeat_n(rest, args.len()).flatten()).zip(args.iter().copied()).collect();
            let is_direct = |p: &TypeRef| p.type_args.is_empty() && p.base == TypeAnn::Named(name.clone());
            // `max("a", 1)` のように、`T` に当てはまる値の型が2つ以上ある
            let direct: Vec<Type> = places.iter().filter(|(p, t)| is_direct(p) && (p.dims == 0 || !t.is_array())).map(|p| p.1).collect();
            let is_value = |&t: &Type| match t {
                Type::Char | Type::Boolean | Type::String | Type::StringBuilder => true,
                Type::Class(cid) => self.classes[cid as usize].is_enum,
                _ => t.is_numeric() || self.fits_number(t),
            };
            let is_mixed = bound == "Comparable"
                && !self.has_raw_comparable
                && direct.iter().all(is_value)
                && direct.iter().any(|&t| direct.first() != Some(&t));
            // 1つ目の値だけでなく、どの引数から決めた型も、上限に合わなければならない
            let mut from_args = places.iter().filter_map(|&(p, t)| {
                let mut own = Bindings::new();
                self.infer_from_ref(g, p, t, &mut own);
                own.get(name).copied()
            });
            let fits = |t: Type| t == Type::Any || self.fits_bound(t, bound, false);
            let misfit = Some(found).filter(|&t| !fits(t)).or_else(|| from_args.find(|&t| !fits(t)));
            let shown = |t: Type| ElemType::from_type(t).map_or_else(|| self.format_type(t), |e| e.boxed_display_name());
            let message = if is_mixed {
                let mut types: Vec<String> = direct.into_iter().map(shown).collect();
                types.dedup();
                format!("型パラメータ {name}（extends Comparable<{name}>）に、違う型の値（{}）は一緒に渡せません", types.join("・"))
            } else if let Some(ty) = misfit {
                format!("{} 型は、型パラメータ {name} の上限（extends {bound}）に合いません", shown(ty))
            } else {
                continue;
            };
            self.error(message, span);
        }
    }

    /// `implements Comparable<A>` なのに `compareTo(Object)` と書いていないか
    pub(super) fn check_erased_override(&mut self, cls: &ClassDecl) {
        for (interface, method, count) in [("Comparable", "compareTo", 1), ("Comparator", "compare", 2)] {
            let Some((_, args)) = cls.super_args.iter().find(|(n, _)| n == interface) else { continue };
            let [arg] = &args[..] else { continue };
            let is_object = |t: &TypeAnn| *t == TypeAnn::Object || *t == TypeAnn::Named("Object".to_string());
            if is_object(arg) || self.class_name_to_id.contains_key(interface) {
                continue;
            }
            let takes_objects = |m: &&MethodDecl| {
                m.name == method && m.params.len() == count && m.params.iter().all(|p| p.ty.dims == 0 && is_object(&p.ty.base))
            };
            if let Some(m) = cls.methods.iter().find(takes_objects) {
                let message = format!("{interface} に型引数を書いているので、{method} の引数を Object 型にはできません（型引数と同じ型にしてください）");
                self.error(message, m.span);
            }
        }
    }
}
