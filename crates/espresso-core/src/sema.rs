use std::collections::HashMap;

use crate::ast::*;
use crate::bytecode::BuiltinId;
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use crate::types::{ElemType, Type};

#[derive(Debug, Clone)]
pub struct TypedProgram {
    pub functions: Vec<TypedFunction>,
    pub entry_function: u16,
}

#[derive(Debug, Clone)]
pub struct TypedFunction {
    pub name: String,
    pub param_count: u8,
    pub local_count: u16,
    pub return_type: Type,
    pub body: Vec<TypedStmt>,
}

#[derive(Debug, Clone)]
pub struct TypedStmt {
    pub kind: TypedStmtKind,
    pub line: u32,
}

#[derive(Debug, Clone)]
pub enum TypedStmtKind {
    VarDecl {
        slot: u16,
        ty: Type,
        init: Option<TypedExpr>,
    },
    Block(Vec<TypedStmt>),
    ExprStmt(TypedExpr),
    If {
        cond: TypedExpr,
        then_branch: Box<TypedStmt>,
        else_branch: Option<Box<TypedStmt>>,
    },
    While {
        cond: TypedExpr,
        body: Box<TypedStmt>,
    },
    DoWhile {
        body: Box<TypedStmt>,
        cond: TypedExpr,
    },
    For {
        init: Option<Box<TypedStmt>>,
        cond: Option<TypedExpr>,
        update: Option<TypedExpr>,
        body: Box<TypedStmt>,
    },
    ForEach {
        iterable: TypedExpr,
        is_list: bool,
        iter_slot: u16,
        idx_slot: u16,
        item_slot: u16,
        body: Box<TypedStmt>,
    },
    Switch {
        selector: TypedExpr,
        selector_slot: u16,
        arms: Vec<TypedSwitchArm>,
    },
    Break,
    Continue,
    Return(Option<TypedExpr>),
    Empty,
}

#[derive(Debug, Clone)]
pub struct TypedSwitchArm {
    pub labels: Vec<TypedExpr>,
    pub is_arrow: bool,
    pub body: Vec<TypedStmt>,
}

#[derive(Debug, Clone)]
pub struct TypedExpr {
    pub kind: TypedExprKind,
    pub ty: Type,
    pub line: u32,
}

#[derive(Debug, Clone)]
pub enum TypedExprKind {
    IntLit(i32),
    DoubleLit(f64),
    CharLit(char),
    BoolLit(bool),
    StringLit(String),
    NullLit,
    LocalGet(u16),
    IntToDouble(Box<TypedExpr>),
    DoubleToInt(Box<TypedExpr>),
    CharToInt(Box<TypedExpr>),
    IntToChar(Box<TypedExpr>),
    ToString(Box<TypedExpr>),
    Unary {
        op: UnaryOp,
        operand: Box<TypedExpr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<TypedExpr>,
        right: Box<TypedExpr>,
    },
    Assign {
        slot: u16,
        op: AssignOp,
        value: Box<TypedExpr>,
    },
    Update {
        slot: u16,
        op: UpdateOp,
        is_prefix: bool,
    },
    Ternary {
        cond: Box<TypedExpr>,
        then_expr: Box<TypedExpr>,
        else_expr: Box<TypedExpr>,
    },
    CallUser {
        func_id: u16,
        args: Vec<TypedExpr>,
    },
    CallBuiltin {
        builtin: BuiltinId,
        args: Vec<TypedExpr>,
    },
    NewArray {
        elem: ElemType,
        size: Box<TypedExpr>,
    },
    NewArray2D {
        elem: ElemType,
        rows: Box<TypedExpr>,
        cols: Box<TypedExpr>,
    },
    BuildArray(Vec<TypedExpr>),
    BuildList(Vec<TypedExpr>),
    ArrayGet {
        target: Box<TypedExpr>,
        index: Box<TypedExpr>,
    },
    ArraySet {
        target: Box<TypedExpr>,
        index: Box<TypedExpr>,
        op: AssignOp,
        value: Box<TypedExpr>,
    },
    ArrayLen(Box<TypedExpr>),
}

#[derive(Debug, Clone)]
struct FuncSig {
    id: u16,
    params: Vec<Type>,
    return_type: Type,
    is_main_with_args: bool,
}

#[derive(Debug, Clone, Copy)]
struct LocalVar {
    slot: u16,
    ty: Type,
    is_final: bool,
    initialized: bool,
}

pub struct Analyzer {
    functions: HashMap<String, FuncSig>,
    scopes: Vec<HashMap<String, LocalVar>>,
    next_slot: u16,
    max_slot: u16,
    current_return_type: Type,
    loop_depth: u32,
    switch_depth: u32,
    diagnostics: Vec<Diagnostic>,
}

impl Analyzer {
    pub fn new() -> Self {
        Self {
            functions: HashMap::new(),
            scopes: Vec::new(),
            next_slot: 0,
            max_slot: 0,
            current_return_type: Type::Void,
            loop_depth: 0,
            switch_depth: 0,
            diagnostics: Vec::new(),
        }
    }

    pub fn analyze(mut self, program: &Program) -> Result<TypedProgram, Vec<Diagnostic>> {
        // 1. Register all method signatures
        let mut entry_function: Option<u16> = None;

        for (idx, method) in program.methods.iter().enumerate() {
            let func_id = idx as u16;
            let return_type = self.resolve_type_ref(method.return_type, method.span, true, false);
            let mut param_types = Vec::new();
            let mut is_main_with_args = false;

            if method.name == "main"
                && method.params.len() == 1
                && method.params[0].ty
                    == (TypeRef {
                        base: TypeAnn::String,
                        dims: 1,
                        type_arg: None,
                    })
            {
                is_main_with_args = true;
                param_types.push(Type::Array(ElemType::String, 1));
            } else {
                for p in &method.params {
                    param_types.push(self.resolve_type_ref(p.ty, p.span, false, false));
                }
            }

            if self.functions.contains_key(&method.name) {
                self.error(
                    format!(
                        "メソッド '{}' が重複定義されています（Phase 1 ではオーバーロード未対応です）",
                        method.name
                    ),
                    method.span,
                );
            } else {
                self.functions.insert(
                    method.name.clone(),
                    FuncSig {
                        id: func_id,
                        params: param_types,
                        return_type,
                        is_main_with_args,
                    },
                );
            }

            if method.name == "main"
                && return_type == Type::Void
                && (method.params.is_empty() || is_main_with_args)
            {
                entry_function = Some(func_id);
            }
        }

        let entry_id = match entry_function {
            Some(id) => id,
            None => {
                self.error(
                    "エントリポイントとなる 'void main()' または 'public static void main(String[] args)' が見つかりません",
                    Span::new(0, 0, 1, 1),
                );
                return Err(self.diagnostics);
            }
        };

        // 2. Analyze each method body
        let mut typed_functions = Vec::with_capacity(program.methods.len());
        for method in &program.methods {
            let sig = self.functions.get(&method.name).cloned().unwrap();
            let tf = self.analyze_method(method, &sig);
            typed_functions.push(tf);
        }

        if self.diagnostics.is_empty() {
            Ok(TypedProgram {
                functions: typed_functions,
                entry_function: entry_id,
            })
        } else {
            Err(self.diagnostics)
        }
    }

    fn analyze_method(&mut self, method: &MethodDecl, sig: &FuncSig) -> TypedFunction {
        self.scopes.clear();
        self.next_slot = 0;
        self.max_slot = 0;
        self.current_return_type = sig.return_type;
        self.loop_depth = 0;
        self.switch_depth = 0;

        self.push_scope();
        let param_count = if sig.is_main_with_args {
            0
        } else {
            for (p, &ty) in method.params.iter().zip(sig.params.iter()) {
                self.declare_var(&p.name, ty, false, true, p.span);
            }
            method.params.len() as u8
        };

        let mut body = Vec::with_capacity(method.body.len());
        for stmt in &method.body {
            body.push(self.analyze_stmt(stmt));
        }

        self.pop_scope();

        if sig.return_type != Type::Void
            && sig.return_type != Type::Error
            && !stmts_definitely_return(&body)
        {
            self.error(
                format!(
                    "メソッド '{}' は {} 型の値を返す必要がありますが、return 文に到達しない経路があります",
                    method.name, sig.return_type
                ),
                method.span,
            );
        }

        TypedFunction {
            name: method.name.clone(),
            param_count,
            local_count: self.max_slot,
            return_type: sig.return_type,
            body,
        }
    }

