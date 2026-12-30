//! 制御の流れ・switch の網羅性・定数式・名前の解決

use super::assign::Conditions;
use super::*;
use std::collections::HashSet;

/// 文の並びが正常に終わりうるか（JLS 14.22 の "can complete normally"）
pub(super) fn stmts_complete(stmts: &[TypedStmt]) -> bool {
    stmts.iter().all(stmt_completes)
}

pub(super) fn stmt_completes(stmt: &TypedStmt) -> bool {
    match &stmt.kind {
        TypedStmtKind::Return(_)
        | TypedStmtKind::Throw(_)
        | TypedStmtKind::Break(_)
        | TypedStmtKind::Continue(_)
        | TypedStmtKind::Yield(_) => false,
        TypedStmtKind::Block(stmts) => stmts_complete(stmts),
        TypedStmtKind::Labeled { label, stmt } => stmt_completes(stmt) || breaks_out(stmt, Some(label), false),
        TypedStmtKind::If { then_branch, else_branch: Some(else_branch), .. } => {
            stmt_completes(then_branch) || stmt_completes(else_branch)
        }
        TypedStmtKind::While { cond, body } => !is_true(cond) || breaks_out(body, None, false),
        TypedStmtKind::DoWhile { body, cond } => {
            breaks_out(body, None, false) || (!is_true(cond) && (stmt_completes(body) || has_continue(body)))
        }
        TypedStmtKind::For { cond, body, .. } => {
            cond.as_ref().is_some_and(|c| !is_true(c)) || breaks_out(body, None, false)
        }
        TypedStmtKind::Switch { arms, exhaustive, .. } => {
            let ends_open = if arms.iter().any(|a| a.is_arrow) {
                arms.iter().any(|a| stmts_complete(&a.body))
            } else {
                // 前の case から流れ落ちるので、正常に終わりうるのは最後のまとまりだけ
                arms.last().is_none_or(|a| stmts_complete(&a.body))
            };
            !exhaustive || ends_open || arms.iter().flat_map(|a| &a.body).any(|s| breaks_out(s, None, false))
        }
        TypedStmtKind::TryCatch { try_body, catches, finally_body } => {
            finally_body.as_ref().is_none_or(|f| stmts_complete(f))
                && (stmts_complete(try_body) || catches.iter().any(|c| stmts_complete(&c.body)))
        }
        _ => true,
    }
}

fn is_true(cond: &TypedExpr) -> bool {
    matches!(cond.kind, TypedExprKind::BoolLit(true))
}

/// `label`（なければ直近のループ・switch）を抜ける break を含むか。
/// `nested` は、内側のループ・switch の中を見ているとき true
fn breaks_out(stmt: &TypedStmt, label: Option<&String>, nested: bool) -> bool {
    any_jump(stmt, nested, &|s, nested| match &s.kind {
        TypedStmtKind::Break(None) => label.is_none() && !nested,
        TypedStmtKind::Break(l) => label.is_some() && l.as_ref() == label,
        _ => false,
    })
}

pub(super) fn has_continue(stmt: &TypedStmt) -> bool {
    any_jump(stmt, false, &|s, _| matches!(s.kind, TypedStmtKind::Continue(_)))
}

/// 必ず `return` で終わり、後ろの文や `catch` に進むことがないか
pub(super) fn only_returns(stmt: &TypedStmt) -> bool {
    let goes_on = |s: &TypedStmt, _: bool| {
        matches!(s.kind, TypedStmtKind::Break(_) | TypedStmtKind::Continue(_) | TypedStmtKind::Yield(_) | TypedStmtKind::Throw(_))
    };
    !stmt_completes(stmt) && !any_jump(stmt, false, &goes_on)
}

fn any_jump(stmt: &TypedStmt, nested: bool, found: &dyn Fn(&TypedStmt, bool) -> bool) -> bool {
    let any = |stmts: &[TypedStmt]| stmts.iter().any(|s| any_jump(s, nested, found));
    found(stmt, nested)
        || match &stmt.kind {
            TypedStmtKind::Block(stmts) => any(stmts),
            TypedStmtKind::Labeled { stmt, .. } => any_jump(stmt, nested, found),
            TypedStmtKind::If { then_branch, else_branch, .. } => {
                any_jump(then_branch, nested, found)
                    || else_branch.as_deref().is_some_and(|e| any_jump(e, nested, found))
            }
            TypedStmtKind::TryCatch { try_body, catches, finally_body } => {
                any(try_body) || catches.iter().any(|c| any(&c.body)) || finally_body.as_ref().is_some_and(|f| any(f))
            }
            TypedStmtKind::While { body, .. }
            | TypedStmtKind::DoWhile { body, .. }
            | TypedStmtKind::For { body, .. }
            | TypedStmtKind::ForEach { body, .. } => any_jump(body, true, found),
            TypedStmtKind::Switch { arms, .. } => {
                arms.iter().flat_map(|a| &a.body).any(|s| any_jump(s, true, found))
            }
            _ => false,
        }
}

