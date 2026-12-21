use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::lexer::{Token, TokenKind};
use crate::span::Span;

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    diagnostics: Vec<Diagnostic>,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            pos: 0,
            diagnostics: Vec::new(),
        }
    }

    pub fn parse_program(mut self) -> Result<Program, Vec<Diagnostic>> {
        let mut methods = Vec::new();

        // Skip optional package / import declarations
        while matches!(self.peek_kind(), TokenKind::KwPackage | TokenKind::KwImport) {
            self.skip_until_semicolon();
        }

        while !self.is_eof() {
            let start_pos = self.pos;
            let (is_static, _has_modifier) = self.consume_modifiers();

            if self.peek_kind() == &TokenKind::KwClass {
                self.parse_class(&mut methods);
            } else if self.is_type_start() {
                if let Some(m) = self.parse_method(is_static) {
                    methods.push(m);
                } else {
                    self.synchronize_top_level();
                }
            } else {
                let span = self.current_span();
                self.error(
                    "メソッド定義（例: void main() { ... }）または class 宣言が必要です",
                    span,
                );
                self.synchronize_top_level();
            }

            if self.pos == start_pos && !self.is_eof() {
                self.advance();
            }
        }

        if self.diagnostics.is_empty() {
            Ok(Program { methods })
        } else {
            Err(self.diagnostics)
        }
    }

    fn parse_class(&mut self, methods: &mut Vec<MethodDecl>) {
        self.advance(); // 'class'
        if self.expect_ident("クラス名").is_none() {
            self.synchronize_top_level();
            return;
        }
        if !self.expect(&TokenKind::LBrace, "'{'") {
            self.synchronize_top_level();
            return;
        }

        while !self.is_eof() && self.peek_kind() != &TokenKind::RBrace {
            let start_pos = self.pos;
            let (is_static, _) = self.consume_modifiers();
            if self.is_type_start() {
                if let Some(m) = self.parse_method(is_static) {
                    methods.push(m);
                } else {
                    self.synchronize_top_level();
                }
            } else {
                let span = self.current_span();
                self.error(
                    "クラス内にはメソッド定義を記述してください（Phase 1 ではフィールド未対応です）",
                    span,
                );
                self.synchronize_top_level();
            }
            if self.pos == start_pos && !self.is_eof() {
                self.advance();
            }
        }

        self.expect(&TokenKind::RBrace, "'}'");
    }

    fn consume_modifiers(&mut self) -> (bool, bool) {
        let mut is_static = false;
        let mut any = false;
        loop {
            match self.peek_kind() {
                TokenKind::KwPublic | TokenKind::KwPrivate | TokenKind::KwProtected => {
                    any = true;
                    self.advance();
                }
                TokenKind::KwStatic => {
                    any = true;
                    is_static = true;
                    self.advance();
                }
                _ => break,
            }
        }
        (is_static, any)
    }

    fn parse_method(&mut self, is_static: bool) -> Option<MethodDecl> {
        let start_span = self.current_span();
        let return_type = self.parse_type_ref()?;
        let (name, name_span) = self.expect_ident("メソッド名")?;

        if !self.expect(&TokenKind::LParen, "'('") {
            return None;
        }

        let mut params = Vec::new();
        if self.peek_kind() != &TokenKind::RParen {
            loop {
                let p_start = self.current_span();
                let mut ty = self.parse_type_ref()?;
                let (p_name, p_name_span) = self.expect_ident("仮引数名")?;
                // Also support C-style `String args[]`
                while self.peek_kind() == &TokenKind::LBracket {
                    self.advance();
                    self.expect(&TokenKind::RBracket, "']'");
                    ty.dims += 1;
                }
                params.push(Param {
                    name: p_name,
                    ty,
                    span: p_start.merge(p_name_span),
                });
                if self.peek_kind() == &TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }

        if !self.expect(&TokenKind::RParen, "')'") {
            return None;
        }

        let body = self.parse_block_stmts()?;
        Some(MethodDecl {
            name,
            params,
            return_type,
            body,
            is_static,
            span: start_span.merge(name_span),
        })
    }

    fn parse_block_stmts(&mut self) -> Option<Vec<Stmt>> {
        if !self.expect(&TokenKind::LBrace, "'{'") {
            return None;
        }
        let mut stmts = Vec::new();
        while !self.is_eof() && self.peek_kind() != &TokenKind::RBrace {
            let start_pos = self.pos;
            if let Some(stmt) = self.parse_stmt() {
                stmts.push(stmt);
            } else {
                self.synchronize_stmt();
            }
            if self.pos == start_pos && !self.is_eof() {
                self.advance();
            }
        }
        self.expect(&TokenKind::RBrace, "'}'");
        Some(stmts)
    }

    fn parse_stmt(&mut self) -> Option<Stmt> {
        let start = self.current_span();
        match self.peek_kind() {
            TokenKind::Semicolon => {
                self.advance();
                Some(Stmt {
                    kind: StmtKind::Empty,
                    span: start,
                })
            }
            TokenKind::LBrace => {
                let stmts = self.parse_block_stmts()?;
                Some(Stmt {
                    kind: StmtKind::Block(stmts),
                    span: start,
                })
            }
            TokenKind::KwIf => self.parse_if(),
            TokenKind::KwSwitch => self.parse_switch(),
            TokenKind::KwWhile => self.parse_while(),
            TokenKind::KwDo => self.parse_do_while(),
            TokenKind::KwFor => self.parse_for(),
            TokenKind::KwBreak => {
                self.advance();
                self.expect(&TokenKind::Semicolon, "';'");
                Some(Stmt {
                    kind: StmtKind::Break,
                    span: start,
                })
            }
            TokenKind::KwContinue => {
                self.advance();
                self.expect(&TokenKind::Semicolon, "';'");
                Some(Stmt {
                    kind: StmtKind::Continue,
                    span: start,
                })
            }
            TokenKind::KwReturn => {
                self.advance();
                let expr = if self.peek_kind() == &TokenKind::Semicolon {
                    None
                } else {
                    Some(self.parse_expr()?)
                };
                self.expect(&TokenKind::Semicolon, "';'");
                Some(Stmt {
                    kind: StmtKind::Return(expr),
                    span: start,
                })
            }
            _ if self.is_var_decl_start() => {
                let stmt = self.parse_var_decl(true)?;
                Some(stmt)
            }
            _ => {
                let expr = self.parse_expr()?;
                let span = start.merge(expr.span);
                self.expect(&TokenKind::Semicolon, "';'");
                Some(Stmt {
                    kind: StmtKind::ExprStmt(expr),
                    span,
                })
            }
        }
    }

    fn parse_var_decl(&mut self, expect_semi: bool) -> Option<Stmt> {
        let start = self.current_span();
        let is_final = if self.peek_kind() == &TokenKind::KwFinal {
            self.advance();
            true
        } else {
            false
        };
        let mut ty = self.parse_type_ref()?;
        let (name, name_span) = self.expect_ident("変数名")?;
        while self.peek_kind() == &TokenKind::LBracket {
            self.advance();
            self.expect(&TokenKind::RBracket, "']'");
            ty.dims += 1;
        }
        let init = if self.peek_kind() == &TokenKind::Eq {
            self.advance();
            Some(self.parse_expr_or_array_lit()?)
        } else {
            None
        };
        let end_span = init.as_ref().map(|e| e.span).unwrap_or(name_span);
        if expect_semi {
            self.expect(&TokenKind::Semicolon, "';'");
        }
        Some(Stmt {
            kind: StmtKind::VarDecl {
                is_final,
                ty,
                name,
                init,
            },
            span: start.merge(end_span),
        })
    }

    fn parse_expr_or_array_lit(&mut self) -> Option<Expr> {
        if self.peek_kind() == &TokenKind::LBrace {
            self.parse_array_literal(None)
        } else {
            self.parse_expr()
        }
    }

    fn parse_array_literal(&mut self, elem_ty: Option<TypeRef>) -> Option<Expr> {
        let start = self.current_span();
        self.expect(&TokenKind::LBrace, "'{'");
        let mut elements = Vec::new();
        if self.peek_kind() != &TokenKind::RBrace {
            loop {
                elements.push(self.parse_expr_or_array_lit()?);
                if self.peek_kind() == &TokenKind::Comma {
                    self.advance();
                    if self.peek_kind() == &TokenKind::RBrace {
                        break;
                    }
                } else {
                    break;
                }
            }
        }
        let end = self.current_span();
        self.expect(&TokenKind::RBrace, "'}'");
        Some(Expr {
            kind: ExprKind::ArrayLiteral { elem_ty, elements },
            span: start.merge(end),
        })
    }

    fn parse_if(&mut self) -> Option<Stmt> {
        let start = self.current_span();
        self.advance(); // 'if'
        self.expect(&TokenKind::LParen, "'('");
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "')'");
        let then_branch = Box::new(self.parse_stmt()?);
        let else_branch = if self.peek_kind() == &TokenKind::KwElse {
            self.advance();
            Some(Box::new(self.parse_stmt()?))
        } else {
            None
        };
        Some(Stmt {
            kind: StmtKind::If {
                cond,
                then_branch,
                else_branch,
            },
            span: start,
        })
    }

    fn parse_switch(&mut self) -> Option<Stmt> {
        let start = self.current_span();
        self.advance(); // 'switch'
        self.expect(&TokenKind::LParen, "'('");
        let selector = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "')'");
        if !self.expect(&TokenKind::LBrace, "'{'") {
            return None;
        }

        let mut arms = Vec::new();
        while !self.is_eof() && self.peek_kind() != &TokenKind::RBrace {
            let arm_start = self.current_span();
            let labels = match self.peek_kind() {
                TokenKind::KwCase => {
                    self.advance();
                    let mut ls = Vec::new();
                    loop {
                        ls.push(self.parse_expr()?);
                        if self.peek_kind() == &TokenKind::Comma {
                            self.advance();
                        } else {
                            break;
                        }
                    }
                    ls
                }
                TokenKind::KwDefault => {
                    self.advance();
                    Vec::new()
                }
                _ => {
                    self.error("switch ブロック内には 'case' または 'default' が必要です", arm_start);
                    self.advance();
                    continue;
                }
            };

            let (is_arrow, body) = if self.peek_kind() == &TokenKind::Arrow {
                self.advance();
                let stmt = self.parse_stmt()?;
                (true, vec![stmt])
            } else if self.peek_kind() == &TokenKind::Colon {
                self.advance();
                let mut stmts = Vec::new();
                while !self.is_eof()
                    && !matches!(
                        self.peek_kind(),
                        TokenKind::KwCase | TokenKind::KwDefault | TokenKind::RBrace
                    )
                {
                    let prev_pos = self.pos;
                    if let Some(s) = self.parse_stmt() {
                        stmts.push(s);
                    } else {
                        self.synchronize_stmt();
                    }
                    if self.pos == prev_pos && !self.is_eof() {
                        self.advance();
                    }
                }
                (false, stmts)
            } else {
                let sp = self.current_span();
                self.error("case / default の後ろには ':' または '->' が必要です", sp);
                return None;
            };

            arms.push(SwitchArm {
                labels,
                is_arrow,
                body,
                span: arm_start,
            });
        }

        self.expect(&TokenKind::RBrace, "'}'");
        Some(Stmt {
            kind: StmtKind::Switch { selector, arms },
            span: start,
        })
    }

    fn parse_while(&mut self) -> Option<Stmt> {
        let start = self.current_span();
        self.advance(); // 'while'
        self.expect(&TokenKind::LParen, "'('");
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "')'");
        let body = Box::new(self.parse_stmt()?);
        Some(Stmt {
            kind: StmtKind::While { cond, body },
            span: start,
        })
    }

    fn parse_do_while(&mut self) -> Option<Stmt> {
        let start = self.current_span();
        self.advance(); // 'do'
        let body = Box::new(self.parse_stmt()?);
        self.expect(&TokenKind::KwWhile, "'while'");
        self.expect(&TokenKind::LParen, "'('");
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "')'");
        self.expect(&TokenKind::Semicolon, "';'");
        Some(Stmt {
            kind: StmtKind::DoWhile { body, cond },
            span: start,
        })
    }

    fn parse_for(&mut self) -> Option<Stmt> {
        let start = self.current_span();
        self.advance(); // 'for'
        self.expect(&TokenKind::LParen, "'('");

        let init = if self.peek_kind() == &TokenKind::Semicolon {
            self.advance();
            None
        } else if self.is_var_decl_start() {
            let decl_start = self.current_span();
            let is_final = if self.peek_kind() == &TokenKind::KwFinal {
                self.advance();
                true
            } else {
                false
            };
            let mut ty = self.parse_type_ref()?;
            let (name, name_span) = self.expect_ident("変数名")?;
            while self.peek_kind() == &TokenKind::LBracket {
                self.advance();
                self.expect(&TokenKind::RBracket, "']'");
                ty.dims += 1;
            }
            // Enhanced for-each: `for (var item : list)`
            if self.peek_kind() == &TokenKind::Colon {
                self.advance(); // ':'
                let iterable = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "')'");
                let body = Box::new(self.parse_stmt()?);
                return Some(Stmt {
                    kind: StmtKind::ForEach {
                        is_final,
                        ty,
                        name,
                        iterable,
                        body,
                    },
                    span: start,
                });
            }
            let var_init = if self.peek_kind() == &TokenKind::Eq {
                self.advance();
                Some(self.parse_expr_or_array_lit()?)
            } else {
                None
            };
            let end_span = var_init.as_ref().map(|e| e.span).unwrap_or(name_span);
            self.expect(&TokenKind::Semicolon, "';'");
            Some(Box::new(Stmt {
                kind: StmtKind::VarDecl {
                    is_final,
                    ty,
                    name,
                    init: var_init,
                },
                span: decl_start.merge(end_span),
            }))
        } else {
            let expr = self.parse_expr()?;
            let span = expr.span;
            self.expect(&TokenKind::Semicolon, "';'");
            Some(Box::new(Stmt {
                kind: StmtKind::ExprStmt(expr),
                span,
            }))
        };

        let cond = if self.peek_kind() == &TokenKind::Semicolon {
            None
        } else {
            Some(self.parse_expr()?)
        };
        self.expect(&TokenKind::Semicolon, "';'");

        let update = if self.peek_kind() == &TokenKind::RParen {
            None
        } else {
            Some(self.parse_expr()?)
        };
        self.expect(&TokenKind::RParen, "')'");

        let body = Box::new(self.parse_stmt()?);
        Some(Stmt {
            kind: StmtKind::For {
                init,
                cond,
                update,
                body,
            },
            span: start,
        })
    }

    // --- Expressions ---

    fn parse_expr(&mut self) -> Option<Expr> {
        self.parse_assignment()
    }

    fn parse_assignment(&mut self) -> Option<Expr> {
        let lhs = self.parse_ternary()?;
        let op = match self.peek_kind() {
            TokenKind::Eq => AssignOp::Assign,
            TokenKind::PlusEq => AssignOp::AddAssign,
            TokenKind::MinusEq => AssignOp::SubAssign,
            TokenKind::StarEq => AssignOp::MulAssign,
            TokenKind::SlashEq => AssignOp::DivAssign,
            TokenKind::PercentEq => AssignOp::ModAssign,
            _ => return Some(lhs),
        };
        self.advance();
        let rhs = self.parse_assignment()?;
        let span = lhs.span.merge(rhs.span);
        match lhs.kind {
            ExprKind::Ident(name) => Some(Expr {
                kind: ExprKind::Assign {
                    name,
                    name_span: lhs.span,
                    op,
                    value: Box::new(rhs),
                },
                span,
            }),
            ExprKind::Index { target, index } => Some(Expr {
                kind: ExprKind::IndexAssign {
                    target,
                    index,
                    op,
                    value: Box::new(rhs),
                },
                span,
            }),
            _ => {
                self.error("代入演算子の左辺は変数または配列要素である必要があります", lhs.span);
                None
            }
        }
    }

    fn parse_ternary(&mut self) -> Option<Expr> {
        let cond = self.parse_or()?;
        if self.peek_kind() == &TokenKind::Question {
            self.advance();
            let then_expr = self.parse_expr()?;
            self.expect(&TokenKind::Colon, "':'");
            let else_expr = self.parse_ternary()?;
            let span = cond.span.merge(else_expr.span);
            Some(Expr {
                kind: ExprKind::Ternary {
                    cond: Box::new(cond),
                    then_expr: Box::new(then_expr),
                    else_expr: Box::new(else_expr),
                },
                span,
            })
        } else {
            Some(cond)
        }
    }

    fn parse_or(&mut self) -> Option<Expr> {
        let mut left = self.parse_and()?;
        while self.peek_kind() == &TokenKind::PipePipe {
            self.advance();
            let right = self.parse_and()?;
            let span = left.span.merge(right.span);
            left = Expr {
                kind: ExprKind::Binary {
                    op: BinaryOp::Or,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Some(left)
    }

    fn parse_and(&mut self) -> Option<Expr> {
        let mut left = self.parse_equality()?;
        while self.peek_kind() == &TokenKind::AmpAmp {
            self.advance();
            let right = self.parse_equality()?;
            let span = left.span.merge(right.span);
            left = Expr {
                kind: ExprKind::Binary {
                    op: BinaryOp::And,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Some(left)
    }

    fn parse_equality(&mut self) -> Option<Expr> {
        let mut left = self.parse_relational()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::EqEq => BinaryOp::Eq,
                TokenKind::BangEq => BinaryOp::Ne,
                _ => break,
            };
            self.advance();
            let right = self.parse_relational()?;
            let span = left.span.merge(right.span);
            left = Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Some(left)
    }

    fn parse_relational(&mut self) -> Option<Expr> {
        let mut left = self.parse_additive()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Lt => BinaryOp::Lt,
                TokenKind::LtEq => BinaryOp::Le,
                TokenKind::Gt => BinaryOp::Gt,
                TokenKind::GtEq => BinaryOp::Ge,
                _ => break,
            };
            self.advance();
            let right = self.parse_additive()?;
            let span = left.span.merge(right.span);
            left = Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Some(left)
    }

    fn parse_additive(&mut self) -> Option<Expr> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Plus => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                _ => break,
            };
            self.advance();
            let right = self.parse_multiplicative()?;
            let span = left.span.merge(right.span);
            left = Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Some(left)
    }

    fn parse_multiplicative(&mut self) -> Option<Expr> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Star => BinaryOp::Mul,
                TokenKind::Slash => BinaryOp::Div,
                TokenKind::Percent => BinaryOp::Mod,
                _ => break,
            };
            self.advance();
            let right = self.parse_unary()?;
            let span = left.span.merge(right.span);
            left = Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Some(left)
    }

    fn parse_unary(&mut self) -> Option<Expr> {
        let start = self.current_span();
        match self.peek_kind() {
            TokenKind::Minus => {
                self.advance();
                let operand = self.parse_unary()?;
                let span = start.merge(operand.span);
                Some(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::Neg,
                        operand: Box::new(operand),
                    },
                    span,
                })
            }
            TokenKind::Plus => {
                self.advance();
                let operand = self.parse_unary()?;
                let span = start.merge(operand.span);
                Some(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::Pos,
                        operand: Box::new(operand),
                    },
                    span,
                })
            }
            TokenKind::Bang => {
                self.advance();
                let operand = self.parse_unary()?;
                let span = start.merge(operand.span);
                Some(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::Not,
                        operand: Box::new(operand),
                    },
                    span,
                })
            }
            TokenKind::PlusPlus | TokenKind::MinusMinus => {
                let op = if self.peek_kind() == &TokenKind::PlusPlus {
                    UpdateOp::Inc
                } else {
                    UpdateOp::Dec
                };
                self.advance();
                let (name, name_span) = self.expect_ident("変数名")?;
                Some(Expr {
                    kind: ExprKind::Update {
                        name,
                        name_span,
                        op,
                        is_prefix: true,
                    },
                    span: start.merge(name_span),
                })
            }
            TokenKind::LParen if self.is_primitive_cast() => {
                self.advance(); // '('
                let target_ty = self.parse_type_ann()?;
                self.expect(&TokenKind::RParen, "')'");
                let operand = self.parse_unary()?;
                let span = start.merge(operand.span);
                Some(Expr {
                    kind: ExprKind::Cast {
                        target_ty,
                        expr: Box::new(operand),
                    },
                    span,
                })
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Option<Expr> {
        let mut expr = self.parse_primary()?;

        loop {
            match self.peek_kind() {
                TokenKind::PlusPlus | TokenKind::MinusMinus => {
                    let op = if self.peek_kind() == &TokenKind::PlusPlus {
                        UpdateOp::Inc
                    } else {
                        UpdateOp::Dec
                    };
                    let op_span = self.current_span();
                    self.advance();
                    match expr.kind {
                        ExprKind::Ident(name) => {
                            expr = Expr {
                                kind: ExprKind::Update {
                                    name,
                                    name_span: expr.span,
                                    op,
                                    is_prefix: false,
                                },
                                span: expr.span.merge(op_span),
                            };
                        }
                        _ => {
                            self.error("'++' / '--' は変数に対してのみ使用できます", expr.span);
                            return None;
                        }
                    }
                }
                TokenKind::LBracket => {
                    self.advance(); // '['
                    let index = self.parse_expr()?;
                    let end_span = self.current_span();
                    self.expect(&TokenKind::RBracket, "']'");
                    let span = expr.span.merge(end_span);
                    expr = Expr {
                        kind: ExprKind::Index {
                            target: Box::new(expr),
                            index: Box::new(index),
                        },
                        span,
                    };
                }
                TokenKind::LParen => {
                    let args = self.parse_arg_list()?;
                    let end_span = self.prev_span();
                    match expr.kind {
                        ExprKind::Ident(name) => {
                            expr = Expr {
                                kind: ExprKind::MethodCall {
                                    target: None,
                                    name,
                                    args,
                                },
                                span: expr.span.merge(end_span),
                            };
                        }
                        _ => {
                            self.error("関数呼び出しの対象が不正です", expr.span);
                            return None;
                        }
                    }
                }
                TokenKind::Dot => {
                    self.advance(); // '.'
                    let (member, member_span) = self.expect_ident("メンバー名")?;
                    if self.peek_kind() == &TokenKind::LParen {
                        let args = self.parse_arg_list()?;
                        let end_span = self.prev_span();
                        let span = expr.span.merge(end_span);
                        expr = Expr {
                            kind: ExprKind::MethodCall {
                                target: Some(Box::new(expr)),
                                name: member,
                                args,
                            },
                            span,
                        };
                    } else {
                        let span = expr.span.merge(member_span);
                        expr = Expr {
                            kind: ExprKind::FieldAccess {
                                target: Box::new(expr),
                                name: member,
                            },
                            span,
                        };
                    }
                }
                _ => break,
            }
        }

        Some(expr)
    }

    fn parse_arg_list(&mut self) -> Option<Vec<Expr>> {
        self.expect(&TokenKind::LParen, "'('");
        let mut args = Vec::new();
        if self.peek_kind() != &TokenKind::RParen {
            loop {
                args.push(self.parse_expr()?);
                if self.peek_kind() == &TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        self.expect(&TokenKind::RParen, "')'");
        Some(args)
    }

    fn parse_primary(&mut self) -> Option<Expr> {
        let tok = self.advance().clone();
        match tok.kind {
            TokenKind::IntLit(v) => Some(Expr {
                kind: ExprKind::IntLit(v),
                span: tok.span,
            }),
            TokenKind::DoubleLit(v) => Some(Expr {
                kind: ExprKind::DoubleLit(v),
                span: tok.span,
            }),
            TokenKind::CharLit(c) => Some(Expr {
                kind: ExprKind::CharLit(c),
                span: tok.span,
            }),
            TokenKind::KwTrue => Some(Expr {
                kind: ExprKind::BoolLit(true),
                span: tok.span,
            }),
            TokenKind::KwFalse => Some(Expr {
                kind: ExprKind::BoolLit(false),
                span: tok.span,
            }),
            TokenKind::StringLit(s) => Some(Expr {
                kind: ExprKind::StringLit(s),
                span: tok.span,
            }),
            TokenKind::KwNull => Some(Expr {
                kind: ExprKind::NullLit,
                span: tok.span,
            }),
            TokenKind::Ident(name) => Some(Expr {
                kind: ExprKind::Ident(name),
                span: tok.span,
            }),
            TokenKind::KwNew => self.parse_new_expr(tok.span),
            TokenKind::LParen => {
                let inner = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "')'");
                Some(inner)
            }
            _ => {
                self.error(
                    format!("式が必要ですが、予期しないトークンが見つかりました"),
                    tok.span,
                );
                None
            }
        }
    }

    // --- Helpers ---

    fn parse_new_expr(&mut self, start: Span) -> Option<Expr> {
        let base = self.parse_type_ann()?;
        if base == TypeAnn::List {
            let elem_ty = if self.peek_kind() == &TokenKind::Lt {
                self.advance(); // '<'
                if self.peek_kind() == &TokenKind::Gt {
                    self.advance(); // '>' (diamond operator)
                    None
                } else {
                    let inner = self.parse_type_ann()?;
                    self.expect(&TokenKind::Gt, "'>'");
                    Some(inner)
                }
            } else {
                None
            };
            self.expect(&TokenKind::LParen, "'('");
            self.expect(&TokenKind::RParen, "')'");
            let end = self.prev_span();
            return Some(Expr {
                kind: ExprKind::NewList { elem_ty },
                span: start.merge(end),
            });
        }

        let mut sizes = Vec::new();
        let mut empty_dims: u8 = 0;

        while self.peek_kind() == &TokenKind::LBracket {
            self.advance(); // '['
            if self.peek_kind() == &TokenKind::RBracket {
                self.advance();
                empty_dims += 1;
            } else {
                let sz = self.parse_expr()?;
                self.expect(&TokenKind::RBracket, "']'");
                sizes.push(sz);
            }
        }

        if empty_dims > 0 && self.peek_kind() == &TokenKind::LBrace {
            let mut lit = self.parse_array_literal(Some(TypeRef {
                base,
                dims: empty_dims,
                type_arg: None,
            }))?;
            lit.span = start.merge(lit.span);
            return Some(lit);
        }

        if sizes.is_empty() {
            self.error("配列のサイズ指定（例: new int[5]）が必要です", start);
            return None;
        }

        let end = self.prev_span();
        Some(Expr {
            kind: ExprKind::NewArray {
                elem_ty: base,
                sizes,
            },
            span: start.merge(end),
        })
    }

    fn is_primitive_cast(&self) -> bool {
        matches!(
            self.peek_kind_at(1),
            TokenKind::KwInt | TokenKind::KwDouble | TokenKind::KwChar | TokenKind::KwBoolean
        ) && self.peek_kind_at(2) == &TokenKind::RParen
    }

    fn is_type_start(&self) -> bool {
        match self.peek_kind() {
            TokenKind::KwInt
            | TokenKind::KwDouble
            | TokenKind::KwChar
            | TokenKind::KwBoolean
            | TokenKind::KwVoid
            | TokenKind::KwVar => true,
            TokenKind::Ident(s)
                if matches!(
                    s.as_str(),
                    "String" | "List" | "ArrayList" | "Integer" | "Double" | "Character" | "Boolean"
                ) =>
            {
                true
            }
            _ => false,
        }
    }

    fn is_var_decl_start(&self) -> bool {
        match self.peek_kind() {
            TokenKind::KwFinal
            | TokenKind::KwInt
            | TokenKind::KwDouble
            | TokenKind::KwChar
            | TokenKind::KwBoolean
            | TokenKind::KwVar => true,
            TokenKind::Ident(s)
                if matches!(
                    s.as_str(),
                    "String" | "List" | "ArrayList" | "Integer" | "Double" | "Character" | "Boolean"
                ) =>
            {
                // Disambiguate `List<T> x = ...` / `String[] x = ...` from `List.of(...)` / `Integer.parseInt(...)`
                matches!(
                    self.peek_kind_at(1),
                    TokenKind::Ident(_) | TokenKind::LBracket | TokenKind::Lt
                )
            }
            _ => false,
        }
    }

    fn parse_type_ref(&mut self) -> Option<TypeRef> {
        let base = self.parse_type_ann()?;
        let type_arg = if self.peek_kind() == &TokenKind::Lt {
            self.advance(); // '<'
            let inner = self.parse_type_ann()?;
            self.expect(&TokenKind::Gt, "'>'");
            Some(inner)
        } else {
            None
        };
        let mut dims: u8 = 0;
        while self.peek_kind() == &TokenKind::LBracket {
            self.advance();
            self.expect(&TokenKind::RBracket, "']'");
            dims += 1;
        }
        Some(TypeRef {
            base,
            dims,
            type_arg,
        })
    }

    fn parse_type_ann(&mut self) -> Option<TypeAnn> {
        let tok = self.advance().clone();
        match tok.kind {
            TokenKind::KwInt => Some(TypeAnn::Int),
            TokenKind::KwDouble => Some(TypeAnn::Double),
            TokenKind::KwChar => Some(TypeAnn::Char),
            TokenKind::KwBoolean => Some(TypeAnn::Boolean),
            TokenKind::KwVoid => Some(TypeAnn::Void),
            TokenKind::KwVar => Some(TypeAnn::Var),
            TokenKind::Ident(ref s) if s == "String" => Some(TypeAnn::String),
            TokenKind::Ident(ref s) if s == "Integer" => Some(TypeAnn::Int),
            TokenKind::Ident(ref s) if s == "Double" => Some(TypeAnn::Double),
            TokenKind::Ident(ref s) if s == "Character" => Some(TypeAnn::Char),
            TokenKind::Ident(ref s) if s == "Boolean" => Some(TypeAnn::Boolean),
            TokenKind::Ident(ref s) if s == "List" || s == "ArrayList" => Some(TypeAnn::List),
            _ => {
                self.error(
                    "型名（int, double, char, boolean, String, List<T>, void, var）が必要です",
                    tok.span,
                );
                None
            }
        }
    }

    fn expect_ident(&mut self, expected_label: &str) -> Option<(String, Span)> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Ident(name) => {
                self.advance();
                Some((name, tok.span))
            }
            _ => {
                self.error(format!("{}が必要です", expected_label), tok.span);
                None
            }
        }
    }

    fn expect(&mut self, expected: &TokenKind, label: &str) -> bool {
        if self.peek_kind() == expected {
            self.advance();
            true
        } else {
            let span = self.current_span();
            self.error(format!("{} が必要です", label), span);
            false
        }
    }

    fn is_eof(&self) -> bool {
        matches!(self.peek_kind(), TokenKind::Eof)
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.pos.min(self.tokens.len() - 1)]
    }

    fn peek_kind(&self) -> &TokenKind {
        &self.peek().kind
    }

    fn peek_kind_at(&self, offset: usize) -> &TokenKind {
        let idx = (self.pos + offset).min(self.tokens.len() - 1);
        &self.tokens[idx].kind
    }

    fn current_span(&self) -> Span {
        self.peek().span
    }

    fn prev_span(&self) -> Span {
        if self.pos > 0 {
            self.tokens[self.pos - 1].span
        } else {
            self.current_span()
        }
    }

    fn advance(&mut self) -> &Token {
        let idx = self.pos.min(self.tokens.len() - 1);
        if self.pos < self.tokens.len() - 1 {
            self.pos += 1;
        }
        &self.tokens[idx]
    }

    fn error(&mut self, message: impl Into<String>, span: Span) {
        self.diagnostics.push(Diagnostic::parse(message, span));
    }

    fn skip_until_semicolon(&mut self) {
        while !self.is_eof() {
            if self.peek_kind() == &TokenKind::Semicolon {
                self.advance();
                return;
            }
            self.advance();
        }
    }

    fn synchronize_stmt(&mut self) {
        while !self.is_eof() {
            match self.peek_kind() {
                TokenKind::Semicolon => {
                    self.advance();
                    return;
                }
                TokenKind::RBrace
                | TokenKind::KwIf
                | TokenKind::KwWhile
                | TokenKind::KwFor
                | TokenKind::KwDo
                | TokenKind::KwReturn => return,
                _ => {
                    self.advance();
                }
            }
        }
    }

    fn synchronize_top_level(&mut self) {
        while !self.is_eof() {
            match self.peek_kind() {
                TokenKind::RBrace => {
                    self.advance();
                    return;
                }
                TokenKind::KwClass | TokenKind::KwPublic | TokenKind::KwStatic => return,
                _ => {
                    self.advance();
                }
            }
        }
    }
}
