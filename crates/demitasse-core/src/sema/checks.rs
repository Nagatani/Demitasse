//! 宣言や式のうち、javac がエラーにするものの検査
use super::*;
use crate::parser::is_alias;

/// クラスの宣言から得た、メソッド1つ分の情報（名前, 解決済みの情報, static か, @Override があるか, 位置）
pub(super) type OwnMethod = (String, ClassMethodInfo, bool, bool, Span);

/// 初期値のない final フィールドを表す変数の、名前の先頭（Java の識別子とは重ならない）
const BLANK_FIELD: &str = "this.";

/// byte=8・short=16・int=32、それ以外は 0（配列は要素の型で決める）
pub(super) fn int_width(ty: &TypeRef) -> u8 {
    match ty.base {
        TypeAnn::Byte | TypeAnn::BoxedByte => 8,
        TypeAnn::Short | TypeAnn::BoxedShort => 16,
        TypeAnn::Int | TypeAnn::BoxedInt => 32,
        _ => 0,
    }
}

/// `Number` と書いた型か（`Type` では `Object` と同じになる）
pub(super) fn is_number_type(ty: &TypeRef) -> bool {
    ty.dims == 0 && matches!(&ty.base, TypeAnn::Named(n) if n == "Number")
}

pub(super) fn narrowing_message(from: Type, from_width: u8, to: &str) -> String {
    let from = match (from, from_width) {
        (Type::Char, _) => "char",
        (_, 16) => "short",
        _ => "int",
    };
    format!("{from} 型の値を {to} 型に変換すると、値が変わるおそれがあります（({to}) でキャストしてください）")
}

fn weaker_access(name: &str, owner: &str, required: Access) -> String {
    let required = match required {
        Access::Public => "public",
        Access::Protected => "protected 以上",
        _ => "private 以外",
    };
    format!("メソッド '{name}' のアクセスを、'{owner}' での宣言より狭くすることはできません（{required} にしてください）")
}

fn extra_throw_message(name: &str, owner: &str, exception: &str) -> String {
    format!("メソッド '{name}' は、'{owner}' の宣言にない検査例外 '{exception}' を throws に書けません")
}

/// 標準ライブラリの型から受け継ぐ public メソッドなら、（宣言した型, 投げてよい検査例外）
pub(super) fn standard_method(cls: &ClassDecl, name: &str, params: &[Type]) -> Option<(String, &'static [&'static str])> {
    match (name, params) {
        ("toString" | "hashCode", []) | ("equals", [Type::Object | Type::Any]) => return Some(("Object".to_string(), &[])),
        _ => {}
    }
    let mut supers = cls.interfaces.iter().chain(&cls.super_class);
    supers.find_map(|owner| {
        let throws: &[&str] = match (owner.as_str(), name, params.len()) {
            ("AutoCloseable", "close", 0) | ("Callable", "call", 0) => &["Exception"],
            ("Closeable", "close", 0) => &["IOException"],
            ("Runnable", "run", 0) | ("Comparable", "compareTo", 1) => &[],
            (_, "getMessage" | "getLocalizedMessage" | "getCause" | "printStackTrace", 0)
                if is_builtin_exception_name(owner) =>
            {
                &[]
            }
            _ if functional::method_of(owner) == Some((name, params.len())) => &[],
            _ => return None,
        };
        Some((owner.clone(), throws))
    })
}

/// `;` を付ければ文になる式（代入、`++`、メソッド呼び出し、`new`）
pub(super) fn is_statement_expr(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Assign { .. }
        | ExprKind::Update { .. }
        | ExprKind::UpdatePlace { .. }
        | ExprKind::FieldAssign { .. }
        | ExprKind::IndexAssign { .. }
        | ExprKind::MethodCall { .. }
        | ExprKind::NewObject { .. }
        | ExprKind::NewArray { .. }
        | ExprKind::NewList { .. }
        | ExprKind::NewSet { .. }
        | ExprKind::NewMap { .. }
        | ExprKind::NewStringBuilder { .. } => true,
        // `new ArrayList<>() {{ ... }}` を置き換えたもの
        ExprKind::SwitchExpr { selector, .. } => matches!(selector.kind, ExprKind::IntLit(0)),
        _ => false,
    }
}

impl Analyzer {
    /// 継承関係やメンバーの宣言を検査する
    pub(super) fn check_declarations(&mut self, program: &Program, own_methods: &[Vec<OwnMethod>]) {
        self.has_raw_comparable = program.has_raw_comparable;
        self.multi_bound_params = program.multi_bound_params.clone();
        self.check_method_duplicates(&program.methods, &[]);
        for (i, cls) in program.classes.iter().enumerate() {
            let implements_comparable = |c: u16| {
                program.classes.get(c as usize).is_some_and(|d| d.is_enum || d.interfaces.iter().any(|n| n == "Comparable"))
            };
            self.classes[i].is_comparable = self.ancestors(i as u16).into_iter().any(implements_comparable);
            self.check_overrides(program, i as u16, own_methods);
            self.check_duplicates(cls);
            self.check_erased_override(cls);
            for m in &cls.methods {
                self.check_throws(&m.throws, m.span);
                self.check_thrown_names(&m.throws, &[&m.type_params, &cls.type_params, &cls.outer_type_params], m.span);
                self.check_object_method(m);
            }
            for c in &cls.constructors {
                self.check_throws(&c.throws, c.span);
                self.check_thrown_names(&c.throws, &[&cls.type_params, &cls.outer_type_params], c.span);
            }
            if is_anon_class_name(&cls.name) || cls.name.contains(crate::ast::INTERSECTION) {
                continue;
            }
            self.check_supertypes(program, cls);
            for (n, f) in cls.fields.iter().enumerate() {
                if cls.fields[..n].iter().any(|g| g.name == f.name) {
                    self.error(format!("フィールド '{}' が重複して宣言されています", f.name), f.span);
                }
            }
            if !cls.is_abstract && !cls.is_interface && !cls.is_enum {
                if let Some(m) = cls.methods.iter().find(|m| m.is_abstract) {
                    self.error(
                        format!(
                            "抽象メソッド '{}' を持つクラス '{}' には abstract を付ける必要があります",
                            m.name, cls.name
                        ),
                        m.span,
                    );
                }
            }
            self.check_default_conflict(i as u16, cls, own_methods);
        }
        for m in program.methods.iter().filter(|m| m.enclosing_class.is_none()) {
            self.check_throws(&m.throws, m.span);
            self.check_thrown_names(&m.throws, &[&m.type_params], m.span);
        }
    }

    /// メソッドの `throws` に書かれた検査例外が、処理されているか。
    /// `throws E` の E は、引数や、レシーバーの型引数から決める
    pub(super) fn check_call_throws(
        &mut self,
        throws: &[String],
        generic: &Option<Rc<GenericSig>>,
        (func_id, receiver): (u16, Option<u16>),
        arg_types: &[Type],
        span: Span,
    ) {
        for ex in throws {
            if !self.is_thrown_type_param(ex) {
                self.check_thrown_exception(ex, span);
                continue;
            }
            let inferred = generic.as_ref().and_then(|g| self.infer_type_param(g, ex, arg_types));
            let class_arg = || {
                let (arg, bound) = self.class_type_arg(receiver?, func_id, ex)?;
                match self.exception_name(arg) {
                    Some(name) => Some(name),
                    // 自分のクラスの中では、E のまま投げられる
                    None if self.lookup_type_param(ex).is_some() && !self.is_exception_handled(ex) => bound,
                    None => None,
                }
            };
            let thrown = inferred.and_then(|ty| self.exception_name(ty)).or_else(class_arg);
            self.check_thrown_exception(thrown.as_ref().unwrap_or(ex), span);
        }
    }

