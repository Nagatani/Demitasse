use crate::ast::{AssignOp, BinaryOp, UnaryOp, UpdateOp};
use crate::bytecode::{BuiltinId, BytecodeProgram, Constant, FunctionChunk, OpCode};
use crate::sema::{
    TypedExpr, TypedExprKind, TypedFunction, TypedPattern, TypedProgram, TypedStmt, TypedStmtKind,
    TypedSwitchExprBody, TypedSwitchLabel,
};
use crate::types::Type;

struct LoopContext {
    label: Option<String>,
    break_jumps: Vec<usize>,
    continue_jumps: Vec<usize>,
    /// If Some(target), `continue` jumps directly backwards to `target`.
    /// If None, `continue` jumps are patched later (for `for` update / `do-while` cond).
    continue_target: Option<usize>,
    /// `true` for `switch` (captures `break` only; `continue` targets enclosing loop)
    is_switch: bool,
}

struct FinallyContext {
    stmts: Vec<TypedStmt>,
    loop_depth_at_entry: usize,
    active_handlers: u8,
}

pub struct Compiler {
    constants: Vec<Constant>,
    code: Vec<OpCode>,
    lines: Vec<u32>,
    loops: Vec<LoopContext>,
    finally_stack: Vec<FinallyContext>,
    next_temp_slot: u16,
    pending_label: Option<String>,
}

impl Compiler {
    pub fn new() -> Self {
        Self {
            constants: Vec::new(),
            code: Vec::new(),
            lines: Vec::new(),
            loops: Vec::new(),
            finally_stack: Vec::new(),
            next_temp_slot: 0,
            pending_label: None,
        }
    }

    fn alloc_temp_slot(&mut self) -> u16 {
        let s = self.next_temp_slot;
        self.next_temp_slot += 1;
        s
    }

    pub fn compile(mut self, program: &TypedProgram) -> BytecodeProgram {
        let mut functions = Vec::with_capacity(program.functions.len());
        for f in &program.functions {
            functions.push(self.compile_function(f));
        }
        BytecodeProgram {
            constants: self.constants,
            functions,
            classes: program.classes.clone(),
            global_count: program.global_count,
            global_owner_class: program.global_owner_class.clone(),
            init_function: program.init_function,
            entry_function: program.entry_function,
        }
    }

    fn compile_function(&mut self, func: &TypedFunction) -> FunctionChunk {
        self.code.clear();
        self.lines.clear();
        self.loops.clear();
        self.finally_stack.clear();
        self.next_temp_slot = func.local_count;

        for stmt in &func.body {
            self.compile_stmt(stmt);
        }

        // Ensure implicit return for void functions
        if func.return_type == Type::Void {
            let last_line = self.lines.last().copied().unwrap_or(1);
            self.emit(OpCode::ReturnVoid, last_line);
        }

        FunctionChunk {
            name: func.name.clone(),
            param_count: func.param_count,
            local_count: self.next_temp_slot.max(func.local_count),
            code: std::mem::take(&mut self.code),
            lines: std::mem::take(&mut self.lines),
        }
    }