    fn analyze_stmt(&mut self, stmt: &Stmt) -> TypedStmt {
        let line = stmt.span.line;
        let kind = match &stmt.kind {
            StmtKind::Empty => TypedStmtKind::Empty,
            StmtKind::Block(stmts) => {
                self.push_scope();
                let mut typed = Vec::with_capacity(stmts.len());
                for s in stmts {
                    typed.push(self.analyze_stmt(s));
                }
                self.pop_scope();
                TypedStmtKind::Block(typed)
            }
            StmtKind::VarDecl {
                is_final,
                ty,
                name,
                init,
            } => {
                let (resolved_ty, typed_init) = if ty.base == TypeAnn::Var && ty.dims == 0 {
                    match init {
                        None => {
                            self.error(
                                format!("var 宣言 '{}' には初期値が必要です", name),
                                stmt.span,
                            );
                            (Type::Error, None)
                        }
                        Some(expr) => {
                            let te = self.analyze_expr(expr);
                            if te.ty == Type::Void {
                                self.error(
                                    format!("void 型の式で var 変数 '{}' を初期化できません", name),
                                    expr.span,
                                );
                                (Type::Error, None)
                            } else if te.ty == Type::Null {
                                self.error(
                                    format!(
                                        "null だけでは var 変数 '{}' の型を推論できません（String 等を明示してください）",
                                        name
                                    ),
                                    expr.span,
                                );
                                (Type::Error, None)
                            } else {
                                (te.ty, Some(te))
                            }
                        }
                    }
                } else {
                    let declared = self.resolve_type_ref(*ty, stmt.span, false, false);
                    let typed_init = init.as_ref().map(|expr| {
                        let te = self.analyze_expr_with_expected(expr, Some(declared));
                        self.coerce_for_assignment(te, declared, expr.span, &format!("変数 '{}'", name))
                    });
                    (declared, typed_init)
                };

                let slot = self.declare_var(
                    name,
                    resolved_ty,
                    *is_final,
                    typed_init.is_some(),
                    stmt.span,
                );
                TypedStmtKind::VarDecl {
                    slot,
                    ty: resolved_ty,
                    init: typed_init,
                }
            }
            StmtKind::ExprStmt(expr) => {
                let te = self.analyze_expr(expr);
                TypedStmtKind::ExprStmt(te)
            }
            StmtKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let tc = self.analyze_condition(cond, "if 文の条件");
                let tt = Box::new(self.analyze_stmt(then_branch));
                let te = else_branch.as_ref().map(|b| Box::new(self.analyze_stmt(b)));
                TypedStmtKind::If {
                    cond: tc,
                    then_branch: tt,
                    else_branch: te,
                }
            }
            StmtKind::While { cond, body } => {
                let tc = self.analyze_condition(cond, "while 文の条件");
                self.loop_depth += 1;
                let tb = Box::new(self.analyze_stmt(body));
                self.loop_depth -= 1;
                TypedStmtKind::While { cond: tc, body: tb }
            }
            StmtKind::DoWhile { body, cond } => {
                self.loop_depth += 1;
                let tb = Box::new(self.analyze_stmt(body));
                self.loop_depth -= 1;
                let tc = self.analyze_condition(cond, "do-while 文の条件");
                TypedStmtKind::DoWhile { body: tb, cond: tc }
            }
            StmtKind::For {
                init,
                cond,
                update,
                body,
            } => {
                self.push_scope();
                let ti = init.as_ref().map(|s| Box::new(self.analyze_stmt(s)));
                let tc = cond.as_ref().map(|c| self.analyze_condition(c, "for 文の条件"));
                let tu = update.as_ref().map(|u| self.analyze_expr(u));
                self.loop_depth += 1;
                let tb = Box::new(self.analyze_stmt(body));
                self.loop_depth -= 1;
                self.pop_scope();
                TypedStmtKind::For {
                    init: ti,
                    cond: tc,
                    update: tu,
                    body: tb,
                }
            }
            StmtKind::ForEach {
                is_final,
                ty,
                name,
                iterable,
                body,
            } => {
                let ti = self.analyze_expr(iterable);
                let (is_list, inferred_elem) = match ti.ty {
                    Type::Array(_, _) => (false, ti.ty.array_element_type().unwrap_or(Type::Error)),
                    Type::List(elem) => (true, elem.to_type()),
                    Type::Error => (false, Type::Error),
                    other => {
                        self.error(
                            format!(
                                "拡張 for 文の対象には配列または List が必要です（実際は {} 型です）",
                                other
                            ),
                            iterable.span,
                        );
                        (false, Type::Error)
                    }
                };

                let item_ty = if ty.base == TypeAnn::Var && ty.dims == 0 {
                    inferred_elem
                } else {
                    let declared = self.resolve_type_ref(*ty, stmt.span, false, false);
                    if !inferred_elem.is_assignable_to(declared) {
                        self.error(
                            format!(
                                "拡張 for 文の変数 '{}'（{} 型）に要素型 {} は代入できません",
                                name, declared, inferred_elem
                            ),
                            stmt.span,
                        );
                    }
                    declared
                };

                let iter_slot = self.next_slot;
                let idx_slot = self.next_slot + 1;
                self.next_slot += 2;
                if self.next_slot > self.max_slot {
                    self.max_slot = self.next_slot;
                }

                self.push_scope();
                let item_slot = self.declare_var(name, item_ty, *is_final, true, stmt.span);
                self.loop_depth += 1;
                let tb = Box::new(self.analyze_stmt(body));
                self.loop_depth -= 1;
                self.pop_scope();
                self.next_slot -= 2;

                TypedStmtKind::ForEach {
                    iterable: ti,
                    is_list,
                    iter_slot,
                    idx_slot,
                    item_slot,
                    body: tb,
                }
            }
            StmtKind::Switch { selector, arms } => {
                let ts = self.analyze_expr(selector);
                let sel_ty = ts.ty;
                if !matches!(sel_ty, Type::Int | Type::Char | Type::String | Type::Error) {
                    self.error(
                        format!(
                            "switch 文の対象には int / char / String 型のみ使用できます（実際は {} 型です）",
                            sel_ty
                        ),
                        selector.span,
                    );
                }

                // Allocate a dedicated hidden slot for the switch selector
                let selector_slot = self.next_slot;
                self.next_slot += 1;
                if self.next_slot > self.max_slot {
                    self.max_slot = self.next_slot;
                }

                self.switch_depth += 1;
                self.push_scope();
                let mut typed_arms = Vec::with_capacity(arms.len());
                let mut has_default = false;
                for arm in arms {
                    if arm.labels.is_empty() {
                        if has_default {
                            self.error("switch 文に default ラベルが重複しています", arm.span);
                        }
                        has_default = true;
                    }
                    let mut typed_labels = Vec::with_capacity(arm.labels.len());
                    for lbl in &arm.labels {
                        let tl = self.analyze_expr(lbl);
                        let tl = self.coerce_for_assignment(tl, sel_ty, lbl.span, "case ラベル");
                        typed_labels.push(tl);
                    }
                    if arm.is_arrow {
                        self.push_scope();
                    }
                    let mut typed_body = Vec::with_capacity(arm.body.len());
                    for s in &arm.body {
                        typed_body.push(self.analyze_stmt(s));
                    }
                    if arm.is_arrow {
                        self.pop_scope();
                    }
                    typed_arms.push(TypedSwitchArm {
                        labels: typed_labels,
                        is_arrow: arm.is_arrow,
                        body: typed_body,
                    });
                }
                self.pop_scope();
                self.switch_depth -= 1;
                self.next_slot -= 1;

                TypedStmtKind::Switch {
                    selector: ts,
                    selector_slot,
                    arms: typed_arms,
                }
            }
            StmtKind::Break => {
                if self.loop_depth == 0 && self.switch_depth == 0 {
                    self.error(
                        "break 文はループまたは switch 文の中でのみ使用できます",
                        stmt.span,
                    );
                }
                TypedStmtKind::Break
            }
            StmtKind::Continue => {
                if self.loop_depth == 0 {
                    self.error("continue 文はループ（for / while / do-while）の中でのみ使用できます", stmt.span);
                }
                TypedStmtKind::Continue
            }
            StmtKind::Return(expr_opt) => match (self.current_return_type, expr_opt) {
                (Type::Void, None) => TypedStmtKind::Return(None),
                (Type::Void, Some(expr)) => {
                    self.error("void 型のメソッドは値を返せません", expr.span);
                    let _ = self.analyze_expr(expr);
                    TypedStmtKind::Return(None)
                }
                (expected, None) => {
                    if expected != Type::Error {
                        self.error(
                            format!("{} 型の戻り値が必要です", expected),
                            stmt.span,
                        );
                    }
                    TypedStmtKind::Return(None)
                }
                (expected, Some(expr)) => {
                    let te = self.analyze_expr(expr);
                    let coerced = self.coerce_for_assignment(te, expected, expr.span, "return 文");
                    TypedStmtKind::Return(Some(coerced))
                }
            },
        };