    /// `target` に代入するラムダ式の中で、投げてよい検査例外。決まらなければ `None`
    pub(super) fn lambda_throws(&self, target: Option<Type>) -> Option<Vec<String>> {
        match target? {
            Type::Supplier(_) if self.uses_callable => Some(vec!["Exception".to_string()]),
            Type::Class(cid) => {
                let mut methods = self.classes[cid as usize].methods.values().flatten();
                let method = methods.find(|m| m.is_abstract)?;
                let thrown = |ex: &String| {
                    if !self.is_thrown_type_param(ex) {
                        return Some(ex.clone());
                    }
                    self.exception_name(self.class_type_arg(cid, method.func_id, ex)?.0)
                };
                method.throws.iter().map(thrown).collect()
            }
            Type::Any | Type::Object | Type::Error => None,
            _ => Some(Vec::new()),
        }
    }

    /// メソッド `func_id` を宣言したクラスの型パラメータ `name` に、`receiver` で当てはめた型と、その上限
    fn class_type_arg(&self, receiver: u16, func_id: u16, name: &str) -> Option<(Type, Option<String>)> {
        self.ancestors(receiver).into_iter().find_map(|c| {
            let (index, bound) = self.generic_decls.get(&c)?.type_param_of(func_id, name)?;
            let args = self.type_args_as(receiver, c)?;
            Some((args.get(index).copied().unwrap_or(Type::Any), bound))
        })
    }

    /// `throws` に書いた型が、どこにもない
    fn check_thrown_names(&mut self, throws: &[String], type_params: &[&Vec<(String, Option<String>)>], span: Span) {
        for name in throws {
            let is_param = type_params.iter().any(|ps| ps.iter().any(|(p, _)| p == name));
            let is_known = is_param
                || self.class_name_to_id.contains_key(name)
                || is_builtin_exception_name(name)
                || crate::imports::is_jdk_type(name);
            if !is_known {
                self.error(format!("未定義の型 '{name}' です"), span);
            }
        }
    }

    /// `throws` に書けるのは例外だけ
    fn check_throws(&mut self, throws: &[String], span: Span) {
        for name in throws {
            let is_other_class = match self.class_name_to_id.get(name) {
                Some(&cid) => self.exception_root(cid).is_none(),
                None => matches!(
                    name.as_str(),
                    "String" | "Object" | "Integer" | "Long" | "Double" | "Boolean" | "Character" | "List" | "Map" | "Set"
                ),
            };
            if is_other_class {
                self.error(format!("throws には例外クラスを書いてください（'{name}' は例外ではありません）"), span);
            }
        }
    }

    /// 自分自身に戻ってくる `this(...)` の呼び出し
    pub(super) fn check_ctor_cycles(&mut self) {
        let calls = std::mem::take(&mut self.ctor_calls);
        let mut reported = Vec::new();
        for (&start, &(_, span)) in &calls {
            let mut cur = start;
            for _ in 0..calls.len() {
                let Some(&(next, _)) = calls.get(&cur) else { break };
                cur = next;
                if cur == start {
                    reported.push(span);
                    break;
                }
            }
        }
        reported.sort_by_key(|s| s.start);
        reported.dedup_by_key(|s| s.start);
        for span in reported {
            self.error("コンストラクタの this(...) が、互いに呼び出し合っています", span);
        }
    }

    /// `this(...)`・`super(...)` を呼び終わるまで、自分のフィールドやメソッドは使えない
    pub(super) fn check_prologue(&mut self, what: &str, span: Span) {
        if self.prologue_of.is_some() && self.prologue_of == self.current_class {
            self.error(format!("this(...) や super(...) を呼び終わるまで、{what} は使えません"), span);
        }
    }

    /// クラス名などを付けた static フィールドの値を読めるか
    pub(super) fn check_static_access(&mut self, cid: u16, name: &str, span: Span) {
        self.check_static_write(cid, name, span);
        // `enum` では、`A(E.c)` のようにクラス名を付けても、後ろで宣言した static フィールドは読めない
        let owner = self.classes[cid as usize].static_fields.get(name).filter(|_| self.classes[cid as usize].is_enum);
        if owner.is_some_and(|f| !self.constant_slots.contains(&f.slot)) {
            self.check_later_field(name, span);
        }
    }

    /// `private` な static フィールドを、ほかのクラスから使っていないか
    pub(super) fn check_static_write(&mut self, cid: u16, name: &str, span: Span) {
        let owner = self.static_owners(cid).into_iter().find(|&c| self.classes[c as usize].static_fields.contains_key(name));
        let Some(owner) = owner else { return };
        let info = &self.classes[owner as usize];
        if info.private_fields.iter().any(|f| f == name) && !self.can_access_private(owner) {
            let message = format!("private フィールド '{}.{name}' にはクラス外からアクセスできません", info.name);
            self.error(message, span);
        }
        let slot = self.classes[owner as usize].static_fields[name].slot;
        self.check_enum_static(slot, name, span);
    }

    /// `enum` のコンストラクタ・初期化ブロック・フィールドの初期値から、その `enum` の、定数でない static フィールドを使っていないか。
    /// 列挙定数は static フィールドより先に作るので、まだ初期化されていない（JLS 8.9.2）
    pub(super) fn check_enum_static(&mut self, slot: u16, name: &str, span: Span) {
        let Some(class) = self.ctor_of.filter(|_| self.ctor_of == self.current_class) else { return };
        let is_own = |c: u16| {
            let info = &self.classes[c as usize];
            info.is_enum && info.static_fields.get(name).is_some_and(|f| f.slot == slot)
        };
        if self.constant_slots.contains(&slot) || !self.static_owners(class).into_iter().any(is_own) {
            return;
        }
        self.error(
            format!("enum のコンストラクタや初期化ブロックから、static フィールド '{name}' は使えません（列挙定数は、static フィールドの初期化より先に作られます）"),
            span,
        );
    }

    /// `case` に書けるのは定数だけ
    pub(super) fn check_case_constant(&mut self, label: &TypedExpr, span: Span) {
        if self.is_not_constant(label) {
            self.error("case には定数（リテラルや、定数で初期化した final 変数）を書いてください", span);
        }
    }

    fn is_not_constant(&self, expr: &TypedExpr) -> bool {
        match &expr.kind {
            TypedExprKind::LocalGet(slot) => {
                let var = self.scopes.iter().rev().flat_map(|s| s.values()).find(|v| v.slot == *slot);
                // 値を計算していない定数式もあるので、final なら int と String だけを調べる
                var.is_some_and(|v| !v.is_final || (v.constant.is_none() && matches!(v.ty, Type::Int | Type::String)))
            }
            TypedExprKind::GlobalGet(slot) => {
                // 列挙定数は、`case` に書ける
                !matches!(expr.ty, Type::Class(_)) && !self.constant_slots.contains(slot)
            }
            // 名前だけで書いた定数なら、値に置き換えてある
            TypedExprKind::GetField { .. } => true,
            TypedExprKind::CallUser { .. } => true,
            TypedExprKind::Binary { left, right, .. } => self.is_not_constant(left) || self.is_not_constant(right),
            TypedExprKind::Unary { operand, .. } => self.is_not_constant(operand),
            _ => false,
        }
    }

    /// 実装しなければならない抽象メソッドの数（`Object` のメソッドは数えない）
    fn abstract_method_count(&self, cid: u16) -> usize {
        let info = &self.classes[cid as usize];
        let mut names = HashSet::new();
        for (name, overloads) in &info.methods {
            for m in overloads.iter().filter(|m| m.is_abstract) {
                let of_object = matches!((name.as_str(), m.params.len()), ("toString" | "hashCode", 0) | ("equals", 1));
                if !of_object {
                    names.insert((name.clone(), m.params.len()));
                }
            }
        }
        names.len()
    }

