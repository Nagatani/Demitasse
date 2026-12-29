//! コンパイル時に値が決まる `static final` フィールド（JLS 4.12.4、15.29）

use super::*;

/// プログラムの中の定数
#[derive(Default)]
pub(super) struct Constants {
    found: HashMap<(usize, usize), bool>,
    /// 初期化する順番
    order: HashMap<(usize, usize), usize>,
}

impl Constants {
    pub(super) fn is_constant(&self, class: usize, field: usize) -> bool {
        self.found.get(&(class, field)).is_some_and(|&c| c)
    }

    /// クラスの初期化より先に値を入れる定数なら、その順番
    pub(super) fn order_of(&self, class: usize, field: usize) -> Option<usize> {
        self.order.get(&(class, field)).copied()
    }
}

pub(super) struct Finder<'a> {
    program: &'a Program,
    class_ids: &'a HashMap<String, u16>,
    constants: Constants,
}

/// `Integer.MAX_VALUE` や `Math.PI` など、標準クラスの定数か
fn is_library_constant(class: &str, name: &str) -> bool {
    match class {
        "Math" | "StrictMath" => matches!(name, "PI" | "E" | "TAU"),
        "Double" | "Float" if matches!(name, "NaN" | "POSITIVE_INFINITY" | "NEGATIVE_INFINITY" | "MIN_NORMAL") => true,
        "Integer" | "Long" | "Short" | "Byte" | "Character" | "Double" | "Float" => {
            matches!(name, "MAX_VALUE" | "MIN_VALUE" | "SIZE" | "BYTES")
        }
        _ => false,
    }
}

impl<'a> Finder<'a> {
    pub(super) fn find(program: &'a Program, class_ids: &'a HashMap<String, u16>) -> Constants {
        let mut finder = Self { program, class_ids, constants: Constants::default() };
        for (c, class) in program.classes.iter().enumerate() {
            for f in 0..class.fields.len() {
                finder.field(c, f);
            }
        }
        finder.constants
    }

    fn field(&mut self, class: usize, index: usize) -> bool {
        if let Some(&known) = self.constants.found.get(&(class, index)) {
            return known;
        }
        // `A.x = B.y`、`B.y = A.x` のように、互いに使っているものは定数ではない
        self.constants.found.insert((class, index), false);
        let program = self.program;
        let field = &program.classes[class].fields[index];
        let found = match &field.init {
            Some(init) if field.is_static && is_constant_type(field) => self.expr(class, init),
            _ => false,
        };
        self.constants.found.insert((class, index), found);
        if found {
            let next = self.constants.order.len();
            self.constants.order.insert((class, index), next);
        }
        found
    }

    fn expr(&mut self, class: usize, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::IntLit(_)
            | ExprKind::LongLit(_)
            | ExprKind::FloatLit(_)
            | ExprKind::DoubleLit(_)
            | ExprKind::CharLit(_)
            | ExprKind::BoolLit(_)
            | ExprKind::StringLit(_) => true,
            ExprKind::Ident(name) => match self.visible(class, name) {
                Some((c, f)) => self.field(c, f),
                None => self.program.globals.iter().any(|g| g.name == *name && is_global_constant(g)),
            },
            ExprKind::FieldAccess { target, name } => {
                let (ExprKind::Ident(owner) | ExprKind::FieldAccess { name: owner, .. }) = &target.kind else { return false };
                match self.class_ids.get(owner) {
                    Some(&c) => self.inherited(c as usize, name).is_some_and(|(c, f)| self.field(c, f)),
                    None if is_library_constant(owner, name) => true,
                    None => false,
                }
            }
            ExprKind::Unary { operand, .. } => self.expr(class, operand),
            // 0 で割る式は定数ではない
            ExprKind::Binary { op: BinaryOp::Div | BinaryOp::Mod, left, right } if !self.is_nonzero(class, right, 0) => match left.kind {
                ExprKind::DoubleLit(_) | ExprKind::FloatLit(_) => self.expr(class, right),
                _ => false,
            },
            ExprKind::Binary { left, right, .. } => self.expr(class, left) && self.expr(class, right),
            ExprKind::Ternary { cond, then_expr, else_expr } => [cond, then_expr, else_expr].into_iter().all(|e| self.expr(class, e)),
            ExprKind::Cast { target_ty, expr } if target_ty.is_primitive() || *target_ty == TypeAnn::String => self.expr(class, expr),
            _ => false,
        }
    }

    /// 0 でないと確かに分かる式か
    fn is_nonzero(&self, class: usize, expr: &Expr, depth: u8) -> bool {
        match &expr.kind {
            ExprKind::IntLit(v) => *v != 0,
            ExprKind::LongLit(v) => *v != 0,
            ExprKind::DoubleLit(_) | ExprKind::FloatLit(_) => true,
            ExprKind::Unary { op: UnaryOp::Neg, operand } => self.is_nonzero(class, operand, depth),
            ExprKind::Ident(name) if depth < 16 => self.visible(class, name).is_some_and(|(c, f)| {
                let init = self.program.classes[c].fields[f].init.as_ref();
                init.is_some_and(|e| self.is_nonzero(c, e, depth + 1))
            }),
            _ => false,
        }
    }

    /// `class` の中で、名前だけで使えるフィールド。内側のクラスから順に探す
    fn visible(&self, class: usize, name: &str) -> Option<(usize, usize)> {
        let mut next = Some(class);
        let mut depth = 0;
        while let Some(c) = next.filter(|_| depth < 64) {
            if let Some(found) = self.inherited(c, name) {
                return Some(found);
            }
            let outer = self.program.classes[c].enclosing_class.as_ref();
            next = outer.and_then(|o| self.class_ids.get(o)).map(|&o| o as usize);
            depth += 1;
        }
        None
    }

    /// 継承したものも含めた、クラスのフィールド
    fn inherited(&self, class: usize, name: &str) -> Option<(usize, usize)> {
        let mut queue = vec![class];
        let mut i = 0;
        while i < queue.len() {
            let decl = &self.program.classes[queue[i]];
            if let Some(f) = decl.fields.iter().position(|f| f.name == name) {
                return Some((queue[i], f));
            }
            for parent in decl.super_class.iter().chain(&decl.interfaces) {
                if let Some(p) = self.class_ids.get(parent).map(|&p| p as usize).filter(|p| !queue.contains(p)) {
                    queue.push(p);
                }
            }
            i += 1;
        }
        None
    }
}

/// リテラルで初期化した、トップレベルの定数か。クラスの定数から使えるように、先に初期化する
pub(super) fn is_global_constant(field: &FieldDecl) -> bool {
    let is_literal = |e: &Expr| {
        matches!(
            e.kind,
            ExprKind::IntLit(_)
                | ExprKind::LongLit(_)
                | ExprKind::FloatLit(_)
                | ExprKind::DoubleLit(_)
                | ExprKind::CharLit(_)
                | ExprKind::BoolLit(_)
                | ExprKind::StringLit(_)
        )
    };
    field.is_static && is_constant_type(field) && field.init.as_ref().is_some_and(is_literal)
}

fn is_constant_type(field: &FieldDecl) -> bool {
    field.is_final && field.ty.dims == 0 && (field.ty.base.is_primitive() || field.ty.base == TypeAnn::String)
}