        TypedStmt { kind, line }
    }

    fn analyze_condition(&mut self, expr: &Expr, context: &str) -> TypedExpr {
        let te = self.analyze_expr(expr);
        if te.ty != Type::Boolean && te.ty != Type::Error {
            self.error(
                format!(
                    "{}は boolean 型である必要があります（実際は {} 型です）",
                    context, te.ty
                ),
                expr.span,
            );
        }
        te
    }

    fn analyze_expr(&mut self, expr: &Expr) -> TypedExpr {
        self.analyze_expr_with_expected(expr, None)
    }

    fn analyze_expr_with_expected(&mut self, expr: &Expr, expected: Option<Type>) -> TypedExpr {
        let line = expr.span.line;
        match &expr.kind {
            ExprKind::IntLit(v) => TypedExpr {
                kind: TypedExprKind::IntLit(*v),
                ty: Type::Int,
                line,
            },
            ExprKind::DoubleLit(v) => TypedExpr {
                kind: TypedExprKind::DoubleLit(*v),
                ty: Type::Double,
                line,
            },
            ExprKind::CharLit(c) => TypedExpr {
                kind: TypedExprKind::CharLit(*c),
                ty: Type::Char,
                line,
            },
            ExprKind::BoolLit(b) => TypedExpr {
                kind: TypedExprKind::BoolLit(*b),
                ty: Type::Boolean,
                line,
            },
            ExprKind::StringLit(s) => TypedExpr {
                kind: TypedExprKind::StringLit(s.clone()),
                ty: Type::String,
                line,
            },
            ExprKind::NullLit => TypedExpr {
                kind: TypedExprKind::NullLit,
                ty: Type::Null,
                line,
            },
            ExprKind::Ident(name) => match self.lookup_var(name) {
                Some(var) => {
                    if !var.initialized {
                        self.error(
                            format!("変数 '{}' は初期化される前に参照されています", name),
                            expr.span,
                        );
                    }
                    TypedExpr {
                        kind: TypedExprKind::LocalGet(var.slot),
                        ty: var.ty,
                        line,
                    }
                }
                None => {
                    self.error(format!("未定義の変数 '{}' です", name), expr.span);
                    TypedExpr {
                        kind: TypedExprKind::NullLit,
                        ty: Type::Error,
                        line,
                    }
                }
            },
            ExprKind::Cast { target_ty, expr: inner } => {
                let target = self.resolve_type_ann(*target_ty, expr.span, false, false);
                let ti = self.analyze_expr(inner);
                if ti.ty == Type::Error || target == Type::Error || ti.ty == target {
                    return ti;
                }
                match (ti.ty, target) {
                    (Type::Int, Type::Double) => promote_to_double(ti),
                    (Type::Double, Type::Int) => TypedExpr {
                        kind: TypedExprKind::DoubleToInt(Box::new(ti)),
                        ty: Type::Int,
                        line,
                    },
                    (Type::Char, Type::Int) => promote_char_to_int(ti),
                    (Type::Char, Type::Double) => promote_to_double(promote_char_to_int(ti)),
                    (Type::Int, Type::Char) => TypedExpr {
                        kind: TypedExprKind::IntToChar(Box::new(ti)),
                        ty: Type::Char,
                        line,
                    },
                    (Type::Double, Type::Char) => {
                        let as_int = TypedExpr {
                            kind: TypedExprKind::DoubleToInt(Box::new(ti)),
                            ty: Type::Int,
                            line,
                        };
                        TypedExpr {
                            kind: TypedExprKind::IntToChar(Box::new(as_int)),
                            ty: Type::Char,
                            line,
                        }
                    }
                    _ => {
                        self.error(
                            format!("{} 型を {} 型にキャストできません", ti.ty, target),
                            expr.span,
                        );
                        TypedExpr {
                            kind: TypedExprKind::NullLit,
                            ty: Type::Error,
                            line,
                        }
                    }
                }
            }
            ExprKind::Unary { op, operand } => {
                let to = self.analyze_expr(operand);
                match op {
                    UnaryOp::Neg | UnaryOp::Pos => {
                        if !to.ty.is_numeric() && to.ty != Type::Error {
                            self.error(
                                format!("単項演算子は数値型（int / double / char）にのみ使用できます（実際は {} 型です）", to.ty),
                                expr.span,
                            );
                        }
                        let to = if to.ty == Type::Char {
                            promote_char_to_int(to)
                        } else {
                            to
                        };
                        let ty = to.ty;
                        TypedExpr {
                            kind: TypedExprKind::Unary {
                                op: *op,
                                operand: Box::new(to),
                            },
                            ty,
                            line,
                        }
                    }
                    UnaryOp::Not => {
                        if to.ty != Type::Boolean && to.ty != Type::Error {
                            self.error(
                                format!("'!' 演算子は boolean 型にのみ使用できます（実際は {} 型です）", to.ty),
                                expr.span,
                            );
                        }
                        TypedExpr {
                            kind: TypedExprKind::Unary {
                                op: UnaryOp::Not,
                                operand: Box::new(to),
                            },
                            ty: Type::Boolean,
                            line,
                        }
                    }
                }
            }
            ExprKind::Update {
                name,
                name_span,
                op,
                is_prefix,
            } => match self.lookup_var(name) {
                Some(var) => {
                    if var.is_final {
                        self.error(
                            format!("final 変数 '{}' の値は変更できません", name),
                            *name_span,
                        );
                    }
                    if !var.initialized {
                        self.error(
                            format!("変数 '{}' は初期化される前に変更されています", name),
                            *name_span,
                        );
                    }
                    if !var.ty.is_numeric() && var.ty != Type::Error {
                        self.error(
                            format!(
                                "'++' / '--' は数値型（int / double）の変数にのみ使用できます（'{}' は {} 型です）",
                                name, var.ty
                            ),
                            expr.span,
                        );
                    }
                    TypedExpr {
                        kind: TypedExprKind::Update {
                            slot: var.slot,
                            op: *op,
                            is_prefix: *is_prefix,
                        },
                        ty: var.ty,
                        line,
                    }
                }
                None => {
                    self.error(format!("未定義の変数 '{}' です", name), *name_span);
                    TypedExpr {
                        kind: TypedExprKind::NullLit,
                        ty: Type::Error,
                        line,
                    }
                }
            },
            ExprKind::Assign {
                name,
                name_span,
                op,
                value,
            } => {
                let tv = self.analyze_expr(value);
                let var = match self.lookup_var_mut(name) {
                    Some(v) => v.clone(),
                    None => {
                        self.error(format!("未定義の変数 '{}' です", name), *name_span);
                        return TypedExpr {
                            kind: TypedExprKind::NullLit,
                            ty: Type::Error,
                            line,
                        };
                    }
                };

                if var.is_final && (var.initialized || *op != AssignOp::Assign) {
                    self.error(
                        format!("final 変数 '{}' に再代入することはできません", name),
                        *name_span,
                    );
                }

                if *op != AssignOp::Assign && !var.initialized {
                    self.error(
                        format!("変数 '{}' は初期化される前に複合代入されています", name),
                        *name_span,
                    );
                }

                let coerced = match op {
                    AssignOp::Assign => {
                        if let Some(v) = self.lookup_var_mut(name) {
                            v.initialized = true;
                        }
                        self.coerce_for_assignment(tv, var.ty, value.span, &format!("変数 '{}'", name))
                    }
                    AssignOp::AddAssign if var.ty == Type::String => {
                        if tv.ty == Type::Void {
                            self.error("void 型の値は文字列に連結できません", value.span);
                            tv
                        } else if tv.ty == Type::String {
                            tv
                        } else {
                            let l = tv.line;
                            TypedExpr {
                                kind: TypedExprKind::ToString(Box::new(tv)),
                                ty: Type::String,
                                line: l,
                            }
                        }
                    }
                    _ => {
                        if !var.ty.is_numeric() && var.ty != Type::Error {
                            self.error(
                                format!(
                                    "複合代入演算子は数値型の変数にのみ使用できます（'{}' は {} 型です）",
                                    name, var.ty
                                ),
                                expr.span,
                            );
                        }
                        self.coerce_for_assignment(tv, var.ty, value.span, &format!("変数 '{}'", name))
                    }
                };

                TypedExpr {
                    kind: TypedExprKind::Assign {
                        slot: var.slot,
                        op: *op,
                        value: Box::new(coerced),
                    },
                    ty: var.ty,
                    line,
                }
            }
            ExprKind::Binary { op, left, right } => self.analyze_binary(*op, left, right, expr.span),
            ExprKind::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                let tc = self.analyze_condition(cond, "三項演算子 '? :' の条件");
                let tt = self.analyze_expr(then_expr);
                let te = self.analyze_expr(else_expr);
                let (result_ty, tt, te) = if tt.ty == Type::Error || te.ty == Type::Error {
                    (Type::Error, tt, te)
                } else if tt.ty == te.ty {
                    (tt.ty, tt, te)
                } else if tt.ty.is_numeric() && te.ty.is_numeric() {
                    let tt = promote_to_double(tt);
                    let te = promote_to_double(te);
                    (Type::Double, tt, te)
                } else if (tt.ty == Type::String && te.ty == Type::Null)
                    || (tt.ty == Type::Null && te.ty == Type::String)
                {
                    (Type::String, tt, te)
                } else {
                    self.error(
                        format!(
                            "三項演算子 '? :' の両分岐の型が一致しません（{} 型 と {} 型）",
                            tt.ty, te.ty
                        ),
                        expr.span,
                    );
                    (Type::Error, tt, te)
                };
                TypedExpr {
                    kind: TypedExprKind::Ternary {
                        cond: Box::new(tc),
                        then_expr: Box::new(tt),
                        else_expr: Box::new(te),
                    },
                    ty: result_ty,
                    line,
                }
            }
            ExprKind::FieldAccess { target, name } => {
                if let ExprKind::Ident(ref q) = target.kind {
                    if q == "Math" && name == "PI" {
                        return TypedExpr {
                            kind: TypedExprKind::DoubleLit(std::f64::consts::PI),
                            ty: Type::Double,
                            line,
                        };
                    }
                    if q == "Math" && name == "E" {
                        return TypedExpr {
                            kind: TypedExprKind::DoubleLit(std::f64::consts::E),
                            ty: Type::Double,
                            line,
                        };
                    }
                }
                let tt = self.analyze_expr(target);
                if tt.ty.is_array() && name == "length" {
                    return TypedExpr {
                        kind: TypedExprKind::ArrayLen(Box::new(tt)),
                        ty: Type::Int,
                        line,
                    };
                }
                if tt.ty != Type::Error {
                    self.error(
                        format!("{} 型にフィールド '.{}' は存在しません", tt.ty, name),
                        expr.span,
                    );
                }
                TypedExpr {
                    kind: TypedExprKind::NullLit,
                    ty: Type::Error,
                    line,
                }
            }
            ExprKind::MethodCall { target, name, args } => {
                self.analyze_method_call(target.as_deref(), name, args, expected, expr.span)
            }
            ExprKind::NewList { elem_ty } => {
                let resolved_elem = if let Some(ann) = elem_ty {
                    self.resolve_elem_type(*ann, expr.span)
                } else if let Some(Type::List(e)) = expected {
                    Some(e)
                } else {
                    self.error(
                        "ArrayList の要素型を推論できません（例: new ArrayList<String>() のように型を指定してください）",
                        expr.span,
                    );
                    None
                };
                let ty = match resolved_elem {
                    Some(e) => Type::List(e),
                    None => Type::Error,
                };
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::ListNew,
                        args: vec![],
                    },
                    ty,
                    line,
                }
            }
            ExprKind::NewArray { elem_ty, sizes } => {
                let elem = match self.resolve_elem_type(*elem_ty, expr.span) {
                    Some(e) => e,
                    None => {
                        return TypedExpr {
                            kind: TypedExprKind::NullLit,
                            ty: Type::Error,
                            line,
                        }
                    }
                };
                match sizes.len() {
                    1 => {
                        let s0 = self.analyze_expr(&sizes[0]);
                        let s0 = self.coerce_for_assignment(s0, Type::Int, sizes[0].span, "配列サイズ");
                        TypedExpr {
                            kind: TypedExprKind::NewArray {
                                elem,
                                size: Box::new(s0),
                            },
                            ty: Type::Array(elem, 1),
                            line,
                        }
                    }
                    2 => {
                        let s0 = self.analyze_expr(&sizes[0]);
                        let s0 = self.coerce_for_assignment(s0, Type::Int, sizes[0].span, "配列の行数");
                        let s1 = self.analyze_expr(&sizes[1]);
                        let s1 = self.coerce_for_assignment(s1, Type::Int, sizes[1].span, "配列の列数");
                        TypedExpr {
                            kind: TypedExprKind::NewArray2D {
                                elem,
                                rows: Box::new(s0),
                                cols: Box::new(s1),
                            },
                            ty: Type::Array(elem, 2),
                            line,
                        }
                    }
                    n => {
                        self.error(
                            format!("Phase 2 では 1次元・2次元配列のみ対応しています（{}次元が指定されました）", n),
                            expr.span,
                        );
                        TypedExpr {
                            kind: TypedExprKind::NullLit,
                            ty: Type::Error,
                            line,
                        }
                    }
                }
            }
            ExprKind::ArrayLiteral { elem_ty, elements } => {
                let arr_ty = if let Some(tr) = elem_ty {
                    self.resolve_type_ref(*tr, expr.span, false, false)
                } else if let Some(exp) = expected {
                    if exp.is_array() {
                        exp
                    } else {
                        self.error(
                            format!("配列リテラルは {} 型に代入できません", exp),
                            expr.span,
                        );
                        Type::Error
                    }
                } else {
                    self.error(
                        "配列リテラルの型を特定できません（例: new int[] { 1, 2, 3 } のように型を指定してください）",
                        expr.span,
                    );
                    Type::Error
                };

                let elem_expected = arr_ty.array_element_type();
                let mut typed_elems = Vec::with_capacity(elements.len());
                for el in elements {
                    let te = self.analyze_expr_with_expected(el, elem_expected);
                    let te = if let Some(et) = elem_expected {
                        self.coerce_for_assignment(te, et, el.span, "配列要素")
                    } else {
                        te
                    };
                    typed_elems.push(te);
                }
                TypedExpr {
                    kind: TypedExprKind::BuildArray(typed_elems),
                    ty: arr_ty,
                    line,
                }
            }
            ExprKind::Index { target, index } => {
                let tt = self.analyze_expr(target);
                let ti = self.analyze_expr(index);
                let ti = self.coerce_for_assignment(ti, Type::Int, index.span, "配列インデックス");
                let elem_ty = match tt.ty.array_element_type() {
                    Some(et) => et,
                    None => {
                        if tt.ty != Type::Error {
                            self.error(
                                format!("{} 型の値には配列インデックス '[]' を使用できません", tt.ty),
                                target.span,
                            );
                        }
                        Type::Error
                    }
                };
                TypedExpr {
                    kind: TypedExprKind::ArrayGet {
                        target: Box::new(tt),
                        index: Box::new(ti),
                    },
                    ty: elem_ty,
                    line,
                }
            }
            ExprKind::IndexAssign {
                target,
                index,
                op,
                value,
            } => {
                let tt = self.analyze_expr(target);
                let ti = self.analyze_expr(index);
                let ti = self.coerce_for_assignment(ti, Type::Int, index.span, "配列インデックス");
                let elem_ty = match tt.ty.array_element_type() {
                    Some(et) => et,
                    None => {
                        if tt.ty != Type::Error {
                            self.error(
                                format!("{} 型の値には配列インデックス代入を使用できません", tt.ty),
                                target.span,
                            );
                        }
                        Type::Error
                    }
                };
                let tv = self.analyze_expr_with_expected(value, Some(elem_ty));
                let coerced = match op {
                    AssignOp::Assign => {
                        self.coerce_for_assignment(tv, elem_ty, value.span, "配列要素への代入")
                    }
                    AssignOp::AddAssign if elem_ty == Type::String => to_string_if_needed(tv),
                    _ => {
                        if !elem_ty.is_numeric() && elem_ty != Type::Error {
                            self.error(
                                format!("複合代入は数値型の配列要素にのみ使用できます（{} 型）", elem_ty),
                                expr.span,
                            );
                        }
                        self.coerce_for_assignment(tv, elem_ty, value.span, "配列要素への複合代入")
                    }
                };
                TypedExpr {
                    kind: TypedExprKind::ArraySet {
                        target: Box::new(tt),
                        index: Box::new(ti),
                        op: *op,
                        value: Box::new(coerced),
                    },
                    ty: elem_ty,
                    line,
                }
            }
        }
    }

    fn analyze_binary(&mut self, op: BinaryOp, left: &Expr, right: &Expr, span: Span) -> TypedExpr {
        let line = span.line;
        let tl = self.analyze_expr(left);
        let tr = self.analyze_expr(right);

        if tl.ty == Type::Error || tr.ty == Type::Error {
            let res_ty = match op {
                BinaryOp::Eq
                | BinaryOp::Ne
                | BinaryOp::Lt
                | BinaryOp::Le
                | BinaryOp::Gt
                | BinaryOp::Ge
                | BinaryOp::And
                | BinaryOp::Or => Type::Boolean,
                _ => Type::Error,
            };
            return TypedExpr {
                kind: TypedExprKind::Binary {
                    op,
                    left: Box::new(tl),
                    right: Box::new(tr),
                },
                ty: res_ty,
                line,
            };
        }

        match op {
            BinaryOp::Add => {
                if tl.ty == Type::String || tr.ty == Type::String {
                    if tl.ty == Type::Void || tr.ty == Type::Void {
                        self.error("void 型の値は文字列結合できません", span);
                        return TypedExpr {
                            kind: TypedExprKind::NullLit,
                            ty: Type::Error,
                            line,
                        };
                    }
                    let tl = to_string_if_needed(tl);
                    let tr = to_string_if_needed(tr);
                    TypedExpr {
                        kind: TypedExprKind::Binary {
                            op: BinaryOp::Add,
                            left: Box::new(tl),
                            right: Box::new(tr),
                        },
                        ty: Type::String,
                        line,
                    }
                } else if tl.ty.is_numeric() && tr.ty.is_numeric() {
                    let (ty, tl, tr) = unify_numeric(tl, tr);
                    TypedExpr {
                        kind: TypedExprKind::Binary {
                            op,
                            left: Box::new(tl),
                            right: Box::new(tr),
                        },
                        ty,
                        line,
                    }
                } else {
                    self.error(
                        format!(
                            "'+' 演算子は {} 型と {} 型の間では使用できません",
                            tl.ty, tr.ty
                        ),
                        span,
                    );
                    TypedExpr {
                        kind: TypedExprKind::NullLit,
                        ty: Type::Error,
                        line,
                    }
                }
            }
            BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => {
                if tl.ty.is_numeric() && tr.ty.is_numeric() {
                    let (ty, tl, tr) = unify_numeric(tl, tr);
                    TypedExpr {
                        kind: TypedExprKind::Binary {
                            op,
                            left: Box::new(tl),
                            right: Box::new(tr),
                        },
                        ty,
                        line,
                    }
                } else {
                    self.error(
                        format!(
                            "算術演算子は数値型（int / double）同士でのみ使用できます（{} 型 と {} 型）",
                            tl.ty, tr.ty
                        ),
                        span,
                    );
                    TypedExpr {
                        kind: TypedExprKind::NullLit,
                        ty: Type::Error,
                        line,
                    }
                }
            }
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                if tl.ty.is_numeric() && tr.ty.is_numeric() {
                    let (_, tl, tr) = unify_numeric(tl, tr);
                    TypedExpr {
                        kind: TypedExprKind::Binary {
                            op,
                            left: Box::new(tl),
                            right: Box::new(tr),
                        },
                        ty: Type::Boolean,
                        line,
                    }
                } else {
                    self.error(
                        format!(
                            "大小比較演算子は数値型（int / double）同士でのみ使用できます（{} 型 と {} 型）",
                            tl.ty, tr.ty
                        ),
                        span,
                    );
                    TypedExpr {
                        kind: TypedExprKind::NullLit,
                        ty: Type::Boolean,
                        line,
                    }
                }
            }
            BinaryOp::Eq | BinaryOp::Ne => {
                if tl.ty.is_numeric() && tr.ty.is_numeric() {
                    let (_, tl, tr) = unify_numeric(tl, tr);
                    TypedExpr {
                        kind: TypedExprKind::Binary {
                            op,
                            left: Box::new(tl),
                            right: Box::new(tr),
                        },
                        ty: Type::Boolean,
                        line,
                    }
                } else if tl.ty == tr.ty
                    || (tl.ty == Type::String && tr.ty == Type::Null)
                    || (tl.ty == Type::Null && tr.ty == Type::String)
                {
                    TypedExpr {
                        kind: TypedExprKind::Binary {
                            op,
                            left: Box::new(tl),
                            right: Box::new(tr),
                        },
                        ty: Type::Boolean,
                        line,
                    }
                } else {
                    self.error(
                        format!("{} 型と {} 型は比較できません", tl.ty, tr.ty),
                        span,
                    );
                    TypedExpr {
                        kind: TypedExprKind::NullLit,
                        ty: Type::Boolean,
                        line,
                    }
                }
            }
            BinaryOp::And | BinaryOp::Or => {
                if tl.ty != Type::Boolean || tr.ty != Type::Boolean {
                    self.error(
                        format!(
                            "論理演算子 '&&' / '||' は boolean 型同士でのみ使用できます（{} 型 と {} 型）",
                            tl.ty, tr.ty
                        ),
                        span,
                    );
                }
                TypedExpr {
                    kind: TypedExprKind::Binary {
                        op,
                        left: Box::new(tl),
                        right: Box::new(tr),
                    },
                    ty: Type::Boolean,
                    line,
                }
            }
        }
    }

    fn analyze_method_call(
        &mut self,
        target: Option<&Expr>,
        name: &str,
        args: &[Expr],
        expected: Option<Type>,
        span: Span,
    ) -> TypedExpr {
        let line = span.line;

        // Check `System.out.println` / `System.out.print`
        if let Some(Expr {
            kind:
                ExprKind::FieldAccess {
                    target: inner,
                    name: field,
                },
            ..
        }) = target
        {
            if let ExprKind::Ident(ref root) = inner.kind {
                if root == "System" && field == "out" {
                    let typed_args: Vec<TypedExpr> = args.iter().map(|a| self.analyze_expr(a)).collect();
                    return self.analyze_io_print_like("System.out", name, typed_args, args, span);
                }
            }
        }

        // Static / qualified calls: IO.*, Integer.*, Double.*, Math.*, Arrays.*, List.of(...)
        if let Some(Expr {
            kind: ExprKind::Ident(q),
            ..
        }) = target
        {
            if q == "List" && name == "of" {
                return self.analyze_list_of(args, expected, span);
            }
            if matches!(q.as_str(), "IO" | "Integer" | "Double" | "Math" | "Arrays") {
                let typed_args: Vec<TypedExpr> = args.iter().map(|a| self.analyze_expr(a)).collect();
                return self.analyze_static_builtin(q, name, typed_args, args, span);
            }
        }

        if let Some(target_expr) = target {
            let tt = self.analyze_expr(target_expr);
            let typed_args: Vec<TypedExpr> = args.iter().map(|a| self.analyze_expr(a)).collect();
            if tt.ty == Type::String {
                return self.analyze_string_method(tt, name, typed_args, args, span);
            }
            if let Type::List(elem) = tt.ty {
                return self.analyze_list_method(tt, elem, name, typed_args, args, span);
            }
            if tt.ty != Type::Error {
                self.error(
                    format!("{} 型にメソッド '.{}' は存在しません", tt.ty, name),
                    span,
                );
            }
            return TypedExpr {
                kind: TypedExprKind::NullLit,
                ty: Type::Error,
                line,
            };
        }

        // User-defined method call
        let typed_args: Vec<TypedExpr> = args.iter().map(|a| self.analyze_expr(a)).collect();
        self.analyze_user_call(name, typed_args, args, span)
    }

    fn analyze_list_of(&mut self, args: &[Expr], expected: Option<Type>, span: Span) -> TypedExpr {
        let line = span.line;
        if args.is_empty() {
            let ty = match expected {
                Some(Type::List(e)) => Type::List(e),
                _ => {
                    self.error(
                        "空の List.of() は型を推論できません（List<String> list = List.of(); のように型を明示してください）",
                        span,
                    );
                    Type::Error
                }
            };
            return TypedExpr {
                kind: TypedExprKind::BuildList(vec![]),
                ty,
                line,
            };
        }

        let elem_expected = match expected {
            Some(Type::List(e)) => Some(e.to_type()),
            _ => None,
        };
        let mut typed_args = Vec::with_capacity(args.len());
        let first = self.analyze_expr_with_expected(&args[0], elem_expected);
        let inferred_ty = elem_expected.unwrap_or(first.ty);
        let elem = match inferred_ty {
            Type::Int => Some(ElemType::Int),
            Type::Double => Some(ElemType::Double),
            Type::Char => Some(ElemType::Char),
            Type::Boolean => Some(ElemType::Boolean),
            Type::String => Some(ElemType::String),
            Type::Error => None,
            other => {
                self.error(
                    format!("List.of の要素型 '{}' はサポートされていません", other),
                    args[0].span,
                );
                None
            }
        };
        let first = self.coerce_for_assignment(first, inferred_ty, args[0].span, "List.of の要素");
        typed_args.push(first);
        for a in &args[1..] {
            let ta = self.analyze_expr_with_expected(a, Some(inferred_ty));
            let ta = self.coerce_for_assignment(ta, inferred_ty, a.span, "List.of の要素");
            typed_args.push(ta);
        }
        let ty = match elem {
            Some(e) => Type::List(e),
            None => Type::Error,
        };
        TypedExpr {
            kind: TypedExprKind::BuildList(typed_args),
            ty,
            line,
        }
    }

    fn analyze_list_method(
        &mut self,
        receiver: TypedExpr,
        elem: ElemType,
        name: &str,
        typed_args: Vec<TypedExpr>,
        raw_args: &[Expr],
        span: Span,
    ) -> TypedExpr {
        let line = span.line;
        let elem_ty = elem.to_type();
        match name {
            "add" => match typed_args.len() {
                1 => {
                    let val = self.coerce_for_assignment(
                        typed_args.into_iter().next().unwrap(),
                        elem_ty,
                        raw_args[0].span,
                        "List.add の引数",
                    );
                    TypedExpr {
                        kind: TypedExprKind::CallBuiltin {
                            builtin: BuiltinId::ListAdd,
                            args: vec![receiver, val],
                        },
                        ty: Type::Boolean,
                        line,
                    }
                }
                2 => {
                    let mut it = typed_args.into_iter();
                    let idx = self.coerce_for_assignment(
                        it.next().unwrap(),
                        Type::Int,
                        raw_args[0].span,
                        "List.add のインデックス",
                    );
                    let val = self.coerce_for_assignment(
                        it.next().unwrap(),
                        elem_ty,
                        raw_args[1].span,
                        "List.add の要素",
                    );
                    TypedExpr {
                        kind: TypedExprKind::CallBuiltin {
                            builtin: BuiltinId::ListAddAt,
                            args: vec![receiver, idx, val],
                        },
                        ty: Type::Void,
                        line,
                    }
                }
                _ => {
                    self.error("List.add の引数は 1個または 2個である必要があります", span);
                    TypedExpr { kind: TypedExprKind::NullLit, ty: Type::Error, line }
                }
            },
            "get" => {
                if typed_args.len() != 1 {
                    self.error("List.get の引数は 1個（int）である必要があります", span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: elem_ty, line };
                }
                let idx = self.coerce_for_assignment(
                    typed_args.into_iter().next().unwrap(),
                    Type::Int,
                    raw_args[0].span,
                    "List.get の引数",
                );
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::ListGet,
                        args: vec![receiver, idx],
                    },
                    ty: elem_ty,
                    line,
                }
            }
            "set" => {
                if typed_args.len() != 2 {
                    self.error("List.set の引数は 2個（index, value）である必要があります", span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: elem_ty, line };
                }
                let mut it = typed_args.into_iter();
                let idx = self.coerce_for_assignment(
                    it.next().unwrap(),
                    Type::Int,
                    raw_args[0].span,
                    "List.set のインデックス",
                );
                let val = self.coerce_for_assignment(
                    it.next().unwrap(),
                    elem_ty,
                    raw_args[1].span,
                    "List.set の値",
                );
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::ListSet,
                        args: vec![receiver, idx, val],
                    },
                    ty: elem_ty,
                    line,
                }
            }
            "remove" => {
                if typed_args.len() != 1 {
                    self.error("List.remove の引数は 1個（int）である必要があります", span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: elem_ty, line };
                }
                let idx = self.coerce_for_assignment(
                    typed_args.into_iter().next().unwrap(),
                    Type::Int,
                    raw_args[0].span,
                    "List.remove のインデックス",
                );
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::ListRemove,
                        args: vec![receiver, idx],
                    },
                    ty: elem_ty,
                    line,
                }
            }
            "size" => {
                if !typed_args.is_empty() {
                    self.error("List.size() は引数をとりません", span);
                }
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::ListSize,
                        args: vec![receiver],
                    },
                    ty: Type::Int,
                    line,
                }
            }
            "isEmpty" => {
                if !typed_args.is_empty() {
                    self.error("List.isEmpty() は引数をとりません", span);
                }
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::ListIsEmpty,
                        args: vec![receiver],
                    },
                    ty: Type::Boolean,
                    line,
                }
            }
            "contains" => {
                if typed_args.len() != 1 {
                    self.error("List.contains の引数は 1個である必要があります", span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: Type::Boolean, line };
                }
                let val = self.coerce_for_assignment(
                    typed_args.into_iter().next().unwrap(),
                    elem_ty,
                    raw_args[0].span,
                    "List.contains の引数",
                );
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::ListContains,
                        args: vec![receiver, val],
                    },
                    ty: Type::Boolean,
                    line,
                }
            }
            "clear" => {
                if !typed_args.is_empty() {
                    self.error("List.clear() は引数をとりません", span);
                }
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::ListClear,
                        args: vec![receiver],
                    },
                    ty: Type::Void,
                    line,
                }
            }
            _ => {
                self.error(format!("List 型にメソッド '.{}' は存在しません", name), span);
                TypedExpr { kind: TypedExprKind::NullLit, ty: Type::Error, line }
            }
        }
    }

    fn analyze_string_method(
        &mut self,
        receiver: TypedExpr,
        name: &str,
        typed_args: Vec<TypedExpr>,
        raw_args: &[Expr],
        span: Span,
    ) -> TypedExpr {
        let line = span.line;
        match name {
            "length" => {
                if !typed_args.is_empty() {
                    self.error("String.length() は引数をとりません", span);
                }
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::StrLength,
                        args: vec![receiver],
                    },
                    ty: Type::Int,
                    line,
                }
            }
            "isEmpty" => {
                if !typed_args.is_empty() {
                    self.error("String.isEmpty() は引数をとりません", span);
                }
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::StrIsEmpty,
                        args: vec![receiver],
                    },
                    ty: Type::Boolean,
                    line,
                }
            }
            "toUpperCase" => {
                if !typed_args.is_empty() {
                    self.error("String.toUpperCase() は引数をとりません", span);
                }
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::StrToUpperCase,
                        args: vec![receiver],
                    },
                    ty: Type::String,
                    line,
                }
            }
            "toLowerCase" => {
                if !typed_args.is_empty() {
                    self.error("String.toLowerCase() は引数をとりません", span);
                }
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::StrToLowerCase,
                        args: vec![receiver],
                    },
                    ty: Type::String,
                    line,
                }
            }
            "trim" => {
                if !typed_args.is_empty() {
                    self.error("String.trim() は引数をとりません", span);
                }
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::StrTrim,
                        args: vec![receiver],
                    },
                    ty: Type::String,
                    line,
                }
            }
            "charAt" => {
                if typed_args.len() != 1 {
                    self.error("String.charAt の引数は 1個（int）である必要があります", span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: Type::Char, line };
                }
                let idx = self.coerce_for_assignment(
                    typed_args.into_iter().next().unwrap(),
                    Type::Int,
                    raw_args[0].span,
                    "String.charAt の引数",
                );
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::StrCharAt,
                        args: vec![receiver, idx],
                    },
                    ty: Type::Char,
                    line,
                }
            }
            "substring" => match typed_args.len() {
                1 => {
                    let a0 = self.coerce_for_assignment(
                        typed_args.into_iter().next().unwrap(),
                        Type::Int,
                        raw_args[0].span,
                        "String.substring の開始位置",
                    );
                    TypedExpr {
                        kind: TypedExprKind::CallBuiltin {
                            builtin: BuiltinId::StrSubstring1,
                            args: vec![receiver, a0],
                        },
                        ty: Type::String,
                        line,
                    }
                }
                2 => {
                    let mut it = typed_args.into_iter();
                    let a0 = self.coerce_for_assignment(
                        it.next().unwrap(),
                        Type::Int,
                        raw_args[0].span,
                        "String.substring の開始位置",
                    );
                    let a1 = self.coerce_for_assignment(
                        it.next().unwrap(),
                        Type::Int,
                        raw_args[1].span,
                        "String.substring の終了位置",
                    );
                    TypedExpr {
                        kind: TypedExprKind::CallBuiltin {
                            builtin: BuiltinId::StrSubstring2,
                            args: vec![receiver, a0, a1],
                        },
                        ty: Type::String,
                        line,
                    }
                }
                _ => {
                    self.error("String.substring の引数は 1個または 2個である必要があります", span);
                    TypedExpr { kind: TypedExprKind::NullLit, ty: Type::String, line }
                }
            },
            "equals" | "equalsIgnoreCase" | "contains" => {
                if typed_args.len() != 1 {
                    self.error(format!("String.{} の引数は 1個（String）である必要があります", name), span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: Type::Boolean, line };
                }
                let other = self.coerce_for_assignment(
                    typed_args.into_iter().next().unwrap(),
                    Type::String,
                    raw_args[0].span,
                    &format!("String.{} の引数", name),
                );
                let builtin = match name {
                    "equals" => BuiltinId::StrEquals,
                    "equalsIgnoreCase" => BuiltinId::StrEqualsIgnoreCase,
                    "contains" => BuiltinId::StrContains,
                    _ => unreachable!(),
                };
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin,
                        args: vec![receiver, other],
                    },
                    ty: Type::Boolean,
                    line,
                }
            }
            "indexOf" => {
                if typed_args.len() != 1 {
                    self.error("String.indexOf の引数は 1個（String または char）である必要があります", span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: Type::Int, line };
                }
                let arg = typed_args.into_iter().next().unwrap();
                let arg = if arg.ty == Type::Char {
                    to_string_if_needed(arg)
                } else {
                    self.coerce_for_assignment(arg, Type::String, raw_args[0].span, "String.indexOf の引数")
                };
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::StrIndexOf,
                        args: vec![receiver, arg],
                    },
                    ty: Type::Int,
                    line,
                }
            }
            "replace" => {
                if typed_args.len() != 2 {
                    self.error("String.replace の引数は 2個である必要があります", span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: Type::String, line };
                }
                let mut it = typed_args.into_iter();
                let a0 = it.next().unwrap();
                let a1 = it.next().unwrap();
                let a0 = if a0.ty == Type::Char {
                    to_string_if_needed(a0)
                } else {
                    self.coerce_for_assignment(a0, Type::String, raw_args[0].span, "String.replace の第1引数")
                };
                let a1 = if a1.ty == Type::Char {
                    to_string_if_needed(a1)
                } else {
                    self.coerce_for_assignment(a1, Type::String, raw_args[1].span, "String.replace の第2引数")
                };
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::StrReplace,
                        args: vec![receiver, a0, a1],
                    },
                    ty: Type::String,
                    line,
                }
            }
            "split" => {
                if typed_args.len() != 1 {
                    self.error("String.split の引数は 1個（String）である必要があります", span);
                    return TypedExpr {
                        kind: TypedExprKind::NullLit,
                        ty: Type::Array(ElemType::String, 1),
                        line,
                    };
                }
                let sep = self.coerce_for_assignment(
                    typed_args.into_iter().next().unwrap(),
                    Type::String,
                    raw_args[0].span,
                    "String.split の引数",
                );
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::StrSplit,
                        args: vec![receiver, sep],
                    },
                    ty: Type::Array(ElemType::String, 1),
                    line,
                }
            }
            _ => {
                self.error(format!("String 型にメソッド '.{}' は存在しません", name), span);
                TypedExpr {
                    kind: TypedExprKind::NullLit,
                    ty: Type::Error,
                    line,
                }
            }
        }
    }

    fn analyze_io_print_like(
        &mut self,
        prefix: &str,
        name: &str,
        typed_args: Vec<TypedExpr>,
        raw_args: &[Expr],
        span: Span,
    ) -> TypedExpr {
        let line = span.line;
        match name {
            "println" => match typed_args.len() {
                0 => TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::IoPrintlnEmpty,
                        args: vec![],
                    },
                    ty: Type::Void,
                    line,
                },
                1 => {
                    let arg = typed_args.into_iter().next().unwrap();
                    if arg.ty == Type::Void {
                        self.error(
                            format!("{}.println の引数に void 型の式は渡せません", prefix),
                            raw_args[0].span,
                        );
                    }
                    TypedExpr {
                        kind: TypedExprKind::CallBuiltin {
                            builtin: BuiltinId::IoPrintln,
                            args: vec![arg],
                        },
                        ty: Type::Void,
                        line,
                    }
                }
                _ => {
                    self.error(
                        format!(
                            "{}.println の引数は 0個または 1個である必要があります（{}個渡されました）",
                            prefix,
                            typed_args.len()
                        ),
                        span,
                    );
                    TypedExpr {
                        kind: TypedExprKind::NullLit,
                        ty: Type::Void,
                        line,
                    }
                }
            },
            "print" => {
                if typed_args.len() != 1 {
                    self.error(
                        format!(
                            "{}.print の引数は 1個である必要があります（{}個渡されました）",
                            prefix,
                            typed_args.len()
                        ),
                        span,
                    );
                    return TypedExpr {
                        kind: TypedExprKind::NullLit,
                        ty: Type::Void,
                        line,
                    };
                }
                let arg = typed_args.into_iter().next().unwrap();
                if arg.ty == Type::Void {
                    self.error(
                        format!("{}.print の引数に void 型の式は渡せません", prefix),
                        raw_args[0].span,
                    );
                }
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::IoPrint,
                        args: vec![arg],
                    },
                    ty: Type::Void,
                    line,
                }
            }
            _ => {
                self.error(
                    format!("未対応のメソッド呼び出し '{}.{}' です", prefix, name),
                    span,
                );
                TypedExpr {
                    kind: TypedExprKind::NullLit,
                    ty: Type::Error,
                    line,
                }
            }
        }
    }

    fn analyze_static_builtin(
        &mut self,
        q: &str,
        name: &str,
        typed_args: Vec<TypedExpr>,
        args: &[Expr],
        span: Span,
    ) -> TypedExpr {
        let line = span.line;
        match (q, name) {
            ("IO", "println") | ("IO", "print") => {
                self.analyze_io_print_like("IO", name, typed_args, args, span)
            }
            ("IO", "readln") => match typed_args.len() {
                0 => TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::IoReadln,
                        args: vec![],
                    },
                    ty: Type::String,
                    line,
                },
                1 => {
                    let arg = typed_args.into_iter().next().unwrap();
                    let coerced = self.coerce_for_assignment(
                        arg,
                        Type::String,
                        args[0].span,
                        "IO.readln のプロンプト引数",
                    );
                    TypedExpr {
                        kind: TypedExprKind::CallBuiltin {
                            builtin: BuiltinId::IoReadlnPrompt,
                            args: vec![coerced],
                        },
                        ty: Type::String,
                        line,
                    }
                }
                _ => {
                    self.error(
                        format!(
                            "IO.readln の引数は 0個または 1個である必要があります（{}個渡されました）",
                            typed_args.len()
                        ),
                        span,
                    );
                    TypedExpr {
                        kind: TypedExprKind::NullLit,
                        ty: Type::String,
                        line,
                    }
                }
            },
            ("Integer", "parseInt") => {
                if typed_args.len() != 1 {
                    self.error(
                        format!(
                            "Integer.parseInt の引数は 1個である必要があります（{}個渡されました）",
                            typed_args.len()
                        ),
                        span,
                    );
                    return TypedExpr {
                        kind: TypedExprKind::NullLit,
                        ty: Type::Int,
                        line,
                    };
                }
                let arg = typed_args.into_iter().next().unwrap();
                let coerced = self.coerce_for_assignment(
                    arg,
                    Type::String,
                    args[0].span,
                    "Integer.parseInt の引数",
                );
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::IntegerParseInt,
                        args: vec![coerced],
                    },
                    ty: Type::Int,
                    line,
                }
            }
            ("Double", "parseDouble") => {
                if typed_args.len() != 1 {
                    self.error(
                        format!(
                            "Double.parseDouble の引数は 1個である必要があります（{}個渡されました）",
                            typed_args.len()
                        ),
                        span,
                    );
                    return TypedExpr {
                        kind: TypedExprKind::NullLit,
                        ty: Type::Double,
                        line,
                    };
                }
                let arg = typed_args.into_iter().next().unwrap();
                let coerced = self.coerce_for_assignment(
                    arg,
                    Type::String,
                    args[0].span,
                    "Double.parseDouble の引数",
                );
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::DoubleParseDouble,
                        args: vec![coerced],
                    },
                    ty: Type::Double,
                    line,
                }
            }
            ("Math", "abs") => {
                if typed_args.len() != 1 {
                    self.error("Math.abs の引数は 1個である必要があります", span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: Type::Error, line };
                }
                let arg = typed_args.into_iter().next().unwrap();
                if arg.ty == Type::Double {
                    TypedExpr {
                        kind: TypedExprKind::CallBuiltin {
                            builtin: BuiltinId::MathAbsDouble,
                            args: vec![arg],
                        },
                        ty: Type::Double,
                        line,
                    }
                } else {
                    let arg = self.coerce_for_assignment(arg, Type::Int, args[0].span, "Math.abs の引数");
                    TypedExpr {
                        kind: TypedExprKind::CallBuiltin {
                            builtin: BuiltinId::MathAbsInt,
                            args: vec![arg],
                        },
                        ty: Type::Int,
                        line,
                    }
                }
            }
            ("Math", "max" | "min") => {
                if typed_args.len() != 2 {
                    self.error(format!("Math.{} の引数は 2個である必要があります", name), span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: Type::Error, line };
                }
                let mut it = typed_args.into_iter();
                let a = it.next().unwrap();
                let b = it.next().unwrap();
                if !a.ty.is_numeric() || !b.ty.is_numeric() {
                    if a.ty != Type::Error && b.ty != Type::Error {
                        self.error(format!("Math.{} の引数は数値型である必要があります", name), span);
                    }
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: Type::Error, line };
                }
                let (ty, a, b) = unify_numeric(a, b);
                let builtin = match (name, ty) {
                    ("max", Type::Double) => BuiltinId::MathMaxDouble,
                    ("max", _) => BuiltinId::MathMaxInt,
                    ("min", Type::Double) => BuiltinId::MathMinDouble,
                    _ => BuiltinId::MathMinInt,
                };
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin,
                        args: vec![a, b],
                    },
                    ty,
                    line,
                }
            }
            ("Math", "sqrt" | "floor" | "ceil" | "round") => {
                if typed_args.len() != 1 {
                    self.error(format!("Math.{} の引数は 1個である必要があります", name), span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: Type::Error, line };
                }
                let arg = typed_args.into_iter().next().unwrap();
                let coerced = self.coerce_for_assignment(arg, Type::Double, args[0].span, &format!("Math.{} の引数", name));
                let (builtin, ret_ty) = match name {
                    "sqrt" => (BuiltinId::MathSqrt, Type::Double),
                    "floor" => (BuiltinId::MathFloor, Type::Double),
                    "ceil" => (BuiltinId::MathCeil, Type::Double),
                    "round" => (BuiltinId::MathRound, Type::Int),
                    _ => unreachable!(),
                };
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin,
                        args: vec![coerced],
                    },
                    ty: ret_ty,
                    line,
                }
            }
            ("Math", "pow") => {
                if typed_args.len() != 2 {
                    self.error("Math.pow の引数は 2個である必要があります", span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: Type::Error, line };
                }
                let mut it = typed_args.into_iter();
                let a = self.coerce_for_assignment(it.next().unwrap(), Type::Double, args[0].span, "Math.pow の第1引数");
                let b = self.coerce_for_assignment(it.next().unwrap(), Type::Double, args[1].span, "Math.pow の第2引数");
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::MathPow,
                        args: vec![a, b],
                    },
                    ty: Type::Double,
                    line,
                }
            }
            ("Math", "random") => {
                if !typed_args.is_empty() {
                    self.error("Math.random は引数をとりません", span);
                }
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::MathRandom,
                        args: vec![],
                    },
                    ty: Type::Double,
                    line,
                }
            }
            ("Arrays", "toString") => {
                if typed_args.len() != 1 {
                    self.error("Arrays.toString の引数は 1個である必要があります", span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: Type::String, line };
                }
                let arg = typed_args.into_iter().next().unwrap();
                if !arg.ty.is_array() && arg.ty != Type::Null && arg.ty != Type::Error {
                    self.error(
                        format!("Arrays.toString には配列を渡す必要があります（実際は {} 型です）", arg.ty),
                        args[0].span,
                    );
                }
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::ArraysToString,
                        args: vec![arg],
                    },
                    ty: Type::String,
                    line,
                }
            }
            ("Arrays", "deepToString") => {
                if typed_args.len() != 1 {
                    self.error("Arrays.deepToString の引数は 1個である必要があります", span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: Type::String, line };
                }
                let arg = typed_args.into_iter().next().unwrap();
                if !arg.ty.is_array() && arg.ty != Type::Null && arg.ty != Type::Error {
                    self.error(
                        format!("Arrays.deepToString には配列を渡す必要があります（実際は {} 型です）", arg.ty),
                        args[0].span,
                    );
                }
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::ArraysDeepToString,
                        args: vec![arg],
                    },
                    ty: Type::String,
                    line,
                }
            }
            ("Arrays", "sort") => {
                if typed_args.len() != 1 {
                    self.error("Arrays.sort の引数は 1個である必要があります", span);
                    return TypedExpr { kind: TypedExprKind::NullLit, ty: Type::Void, line };
                }
                let arg = typed_args.into_iter().next().unwrap();
                match arg.ty {
                    Type::Array(ElemType::Int | ElemType::Double | ElemType::Char | ElemType::String, 1)
                    | Type::Error => {}
                    _ => {
                        self.error(
                            format!("Arrays.sort は 1次元配列（int[] / double[] / char[] / String[]）に対応しています（実際は {} 型です）", arg.ty),
                            args[0].span,
                        );
                    }
                }
                TypedExpr {
                    kind: TypedExprKind::CallBuiltin {
                        builtin: BuiltinId::ArraysSort,
                        args: vec![arg],
                    },
                    ty: Type::Void,
                    line,
                }
            }
            _ => {
                self.error(
                    format!("未対応のメソッド呼び出し '{}.{}' です", q, name),
                    span,
                );
                TypedExpr {
                    kind: TypedExprKind::NullLit,
                    ty: Type::Error,
                    line,
                }
            }
        }
    }

    fn analyze_user_call(
        &mut self,
        name: &str,
        typed_args: Vec<TypedExpr>,
        args: &[Expr],
        span: Span,
    ) -> TypedExpr {
        let line = span.line;
        let sig = match self.functions.get(name).cloned() {
            Some(s) => s,
            None => {
                self.error(format!("未定義のメソッド '{}' です", name), span);
                return TypedExpr {
                    kind: TypedExprKind::NullLit,
                    ty: Type::Error,
                    line,
                };
            }
        };

        let expected_count = if sig.is_main_with_args {
            0
        } else {
            sig.params.len()
        };

        if typed_args.len() != expected_count {
            self.error(
                format!(
                    "メソッド '{}' は {}個の引数を必要としますが、{}個渡されました",
                    name,
                    expected_count,
                    typed_args.len()
                ),
                span,
            );
            return TypedExpr {
                kind: TypedExprKind::NullLit,
                ty: sig.return_type,
                line,
            };
        }

        let mut checked_args = Vec::with_capacity(typed_args.len());
        for ((arg, &expected_ty), raw_arg) in typed_args
            .into_iter()
            .zip(sig.params.iter())
            .zip(args.iter())
        {
            let coerced = self.coerce_for_assignment(
                arg,
                expected_ty,
                raw_arg.span,
                &format!("メソッド '{}' の引数", name),
            );
            checked_args.push(coerced);
        }

        TypedExpr {
            kind: TypedExprKind::CallUser {
                func_id: sig.id,
                args: checked_args,
            },
            ty: sig.return_type,
            line,
        }
    }

    fn coerce_for_assignment(
        &mut self,
        expr: TypedExpr,
        target: Type,
        span: Span,
        context: &str,
    ) -> TypedExpr {
        if expr.ty == Type::Error || target == Type::Error {
            return expr;
        }
        if expr.ty == target {
            return expr;
        }
        if expr.ty == Type::Int && target == Type::Double {
            return promote_to_double(expr);
        }
        if expr.ty == Type::Char && target == Type::Int {
            return promote_char_to_int(expr);
        }
        if expr.ty == Type::Char && target == Type::Double {
            return promote_to_double(promote_char_to_int(expr));
        }
        if expr.ty == Type::Null
            && (target == Type::String || target.is_array() || target.is_list())
        {
            return expr;
        }
        self.error(
            format!(
                "型が一致しません。{} には {} 型が必要ですが、{} 型が渡されました",
                context, target, expr.ty
            ),
            span,
        );
        expr
    }

    fn resolve_elem_type(&mut self, ann: TypeAnn, span: Span) -> Option<ElemType> {
        match ann {
            TypeAnn::Int => Some(ElemType::Int),
            TypeAnn::Double => Some(ElemType::Double),
            TypeAnn::Char => Some(ElemType::Char),
            TypeAnn::Boolean => Some(ElemType::Boolean),
            TypeAnn::String => Some(ElemType::String),
            _ => {
                self.error("配列の要素型として指定できない型です", span);
                None
            }
        }
    }

    fn resolve_type_ref(
        &mut self,
        tr: TypeRef,
        span: Span,
        allow_void: bool,
        allow_var: bool,
    ) -> Type {
        if tr.base == TypeAnn::List {
            if tr.dims > 0 {
                self.error("List の配列型は未対応です", span);
                return Type::Error;
            }
            match tr.type_arg {
                Some(inner) => match self.resolve_elem_type(inner, span) {
                    Some(e) => Type::List(e),
                    None => Type::Error,
                },
                None => {
                    self.error("List / ArrayList には要素型（例: List<String>）を指定してください", span);
                    Type::Error
                }
            }
        } else if tr.dims == 0 {
            self.resolve_type_ann(tr.base, span, allow_void, allow_var)
        } else {
            if tr.dims > 2 {
                self.error(
                    format!("1次元・2次元配列のみ対応しています（{}次元）", tr.dims),
                    span,
                );
                return Type::Error;
            }
            match self.resolve_elem_type(tr.base, span) {
                Some(elem) => Type::Array(elem, tr.dims),
                None => Type::Error,
            }
        }
    }

    fn resolve_type_ann(
        &mut self,
        ann: TypeAnn,
        span: Span,
        allow_void: bool,
        allow_var: bool,
    ) -> Type {
        match ann {
            TypeAnn::Int => Type::Int,
            TypeAnn::Double => Type::Double,
            TypeAnn::Char => Type::Char,
            TypeAnn::Boolean => Type::Boolean,
            TypeAnn::String => Type::String,
            TypeAnn::List => {
                self.error("List には要素型（例: List<String>）を指定してください", span);
                Type::Error
            }
            TypeAnn::Void => {
                if allow_void {
                    Type::Void
                } else {
                    self.error("ここには void 型を指定できません", span);
                    Type::Error
                }
            }
            TypeAnn::Var => {
                if allow_var {
                    Type::Error
                } else {
                    self.error("var はローカル変数宣言でのみ使用できます", span);
                    Type::Error
                }
            }
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        if let Some(scope) = self.scopes.pop() {
            self.next_slot -= scope.len() as u16;
        }
    }

    fn declare_var(
        &mut self,
        name: &str,
        ty: Type,
        is_final: bool,
        initialized: bool,
        span: Span,
    ) -> u16 {
        // Java disallows shadowing another local variable in an enclosing block
        let existing_slot = self.scopes.iter().find_map(|s| s.get(name).map(|v| v.slot));
        if let Some(slot) = existing_slot {
            self.error(
                format!("変数 '{}' は既にこのスコープで定義されています", name),
                span,
            );
            return slot;
        }
        let slot = self.next_slot;
        self.next_slot += 1;
        if self.next_slot > self.max_slot {
            self.max_slot = self.next_slot;
        }
        if let Some(current) = self.scopes.last_mut() {
            current.insert(
                name.to_string(),
                LocalVar {
                    slot,
                    ty,
                    is_final,
                    initialized,
                },
            );
        }
        slot
    }

    fn lookup_var(&self, name: &str) -> Option<LocalVar> {
        for scope in self.scopes.iter().rev() {
            if let Some(&v) = scope.get(name) {
                return Some(v);
            }
        }
        None
    }

    fn lookup_var_mut(&mut self, name: &str) -> Option<&mut LocalVar> {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(v) = scope.get_mut(name) {
                return Some(v);
            }
        }
        None
    }

    fn error(&mut self, message: impl Into<String>, span: Span) {
        self.diagnostics.push(Diagnostic::type_err(message, span));
    }
}