    /// ラムダ式やメソッド参照を代入できるのは、抽象メソッドが1つのインターフェースだけ
    pub(super) fn check_functional_interface(&mut self, target: Option<Type>, span: Span) {
        let Some(Type::Class(cid)) = target else { return };
        if !self.classes[cid as usize].is_interface {
            return;
        }
        let count = self.abstract_method_count(cid);
        if count != 1 {
            let message = format!(
                "インターフェース '{}' は関数型インターフェースではないので、ラムダ式やメソッド参照は使えません（抽象メソッドが{}個あります）",
                self.classes[cid as usize].name,
                count
            );
            self.error(message, span);
        }
    }

    pub(super) fn is_read_only_span(&self, span: Span) -> bool {
        self.read_only_vars.contains(&(span.start, span.line, span.column))
    }

    pub(super) fn declared_name(&self, span: Span) -> Option<String> {
        self.declared_types.get(&(span.start, span.line, span.column)).cloned()
    }

    /// クラスファイルでの、引数の型
    pub(super) fn jvm_params(&self, params: &[Param]) -> Vec<JvmParam> {
        let class_name = |p: &Param| match &p.ty.base {
            TypeAnn::Int => "int".to_string(),
            TypeAnn::Long => "long".to_string(),
            TypeAnn::Short => "short".to_string(),
            TypeAnn::Byte => "byte".to_string(),
            TypeAnn::Double => "double".to_string(),
            TypeAnn::Float => "float".to_string(),
            TypeAnn::Char => "char".to_string(),
            TypeAnn::Boolean => "boolean".to_string(),
            TypeAnn::String => "String".to_string(),
            TypeAnn::Named(name) => match (self.lookup_type_param(name), self.class_name_to_id.get(name)) {
                (Some(Type::Class(cid)), _) | (None, Some(&cid)) => self.classes[cid as usize].jvm_name.clone(),
                (Some(_), _) => "Object".to_string(),
                (None, None) => qualified_name(name),
            },
            _ if matches!(p.type_name.as_str(), "" | "Object") => "Object".to_string(),
            _ => qualified_name(&p.type_name),
        };
        let describe = |p: &Param| JvmParam {
            class_name: class_name(p) + &"[]".repeat(p.ty.dims as usize),
            width: if p.ty.dims == 0 && matches!(p.ty.base, TypeAnn::Long | TypeAnn::Double) { 2 } else { 1 },
            declared: is_alias(&p.type_name).then(|| p.type_name.clone()),
        };
        params.iter().map(describe).collect()
    }

    pub(super) fn abstract_method_ids(&self) -> HashMap<(u16, String), u16> {
        let mut ids = HashMap::new();
        for (cid, class) in self.classes.iter().enumerate() {
            for method in class.methods.values().flatten().filter(|m| m.is_abstract) {
                ids.insert((cid as u16, method.key.clone()), method.func_id);
            }
        }
        ids
    }

    /// `List<? extends Number>` のように、要素の型が決まらない型で宣言した変数・フィールド・戻り値か
    pub(super) fn is_read_only(&self, value: &TypedExpr) -> bool {
        match &value.kind {
            TypedExprKind::LocalGet(slot) => {
                self.scopes.iter().flat_map(|s| s.values()).any(|v| v.slot == *slot && v.is_read_only)
            }
            TypedExprKind::GlobalGet(slot) => self.read_only_globals.contains(slot),
            TypedExprKind::GetField { target, field_idx } => {
                let Type::Class(cid) = target.ty else { return false };
                let field = self.classes[cid as usize].fields.iter().find(|f| f.idx == *field_idx);
                field.is_some_and(|f| self.read_only_fields.contains(&(f.owner, f.name.clone())))
            }
            TypedExprKind::CallUser { func_id, .. } => self.read_only_funcs.contains(func_id),
            TypedExprKind::CallVirtual { receiver, method_name, .. } => {
                let Type::Class(cid) = receiver.ty else { return false };
                let mut methods = self.classes[cid as usize].methods.values().flatten();
                methods.any(|m| &m.key == method_name && self.read_only_funcs.contains(&m.func_id))
            }
            _ => false,
        }
    }

    /// `List<? extends Number>` 型の値には、null 以外を追加できない
    pub(super) fn check_read_only(&mut self, raw: &Expr, value: &TypedExpr, method: &str, args: &[Expr], span: Span) {
        let is_null = |a: &Expr| matches!(a.kind, ExprKind::NullLit);
        let adds = match value.ty {
            Type::Map(_, _) => matches!(method, "put" | "putIfAbsent" | "replace") && !args.iter().any(is_null),
            Type::Class(_) => false,
            _ => {
                matches!(method, "add" | "addFirst" | "addLast" | "offer" | "push" | "set")
                    && args.last().is_some_and(|a| !is_null(a))
            }
        };
        if adds && self.is_read_only(value) {
            let shown = match &raw.kind {
                ExprKind::Ident(name) => format!("'{name}'"),
                _ => "この値".to_string(),
            };
            self.error(format!("{shown} の型引数は ? なので、要素の型が決まらず {method} は使えません"), span);
        }
    }

    /// 引数の型が同じメソッドやコンストラクタ（戻り値の型だけが違うものも含む）
    fn check_duplicates(&mut self, cls: &ClassDecl) {
        // record の先頭には、自動で作ったアクセサが並んでいる
        let generated = if cls.is_record { cls.fields.iter().filter(|f| !f.is_static).count() } else { 0 };
        self.check_method_duplicates(cls.methods.get(generated..).unwrap_or_default(), &cls.type_params);
        for (n, c) in cls.constructors.iter().enumerate() {
            let is_same = |o: &ConstructorDecl| self.same_params(&o.params, &c.params);
            if cls.constructors[..n].iter().any(is_same) {
                self.error(format!("同じ引数型のコンストラクタ '{}' が重複定義されています", cls.name), c.span);
            }
        }
    }

    fn check_method_duplicates(&mut self, methods: &[MethodDecl], class_params: &[(String, Option<String>)]) {
        for (n, m) in methods.iter().enumerate() {
            let is_same = |o: &MethodDecl| {
                o.name == m.name
                    && o.enclosing_class == m.enclosing_class
                    && o.type_params.is_empty()
                    && m.type_params.is_empty()
                    && self.same_params(&o.params, &m.params)
            };
            // トップレベルのメソッドは、登録したときに報告していることがある
            if methods[..n].iter().any(is_same) && !self.diagnostics.iter().any(|d| d.span == m.span) {
                self.error(format!("同じ引数型のメソッド '{}' が重複定義されています", m.name), m.span);
            } else if methods[..n].iter().any(|o| {
                o.name == m.name && o.enclosing_class == m.enclosing_class && self.same_erasure(o, m, class_params)
            }) {
                self.error(
                    format!("メソッド '{}' の引数の型が、型パラメータを Object などに置き換えると、ほかのメソッドと同じになります（name clash）", m.name),
                    m.span,
                );
            }
        }
    }

    /// `<T> void f(T a)` と `void f(Object a)` のように、型パラメータを上限の型に置き換えると同じになるか
    fn same_erasure(&self, a: &MethodDecl, b: &MethodDecl, class_params: &[(String, Option<String>)]) -> bool {
        // 型の名前と、型パラメータだったか
        let erased = |m: &MethodDecl, p: &Param| -> Option<(String, bool)> {
            let name = match &p.ty.base {
                TypeAnn::Object => "Object",
                TypeAnn::String => "String",
                TypeAnn::Named(name) => {
                    let mut params = m.type_params.iter().chain(class_params);
                    if let Some((_, bound)) = params.find(|(t, _)| t == name) {
                        return Some((bound.clone().unwrap_or_else(|| "Object".to_string()), true));
                    }
                    name
                }
                _ if p.type_name.is_empty() => return None,
                _ => &p.type_name,
            };
            Some((name.to_string(), false))
        };
        let mut has_param = false;
        a.params.len() == b.params.len()
            && a.params.iter().zip(&b.params).all(|(p, q)| {
                if p.ty.dims != q.ty.dims {
                    return false;
                }
                if p.ty.base.is_primitive() || q.ty.base.is_primitive() {
                    return p.ty.base == q.ty.base;
                }
                let (Some(x), Some(y)) = (erased(a, p), erased(b, q)) else { return false };
                has_param |= x.1 || y.1;
                x.0 == y.0
            })
            && has_param
    }