/// 条件式が `value` になったときに使えるようになるパターン変数（JLS 6.3.1）
pub(super) fn pattern_vars(cond: &Expr, value: bool) -> Vec<String> {
    match &cond.kind {
        ExprKind::Unary { op: UnaryOp::Not, operand } => pattern_vars(operand, !value),
        ExprKind::Binary { op, left, right }
            if (*op == BinaryOp::And && value) || (*op == BinaryOp::Or && !value) =>
        {
            let mut vars = pattern_vars(left, value);
            vars.extend(pattern_vars(right, value));
            vars
        }
        ExprKind::InstanceOf { binding, record_pattern, .. } if value => {
            let mut vars: Vec<String> = binding.iter().cloned().collect();
            if let Some(p) = record_pattern {
                collect_pattern_names(p, &mut vars);
            }
            vars
        }
        _ => Vec::new(),
    }
}

/// 必ず代入済みになる変数。そこに来ることがなければ `None`
type Names = Option<HashSet<String>>;

fn join(a: Names, b: Names) -> Names {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.intersection(&b).cloned().collect()),
        (a, b) => a.or(b),
    }
}

/// 条件の中で代入している変数と、結果が true と false のときに、必ず代入済みになる変数（JLS 16.1）。
/// `(x = queue.poll()) != null` の `x` は、`if` や `while` のあとでも使える
pub(super) struct CondAssigns {
    seen: HashSet<String>,
    when_true: Names,
    when_false: Names,
}

impl CondAssigns {
    /// `known` は、値が定数の条件
    pub(super) fn of(cond: &Expr, known: &Conditions) -> Self {
        let mut seen = HashSet::new();
        let (when_true, when_false) = outcomes(cond, Some(HashSet::new()), &mut seen, known);
        Self { seen, when_true, when_false }
    }

    /// `if (true)` のように、結果がいつも true になる条件か
    pub(super) fn is_always_true(&self) -> bool {
        self.when_false.is_none()
    }

    /// `left && right` か `left || right` で代入している変数
    pub(super) fn of_logical(op: BinaryOp, left: &Expr, right: &Expr, known: &Conditions) -> Self {
        let mut seen = HashSet::new();
        let (yes, no) = outcomes(left, Some(HashSet::new()), &mut seen, known);
        let (when_true, when_false) = if op == BinaryOp::And {
            let (both, right_no) = outcomes(right, yes, &mut seen, known);
            (both, join(no, right_no))
        } else {
            let (right_yes, neither) = outcomes(right, no, &mut seen, known);
            (join(yes, right_yes), neither)
        };
        Self { seen, when_true, when_false }
    }

    /// 結果が true でも false でも、必ず代入済みになる変数だけにする
    pub(super) fn always(self) -> Self {
        let names = join(self.when_true, self.when_false);
        Self { seen: self.seen, when_true: names.clone(), when_false: names }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.seen.is_empty() && self.when_true.is_some() && self.when_false.is_some()
    }
}

/// `before` から `e` を計算して、true になったときと、false になったとき
fn outcomes(e: &Expr, before: Names, seen: &mut HashSet<String>, known: &Conditions) -> (Names, Names) {
    match &e.kind {
        ExprKind::BoolLit(true) => (before, None),
        ExprKind::BoolLit(false) => (None, before),
        _ if known.contains_key(&e.span) => if known[&e.span] { (before, None) } else { (None, before) },
        ExprKind::Unary { op: UnaryOp::Not, operand } => {
            let (yes, no) = outcomes(operand, before, seen, known);
            (no, yes)
        }
        ExprKind::Binary { op: BinaryOp::And, left, right } => {
            let (yes, no) = outcomes(left, before, seen, known);
            let (both, right_no) = outcomes(right, yes, seen, known);
            (both, join(no, right_no))
        }
        ExprKind::Binary { op: BinaryOp::Or, left, right } => {
            let (yes, no) = outcomes(left, before, seen, known);
            let (right_yes, neither) = outcomes(right, no, seen, known);
            (join(yes, right_yes), neither)
        }
        ExprKind::Ternary { cond, then_expr, else_expr } => {
            let (yes, no) = outcomes(cond, before, seen, known);
            let (a_yes, a_no) = outcomes(then_expr, yes, seen, known);
            let (b_yes, b_no) = outcomes(else_expr, no, seen, known);
            (join(a_yes, b_yes), join(a_no, b_no))
        }
        _ => {
            let after = assigned(e, before, seen, known);
            (after.clone(), after)
        }
    }
}

/// `before` から `e` を計算したあと
fn assigned(e: &Expr, before: Names, seen: &mut HashSet<String>, known: &Conditions) -> Names {
    let mut all = |exprs: &[&Expr]| exprs.iter().fold(before.clone(), |s, e| assigned(e, s, seen, known));
    match &e.kind {
        ExprKind::BoolLit(_) => before,
        ExprKind::Unary { op: UnaryOp::Not, .. }
        | ExprKind::Binary { op: BinaryOp::And | BinaryOp::Or, .. }
        | ExprKind::Ternary { .. } => {
            let (yes, no) = outcomes(e, before, seen, known);
            join(yes, no)
        }
        ExprKind::Assign { name, value, .. } => {
            let mut after = all(&[value]);
            seen.insert(name.clone());
            if let Some(names) = &mut after {
                names.insert(name.clone());
            }
            after
        }
        ExprKind::Binary { left, right, .. } => all(&[left, right]),
        ExprKind::Unary { operand: e, .. }
        | ExprKind::Cast { expr: e, .. }
        | ExprKind::InstanceOf { expr: e, .. }
        | ExprKind::FieldAccess { target: e, .. }
        | ExprKind::UpdatePlace { target: e, .. } => all(&[e]),
        ExprKind::Index { target, index } => all(&[target, index]),
        ExprKind::FieldAssign { target, value, .. } => all(&[target, value]),
        ExprKind::IndexAssign { target, index, value, .. } => all(&[target, index, value]),
        ExprKind::MethodCall { target, args, .. } => {
            let exprs: Vec<&Expr> = target.iter().map(|t| &**t).chain(args).collect();
            all(&exprs)
        }
        ExprKind::NewObject { args, .. } => all(&args.iter().collect::<Vec<_>>()),
        _ => before,
    }
}