    fn compile_stmt(&mut self, stmt: &TypedStmt) {
        let line = stmt.line;
        match &stmt.kind {
            TypedStmtKind::Empty => {}
            TypedStmtKind::Block(stmts) => {
                for s in stmts {
                    self.compile_stmt(s);
                }
            }
            TypedStmtKind::VarDecl { slot, ty, init } => {
                if let Some(expr) = init {
                    self.compile_expr(expr);
                } else {
                    // Default value for uninitialized slot
                    match ty {
                        Type::Int => self.emit(OpCode::PushInt(0), line),
                        Type::Double => {
                            let idx = self.add_const(Constant::Double(0.0));
                            self.emit(OpCode::PushConst(idx), line);
                        }
                        Type::Char => self.emit(OpCode::PushChar(0), line),
                        Type::Boolean => self.emit(OpCode::PushFalse, line),
                        _ => self.emit(OpCode::PushNull, line),
                    }
                }
                self.emit(OpCode::StoreLocal(*slot), line);
            }
            TypedStmtKind::ExprStmt(expr) => {
                self.compile_expr_stmt(expr);
            }
            TypedStmtKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let jump_to_else = self.compile_jump_if_false(cond);
                self.compile_stmt(then_branch);
                if let Some(else_b) = else_branch {
                    let jump_to_end = self.emit_jump(OpCode::Jump(0), line);
                    self.patch_jump(jump_to_else);
                    self.compile_stmt(else_b);
                    self.patch_jump(jump_to_end);
                } else {
                    self.patch_jump(jump_to_else);
                }
            }
            TypedStmtKind::While { cond, body } => {
                let loop_start = self.code.len();
                let exit_jump = self.compile_jump_if_false(cond);

                self.loops.push(LoopContext {
                    label: self.pending_label.take(),
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                    continue_target: Some(loop_start),
                    is_switch: false,
                });

                self.compile_stmt(body);
                self.emit_loop(loop_start, line);

                let ctx = self.loops.pop().unwrap();
                self.patch_jump(exit_jump);
                for bj in ctx.break_jumps {
                    self.patch_jump(bj);
                }
            }
            TypedStmtKind::DoWhile { body, cond } => {
                let loop_start = self.code.len();
                self.loops.push(LoopContext {
                    label: self.pending_label.take(),
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                    continue_target: None,
                    is_switch: false,
                });

                self.compile_stmt(body);

                let ctx = self.loops.pop().unwrap();
                for cj in ctx.continue_jumps {
                    self.patch_jump(cj);
                }

                self.compile_expr(cond);
                let offset = (loop_start as isize) - ((self.code.len() + 1) as isize);
                self.emit(OpCode::JumpIfTrue(offset as i32), cond.line);

                for bj in ctx.break_jumps {
                    self.patch_jump(bj);
                }
            }
            TypedStmtKind::For {
                init,
                cond,
                update,
                body,
            } => {
                for init_stmt in init {
                    self.compile_stmt(init_stmt);
                }

                let cond_start = self.code.len();
                let exit_jump = cond.as_ref().map(|c| self.compile_jump_if_false(c));

                self.loops.push(LoopContext {
                    label: self.pending_label.take(),
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                    continue_target: None,
                    is_switch: false,
                });

                self.compile_stmt(body);

                let ctx = self.loops.pop().unwrap();
                for cj in ctx.continue_jumps {
                    self.patch_jump(cj);
                }

                for upd in update {
                    self.compile_expr_stmt(upd);
                }

                self.emit_loop(cond_start, line);

                if let Some(ej) = exit_jump {
                    self.patch_jump(ej);
                }
                for bj in ctx.break_jumps {
                    self.patch_jump(bj);
                }
            }
            TypedStmtKind::ForEach {
                iterable,
                is_list,
                iter_slot,
                idx_slot,
                mod_slot,
                item_slot,
                body,
            } => {
                // iter_slot = iterable; idx_slot = 0;
                self.compile_expr(iterable);
                self.emit(OpCode::StoreLocal(*iter_slot), line);
                self.emit(OpCode::PushInt(0), line);
                self.emit(OpCode::StoreLocal(*idx_slot), line);
                if *is_list {
                    self.emit(OpCode::LoadLocal(*iter_slot), line);
                    self.emit(OpCode::CallBuiltin(BuiltinId::ListModCount, 1), line);
                    self.emit(OpCode::StoreLocal(*mod_slot), line);
                }

                // cond: hasNext() -> for list: idx != size (matches JDK ArrayList.Itr.hasNext); for array: idx < len
                let cond_start = self.code.len();
                self.emit(OpCode::LoadLocal(*idx_slot), line);
                self.emit(OpCode::LoadLocal(*iter_slot), line);
                if *is_list {
                    self.emit(OpCode::CallBuiltin(BuiltinId::ListSize, 1), line);
                    self.emit(OpCode::Ne, line);
                } else {
                    self.emit(OpCode::ArrayLen, line);
                    self.emit(OpCode::LtInt, line);
                }
                let exit_jump = self.emit_jump(OpCode::JumpIfFalse(0), line);

                // next(): checkForComodification() then iter[idx]
                if *is_list {
                    self.emit(OpCode::LoadLocal(*iter_slot), line);
                    self.emit(OpCode::LoadLocal(*mod_slot), line);
                    self.emit(OpCode::CallBuiltin(BuiltinId::ListCheckModCount, 2), line);
                }
                self.emit(OpCode::LoadLocal(*iter_slot), line);
                self.emit(OpCode::LoadLocal(*idx_slot), line);
                if *is_list {
                    self.emit(OpCode::CallBuiltin(BuiltinId::ListGet, 2), line);
                } else {
                    self.emit(OpCode::ArrayGet, line);
                }
                self.emit(OpCode::StoreLocal(*item_slot), line);

                self.loops.push(LoopContext {
                    label: self.pending_label.take(),
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                    continue_target: None,
                    is_switch: false,
                });

                self.compile_stmt(body);

                let ctx = self.loops.pop().unwrap();
                for cj in ctx.continue_jumps {
                    self.patch_jump(cj);
                }

                // idx = idx + 1
                self.emit(OpCode::LoadLocal(*idx_slot), line);
                self.emit(OpCode::PushInt(1), line);
                self.emit(OpCode::AddInt, line);
                self.emit(OpCode::StoreLocal(*idx_slot), line);
                self.emit_loop(cond_start, line);

                self.patch_jump(exit_jump);
                for bj in ctx.break_jumps {
                    self.patch_jump(bj);
                }
            }
            TypedStmtKind::Switch {
                selector,
                selector_slot,
                arms,
            } => {
                // 1. Evaluate selector and store in hidden local slot
                self.compile_expr(selector);
                self.emit(OpCode::StoreLocal(*selector_slot), selector.line);

                // 2. Emit dispatch comparisons (placeholder jumps to each arm body)
                let mut arm_dispatch_jumps: Vec<Vec<usize>> = vec![Vec::new(); arms.len()];
                let mut default_arm_idx: Option<usize> = None;

                for (i, arm) in arms.iter().enumerate() {
                    self.compile_switch_labels(
                        *selector_slot,
                        &arm.labels,
                        i,
                        &mut arm_dispatch_jumps[i],
                        &mut default_arm_idx,
                    );
                }

                // If nothing matched, jump to default arm (or end of switch)
                let default_or_end_jump = self.emit_jump(OpCode::Jump(0), line);

                // 3. Emit arm bodies
                self.loops.push(LoopContext {
                    label: self.pending_label.take(),
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                    continue_target: None,
                    is_switch: true,
                });

                let mut end_jumps = Vec::new();
                for (i, arm) in arms.iter().enumerate() {
                    for j in &arm_dispatch_jumps[i] {
                        self.patch_jump(*j);
                    }
                    if default_arm_idx == Some(i) {
                        self.patch_jump(default_or_end_jump);
                    }
                    for s in &arm.body {
                        self.compile_stmt(s);
                    }
                    if arm.is_arrow {
                        end_jumps.push(self.emit_jump(OpCode::Jump(0), line));
                    }
                }

                let ctx = self.loops.pop().unwrap();
                if default_arm_idx.is_none() {
                    self.patch_jump(default_or_end_jump);
                }
                for ej in end_jumps {
                    self.patch_jump(ej);
                }
                for bj in ctx.break_jumps {
                    self.patch_jump(bj);
                }
            }
            TypedStmtKind::TryCatch {
                try_body,
                catches,
                finally_body,
            } => {
                // If there is a finally block, push an outer catch-all Throwable handler so
                // uncaught exceptions from try or catch still execute finally before rethrowing.
                let finally_ex_jump = if finally_body.is_some() {
                    let type_idx = self.add_const(Constant::String("__finally__".to_string()));
                    Some(self.emit_jump(OpCode::EnterTry(type_idx, 0), line))
                } else {
                    None
                };

                // Push catch handlers in reverse order so the first catch clause has highest priority
                let mut enter_jumps = vec![0usize; catches.len()];
                for (i, c) in catches.iter().enumerate().rev() {
                    let type_idx = self.add_const(Constant::String(c.exception_type.clone()));
                    enter_jumps[i] = self.emit_jump(OpCode::EnterTry(type_idx, 0), line);
                }

                if let Some(fb) = finally_body {
                    self.finally_stack.push(FinallyContext {
                        stmts: fb.clone(),
                        loop_depth_at_entry: self.loops.len(),
                        active_handlers: catches.len() as u8 + 1,
                    });
                }

                for s in try_body {
                    self.compile_stmt(s);
                }

                if !catches.is_empty() {
                    self.emit(OpCode::LeaveTry(catches.len() as u8), line);
                }

                // Jump over catch clauses after normal try completion
                let mut end_jumps = Vec::new();
                if !catches.is_empty() {
                    end_jumps.push(self.emit_jump(OpCode::Jump(0), line));
                }

                if finally_body.is_some() {
                    if let Some(top) = self.finally_stack.last_mut() {
                        top.active_handlers = 1;
                    }
                }

                for (i, c) in catches.iter().enumerate() {
                    self.patch_jump(enter_jumps[i]);
                    let remaining_siblings = (catches.len() - 1 - i) as u8;
                    if remaining_siblings > 0 {
                        self.emit(OpCode::LeaveTry(remaining_siblings), line);
                    }
                    // VM pushes the exception value onto the stack
                    self.emit(OpCode::StoreLocal(c.var_slot), line);
                    for s in &c.body {
                        self.compile_stmt(s);
                    }
                    if i + 1 < catches.len() {
                        end_jumps.push(self.emit_jump(OpCode::Jump(0), line));
                    }
                }

                for ej in end_jumps {
                    self.patch_jump(ej);
                }

                if finally_body.is_some() {
                    self.finally_stack.pop();
                }

                if let (Some(fb), Some(f_jump)) = (finally_body, finally_ex_jump) {
                    // Normal completion path: pop outer finally Throwable handler, run finally, jump past rethrow
                    self.emit(OpCode::LeaveTry(1), line);
                    for s in fb {
                        self.compile_stmt(s);
                    }
                    let after_finally = self.emit_jump(OpCode::Jump(0), line);

                    // Exception path: save thrown exception, run finally, rethrow
                    self.patch_jump(f_jump);
                    let ex_slot = self.alloc_temp_slot();
                    self.emit(OpCode::StoreLocal(ex_slot), line);
                    for s in fb {
                        self.compile_stmt(s);
                    }
                    self.emit(OpCode::LoadLocal(ex_slot), line);
                    let rethrow_idx = self.add_const(Constant::String("Throwable".to_string()));
                    self.emit(OpCode::Throw(rethrow_idx), line);

                    self.patch_jump(after_finally);
                }
            }
            TypedStmtKind::Throw {
                exception_type,
                message,
            } => {
                self.compile_expr(message);
                let type_idx = self.add_const(Constant::String(exception_type.clone()));
                self.emit(OpCode::Throw(type_idx), line);
            }
            TypedStmtKind::Labeled { label, stmt } => {
                self.pending_label = Some(label.clone());
                self.compile_stmt(stmt);
                self.pending_label = None;
            }
            TypedStmtKind::Break(label) => {
                let target_idx = if let Some(lbl) = label {
                    self.loops.iter().rposition(|c| c.label.as_deref() == Some(lbl.as_str()))
                } else {
                    self.loops.len().checked_sub(1)
                };
                if let Some(t_idx) = target_idx {
                    // Run any finally blocks entered inside the target loop before jumping out
                    let to_run: Vec<(Vec<TypedStmt>, u8)> = self
                        .finally_stack
                        .iter()
                        .rev()
                        .take_while(|f| f.loop_depth_at_entry > t_idx)
                        .map(|f| (f.stmts.clone(), f.active_handlers))
                        .collect();
                    if !to_run.is_empty() {
                        let saved_len = self.finally_stack.len();
                        let remaining = saved_len - to_run.len();
                        let popped = self.finally_stack.split_off(remaining);
                        for (stmts, handlers) in to_run {
                            if handlers > 0 {
                                self.emit(OpCode::LeaveTry(handlers), line);
                            }
                            for s in &stmts {
                                self.compile_stmt(s);
                            }
                        }
                        self.finally_stack.extend(popped);
                    }
                    let j = self.emit_jump(OpCode::Jump(0), line);
                    self.loops[t_idx].break_jumps.push(j);
                }
            }
            TypedStmtKind::Continue(label) => {
                let loop_idx = if let Some(lbl) = label {
                    self.loops
                        .iter()
                        .rposition(|c| !c.is_switch && c.label.as_deref() == Some(lbl.as_str()))
                } else {
                    self.loops.iter().rposition(|c| !c.is_switch)
                };
                if let Some(loop_idx) = loop_idx {
                    let to_run: Vec<(Vec<TypedStmt>, u8)> = self
                        .finally_stack
                        .iter()
                        .rev()
                        .take_while(|f| f.loop_depth_at_entry > loop_idx)
                        .map(|f| (f.stmts.clone(), f.active_handlers))
                        .collect();
                    if !to_run.is_empty() {
                        let saved_len = self.finally_stack.len();
                        let remaining = saved_len - to_run.len();
                        let popped = self.finally_stack.split_off(remaining);
                        for (stmts, handlers) in to_run {
                            if handlers > 0 {
                                self.emit(OpCode::LeaveTry(handlers), line);
                            }
                            for s in &stmts {
                                self.compile_stmt(s);
                            }
                        }
                        self.finally_stack.extend(popped);
                    }
                    if let Some(target) = self.loops[loop_idx].continue_target {
                        self.emit_loop(target, line);
                    } else {
                        let j = self.emit_jump(OpCode::Jump(0), line);
                        self.loops[loop_idx].continue_jumps.push(j);
                    }
                }
            }
            TypedStmtKind::Return(expr_opt) => {
                if !self.finally_stack.is_empty() {
                    let ret_slot = expr_opt.as_ref().map(|expr| {
                        self.compile_expr(expr);
                        let slot = self.alloc_temp_slot();
                        self.emit(OpCode::StoreLocal(slot), line);
                        slot
                    });
                    let popped = std::mem::take(&mut self.finally_stack);
                    for ctx in popped.iter().rev() {
                        if ctx.active_handlers > 0 {
                            self.emit(OpCode::LeaveTry(ctx.active_handlers), line);
                        }
                        for s in &ctx.stmts {
                            self.compile_stmt(s);
                        }
                    }
                    self.finally_stack = popped;
                    if let Some(slot) = ret_slot {
                        self.emit(OpCode::LoadLocal(slot), line);
                        self.emit(OpCode::Return, line);
                    } else {
                        self.emit(OpCode::ReturnVoid, line);
                    }
                } else if let Some(expr) = expr_opt {
                    self.compile_expr(expr);
                    self.emit(OpCode::Return, line);
                } else {
                    self.emit(OpCode::ReturnVoid, line);
                }
            }
            TypedStmtKind::Yield(expr) => {
                self.compile_expr(expr);
                let j = self.emit_jump(OpCode::Jump(0), line);
                if let Some(ctx) = self.loops.last_mut() {
                    ctx.break_jumps.push(j);
                }
            }
        }
    }

    fn compile_expr(&mut self, expr: &TypedExpr) {
        let line = expr.line;
        match &expr.kind {
            TypedExprKind::IntLit(v) => {
                self.emit(OpCode::PushInt(*v), line);
            }
            TypedExprKind::LongLit(v) => {
                let idx = self.add_const(Constant::Long(*v));
                self.emit(OpCode::PushConst(idx), line);
            }
            TypedExprKind::FloatLit(v) => {
                let idx = self.add_const(Constant::Float(*v));
                self.emit(OpCode::PushConst(idx), line);
            }
            TypedExprKind::DoubleLit(v) => {
                let idx = self.add_const(Constant::Double(*v));
                self.emit(OpCode::PushConst(idx), line);
            }
            TypedExprKind::CharLit(c) => self.emit(OpCode::PushChar(*c), line),
            TypedExprKind::BoolLit(true) => self.emit(OpCode::PushTrue, line),
            TypedExprKind::BoolLit(false) => self.emit(OpCode::PushFalse, line),
            TypedExprKind::StringLit(s) => {
                let idx = self.add_const(Constant::String(s.clone()));
                self.emit(OpCode::PushConst(idx), line);
            }
            TypedExprKind::NullLit => self.emit(OpCode::PushNull, line),
            TypedExprKind::LocalGet(slot) => self.emit(OpCode::LoadLocal(*slot), line),
            TypedExprKind::GlobalGet(slot) => self.emit(OpCode::LoadGlobal(*slot), line),
            TypedExprKind::GlobalSet { slot, op, value } => {
                if *op == AssignOp::Assign {
                    self.compile_expr(value);
                } else {
                    self.emit(OpCode::LoadGlobal(*slot), line);
                    self.compile_expr(value);
                    match (op, expr.ty) {
                        (AssignOp::AddAssign, Type::String) => self.emit(OpCode::ConcatStr, line),
                        (AssignOp::AddAssign, Type::Double) => self.emit(OpCode::AddDouble, line),
                        (AssignOp::AddAssign, Type::Float) => self.emit(OpCode::AddFloat, line),
                        (AssignOp::AddAssign, Type::Long) => self.emit(OpCode::AddLong, line),
                        (AssignOp::AddAssign, _) => self.emit(OpCode::AddInt, line),
                        (AssignOp::SubAssign, Type::Double) => self.emit(OpCode::SubDouble, line),
                        (AssignOp::SubAssign, Type::Float) => self.emit(OpCode::SubFloat, line),
                        (AssignOp::SubAssign, Type::Long) => self.emit(OpCode::SubLong, line),
                        (AssignOp::SubAssign, _) => self.emit(OpCode::SubInt, line),
                        (AssignOp::MulAssign, Type::Double) => self.emit(OpCode::MulDouble, line),
                        (AssignOp::MulAssign, Type::Float) => self.emit(OpCode::MulFloat, line),
                        (AssignOp::MulAssign, Type::Long) => self.emit(OpCode::MulLong, line),
                        (AssignOp::MulAssign, _) => self.emit(OpCode::MulInt, line),
                        (AssignOp::DivAssign, Type::Double) => self.emit(OpCode::DivDouble, line),
                        (AssignOp::DivAssign, Type::Float) => self.emit(OpCode::DivFloat, line),
                        (AssignOp::DivAssign, Type::Long) => self.emit(OpCode::DivLong, line),
                        (AssignOp::DivAssign, _) => self.emit(OpCode::DivInt, line),
                        (AssignOp::ModAssign, Type::Double) => self.emit(OpCode::ModDouble, line),
                        (AssignOp::ModAssign, Type::Float) => self.emit(OpCode::ModFloat, line),
                        (AssignOp::ModAssign, Type::Long) => self.emit(OpCode::ModLong, line),
                        (AssignOp::ModAssign, _) => self.emit(OpCode::ModInt, line),
                        (AssignOp::ShlAssign, Type::Long) => self.emit(OpCode::ShlLong, line),
                        (AssignOp::ShlAssign, _) => self.emit(OpCode::ShlInt, line),
                        (AssignOp::ShrAssign, Type::Long) => self.emit(OpCode::ShrLong, line),
                        (AssignOp::ShrAssign, _) => self.emit(OpCode::ShrInt, line),
                        (AssignOp::UShrAssign, Type::Long) => self.emit(OpCode::UshrLong, line),
                        (AssignOp::UShrAssign, _) => self.emit(OpCode::UshrInt, line),
                        (AssignOp::BitAndAssign, Type::Long) => self.emit(OpCode::BitAndLong, line),
                        (AssignOp::BitAndAssign, _) => self.emit(OpCode::BitAnd, line),
                        (AssignOp::BitOrAssign, Type::Long) => self.emit(OpCode::BitOrLong, line),
                        (AssignOp::BitOrAssign, _) => self.emit(OpCode::BitOr, line),
                        (AssignOp::BitXorAssign, Type::Long) => self.emit(OpCode::BitXorLong, line),
                        (AssignOp::BitXorAssign, _) => self.emit(OpCode::BitXor, line),
                        (AssignOp::Assign, _) => unreachable!(),
                    }
                }
                self.emit(OpCode::Dup, line);
                self.emit(OpCode::StoreGlobal(*slot), line);
            }
            TypedExprKind::GlobalUpdate {
                slot,
                op,
                is_prefix,
            } => {
                self.emit(OpCode::LoadGlobal(*slot), line);
                if !is_prefix {
                    self.emit(OpCode::Dup, line);
                }
                if expr.ty == Type::Double {
                    let one = self.add_const(Constant::Double(1.0));
                    self.emit(OpCode::PushConst(one), line);
                    match op {
                        UpdateOp::Inc => self.emit(OpCode::AddDouble, line),
                        UpdateOp::Dec => self.emit(OpCode::SubDouble, line),
                    }
                } else if expr.ty == Type::Float {
                    let one = self.add_const(Constant::Float(1.0));
                    self.emit(OpCode::PushConst(one), line);
                    match op {
                        UpdateOp::Inc => self.emit(OpCode::AddFloat, line),
                        UpdateOp::Dec => self.emit(OpCode::SubFloat, line),
                    }
                } else if expr.ty == Type::Long {
                    let one = self.add_const(Constant::Long(1));
                    self.emit(OpCode::PushConst(one), line);
                    match op {
                        UpdateOp::Inc => self.emit(OpCode::AddLong, line),
                        UpdateOp::Dec => self.emit(OpCode::SubLong, line),
                    }
                } else if expr.ty == Type::Char {
                    self.emit(OpCode::CharToInt, line);
                    self.emit(OpCode::PushInt(1), line);
                    match op {
                        UpdateOp::Inc => self.emit(OpCode::AddInt, line),
                        UpdateOp::Dec => self.emit(OpCode::SubInt, line),
                    }
                    self.emit(OpCode::IntToChar, line);
                } else {
                    self.emit(OpCode::PushInt(1), line);
                    match op {
                        UpdateOp::Inc => self.emit(OpCode::AddInt, line),
                        UpdateOp::Dec => self.emit(OpCode::SubInt, line),
                    }
                }
                if *is_prefix {
                    self.emit(OpCode::Dup, line);
                }
                self.emit(OpCode::StoreGlobal(*slot), line);
            }
            TypedExprKind::IntToDouble(inner) => {
                self.compile_expr(inner);
                self.emit(OpCode::IntToDouble, line);
            }
            TypedExprKind::DoubleToInt(inner) => {
                self.compile_expr(inner);
                self.emit(OpCode::DoubleToInt, line);
            }
            TypedExprKind::ConvertNum { expr: inner, from, to } => {
                self.compile_expr(inner);
                match (from, to) {
                    (Type::Char, Type::Int) => self.emit(OpCode::CharToInt, line),
                    (Type::Char, Type::Long) => {
                        self.emit(OpCode::CharToInt, line);
                        self.emit(OpCode::IntToLong, line);
                    }
                    (Type::Char, Type::Float) => {
                        self.emit(OpCode::CharToInt, line);
                        self.emit(OpCode::IntToFloat, line);
                    }
                    (Type::Char, Type::Double) => {
                        self.emit(OpCode::CharToInt, line);
                        self.emit(OpCode::IntToDouble, line);
                    }
                    (Type::Int, Type::Long) => self.emit(OpCode::IntToLong, line),
                    (Type::Int, Type::Float) => self.emit(OpCode::IntToFloat, line),
                    (Type::Int, Type::Double) => self.emit(OpCode::IntToDouble, line),
                    (Type::Int, Type::Char) => self.emit(OpCode::IntToChar, line),
                    (Type::Long, Type::Int) => self.emit(OpCode::LongToInt, line),
                    (Type::Long, Type::Float) => self.emit(OpCode::LongToFloat, line),
                    (Type::Long, Type::Double) => self.emit(OpCode::LongToDouble, line),
                    (Type::Long, Type::Char) => {
                        self.emit(OpCode::LongToInt, line);
                        self.emit(OpCode::IntToChar, line);
                    }
                    (Type::Float, Type::Int) => self.emit(OpCode::FloatToInt, line),
                    (Type::Float, Type::Long) => self.emit(OpCode::FloatToLong, line),
                    (Type::Float, Type::Double) => self.emit(OpCode::FloatToDouble, line),
                    (Type::Float, Type::Char) => {
                        self.emit(OpCode::FloatToInt, line);
                        self.emit(OpCode::IntToChar, line);
                    }
                    (Type::Double, Type::Int) => self.emit(OpCode::DoubleToInt, line),
                    (Type::Double, Type::Long) => self.emit(OpCode::DoubleToLong, line),
                    (Type::Double, Type::Float) => self.emit(OpCode::DoubleToFloat, line),
                    (Type::Double, Type::Char) => {
                        self.emit(OpCode::DoubleToInt, line);
                        self.emit(OpCode::IntToChar, line);
                    }
                    _ => {}
                }
            }
            TypedExprKind::IntToByte(inner) => {
                self.compile_expr(inner);
                self.emit(OpCode::IntToByte, line);
            }
            TypedExprKind::IntToShort(inner) => {
                self.compile_expr(inner);
                self.emit(OpCode::IntToShort, line);
            }
            TypedExprKind::CharToInt(inner) => {
                self.compile_expr(inner);
                self.emit(OpCode::CharToInt, line);
            }
            TypedExprKind::IntToChar(inner) => {
                self.compile_expr(inner);
                self.emit(OpCode::IntToChar, line);
            }
            TypedExprKind::CheckCast { expr, tag } => {
                self.compile_expr(expr);
                self.emit(OpCode::CheckCast(*tag), line);
            }
            TypedExprKind::UnboxCheck(expr) => {
                self.compile_expr(expr);
                self.emit(OpCode::UnboxCheck, line);
            }
            TypedExprKind::InstanceOf { expr, tag, binding_slot } => {
                self.compile_expr(expr);
                if let Some(slot) = binding_slot {
                    self.emit(OpCode::Dup, line);
                    self.emit(OpCode::StoreLocal(*slot), line);
                }
                self.emit(OpCode::InstanceOf(*tag), line);
            }
            TypedExprKind::InstanceOfRecord { expr, temp_slot, pattern } => {
                self.compile_expr(expr);
                self.emit(OpCode::StoreLocal(*temp_slot), line);
                let mut fail_jumps = Vec::new();
                self.compile_pattern_check(*temp_slot, pattern, &mut fail_jumps, line);
                self.emit(OpCode::PushTrue, line);
                let end_jump = self.emit_jump(OpCode::Jump(0), line);
                for fj in fail_jumps {
                    self.patch_jump(fj);
                }
                self.emit(OpCode::PushFalse, line);
                self.patch_jump(end_jump);
            }
            TypedExprKind::ToString(inner) => {
                self.compile_expr(inner);
                self.emit(OpCode::ToString, line);
            }
            TypedExprKind::Unary { op, operand } => {
                self.compile_expr(operand);
                match op {
                    UnaryOp::Pos => {}
                    UnaryOp::Neg => match operand.ty {
                        Type::Double => self.emit(OpCode::NegDouble, line),
                        Type::Float => self.emit(OpCode::NegFloat, line),
                        Type::Long => self.emit(OpCode::NegLong, line),
                        _ => self.emit(OpCode::NegInt, line),
                    },
                    UnaryOp::Not => self.emit(OpCode::Not, line),
                    UnaryOp::BitNot => {
                        if operand.ty == Type::Long {
                            self.emit(OpCode::BitNotLong, line);
                        } else {
                            self.emit(OpCode::BitNot, line);
                        }
                    }
                }
            }
            TypedExprKind::Update {
                slot,
                op,
                is_prefix,
            } => {
                self.emit(OpCode::LoadLocal(*slot), line);
                if !is_prefix {
                    // Keep old value on stack for expression result
                    self.emit(OpCode::Dup, line);
                }
                if expr.ty == Type::Double {
                    let one = self.add_const(Constant::Double(1.0));
                    self.emit(OpCode::PushConst(one), line);
                    match op {
                        UpdateOp::Inc => self.emit(OpCode::AddDouble, line),
                        UpdateOp::Dec => self.emit(OpCode::SubDouble, line),
                    }
                } else if expr.ty == Type::Float {
                    let one = self.add_const(Constant::Float(1.0));
                    self.emit(OpCode::PushConst(one), line);
                    match op {
                        UpdateOp::Inc => self.emit(OpCode::AddFloat, line),
                        UpdateOp::Dec => self.emit(OpCode::SubFloat, line),
                    }
                } else if expr.ty == Type::Long {
                    let one = self.add_const(Constant::Long(1));
                    self.emit(OpCode::PushConst(one), line);
                    match op {
                        UpdateOp::Inc => self.emit(OpCode::AddLong, line),
                        UpdateOp::Dec => self.emit(OpCode::SubLong, line),
                    }
                } else if expr.ty == Type::Char {
                    self.emit(OpCode::CharToInt, line);
                    self.emit(OpCode::PushInt(1), line);
                    match op {
                        UpdateOp::Inc => self.emit(OpCode::AddInt, line),
                        UpdateOp::Dec => self.emit(OpCode::SubInt, line),
                    }
                    self.emit(OpCode::IntToChar, line);
                } else {
                    self.emit(OpCode::PushInt(1), line);
                    match op {
                        UpdateOp::Inc => self.emit(OpCode::AddInt, line),
                        UpdateOp::Dec => self.emit(OpCode::SubInt, line),
                    }
                }
                if *is_prefix {
                    self.emit(OpCode::Dup, line);
                }
                self.emit(OpCode::StoreLocal(*slot), line);
            }
            TypedExprKind::Assign { slot, op, value } => {
                if *op == AssignOp::Assign {
                    self.compile_expr(value);
                } else {
                    self.emit(OpCode::LoadLocal(*slot), line);
                    self.compile_expr(value);
                    match (op, expr.ty) {
                        (AssignOp::AddAssign, Type::String) => self.emit(OpCode::ConcatStr, line),
                        (AssignOp::AddAssign, Type::Double) => self.emit(OpCode::AddDouble, line),
                        (AssignOp::AddAssign, Type::Float) => self.emit(OpCode::AddFloat, line),
                        (AssignOp::AddAssign, Type::Long) => self.emit(OpCode::AddLong, line),
                        (AssignOp::AddAssign, _) => self.emit(OpCode::AddInt, line),
                        (AssignOp::SubAssign, Type::Double) => self.emit(OpCode::SubDouble, line),
                        (AssignOp::SubAssign, Type::Float) => self.emit(OpCode::SubFloat, line),
                        (AssignOp::SubAssign, Type::Long) => self.emit(OpCode::SubLong, line),
                        (AssignOp::SubAssign, _) => self.emit(OpCode::SubInt, line),
                        (AssignOp::MulAssign, Type::Double) => self.emit(OpCode::MulDouble, line),
                        (AssignOp::MulAssign, Type::Float) => self.emit(OpCode::MulFloat, line),
                        (AssignOp::MulAssign, Type::Long) => self.emit(OpCode::MulLong, line),
                        (AssignOp::MulAssign, _) => self.emit(OpCode::MulInt, line),
                        (AssignOp::DivAssign, Type::Double) => self.emit(OpCode::DivDouble, line),
                        (AssignOp::DivAssign, Type::Float) => self.emit(OpCode::DivFloat, line),
                        (AssignOp::DivAssign, Type::Long) => self.emit(OpCode::DivLong, line),
                        (AssignOp::DivAssign, _) => self.emit(OpCode::DivInt, line),
                        (AssignOp::ModAssign, Type::Double) => self.emit(OpCode::ModDouble, line),
                        (AssignOp::ModAssign, Type::Float) => self.emit(OpCode::ModFloat, line),
                        (AssignOp::ModAssign, Type::Long) => self.emit(OpCode::ModLong, line),
                        (AssignOp::ModAssign, _) => self.emit(OpCode::ModInt, line),
                        (AssignOp::ShlAssign, Type::Long) => self.emit(OpCode::ShlLong, line),
                        (AssignOp::ShlAssign, _) => self.emit(OpCode::ShlInt, line),
                        (AssignOp::ShrAssign, Type::Long) => self.emit(OpCode::ShrLong, line),
                        (AssignOp::ShrAssign, _) => self.emit(OpCode::ShrInt, line),
                        (AssignOp::UShrAssign, Type::Long) => self.emit(OpCode::UshrLong, line),
                        (AssignOp::UShrAssign, _) => self.emit(OpCode::UshrInt, line),
                        (AssignOp::BitAndAssign, Type::Long) => self.emit(OpCode::BitAndLong, line),
                        (AssignOp::BitAndAssign, _) => self.emit(OpCode::BitAnd, line),
                        (AssignOp::BitOrAssign, Type::Long) => self.emit(OpCode::BitOrLong, line),
                        (AssignOp::BitOrAssign, _) => self.emit(OpCode::BitOr, line),
                        (AssignOp::BitXorAssign, Type::Long) => self.emit(OpCode::BitXorLong, line),
                        (AssignOp::BitXorAssign, _) => self.emit(OpCode::BitXor, line),
                        (AssignOp::Assign, _) => unreachable!(),
                    }
                    if expr.ty == Type::Char {
                        self.emit(OpCode::IntToChar, line);
                    }
                }
                // Assignment expression evaluates to the assigned value
                self.emit(OpCode::Dup, line);
                self.emit(OpCode::StoreLocal(*slot), line);
            }
            TypedExprKind::Binary { op, left, right } => match op {
                BinaryOp::And => {
                    // Short-circuit AND: if left is false, result is false
                    self.compile_expr(left);
                    self.emit(OpCode::Dup, line);
                    let skip_right = self.emit_jump(OpCode::JumpIfFalse(0), line);
                    self.emit(OpCode::Pop, line);
                    self.compile_expr(right);
                    self.patch_jump(skip_right);
                }
                BinaryOp::Or => {
                    // Short-circuit OR: if left is true, result is true
                    self.compile_expr(left);
                    self.emit(OpCode::Dup, line);
                    let skip_right = self.emit_jump(OpCode::JumpIfTrue(0), line);
                    self.emit(OpCode::Pop, line);
                    self.compile_expr(right);
                    self.patch_jump(skip_right);
                }
                _ => {
                    if *op == BinaryOp::Mod {
                        if let (TypedExprKind::LocalGet(slot), TypedExprKind::IntLit(k)) = (&left.kind, &right.kind) {
                            if left.ty == Type::Int && *k != 0 {
                                self.emit(OpCode::LoadLocalModIntConst(*slot, *k), line);
                                return;
                            }
                        }
                        if let (TypedExprKind::LocalGet(slot), TypedExprKind::LongLit(k)) = (&left.kind, &right.kind) {
                            if left.ty == Type::Long && *k != 0 {
                                if let Ok(k32) = i32::try_from(*k) {
                                    self.emit(OpCode::LoadLocalModLongConst(*slot, k32), line);
                                    return;
                                }
                            }
                        }
                    }
                    self.compile_expr(left);
                    self.compile_expr(right);
                    let is_double = left.ty == Type::Double || right.ty == Type::Double;
                    let is_float = !is_double && (left.ty == Type::Float || right.ty == Type::Float);
                    let is_long = !is_double && !is_float && (left.ty == Type::Long || right.ty == Type::Long);
                    let opcode = match op {
                        BinaryOp::Add if expr.ty == Type::String => OpCode::ConcatStr,
                        BinaryOp::Add if is_double => OpCode::AddDouble,
                        BinaryOp::Add if is_float => OpCode::AddFloat,
                        BinaryOp::Add if is_long => OpCode::AddLong,
                        BinaryOp::Add => OpCode::AddInt,
                        BinaryOp::Sub if is_double => OpCode::SubDouble,
                        BinaryOp::Sub if is_float => OpCode::SubFloat,
                        BinaryOp::Sub if is_long => OpCode::SubLong,
                        BinaryOp::Sub => OpCode::SubInt,
                        BinaryOp::Mul if is_double => OpCode::MulDouble,
                        BinaryOp::Mul if is_float => OpCode::MulFloat,
                        BinaryOp::Mul if is_long => OpCode::MulLong,
                        BinaryOp::Mul => OpCode::MulInt,
                        BinaryOp::Div if is_double => OpCode::DivDouble,
                        BinaryOp::Div if is_float => OpCode::DivFloat,
                        BinaryOp::Div if is_long => OpCode::DivLong,
                        BinaryOp::Div => OpCode::DivInt,
                        BinaryOp::Mod if is_double => OpCode::ModDouble,
                        BinaryOp::Mod if is_float => OpCode::ModFloat,
                        BinaryOp::Mod if is_long => OpCode::ModLong,
                        BinaryOp::Mod => OpCode::ModInt,
                        BinaryOp::Eq => OpCode::Eq,
                        BinaryOp::Ne => OpCode::Ne,
                        BinaryOp::Lt if is_double => OpCode::LtDouble,
                        BinaryOp::Lt if is_float => OpCode::LtFloat,
                        BinaryOp::Lt if is_long => OpCode::LtLong,
                        BinaryOp::Lt => OpCode::LtInt,
                        BinaryOp::Le if is_double => OpCode::LeDouble,
                        BinaryOp::Le if is_float => OpCode::LeFloat,
                        BinaryOp::Le if is_long => OpCode::LeLong,
                        BinaryOp::Le => OpCode::LeInt,
                        BinaryOp::Gt if is_double => OpCode::GtDouble,
                        BinaryOp::Gt if is_float => OpCode::GtFloat,
                        BinaryOp::Gt if is_long => OpCode::GtLong,
                        BinaryOp::Gt => OpCode::GtInt,
                        BinaryOp::Ge if is_double => OpCode::GeDouble,
                        BinaryOp::Ge if is_float => OpCode::GeFloat,
                        BinaryOp::Ge if is_long => OpCode::GeLong,
                        BinaryOp::Ge => OpCode::GeInt,
                        BinaryOp::BitAnd if is_long => OpCode::BitAndLong,
                        BinaryOp::BitAnd => OpCode::BitAnd,
                        BinaryOp::BitOr if is_long => OpCode::BitOrLong,
                        BinaryOp::BitOr => OpCode::BitOr,
                        BinaryOp::BitXor if is_long => OpCode::BitXorLong,
                        BinaryOp::BitXor => OpCode::BitXor,
                        BinaryOp::Shl if left.ty == Type::Long => OpCode::ShlLong,
                        BinaryOp::Shl => OpCode::ShlInt,
                        BinaryOp::Shr if left.ty == Type::Long => OpCode::ShrLong,
                        BinaryOp::Shr => OpCode::ShrInt,
                        BinaryOp::Ushr if left.ty == Type::Long => OpCode::UshrLong,
                        BinaryOp::Ushr => OpCode::UshrInt,
                        BinaryOp::And | BinaryOp::Or => unreachable!(),
                    };
                    self.emit(opcode, line);
                }
            },
            TypedExprKind::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                self.compile_expr(cond);
                let jump_else = self.emit_jump(OpCode::JumpIfFalse(0), cond.line);
                self.compile_expr(then_expr);
                let jump_end = self.emit_jump(OpCode::Jump(0), line);
                self.patch_jump(jump_else);
                self.compile_expr(else_expr);
                self.patch_jump(jump_end);
            }
            TypedExprKind::CallUser { func_id, args } => {
                for a in args {
                    self.compile_expr(a);
                }
                self.emit(OpCode::Call(*func_id, args.len() as u8), line);
            }
            TypedExprKind::CallBuiltin { builtin, args } => {
                for a in args {
                    self.compile_expr(a);
                }
                self.emit(OpCode::CallBuiltin(*builtin, args.len() as u8), line);
            }
            TypedExprKind::CallNative { name, args } => {
                for a in args {
                    self.compile_expr(a);
                }
                let name_idx = self.add_const(Constant::String(name.clone()));
                self.emit(OpCode::CallNative(name_idx, args.len() as u8), line);
                if expr.ty == Type::Void {
                    self.emit(OpCode::Pop, line);
                }
            }
            TypedExprKind::NewArray { elem, size } => {
                self.compile_expr(size);
                self.emit(OpCode::NewArray(*elem), line);
            }
            TypedExprKind::NewArray2D { elem, rows, cols } => {
                self.compile_expr(rows);
                self.compile_expr(cols);
                self.emit(OpCode::NewArray2D(*elem), line);
            }
            TypedExprKind::BuildArray(elements) => {
                for el in elements {
                    self.compile_expr(el);
                }
                self.emit(OpCode::BuildArray(elements.len() as u16), line);
            }
            TypedExprKind::BuildList(elements) => {
                for el in elements {
                    self.compile_expr(el);
                }
                self.emit(OpCode::BuildList(elements.len() as u16), line);
            }
            TypedExprKind::BuildSet(elements) => {
                for el in elements {
                    self.compile_expr(el);
                }
                self.emit(OpCode::BuildSet(elements.len() as u16), line);
            }
            TypedExprKind::BuildMap(kv_pairs) => {
                for el in kv_pairs {
                    self.compile_expr(el);
                }
                self.emit(OpCode::BuildMap((kv_pairs.len() / 2) as u16), line);
            }
            TypedExprKind::ArrayGet { target, index } => {
                if let (TypedExprKind::LocalGet(arr_slot), TypedExprKind::LocalGet(idx_slot)) =
                    (&target.kind, &index.kind)
                {
                    self.emit(OpCode::ArrayGetLocal(*arr_slot, *idx_slot), line);
                } else {
                    self.compile_expr(target);
                    self.compile_expr(index);
                    self.emit(OpCode::ArrayGet, line);
                }
            }
            TypedExprKind::ArraySet {
                target,
                index,
                op,
                value,
            } => {
                if *op == AssignOp::Assign {
                    self.compile_expr(target);
                    self.compile_expr(index);
                    self.compile_expr(value);
                    self.emit(OpCode::ArraySet, line);
                } else {
                    // Evaluate target and index, read current value, apply op, then store back
                    self.compile_expr(target);
                    self.compile_expr(index);
                    self.compile_expr(target);
                    self.compile_expr(index);
                    self.emit(OpCode::ArrayGet, line);
                    self.compile_expr(value);
                    match (op, expr.ty) {
                        (AssignOp::AddAssign, Type::String) => self.emit(OpCode::ConcatStr, line),
                        (AssignOp::AddAssign, Type::Double) => self.emit(OpCode::AddDouble, line),
                        (AssignOp::AddAssign, Type::Float) => self.emit(OpCode::AddFloat, line),
                        (AssignOp::AddAssign, Type::Long) => self.emit(OpCode::AddLong, line),
                        (AssignOp::AddAssign, _) => self.emit(OpCode::AddInt, line),
                        (AssignOp::SubAssign, Type::Double) => self.emit(OpCode::SubDouble, line),
                        (AssignOp::SubAssign, Type::Float) => self.emit(OpCode::SubFloat, line),
                        (AssignOp::SubAssign, Type::Long) => self.emit(OpCode::SubLong, line),
                        (AssignOp::SubAssign, _) => self.emit(OpCode::SubInt, line),
                        (AssignOp::MulAssign, Type::Double) => self.emit(OpCode::MulDouble, line),
                        (AssignOp::MulAssign, Type::Float) => self.emit(OpCode::MulFloat, line),
                        (AssignOp::MulAssign, Type::Long) => self.emit(OpCode::MulLong, line),
                        (AssignOp::MulAssign, _) => self.emit(OpCode::MulInt, line),
                        (AssignOp::DivAssign, Type::Double) => self.emit(OpCode::DivDouble, line),
                        (AssignOp::DivAssign, Type::Float) => self.emit(OpCode::DivFloat, line),
                        (AssignOp::DivAssign, Type::Long) => self.emit(OpCode::DivLong, line),
                        (AssignOp::DivAssign, _) => self.emit(OpCode::DivInt, line),
                        (AssignOp::ModAssign, Type::Double) => self.emit(OpCode::ModDouble, line),
                        (AssignOp::ModAssign, Type::Float) => self.emit(OpCode::ModFloat, line),
                        (AssignOp::ModAssign, Type::Long) => self.emit(OpCode::ModLong, line),
                        (AssignOp::ModAssign, _) => self.emit(OpCode::ModInt, line),
                        (AssignOp::ShlAssign, Type::Long) => self.emit(OpCode::ShlLong, line),
                        (AssignOp::ShlAssign, _) => self.emit(OpCode::ShlInt, line),
                        (AssignOp::ShrAssign, Type::Long) => self.emit(OpCode::ShrLong, line),
                        (AssignOp::ShrAssign, _) => self.emit(OpCode::ShrInt, line),
                        (AssignOp::UShrAssign, Type::Long) => self.emit(OpCode::UshrLong, line),
                        (AssignOp::UShrAssign, _) => self.emit(OpCode::UshrInt, line),
                        (AssignOp::BitAndAssign, Type::Long) => self.emit(OpCode::BitAndLong, line),
                        (AssignOp::BitAndAssign, _) => self.emit(OpCode::BitAnd, line),
                        (AssignOp::BitOrAssign, Type::Long) => self.emit(OpCode::BitOrLong, line),
                        (AssignOp::BitOrAssign, _) => self.emit(OpCode::BitOr, line),
                        (AssignOp::BitXorAssign, Type::Long) => self.emit(OpCode::BitXorLong, line),
                        (AssignOp::BitXorAssign, _) => self.emit(OpCode::BitXor, line),
                        (AssignOp::Assign, _) => unreachable!(),
                    }
                    if expr.ty == Type::Char {
                        self.emit(OpCode::IntToChar, line);
                    }
                    self.emit(OpCode::ArraySet, line);
                }
            }
            TypedExprKind::ArrayLen(target) => {
                self.compile_expr(target);
                self.emit(OpCode::ArrayLen, line);
            }
            TypedExprKind::NewObject {
                class_id,
                ctor_func_id,
                args,
            } => {
                // Push newly allocated object, duplicate it so constructor consumes one as `this`
                // and the other remains as the expression value.
                self.emit(OpCode::NewObject(*class_id), line);
                self.emit(OpCode::Dup, line);
                for a in args {
                    self.compile_expr(a);
                }
                self.emit(OpCode::Call(*ctor_func_id, (args.len() + 1) as u8), line);
            }
            TypedExprKind::GetField { target, field_idx } => {
                self.compile_expr(target);
                self.emit(OpCode::GetField(*field_idx), line);
            }
            TypedExprKind::SetField {
                target,
                field_idx,
                op,
                value,
            } => {
                if *op == AssignOp::Assign {
                    self.compile_expr(target);
                    self.compile_expr(value);
                    self.emit(OpCode::SetField(*field_idx), line);
                } else {
                    self.compile_expr(target);
                    self.emit(OpCode::Dup, line);
                    self.emit(OpCode::GetField(*field_idx), line);
                    self.compile_expr(value);
                    match (op, expr.ty) {
                        (AssignOp::AddAssign, Type::String) => self.emit(OpCode::ConcatStr, line),
                        (AssignOp::AddAssign, Type::Double) => self.emit(OpCode::AddDouble, line),
                        (AssignOp::AddAssign, Type::Float) => self.emit(OpCode::AddFloat, line),
                        (AssignOp::AddAssign, Type::Long) => self.emit(OpCode::AddLong, line),
                        (AssignOp::AddAssign, _) => self.emit(OpCode::AddInt, line),
                        (AssignOp::SubAssign, Type::Double) => self.emit(OpCode::SubDouble, line),
                        (AssignOp::SubAssign, Type::Float) => self.emit(OpCode::SubFloat, line),
                        (AssignOp::SubAssign, Type::Long) => self.emit(OpCode::SubLong, line),
                        (AssignOp::SubAssign, _) => self.emit(OpCode::SubInt, line),
                        (AssignOp::MulAssign, Type::Double) => self.emit(OpCode::MulDouble, line),
                        (AssignOp::MulAssign, Type::Float) => self.emit(OpCode::MulFloat, line),
                        (AssignOp::MulAssign, Type::Long) => self.emit(OpCode::MulLong, line),
                        (AssignOp::MulAssign, _) => self.emit(OpCode::MulInt, line),
                        (AssignOp::DivAssign, Type::Double) => self.emit(OpCode::DivDouble, line),
                        (AssignOp::DivAssign, Type::Float) => self.emit(OpCode::DivFloat, line),
                        (AssignOp::DivAssign, Type::Long) => self.emit(OpCode::DivLong, line),
                        (AssignOp::DivAssign, _) => self.emit(OpCode::DivInt, line),
                        (AssignOp::ModAssign, Type::Double) => self.emit(OpCode::ModDouble, line),
                        (AssignOp::ModAssign, Type::Float) => self.emit(OpCode::ModFloat, line),
                        (AssignOp::ModAssign, Type::Long) => self.emit(OpCode::ModLong, line),
                        (AssignOp::ModAssign, _) => self.emit(OpCode::ModInt, line),
                        (AssignOp::ShlAssign, Type::Long) => self.emit(OpCode::ShlLong, line),
                        (AssignOp::ShlAssign, _) => self.emit(OpCode::ShlInt, line),
                        (AssignOp::ShrAssign, Type::Long) => self.emit(OpCode::ShrLong, line),
                        (AssignOp::ShrAssign, _) => self.emit(OpCode::ShrInt, line),
                        (AssignOp::UShrAssign, Type::Long) => self.emit(OpCode::UshrLong, line),
                        (AssignOp::UShrAssign, _) => self.emit(OpCode::UshrInt, line),
                        (AssignOp::BitAndAssign, Type::Long) => self.emit(OpCode::BitAndLong, line),
                        (AssignOp::BitAndAssign, _) => self.emit(OpCode::BitAnd, line),
                        (AssignOp::BitOrAssign, Type::Long) => self.emit(OpCode::BitOrLong, line),
                        (AssignOp::BitOrAssign, _) => self.emit(OpCode::BitOr, line),
                        (AssignOp::BitXorAssign, Type::Long) => self.emit(OpCode::BitXorLong, line),
                        (AssignOp::BitXorAssign, _) => self.emit(OpCode::BitXor, line),
                        (AssignOp::Assign, _) => unreachable!(),
                    }
                    self.emit(OpCode::SetField(*field_idx), line);
                }
            }
            TypedExprKind::CallVirtual {
                receiver,
                method_name,
                args,
            } => {
                self.compile_expr(receiver);
                for a in args {
                    self.compile_expr(a);
                }
                let name_idx = self.add_const(Constant::String(method_name.clone()));
                self.emit(
                    OpCode::CallVirtual(name_idx, (args.len() + 1) as u8),
                    line,
                );
            }
            TypedExprKind::MakeClosure {
                func_id,
                capture_slots,
            } => {
                for &slot in capture_slots {
                    self.emit(OpCode::LoadLocal(slot), line);
                }
                self.emit(OpCode::MakeClosure(*func_id, capture_slots.len() as u8), line);
            }
            TypedExprKind::CallClosure { callee, args } => {
                self.compile_expr(callee);
                for a in args {
                    self.compile_expr(a);
                }
                self.emit(OpCode::CallClosure(args.len() as u8), line);
            }
            TypedExprKind::SwitchExpr {
                selector,
                selector_slot,
                arms,
            } => {
                self.compile_expr(selector);
                self.emit(OpCode::StoreLocal(*selector_slot), selector.line);

                let mut arm_dispatch_jumps: Vec<Vec<usize>> = vec![Vec::new(); arms.len()];
                let mut default_arm_idx: Option<usize> = None;

                for (i, arm) in arms.iter().enumerate() {
                    self.compile_switch_labels(
                        *selector_slot,
                        &arm.labels,
                        i,
                        &mut arm_dispatch_jumps[i],
                        &mut default_arm_idx,
                    );
                }

                let default_or_end = self.emit_jump(OpCode::Jump(0), line);

                self.loops.push(LoopContext {
                    label: self.pending_label.take(),
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                    continue_target: None,
                    is_switch: true,
                });

                let mut end_jumps = Vec::new();
                for (i, arm) in arms.iter().enumerate() {
                    for j in &arm_dispatch_jumps[i] {
                        self.patch_jump(*j);
                    }
                    if default_arm_idx == Some(i) {
                        self.patch_jump(default_or_end);
                    }
                    match &arm.body {
                        TypedSwitchExprBody::Expr(e) => {
                            self.compile_expr(e);
                            end_jumps.push(self.emit_jump(OpCode::Jump(0), line));
                        }
                        TypedSwitchExprBody::Block(stmts) => {
                            for s in stmts {
                                self.compile_stmt(s);
                            }
                            end_jumps.push(self.emit_jump(OpCode::Jump(0), line));
                        }
                    }
                }

                let ctx = self.loops.pop().unwrap();
                if default_arm_idx.is_none() {
                    self.patch_jump(default_or_end);
                    self.emit(OpCode::PushNull, line);
                }
                for ej in end_jumps {
                    self.patch_jump(ej);
                }
                for bj in ctx.break_jumps {
                    self.patch_jump(bj);
                }
            }
        }
    }

    fn compile_switch_labels(
        &mut self,
        selector_slot: u16,
        labels: &[TypedSwitchLabel],
        arm_idx: usize,
        dispatch_jumps: &mut Vec<usize>,
        default_arm_idx: &mut Option<usize>,
    ) {
        if labels.is_empty() {
            *default_arm_idx = Some(arm_idx);
            return;
        }
        for lbl in labels {
            match lbl {
                TypedSwitchLabel::Default => {
                    *default_arm_idx = Some(arm_idx);
                }
                TypedSwitchLabel::Null => {
                    self.emit(OpCode::LoadLocal(selector_slot), 0);
                    self.emit(OpCode::PushNull, 0);
                    self.emit(OpCode::Eq, 0);
                    let j = self.emit_jump(OpCode::JumpIfTrue(0), 0);
                    dispatch_jumps.push(j);
                }
                TypedSwitchLabel::Expr(e) => {
                    self.emit(OpCode::LoadLocal(selector_slot), e.line);
                    self.compile_expr(e);
                    if e.ty == Type::String {
                        let name_idx = self.add_const(Constant::String("Objects::equals".to_string()));
                        self.emit(OpCode::CallNative(name_idx, 2), e.line);
                    } else {
                        self.emit(OpCode::Eq, e.line);
                    }
                    let j = self.emit_jump(OpCode::JumpIfTrue(0), e.line);
                    dispatch_jumps.push(j);
                }
                TypedSwitchLabel::TypePattern {
                    tag,
                    binding_slot,
                    guard,
                    line,
                } => {
                    self.emit(OpCode::LoadLocal(selector_slot), *line);
                    self.emit(OpCode::InstanceOf(*tag), *line);
                    let skip = self.emit_jump(OpCode::JumpIfFalse(0), *line);
                    self.emit(OpCode::LoadLocal(selector_slot), *line);
                    self.emit(OpCode::StoreLocal(*binding_slot), *line);
                    if let Some(g) = guard {
                        self.compile_expr(g);
                        let j = self.emit_jump(OpCode::JumpIfTrue(0), g.line);
                        dispatch_jumps.push(j);
                    } else {
                        let j = self.emit_jump(OpCode::Jump(0), *line);
                        dispatch_jumps.push(j);
                    }
                    self.patch_jump(skip);
                }
                TypedSwitchLabel::RecordPattern {
                    pattern,
                    guard,
                    line,
                } => {
                    let mut fail_jumps = Vec::new();
                    self.compile_pattern_check(selector_slot, pattern, &mut fail_jumps, *line);
                    if let Some(g) = guard {
                        self.compile_expr(g);
                        let j = self.emit_jump(OpCode::JumpIfTrue(0), g.line);
                        dispatch_jumps.push(j);
                    } else {
                        let j = self.emit_jump(OpCode::Jump(0), *line);
                        dispatch_jumps.push(j);
                    }
                    for fj in fail_jumps {
                        self.patch_jump(fj);
                    }
                }
            }
        }
    }

    fn compile_pattern_check(
        &mut self,
        val_slot: u16,
        pat: &TypedPattern,
        fail_jumps: &mut Vec<usize>,
        line: u32,
    ) {
        match pat {
            TypedPattern::Binding { tag, slot } => {
                if let Some(t) = tag {
                    self.emit(OpCode::LoadLocal(val_slot), line);
                    self.emit(OpCode::InstanceOf(*t), line);
                    fail_jumps.push(self.emit_jump(OpCode::JumpIfFalse(0), line));
                }
                if let Some(s) = slot {
                    self.emit(OpCode::LoadLocal(val_slot), line);
                    self.emit(OpCode::StoreLocal(*s), line);
                }
            }
            TypedPattern::Record { tag, components } => {
                self.emit(OpCode::LoadLocal(val_slot), line);
                self.emit(OpCode::InstanceOf(*tag), line);
                fail_jumps.push(self.emit_jump(OpCode::JumpIfFalse(0), line));
                for (field_idx, temp_slot, sub_pat) in components {
                    if matches!(sub_pat, TypedPattern::Binding { tag: None, slot: None }) {
                        continue;
                    }
                    self.emit(OpCode::LoadLocal(val_slot), line);
                    self.emit(OpCode::GetField(*field_idx), line);
                    if let TypedPattern::Binding { tag: None, slot: Some(s) } = sub_pat {
                        self.emit(OpCode::StoreLocal(*s), line);
                    } else {
                        self.emit(OpCode::StoreLocal(*temp_slot), line);
                        self.compile_pattern_check(*temp_slot, sub_pat, fail_jumps, line);
                    }
                }
            }
        }
    }

    fn emit(&mut self, op: OpCode, line: u32) {
        self.code.push(op);
        self.lines.push(line);
    }

    fn emit_jump(&mut self, op: OpCode, line: u32) -> usize {
        let idx = self.code.len();
        self.code.push(op);
        self.lines.push(line);
        idx
    }

    fn compile_expr_stmt(&mut self, expr: &TypedExpr) {
        let line = expr.line;
        match &expr.kind {
            TypedExprKind::Update { slot, op, .. } if expr.ty == Type::Int => {
                let delta = match op {
                    UpdateOp::Inc => 1,
                    UpdateOp::Dec => -1,
                };
                self.emit(OpCode::IncLocalInt(*slot, delta), line);
                return;
            }
            TypedExprKind::Update { slot, op, .. } if expr.ty == Type::Long => {
                let delta = match op {
                    UpdateOp::Inc => 1,
                    UpdateOp::Dec => -1,
                };
                self.emit(OpCode::IncLocalLong(*slot, delta), line);
                return;
            }
            TypedExprKind::Assign { slot, op, value } => match (op, expr.ty) {
                (AssignOp::Assign, _) => {
                    self.compile_expr(value);
                    self.emit(OpCode::StoreLocal(*slot), line);
                    return;
                }
                (AssignOp::AddAssign, Type::Int) => {
                    if let TypedExprKind::IntLit(k) = value.kind {
                        self.emit(OpCode::IncLocalInt(*slot, k), line);
                    } else {
                        self.compile_expr(value);
                        self.emit(OpCode::AddAssignLocalInt(*slot), line);
                    }
                    return;
                }
                (AssignOp::SubAssign, Type::Int) => {
                    if let TypedExprKind::IntLit(k) = value.kind {
                        if k != i32::MIN {
                            self.emit(OpCode::IncLocalInt(*slot, -k), line);
                            return;
                        }
                    }
                }
                (AssignOp::AddAssign, Type::Long) => {
                    if let TypedExprKind::LongLit(k) = value.kind {
                        if let Ok(k32) = i32::try_from(k) {
                            self.emit(OpCode::IncLocalLong(*slot, k32), line);
                            return;
                        }
                    }
                    self.compile_expr(value);
                    self.emit(OpCode::AddAssignLocalLong(*slot), line);
                    return;
                }
                (AssignOp::AddAssign, Type::Double) => {
                    self.compile_expr(value);
                    self.emit(OpCode::AddAssignLocalDouble(*slot), line);
                    return;
                }
                _ => {}
            },
            TypedExprKind::ArraySet {
                target,
                index,
                op: AssignOp::Assign,
                value,
            } => {
                if let (TypedExprKind::LocalGet(arr_slot), TypedExprKind::LocalGet(idx_slot)) =
                    (&target.kind, &index.kind)
                {
                    self.compile_expr(value);
                    self.emit(OpCode::ArraySetLocalPop(*arr_slot, *idx_slot), line);
                    return;
                }
            }
            _ => {}
        }
        self.compile_expr(expr);
        if expr.ty != Type::Void {
            self.emit(OpCode::Pop, line);
        }
    }

    fn compile_jump_if_false(&mut self, cond: &TypedExpr) -> usize {
        if let TypedExprKind::Binary { op, left, right } = &cond.kind {
            if left.ty == Type::Int && right.ty == Type::Int {
                match (op, &left.kind, &right.kind) {
                    (BinaryOp::Lt, TypedExprKind::LocalGet(a), TypedExprKind::LocalGet(b)) => {
                        return self.emit_jump(OpCode::JumpIfGeLocalInt(*a, *b, 0), cond.line);
                    }
                    (BinaryOp::Le, TypedExprKind::LocalGet(a), TypedExprKind::LocalGet(b)) => {
                        return self.emit_jump(OpCode::JumpIfGtLocalInt(*a, *b, 0), cond.line);
                    }
                    (BinaryOp::Lt, TypedExprKind::LocalGet(a), TypedExprKind::IntLit(k)) => {
                        return self.emit_jump(OpCode::JumpIfGeLocalIntConst(*a, *k, 0), cond.line);
                    }
                    (BinaryOp::Le, TypedExprKind::LocalGet(a), TypedExprKind::IntLit(k)) => {
                        return self.emit_jump(OpCode::JumpIfGtLocalIntConst(*a, *k, 0), cond.line);
                    }
                    _ => {}
                }
            } else if left.ty == Type::Long && right.ty == Type::Long {
                match (op, &left.kind, &right.kind) {
                    (BinaryOp::Lt, TypedExprKind::LocalGet(a), TypedExprKind::LocalGet(b)) => {
                        return self.emit_jump(OpCode::JumpIfGeLocalLong(*a, *b, 0), cond.line);
                    }
                    (BinaryOp::Le, TypedExprKind::LocalGet(a), TypedExprKind::LocalGet(b)) => {
                        return self.emit_jump(OpCode::JumpIfGtLocalLong(*a, *b, 0), cond.line);
                    }
                    _ => {}
                }
            }
        }
        self.compile_expr(cond);
        self.emit_jump(OpCode::JumpIfFalse(0), cond.line)
    }

    fn patch_jump(&mut self, jump_idx: usize) {
        let target = self.code.len();
        let offset = (target as isize) - ((jump_idx + 1) as isize);
        let offset = offset as i32;
        match &mut self.code[jump_idx] {
            OpCode::Jump(o)
            | OpCode::JumpIfFalse(o)
            | OpCode::JumpIfTrue(o)
            | OpCode::EnterTry(_, o)
            | OpCode::JumpIfGeLocalInt(_, _, o)
            | OpCode::JumpIfGtLocalInt(_, _, o)
            | OpCode::JumpIfGeLocalIntConst(_, _, o)
            | OpCode::JumpIfGtLocalIntConst(_, _, o)
            | OpCode::JumpIfGeLocalLong(_, _, o)
            | OpCode::JumpIfGtLocalLong(_, _, o) => *o = offset,
            _ => unreachable!("attempted to patch non-jump instruction"),
        }
    }

    fn emit_loop(&mut self, loop_start: usize, line: u32) {
        let offset = (loop_start as isize) - ((self.code.len() + 1) as isize);
        self.emit(OpCode::Jump(offset as i32), line);
    }

    fn add_const(&mut self, c: Constant) -> u16 {
        if let Some(pos) = self.constants.iter().position(|x| x == &c) {
            return pos as u16;
        }
        let idx = self.constants.len() as u16;
        self.constants.push(c);
        idx
    }
}