    /// `List` と `ArrayList` のように、区別せずに扱っている型は、書かれている名前で比べる。型引数の違いは区別されない
    fn same_params(&self, a: &[Param], b: &[Param]) -> bool {
        let is_named = |p: &Param| match &p.ty.base {
            TypeAnn::String | TypeAnn::Object => true,
            TypeAnn::Named(name) => self.class_name_to_id.contains_key(name),
            ty => ty.is_primitive() || ty.is_boxed_primitive(),
        };
        let is_exact = |p: &Param| is_named(p) || (!p.type_name.is_empty() && !matches!(p.ty.base, TypeAnn::Named(_)));
        a.len() == b.len()
            && b.iter().all(is_exact)
            && a.iter().zip(b).all(|(p, q)| {
                p.ty.base == q.ty.base && p.ty.dims == q.ty.dims && (is_named(p) || p.type_name == q.type_name)
            })
    }

    /// オーバーライドしたメソッドの、アクセス修飾子・static・戻り値の型・throws
    fn check_overrides(&mut self, program: &Program, cid: u16, own_methods: &[Vec<OwnMethod>]) {
        let ancestors = self.ancestors(cid);
        for (name, m, is_static, _, span) in &own_methods[cid as usize] {
            let mut problem = None;
            for &a in &ancestors {
                let info = &self.classes[a as usize];
                if a == cid {
                    continue;
                }
                let overridden = own_methods[a as usize].iter().find(|(n, o, o_static, ..)| {
                    n == name
                        && o.access != Access::Private
                        && !(info.is_interface && *o_static)
                        && o.params.len() == m.params.len()
                        && self.same_boxing(o, m)
                        && (o.key == m.key || o.params.iter().zip(&m.params).all(|(&p, &q)| p == q || p == Type::Any)
                            || self.overrides_with_type_args(program, cid, o.func_id, m.func_id))
                });
                let Some((_, o, o_static, ..)) = overridden else { continue };
                let owner = info.name.clone();
                problem = if o_static != is_static {
                    let (from, to) = if *o_static { ("static の", "static でない") } else { ("static でない", "static の") };
                    Some(format!("'{owner}' の{from}メソッド '{name}' を、{to}メソッドで上書きすることはできません"))
                } else if m.access < o.access {
                    Some(weaker_access(name, &owner, o.access))
                } else if !self.return_type_fits(m, o) {
                    Some(format!(
                        "メソッド '{name}' の戻り値の型 {} は、'{owner}' での型 {} と合いません",
                        self.format_type(m.return_type),
                        self.format_type(o.return_type)
                    ))
                } else {
                    self.extra_throw(m, &o.throws).map(|ex| extra_throw_message(name, &owner, &ex))
                };
                if problem.is_some() {
                    break;
                }
            }
            if problem.is_none() && !is_static {
                let standard = ancestors.iter().find_map(|&a| standard_method(&program.classes[a as usize], name, &m.params));
                if let Some((owner, throws)) = standard {
                    let throws: Vec<String> = throws.iter().map(ToString::to_string).collect();
                    problem = if m.access < Access::Public {
                        Some(weaker_access(name, &owner, Access::Public))
                    } else {
                        self.extra_throw(m, &throws).map(|ex| extra_throw_message(name, &owner, &ex))
                    };
                }
            }
            if let Some(message) = problem {
                self.error(message, *span);
            }
        }
    }

    /// `m` が宣言する検査例外のうち、`allowed` に含まれないもの
    fn extra_throw(&self, m: &ClassMethodInfo, allowed: &[String]) -> Option<String> {
        // `throws E` をオーバーライドするときは、E に当てはめた例外を書ける
        if allowed.iter().any(|a| self.is_thrown_type_param(a)) {
            return None;
        }
        let is_extra = |ex: &&String| {
            self.is_checked_exception(ex) && !allowed.iter().any(|a| self.exception_is_subtype_of(ex, a))
        };
        m.throws.iter().find(is_extra).cloned()
    }

    /// 基本型の引数と、そうでない引数の位置が同じか（`g(int)` と `g(Integer)` は違うメソッド）
    pub(super) fn same_boxing(&self, a: &ClassMethodInfo, b: &ClassMethodInfo) -> bool {
        let is_reference = |m: &ClassMethodInfo, i: usize| self.reference_params.contains(&(m.func_id, i));
        (0..a.params.len()).all(|i| is_reference(a, i) == is_reference(b, i))
    }

    fn return_type_fits(&self, m: &ClassMethodInfo, o: &ClassMethodInfo) -> bool {
        let (from, to) = (m.return_type, o.return_type);
        if from == Type::Error || to == Type::Error {
            return true;
        }
        if from == Type::Void || to == Type::Void {
            return from == to;
        }
        if !m.returns_boxed || !o.returns_boxed {
            return m.returns_boxed == o.returns_boxed && from == to;
        }
        // 型引数や標準ライブラリの型どうしの関係は、完全には分からないので調べない
        let is_simple = |t: Type| {
            t.is_numeric() || matches!(t, Type::Char | Type::Boolean | Type::String | Type::Class(_) | Type::Array(_, _))
        };
        let is_value = |t: Type| t.is_numeric() || matches!(t, Type::Char | Type::Boolean);
        if !is_simple(from) || !is_simple(to) || from == to {
            return true;
        }
        !is_value(from) && !is_value(to) && self.is_assignable(from, to)
    }

    /// 解析中のコンストラクタで、まだ代入されていない final フィールド
    pub(super) fn check_blank_fields(&mut self, span: Span) {
        let mut names: Vec<String> = (self.scopes.iter().flatten())
            .filter(|(_, v)| !v.initialized)
            .filter_map(|(n, _)| n.strip_prefix(BLANK_FIELD).map(str::to_string))
            .collect();
        names.sort();
        for name in names {
            self.error(
                format!("final フィールド '{name}' が初期化されていません（宣言時か、コンストラクタの中で値を代入してください）"),
                span,
            );
        }
    }

    /// 初期値のない final フィールドを、代入済みかどうかを調べる変数として登録する
    pub(super) fn declare_blank_fields(&mut self, cls: &ClassDecl) {
        let blanks = cls.fields.iter().filter(|f| f.is_final && !f.is_static && f.init.is_none() && !f.name.starts_with("__"));
        let Some(scope) = self.scopes.last_mut() else { return };
        for f in blanks {
            let var = LocalVar {
                slot: u16::MAX,
                ty: Type::Any,
                is_final: true,
                initialized: false,
                reassigned: false,
                captured: false,
                boxed_int_group: None,
                is_boxed: false,
                narrow_bits: 0,
                generic_arg0: None,
                is_primitive: false,
                is_declared_object: false,
                declared_as: DeclaredAs::Other,
                written: None,
                array_kind: None,
                maybe_assigned: false,
                constant: None,
                int_width: 0,
                is_read_only: false,
            };
            scope.insert(format!("{BLANK_FIELD}{}", f.name), var);
        }
    }

    /// コンストラクタや初期化子の中で、まだ値を代入していない final フィールドを読んでいないか
    pub(super) fn check_blank_read(&mut self, name: &str, span: Span) {
        if self.is_blank_instance(name) || self.is_blank_static(name) {
            self.error(format!("final フィールド '{name}' は、まだ値が代入されていない可能性があります"), span);
        }
    }

    fn is_blank_instance(&self, name: &str) -> bool {
        if self.ctor_of.is_none() || self.current_class != self.ctor_of {
            return false;
        }
        let key = format!("{BLANK_FIELD}{name}");
        // ラムダ式の中からも、式を書いた場所で代入済みのフィールドだけを読める
        let outer = self.capture_stack.iter().rev().take_while(|f| !f.is_class).map(|f| &f.scopes);
        let mut scopes = std::iter::once(&self.scopes).chain(outer).flat_map(|s| s.iter().rev());
        scopes.find_map(|s| s.get(&key)).is_some_and(|v| !v.initialized)
    }