impl Analyzer {
    /// 条件の結果が `outcome` のときに進むところで、使える変数を決める。
    /// `before` と `after` は、条件を調べる前と後の状態
    pub(super) fn enter_outcome(
        &mut self,
        assigns: &CondAssigns,
        outcome: bool,
        before: &[HashMap<String, bool>],
        after: &[HashMap<String, bool>],
    ) {
        self.restore_initialized(after);
        let names = if outcome { &assigns.when_true } else { &assigns.when_false };
        // `if (false)` の中のように、来ることがないところでは、どの変数も代入済みとみなす（JLS 16）
        if names.is_none() {
            for var in self.scopes.iter_mut().flat_map(|s| s.values_mut()).filter(|v| !v.is_final) {
                var.initialized = true;
            }
        }
        for name in &assigns.seen {
            let found = self.scopes.iter_mut().enumerate().rev().find_map(|(i, s)| Some((i, s.get_mut(name)?)));
            let Some((i, var)) = found else { continue };
            let was_assigned = before.get(i).and_then(|s| s.get(name)).copied().unwrap_or(false);
            var.initialized = was_assigned || names.as_ref().is_none_or(|n| n.contains(name));
        }
    }

    /// ループのあとで使える変数を決める。今の状態は、条件が false になって終わったとき
    pub(super) fn leave_loop(
        &mut self,
        before: &[HashMap<String, bool>],
        mut breaks: Vec<Vec<HashMap<String, bool>>>,
        is_endless: bool,
    ) {
        if breaks.is_empty() {
            return;
        }
        if !is_endless {
            breaks.push(self.snapshot_initialized());
        }
        self.restore_initialized(before);
        self.apply_intersection_initialized(&breaks);
    }
}

fn collect_pattern_names(pattern: &Pattern, out: &mut Vec<String>) {
    match pattern {
        Pattern::Binding { var_name, .. } => out.push(var_name.clone()),
        Pattern::Record { components, .. } => components.iter().for_each(|c| collect_pattern_names(c, out)),
    }
}

/// int として計算できる定数式の値。変数の値は `lookup` で調べる
pub(super) fn const_int_with(expr: &TypedExpr, lookup: &dyn Fn(&TypedExpr) -> Option<i32>) -> Option<i32> {
    let value = |e: &TypedExpr| const_int_with(e, lookup);
    match &expr.kind {
        TypedExprKind::IntLit(n) => Some(*n),
        TypedExprKind::CharLit(c) => Some(i32::from(*c)),
        TypedExprKind::CharToInt(e) => value(e),
        TypedExprKind::IntToByte(e) => Some(i32::from(value(e)? as i8)),
        TypedExprKind::IntToShort(e) => Some(i32::from(value(e)? as i16)),
        TypedExprKind::ConvertNum { expr: e, to: Type::Int, from: Type::Char } => value(e),
        // `(int) 3L`・`(int) 2.9`
        TypedExprKind::ConvertNum { expr: e, to: Type::Int, .. } | TypedExprKind::DoubleToInt(e) => literal_to_int(e),
        TypedExprKind::Unary { op: UnaryOp::Neg, operand } if expr.ty == Type::Int => Some(value(operand)?.wrapping_neg()),
        TypedExprKind::Unary { op: UnaryOp::BitNot, operand } if expr.ty == Type::Int => Some(!value(operand)?),
        TypedExprKind::Binary { op, left, right } if expr.ty == Type::Int => {
            let (a, b) = (value(left)?, value(right)?);
            match op {
                BinaryOp::Add => Some(a.wrapping_add(b)),
                BinaryOp::Sub => Some(a.wrapping_sub(b)),
                BinaryOp::Mul => Some(a.wrapping_mul(b)),
                BinaryOp::Div => a.checked_div(b),
                BinaryOp::Mod => a.checked_rem(b),
                BinaryOp::BitAnd => Some(a & b),
                BinaryOp::BitOr => Some(a | b),
                BinaryOp::BitXor => Some(a ^ b),
                BinaryOp::Shl => Some(a.wrapping_shl(b as u32)),
                BinaryOp::Shr => Some(a.wrapping_shr(b as u32)),
                _ => None,
            }
        }
        TypedExprKind::Ternary { cond, then_expr, else_expr } => match cond.kind {
            TypedExprKind::BoolLit(true) => value(then_expr),
            TypedExprKind::BoolLit(false) => value(else_expr),
            _ => None,
        },
        _ => lookup(expr),
    }
}

