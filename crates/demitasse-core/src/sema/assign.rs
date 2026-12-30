//! final 変数に2回以上代入される可能性がないか（JLS 16章の "definitely unassigned"）の検査
//!
//! 文を実行の順にたどり、「すでに代入されたかもしれない」変数を集める。
//! 条件が定数かどうかも、同じようにたどりながら調べる。

use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use super::closures::is_anon_class_name;
use super::constants::{Finder, Local, Scope, Value};
use std::collections::{BTreeSet, HashMap};

/// すでに代入されたかもしれない変数。`None` は、実行がそこに届かないことを表す
type State = Option<BTreeSet<String>>;

fn join(a: State, b: State) -> State {
    match (a, b) {
        (Some(mut a), Some(b)) => {
            a.extend(b);
            Some(a)
        }
        (a, b) => a.or(b),
    }
}

/// break や continue で抜けられる文
struct Frame {
    label: Option<String>,
    is_loop: bool,
    /// ラベルのない break で抜けられる（ループと switch）
    takes_break: bool,
    breaks: State,
    continues: State,
}

/// 値が定数の条件（`while (LOOP)` など）と、その値
pub(super) type Conditions = HashMap<Span, bool>;

struct Flow<'a> {
    finder: Finder<'a>,
    class_ids: &'a HashMap<String, u16>,
    scope: Scope,
    conditions: Conditions,
    errors: Vec<Diagnostic>,
    /// 初期値のない final フィールド
    fields: Vec<String>,
    /// 宣言した変数
    locals: Vec<Local>,
    frames: Vec<Frame>,
    yields: Vec<State>,
    /// 代入した変数と場所（見つけた順）
    assigned: Vec<(String, Span)>,
    /// 次に解析するループに付いているラベル
    label: Option<String>,
}

fn plain(name: &str) -> Local {
    Local { name: name.to_string(), is_blank: false, value: None }
}

pub(super) fn check<'a>(program: &'a Program, class_ids: &'a HashMap<String, u16>) -> (Vec<Diagnostic>, Conditions) {
    let mut flow = Flow {
        finder: Finder::new(program, class_ids),
        class_ids,
        scope: (None, false),
        conditions: Conditions::new(),
        errors: Vec::new(),
        fields: Vec::new(),
        locals: Vec::new(),
        frames: Vec::new(),
        yields: Vec::new(),
        assigned: Vec::new(),
        label: None,
    };
    flow.field_values(&program.globals);
    for m in &program.methods {
        flow.scope.0 = m.enclosing_class.as_ref().and_then(|c| class_ids.get(c)).map(|&c| c as usize);
        flow.method(m);
    }
    for (c, cls) in program.classes.iter().enumerate() {
        flow.scope.0 = Some(c);
        flow.field_values(&cls.fields);
        for m in &cls.methods {
            flow.method(m);
        }
        let blanks = |is_static: bool| -> Vec<String> {
            let blank = |f: &&FieldDecl| {
                f.is_static == is_static && f.is_final && f.init.is_none() && !f.name.starts_with("__") && !cls.is_record
            };
            cls.fields.iter().filter(blank).map(|f| f.name.clone()).collect()
        };
        flow.fields = blanks(true);
        flow.initializers(&cls.static_inits);
        flow.fields = blanks(false);
        let start = flow.initializers(&cls.instance_inits);
        for c in &cls.constructors {
            flow.locals = c.params.iter().map(|p| plain(&p.name)).collect();
            flow.block(&c.body, start.clone());
        }
        flow.fields.clear();
    }
    (flow.errors, flow.conditions)
}