    fn is_blank_static(&self, name: &str) -> bool {
        let Some(cid) = self.static_init_class.filter(|_| self.current_class == self.static_init_class) else { return false };
        !self.capture_stack.iter().any(|f| f.is_class)
            && (self.classes[cid as usize].static_fields.get(name))
                .is_some_and(|g| matches!(self.blank_statics.get(&g.slot), Some((_, false))))
    }

    /// `this(...)` から始まるコンストラクタでは、final フィールドはすべて代入済みになる
    pub(super) fn finish_blank_fields(&mut self) {
        for (_, v) in self.scopes.iter_mut().flatten().filter(|(n, _)| n.starts_with(BLANK_FIELD)) {
            v.initialized = true;
        }
    }

    /// 整数の式の、宣言上の幅（byte=8・short=16・int=32、分からなければ 0）
    pub(super) fn int_width_of(&self, expr: &TypedExpr) -> u8 {
        if expr.ty == Type::Char {
            return 32;
        }
        let declared = |slot: u16| {
            let mut vars = self.scopes.iter().rev().flat_map(|s| s.values());
            vars.find(|v| v.slot == slot).map_or(0, |v| v.int_width)
        };
        match &expr.kind {
            TypedExprKind::LocalGet(slot)
            | TypedExprKind::Assign { slot, .. }
            | TypedExprKind::Update { slot, .. } => declared(*slot),
            TypedExprKind::GlobalGet(slot) | TypedExprKind::GlobalSet { slot, .. } => {
                self.global_widths.get(slot).copied().unwrap_or(0)
            }
            TypedExprKind::GetField { target, field_idx } | TypedExprKind::SetField { target, field_idx, .. } => {
                let Type::Class(cid) = target.ty else { return 0 };
                let field = self.classes[cid as usize].fields.get(*field_idx as usize);
                field.and_then(|f| self.field_widths.get(&(f.owner, f.name.clone()))).copied().unwrap_or(0)
            }
            TypedExprKind::CallUser { func_id, .. } => self.func_widths.get(func_id).map_or(0, |w| w.0),
            TypedExprKind::CallVirtual { receiver, method_name, .. } => {
                let Type::Class(cid) = receiver.ty else { return 0 };
                let mut methods = self.classes[cid as usize].methods.values().flatten();
                let func = methods.find(|m| &m.key == method_name).and_then(|m| self.func_widths.get(&m.func_id));
                func.map_or(0, |w| w.0)
            }
            TypedExprKind::ArrayGet { target, .. } => match &target.kind {
                TypedExprKind::CallNative { name, .. }
                    if ["::getBytes", "::toByteArray", "::readAllBytes"].iter().any(|m| name.ends_with(m)) =>
                {
                    8
                }
                _ => self.int_width_of(target),
            },
            TypedExprKind::UnboxCheck(e) => self.int_width_of(e),
            TypedExprKind::Discard(_, e) => self.int_width_of(e),
            TypedExprKind::CompoundAssign { narrow_bits, .. } => if *narrow_bits == 0 { 0 } else { *narrow_bits },
            TypedExprKind::IntToByte(_) => 8,
            TypedExprKind::IntToShort(_) => 16,
            TypedExprKind::IntLit(_)
            | TypedExprKind::Unary { .. }
            | TypedExprKind::Binary { .. }
            | TypedExprKind::ArrayLen(_)
            | TypedExprKind::DoubleToInt(_)
            | TypedExprKind::CharToInt(_)
            | TypedExprKind::ConvertNum { .. } => 32,
            TypedExprKind::Ternary { then_expr, else_expr, .. } => {
                match (self.int_width_of(then_expr), self.int_width_of(else_expr)) {
                    (0, _) | (_, 0) => 0,
                    (a, b) => a.max(b),
                }
            }
            TypedExprKind::CallBuiltin { builtin, .. } => match builtin {
                BuiltinId::StrLength
                | BuiltinId::StrIndexOf
                | BuiltinId::ListSize
                | BuiltinId::SetSize
                | BuiltinId::MapSize
                | BuiltinId::SbLength => 32,
                _ => 0,
            },
            TypedExprKind::CallNative { name, .. } => {
                match name.as_str() {
                    "Byte::parseByte" | "Byte::valueOf" => return 8,
                    "Short::parseShort" | "Short::valueOf" => return 16,
                    _ => {}
                }
                let returns_int = ["Math::", "Random::", "Integer::"].iter().any(|p| name.starts_with(p));
                if returns_int || name == "Scanner::nextInt" { 32 } else { 0 }
            }
            _ => 0,
        }
    }

    /// `final` の変数も含めて、int の定数式なら値を返す
    pub(super) fn const_value(&self, expr: &TypedExpr) -> Option<i32> {
        flow::const_int_with(expr, &|e| {
            if !matches!(e.kind, TypedExprKind::LocalGet(_) | TypedExprKind::GlobalGet(_)) {
                return None;
            }
            let text = self.constant_text(e)?;
            match e.ty {
                Type::Char => text.chars().next().map(|c| c as i32),
                Type::Int => text.parse().ok(),
                _ => None,
            }
        })
    }

    /// `byte b = x;` のように、値が変わるおそれのある縮小変換。`width` は代入先の幅
    pub(super) fn check_narrowing(&mut self, value: &TypedExpr, width: u8, span: Span) {
        let to = match width {
            8 => "byte",
            16 => "short",
            _ => return,
        };
        if !matches!(value.ty, Type::Int | Type::Char) {
            return;
        }
        let limit = 1i32 << (width - 1);
        let fits = match self.const_value(value) {
            Some(n) => (-limit..limit).contains(&n),
            None => self.int_width_of(value) <= width,
        };
        if !fits {
            self.error(narrowing_message(value.ty, self.int_width_of(value), to), span);
        }
    }

    fn check_supertypes(&mut self, program: &Program, cls: &ClassDecl) {
        let decl_of = |name: &String| program.classes.iter().find(|c| &c.name == name);
        if let Some(sup) = cls.super_class.as_ref().filter(|s| decl_of(s).is_some_and(|d| d.is_interface)) {
            self.error(
                format!("'{sup}' はインターフェースなので継承できません（extends ではなく implements を使います）"),
                cls.span,
            );
        }
        for name in cls.interfaces.iter().filter(|n| decl_of(n).is_some_and(|d| !d.is_interface)) {
            let hint = if cls.is_interface { "" } else { "（implements ではなく extends を使います）" };
            self.error(format!("'{name}' はインターフェースではありません{hint}"), cls.span);
        }
        if let Some((_, name)) = cls.interfaces.iter().enumerate().find(|(i, n)| cls.interfaces[..*i].contains(n)) {
            self.error(format!("インターフェース '{name}' が2回書かれています"), cls.span);
        }
        let cid = self.class_name_to_id.get(&cls.name).copied();
        if !cls.type_params.is_empty() && cid.is_some_and(|c| self.exception_root(c).is_some()) {
            self.error(format!("例外クラス '{}' に型パラメータは付けられません", cls.name), cls.span);
        }
        let extends = |d: &ClassDecl| d.super_class.as_ref() == Some(&cls.name) || d.interfaces.contains(&cls.name);
        if cls.is_sealed {
            for name in &cls.permits {
                match decl_of(name) {
                    None => self.error(format!("permits に書かれた '{name}' が見つかりません"), cls.span),
                    Some(d) if !extends(d) => {
                        self.error(format!("permits に書かれた '{name}' は、'{}' を直接継承していません", cls.name), cls.span);
                    }
                    _ => {}
                }
            }
            if cls.permits.is_empty() && !program.classes.iter().any(extends) {
                self.error(format!("sealed を付けた '{}' を継承するクラスがありません", cls.name), cls.span);
            }
        }
        let mut parents = cls.super_class.iter().chain(&cls.interfaces);
        if cls.is_non_sealed && !parents.any(|n| decl_of(n).is_some_and(|d| d.is_sealed)) {
            self.error(format!("'{}' の親に sealed なものがないので、non-sealed は付けられません", cls.name), cls.span);
        }
        // 標準のインターフェースを継承していれば、抽象メソッドの数は調べない
        let is_known = cls.interfaces.iter().all(|n| decl_of(n).is_some());
        if let Some(cid) = cid.filter(|_| is_known && program.functional_types.contains(&cls.name)) {
            let count = self.abstract_method_count(cid);
            if count != 1 {
                let message = format!(
                    "@FunctionalInterface を付けた '{}' の抽象メソッドは、1個でなければなりません（{count}個あります）",
                    cls.name
                );
                self.error(message, cls.span);
            }
        }
    }

