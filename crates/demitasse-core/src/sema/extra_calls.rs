//! `d.ulp()` のように、Java で書いて補ったインスタンスメソッドの呼び出し（`extras.rs`）

use super::*;

impl Analyzer {
    /// `receiver.name(args)` を、`__Extra型.name(receiver, args)` にする。補っていないメソッドなら `None`
    pub(super) fn analyze_extra_call(&mut self, receiver: &TypedExpr, target: &Expr, name: &str, args: &[Expr], span: Span) -> Option<TypedExpr> {
        let class = match receiver.ty {
            Type::Builtin(class) => class.display_name(),
            Type::StringBuilder => "StringBuilder",
            _ => return None,
        };
        let cid = *self.class_name_to_id.get(&format!("{}{class}", crate::extras::PREFIX))?;
        let mut candidates = self.find_static_methods(cid, name)?;
        candidates.retain(|m| m.params.len() == args.len() + 1 && m.params[0] == receiver.ty);
        if candidates.is_empty() {
            return None;
        }
        let label = TypedExpr { ty: Type::String, line: span.line, kind: TypedExprKind::StringLit(format!("{class}.{name}")) };
        let kind = TypedExprKind::CallNative { name: "Extra::receiver".to_string(), args: vec![receiver.clone(), label] };
        let checked = TypedExpr { ty: receiver.ty, line: span.line, kind };
        let mut typed = vec![checked];
        typed.extend(self.analyze_call_args(args, &candidates, 1));
        let types: Vec<Type> = typed.iter().map(|a| a.ty).collect();
        let Some(found) = self.resolve_class_method_overload(&candidates, &types, &self.arg_kinds(&typed, args)) else {
            self.error(format!("引数に一致するメソッド '{class}.{name}' が見つかりません"), span);
            return Some(error_typed_expr(span.line));
        };
        let context = format!("{class}.{name} の引数");
        let raw: Vec<&Expr> = std::iter::once(target).chain(args).collect();
        let args = self.coerce_call_args(found.func_id, typed, &raw, &found.params, found.is_varargs, &context, span.line);
        Some(TypedExpr { kind: TypedExprKind::CallUser { func_id: found.func_id, args }, ty: found.return_type, line: span.line })
    }
}
