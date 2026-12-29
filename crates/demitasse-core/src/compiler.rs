use crate::ast::{AssignOp, BinaryOp, UnaryOp, UpdateOp};
use crate::bytecode::{
    TypeTag,
    BuiltinId, BytecodeProgram, Constant, FunctionChunk, OpCode, NO_DEFAULT_METHOD,
};
use crate::sema::{
    TypedExpr, TypedExprKind, TypedFunction, TypedComponent, TypedPattern, TypedPlace, TypedProgram, TypedStmt, TypedStmtKind,
    TypedSwitchExprBody, TypedSwitchLabel, CAPTURE_SLOT_BASE,
};
use crate::types::Type;
use crate::bytecode::ClassMeta;
use crate::sema::GlobalLabel;
use std::collections::HashMap;

mod null_notes;
use null_notes::{is_multi_decl, NullNotes};

/// ラベルを、文そのもの（ループか switch）が受け持つか
fn is_jump_target(stmt: &TypedStmt) -> bool {
    matches!(
        stmt.kind,
        TypedStmtKind::While { .. }
            | TypedStmtKind::DoWhile { .. }
            | TypedStmtKind::For { .. }
            | TypedStmtKind::ForEach { .. }
            | TypedStmtKind::Switch { .. }
    )
}

struct LoopContext {
    label: Option<String>,
    break_jumps: Vec<usize>,
    continue_jumps: Vec<usize>,
    /// If Some(target), `continue` jumps directly backwards to `target`.
    /// If None, `continue` jumps are patched later (for `for` update / `do-while` cond).
    continue_target: Option<usize>,
    /// `true` for `switch` (captures `break` only; `continue` targets enclosing loop)
    is_switch: bool,
    /// switch 式（`yield` の行き先）
    is_switch_expr: bool,
    /// ループでも switch でもない、ラベル付きの文（`break ラベル` だけが対象にする）
    is_block: bool,
}