    /// 無関係な2つのインターフェースから、同じ default メソッドを受け継いでいないか
    fn check_default_conflict(&mut self, cid: u16, cls: &ClassDecl, own_methods: &[Vec<OwnMethod>]) {
        let all = self.ancestors(cid);
        let instance_methods = |c: u16| own_methods[c as usize].iter().filter(|m| !m.2);
        let interfaces: Vec<u16> =
            all.iter().copied().filter(|&c| c != cid && self.classes[c as usize].is_interface).collect();
        for &a in &interfaces {
            for (name, m, ..) in instance_methods(a).filter(|m| !m.1.is_abstract) {
                let declares = |c: u16| instance_methods(c).any(|o| o.1.key == m.key);
                let conflict = interfaces.iter().copied().find(|&b| {
                    b != a && declares(b) && !self.is_subclass(a, b) && !self.is_subclass(b, a)
                });
                let Some(b) = conflict else { continue };
                // クラス側の実装か、両方を継承したインターフェースでの上書きがあればよい
                let resolved = all.iter().any(|&c| {
                    declares(c)
                        && (!self.classes[c as usize].is_interface
                            || c == cid
                            || (c != a && c != b && (self.is_subclass(c, a) || self.is_subclass(c, b))))
                });
                if !resolved {
                    let other = self.classes[b as usize].name.clone();
                    self.error(
                        format!(
                            "'{}' は '{}' と '{}' から同じメソッド '{}' を受け継ぐため、オーバーライドする必要があります",
                            cls.name, self.classes[a as usize].name, other, name
                        ),
                        cls.span,
                    );
                    return;
                }
            }
        }
    }

    /// 自分自身と、すべての親クラス・インターフェース
    pub(super) fn ancestors(&self, cid: u16) -> Vec<u16> {
        let mut out = vec![self.origin(cid)];
        let mut i = 0;
        while i < out.len() {
            let info = &self.classes[out[i] as usize];
            for &c in info.parent.iter().chain(&info.interfaces) {
                let c = self.origin(c);
                if !out.contains(&c) {
                    out.push(c);
                }
            }
            i += 1;
        }
        out
    }

    /// private フィールドを使える場所か。親クラスの private フィールドは、子クラスには受け継がれない
    pub(super) fn check_field_access(&mut self, cid: u16, field: &FieldInfo, span: Span) {
        let owner = field.owner;
        if !self.classes[owner as usize].private_fields.contains(&field.name) {
            return;
        }
        let inherited = owner != self.origin(cid) && !self.is_enclosed_by(owner);
        if inherited || !self.can_access_private(owner) {
            let hint = if inherited { "（子クラスからも直接は使えません）" } else { "" };
            self.error(
                format!(
                    "private フィールド '{}.{}' にはクラス外からアクセスできません{}",
                    self.classes[owner as usize].name, field.name, hint
                ),
                span,
            );
        }
    }

    /// 解析中のクラスが `outer` の内側に書かれているか
    fn is_enclosed_by(&self, outer: u16) -> bool {
        let mut cur = self.current_class;
        for _ in 0..32 {
            let Some(c) = cur else { return false };
            if self.origin(c) == outer {
                return true;
            }
            let enclosing = self.classes[c as usize].enclosing.as_ref();
            cur = enclosing.and_then(|n| self.class_name_to_id.get(n)).copied();
        }
        false
    }

    /// final フィールドへの代入は、初期値がないときのコンストラクタの中だけで許される
    pub(super) fn check_final_field(&mut self, field: &FieldInfo, is_simple_assign: bool, span: Span) {
        let in_ctor = self.ctor_of == Some(field.owner) && self.current_class == self.ctor_of;
        if field.is_final && !(in_ctor && is_simple_assign && !field.has_init) {
            self.error(format!("final フィールド '{}' に再代入することはできません", field.name), span);
            return;
        }
        let assigned = self.scopes.iter_mut().rev().find_map(|s| s.get_mut(&format!("{BLANK_FIELD}{}", field.name)));
        if let Some(v) = assigned.filter(|_| in_ctor && is_simple_assign) {
            let again = v.initialized || v.maybe_assigned;
            v.initialized = true;
            if again {
                self.error(
                    format!("final フィールド '{}' には、すでに値が代入されている可能性があります", field.name),
                    span,
                );
            }
        }
    }

    /// 値が両方の型になることがありえない組み合わせか（キャストと instanceof の検査）
    pub(super) fn never_related(&self, from: Type, to: Type) -> bool {
        let is_value = |t: Type| t.is_numeric() || matches!(t, Type::Char | Type::Boolean | Type::String);
        match (from, to) {
            (Type::Class(a), Type::Class(b)) => {
                if self.is_subclass(a, b) || self.is_subclass(b, a) {
                    return false;
                }
                let (a, b) = (&self.classes[a as usize], &self.classes[b as usize]);
                match (a.is_interface, b.is_interface) {
                    (false, false) => true,
                    (false, true) => a.is_final || a.is_record,
                    (true, false) => b.is_final || b.is_record,
                    (true, true) => false,
                }
            }
            (Type::Class(_), t) | (t, Type::Class(_)) => is_value(t),
            (a, b) if is_value(a) != is_value(b) => {
                let other = if is_value(a) { b } else { a };
                functional::kind_of(other).is_some() || matches!(other, Type::StringBuilder | Type::MapEntry(..) | Type::Stream(_))
            }
            (a, b) => is_value(a) && is_value(b) && a != b,
        }
    }

    pub(super) fn check_related(&mut self, from: Type, to: Type, span: Span) {
        if self.never_related(from, to) {
            let name = |t: Type| ElemType::from_type(t).map_or_else(|| self.format_type(t), |e| e.boxed_display_name());
            let (from, to) = (name(from), name(to));
            self.error(
                format!("{from} 型の値が {to} 型になることはありません（型に継承関係がありません）"),
                span,
            );
        }
    }

    /// `Integer` の引数に渡した `char` のように、ラッパー型の中身とは違う基本型の値か
    pub(super) fn is_other_primitive(&self, value: &TypedExpr, target: Type) -> bool {
        fn is_plain(e: &TypedExpr) -> bool {
            match &e.kind {
                TypedExprKind::IntLit(_) | TypedExprKind::LongLit(_) | TypedExprKind::DoubleLit(_) | TypedExprKind::FloatLit(_) => true,
                TypedExprKind::CharLit(_) | TypedExprKind::LocalGet(_) => true,
                TypedExprKind::Unary { operand, .. } => is_plain(operand),
                TypedExprKind::Binary { left, right, .. } => is_plain(left) && is_plain(right),
                TypedExprKind::CallNative { name, .. } => name.ends_with("::valueOf"),
                _ => conversions::is_known(e),
            }
        }
        let is_number = |t: Type| t.is_numeric() || t == Type::Char;
        is_number(value.ty) && is_number(target) && value.ty != target && is_plain(value)
    }