fn promote_char_to_int(expr: TypedExpr) -> TypedExpr {
    if expr.ty != Type::Char {
        return expr;
    }
    let line = expr.line;
    TypedExpr {
        kind: TypedExprKind::CharToInt(Box::new(expr)),
        ty: Type::Int,
        line,
    }
}

fn promote_to_double(expr: TypedExpr) -> TypedExpr {
    if expr.ty == Type::Double {
        return expr;
    }
    let expr = if expr.ty == Type::Char {
        promote_char_to_int(expr)
    } else {
        expr
    };
    let line = expr.line;
    TypedExpr {
        kind: TypedExprKind::IntToDouble(Box::new(expr)),
        ty: Type::Double,
        line,
    }
}

fn unify_numeric(left: TypedExpr, right: TypedExpr) -> (Type, TypedExpr, TypedExpr) {
    if left.ty == Type::Double || right.ty == Type::Double {
        (Type::Double, promote_to_double(left), promote_to_double(right))
    } else {
        (
            Type::Int,
            promote_char_to_int(left),
            promote_char_to_int(right),
        )
    }
}

fn to_string_if_needed(expr: TypedExpr) -> TypedExpr {
    if expr.ty == Type::String {
        return expr;
    }
    let line = expr.line;
    TypedExpr {
        kind: TypedExprKind::ToString(Box::new(expr)),
        ty: Type::String,
        line,
    }
}

fn stmts_definitely_return(stmts: &[TypedStmt]) -> bool {
    for s in stmts {
        if stmt_definitely_return(s) {
            return true;
        }
    }
    false
}

fn stmt_definitely_return(stmt: &TypedStmt) -> bool {
    match &stmt.kind {
        TypedStmtKind::Return(_) => true,
        TypedStmtKind::Block(stmts) => stmts_definitely_return(stmts),
        TypedStmtKind::If {
            then_branch,
            else_branch: Some(else_b),
            ..
        } => stmt_definitely_return(then_branch) && stmt_definitely_return(else_b),
        _ => false,
    }
}