/// 中にいる `try`。途中で抜けるときは、有効な catch を外して `finally` を実行する
struct FinallyContext {
    /// `finally` の中身。なければ空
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
    /// クラスごとの「初回利用時に実行すべき static 初期化があるか」（親クラスの分を含む）
    needs_init: Vec<bool>,
    /// func_id ごとの（所属クラス, static か）
    function_owners: Vec<Option<(u16, bool)>>,
    current_owner: Option<u16>,
    classes: Vec<ClassMeta>,
    class_origins: Vec<u16>,
    global_labels: HashMap<u16, GlobalLabel>,
    field_classes: HashMap<(u16, String), String>,
    abstract_methods: HashMap<(u16, String), u16>,
    nulls: NullNotes,
    /// トップレベルの、static でないメソッド
    instance_functions: std::collections::HashSet<u16>,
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
            needs_init: Vec::new(),
            function_owners: Vec::new(),
            current_owner: None,
            classes: Vec::new(),
            class_origins: Vec::new(),
            global_labels: HashMap::new(),
            field_classes: HashMap::new(),
            abstract_methods: HashMap::new(),
            nulls: NullNotes::default(),
            instance_functions: Default::default(),
        }
    }

    fn alloc_temp_slot(&mut self) -> u16 {
        let s = self.next_temp_slot;
        self.next_temp_slot += 1;
        s
    }

    pub fn compile(mut self, program: &TypedProgram) -> BytecodeProgram {
        self.needs_init = (0..program.classes.len())
            .map(|i| {
                let mut cur = Some(i);
                while let Some(c) = cur {
                    if program.classes[c].clinit_func_id.is_some() {
                        return true;
                    }
                    cur = program.classes[c].parent.map(usize::from);
                }
                false
            })
            .collect();
        self.function_owners = program.function_owners.clone();
        self.classes = program.classes.clone();
        self.class_origins = program.class_origins.clone();
        self.global_labels = program.global_labels.clone();
        self.field_classes = program.field_classes.clone();
        self.abstract_methods = program.abstract_methods.clone();
        self.note_methods(program);
        let is_instance = |(id, f): (usize, &TypedFunction)| {
            let is_top_level = program.function_owners.get(id).is_some_and(|o| o.is_none()) && !f.name.starts_with('<');
            (is_top_level && f.frame.has_this).then_some(id as u16)
        };
        self.instance_functions = program.functions.iter().enumerate().filter_map(is_instance).collect();
        let mut functions = Vec::with_capacity(program.functions.len());
        for (id, f) in program.functions.iter().enumerate() {
            let owner = self.function_owners.get(id).copied().flatten();
            self.current_owner = owner.map(|(cid, _)| cid);
            // main を持つクラスは、main の実行前に初期化される（JVMS 5.5）
            let init_first = owner
                .map(|(cid, _)| cid)
                .filter(|&cid| id == program.entry_function as usize && self.needs_init[cid as usize]);
            let mut chunk = self.compile_function(f, init_first, false);
            if f.capture_count > 0 || f.name.starts_with("<lambda") {
                // `this` を使うラムダ式では、ローカル変数の番号が1つずれる
                if self.nulls.uses_this && !f.frame.captures.iter().any(|c| c.is_this) {
                    chunk = self.compile_function(f, init_first, true);
                }
            }
            functions.push(chunk);
        }
        BytecodeProgram {
            constants: self.constants,
            functions,
            classes: program.classes.clone(),
            global_count: program.global_count,
            closure_kinds: program.closure_kinds.clone(),
            primitive_globals: program.primitive_globals.clone(),
            global_owner_class: program.global_owner_class.clone(),
            init_function: program.init_function,
            entry_function: program.entry_function,
            files: Vec::new(),
        }
    }

    fn compile_function(&mut self, func: &TypedFunction, init_first: Option<u16>, uses_this: bool) -> FunctionChunk {
        self.code.clear();
        self.lines.clear();
        self.loops.clear();
        self.finally_stack.clear();
        self.next_temp_slot = func.local_count;
        self.nulls.notes.clear();
        self.start_frame(func, uses_this);

        if let Some(cid) = init_first {
            let line = func.body.first().map(|s| s.line).unwrap_or(1);
            self.emit(OpCode::InitClass(cid), line);
        }
        for stmt in &func.body {
            self.compile_stmt(stmt);
        }

        // Ensure implicit return for void functions
        if func.return_type == Type::Void {
            let last_line = self.lines.last().copied().unwrap_or(1);
            self.emit(OpCode::ReturnVoid, last_line);
        }

        let captures = u16::from(func.capture_count);
        if captures > 0 {
            // 捕捉した変数は、VM が引数の直後のスロットに置く
            let params = u16::from(func.param_count) - captures;
            for op in &mut self.code {
                op.remap_locals(|slot| {
                    if slot >= CAPTURE_SLOT_BASE {
                        params + (slot - CAPTURE_SLOT_BASE)
                    } else if slot >= params {
                        slot + captures
                    } else {
                        slot
                    }
                });
            }
        }

        FunctionChunk {
            name: func.name.clone(),
            param_count: func.param_count,
            local_count: self.next_temp_slot.max(func.local_count) + captures,
            code: std::mem::take(&mut self.code),
            lines: std::mem::take(&mut self.lines),
            null_notes: std::mem::take(&mut self.nulls.notes),
        }
    }

    fn compile_stmt(&mut self, stmt: &TypedStmt) {
        // `if (!(o instanceof String s)) return;` の `s` は、後ろの文でも使える
        let is_scope = match &stmt.kind {
            TypedStmtKind::Block(stmts) => !is_multi_decl(stmts),
            TypedStmtKind::If { cond, .. } => !matches!(cond.kind, TypedExprKind::Unary { op: UnaryOp::Not, .. }),
            TypedStmtKind::For { .. }
            | TypedStmtKind::ForEach { .. }
            | TypedStmtKind::While { .. }
            | TypedStmtKind::DoWhile { .. }
            | TypedStmtKind::Switch { .. }
            | TypedStmtKind::TryCatch { .. } => true,
            _ => false,
        };
        if is_scope {
            self.in_scope(|c| c.compile_stmt_in_scope(stmt));
        } else {
            self.compile_stmt_in_scope(stmt);
        }
    }

    fn compile_stmts_in_scope(&mut self, stmts: &[TypedStmt]) {
        self.in_scope(|c| stmts.iter().for_each(|s| c.compile_stmt(s)));
    }

    fn compile_stmt_in_scope(&mut self, stmt: &TypedStmt) {
        let line = stmt.line;
        match &stmt.kind {
            TypedStmtKind::Empty => {}
            TypedStmtKind::Block(stmts) => {
                for s in stmts {
                    self.compile_stmt(s);
                    if matches!(&s.kind, TypedStmtKind::ExprStmt(TypedExpr { kind: TypedExprKind::CallNative { name, .. }, .. }) if name == crate::parser::LOCK_CHECK) {
                        self.skip_locals(1);
                    }
                }
            }
            TypedStmtKind::VarDecl { slot, ty, init, width, declared } => {
                self.declare_local(*slot, *width, declared.as_ref());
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
                    is_switch_expr: false,
                    is_block: false,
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
                    is_switch_expr: false,
                    is_block: false,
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
                    is_switch_expr: false,
                    is_block: false,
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
                unboxes_item,
                iterable,
                is_list,
                is_queue,
                iter_slot,
                idx_slot,
                mod_slot,
                item_slot,
                body,
            } => {
                // iter_slot = iterable; idx_slot = 0;
                self.compile_expr(iterable);
                let first_local = self.skip_locals(if *is_list { 1 } else { 3 });
                self.emit(OpCode::StoreLocal(*iter_slot), line);
                self.emit(OpCode::PushInt(0), line);
                self.emit(OpCode::StoreLocal(*idx_slot), line);
                if *is_list {
                    self.emit(OpCode::LoadLocal(*iter_slot), line);
                    self.emit(OpCode::CallBuiltin(BuiltinId::ListModCount, 1), line);
                    self.note_iterator(iterable);
                    self.emit(OpCode::StoreLocal(*mod_slot), line);
                }

                // cond: hasNext() -> for list: idx != size (matches JDK ArrayList.Itr.hasNext); for array: idx < len
                let cond_start = self.code.len();
                self.emit(OpCode::LoadLocal(*idx_slot), line);
                self.emit(OpCode::LoadLocal(*iter_slot), line);
                if *is_list {
                    self.emit(OpCode::CallBuiltin(BuiltinId::ListSize, 1), line);
                    // `PriorityQueue` は、要素が減って行き過ぎたら終わる
                    self.emit(if *is_queue { OpCode::LtInt } else { OpCode::Ne }, line);
                } else {
                    self.emit(OpCode::ArrayLen, line);
                    self.note_copied_array(first_local);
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
                if *unboxes_item {
                    self.emit(OpCode::UnboxCheck, line);
                }
                self.emit(OpCode::StoreLocal(*item_slot), line);
                self.declare_local(*item_slot, 1, None);

                self.loops.push(LoopContext {
                    label: self.pending_label.take(),
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                    continue_target: None,
                    is_switch: false,
                    is_switch_expr: false,
                    is_block: false,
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
                ..
            } => {
                // 1. Evaluate selector and store in hidden local slot
                self.compile_switch_selector(selector, *selector_slot, arms.iter().flat_map(|a| &a.labels));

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
                    is_switch_expr: false,
                    is_block: false,
                });

                let mut end_jumps = Vec::new();
                for (i, arm) in arms.iter().enumerate() {
                    for j in &arm_dispatch_jumps[i] {
                        self.patch_jump(*j);
                    }
                    if default_arm_idx == Some(i) {
                        self.patch_jump(default_or_end_jump);
                    }
                    if arm.is_arrow {
                        self.compile_stmts_in_scope(&arm.body);
                    } else {
                        for s in &arm.body {
                            self.compile_stmt(s);
                        }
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

                self.finally_stack.push(FinallyContext {
                    stmts: finally_body.clone().unwrap_or_default(),
                    loop_depth_at_entry: self.loops.len(),
                    active_handlers: catches.len() as u8 + u8::from(finally_body.is_some()),
                });

                self.compile_stmts_in_scope(try_body);

                if !catches.is_empty() {
                    self.emit(OpCode::LeaveTry(catches.len() as u8), line);
                }

                // Jump over catch clauses after normal try completion
                let mut end_jumps = Vec::new();
                if !catches.is_empty() {
                    end_jumps.push(self.emit_jump(OpCode::Jump(0), line));
                }

                if let Some(top) = self.finally_stack.last_mut() {
                    top.active_handlers = u8::from(finally_body.is_some());
                }

                for (i, c) in catches.iter().enumerate() {
                    self.patch_jump(enter_jumps[i]);
                    let remaining_siblings = (catches.len() - 1 - i) as u8;
                    if remaining_siblings > 0 {
                        self.emit(OpCode::LeaveTry(remaining_siblings), line);
                    }
                    // VM pushes the exception value onto the stack
                    self.emit(OpCode::StoreLocal(c.var_slot), line);
                    self.in_scope(|compiler| {
                        compiler.declare_local(c.var_slot, 1, None);
                        for s in &c.body {
                            compiler.compile_stmt(s);
                        }
                    });
                    if i + 1 < catches.len() {
                        end_jumps.push(self.emit_jump(OpCode::Jump(0), line));
                    }
                }

                for ej in end_jumps {
                    self.patch_jump(ej);
                }

                self.finally_stack.pop();

                if let (Some(fb), Some(f_jump)) = (finally_body, finally_ex_jump) {
                    // Normal completion path: pop outer finally Throwable handler, run finally, jump past rethrow
                    self.emit(OpCode::LeaveTry(1), line);
                    self.compile_stmts_in_scope(fb);
                    let after_finally = self.emit_jump(OpCode::Jump(0), line);

                    // Exception path: save thrown exception, run finally, rethrow
                    self.patch_jump(f_jump);
                    let ex_slot = self.alloc_temp_slot();
                    self.emit(OpCode::StoreLocal(ex_slot), line);
                    self.skip_used_locals();
                    self.skip_locals(1);
                    self.compile_stmts_in_scope(fb);
                    self.emit(OpCode::LoadLocal(ex_slot), line);
                    self.emit(OpCode::Throw, line);

                    self.patch_jump(after_finally);
                }
            }
            TypedStmtKind::Throw(value) => {
                self.compile_expr(value);
                self.emit(OpCode::Throw, line);
                self.note_throw(value);
            }
            TypedStmtKind::Labeled { label, stmt } if !is_jump_target(stmt) => {
                self.loops.push(LoopContext {
                    label: Some(label.clone()),
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                    continue_target: None,
                    is_switch: true,
                    is_switch_expr: false,
                    is_block: true,
                });
                self.compile_stmt(stmt);
                let ctx = self.loops.pop().unwrap();
                for bj in ctx.break_jumps {
                    self.patch_jump(bj);
                }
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
                    self.loops.iter().rposition(|c| !c.is_block)
                };
                if let Some(t_idx) = target_idx {
                    self.leave_tries_inside(t_idx, line);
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
                    self.leave_tries_inside(loop_idx, line);
                    if let Some(target) = self.loops[loop_idx].continue_target {
                        self.emit_loop(target, line);
                    } else {
                        let j = self.emit_jump(OpCode::Jump(0), line);
                        self.loops[loop_idx].continue_jumps.push(j);
                    }
                }
            }
            TypedStmtKind::Return(expr_opt) => {
                if self.finally_stack.iter().any(|f| !f.stmts.is_empty()) {
                    let saved_local = self.skip_locals(0);
                    let ret_slot = expr_opt.as_ref().map(|expr| {
                        self.skip_locals(1);
                        self.compile_expr(expr);
                        let slot = self.alloc_temp_slot();
                        self.emit(OpCode::StoreLocal(slot), line);
                        slot
                    });
                    self.leave_tries(0, line);
                    self.release_locals(saved_local);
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
                let Some(target) = self.loops.iter().rposition(|c| c.is_switch_expr) else { return };
                if self.finally_stack.iter().any(|f| f.loop_depth_at_entry > target && !f.stmts.is_empty()) {
                    let saved_local = self.skip_locals(0);
                    self.skip_locals(1);
                    self.compile_expr(expr);
                    let slot = self.alloc_temp_slot();
                    self.emit(OpCode::StoreLocal(slot), line);
                    self.leave_tries_inside(target, line);
                    self.release_locals(saved_local);
                    self.emit(OpCode::LoadLocal(slot), line);
                } else {
                    self.compile_expr(expr);
                    self.leave_tries_inside(target, line);
                }
                let j = self.emit_jump(OpCode::Jump(0), line);
                self.loops[target].break_jumps.push(j);
            }
        }
    }

    /// `self.loops[target]` の中で始まった `try` を、内側から順に抜ける
    fn leave_tries_inside(&mut self, target: usize, line: u32) {
        let keep = self.finally_stack.iter().rposition(|f| f.loop_depth_at_entry <= target).map_or(0, |i| i + 1);
        self.leave_tries(keep, line);
    }

    /// 外側の `keep` 個を残して、`try` を抜ける。`finally` は、その `try` の外にある文として実行する
    fn leave_tries(&mut self, keep: usize, line: u32) {
        let mut left = Vec::new();
        while self.finally_stack.len() > keep {
            let Some(ctx) = self.finally_stack.pop() else { break };
            if ctx.active_handlers > 0 {
                self.emit(OpCode::LeaveTry(ctx.active_handlers), line);
            }
            let inner_loops = self.loops.split_off(ctx.loop_depth_at_entry);
            self.compile_stmts_in_scope(&ctx.stmts);
            self.loops.extend(inner_loops);
            left.push(ctx);
        }
        self.finally_stack.extend(left.into_iter().rev());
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
            TypedExprKind::GlobalGet(slot) => {
                self.nulls.uses_this |= self.global_labels.get(slot).is_some_and(|g| g.is_instance);
                self.emit(OpCode::LoadGlobal(*slot), line);
            }
            TypedExprKind::GlobalSet { slot, value } => {
                self.compile_expr(value);
                self.emit(OpCode::Dup, line);
                self.emit(OpCode::StoreGlobal(*slot), line);
            }
            TypedExprKind::CompoundAssign { .. } => self.compile_compound_assign(expr, true),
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
                self.emit_convert(*from, *to, line);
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
                self.note_unbox(expr);
            }
            TypedExprKind::InstanceOf { expr, tag, binding_slot } => {
                self.compile_expr(expr);
                if let Some(slot) = binding_slot {
                    self.declare_local(*slot, 1, None);
                    self.emit(OpCode::Dup, line);
                    self.emit(OpCode::StoreLocal(*slot), line);
                }
                self.emit(OpCode::InstanceOf(*tag), line);
                if let (TypeTag::CharSequence | TypeTag::Functional(_), Some(slot)) = (tag, binding_slot) {
                    let no_match = self.emit_jump(OpCode::JumpIfFalse(0), line);
                    self.bind_pattern(*slot, *slot, *tag, line);
                    self.emit(OpCode::PushTrue, line);
                    let end = self.emit_jump(OpCode::Jump(0), line);
                    self.patch_jump(no_match);
                    self.emit(OpCode::PushFalse, line);
                    self.patch_jump(end);
                }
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
                    if let Some(bin_op) = op.binary_op() {
                        self.emit(binary_opcode(bin_op, expr.ty), line);
                    }
                }
                // Assignment expression evaluates to the assigned value
                self.emit(OpCode::Dup, line);
                self.emit(OpCode::StoreLocal(*slot), line);
            }
            TypedExprKind::Binary { op: op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod), left, right }
                if boxed_operand(left).is_some() != boxed_operand(right).is_some() =>
            {
                // 片方だけがラッパー型なら、計算の命令が `null` を見つける
                let boxed = boxed_operand(left).or(boxed_operand(right));
                let plain = |e: &TypedExpr| Box::new(boxed_operand(e).unwrap_or(e).clone());
                let kind = TypedExprKind::Binary { op: *op, left: plain(left), right: plain(right) };
                self.compile_expr(&TypedExpr { kind, ty: expr.ty, line });
                if let Some(boxed) = boxed {
                    self.note_unbox(boxed);
                }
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
                    let calc_ty = if expr.ty == Type::String && *op == BinaryOp::Add {
                        Type::String
                    } else if matches!(op, BinaryOp::Shl | BinaryOp::Shr | BinaryOp::Ushr) {
                        left.ty
                    } else if left.ty == Type::Double || right.ty == Type::Double {
                        Type::Double
                    } else if left.ty == Type::Float || right.ty == Type::Float {
                        Type::Float
                    } else if left.ty == Type::Long || right.ty == Type::Long {
                        Type::Long
                    } else {
                        Type::Int
                    };
                    self.emit(binary_opcode(*op, calc_ty), line);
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
                // static メソッドの呼び出しは、所属クラスの初期化を引き起こす（JLS 12.4.1）
                if let Some(Some((cid, true))) = self.function_owners.get(*func_id as usize).copied() {
                    if self.current_owner != Some(cid) && self.needs_init[cid as usize] {
                        self.emit(OpCode::InitClass(cid), line);
                    }
                }
                self.emit(OpCode::Call(*func_id, args.len() as u8), line);
                self.nulls.uses_this |= self.instance_functions.contains(func_id);
            }
            TypedExprKind::CallBuiltin { builtin, args } => {
                for a in args {
                    self.compile_expr(a);
                }
                self.emit(OpCode::CallBuiltin(*builtin, args.len() as u8), line);
                self.note_call(expr);
            }
            TypedExprKind::TakeStream(slot) => {
                let check = self.add_const(Constant::String("Stream::take".to_string()));
                let used = self.add_const(Constant::String("Stream::used".to_string()));
                self.emit(OpCode::LoadLocal(*slot), line);
                self.emit(OpCode::CallNative(check, 1), line);
                self.emit(OpCode::CallNative(used, 0), line);
                self.emit(OpCode::StoreLocal(*slot), line);
            }
            TypedExprKind::ShareStream(slot) => {
                let share = self.add_const(Constant::String("Stream::share".to_string()));
                self.emit(OpCode::LoadLocal(*slot), line);
                self.emit(OpCode::CallNative(share, 1), line);
                self.emit(OpCode::Dup, line);
                self.emit(OpCode::StoreLocal(*slot), line);
            }
            TypedExprKind::CallNative { name, args } => {
                for a in args {
                    self.compile_expr(a);
                }
                let name_idx = self.add_const(Constant::String(name.clone()));
                self.emit(OpCode::CallNative(name_idx, args.len() as u8), line);
                self.note_call(expr);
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
            TypedExprKind::TagArray { array, array_type } => {
                self.compile_expr(array);
                self.emit(OpCode::TagArray(*array_type), line);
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
                self.note_array(target, false);
            }
            TypedExprKind::ArraySet {
                target,
                index,
                value,
            } => {
                self.compile_expr(target);
                self.compile_expr(index);
                self.compile_expr(value);
                self.emit(OpCode::ArraySet, line);
                self.note_array(target, true);
            }
            TypedExprKind::Discard(first, then) => {
                self.compile_expr(first);
                self.emit(OpCode::Pop, line);
                self.compile_expr(then);
            }
            TypedExprKind::ArrayLen(target) => {
                self.compile_expr(target);
                self.emit(OpCode::ArrayLen, line);
                self.note_length(target);
            }
            TypedExprKind::NewObject {
                class_id,
                ctor_func_id,
                args,
                captures,
            } => {
                // Push newly allocated object, duplicate it so constructor consumes one as `this`
                // and the other remains as the expression value.
                self.emit(OpCode::NewObject(*class_id), line);
                // 匿名クラスが捕捉した値は、コンストラクタより先に入れておく
                for (field_idx, value) in captures {
                    self.emit(OpCode::Dup, line);
                    self.compile_expr(value);
                    self.emit(OpCode::SetField(*field_idx), line);
                    self.emit(OpCode::Pop, line);
                }
                self.emit(OpCode::Dup, line);
                for a in args {
                    self.compile_expr(a);
                }
                self.emit(OpCode::Call(*ctor_func_id, (args.len() + 1) as u8), line);
            }
            TypedExprKind::GetField { target, field_idx } => {
                self.compile_expr(target);
                self.emit(OpCode::GetField(*field_idx), line);
                self.note_field(target, *field_idx, false);
            }
            TypedExprKind::SetField {
                target,
                field_idx,
                value,
            } => {
                self.compile_expr(target);
                self.compile_expr(value);
                self.emit(OpCode::SetField(*field_idx), line);
                self.note_field(target, *field_idx, true);
            }
            TypedExprKind::CallVirtual {
                receiver,
                method_name,
                args,
                default_func,
            } => {
                self.compile_expr(receiver);
                for a in args {
                    self.compile_expr(a);
                }
                let name_idx = self.add_const(Constant::String(method_name.clone()));
                self.emit(
                    OpCode::CallVirtual(
                        name_idx,
                        (args.len() + 1) as u8,
                        default_func.unwrap_or(NO_DEFAULT_METHOD),
                    ),
                    line,
                );
                self.note_call(expr);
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
                self.note_call(expr);
            }
            TypedExprKind::SwitchExpr {
                selector,
                selector_slot,
                arms,
            } => {
                let saved_local = self.skip_locals(0);
                self.compile_switch_selector(selector, *selector_slot, arms.iter().flat_map(|a| &a.labels));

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
                    is_switch_expr: true,
                    is_block: false,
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
                            self.compile_stmts_in_scope(stmts);
                            end_jumps.push(self.emit_jump(OpCode::Jump(0), line));
                        }
                    }
                }

                self.release_locals(saved_local);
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

    fn compile_switch_selector<'a>(
        &mut self,
        selector: &TypedExpr,
        selector_slot: u16,
        labels: impl Iterator<Item = &'a TypedSwitchLabel> + Clone,
    ) {
        self.compile_expr(selector);
        let is_plain = labels.clone().all(|l| matches!(l, TypedSwitchLabel::Expr(_) | TypedSwitchLabel::Default));
        // `case null` がなければ、null の switch は NullPointerException になる（JLS 14.11.3）
        if !labels.clone().any(|l| matches!(l, TypedSwitchLabel::Null)) {
            self.emit(OpCode::SwitchNullCheck, selector.line);
        }
        self.note_switch(selector, is_plain);
        self.emit(OpCode::StoreLocal(selector_slot), selector.line);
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
                    self.declare_local(*binding_slot, 1, None);
                    self.bind_pattern(selector_slot, *binding_slot, *tag, *line);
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

    /// パターンに合った値を変数に入れる。`CharSequence` は文字列として扱うので、`StringBuilder` の内容を文字列にする
    fn bind_pattern(&mut self, from: u16, to: u16, tag: TypeTag, line: u32) {
        self.emit(OpCode::LoadLocal(from), line);
        if tag == TypeTag::CharSequence {
            self.emit(OpCode::ToString, line);
        } else if let TypeTag::Functional(_) = tag {
            // `Runnable` を実装したオブジェクトを、関数として呼べる値にする
            self.emit(OpCode::CheckCast(tag), line);
        }
        self.emit(OpCode::StoreLocal(to), line);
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
                    self.declare_local(*s, 1, None);
                    self.bind_pattern(val_slot, *s, tag.unwrap_or(TypeTag::Object), line);
                }
            }
            TypedPattern::Record { tag, components } => {
                self.emit(OpCode::LoadLocal(val_slot), line);
                self.emit(OpCode::InstanceOf(*tag), line);
                fail_jumps.push(self.emit_jump(OpCode::JumpIfFalse(0), line));
                for TypedComponent { field, temp_slot, accessor, pattern: sub_pat } in components {
                    if matches!(sub_pat, TypedPattern::Binding { tag: None, slot: None }) {
                        continue;
                    }
                    self.emit(OpCode::LoadLocal(val_slot), line);
                    self.emit(accessor.map_or(OpCode::GetField(*field), |id| OpCode::Call(id, 1)), line);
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
                self.note_unbox_local(*slot, expr.ty, line);
                return;
            }
            TypedExprKind::Update { slot, op, .. } if expr.ty == Type::Long => {
                let delta = match op {
                    UpdateOp::Inc => 1,
                    UpdateOp::Dec => -1,
                };
                self.emit(OpCode::IncLocalLong(*slot, delta), line);
                self.note_unbox_local(*slot, expr.ty, line);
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
                        self.note_unbox_local(*slot, expr.ty, line);
                        return;
                    } else if keeps_locals(value) {
                        self.compile_expr(value);
                        self.emit(OpCode::AddAssignLocalInt(*slot), line);
                        return;
                    }
                }
                (AssignOp::SubAssign, Type::Int) => {
                    if let TypedExprKind::IntLit(k) = value.kind {
                        if k != i32::MIN {
                            self.emit(OpCode::IncLocalInt(*slot, -k), line);
                            self.note_unbox_local(*slot, expr.ty, line);
                            return;
                        }
                    }
                }
                (AssignOp::AddAssign, Type::Long) => {
                    if let TypedExprKind::LongLit(k) = value.kind {
                        if let Ok(k32) = i32::try_from(k) {
                            self.emit(OpCode::IncLocalLong(*slot, k32), line);
                            self.note_unbox_local(*slot, expr.ty, line);
                            return;
                        }
                    }
                    if keeps_locals(value) {
                        self.compile_expr(value);
                        self.emit(OpCode::AddAssignLocalLong(*slot), line);
                        return;
                    }
                }
                (AssignOp::AddAssign, Type::Double) if keeps_locals(value) => {
                    self.compile_expr(value);
                    self.emit(OpCode::AddAssignLocalDouble(*slot), line);
                    return;
                }
                _ => {}
            },
            TypedExprKind::CompoundAssign { .. } => {
                self.compile_compound_assign(expr, false);
                return;
            }
            TypedExprKind::ArraySet { target, index, value } if keeps_locals(value) => {
                if let (TypedExprKind::LocalGet(arr_slot), TypedExprKind::LocalGet(idx_slot)) =
                    (&target.kind, &index.kind)
                {
                    self.compile_expr(value);
                    self.emit(OpCode::ArraySetLocalPop(*arr_slot, *idx_slot), line);
                    self.note_array(target, true);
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

    /// 複合代入と `++` / `--`。対象の式（配列・添字・オブジェクト）は一度だけ評価する。
    /// `want_value` が false のときは、式の値をスタックに残さない。
    fn compile_compound_assign(&mut self, expr: &TypedExpr, want_value: bool) {
        let TypedExprKind::CompoundAssign {
            place,
            op,
            calc_ty,
            value,
            narrow_bits,
            is_postfix,
        } = &expr.kind
        else {
            return;
        };
        let line = expr.line;
        // 1. 対象の現在の値を積む
        match place {
            TypedPlace::Local(slot) => self.emit(OpCode::LoadLocal(*slot), line),
            TypedPlace::Global(slot) => self.emit(OpCode::LoadGlobal(*slot), line),
            TypedPlace::Field { target, field_idx } => {
                self.compile_expr(target);
                self.emit(OpCode::Dup, line);
                self.emit(OpCode::GetField(*field_idx), line);
                self.note_field(target, *field_idx, false);
            }
            TypedPlace::Array { target, index } => {
                self.compile_expr(target);
                self.compile_expr(index);
                if let (TypedExprKind::LocalGet(t), TypedExprKind::LocalGet(i)) = (&target.kind, &index.kind) {
                    self.emit(OpCode::ArrayGetLocal(*t, *i), line);
                } else {
                    self.emit(OpCode::Dup2, line);
                    self.emit(OpCode::ArrayGet, line);
                }
                self.note_array(target, false);
            }
        }
        let old_value = (*is_postfix && want_value).then(|| {
            let slot = self.alloc_temp_slot();
            self.emit(OpCode::Dup, line);
            self.emit(OpCode::StoreLocal(slot), line);
            slot
        });
        // 2. 計算して、対象の型に戻す（JLS 15.26.2 の暗黙の縮小変換）
        self.emit_convert(expr.ty, *calc_ty, line);
        self.compile_expr(value);
        self.emit(binary_opcode(*op, *calc_ty), line);
        self.emit_convert(*calc_ty, expr.ty, line);
        match narrow_bits {
            8 => self.emit(OpCode::IntToByte, line),
            16 => self.emit(OpCode::IntToShort, line),
            _ => {}
        }
        // 3. 書き戻す
        let keep_new = want_value && old_value.is_none();
        match place {
            TypedPlace::Local(_) | TypedPlace::Global(_) => {
                if keep_new {
                    self.emit(OpCode::Dup, line);
                }
                match place {
                    TypedPlace::Global(slot) => self.emit(OpCode::StoreGlobal(*slot), line),
                    TypedPlace::Local(slot) => self.emit(OpCode::StoreLocal(*slot), line),
                    _ => {}
                }
            }
            TypedPlace::Field { .. } | TypedPlace::Array { .. } => {
                self.emit(
                    match place {
                        TypedPlace::Field { field_idx, .. } => OpCode::SetField(*field_idx),
                        _ => OpCode::ArraySet,
                    },
                    line,
                );
                if !keep_new {
                    self.emit(OpCode::Pop, line);
                }
            }
        }
        if let Some(slot) = old_value {
            self.emit(OpCode::LoadLocal(slot), line);
        }
    }

    fn emit_convert(&mut self, from: Type, to: Type, line: u32) {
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
        // `0.0` と `-0.0` は、比べると等しくなるが、別の定数
        let is_same = |x: &Constant| match (x, &c) {
            (Constant::Double(a), Constant::Double(b)) => a.to_bits() == b.to_bits(),
            (Constant::Float(a), Constant::Float(b)) => a.to_bits() == b.to_bits(),
            _ => x == &c,
        };
        if let Some(pos) = self.constants.iter().position(is_same) {
            return pos as u16;
        }
        let idx = self.constants.len() as u16;
        self.constants.push(c);
        idx
    }
}

/// 二項演算の命令を選ぶ。`calc_ty` は両辺を昇格させた後の型（シフトでは左辺の型）。
fn binary_opcode(op: BinaryOp, calc_ty: Type) -> OpCode {
    let pick = |int, long, float, double| match calc_ty {
        Type::Double => double,
        Type::Float => float,
        Type::Long => long,
        _ => int,
    };
    use OpCode::*;
    match op {
        BinaryOp::Add if calc_ty == Type::String => ConcatStr,
        BinaryOp::Add => pick(AddInt, AddLong, AddFloat, AddDouble),
        BinaryOp::Sub => pick(SubInt, SubLong, SubFloat, SubDouble),
        BinaryOp::Mul => pick(MulInt, MulLong, MulFloat, MulDouble),
        BinaryOp::Div => pick(DivInt, DivLong, DivFloat, DivDouble),
        BinaryOp::Mod => pick(ModInt, ModLong, ModFloat, ModDouble),
        BinaryOp::Lt => pick(LtInt, LtLong, LtFloat, LtDouble),
        BinaryOp::Le => pick(LeInt, LeLong, LeFloat, LeDouble),
        BinaryOp::Gt => pick(GtInt, GtLong, GtFloat, GtDouble),
        BinaryOp::Ge => pick(GeInt, GeLong, GeFloat, GeDouble),
        BinaryOp::Eq => Eq,
        BinaryOp::Ne => Ne,
        BinaryOp::BitAnd => pick(BitAnd, BitAndLong, BitAnd, BitAnd),
        BinaryOp::BitOr => pick(BitOr, BitOrLong, BitOr, BitOr),
        BinaryOp::BitXor => pick(BitXor, BitXorLong, BitXor, BitXor),
        BinaryOp::Shl => pick(ShlInt, ShlLong, ShlInt, ShlInt),
        BinaryOp::Shr => pick(ShrInt, ShrLong, ShrInt, ShrInt),
        BinaryOp::Ushr => pick(UshrInt, UshrLong, UshrInt, UshrInt),
        BinaryOp::And | BinaryOp::Or => unreachable!("short-circuit operators are compiled as jumps"),
    }
}

/// 計算に使うラッパー型の値
fn boxed_operand(expr: &TypedExpr) -> Option<&TypedExpr> {
    match &expr.kind {
        TypedExprKind::UnboxCheck(inner) => Some(inner),
        _ => None,
    }
}

/// 式を評価してもローカル変数が変わらないと分かる場合に true。
/// 左辺を後から読む最適化命令（`ArraySetLocalPop` など）を使ってよいかの判定に使う。
fn keeps_locals(expr: &TypedExpr) -> bool {
    use TypedExprKind::*;
    match &expr.kind {
        IntLit(_) | LongLit(_) | FloatLit(_) | DoubleLit(_) | CharLit(_) | BoolLit(_) | StringLit(_)
        | NullLit | LocalGet(_) | GlobalGet(_) => true,
        IntToDouble(e) | DoubleToInt(e) | IntToByte(e) | IntToShort(e) | CharToInt(e) | IntToChar(e)
        | UnboxCheck(e) | ToString(e) | ArrayLen(e) => keeps_locals(e),
        ConvertNum { expr, .. } | CheckCast { expr, .. } => keeps_locals(expr),
        Unary { operand, .. } => keeps_locals(operand),
        Binary { left, right, .. } => keeps_locals(left) && keeps_locals(right),
        Ternary {
            cond,
            then_expr,
            else_expr,
        } => keeps_locals(cond) && keeps_locals(then_expr) && keeps_locals(else_expr),
        ArrayGet { target, index } => keeps_locals(target) && keeps_locals(index),
        GetField { target, .. } => keeps_locals(target),
        CallUser { args, .. } | CallBuiltin { args, .. } | CallNative { args, .. } | NewObject { args, .. } => {
            args.iter().all(keeps_locals)
        }
        CallVirtual { receiver, args, .. } => keeps_locals(receiver) && args.iter().all(keeps_locals),
        _ => false,
    }
}