    /// `List<Animal>` の引数に `List<Dog>` の変数を渡していないか
    /// `byte` の引数に int の値を渡していないか（引数では、範囲内の定数でも変換されない）
    pub(super) fn check_invariance(&mut self, func_id: u16, params: &[Type], args: &[TypedExpr], span: Span) {
        let widths = self.func_widths.get(&func_id).map(|w| w.1.clone()).unwrap_or_default();
        for (arg, width) in args.iter().zip(widths) {
            let to = match width {
                8 => "byte",
                16 => "short",
                _ => continue,
            };
            let from = self.int_width_of(arg);
            if matches!(arg.ty, Type::Int | Type::Char) && from > width {
                self.error(narrowing_message(arg.ty, from, to), span);
            }
        }
        for (i, (&p, a)) in params.iter().zip(args).enumerate() {
            let (Type::List(ElemType::Class(sup)), Type::List(ElemType::Class(sub))) = (p, a.ty) else { continue };
            let is_place = matches!(
                a.kind,
                TypedExprKind::LocalGet(_) | TypedExprKind::GetField { .. } | TypedExprKind::GlobalGet(_)
            );
            if is_place && self.origin(sup) != self.origin(sub) && self.invariant_params.contains(&(func_id, i)) {
                self.error(
                    format!(
                        "{} 型の引数に {} 型は渡せません（List<? extends {}> とすると受け取れます）",
                        self.format_type(p),
                        self.format_type(a.ty),
                        self.classes[sup as usize].name
                    ),
                    span,
                );
            }
        }
    }

    /// `<T extends Comparable<T>> void f(T t)` の `t` と、`Comparable<Integer>` の引数を覚えておく
    pub(super) fn note_param_bounds(&mut self, func_id: u16, params: &[Param], type_params: &[(String, Option<String>)]) {
        for (i, p) in params.iter().enumerate().filter(|(_, p)| p.ty.dims == 0) {
            let TypeAnn::Named(name) = &p.ty.base else { continue };
            if let Some((_, Some(bound))) = type_params.iter().find(|(n, _)| n == name) {
                self.param_bounds.insert((func_id, i), bound.clone());
            }
        }
    }

    /// 仮引数のうち、型引数がワイルドカードでも型パラメータでもない `List<クラス>` を覚えておく
    pub(super) fn note_invariant_params(&mut self, func_id: u16, params: &[Param], owner: Option<(u16, &[(String, Option<String>)])>) {
        let widths = params.iter().map(|p| if p.ty.dims == 0 { int_width(&p.ty) } else { 0 }).collect();
        self.func_widths.insert(func_id, (0, widths));
        for (i, p) in params.iter().enumerate() {
            let shade = self.shade_of(&p.ty);
            self.param_shades.insert((func_id, i), shade);
            if let Some(compared) = self.compared_type(&p.ty) {
                self.compared_params.insert((func_id, i), compared);
            }
            if let (TypeAnn::Named(name), true) = (&p.ty.base, p.ty.dims == u8::from(p.is_varargs)) {
                if self.lookup_type_param(name).is_some() {
                    // `<T> void m(T t)` の `T` は、クラスの型引数とは関係ない
                    let owner = owner.filter(|(_, own)| !own.iter().any(|(n, _)| n == name)).map(|(class, _)| class);
                    self.type_var_params.insert((func_id, i), (owner, name.clone()));
                }
            }
            if p.ty.dims > 0 {
                let element = TypeRef { dims: p.ty.dims - 1, ..p.ty.clone() };
                self.element_shades.insert((func_id, i), self.shade_of(&element));
            }
            if p.ty.base.is_primitive() && p.ty.dims == u8::from(p.is_varargs) {
                self.primitive_params.insert((func_id, i));
            }
            if p.ty.dims > 0 || !p.ty.base.is_primitive() {
                self.reference_params.insert((func_id, i));
            }
            let is_class = |a: &TypeAnn| {
                matches!(a, TypeAnn::Named(n) if self.lookup_type_param(n).is_none() && self.class_name_to_id.contains_key(n))
            };
            if p.ty.base == TypeAnn::List && !p.has_wildcard && p.ty.type_args.first().is_some_and(is_class) {
                self.invariant_params.insert((func_id, i));
            }
        }
    }

    /// `A.f()` や `E.C` のように、クラス名の後ろに書いた名前が見つからないときの説明
    pub(super) fn report_missing_static(&mut self, target: &Expr, name: &str, is_call: bool, span: Span) -> bool {
        let Some(cid) = self.class_of_path(target) else { return false };
        if matches!(&target.kind, ExprKind::Ident(n) if self.lookup_global_or_static_field(n).is_some()) {
            return false;
        }
        let info = &self.classes[cid as usize];
        let cls = &info.name;
        let msg = if is_call && self.find_static_methods(cid, name).is_some() {
            format!("引数に一致するメソッド '{cls}.{name}' が見つかりません")
        } else if is_call && info.methods.contains_key(name) {
            format!("static でないメソッド '{name}' は、クラス名 '{cls}' からは呼び出せません（インスタンスを作って呼び出してください）")
        } else if is_call {
            format!("クラス '{cls}' に static メソッド '{name}' は存在しません")
        } else if info.fields.iter().any(|f| f.name == name) {
            format!("static でないフィールド '{name}' は、クラス名 '{cls}' からは参照できません（インスタンスを作って参照してください）")
        } else if info.is_enum {
            format!("enum '{cls}' に定数 '{name}' は存在しません")
        } else {
            format!("クラス '{cls}' に static フィールド '{name}' は存在しません")
        };
        self.error(msg, span);
        true
    }

    pub(super) fn mark_declared(&mut self, name: &str, declared_as: DeclaredAs) {
        if let Some(v) = self.scopes.last_mut().and_then(|s| s.get_mut(name)) {
            v.declared_as = declared_as;
        }
    }

    /// 変数やフィールドの宣言に書かれた、クラスの種類
    pub(super) fn declared_as(&self, value: &TypedExpr) -> DeclaredAs {
        let found = match &value.kind {
            TypedExprKind::LocalGet(slot) => {
                let mut vars = self.scopes.iter().flat_map(|s| s.values()).filter(|v| v.slot == *slot).map(|v| v.declared_as);
                vars.find(|u| *u != DeclaredAs::Other)
            }
            TypedExprKind::CallNative { name, .. } if name == "Stack::new" => Some(DeclaredAs::Stack),
            TypedExprKind::GlobalGet(slot) => self.declared_kinds.get(slot).copied(),
            TypedExprKind::GetField { target, field_idx } => {
                let Type::Class(cid) = target.ty else { return DeclaredAs::Other };
                let field = self.classes[cid as usize].fields.iter().find(|f| f.idx == *field_idx);
                field.map(|f| match self.field_classes.get(&(f.owner, f.name.clone())) {
                    None if matches!(f.ty, Type::Map(..) | Type::Set(_)) => DeclaredAs::PlainInterface,
                    name => DeclaredAs::of(name.map(String::as_str)),
                })
            }
            _ => None,
        };
        found.unwrap_or(DeclaredAs::Other)
    }

    /// 仮引数を宣言する
    pub(super) fn declare_param(&mut self, p: &Param, ty: Type) -> u16 {
        let slot = self.declare_var(&p.name, ty, p.is_final, true, p.span);
        self.mark_primitive(&p.name, &p.ty);
        if p.ty.dims == 0 {
            self.mark_declared(&p.name, DeclaredAs::of(Some(&p.type_name)));
        }
        slot
    }

    /// `List<Number>`・`List<Object>`・`String[]` のように、`Type` だけでは中身の型が決まらない型か
    pub(super) fn holds_numbers(&self, ty: &TypeRef) -> bool {
        ty.type_args.iter().any(|a| self.is_hidden(a)) || (ty.dims > 0 && self.is_hidden(&ty.base))
    }