impl Flow<'_> {
    /// フィールドの初期値の、ラムダ式の中の条件
    fn field_values(&mut self, fields: &[FieldDecl]) {
        self.locals.clear();
        for init in fields.iter().filter_map(|f| f.init.as_ref()) {
            self.expr(init, Some(BTreeSet::new()));
        }
    }

    /// 条件が定数なら、その値
    fn constant(&mut self, cond: &Expr) -> Option<bool> {
        match self.finder.expr(self.scope, &self.locals, cond)? {
            Value::Bool(value) => Some(value),
            _ => None,
        }
    }

    /// メソッドの中に書いたクラス `name` から見える変数を、覚えておく
    fn enter_class(&mut self, name: &str) {
        let Some(&class) = self.class_ids.get(name) else { return };
        let mut seen = self.scope.0.and_then(|c| self.finder.outer_locals.get(&c)).cloned().unwrap_or_default();
        seen.extend(self.locals.iter().map(|l| (l.name.clone(), l.value.clone())));
        self.finder.outer_locals.insert(class as usize, seen);
    }

    fn method(&mut self, m: &MethodDecl) {
        self.locals = m.params.iter().map(|p| plain(&p.name)).collect();
        self.block(&m.body, Some(BTreeSet::new()));
    }

    fn initializers(&mut self, blocks: &[InitBlock]) -> State {
        self.locals.clear();
        blocks.iter().fold(Some(BTreeSet::new()), |s, b| self.block(&b.body, s))
    }

    fn declare(&mut self, name: &str, is_blank: bool, s: &mut State) {
        self.locals.push(Local { name: name.to_string(), is_blank, value: None });
        if let Some(set) = s {
            set.remove(name);
        }
    }

    /// 調べる対象の変数なら、`State` で使う名前（フィールドは `this.` を付ける）
    fn key(&self, name: &str) -> Option<String> {
        match self.locals.iter().rev().find(|l| l.name == name) {
            Some(local) => local.is_blank.then(|| name.to_string()),
            None => self.field_key(name),
        }
    }

    fn field_key(&self, name: &str) -> Option<String> {
        self.fields.iter().any(|f| f == name).then(|| format!("this.{name}"))
    }

    fn assign(&mut self, key: Option<String>, span: Span, s: &mut State) {
        let (Some(key), Some(set)) = (key, s) else { return };
        if !set.insert(key.clone()) {
            let name = key.trim_start_matches("this.");
            let message = format!("final 変数 '{name}' には、すでに値が代入されている可能性があります");
            self.errors.push(Diagnostic::type_err(message, span));
        }
        self.assigned.push((key, span));
    }

    /// `first` 番目以降に代入した変数を、代入されたかもしれないものに加える
    fn with_assigned(&self, s: State, first: usize) -> State {
        s.map(|mut set| {
            set.extend(self.assigned[first..].iter().map(|(key, _)| key.clone()));
            set
        })
    }

    fn block(&mut self, stmts: &[Stmt], s: State) -> State {
        let scope = self.locals.len();
        let s = stmts.iter().fold(s, |s, stmt| self.stmt(stmt, s));
        self.locals.truncate(scope);
        s
    }

    fn enter(&mut self, is_loop: bool, takes_break: bool) {
        let label = self.label.take();
        self.frames.push(Frame { label, is_loop, takes_break, breaks: None, continues: None });
    }

    fn leave(&mut self) -> (State, State) {
        self.frames.pop().map_or((None, None), |f| (f.breaks, f.continues))
    }

    /// ループの先頭に戻ってきたとき（`back`）に、入ったとき（`entry`）より代入済みの変数が増えていないか
    fn check_loop(&mut self, entry: &State, back: &State, first: usize) {
        let (Some(entry), Some(back)) = (entry, back) else { return };
        for key in back.difference(entry) {
            let is_outside = key.starts_with("this.") || self.locals.iter().any(|l| l.name == *key && l.is_blank);
            let place = self.assigned[first..].iter().find(|(k, _)| k == key);
            if let Some((_, span)) = place.filter(|_| is_outside) {
                let name = key.trim_start_matches("this.");
                let message = format!("final 変数 '{name}' に、ループの中で繰り返し代入される可能性があります");
                self.errors.push(Diagnostic::type_err(message, *span));
            }
        }
    }

    fn stmt(&mut self, stmt: &Stmt, mut s: State) -> State {
        if !matches!(stmt.kind, StmtKind::While { .. } | StmtKind::DoWhile { .. } | StmtKind::For { .. } | StmtKind::ForEach { .. }) {
            // ループ以外に付いたラベルは、`Labeled` のところで扱う
            self.label = None;
        }
        match &stmt.kind {
            StmtKind::VarDecl { is_final, name, init, ty } => {
                let mut value = None;
                if let Some(init) = init {
                    s = self.expr(init, s);
                    if *is_final {
                        value = self.finder.local(self.scope, &self.locals, ty, init);
                    }
                }
                self.declare(name, *is_final && init.is_none(), &mut s);
                if let Some(local) = self.locals.last_mut() {
                    local.value = value;
                }
                s
            }
            StmtKind::Block(stmts) => self.block(stmts, s),
            StmtKind::Multi(stmts) => stmts.iter().fold(s, |s, stmt| self.stmt(stmt, s)),
            StmtKind::ExprStmt(e) => self.expr(e, s),
            StmtKind::If { cond, then_branch, else_branch } => {
                let scope = self.locals.len();
                let (yes, no) = self.cond(cond, s);
                let yes = self.stmt(then_branch, yes);
                let no = match else_branch {
                    Some(e) => self.stmt(e, no),
                    None => no,
                };
                self.locals.truncate(scope);
                join(yes, no)
            }
            StmtKind::While { cond, body } => {
                let (scope, first) = (self.locals.len(), self.assigned.len());
                self.enter(true, true);
                let (yes, no) = self.cond(cond, s.clone());
                let end = self.stmt(body, yes);
                let (breaks, continues) = self.leave();
                self.locals.truncate(scope);
                self.check_loop(&s, &join(end, continues), first);
                join(no, breaks)
            }
            StmtKind::DoWhile { body, cond } => {
                let (scope, first) = (self.locals.len(), self.assigned.len());
                self.enter(true, true);
                let end = self.stmt(body, s.clone());
                let (breaks, continues) = self.leave();
                let (yes, no) = self.cond(cond, join(end, continues));
                self.locals.truncate(scope);
                self.check_loop(&s, &yes, first);
                join(no, breaks)
            }
            StmtKind::For { init, cond, update, body } => {
                let label = self.label.take();
                let scope = self.locals.len();
                let s = init.iter().fold(s, |s, stmt| self.stmt(stmt, s));
                let (inner, first) = (self.locals.len(), self.assigned.len());
                self.label = label;
                self.enter(true, true);
                let (yes, no) = match cond {
                    Some(c) => self.cond(c, s.clone()),
                    None => (s.clone(), None),
                };
                let end = self.stmt(body, yes);
                let (breaks, continues) = self.leave();
                let back = update.iter().fold(join(end, continues), |s, e| self.expr(e, s));
                self.locals.truncate(inner);
                self.check_loop(&s, &back, first);
                self.locals.truncate(scope);
                join(no, breaks)
            }
            StmtKind::ForEach { name, iterable, body, .. } => {
                let label = self.label.take();
                let s = self.expr(iterable, s);
                let (scope, first) = (self.locals.len(), self.assigned.len());
                self.label = label;
                self.enter(true, true);
                let mut start = s.clone();
                self.declare(name, false, &mut start);
                let end = self.stmt(body, start);
                let (breaks, continues) = self.leave();
                self.locals.truncate(scope);
                self.check_loop(&s, &join(end, continues), first);
                join(s, breaks)
            }
            StmtKind::Switch { selector, arms } => {
                let s = self.expr(selector, s);
                self.enter(false, true);
                let mut end = None;
                let scope = self.locals.len();
                for arm in arms {
                    let entry = self.labels(&arm.labels, s.clone());
                    if arm.is_arrow {
                        let done = self.block(&arm.body, entry);
                        self.jump(None, false, done);
                    } else {
                        end = arm.body.iter().fold(join(end, entry), |s, stmt| self.stmt(stmt, s));
                    }
                }
                self.locals.truncate(scope);
                let (breaks, _) = self.leave();
                let has_default = arms.iter().flat_map(|a| &a.labels).any(|l| matches!(l, SwitchLabel::Default));
                join(join(end, breaks), s.filter(|_| !has_default))
            }
            StmtKind::TryCatch { try_body, catches, finally_body } => {
                let first = self.assigned.len();
                let mut end = self.block(try_body, s.clone());
                // 例外は、try の中のどこで起きるか分からない
                let caught = self.with_assigned(s.clone(), first);
                for c in catches {
                    let mut start = caught.clone();
                    let scope = self.locals.len();
                    self.declare(&c.var_name, false, &mut start);
                    end = join(end, self.block(&c.body, start));
                    self.locals.truncate(scope);
                }
                let Some(finally) = finally_body else { return end };
                let start = self.with_assigned(s, first);
                let first = self.assigned.len();
                let done = self.block(finally, start);
                // try の中で代入した変数は、finally を通ったあとも「代入されたかもしれない」
                if done.is_none() {
                    return None;
                }
                join(done, self.with_assigned(end, first))
            }
            StmtKind::Throw(e) => {
                self.expr(e, s);
                None
            }
            StmtKind::Return(e) => {
                if let Some(e) = e {
                    self.expr(e, s);
                }
                None
            }
            StmtKind::Yield(e) => {
                let s = self.expr(e, s);
                if let Some(y) = self.yields.last_mut() {
                    *y = join(y.take(), s);
                }
                None
            }
            StmtKind::Labeled { label, stmt } => {
                self.label = Some(label.clone());
                if matches!(stmt.kind, StmtKind::While { .. } | StmtKind::DoWhile { .. } | StmtKind::For { .. } | StmtKind::ForEach { .. }) {
                    return self.stmt(stmt, s);
                }
                self.enter(false, false);
                let end = self.stmt(stmt, s);
                join(end, self.leave().0)
            }
            StmtKind::Break(label) => {
                self.jump(label.as_ref(), false, s);
                None
            }
            StmtKind::Continue(label) => {
                self.jump(label.as_ref(), true, s);
                None
            }
            StmtKind::LocalClass(name) => {
                self.enter_class(name);
                s
            }
            StmtKind::Assert { .. } | StmtKind::Empty => s,
        }
    }

    fn jump(&mut self, label: Option<&String>, is_continue: bool, s: State) {
        let is_target = |f: &&mut Frame| match label {
            Some(_) => f.label.as_ref() == label,
            None => f.is_loop || (!is_continue && f.takes_break),
        };
        if let Some(f) = self.frames.iter_mut().rev().find(is_target) {
            let place = if is_continue { &mut f.continues } else { &mut f.breaks };
            *place = join(place.take(), s);
        }
    }

    /// `case` のパターン変数と `when` の条件
    fn labels(&mut self, labels: &[SwitchLabel], mut s: State) -> State {
        for label in labels {
            let guard = match label {
                SwitchLabel::TypePattern { var_name, guard, .. } => {
                    self.declare(var_name, false, &mut s);
                    guard
                }
                SwitchLabel::RecordPattern { pattern, guard } => {
                    self.pattern(pattern);
                    guard
                }
                _ => continue,
            };
            if let Some(g) = guard {
                s = self.cond(g, s).0;
            }
        }
        s
    }

    fn pattern(&mut self, pattern: &Pattern) {
        match pattern {
            Pattern::Binding { var_name, .. } => self.locals.push(plain(var_name)),
            Pattern::Record { components, .. } => components.iter().for_each(|c| self.pattern(c)),
        }
    }

    /// 条件が true になったときと、false になったときの状態
    fn cond(&mut self, e: &Expr, s: State) -> (State, State) {
        if let Some(value) = self.constant(e) {
            self.conditions.insert(e.span, value);
            return if value { (s, None) } else { (None, s) };
        }
        match &e.kind {
            ExprKind::Unary { op: UnaryOp::Not, operand } => {
                let (yes, no) = self.cond(operand, s);
                (no, yes)
            }
            ExprKind::Binary { op: BinaryOp::And, left, right } => {
                let (yes, no) = self.cond(left, s);
                let (both, right_no) = self.cond(right, yes);
                (both, join(no, right_no))
            }
            ExprKind::Binary { op: BinaryOp::Or, left, right } => {
                let (yes, no) = self.cond(left, s);
                let (right_yes, neither) = self.cond(right, no);
                (join(yes, right_yes), neither)
            }
            _ => {
                let s = self.expr(e, s);
                (s.clone(), s)
            }
        }
    }

    fn exprs<'a>(&mut self, exprs: impl IntoIterator<Item = &'a Expr>, s: State) -> State {
        exprs.into_iter().fold(s, |s, e| self.expr(e, s))
    }

    fn expr(&mut self, e: &Expr, s: State) -> State {
        match &e.kind {
            ExprKind::Assign { name, op, value, .. } => {
                let mut s = self.expr(value, s);
                if *op == AssignOp::Assign {
                    self.assign(self.key(name), e.span, &mut s);
                }
                s
            }
            ExprKind::FieldAssign { target, name, op, value } => {
                let s = self.expr(target, s);
                let mut s = self.expr(value, s);
                if *op == AssignOp::Assign && matches!(target.kind, ExprKind::This) {
                    self.assign(self.field_key(name), e.span, &mut s);
                }
                s
            }
            ExprKind::Unary { op: UnaryOp::Not, .. } | ExprKind::Binary { op: BinaryOp::And | BinaryOp::Or, .. } => {
                let (yes, no) = self.cond(e, s);
                join(yes, no)
            }
            ExprKind::Binary { .. } => {
                // `a + b + c + ...` は左に深くなるので、再帰せずにたどる
                let (mut left, mut rights) = (e, Vec::new());
                while let ExprKind::Binary { op, left: l, right } = &left.kind {
                    if matches!(op, BinaryOp::And | BinaryOp::Or) {
                        break;
                    }
                    rights.push(right.as_ref());
                    left = l;
                }
                let s = self.expr(left, s);
                self.exprs(rights.into_iter().rev(), s)
            }
            ExprKind::Ternary { cond, then_expr, else_expr } => {
                let (yes, no) = self.cond(cond, s);
                let yes = self.expr(then_expr, yes);
                join(yes, self.expr(else_expr, no))
            }
            ExprKind::SwitchExpr { selector, arms } => {
                let s = self.expr(selector, s);
                let scope = self.locals.len();
                self.yields.push(None);
                for arm in arms {
                    let entry = self.labels(&arm.labels, s.clone());
                    match &arm.body {
                        SwitchExprBody::Expr(e) => {
                            let done = self.expr(e, entry);
                            if let Some(y) = self.yields.last_mut() {
                                *y = join(y.take(), done);
                            }
                        }
                        SwitchExprBody::Block(stmts) => {
                            self.block(stmts, entry);
                        }
                    }
                }
                self.locals.truncate(scope);
                self.yields.pop().flatten()
            }
            ExprKind::Lambda { params, body, .. } => {
                let outer = (std::mem::take(&mut self.frames), std::mem::take(&mut self.yields));
                let (scope, first) = (self.locals.len(), self.assigned.len());
                self.locals.extend(params.iter().map(|p| plain(p)));
                match body {
                    LambdaBody::Expr(e) => self.expr(e, s.clone()),
                    LambdaBody::Block(stmts) => self.block(stmts, s.clone()),
                };
                self.locals.truncate(scope);
                self.assigned.truncate(first);
                (self.frames, self.yields) = outer;
                s
            }
            ExprKind::ThisCtorCall { args } => {
                // 呼び出した先のコンストラクタで、すべてのフィールドが代入される
                let all: Vec<String> = self.fields.iter().map(|f| format!("this.{f}")).collect();
                self.exprs(args, s).map(|mut set| {
                    set.extend(all);
                    set
                })
            }
            ExprKind::InstanceOf { expr, binding, record_pattern, .. } => {
                let s = self.expr(expr, s);
                self.locals.extend(binding.iter().map(|b| plain(b)));
                if let Some(p) = record_pattern {
                    self.pattern(p);
                }
                s
            }
            ExprKind::Cast { expr: e, .. }
            | ExprKind::Unary { operand: e, .. }
            | ExprKind::UpdatePlace { target: e, .. }
            | ExprKind::FieldAccess { target: e, .. } => self.expr(e, s),
            ExprKind::MethodCall { target, args, .. } => {
                let s = self.exprs(target.as_deref(), s);
                self.exprs(args, s)
            }
            ExprKind::NewObject { class_name, args, .. } => {
                if is_anon_class_name(class_name) {
                    self.enter_class(class_name);
                }
                self.exprs(args, s)
            }
            ExprKind::SuperCtorCall { args } => self.exprs(args, s),
            ExprKind::NewArray { sizes: list, .. } | ExprKind::ArrayLiteral { elements: list, .. } => self.exprs(list, s),
            ExprKind::NewList { init, .. }
            | ExprKind::NewSet { init, .. }
            | ExprKind::NewMap { init, .. }
            | ExprKind::NewStringBuilder { init } => self.exprs(init.as_deref(), s),
            ExprKind::Index { target, index } => self.exprs([target.as_ref(), index.as_ref()], s),
            ExprKind::IndexAssign { target, index, value, .. } => {
                self.exprs([target.as_ref(), index.as_ref(), value.as_ref()], s)
            }
            ExprKind::IntLit(_)
            | ExprKind::LongLit(_)
            | ExprKind::FloatLit(_)
            | ExprKind::DoubleLit(_)
            | ExprKind::CharLit(_)
            | ExprKind::BoolLit(_)
            | ExprKind::StringLit(_)
            | ExprKind::ClassLit(_)
            | ExprKind::NullLit
            | ExprKind::This
            | ExprKind::Super
            | ExprKind::Ident(_)
            | ExprKind::Update { .. }
            | ExprKind::MethodRef { .. } => s,
        }
    }
}
