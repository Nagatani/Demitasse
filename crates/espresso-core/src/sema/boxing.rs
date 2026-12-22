//! `Integer` の値を `int` として使う場所（アンボクシング）。
//! `null` かもしれない値には、`NullPointerException` を起こす検査を付ける。

use super::*;

/// `literal_width` に入れる、`Integer[]` のような配列を表す値
pub(super) const BOXED_ARRAY: u8 = u8::MAX;

pub(super) fn is_value_type(ty: Type) -> bool {
    ty.is_numeric() || ty == Type::Boolean
}

impl Analyzer {
    /// `Integer` など、`null` かもしれない値か。普通の `int` の計算を遅くしないように、分かるものだけを答える
    pub(super) fn is_boxed_value(&self, expr: &TypedExpr) -> bool {
        if !is_value_type(expr.ty) {
            return false;
        }
        match &expr.kind {
            TypedExprKind::NullLit | TypedExprKind::CheckCast { .. } => true,
            TypedExprKind::GlobalGet(slot) => self.boxed_globals.contains(slot),
            TypedExprKind::ArrayGet { target, .. } => self.is_boxed_var_expr(target),
            TypedExprKind::CallClosure { .. } => true,
            TypedExprKind::Ternary { then_expr, else_expr, .. } => {
                [then_expr, else_expr].iter().any(|e| e.ty == Type::Null || self.is_boxed_value(e))
            }
            TypedExprKind::CallBuiltin { builtin: BuiltinId::OptOrElse | BuiltinId::OptOrElseGet, .. } => true,
            _ => self.is_nullable_boxed(expr) || Self::is_boxed_int_element(expr),
        }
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
        if is_boxed {
            self.coerce_for_assignment(expr, target, span, context)
        } else {
            self.coerce_to_primitive(expr, target, span, context)
        }
    }

    /// `int[]` と宣言した変数か（`Integer[]` かもしれないものは含めない）
    pub(super) fn is_primitive_array_var(&self, expr: &TypedExpr) -> bool {
        let TypedExprKind::LocalGet(slot) = expr.kind else { return false };
        let mut vars = self.scopes.iter().rev().flat_map(|s| s.values());
        vars.find(|v| v.slot == slot).is_some_and(|v| v.is_primitive_array)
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
        let is_boxed = !self.primitive_params.contains(&(func_id, index));
        self.coerce_declared(arg, param, is_boxed, span, context)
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
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => (left, right),
            _ => (self.unbox(left), self.unbox(right)),
        }
    }
}