    fn is_hidden(&self, ty: &TypeAnn) -> bool {
        match ty {
            TypeAnn::String | TypeAnn::Object => true,
            TypeAnn::Named(n) => n == "CharSequence" || n == overloads::NUMBER_COMPARABLE || self.is_object_like(n),
            TypeAnn::Parameterized(base, args) => self.is_hidden(base) || args.iter().any(|a| self.is_hidden(a)),
            TypeAnn::Array(base, _) => self.is_hidden(base),
            _ => false,
        }
    }

    /// `int` などの基本型として宣言した変数に印を付ける
    pub(super) fn mark_primitive(&mut self, name: &str, ty: &TypeRef) {
        let is_open = self.is_open_type(ty);
        let is_open_array = ty.dims > 0 && self.is_open_type(&TypeRef { dims: 0, ..ty.clone() });
        let holds_numbers = self.holds_numbers(ty);
        let is_char_sequence = self.shade_of(&TypeRef { dims: 0, ..ty.clone() }) == overloads::Shade::CharSequence;
        let group = is_open.then(|| self.alloc_boxed_group());
        if let Some(v) = self.scopes.last_mut().and_then(|s| s.get_mut(name)) {
            v.int_width = int_width(ty);
            v.is_declared_object = ty.dims == 0 && ty.base == TypeAnn::Object;
            if self.active_type_params.iter().any(|f| !f.is_empty()) || super::closures::is_primitive_operator(ty) || is_open || is_open_array || holds_numbers || is_char_sequence {
                v.written = Some(self.written_types.len() as u32);
                self.written_types.push(ty.clone());
            }
            v.boxed_int_group = v.boxed_int_group.or(group);
            v.array_kind = ArrayKind::of(ty);
            v.is_boxed |= ty.dims <= 1 && ty.base.is_boxed_primitive();
        }
        if ty.dims == 0 && ty.base.is_primitive() {
            if let Some(v) = self.scopes.last_mut().and_then(|s| s.get_mut(name)) {
                v.is_primitive = true;
            }
        }
    }

    /// `Object` 型と書いて宣言した変数か、`(Object) x` なら true。
    /// 型を推論できずに `Object` として扱っている式とは区別する
    pub(super) fn is_declared_object(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Cast { target_ty, .. } => *target_ty == TypeAnn::Object,
            ExprKind::Ident(name) => {
                let frames = self.capture_stack.iter().rev().map(|f| &f.scopes);
                let mut scopes = std::iter::once(&self.scopes).chain(frames).flat_map(|s| s.iter().rev());
                scopes.find_map(|s| s.get(name)).is_some_and(|v| v.is_declared_object)
            }
            _ => false,
        }
    }

    /// `Object` や `var` の変数は、ラムダ式やメソッド参照では初期化できない
    pub(super) fn check_lambda_target(&mut self, ty: &TypeRef, init: &Expr) {
        if let (ExprKind::ArrayLiteral { elem_ty: None, elements }, true) = (&init.kind, ty.dims > 0) {
            let elem = TypeRef { dims: ty.dims - 1, ..ty.clone() };
            for e in elements {
                self.check_lambda_target(&elem, e);
            }
        } else if (ty.dims > 0 || matches!(ty.base, TypeAnn::Object | TypeAnn::Var | TypeAnn::String) || ty.base.is_primitive())
            && matches!(init.kind, ExprKind::Lambda { .. } | ExprKind::MethodRef { .. })
        {
            let name = match &ty.base {
                _ if ty.dims > 0 => "配列",
                TypeAnn::Var => "var",
                TypeAnn::Object => "Object",
                TypeAnn::String => "String",
                _ => "基本型",
            };
            self.error(
                format!("ラムダ式やメソッド参照は、{name} の変数には代入できません（Runnable などの関数型インターフェースで宣言してください）"),
                init.span,
            );
        }
    }

    /// `() -> 1` のように、値を捨てるラムダ式に、値だけの式は書けない
    pub(super) fn check_void_lambda_body(&mut self, body: &Expr) {
        if !is_statement_expr(body) {
            self.error("値を返さないラムダ式の本体には、メソッド呼び出しや代入などの文を書いてください", body.span);
        }
    }

    /// `for` の初期化と更新の部分には、`;` を付ければ文になる式だけを書ける
    pub(super) fn check_for_part(&mut self, part: &Expr) {
        if !is_statement_expr(part) {
            self.error("文ではありません。for の初期化と更新の部分には、i++ や i += 2 のような代入やメソッド呼び出しを書いてください", part.span);
        }
    }

    /// `switch` に使えない基本型
    pub(super) fn check_switch_selector(&mut self, selector: &TypedExpr, span: Span) {
        let is_unusable = matches!(selector.ty, Type::Long | Type::Float | Type::Double | Type::Boolean);
        if is_unusable && !self.may_be_null_boxed(selector) {
            self.error(format!("switch の対象に {} 型は使えません", self.format_type(selector.ty)), span);
        }
    }

    /// `case null` は、null になりうる型にだけ書ける
    pub(super) fn check_null_label(&mut self, selector: &TypedExpr, span: Span) {
        if self.is_plain_value(selector) {
            self.error("基本型の値は null にならないので、case null は書けません", span);
        }
    }

    /// ラッパー型ではない、基本型の値か
    pub(super) fn is_plain_value(&self, value: &TypedExpr) -> bool {
        if !value.ty.is_numeric() && !matches!(value.ty, Type::Char | Type::Boolean) {
            return false;
        }
        match value.kind {
            // `var` やラムダ式の引数は、どちらか分からないことがある
            TypedExprKind::LocalGet(slot) => {
                self.scopes.iter().rev().flat_map(|s| s.values()).find(|v| v.slot == slot).is_some_and(|v| v.is_primitive)
            }
            _ => !self.may_be_null_boxed(value),
        }
    }

    /// `synchronized (lock)` の `lock`
    pub(super) fn analyze_lock(&mut self, lock: &Expr) -> TypedExpr {
        let value = self.analyze_expr(lock);
        if self.is_plain_value(&value) || matches!(value.ty, Type::Null | Type::Void) {
            self.error("synchronized の ( ) には、オブジェクトを書いてください", lock.span);
        }
        let (ty, line) = (value.ty, value.line);
        TypedExpr { kind: TypedExprKind::CallNative { name: crate::parser::LOCK_CHECK.to_string(), args: vec![value] }, ty, line }
    }

    /// `case A a:` の前後で、次の case に処理が続くと、変数 a の値が決まらない
    pub(super) fn check_pattern_flow(&mut self, arms: &[SwitchArm], typed: &[TypedSwitchArm]) {
        fn binds(pattern: &Pattern) -> bool {
            match pattern {
                Pattern::Binding { var_name, .. } => var_name != "_",
                Pattern::Record { components, .. } => components.iter().any(binds),
            }
        }
        let has_binding = |arm: &SwitchArm| match arm.labels.first() {
            Some(SwitchLabel::TypePattern { var_name, .. }) => var_name != "_",
            Some(SwitchLabel::RecordPattern { pattern, .. }) => binds(pattern),
            _ => false,
        };
        let mut continues = false;
        for (i, (arm, typed)) in arms.iter().zip(typed).enumerate() {
            if arm.is_arrow {
                return;
            }
            if continues && !arm.body.is_empty() && has_binding(arm) {
                self.error("前の case の処理が、このパターンの case に続いています（break を書いてください）", arm.span);
            } else if arm.body.is_empty() && has_binding(arm) && arms[i + 1..].iter().any(|a| !a.body.is_empty()) {
                self.error("変数を宣言するパターンの case から、次の case に続けることはできません（break を書いてください）", arm.span);
            }
            continues = stmts_complete(&typed.body);
        }
    }

    /// 解析中の try・catch のどこかで代入された変数に印を付ける
    pub(super) fn mark_maybe_assigned(&mut self, after: &[HashMap<String, bool>]) {
        for (scope, snap) in self.scopes.iter_mut().zip(after) {
            for (name, v) in scope.iter_mut() {
                v.maybe_assigned |= snap.get(name).copied().unwrap_or(false);
            }
        }
    }
}