/// `int` 以外の数のリテラルを `int` にキャストした値
fn literal_to_int(expr: &TypedExpr) -> Option<i32> {
    match &expr.kind {
        TypedExprKind::LongLit(n) => Some(*n as i32),
        TypedExprKind::FloatLit(n) => Some(*n as i32),
        TypedExprKind::DoubleLit(n) => Some(*n as i32),
        TypedExprKind::Unary { op: UnaryOp::Neg, operand } => match &operand.kind {
            TypedExprKind::LongLit(n) => Some(n.wrapping_neg() as i32),
            TypedExprKind::FloatLit(n) => Some(-*n as i32),
            TypedExprKind::DoubleLit(n) => Some(-*n as i32),
            _ => None,
        },
        _ => None,
    }
}

/// 解析中のラベル付きの文
#[derive(Default)]
pub(super) struct LabelContext {
    name: String,
    is_loop: bool,
    /// `break ラベル` のときに、代入が済んでいた変数
    breaks: Vec<Vec<HashMap<String, bool>>>,
}

/// switch の case が、どの値を受けたかの記録
#[derive(Default)]
pub(super) struct SwitchCoverage {
    pub(super) enum_slots: HashSet<u16>,
    pub(super) bools: (bool, bool),
    /// `DayOfWeek` と `Month` の定数
    pub(super) builtin_consts: HashSet<String>,
    pub(super) types: HashSet<String>,
    /// ガードのない record パターン
    pub(super) records: Vec<Pattern>,
    /// 対象の型すべてを受けるパターンがある
    pub(super) catch_all: bool,
    /// パターンか `case null` を使っている（文でも網羅が必要になる）
    pub(super) is_enhanced: bool,
    /// ガードのない型パターンの型
    dominators: Vec<TypeRef>,
}

impl SwitchCoverage {
    pub(super) fn add_type_pattern(&mut self, analyzer: &Analyzer, target: Type, selector: Type) {
        if target == selector || target == Type::Object {
            self.catch_all = true;
        }
        if let (Type::Class(t), Type::Class(s)) = (target, selector) {
            self.catch_all |= analyzer.is_subclass(s, t);
        }
        if let Type::Class(cid) = target {
            self.types.insert(analyzer.classes[cid as usize].name.clone());
        }
    }
}

