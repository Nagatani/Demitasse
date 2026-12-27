//! `println(x.collect(…))` のように、引数の型が決まらず、どのメソッドを呼ぶのか決められない呼び出し

use super::*;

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