impl Analyzer {
    /// 文の並びを解析し、到達できない文をエラーにする
    pub(super) fn analyze_stmts<'a>(&mut self, stmts: impl IntoIterator<Item = &'a Stmt>) -> Vec<TypedStmt> {
        let mut typed = Vec::new();
        let mut terminated = false;
        for s in stmts {
            if terminated {
                self.error("到達不能な文です（unreachable statement）", s.span);
                terminated = false;
            }
            let ts = self.analyze_stmt(s);
            terminated |= !stmt_completes(&ts);
            typed.push(ts);
        }
        typed
    }

    pub(super) fn analyze_labeled(&mut self, label: &str, stmt: &Stmt) -> TypedStmtKind {
        if self.labels.iter().any(|l| l.name == label) {
            self.error(format!("ラベル '{label}' は、外側で既に使われています"), stmt.span);
        }
        let is_loop = matches!(
            stmt.kind,
            StmtKind::While { .. } | StmtKind::DoWhile { .. } | StmtKind::For { .. } | StmtKind::ForEach { .. }
        );
        let before = self.snapshot_initialized();
        self.labels.push(LabelContext { name: label.to_string(), is_loop, breaks: Vec::new() });
        let mut typed = self.analyze_stmt(stmt);
        let mut exits = self.labels.pop().map(|l| l.breaks).unwrap_or_default();
        if !exits.is_empty() {
            if stmt_completes(&typed) {
                exits.push(self.snapshot_initialized());
            }
            self.restore_initialized(&before);
            self.apply_intersection_initialized(&exits);
            // `break ラベル` で抜けたときは、`while (!(o instanceof P p))` の p は決まっていない
            if let StmtKind::While { cond, .. } | StmtKind::DoWhile { cond, .. } | StmtKind::For { cond: Some(cond), .. } =
                &stmt.kind
            {
                self.hide_vars(&pattern_vars(cond, false));
            }
        }
        // 自作の Iterable の拡張 for 文は `{ Iterator it = …; while (…) … }` になっているので、中のループに付ける
        if let (true, TypedStmtKind::Block(stmts)) = (is_loop, &mut typed.kind) {
            if let Some(body) = stmts.pop() {
                let line = body.line;
                let kind = TypedStmtKind::Labeled { label: label.to_string(), stmt: Box::new(body) };
                stmts.push(TypedStmt { kind, line });
            }
            return typed.kind;
        }
        TypedStmtKind::Labeled { label: label.to_string(), stmt: Box::new(typed) }
    }

    /// `break ラベル` と `continue ラベル` の行き先があるか
    pub(super) fn check_label(&mut self, label: &str, is_continue: bool, span: Span) {
        let snapshot = self.snapshot_initialized();
        match self.labels.iter_mut().rev().find(|l| l.name == label) {
            None => self.error(format!("ラベル '{label}' が見つかりません"), span),
            Some(l) if is_continue && !l.is_loop => {
                self.error(format!("ラベル '{label}' はループに付いていないので、continue には使えません"), span);
            }
            Some(l) if !is_continue => l.breaks.push(snapshot),
            Some(_) => {}
        }
    }

    /// `case int i` のような、基本型のパターン（JDK 25 ではプレビュー機能）
    pub(super) fn check_primitive_pattern(&mut self, ty: &TypeRef, span: Span) {
        if ty.dims == 0 && ty.base.is_primitive() {
            self.error("基本型のパターンは使えません（Integer などのラッパークラスを指定してください）", span);
        }
    }

    /// 前の case がすべて受けてしまうため、届かないパターン
    pub(super) fn check_dominated(&mut self, cov: &mut SwitchCoverage, label: &SwitchLabel, after_default: bool, span: Span) {
        let ty = match label {
            SwitchLabel::TypePattern { ty, .. } => ty,
            SwitchLabel::RecordPattern { pattern: Pattern::Record { record_ty, .. }, .. } => record_ty,
            _ => return,
        };
        if after_default || cov.dominators.iter().any(|d| self.dominates(d, ty)) {
            self.error("前の case がすべて受けるため、この case には届きません（順番を入れ替えてください）", span);
        }
        if let SwitchLabel::TypePattern { ty, guard, .. } = label {
            self.check_primitive_pattern(ty, span);
            if guard.as_ref().is_none_or(|g| matches!(g.kind, ExprKind::BoolLit(true))) {
                cov.dominators.push(ty.clone());
            }
        }
    }

    /// `case Integer i` の後ろの `case 1` のような、届かない定数
    pub(super) fn check_dominated_constant(&mut self, cov: &SwitchCoverage, constant: Type, span: Span) {
        let base = match constant {
            Type::Int => TypeAnn::BoxedInt,
            Type::Char => TypeAnn::BoxedChar,
            Type::String => TypeAnn::String,
            Type::Class(c) => TypeAnn::Named(self.classes[c as usize].name.clone()),
            _ => return,
        };
        let ty = TypeRef { base, dims: 0, type_args: Vec::new() };
        if cov.dominators.iter().any(|d| self.dominates(d, &ty)) {
            self.error("前の case がすべて受けるため、この case には届きません（順番を入れ替えてください）", span);
        }
    }

    /// `general` のパターンが、`specific` の型の値をすべて受けるか。
    /// `ArrayList` と `List` のように区別せずに扱っている型は、受けないものとする
    fn dominates(&self, general: &TypeRef, specific: &TypeRef) -> bool {
        if general.base == TypeAnn::Object && general.dims == 0 {
            return true;
        }
        if general.dims > 0 || specific.dims > 0 {
            return general.dims == specific.dims && general.base == specific.base;
        }
        let is_boxed_number = |t: &TypeAnn| {
            t.is_boxed_primitive() && !matches!(t, TypeAnn::BoxedChar | TypeAnn::BoxedBoolean)
        };
        match (&general.base, &specific.base) {
            (TypeAnn::List | TypeAnn::Set | TypeAnn::Map, _) => false,
            (TypeAnn::Collection, s) => matches!(s, TypeAnn::List | TypeAnn::Set),
            (g, s) if g == s => true,
            (TypeAnn::Named(g), s) => match (self.pattern_class(general), s) {
                (Some(g), _) => self.pattern_class(specific).is_some_and(|s| self.is_subclass(s, g)),
                (None, TypeAnn::Named(s)) if exceptions::is_subtype(s, g) => true,
                (None, _) => match g.as_str() {
                    "Number" => is_boxed_number(s),
                    "CharSequence" => matches!(s, TypeAnn::String | TypeAnn::StringBuilder),
                    "Comparable" => *s == TypeAnn::String || s.is_boxed_primitive(),
                    _ => false,
                },
            },
            _ => false,
        }
    }

    /// `switch (date.getDayOfWeek())` の `case SATURDAY` を `DayOfWeek.SATURDAY` として読む
    pub(super) fn qualify_case_label(selector: Type, label: &Expr) -> Option<Expr> {
        let (Type::Builtin(class @ (BuiltinClass::DayOfWeek | BuiltinClass::Month)), ExprKind::Ident(name)) =
            (selector, &label.kind)
        else {
            return None;
        };
        let owner = Expr { kind: ExprKind::Ident(class.display_name().to_string()), span: label.span };
        Some(Expr {
            kind: ExprKind::FieldAccess { target: Box::new(owner), name: name.clone() },
            span: label.span,
        })
    }

    pub(super) fn covers_all(&self, selector: Type, cov: &SwitchCoverage) -> bool {
        cov.catch_all
            || match selector {
                Type::Class(cid) => self.class_covered(cid, cov, 0),
                Type::Boolean => cov.bools == (true, true),
                Type::Builtin(BuiltinClass::DayOfWeek) => cov.builtin_consts.len() == 7,
                Type::Builtin(BuiltinClass::Month) => cov.builtin_consts.len() == 12,
                Type::Error => true,
                _ => false,
            }
    }

    fn class_covered(&self, cid: u16, cov: &SwitchCoverage, depth: u8) -> bool {
        let ci = &self.classes[cid as usize];
        if cov.types.contains(&ci.name) {
            return true;
        }
        if ci.is_enum {
            let mut consts = ci.static_fields.values().filter(|g| g.ty == Type::Class(cid) && g.is_final).peekable();
            return consts.peek().is_some() && consts.all(|g| cov.enum_slots.contains(&g.slot));
        }
        if ci.is_record {
            let rows = cov.records.iter().map(|p| vec![Some(p)]).collect();
            return self.rows_cover(&[Type::Class(cid)], rows);
        }
        ci.is_sealed
            && (ci.is_abstract || ci.is_interface)
            && !ci.permits.is_empty()
            && depth < 32
            && ci.permits.iter().all(|p| {
                self.class_name_to_id
                    .get(p)
                    .is_some_and(|&sub| self.class_covered(sub, cov, depth + 1))
            })
    }

    /// `rows` の各行（列ごとのパターン。None は何でも受ける）を合わせて、`types` のすべての値を受けるか
    fn rows_cover(&self, types: &[Type], rows: Vec<Vec<Option<&Pattern>>>) -> bool {
        let Some((&first, rest)) = types.split_first() else {
            return !rows.is_empty();
        };
        let total: Vec<_> =
            rows.iter().filter(|r| self.is_total(r[0], first)).map(|r| r[1..].to_vec()).collect();
        if rows.is_empty() {
            return false;
        }
        let all_total = total.len() == rows.len();
        if self.rows_cover(rest, total) {
            return true;
        }
        let Type::Class(cid) = first else { return false };
        if all_total {
            return false;
        }
        let ci = &self.classes[cid as usize];
        if ci.is_record {
            // record パターンを、コンポーネントの列に展開する
            let mut columns: Vec<Type> = ci
                .fields
                .iter()
                // 型引数で決まるコンポーネントは実際の型が分からないので、どのパターンでも受けるとみなす
                .map(|f| if ci.type_param_count > 0 && f.ty == Type::Object { Type::Any } else { f.ty })
                .collect();
            let count = columns.len();
            columns.extend(rest);
            let expanded = rows
                .iter()
                .filter_map(|r| {
                    let mut row = match r[0] {
                        Some(Pattern::Record { record_ty, components })
                            if components.len() == count && self.pattern_class(record_ty) == Some(self.origin(cid)) =>
                        {
                            components.iter().map(Some).collect()
                        }
                        p if self.is_total(p, first) => vec![None; count],
                        _ => return None,
                    };
                    row.extend(&r[1..]);
                    Some(row)
                })
                .collect();
            return self.rows_cover(&columns, expanded);
        }
        ci.is_sealed
            && (ci.is_abstract || ci.is_interface)
            && !ci.permits.is_empty()
            && ci.permits.iter().all(|p| {
                self.class_name_to_id.get(p).is_some_and(|&sub| {
                    let mut types = vec![Type::Class(sub)];
                    types.extend(rest);
                    self.rows_cover(&types, rows.clone())
                })
            })
    }

    fn pattern_class(&self, ty: &TypeRef) -> Option<u16> {
        match &ty.base {
            TypeAnn::Named(n) => self.class_name_to_id.get(n).copied(),
            TypeAnn::Parameterized(base, _) => match base.as_ref() {
                TypeAnn::Named(n) => self.class_name_to_id.get(n).copied(),
                _ => None,
            },
            _ => None,
        }
    }

    /// パターンが `ty` 型の値をすべて受けるか
    fn is_total(&self, pattern: Option<&Pattern>, ty: Type) -> bool {
        match (pattern, ty) {
            (None, _) | (_, Type::Any) | (Some(Pattern::Binding { ty: None, .. }), _) => true,
            (Some(Pattern::Binding { ty: Some(t), .. }), _) if t.base == TypeAnn::Var => true,
            (Some(Pattern::Binding { ty: Some(t), .. }), Type::Class(c)) => {
                t.base == TypeAnn::Object || self.pattern_class(t).is_some_and(|p| self.is_subclass(c, p))
            }
            (Some(Pattern::Binding { ty: Some(t), .. }), Type::Object) => t.base == TypeAnn::Object && t.dims == 0,
            (Some(Pattern::Binding { .. }), _) => true,
            (Some(Pattern::Record { .. }), _) => false,
        }
    }

    /// `switch` 式の値を、全体の型に合わせる。`Integer` などになるところには `null` も書ける
    pub(super) fn coerce_arm(&mut self, value: TypedExpr, ty: Type, span: Span) -> TypedExpr {
        if value.ty == Type::Null && is_value_type(ty) {
            if let Some(has_null) = self.null_arms.last_mut() {
                *has_null = true;
            }
            return TypedExpr { ty, ..value };
        }
        self.coerce_for_assignment(value, ty, span, "switch 式の値")
    }

    /// 使う側から型が決まらない switch 式の、値の型を覚えておく
    pub(super) fn note_arm_type(&mut self, value: &TypedExpr, source: &Expr) {
        let arm = overloads::ArmValue {
            ty: value.ty,
            shade: self.arg_shade(value, Some(source)),
            compared: self.arg_compared(value, Some(source)),
            is_boxed: self.is_boxed_arg(value, source),
            span: source.span,
        };
        if let Some(arms) = self.open_arms.last_mut() {
            arms.push(arm);
        }
        if let Some(Some(types)) = self.arm_types.last_mut() {
            let fits_char = matches!(value.kind, TypedExprKind::IntLit(n) if (0..=65535).contains(&n));
            types.push(ArmType { ty: value.ty, fits_char });
        }
    }

    /// 値の型が最初の値の型に合わせられない switch 式の、全体の型（JLS 15.28.1）。合わせられれば None
    pub(super) fn common_arm_type(&self, arms: &[ArmType]) -> Option<Type> {
        let first = arms.first()?.ty;
        let values: Vec<ArmType> = arms.iter().filter(|a| a.ty != Type::Null).copied().collect();
        if values.len() < arms.len() && !values.is_empty() && values.iter().all(|a| is_value_type(a.ty)) {
            // `null` があれば、ラッパー型の値になる
            let common = self.common_arm_type(&values).unwrap_or(values[0].ty);
            return Some(common).filter(|&ty| ty != first);
        }
        if arms.iter().any(|a| matches!(a.ty, Type::Error | Type::Void)) {
            return None;
        }
        if arms.iter().all(|a| a.ty.is_numeric()) {
            let has = |ty| arms.iter().any(|a| a.ty == ty);
            let widest = [Type::Double, Type::Float, Type::Long].into_iter().find(|&ty| has(ty));
            let is_char = has(Type::Char) && arms.iter().all(|a| a.ty == Type::Char || a.fits_char);
            let common = widest.unwrap_or(if is_char { Type::Char } else { Type::Int });
            return Some(common).filter(|&ty| ty != first);
        }
        if arms.iter().all(|a| a.ty == first || (first.is_reference() && self.is_assignable(a.ty, first))) {
            return None;
        }
        let mut common = Type::Null;
        for arm in arms {
            common = match (common, arm.ty) {
                (a, b) if a == b => a,
                (Type::Null, b) if b.is_reference() => b,
                (a, Type::Null) if a.is_reference() => a,
                (a, b) => self.common_type(a, b, None),
            };
        }
        Some(common)
    }

    /// 三項演算子などで、2つの参照型の両方を受けられる型
    pub(super) fn common_type(&self, a: Type, b: Type, expected: Option<Type>) -> Type {
        if let Some(e) = expected.filter(|e| e.is_reference() && *e != Type::Any) {
            if self.is_assignable(a, e) && self.is_assignable(b, e) {
                return e;
            }
        }
        let (Type::Class(x), Type::Class(y)) = (a, b) else {
            if self.is_throwable_type(a) && self.is_throwable_type(b) {
                return self.common_throwable(a, b);
            }
            return Type::Object;
        };
        let mut queue = std::collections::VecDeque::from([x]);
        let mut seen = HashSet::new();
        while let Some(c) = queue.pop_front() {
            if self.is_subclass(y, c) {
                return Type::Class(c);
            }
            if seen.insert(c) {
                let ci = &self.classes[c as usize];
                queue.extend(ci.parent);
                queue.extend(&ci.interfaces);
            }
        }
        if self.is_throwable_type(a) && self.is_throwable_type(b) {
            return self.common_throwable(a, b);
        }
        Type::Object
    }

    /// 2つの例外の、共通の親になる組み込み例外
    pub(super) fn common_throwable(&self, a: Type, b: Type) -> Type {
        let mut name = match a {
            Type::Exception(i) => exceptions::BUILTIN_EXCEPTIONS[i as usize].name,
            Type::Class(cid) => self.exception_root(cid).unwrap_or("Throwable"),
            _ => "Throwable",
        };
        loop {
            match Type::exception(name) {
                Some(ty) if ty == Type::THROWABLE || self.is_assignable(b, ty) => return ty,
                Some(Type::Exception(i)) => name = exceptions::BUILTIN_EXCEPTIONS[i as usize].parent,
                _ => return Type::THROWABLE,
            }
        }
    }

    /// 継承したものも含めて、クラスの static フィールドを探す
    pub(super) fn find_static_field(&self, cid: u16, name: &str) -> Option<GlobalVar> {
        self.static_owners(cid).into_iter().find_map(|c| self.classes[c as usize].static_fields.get(name).copied())
    }

    /// 継承したものも含めて、クラスの static メソッドを探す（インターフェースの static は継承されない）
    pub(super) fn find_static_methods(&self, cid: u16, name: &str) -> Option<Vec<ClassMethodInfo>> {
        self.static_owners(cid)
            .into_iter()
            .filter(|&c| c == cid || !self.classes[c as usize].is_interface)
            .find_map(|c| {
                let mut found = self.classes[c as usize].static_methods.get(name)?.clone();
                // private メソッドは継承されない
                found.retain(|m| c == cid || m.access != Access::Private);
                Some(found).filter(|f| !f.is_empty())
            })
    }

    pub(super) fn static_owners(&self, cid: u16) -> Vec<u16> {
        let mut order = vec![cid];
        let mut i = 0;
        while i < order.len() {
            let ci = &self.classes[order[i] as usize];
            for c in ci.parent.iter().chain(&ci.interfaces) {
                if !order.contains(c) {
                    order.push(*c);
                }
            }
            i += 1;
        }
        order
    }

    /// `Name` / `Outer.Name` がクラスを指すなら、その番号
    pub(super) fn class_of_path(&self, expr: &Expr) -> Option<u16> {
        match &expr.kind {
            ExprKind::Ident(n) if !self.is_local_or_field(n) => self.class_name_to_id.get(n).copied(),
            ExprKind::FieldAccess { target, name } if self.is_class_prefix(target) => {
                self.class_name_to_id.get(name).copied()
            }
            _ => None,
        }
    }

    fn is_local_or_field(&self, name: &str) -> bool {
        self.lookup_var(name).is_some()
            || self.is_outer_capture_var(name)
            || self.lookup_current_class_field(name).is_some()
    }

    fn is_class_prefix(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Ident(n) => {
                // main だけを持つ外側のクラスは登録されないので、入れ子の側からも調べる
                !self.is_local_or_field(n)
                    && (self.class_name_to_id.contains_key(n) || self.classes.iter().any(|c| &c.nest_host == n))
            }
            _ => self.class_of_path(expr).is_some(),
        }
    }

    /// compact source file の `this`（トップレベルのフィールド・メソッドを指す）
    pub(super) fn is_compact_this(&self, expr: &Expr) -> bool {
        matches!(expr.kind, ExprKind::This)
            && self.current_class.is_none()
            && self.is_compact_source
            && !self.in_static_method
    }

    /// `Class.name` や、compact source file の `this.name` が指す変数
    pub(super) fn static_place(&self, target: &Expr, name: &str) -> Option<(String, GlobalVar)> {
        if self.is_compact_this(target) {
            return self.globals.get(name).map(|&g| ("this".to_string(), g));
        }
        let cid = self.class_of_path(target)?;
        Some((self.classes[cid as usize].name.clone(), self.find_static_field(cid, name)?))
    }

    /// 初期値のない static final フィールドへの、static ブロックからの代入なら true
    pub(super) fn assigns_blank_static(&mut self, slot: u16) -> bool {
        match self.blank_statics.get_mut(&slot) {
            Some((owner, assigned)) if Some(*owner) == self.static_init_class => {
                *assigned = true;
                true
            }
            _ => false,
        }
    }

    /// 初期化ブロックを解析する
    pub(super) fn analyze_init_block(&mut self, cid: u16, fields: &[FieldDecl], block: &InitBlock, is_static: bool) -> Vec<TypedStmt> {
        self.later_fields = declared::LaterFields::from(cid, fields, block.fields_before, is_static);
        self.push_scope();
        let body = self.analyze_stmts(&block.body);
        self.pop_scope();
        self.later_fields = Default::default();
        body
    }

    /// クラスの static フィールドと static ブロックを、書いた順に解析する。
    /// `inits` は、先に初期化する定数を除いた、初期値のあるフィールド
    pub(super) fn analyze_static_inits(&mut self, cid: u16, cls: &ClassDecl, inits: &[StaticInit]) -> Vec<TypedStmt> {
        self.current_class = Some(cid);
        self.current_nest_host = Some(self.classes[cid as usize].nest_host.clone());
        self.static_init_class = Some(cid);
        self.in_static_method = true;
        let mut body = Vec::new();
        for step in cls.initializers(true) {
            match step {
                Initializer::Field(i, f) => {
                    if let Some(init) = inits.iter().find(|s| s.name == f.name) {
                        self.later_fields = declared::LaterFields::from(cid, &cls.fields, i, true);
                        body.push(self.analyze_static_field(init));
                    }
                }
                Initializer::Block(block) => body.extend(self.analyze_init_block(cid, &cls.fields, block, true)),
            }
        }
        self.in_static_method = false;
        self.static_init_class = None;
        self.current_class = None;
        self.current_nest_host = None;
        body
    }

    /// static フィールドの初期値を代入する文。`later_fields` は、使った後で空にする
    pub(super) fn analyze_static_field(&mut self, field: &StaticInit) -> TypedStmt {
        let StaticInit { slot, ty, ref written, ref init, span, ref name, .. } = *field;
        let value = if let Some(expr) = init {
            self.literal_kind = self.global_arrays.get(&slot).copied();
            let te = self.analyze_expr_with_expected(expr, Some(ty));
            self.later_fields = Default::default();
            if !ty.is_array() {
                let width = self.global_widths.get(&slot).copied().unwrap_or(0);
                self.check_narrowing(&te, width, expr.span);
            }
            let context = format!("変数 '{name}'");
            self.check_conversion(&te, expr, written, ty, &context);
            self.coerce_declared(te, ty, self.boxed_globals.contains(&slot), expr.span, &context)
        } else if self.boxed_globals.contains(&slot) {
            // `static Integer count;` の初期値は、0 ではなく null
            TypedExpr { kind: TypedExprKind::NullLit, ty, line: span.line }
        } else {
            default_typed_expr(ty, span.line)
        };
        let kind = TypedExprKind::GlobalSet { slot, value: Box::new(value) };
        TypedStmt { kind: TypedStmtKind::ExprStmt(TypedExpr { kind, ty, line: span.line }), line: span.line }
    }

    pub(super) fn hide_vars(&mut self, names: &[String]) -> Vec<(String, LocalVar)> {
        match self.scopes.last_mut() {
            Some(scope) => names.iter().filter_map(|n| scope.remove_entry(n)).collect(),
            None => Vec::new(),
        }
    }

    /// `||` の左側で決まるパターン変数のように、もう使えなくなった変数を取り除く
    pub(super) fn forget_patterns(&mut self, op: BinaryOp, operand: &Expr) {
        // `a && b` では a が false のとき、`a || b` では a が true のときの変数が、どこからも使えない
        if op != BinaryOp::Or {
            self.hide_vars(&pattern_vars(operand, false));
        }
        if op != BinaryOp::And {
            self.hide_vars(&pattern_vars(operand, true));
        }
    }

    pub(super) fn show_vars(&mut self, vars: Vec<(String, LocalVar)>) {
        if let Some(scope) = self.scopes.last_mut() {
            for (_, v) in &vars {
                self.next_slot = self.next_slot.max(v.slot + 1);
            }
            scope.extend(vars);
        }
    }
}
