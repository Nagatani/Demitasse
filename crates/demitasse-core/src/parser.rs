use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::lexer::{Token, TokenKind};
use crate::span::Span;

struct Modifiers {
    is_public: bool,
    is_private: bool,
    is_protected: bool,
    is_static: bool,
    is_final: bool,
    is_abstract: bool,
    is_override: bool,
    is_sealed: bool,
    is_non_sealed: bool,
    is_default: bool,
}

impl Modifiers {
    fn access(&self) -> Access {
        match self {
            Self { is_public: true, .. } => Access::Public,
            Self { is_protected: true, .. } => Access::Protected,
            Self { is_private: true, .. } => Access::Private,
            _ => Access::Package,
        }
    }
}

fn is_modifier(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::KwPublic
            | TokenKind::KwProtected
            | TokenKind::KwPrivate
            | TokenKind::KwStatic
            | TokenKind::KwFinal
            | TokenKind::KwAbstract
    )
}

/// `synchronized (lock)` の `lock` を調べる呼び出しの名前
pub(crate) const LOCK_CHECK: &str = "synchronized";

/// 今いる場所で、`return` と `yield` を書けるか
#[derive(Debug, Clone, Copy, Default)]
struct JumpContext {
    /// `return` を書けない場所なら、その名前
    no_return: Option<&'static str>,
    in_switch_expr: bool,
}

pub struct Parser {
    /// 直前に読んだ型に `?` があった
    saw_wildcard: bool,
    /// 直前に読んだ型の型引数に、`?` があった
    type_has_wildcard: bool,
    /// 直前に読んだ型は、`List<? extends Number>` や `List<?>` のように、要素を追加できない
    type_is_read_only: bool,
    read_only_vars: Vec<Span>,
    typed_calls: Vec<(Span, Vec<TypeAnn>)>,
    declared_types: Vec<(Span, String)>,
    /// 最後に読んだ型の、書かれているとおりの名前
    last_type_name: String,
    has_raw_comparable: bool,
    multi_bound_params: Vec<String>,
    functional_types: Vec<String>,
    /// `App.main(args)` のように、クラス名を付けて `main` を呼ばれているクラス
    called_mains: std::collections::HashSet<String>,
    jumps: JumpContext,
    tokens: Vec<Token>,
    pos: usize,
    diagnostics: Vec<Diagnostic>,
    anon_classes: Vec<ClassDecl>,
    /// `<T extends A & B>` の上限として使う、`A` と `B` を継承した型
    intersections: Vec<ClassDecl>,
    static_inits: Vec<InitBlock>,
    /// 直前に読んだ匿名クラスの、`{ … }` の初期化ブロック
    anon_inits: Vec<InitBlock>,
    user_defined_types: std::collections::HashSet<String>,
    /// 一緒にコンパイルするほかのファイルで宣言されたクラス
    package_types: std::collections::HashSet<String>,
    unqualified_stdlib_refs: Vec<(String, Span)>,
    /// `import static` の（クラス名, メンバー名か `*`）
    static_imports: Vec<(String, String)>,
    /// ソース中で宣言されている変数・メソッドの名前（static import より優先する）
    declared_names: std::collections::HashSet<String>,
    /// 何番目のファイルか（匿名クラスやローカルクラスに、ほかと重ならない名前を付ける）
    file_index: usize,
    /// `prelude.java` の宣言を使う型
    prelude_types: Vec<&'static str>,
    local_classes: Vec<String>,
    /// 今いる場所で使える型パラメータと、そのうちクラスのものの数
    type_scope: Vec<(String, Option<String>)>,
    class_scope_len: usize,
    /// `type_scope` のうち、今のメンバーから見えるものの始まり（static なら、クラスの分を除く）と、
    /// static でないメンバーでの値
    visible_from: usize,
    class_visible_from: usize,
    /// 変数の宣言に書かれた型引数（`new ArrayList<>() {{ ... }}` の型を決めるため）
    declared_args: Vec<TypeAnn>,
}

impl Parser {
    /// `jumps` の中として `parse` を実行し、終わったら元に戻す
    fn with_jumps<T>(&mut self, jumps: JumpContext, parse: impl FnOnce(&mut Self) -> T) -> T {
        let outer = std::mem::replace(&mut self.jumps, jumps);
        let result = parse(self);
        self.jumps = outer;
        result
    }

    /// `static { … }` や `{ … }` の中身
    fn parse_initializer(&mut self, fields_before: usize) -> Option<InitBlock> {
        let jumps = JumpContext { no_return: Some("初期化ブロック"), in_switch_expr: false };
        let body = self.with_jumps(jumps, Self::parse_block_stmts)?;
        Some(InitBlock { body, fields_before })
    }

    /// `if` や繰り返しの本体。宣言だけを書くことはできない
    fn parse_body(&mut self) -> Option<Stmt> {
        let is_type = self.is_local_type_start();
        let body = self.parse_stmt()?;
        if is_type || matches!(body.kind, StmtKind::VarDecl { .. } | StmtKind::Multi(_)) {
            self.error("if や繰り返しの本体に、変数やクラスの宣言だけを書くことはできません（{ } で囲んでください）", body.span);
        }
        Some(body)
    }

    pub fn new(tokens: Vec<Token>) -> Self {
        let (mut tokens, annotation_errors) = strip_annotations(tokens);
        rename_contextual_keywords(&mut tokens);
        let mut user_defined_types = std::collections::HashSet::new();
        for i in 0..tokens.len().saturating_sub(1) {
            if matches!(
                tokens[i].kind,
                TokenKind::KwClass | TokenKind::KwInterface | TokenKind::KwRecord | TokenKind::KwEnum
            ) {
                if let TokenKind::Ident(ref name) = tokens[i + 1].kind {
                    user_defined_types.insert(name.clone());
                }
            }
        }
        let mut prelude_types = Vec::new();
        if crate::uses_prelude(&tokens) {
            for name in ["Iterable", "Iterator"] {
                if user_defined_types.insert(name.to_string()) {
                    prelude_types.push(name);
                }
            }
        }
        for (names, _) in crate::JAVA_LIBRARIES.iter().filter(|(names, _)| crate::uses_library(&tokens, names)) {
            for name in *names {
                if user_defined_types.insert(name.to_string()) {
                    prelude_types.push(name);
                }
            }
        }
        let mut declared_names = std::collections::HashSet::new();
        for w in tokens.windows(2) {
            let after_type = match &w[0].kind {
                TokenKind::Ident(s) => s != "yield",
                k => matches!(
                    k,
                    TokenKind::KwInt
                        | TokenKind::KwLong
                        | TokenKind::KwShort
                        | TokenKind::KwByte
                        | TokenKind::KwDouble
                        | TokenKind::KwFloat
                        | TokenKind::KwChar
                        | TokenKind::KwBoolean
                        | TokenKind::KwVoid
                        | TokenKind::KwVar
                        | TokenKind::RBracket
                ),
            };
            if let (true, TokenKind::Ident(name)) = (after_type, &w[1].kind) {
                declared_names.insert(name.clone());
            }
        }
        Self {
            static_imports: Vec::new(),
            declared_names,
            file_index: 0,
            prelude_types,
            local_classes: Vec::new(),
            tokens,
            pos: 0,
            diagnostics: annotation_errors,
            saw_wildcard: false,
            type_has_wildcard: false,
            type_is_read_only: false,
            read_only_vars: Vec::new(),
            typed_calls: Vec::new(),
            declared_types: Vec::new(),
            last_type_name: String::new(),
            has_raw_comparable: false,
            multi_bound_params: Vec::new(),
            functional_types: Vec::new(),
            called_mains: std::collections::HashSet::new(),
            jumps: JumpContext::default(),
            type_scope: Vec::new(),
            class_scope_len: 0,
            visible_from: 0,
            class_visible_from: 0,
            declared_args: Vec::new(),
            anon_classes: Vec::new(),
            intersections: Vec::new(),
            static_inits: Vec::new(),
            anon_inits: Vec::new(),
            user_defined_types,
            package_types: std::collections::HashSet::new(),
            unqualified_stdlib_refs: Vec::new(),
        }
    }

    pub fn parse_program(mut self) -> Result<Program, Vec<Diagnostic>> {
        let mut globals = Vec::new();
        let mut methods = Vec::new();
        let mut classes = Vec::new();
        let mut public_top_level_types = Vec::new();
        let mut imports: Vec<String> = Vec::new();
        let mut has_compact_member = false;
        let mut top_level_types: Vec<(String, Span)> = Vec::new();
        // private など、内部クラスにだけ付けられる修飾子の付いた型
        let mut nested_only = Vec::new();

        // Parse optional package / import declarations
        while matches!(self.peek_kind(), TokenKind::KwPackage | TokenKind::KwImport) {
            if self.peek_kind() == &TokenKind::KwImport {
                self.advance(); // 'import'
                let is_static = self.peek_kind() == &TokenKind::KwStatic;
                if is_static {
                    self.advance();
                }
                let mut path = String::new();
                let path_start = self.current_span();
                while !self.is_eof() && self.peek_kind() != &TokenKind::Semicolon {
                    match self.advance().kind.clone() {
                        TokenKind::Ident(s) => {
                            if !path.is_empty() && !path.ends_with('.') {
                                path.push(' ');
                            }
                            path.push_str(&s);
                        }
                        TokenKind::Dot => path.push('.'),
                        TokenKind::Star => path.push('*'),
                        _ => {}
                    }
                }
                if let Some(message) = crate::imports::import_error(&path, is_static) {
                    self.diagnostics.push(Diagnostic::type_err(message, path_start.merge(self.prev_span())));
                }
                if self.peek_kind() == &TokenKind::Semicolon {
                    self.advance();
                }
                if is_static {
                    let mut parts = path.rsplit('.');
                    if let (Some(member), Some(class)) = (parts.next(), parts.next()) {
                        self.static_imports.push((class.to_string(), member.to_string()));
                    }
                }
                if !path.is_empty() {
                    imports.push(path);
                }
            } else {
                self.skip_until_semicolon();
            }
        }

        while !self.is_eof() {
            // `class A { };` のような、宣言の後ろの余分な `;`
            if self.peek_kind() == &TokenKind::Semicolon {
                self.advance();
                continue;
            }
            let start_pos = self.pos;
            let mods = self.consume_modifiers_and_annotations();
            let is_static = mods.is_static;
            let is_final = mods.is_final;
            let is_abstract = mods.is_abstract;
            let is_override = mods.is_override;

            let is_type = matches!(
                self.peek_kind(),
                TokenKind::KwClass | TokenKind::KwInterface | TokenKind::KwRecord | TokenKind::KwEnum
            );
            if let (true, TokenKind::Ident(name)) = (is_type, self.peek_kind_at(1).clone()) {
                let span = self.tokens[self.pos + 1].span;
                if mods.is_private || mods.is_protected || mods.is_static {
                    nested_only.push(span);
                }
                if mods.is_public {
                    public_top_level_types.push((name.clone(), span));
                }
                top_level_types.push((name, span));
            }

            if self.peek_kind() == &TokenKind::KwClass {
                let before_len = classes.len();
                let class_name = top_level_types.last().map(|(name, _)| name.clone());
                self.parse_class(is_abstract, is_final, mods.is_sealed, mods.is_non_sealed, &mut methods, &mut classes);
                if mods.is_static {
                    // 中のクラスは、外側のクラスより先に並んでいる
                    if let Some(c) = classes[before_len..].iter_mut().find(|c| Some(&c.name) == class_name.as_ref()) {
                        c.is_static_nested = true;
                    }
                }
            } else if self.peek_kind() == &TokenKind::KwInterface {
                if let Some(cls) = self.parse_interface(mods.is_sealed, mods.is_non_sealed, &mut methods, &mut classes) {
                    classes.push(cls);
                } else {
                    self.synchronize_top_level();
                }
            } else if self.peek_kind() == &TokenKind::KwRecord {
                if let Some(cls) = self.parse_record() {
                    classes.push(cls);
                } else {
                    self.synchronize_top_level();
                }
            } else if self.peek_kind() == &TokenKind::KwEnum {
                if let Some(cls) = self.parse_enum() {
                    classes.push(cls);
                } else {
                    self.synchronize_top_level();
                }
            } else if self.peek_kind() == &TokenKind::Lt || self.is_type_start() {
                has_compact_member = true;
                let decl_start = self.current_span();
                let m_type_params = if self.peek_kind() == &TokenKind::Lt {
                    self.parse_type_param_list()
                } else {
                    Vec::new()
                };
                if let Some(ty) = self.parse_type_ref() {
                    if self.peek_kind() == &TokenKind::LParen && ty.dims == 0 && ty.type_args.is_empty() {
                        self.error(
                            "メソッドの戻り値の型（void / int など）が必要です",
                            decl_start,
                        );
                        self.synchronize_top_level();
                    } else if let Some((name, name_span)) = self.expect_ident("メソッド名または変数名") {
                        if self.peek_kind() == &TokenKind::LParen {
                            if let Some(mut m) = self.parse_method_rest(
                                ty,
                                name,
                                decl_start.merge(name_span),
                                is_static,
                                is_override,
                                is_abstract,
                            ) {
                                m.type_params = m_type_params;
                                m.access = mods.access();
                                m.is_final = is_final;
                                methods.push(m);
                            } else {
                                self.synchronize_top_level();
                            }
                        } else {
                            // Top-level field in Compact Source File
                            let span = decl_start.merge(name_span);
                            self.check_first_global(name_span);
                            self.parse_field_rest(ty, name, span, is_static, is_final, &mut globals);
                        }
                    } else {
                        self.synchronize_top_level();
                    }
                } else {
                    self.synchronize_top_level();
                }
            } else {
                let span = self.current_span();
                self.error(
                    "メソッド定義（例: void main() { ... }）または class / record 宣言が必要です",
                    span,
                );
                self.synchronize_top_level();
            }

            if self.pos == start_pos && !self.is_eof() {
                self.advance();
            }
        }

        if !has_compact_member {
            for span in nested_only {
                self.error("一番外側のクラスやインターフェースに、private・protected・static は付けられません", span);
            }
        }
        classes.extend(self.anon_classes);
        classes.extend(self.intersections);

        // In class-based (non-compact) source files, require explicit imports for non-java.lang stdlib classes
        if !has_compact_member && !top_level_types.is_empty() {
            let has_module_java_base = imports.iter().any(|im| im == "module java.base");
            if !has_module_java_base {
                let mut reported = std::collections::HashSet::new();
                for (ref_name, span) in &self.unqualified_stdlib_refs {
                    if top_level_types.iter().any(|(d, _)| d == ref_name)
                        || self.package_types.contains(ref_name)
                        || classes.iter().any(|c| &c.name == ref_name)
                    {
                        continue;
                    }
                    if let Some(pkg) = stdlib_package_for(ref_name) {
                        let exact = format!("{}.{}", pkg, ref_name);
                        let wildcard = format!("{}.*", pkg);
                        let static_star = format!("{}.{}.*", pkg, ref_name);
                        let is_imported = imports
                            .iter()
                            .any(|im| im == &exact || im == &wildcard || im == &static_star);
                        if !is_imported && reported.insert(ref_name.clone()) {
                            self.diagnostics.push(Diagnostic::type_err(
                                format!(
                                    "'{}' を使用するには 'import {}.{};'（または 'import {}.*;'）が必要です",
                                    ref_name, pkg, ref_name, pkg
                                ),
                                *span,
                            ));
                        }
                    }
                }
            }
        }

        if self.diagnostics.is_empty() {
            Ok(Program {
                globals,
                local_classes: self.local_classes,
                read_only_vars: self.read_only_vars,
                typed_calls: self.typed_calls,
                declared_types: self.declared_types,
                functional_types: self.functional_types,
                has_raw_comparable: self.has_raw_comparable,
                multi_bound_params: std::mem::take(&mut self.multi_bound_params),
                has_prelude: false,
                uses_callable: false,
                static_inits: self.static_inits,
                methods,
                classes,
                public_top_level_types,
                top_level_types,
                is_compact_source: has_compact_member,
            })
        } else {
            Err(self.diagnostics)
        }
    }

    fn inject_builtin_collection_super(
        &self,
        coll_super: &str,
        type_args: &[TypeRef],
        fields: &mut Vec<FieldDecl>,
        methods: &mut Vec<MethodDecl>,
        span: Span,
    ) {
        let is_list = matches!(coll_super, "ArrayList" | "LinkedList");
        let is_set = matches!(coll_super, "HashSet" | "LinkedHashSet" | "TreeSet");
        let is_map = matches!(coll_super, "HashMap" | "LinkedHashMap" | "TreeMap");

        // `add(Integer)` に対する `add(String)` のような、オーバーロードは数えない
        let overrides = |methods: &[MethodDecl], name: &str, params: &[(&str, TypeRef)]| -> bool {
            let is_object = |t: &TypeRef| t.base == TypeAnn::Object || t.base == TypeAnn::Named("Object".to_string());
            let same = |a: &TypeRef, b: &TypeRef| {
                a.base == b.base || (!a.base.is_primitive() && !b.base.is_primitive() && (is_object(a) || is_object(b)))
            };
            methods.iter().any(|m| {
                !m.is_static
                    && m.name == name
                    && m.params.len() == params.len()
                    && m.params.iter().zip(params).all(|(p, (_, ty))| same(&p.ty, ty))
            })
        };
        let make_delegate = |name: &str, params: Vec<(&str, TypeRef)>, ret: TypeRef, is_void: bool| -> MethodDecl {
            let call_args: Vec<Expr> = params
                .iter()
                .map(|(pname, _)| Expr {
                    kind: ExprKind::Ident((*pname).to_string()),
                    span,
                })
                .collect();
            let call_expr = Expr {
                kind: ExprKind::MethodCall {
                    target: Some(Box::new(Expr {
                        kind: ExprKind::FieldAccess {
                            target: Box::new(Expr { kind: ExprKind::This, span }),
                            name: "__backing".to_string(),
                        },
                        span,
                    })),
                    name: name.to_string(),
                    args: call_args,
                },
                span,
            };
            let stmt = if is_void {
                Stmt { kind: StmtKind::ExprStmt(call_expr), span }
            } else {
                Stmt { kind: StmtKind::Return(Some(call_expr)), span }
            };
            MethodDecl {
                name: name.to_string(),
                type_params: Vec::new(),
                params: params
                    .into_iter()
                    .map(|(pname, ty)| Param {
                        name: pname.to_string(),
                        ty,
                        is_varargs: false,
                        is_final: false,
                        has_wildcard: false,
                        type_name: String::new(),
                        span,
                    })
                    .collect(),
                return_type: ret,
                throws: Vec::new(),
                body: vec![stmt],
                access: Access::Public,
                is_static: false,
                is_override: false,
                is_final: false,
                is_abstract: false,
                enclosing_class: None,
                span,
            }
        };

        let obj_ty = TypeRef::scalar(TypeAnn::Object);
        let int_ty = TypeRef::scalar(TypeAnn::Int);
        let bool_ty = TypeRef::scalar(TypeAnn::Boolean);
        let str_ty = TypeRef::scalar(TypeAnn::String);
        let void_ty = TypeRef::scalar(TypeAnn::Void);

        if is_list {
            let elem_ty = type_args.first().cloned().unwrap_or_else(|| obj_ty.clone());
            fields.push(FieldDecl {
                is_static: false,
                is_final: false,
                ty: TypeRef {
                    base: TypeAnn::List,
                    dims: 0,
                    type_args: vec![elem_ty.base.clone()],
                },
                name: "__backing".to_string(),
                init: Some(Expr {
                    kind: ExprKind::NewList {
                        elem_ty: Some(elem_ty.base.clone()),
                        init: None,
                        stack: false,
                        deque: false,
                        named: None,
                    },
                    span,
                }),
                span,
            });
            let specs: Vec<(&str, Vec<(&str, TypeRef)>, TypeRef, bool)> = vec![
                ("add", vec![("e", elem_ty.clone())], bool_ty.clone(), false),
                ("add", vec![("index", int_ty.clone()), ("e", elem_ty.clone())], void_ty.clone(), true),
                ("get", vec![("index", int_ty.clone())], elem_ty.clone(), false),
                ("set", vec![("index", int_ty.clone()), ("e", elem_ty.clone())], elem_ty.clone(), false),
                ("remove", vec![("index", int_ty.clone())], elem_ty.clone(), false),
                ("remove", vec![("o", obj_ty.clone())], bool_ty.clone(), false),
                ("size", vec![], int_ty.clone(), false),
                ("isEmpty", vec![], bool_ty.clone(), false),
                ("contains", vec![("o", elem_ty.clone())], bool_ty.clone(), false),
                ("indexOf", vec![("o", elem_ty.clone())], int_ty.clone(), false),
                ("clear", vec![], void_ty.clone(), true),
                ("toString", vec![], str_ty.clone(), false),
            ];
            for (name, params, ret, is_void) in specs {
                if !overrides(methods, name, &params) {
                    methods.push(make_delegate(name, params, ret, is_void));
                }
            }
        } else if is_set {
            let elem_ty = type_args.first().cloned().unwrap_or_else(|| obj_ty.clone());
            fields.push(FieldDecl {
                is_static: false,
                is_final: false,
                ty: TypeRef {
                    base: TypeAnn::Set,
                    dims: 0,
                    type_args: vec![elem_ty.base.clone()],
                },
                name: "__backing".to_string(),
                init: Some(Expr {
                    kind: ExprKind::NewSet {
                        elem_ty: Some(elem_ty.base.clone()),
                        init: None,
                        linked: coll_super == "LinkedHashSet",
                        sorted: coll_super == "TreeSet",
                    },
                    span,
                }),
                span,
            });
            let specs: Vec<(&str, Vec<(&str, TypeRef)>, TypeRef, bool)> = vec![
                ("add", vec![("e", elem_ty.clone())], bool_ty.clone(), false),
                ("remove", vec![("o", elem_ty.clone())], bool_ty.clone(), false),
                ("contains", vec![("o", elem_ty.clone())], bool_ty.clone(), false),
                ("size", vec![], int_ty.clone(), false),
                ("isEmpty", vec![], bool_ty.clone(), false),
                ("clear", vec![], void_ty.clone(), true),
                ("toString", vec![], str_ty.clone(), false),
            ];
            for (name, params, ret, is_void) in specs {
                if !overrides(methods, name, &params) {
                    methods.push(make_delegate(name, params, ret, is_void));
                }
            }
        } else if is_map {
            let k_ty = type_args.first().cloned().unwrap_or_else(|| obj_ty.clone());
            let v_ty = type_args.get(1).cloned().unwrap_or_else(|| obj_ty.clone());
            fields.push(FieldDecl {
                is_static: false,
                is_final: false,
                ty: TypeRef {
                    base: TypeAnn::Map,
                    dims: 0,
                    type_args: vec![k_ty.base.clone(), v_ty.base.clone()],
                },
                name: "__backing".to_string(),
                init: Some(Expr {
                    kind: ExprKind::NewMap {
                        key_ty: Some(k_ty.base.clone()),
                        val_ty: Some(v_ty.base.clone()),
                        init: None,
                        access_order: None,
                        linked: coll_super == "LinkedHashMap",
                        sorted: coll_super == "TreeMap",
                        legacy: false,
                        concurrent: false,
                        is_enum_map: false,
                    },
                    span,
                }),
                span,
            });
            let specs: Vec<(&str, Vec<(&str, TypeRef)>, TypeRef, bool)> = vec![
                ("put", vec![("k", k_ty.clone()), ("v", v_ty.clone())], v_ty.clone(), false),
                ("get", vec![("k", k_ty.clone())], v_ty.clone(), false),
                ("getOrDefault", vec![("k", k_ty.clone()), ("def", v_ty.clone())], v_ty.clone(), false),
                ("remove", vec![("k", k_ty.clone())], v_ty.clone(), false),
                ("containsKey", vec![("k", k_ty.clone())], bool_ty.clone(), false),
                ("containsValue", vec![("v", v_ty.clone())], bool_ty.clone(), false),
                ("size", vec![], int_ty.clone(), false),
                ("isEmpty", vec![], bool_ty.clone(), false),
                ("clear", vec![], void_ty.clone(), true),
                ("keySet", vec![], TypeRef { base: TypeAnn::Set, dims: 0, type_args: vec![k_ty.base.clone()] }, false),
                ("values", vec![], TypeRef { base: TypeAnn::Collection, dims: 0, type_args: vec![v_ty.base.clone()] }, false),
                ("toString", vec![], str_ty.clone(), false),
            ];
            let is_bounded = methods.iter().any(|m| m.name == "removeEldestEntry" && m.params.len() == 1);
            for (name, params, ret, is_void) in specs {
                if !overrides(methods, name, &params) {
                    methods.push(make_delegate(name, params, ret, is_void));
                }
            }
            if is_bounded {
                let mut method = make_delegate("__limitSize", Vec::new(), bool_ty.clone(), false);
                method.body = eldest_rule_body();
                methods.push(method);
                let this = Box::new(Expr { kind: ExprKind::This, span });
                let call = ExprKind::MethodCall { target: Some(this), name: "__limitSize".to_string(), args: Vec::new() };
                fields.push(FieldDecl {
                    is_static: false,
                    is_final: true,
                    ty: bool_ty.clone(),
                    name: "__limited".to_string(),
                    init: Some(Expr { kind: call, span }),
                    span,
                });
            }
        }
    }

    /// 本体の `}` まで来ていなければ `true`。メンバーの間の余分な `;` は読み飛ばす
    fn has_more_members(&mut self) -> bool {
        while self.peek_kind() == &TokenKind::Semicolon {
            self.advance();
        }
        !self.is_eof() && self.peek_kind() != &TokenKind::RBrace
    }

    fn parse_record(&mut self) -> Option<ClassDecl> {
        self.in_class_scope(Self::parse_record_decl)
    }

    fn parse_record_decl(&mut self) -> Option<ClassDecl> {
        let start = self.current_span();
        let modifiers = self.tokens[..self.pos].iter().rev().map(|t| &t.kind).take_while(|k| is_modifier(k));
        let record_access = modifiers.fold(Access::Package, |access, kind| match kind {
            TokenKind::KwPublic => Access::Public,
            TokenKind::KwProtected => Access::Protected,
            TokenKind::KwPrivate => Access::Private,
            _ => access,
        });
        self.advance(); // 'record'
        let (name, name_span) = self.expect_ident("record 名")?;
        let type_params = if self.peek_kind() == &TokenKind::Lt {
            self.parse_type_param_list()
        } else {
            Vec::new()
        };
        if !self.expect(&TokenKind::LParen, "'('") {
            return None;
        }

        let mut fields = Vec::new();
        let mut ctor_params = Vec::new();
        let mut ctor_body = Vec::new();
        let mut methods = Vec::new();

        if self.peek_kind() != &TokenKind::RParen {
            loop {
                let f_start = self.current_span();
                let mut ty = self.parse_type_ref()?;
                let is_varargs = (0..3).all(|k| self.peek_kind_at(k) == &TokenKind::Dot);
                if is_varargs {
                    self.pos += 3;
                    ty.dims += 1;
                }
                let (f_name, f_span) = self.expect_ident("コンポーネント名")?;
                let span = f_start.merge(f_span);

                fields.push(FieldDecl {
                    is_static: false,
                    is_final: true,
                    ty: ty.clone(),
                    name: f_name.clone(),
                    init: None,
                    span,
                });
                ctor_params.push(Param {
                    name: f_name.clone(),
                    ty: ty.clone(),
                    is_varargs,
                    is_final: false,
                    has_wildcard: false,
                    type_name: String::new(),
                    span,
                });
                // this.field = field;
                ctor_body.push(Stmt {
                    kind: StmtKind::ExprStmt(Expr {
                        kind: ExprKind::FieldAssign {
                            target: Box::new(Expr {
                                kind: ExprKind::This,
                                span,
                            }),
                            name: f_name.clone(),
                            op: AssignOp::Assign,
                            value: Box::new(Expr {
                                kind: ExprKind::Ident(f_name.clone()),
                                span,
                            }),
                        },
                        span,
                    }),
                    span,
                });
                // Accessor method: `Type field() { return this.field; }`
                methods.push(MethodDecl {
                    name: f_name.clone(),
                    type_params: Vec::new(),
                    params: vec![],
                    return_type: ty,
                    throws: Vec::new(),
                    body: vec![Stmt {
                        kind: StmtKind::Return(Some(Expr {
                            kind: ExprKind::FieldAccess {
                                target: Box::new(Expr {
                                    kind: ExprKind::This,
                                    span,
                                }),
                                name: f_name,
                            },
                            span,
                        })),
                        span,
                    }],
                    access: Access::Public,
                    is_static: false,
                    is_override: false,
                    is_final: false,
                    is_abstract: false,
                    enclosing_class: None,
                    span,
                });

                if self.peek_kind() == &TokenKind::Comma {
                    if is_varargs {
                        self.error("可変長引数（...）は、最後の引数にだけ使えます", span);
                    }
                    self.advance();
                } else {
                    break;
                }
            }
        }
        self.expect(&TokenKind::RParen, "')'");

        let mut interfaces = Vec::new();
        let mut super_args = Vec::new();
        if self.peek_kind() == &TokenKind::KwImplements {
            self.advance();
            loop {
                if let Some(iname) = self.parse_supertype_name("インターフェース名") {
                    self.parse_super_args(&iname, &mut super_args);
                    interfaces.push(iname);
                } else {
                    break;
                }
                if self.peek_kind() == &TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }

        if !self.expect(&TokenKind::LBrace, "'{'") {
            return None;
        }
        let mut static_inits = Vec::new();
        let mut compact_ctor_prefix: Vec<Stmt> = Vec::new();
        let mut extra_ctors: Vec<ConstructorDecl> = Vec::new();
        while self.has_more_members() {
            let start_pos = self.pos;
            let mods = self.consume_modifiers_and_annotations();
            let is_static = mods.is_static;
            let is_final = mods.is_final;
            let is_abstract = mods.is_abstract;
            let is_override = mods.is_override;
            if self.parse_member_type(&mods, &name) {
                // `anon_classes` に追加済み
            } else if is_static && self.peek_kind() == &TokenKind::LBrace {
                static_inits.extend(self.parse_initializer(fields.len()));
            }
            // Compact constructor: `public RecordName { ... }`
            else if matches!(self.peek_kind(), TokenKind::Ident(n) if n == &name)
                && self.peek_kind_at(1) == &TokenKind::LBrace
            {
                self.check_constructor_modifiers(&mods);
                self.check_canonical_access(&mods, record_access);
                self.advance(); // record name
                self.check_compact_assign(&ctor_params);
                let jumps = JumpContext { no_return: Some("コンパクトコンストラクタ"), in_switch_expr: false };
                if let Some(stmts) = self.with_jumps(jumps, Self::parse_block_stmts) {
                    compact_ctor_prefix.extend(stmts);
                } else {
                    self.synchronize_top_level();
                }
            } else if matches!(self.peek_kind(), TokenKind::Ident(n) if n == &name)
                && self.peek_kind_at(1) == &TokenKind::LParen
            {
                // Auxiliary or explicit canonical constructor: `public RecordName(args...) { ... }`
                let ctor_span = self.current_span();
                self.check_constructor_modifiers(&mods);
                if let Some(ctor) = self.parse_constructor() {
                    if is_canonical(&ctor, &ctor_params) {
                        self.check_canonical_access(&mods, record_access);
                    }
                    self.check_record_ctor(&ctor, &ctor_params, ctor_span);
                    extra_ctors.push(ctor);
                } else {
                    self.synchronize_top_level();
                }
            } else if self.peek_kind() == &TokenKind::Lt || self.is_type_start() {
                let mstart = self.current_span();
                let m_type_params = if self.peek_kind() == &TokenKind::Lt {
                    self.parse_type_param_list()
                } else {
                    Vec::new()
                };
                if let Some(ty) = self.parse_type_ref() {
                    if let Some((mname, mspan)) = self.expect_ident("メンバー名") {
                        if self.peek_kind() == &TokenKind::LParen {
                            if let Some(mut m) = self.parse_method_rest(
                                ty,
                                mname,
                                mstart.merge(mspan),
                                is_static,
                                is_override,
                                is_abstract,
                            ) {
                                m.type_params = m_type_params;
                                m.access = mods.access();
                                m.is_final = is_final;
                                self.check_accessor(&m, &ctor_params);
                                methods.push(m);
                            } else {
                                self.synchronize_top_level();
                            }
                        } else {
                            // Static constant / field in record
                            let span = mstart.merge(mspan);
                            if !is_static {
                                self.error(
                                    format!("record にはインスタンスフィールド '{mname}' を宣言できません（ヘッダーの成分として書いてください）"),
                                    span,
                                );
                            }
                            self.parse_field_rest(ty, mname, span, is_static, is_final, &mut fields);
                        }
                    } else {
                        self.synchronize_top_level();
                    }
                } else {
                    self.synchronize_top_level();
                }
            } else {
                let sp = self.current_span();
                self.error("record 本体にはメソッド定義またはコンパクトコンストラクタを記述してください", sp);
                self.synchronize_top_level();
            }
            if self.pos == start_pos && !self.is_eof() {
                self.advance();
            }
        }
        self.expect(&TokenKind::RBrace, "'}'");

        let mut full_ctor_body = compact_ctor_prefix;
        full_ctor_body.extend(ctor_body);
        let has_explicit_canonical = extra_ctors.iter().any(|c| is_canonical(c, &ctor_params));
        let mut constructors = Vec::new();
        if !has_explicit_canonical {
            constructors.push(ConstructorDecl {
                is_private: false,
                params: ctor_params,
                throws: Vec::new(),
                body: full_ctor_body,
                span: start.merge(name_span),
            });
        }
        constructors.extend(extra_ctors);

        Some(ClassDecl {
            name,
            type_params,
            super_class: None,
            interfaces,
            super_args,
            is_record: true,
            is_enum: false,
            is_interface: false,
            is_abstract: false,
            is_final: true,
            is_static_nested: true,
            is_sealed: false,
            is_non_sealed: false,
            permits: Vec::new(),
            fields,
            constructors,
            methods,
            private_fields: Vec::new(),
            static_inits,
            instance_inits: Vec::new(),
            enclosing_class: None,
            outer_type_params: Vec::new(),
            span: start.merge(name_span),
        })
    }

    /// すべての成分を受け取るコンストラクタは、record より狭い公開範囲にできない
    fn check_canonical_access(&mut self, mods: &Modifiers, record: Access) {
        if mods.access() < record {
            let message = match record {
                Access::Public => "public な record のコンストラクタには、public を付ける必要があります",
                Access::Protected => "protected な record のコンストラクタには、protected か public を付ける必要があります",
                _ => "record のすべての成分を受け取るコンストラクタに、private は付けられません",
            };
            self.error(message, self.current_span());
        }
    }

    /// トップレベルの変数の宣言を、JDK 25 の javac で読めるか。
    /// javac は、最初の名前のすぐ後ろが `,` か `[` だと、変数の宣言とみなさない（`int a = 1, b;` は読める）
    fn check_first_global(&mut self, name_span: Span) {
        let message = match self.peek_kind() {
            TokenKind::Comma => "クラスの外では、初期値のない変数をまとめて宣言できません（変数を1つずつ宣言するか、初期値を付けてください）",
            TokenKind::LBracket => "クラスの外では、変数名の後ろに [] を書けません（int[] a のように、型の後ろに書いてください）",
            _ => return,
        };
        self.error(message, name_span);
    }

    /// コンパクトコンストラクタの本体（今の位置から）で、フィールドに代入していないか
    fn check_compact_assign(&mut self, components: &[Param]) {
        let (mut k, mut depth) = (0, 0);
        loop {
            match self.peek_kind_at(k) {
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => depth -= 1,
                TokenKind::Eof => return,
                TokenKind::KwThis if self.peek_kind_at(k + 1) == &TokenKind::Dot => {
                    if let (TokenKind::Ident(name), TokenKind::Eq) = (self.peek_kind_at(k + 2), self.peek_kind_at(k + 3)) {
                        if components.iter().any(|c| &c.name == name) {
                            let message = format!(
                                "コンパクトコンストラクタの中で、フィールド '{name}' には代入できません（引数 '{name}' に代入すると、最後にフィールドへ入ります）"
                            );
                            self.error(message, self.tokens[self.pos + k].span);
                        }
                    }
                }
                _ => {}
            }
            k += 1;
            if depth == 0 {
                return;
            }
        }
    }

    fn check_record_ctor(&mut self, ctor: &ConstructorDecl, components: &[Param], span: Span) {
        let calls_this = ctor.body.iter().any(|s| {
            matches!(&s.kind, StmtKind::ExprStmt(Expr { kind: ExprKind::ThisCtorCall { .. }, .. }))
        });
        if !is_canonical(ctor, components) {
            if !calls_this {
                self.error("record の成分と引数が違うコンストラクタでは、this(...) を呼び出す必要があります", span);
            }
            return;
        }
        if calls_this {
            self.error("record のすべての成分を受け取るコンストラクタでは、this(...) を呼び出せません", span);
        }
        if !ctor.throws.is_empty() {
            self.error("record のすべての成分を受け取るコンストラクタに、throws は書けません", span);
        }
        if let Some((p, c)) = ctor.params.iter().zip(components).find(|(p, c)| p.name != c.name) {
            let message = format!("コンストラクタの引数 '{}' の名前は、record の成分と同じ '{}' にしてください", p.name, c.name);
            self.error(message, p.span);
        }
    }

    /// 自分で書いたアクセサ（成分と同じ名前の、引数のないメソッド）
    fn check_accessor(&mut self, m: &MethodDecl, components: &[Param]) {
        let Some(component) = components.iter().find(|c| c.name == m.name && m.params.is_empty()) else { return };
        let name = &m.name;
        if m.return_type.base != component.ty.base || m.return_type.dims != component.ty.dims {
            self.error(format!("アクセサ '{name}' の戻り値の型は、record の成分 '{name}' と同じにしてください"), m.span);
        } else if m.is_static {
            self.error(format!("アクセサ '{name}' に static は付けられません"), m.span);
        } else if m.access != Access::Public {
            self.error(format!("アクセサ '{name}' には public を付ける必要があります"), m.span);
        } else if !m.throws.is_empty() {
            self.error(format!("アクセサ '{name}' に throws は書けません"), m.span);
        }
    }

    fn parse_interface(
        &mut self,
        is_sealed: bool,
        is_non_sealed: bool,
        top_methods: &mut Vec<MethodDecl>,
        classes: &mut Vec<ClassDecl>,
    ) -> Option<ClassDecl> {
        self.in_class_scope(|p| p.parse_interface_decl(is_sealed, is_non_sealed, top_methods, classes))
    }

    fn parse_interface_decl(
        &mut self,
        is_sealed: bool,
        is_non_sealed: bool,
        top_methods: &mut Vec<MethodDecl>,
        classes: &mut Vec<ClassDecl>,
    ) -> Option<ClassDecl> {
        let start = self.current_span();
        self.advance(); // 'interface'
        let (iface_name, name_span) = self.expect_ident("インターフェース名")?;
        let type_params = if self.peek_kind() == &TokenKind::Lt {
            self.parse_type_param_list()
        } else {
            Vec::new()
        };
        let mut interfaces = Vec::new();
        let mut super_args = Vec::new();
        if self.peek_kind() == &TokenKind::KwExtends {
            self.advance();
            loop {
                if let Some(parent) = self.parse_supertype_name("親インターフェース名") {
                    self.parse_super_args(&parent, &mut super_args);
                    interfaces.push(parent);
                } else {
                    break;
                }
                if self.peek_kind() == &TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        let permits = self.parse_permits_clause();
        if !self.expect(&TokenKind::LBrace, "'{'") {
            return None;
        }

        let mut fields = Vec::new();
        let mut methods = Vec::new();
        while self.has_more_members() {
            let start_pos = self.pos;
            let mods = self.consume_modifiers_and_annotations();
            let is_static = mods.is_static;
            let is_override = mods.is_override;
            if self.peek_kind() == &TokenKind::KwClass {
                let before_len = classes.len();
                self.parse_class(mods.is_abstract, mods.is_final, mods.is_sealed, mods.is_non_sealed, top_methods, classes);
                for nc in &mut classes[before_len..] {
                    if nc.enclosing_class.is_none() {
                        nc.enclosing_class = Some(iface_name.clone());
                        // インターフェースの中のクラスは、書かなくても static
                        nc.is_static_nested = true;
                    }
                }
            } else if self.peek_kind() == &TokenKind::KwInterface {
                if let Some(mut cls) = self.parse_interface(mods.is_sealed, mods.is_non_sealed, top_methods, classes) {
                    cls.enclosing_class = Some(iface_name.clone());
                    classes.push(cls);
                } else {
                    self.synchronize_top_level();
                }
            } else if self.peek_kind() == &TokenKind::KwRecord {
                if let Some(mut cls) = self.parse_record() {
                    cls.enclosing_class = Some(iface_name.clone());
                    classes.push(cls);
                } else {
                    self.synchronize_top_level();
                }
            } else if self.peek_kind() == &TokenKind::KwEnum {
                if let Some(mut cls) = self.parse_enum() {
                    cls.enclosing_class = Some(iface_name.clone());
                    classes.push(cls);
                } else {
                    self.synchronize_top_level();
                }
            } else if self.peek_kind() == &TokenKind::Lt || self.is_type_start() {
                let mstart = self.current_span();
                let m_tp = if self.peek_kind() == &TokenKind::Lt {
                    self.parse_type_param_list()
                } else {
                    Vec::new()
                };
                if let Some(ty) = self.parse_type_ref() {
                    if let Some((mname, mspan)) = self.expect_ident("メンバー名") {
                        if self.peek_kind() == &TokenKind::LParen {
                            if let Some(mut m) = self.parse_method_rest(
                                ty,
                                mname,
                                mstart.merge(mspan),
                                is_static,
                                is_override,
                                true,
                            ) {
                                self.check_abstract_method(&mods, &m);
                                if m.is_abstract && !mods.is_abstract && (mods.is_private || is_static || mods.is_default) {
                                    let msg = format!("private・static・default を付けたメソッド '{}' には本体が必要です", m.name);
                                    self.error(msg, m.span);
                                }
                                if !m.is_abstract && !(mods.is_default || is_static || mods.is_private) {
                                    let msg = format!(
                                        "インターフェースのメソッド '{}' に本体を書くには default が必要です",
                                        m.name
                                    );
                                    self.error(msg, m.span);
                                }
                                m.type_params = m_tp;
                                if mods.is_private {
                                    m.access = Access::Private;
                                }
                                if !redeclares_object_method(&m) {
                                    methods.push(m);
                                }
                            } else {
                                self.synchronize_top_level();
                            }
                        } else {
                            // Interface constant field (implicitly public static final)
                            let span = mstart.merge(mspan);
                            if mods.is_private || mods.is_protected {
                                self.error(
                                    format!("インターフェースのフィールド '{mname}' に private や protected は付けられません"),
                                    span,
                                );
                            }
                            self.parse_field_rest(ty, mname, span, true, true, &mut fields);
                        }
                    } else {
                        self.synchronize_top_level();
                    }
                } else {
                    self.synchronize_top_level();
                }
            } else {
                self.advance();
            }
            if self.pos == start_pos && !self.is_eof() {
                self.advance();
            }
        }
        self.expect(&TokenKind::RBrace, "'}'");

        Some(ClassDecl {
            name: iface_name,
            type_params,
            super_class: None,
            interfaces,
            super_args,
            is_record: false,
            is_enum: false,
            is_interface: true,
            is_abstract: true,
            is_final: false,
            is_static_nested: true,
            is_sealed,
            is_non_sealed,
            permits,
            fields,
            constructors: Vec::new(),
            methods,
            private_fields: Vec::new(),
            static_inits: Vec::new(),
            instance_inits: Vec::new(),
            enclosing_class: None,
            outer_type_params: Vec::new(),
            span: start.merge(name_span),
        })
    }

    /// record や enum の中に書かれた型の宣言。型の宣言でなければ、何も読まずに false を返す
    fn parse_member_type(&mut self, mods: &Modifiers, owner: &str) -> bool {
        let mut nested = Vec::new();
        let first_local = self.anon_classes.len();
        let mut main_methods = Vec::new();
        let declared = match self.peek_kind() {
            TokenKind::KwClass => {
                self.parse_class(
                    mods.is_abstract,
                    mods.is_final,
                    mods.is_sealed,
                    mods.is_non_sealed,
                    &mut main_methods,
                    &mut nested,
                );
                if let Some(class) = nested.iter_mut().find(|c| c.enclosing_class.is_none()) {
                    class.is_static_nested |= mods.is_static;
                }
                None
            }
            TokenKind::KwInterface => {
                self.parse_interface(mods.is_sealed, mods.is_non_sealed, &mut main_methods, &mut nested)
            }
            TokenKind::KwRecord => self.parse_record(),
            TokenKind::KwEnum => self.parse_enum(),
            _ => return false,
        };
        if declared.is_none() && nested.is_empty() {
            self.synchronize_top_level();
        }
        nested.extend(declared);
        self.anon_classes.extend(nested);
        for class in &mut self.anon_classes[first_local..] {
            if class.enclosing_class.is_none() && !class.name.starts_with("__Anon_") {
                class.enclosing_class = Some(owner.to_string());
            }
        }
        true
    }

    fn parse_enum(&mut self) -> Option<ClassDecl> {
        self.in_class_scope(Self::parse_enum_decl)
    }

    fn parse_enum_decl(&mut self) -> Option<ClassDecl> {
        let start = self.current_span();
        self.advance(); // 'enum'
        let (enum_name, name_span) = self.expect_ident("enum 名")?;
        let mut interfaces = Vec::new();
        let mut super_args = Vec::new();
        if self.peek_kind() == &TokenKind::KwImplements {
            self.advance();
            loop {
                if let Some(iname) = self.parse_supertype_name("インターフェース名") {
                    self.parse_super_args(&iname, &mut super_args);
                    interfaces.push(iname);
                } else {
                    break;
                }
                if self.peek_kind() == &TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        if !self.expect(&TokenKind::LBrace, "'{'") {
            return None;
        }

        // Parse enum constants: `RED, GREEN("g") { ... }, BLUE;`
        let mut consts: Vec<(String, Vec<Expr>, Option<(Vec<FieldDecl>, Vec<MethodDecl>)>, Vec<InitBlock>, Span)> = Vec::new();
        while !self.is_eof()
            && self.peek_kind() != &TokenKind::RBrace
            && self.peek_kind() != &TokenKind::Semicolon
        {
            let (cname, cspan) = self.expect_ident("enum 定数名")?;
            let args = if self.peek_kind() == &TokenKind::LParen {
                self.parse_arg_list()?
            } else {
                Vec::new()
            };
            let body = if self.peek_kind() == &TokenKind::LBrace {
                self.parse_anon_body()
            } else {
                None
            };
            let inits = std::mem::take(&mut self.anon_inits);
            consts.push((cname, args, body, inits, cspan));
            if self.peek_kind() == &TokenKind::Comma {
                self.advance();
            } else {
                break;
            }
        }
        if self.peek_kind() == &TokenKind::Semicolon {
            self.advance();
        } else if self.peek_kind() != &TokenKind::RBrace {
            self.error("enum の定数の後にフィールドやメソッドを書くときは、定数の最後に ';' が必要です", self.prev_span());
        }

        // Hidden fields: `__name`, `__ordinal`
        let mut fields = vec![
            FieldDecl {
                is_static: false,
                is_final: true,
                ty: TypeRef::scalar(TypeAnn::String),
                name: "__name".to_string(),
                init: None,
                span: start,
            },
            FieldDecl {
                is_static: false,
                is_final: true,
                ty: TypeRef::scalar(TypeAnn::Int),
                name: "__ordinal".to_string(),
                init: None,
                span: start,
            },
        ];

        // Static final fields for each enum constant
        let has_const_bodies = consts.iter().any(|(_, _, body, ..)| body.is_some());
        for (ord, (cname, cargs, body, _, cspan)) in consts.iter().enumerate() {
            let mut full_args = Vec::with_capacity(2 + cargs.len());
            full_args.push(Expr {
                kind: ExprKind::StringLit(cname.clone()),
                span: *cspan,
            });
            full_args.push(Expr {
                kind: ExprKind::IntLit(ord as i32),
                span: *cspan,
            });
            full_args.extend(cargs.clone());
            let target_class = if body.is_some() {
                format!("{}${}", enum_name, cname)
            } else {
                enum_name.clone()
            };
            fields.push(FieldDecl {
                is_static: true,
                is_final: true,
                ty: TypeRef::scalar(TypeAnn::Named(enum_name.clone())),
                name: cname.clone(),
                init: Some(Expr {
                    kind: ExprKind::NewObject {
                        class_name: target_class,
                        type_args: Vec::new(),
                        args: full_args,
                    },
                    span: *cspan,
                }),
                span: *cspan,
            });
        }

        // Parse optional body (fields, constructors, methods)
        let mut user_ctors = Vec::new();
        let mut private_fields = Vec::new();
        let mut static_inits = Vec::new();
        let mut instance_inits = Vec::new();
        let mut methods = Vec::new();
        while self.has_more_members() {
            let start_pos = self.pos;
            let mods = self.consume_modifiers_and_annotations();
            let is_static = mods.is_static;
            let is_final = mods.is_final;
            let is_abstract = mods.is_abstract;
            let is_override = mods.is_override;
            if self.parse_member_type(&mods, &enum_name) {
                // `anon_classes` に追加済み
            } else if is_static && self.peek_kind() == &TokenKind::LBrace {
                static_inits.extend(self.parse_initializer(fields.len()));
            } else if self.peek_kind() == &TokenKind::LBrace {
                instance_inits.extend(self.parse_initializer(fields.len()));
            } else if matches!(self.peek_kind(), TokenKind::Ident(n) if n == &enum_name)
                && self.peek_kind_at(1) == &TokenKind::LParen
            {
                if mods.is_public || mods.is_protected {
                    self.error("enum のコンストラクタに public や protected は付けられません", self.current_span());
                }
                self.check_constructor_modifiers(&mods);
                if let Some(ctor) = self.parse_constructor() {
                    user_ctors.push(ctor);
                } else {
                    self.synchronize_top_level();
                }
            } else if self.is_type_start() {
                let mstart = self.current_span();
                if let Some(ty) = self.parse_type_ref() {
                    if let Some((mname, mspan)) = self.expect_ident("メンバー名") {
                        if self.peek_kind() == &TokenKind::LParen {
                            if let Some(mut m) = self.parse_method_rest(
                                ty,
                                mname,
                                mstart.merge(mspan),
                                is_static,
                                is_override,
                                is_abstract,
                            ) {
                                self.check_abstract_method(&mods, &m);
                                m.access = mods.access();
                                m.is_final = is_final;
                                methods.push(m);
                            } else {
                                self.synchronize_top_level();
                            }
                        } else {
                            let span = mstart.merge(mspan);
                            let first = fields.len();
                            self.parse_field_rest(ty, mname, span, is_static, is_final, &mut fields);
                            if mods.is_private {
                                private_fields.extend(fields[first..].iter().map(|f| f.name.clone()));
                            }
                        }
                    } else {
                        self.synchronize_top_level();
                    }
                } else {
                    self.synchronize_top_level();
                }
            } else {
                self.advance();
            }
            if self.pos == start_pos && !self.is_eof() {
                self.advance();
            }
        }
        self.expect(&TokenKind::RBrace, "'}'");

        // Build constructor with hidden `(__name, __ordinal)` prefix params
        let ctor_params = vec![
            Param {
                name: "__name".to_string(),
                ty: TypeRef::scalar(TypeAnn::String),
                is_varargs: false,
                is_final: false,
                has_wildcard: false,
                type_name: String::new(),
                span: start,
            },
            Param {
                name: "__ordinal".to_string(),
                ty: TypeRef::scalar(TypeAnn::Int),
                is_varargs: false,
                is_final: false,
                has_wildcard: false,
                type_name: String::new(),
                span: start,
            },
        ];
        let ctor_body = vec![
            Stmt {
                kind: StmtKind::ExprStmt(Expr {
                    kind: ExprKind::FieldAssign {
                        target: Box::new(Expr { kind: ExprKind::This, span: start }),
                        name: "__name".to_string(),
                        op: AssignOp::Assign,
                        value: Box::new(Expr { kind: ExprKind::Ident("__name".to_string()), span: start }),
                    },
                    span: start,
                }),
                span: start,
            },
            Stmt {
                kind: StmtKind::ExprStmt(Expr {
                    kind: ExprKind::FieldAssign {
                        target: Box::new(Expr { kind: ExprKind::This, span: start }),
                        name: "__ordinal".to_string(),
                        op: AssignOp::Assign,
                        value: Box::new(Expr { kind: ExprKind::Ident("__ordinal".to_string()), span: start }),
                    },
                    span: start,
                }),
                span: start,
            },
        ];
        if user_ctors.is_empty() {
            user_ctors.push(ConstructorDecl {
                is_private: false,
                params: Vec::new(),
                throws: Vec::new(),
                body: Vec::new(),
                span: start.merge(name_span),
            });
        }
        for ctor in &mut user_ctors {
            let this_args = ctor.body.iter_mut().find_map(|s| match &mut s.kind {
                StmtKind::ExprStmt(Expr { kind: ExprKind::ThisCtorCall { args }, .. }) => Some(args),
                _ => None,
            });
            match this_args {
                // `this(...)` で呼び出す先が、名前と番号を代入する
                Some(args) => {
                    let hidden = ctor_params.iter().map(|p| Expr { kind: ExprKind::Ident(p.name.clone()), span: start });
                    args.splice(0..0, hidden);
                }
                None => {
                    ctor.body.splice(0..0, ctor_body.iter().cloned());
                }
            }
            ctor.params.splice(0..0, ctor_params.iter().cloned());
        }

        // Synthesize subclasses for enum constants that define class bodies
        for (cname, _cargs, body, inits, cspan) in &consts {
            if let Some((cfields, cmethods)) = body {
                let sub_name = format!("{}${}", enum_name, cname);
                let forward = |ctor: &ConstructorDecl| {
                    let name = |p: &Param| Expr { kind: ExprKind::Ident(p.name.clone()), span: *cspan };
                    let call = ExprKind::SuperCtorCall { args: ctor.params.iter().map(name).collect() };
                    ConstructorDecl {
                        is_private: false,
                        params: ctor.params.clone(),
                        throws: Vec::new(),
                        body: vec![Stmt { kind: StmtKind::ExprStmt(Expr { kind: call, span: *cspan }), span: *cspan }],
                        span: *cspan,
                    }
                };
                self.anon_classes.push(ClassDecl {
                    name: sub_name,
                    type_params: Vec::new(),
                    super_class: Some(enum_name.clone()),
                    interfaces: Vec::new(),
                    super_args: Vec::new(),
                    is_record: false,
                    is_enum: false,
                    is_interface: false,
                    is_abstract: false,
                    is_final: true,
                    is_static_nested: true,
                    is_sealed: false,
                    is_non_sealed: false,
                    permits: Vec::new(),
                    fields: cfields.clone(),
                    constructors: user_ctors.iter().map(forward).collect(),
                    methods: cmethods.clone(),
                    static_inits: Vec::new(),
                    instance_inits: inits.clone(),
                    private_fields: Vec::new(),
            enclosing_class: None,
            outer_type_params: Vec::new(),
                    span: *cspan,
                });
            }
        }

        // Built-in enum methods: name(), ordinal(), toString() (if not overridden), static values()
        let has_to_string = methods.iter().any(|m| m.name == "toString");
        methods.push(MethodDecl {
            name: "name".to_string(),
            type_params: Vec::new(),
            params: vec![],
            return_type: TypeRef::scalar(TypeAnn::String),
            throws: Vec::new(),
            body: vec![Stmt {
                kind: StmtKind::Return(Some(Expr {
                    kind: ExprKind::FieldAccess {
                        target: Box::new(Expr { kind: ExprKind::This, span: start }),
                        name: "__name".to_string(),
                    },
                    span: start,
                })),
                span: start,
            }],
            access: Access::Public,
            is_static: false,
            is_override: false,
            is_final: false,
            is_abstract: false,
            enclosing_class: None,
            span: start,
        });
        methods.push(MethodDecl {
            name: "ordinal".to_string(),
            type_params: Vec::new(),
            params: vec![],
            return_type: TypeRef::scalar(TypeAnn::Int),
            throws: Vec::new(),
            body: vec![Stmt {
                kind: StmtKind::Return(Some(Expr {
                    kind: ExprKind::FieldAccess {
                        target: Box::new(Expr { kind: ExprKind::This, span: start }),
                        name: "__ordinal".to_string(),
                    },
                    span: start,
                })),
                span: start,
            }],
            access: Access::Public,
            is_static: false,
            is_override: false,
            is_final: false,
            is_abstract: false,
            enclosing_class: None,
            span: start,
        });
        methods.push(MethodDecl {
            name: "compareTo".to_string(),
            type_params: Vec::new(),
            params: vec![Param {
                name: "__other".to_string(),
                ty: TypeRef::scalar(TypeAnn::Named(enum_name.clone())),
                is_varargs: false,
                is_final: false,
                has_wildcard: false,
                type_name: String::new(),
                span: start,
            }],
            return_type: TypeRef::scalar(TypeAnn::Int),
            throws: Vec::new(),
            body: vec![Stmt {
                kind: StmtKind::Return(Some(Expr {
                    kind: ExprKind::Binary {
                        op: BinaryOp::Sub,
                        left: Box::new(Expr {
                            kind: ExprKind::FieldAccess {
                                target: Box::new(Expr { kind: ExprKind::This, span: start }),
                                name: "__ordinal".to_string(),
                            },
                            span: start,
                        }),
                        right: Box::new(Expr {
                            kind: ExprKind::FieldAccess {
                                target: Box::new(Expr { kind: ExprKind::Ident("__other".to_string()), span: start }),
                                name: "__ordinal".to_string(),
                            },
                            span: start,
                        }),
                    },
                    span: start,
                })),
                span: start,
            }],
            access: Access::Public,
            is_static: false,
            is_override: false,
            is_final: false,
            is_abstract: false,
            enclosing_class: None,
            span: start,
        });
        if !has_to_string {
            methods.push(MethodDecl {
                name: "toString".to_string(),
                type_params: Vec::new(),
                params: vec![],
                return_type: TypeRef::scalar(TypeAnn::String),
                throws: Vec::new(),
                body: vec![Stmt {
                    kind: StmtKind::Return(Some(Expr {
                        kind: ExprKind::FieldAccess {
                            target: Box::new(Expr { kind: ExprKind::This, span: start }),
                            name: "__name".to_string(),
                        },
                        span: start,
                    })),
                    span: start,
                }],
                access: Access::Public,
                is_static: false,
                is_override: false,
                is_final: false,
                is_abstract: false,
                enclosing_class: None,
                span: start,
            });
        }
        // `public static EnumName[] values()`
        let const_refs: Vec<Expr> = consts
            .iter()
            .map(|(cname, .., cspan)| Expr {
                kind: ExprKind::FieldAccess {
                    target: Box::new(Expr {
                        kind: ExprKind::Ident(enum_name.clone()),
                        span: *cspan,
                    }),
                    name: cname.clone(),
                },
                span: *cspan,
            })
            .collect();
        methods.push(MethodDecl {
            name: "values".to_string(),
            type_params: Vec::new(),
            params: vec![],
            return_type: TypeRef {
                base: TypeAnn::Named(enum_name.clone()),
                dims: 1,
                type_args: Vec::new(),
            },
            throws: Vec::new(),
            body: vec![Stmt {
                kind: StmtKind::Return(Some(Expr {
                    kind: ExprKind::ArrayLiteral {
                        elem_ty: Some(TypeRef {
                            base: TypeAnn::Named(enum_name.clone()),
                            dims: 1,
                            type_args: Vec::new(),
                        }),
                        elements: const_refs,
                    },
                    span: start,
                })),
                span: start,
            }],
            access: Access::Public,
            is_static: true,
            is_override: false,
            is_final: false,
            is_abstract: false,
            enclosing_class: None,
            span: start,
        });
        // `public static EnumName valueOf(String __n)`
        methods.push(MethodDecl {
            name: "valueOf".to_string(),
            type_params: Vec::new(),
            params: vec![Param {
                name: "__n".to_string(),
                ty: TypeRef::scalar(TypeAnn::String),
                is_varargs: false,
                is_final: false,
                has_wildcard: false,
                type_name: String::new(),
                span: start,
            }],
            return_type: TypeRef::scalar(TypeAnn::Named(enum_name.clone())),
            throws: Vec::new(),
            body: vec![
                Stmt {
                    kind: StmtKind::ForEach {
                        is_final: false,
                        ty: TypeRef::scalar(TypeAnn::Var),
                        name: "__v".to_string(),
                        iterable: Expr {
                            kind: ExprKind::MethodCall {
                                target: Some(Box::new(Expr {
                                    kind: ExprKind::Ident(enum_name.clone()),
                                    span: start,
                                })),
                                name: "values".to_string(),
                                args: vec![],
                            },
                            span: start,
                        },
                        body: Box::new(Stmt {
                            kind: StmtKind::If {
                                cond: Expr {
                                    kind: ExprKind::MethodCall {
                                        target: Some(Box::new(Expr {
                                            kind: ExprKind::Ident("__n".to_string()),
                                            span: start,
                                        })),
                                        name: "equals".to_string(),
                                        args: vec![Expr {
                                            kind: ExprKind::MethodCall {
                                                target: Some(Box::new(Expr {
                                                    kind: ExprKind::Ident("__v".to_string()),
                                                    span: start,
                                                })),
                                                name: "name".to_string(),
                                                args: vec![],
                                            },
                                            span: start,
                                        }],
                                    },
                                    span: start,
                                },
                                then_branch: Box::new(Stmt {
                                    kind: StmtKind::Return(Some(Expr {
                                        kind: ExprKind::Ident("__v".to_string()),
                                        span: start,
                                    })),
                                    span: start,
                                }),
                                else_branch: None,
                            },
                            span: start,
                        }),
                    },
                    span: start,
                },
                Stmt {
                    kind: StmtKind::Throw(Expr {
                        kind: ExprKind::NewObject {
                            class_name: "IllegalArgumentException".to_string(),
                            type_args: Vec::new(),
                            args: vec![Expr {
                                kind: ExprKind::Binary {
                                    op: BinaryOp::Add,
                                    left: Box::new(Expr {
                                        kind: ExprKind::StringLit(format!("No enum constant {}.", enum_name)),
                                        span: start,
                                    }),
                                    right: Box::new(Expr {
                                        kind: ExprKind::Ident("__n".to_string()),
                                        span: start,
                                    }),
                                },
                                span: start,
                            }],
                        },
                        span: start,
                    }),
                    span: start,
                },
            ],
            access: Access::Public,
            is_static: true,
            is_override: false,
            is_final: false,
            is_abstract: false,
            enclosing_class: None,
            span: start,
        });

        let has_abstract = methods.iter().any(|m| m.is_abstract);
        Some(ClassDecl {
            name: enum_name,
            type_params: Vec::new(),
            super_class: None,
            interfaces,
            super_args,
            is_record: false,
            is_enum: true,
            is_interface: false,
            is_abstract: has_abstract,
            is_final: !has_const_bodies,
            is_static_nested: true,
            is_sealed: false,
            is_non_sealed: false,
            permits: Vec::new(),
            fields,
            constructors: user_ctors,
            methods,
            private_fields,
            static_inits,
            instance_inits,
            enclosing_class: None,
            outer_type_params: Vec::new(),
            span: start.merge(name_span),
        })
    }

    fn parse_class(
        &mut self,
        is_abstract: bool,
        is_final: bool,
        is_sealed: bool,
        is_non_sealed: bool,
        top_methods: &mut Vec<MethodDecl>,
        classes: &mut Vec<ClassDecl>,
    ) {
        self.in_class_scope(|p| p.parse_class_decl(is_abstract, is_final, is_sealed, is_non_sealed, top_methods, classes));
    }

    fn parse_class_decl(
        &mut self,
        is_abstract: bool,
        is_final: bool,
        is_sealed: bool,
        is_non_sealed: bool,
        top_methods: &mut Vec<MethodDecl>,
        classes: &mut Vec<ClassDecl>,
    ) {
        let start = self.current_span();
        self.advance(); // 'class'
        let (class_name, name_span) = match self.expect_ident("クラス名") {
            Some(v) => v,
            None => {
                self.synchronize_top_level();
                return;
            }
        };
        let type_params = if self.peek_kind() == &TokenKind::Lt {
            self.parse_type_param_list()
        } else {
            Vec::new()
        };
        let mut super_args = Vec::new();
        let mut super_type_args: Vec<TypeRef> = Vec::new();
        let mut builtin_collection_super: Option<String> = None;
        let super_class = if self.peek_kind() == &TokenKind::KwExtends {
            self.advance();
            let sup = self.parse_supertype_name("親クラス名");
            let is_builtin_coll = matches!(
                sup.as_deref(),
                Some(
                    "ArrayList"
                        | "LinkedList"
                        | "HashSet"
                        | "LinkedHashSet"
                        | "TreeSet"
                        | "HashMap"
                        | "LinkedHashMap"
                        | "TreeMap"
                )
            );
            if is_builtin_coll && self.peek_kind() == &TokenKind::Lt {
                self.advance(); // '<'
                while !self.is_eof() && self.peek_kind() != &TokenKind::Gt {
                    if let Some(tr) = self.parse_type_ref() {
                        super_type_args.push(tr);
                    } else {
                        break;
                    }
                    if self.peek_kind() == &TokenKind::Comma {
                        self.advance();
                    } else {
                        break;
                    }
                }
                if self.peek_kind() == &TokenKind::Gt {
                    self.advance();
                }
            } else if let Some(name) = &sup {
                self.parse_super_args(name, &mut super_args);
            }
            if is_builtin_coll {
                builtin_collection_super = sup;
                None
            } else {
                sup
            }
        } else {
            None
        };
        let mut interfaces = Vec::new();
        if self.peek_kind() == &TokenKind::KwImplements {
            self.advance();
            loop {
                if let Some(iname) = self.parse_supertype_name("インターフェース名") {
                    self.parse_super_args(&iname, &mut super_args);
                    interfaces.push(iname);
                } else {
                    break;
                }
                if self.peek_kind() == &TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        let permits = self.parse_permits_clause();
        if !self.expect(&TokenKind::LBrace, "'{'") {
            self.synchronize_top_level();
            return;
        }

        let mut fields = Vec::new();
        let mut constructors = Vec::new();
        let mut class_methods = Vec::new();
        let mut class_static_inits = Vec::new();
        let mut instance_inits = Vec::new();
        let mut private_fields = Vec::new();
        let mut has_main = false;
        let mut launchers = Vec::new();
        let first_local = self.anon_classes.len();
        let first_nested = classes.len();

        while self.has_more_members() {
            let start_pos = self.pos;
            let mods = self.consume_modifiers_and_annotations();
            let is_static = mods.is_static;
            let m_final = mods.is_final;
            let m_abstract = mods.is_abstract;
            let is_override = mods.is_override;
            let is_final = m_final;

            // Static initializer block `static { ... }` or instance initializer block `{ ... }`
            if self.peek_kind() == &TokenKind::LBrace {
                let block = self.parse_initializer(fields.len());
                if is_static {
                    class_static_inits.extend(block);
                } else {
                    instance_inits.extend(block);
                }
            }
            // Nested class / interface / record / enum
            else if self.peek_kind() == &TokenKind::KwClass {
                let before_len = classes.len();
                let inner_name = match self.peek_kind_at(1) {
                    TokenKind::Ident(name) => name.clone(),
                    _ => String::new(),
                };
                self.parse_class(m_abstract, m_final, mods.is_sealed, mods.is_non_sealed, top_methods, classes);
                for nc in &mut classes[before_len..] {
                    if nc.enclosing_class.is_none() {
                        nc.enclosing_class = Some(class_name.clone());
                    }
                }
                // 内部クラスの中の内部クラスも `classes` に入っているので、名前で選ぶ
                let inner = classes[before_len..].iter_mut().find(|c| c.name == inner_name);
                if let Some(inner_cls) = inner {
                    if is_static {
                        inner_cls.is_static_nested = true;
                        continue;
                    }
                    let span = inner_cls.span;
                    inner_cls.fields.push(FieldDecl {
                        is_static: false,
                        is_final: true,
                        ty: TypeRef::scalar(TypeAnn::Named(class_name.clone())),
                        name: "__outer".to_string(),
                        init: None,
                        span,
                    });
                    let outer_param = Param {
                        name: "__outer".to_string(),
                        ty: TypeRef::scalar(TypeAnn::Named(class_name.clone())),
                        is_varargs: false,
                        is_final: false,
                        has_wildcard: false,
                        type_name: String::new(),
                        span,
                    };
                    let set_outer = Stmt {
                        kind: StmtKind::ExprStmt(Expr {
                            kind: ExprKind::FieldAssign {
                                target: Box::new(Expr { kind: ExprKind::This, span }),
                                name: "__outer".to_string(),
                                op: AssignOp::Assign,
                                value: Box::new(Expr { kind: ExprKind::Ident("__outer".to_string()), span }),
                            },
                            span,
                        }),
                        span,
                    };
                    if inner_cls.constructors.is_empty() {
                        inner_cls.constructors.push(ConstructorDecl {
                            is_private: false,
                            params: Vec::new(),
                            throws: Vec::new(),
                            body: Vec::new(),
                            span,
                        });
                        inner_cls.constructors.push(ConstructorDecl {
                            is_private: false,
                            params: vec![outer_param],
                            throws: Vec::new(),
                            body: vec![set_outer],
                            span,
                        });
                    } else {
                        let extra: Vec<ConstructorDecl> = inner_cls
                            .constructors
                            .iter()
                            .map(|c| {
                                let mut params = vec![outer_param.clone()];
                                params.extend(c.params.clone());
                                let mut body = vec![set_outer.clone()];
                                body.extend(c.body.clone());
                                ConstructorDecl {
                                    is_private: c.is_private,
                                    params,
                                    throws: c.throws.clone(),
                                    body,
                                    span: c.span,
                                }
                            })
                            .collect();
                        inner_cls.constructors.extend(extra);
                    }
                }
            } else if self.peek_kind() == &TokenKind::KwInterface {
                if let Some(mut cls) = self.parse_interface(mods.is_sealed, mods.is_non_sealed, top_methods, classes) {
                    cls.enclosing_class = Some(class_name.clone());
                    classes.push(cls);
                } else {
                    self.synchronize_top_level();
                }
            } else if self.peek_kind() == &TokenKind::KwRecord {
                if let Some(mut cls) = self.parse_record() {
                    cls.enclosing_class = Some(class_name.clone());
                    classes.push(cls);
                } else {
                    self.synchronize_top_level();
                }
            } else if self.peek_kind() == &TokenKind::KwEnum {
                if let Some(mut cls) = self.parse_enum() {
                    cls.enclosing_class = Some(class_name.clone());
                    classes.push(cls);
                } else {
                    self.synchronize_top_level();
                }
            }
            // Constructor: `ClassName(...) { ... }`
            else if matches!(self.peek_kind(), TokenKind::Ident(n) if n == &class_name)
                && self.peek_kind_at(1) == &TokenKind::LParen
            {
                self.check_constructor_modifiers(&mods);
                if let Some(mut ctor) = self.parse_constructor() {
                    ctor.is_private = mods.is_private;
                    constructors.push(ctor);
                } else {
                    self.synchronize_top_level();
                }
            } else if self.peek_kind() == &TokenKind::Lt || self.is_type_start() {
                let member_start = self.current_span();
                let m_tp = if self.peek_kind() == &TokenKind::Lt {
                    self.parse_type_param_list()
                } else {
                    Vec::new()
                };
                if let Some(ty) = self.parse_type_ref() {
                    if self.peek_kind() == &TokenKind::LParen && ty.dims == 0 && ty.type_args.is_empty() {
                        let is_generic_ctor = !m_tp.is_empty() && ty.base == TypeAnn::Named(class_name.clone());
                        let message = if is_generic_ctor {
                            "型パラメータを持つコンストラクタ（<T> で始まるもの）には対応していません"
                        } else {
                            "メソッドの戻り値の型（void / int など）が必要です"
                        };
                        self.error(message, member_start);
                        self.synchronize_top_level();
                    } else if let Some((member_name, member_name_span)) = self.expect_ident("メンバー名") {
                        if self.peek_kind() == &TokenKind::LParen {
                            // Method declaration
                            if let Some(mut m) = self.parse_method_rest(
                                ty,
                                member_name,
                                member_start.merge(member_name_span),
                                is_static,
                                is_override,
                                m_abstract,
                            ) {
                                self.check_abstract_method(&mods, &m);
                                m.type_params = m_tp;
                                m.access = mods.access();
                                m.is_final = is_final && !mods.is_private;
                                m.enclosing_class = Some(class_name.clone());
                                if m.name == "main" && (m.is_static || is_abstract) {
                                    has_main = true;
                                    if m.is_static && self.called_mains.contains(&class_name) {
                                        class_methods.push(m.clone());
                                    }
                                    top_methods.push(m);
                                } else {
                                    if m.name == "main" {
                                        launchers.push(instance_main_launcher(&class_name, &m));
                                    }
                                    if m.is_static {
                                        top_methods.push(m.clone());
                                    }
                                    class_methods.push(m);
                                }
                            } else {
                                self.synchronize_top_level();
                            }
                        } else {
                            // Field declaration
                            let first = fields.len();
                            let span = member_start.merge(member_name_span);
                            self.parse_field_rest(ty, member_name, span, is_static, is_final, &mut fields);
                            if mods.is_private {
                                private_fields.extend(fields[first..].iter().map(|f| f.name.clone()));
                            }
                        }
                    } else {
                        self.synchronize_top_level();
                    }
                } else {
                    self.synchronize_top_level();
                }
            } else {
                let span = self.current_span();
                self.error(
                    "クラス内にはフィールド、コンストラクタ、またはメソッド定義を記述してください",
                    span,
                );
                self.synchronize_top_level();
            }
            if self.pos == start_pos && !self.is_eof() {
                self.advance();
            }
        }

        self.expect(&TokenKind::RBrace, "'}'");

        // `new Main().main()` を呼ぶ入り口。static な main があれば、そちらが優先される
        if !has_main {
            top_methods.extend(launchers);
        }

        if let Some(ref coll_super) = builtin_collection_super {
            self.inject_builtin_collection_super(
                coll_super,
                &super_type_args,
                &mut fields,
                &mut class_methods,
                start,
            );
        }

        // Register user-defined class unless it's purely a static Main wrapper with no fields/ctors/instance methods
        // main だけのクラスでも、`new Main()` と書いていればクラスとして扱う
        let creates_itself = self.tokens.windows(2).any(|w| {
            w[0].kind == TokenKind::KwNew && matches!(&w[1].kind, TokenKind::Ident(name) if *name == class_name)
        });
        // 内部クラスは、外側のクラスのオブジェクトを指すフィールドを持つ
        let has_inner = classes[first_nested..].iter().any(|c| {
            c.enclosing_class.as_ref() == Some(&class_name) && c.fields.iter().any(|f| f.name == "__outer")
        });
        if !has_main
            || creates_itself
            || has_inner
            || !fields.is_empty()
            || !constructors.is_empty()
            || !class_methods.is_empty()
            || super_class.is_some()
            || builtin_collection_super.is_some()
            || !interfaces.is_empty()
        {
        for local in &mut self.anon_classes[first_local..] {
            if local.enclosing_class.is_none() && !local.name.starts_with("__Anon_") {
                local.enclosing_class = Some(class_name.clone());
            }
        }
            classes.push(ClassDecl {
                name: class_name,
                type_params,
                super_class,
                interfaces,
                super_args,
                is_record: false,
                is_enum: false,
                is_interface: false,
                is_abstract,
                is_final,
                is_static_nested: false,
                is_sealed,
                is_non_sealed,
                permits,
                fields,
                constructors,
                methods: class_methods,
                static_inits: class_static_inits,
                instance_inits,
                private_fields,
                enclosing_class: None,
            outer_type_params: Vec::new(),
                span: start.merge(name_span),
            });
        } else {
            self.static_inits.extend(class_static_inits);
        }
    }

    fn parse_permits_clause(&mut self) -> Vec<String> {
        let mut permits = Vec::new();
        if self.peek_kind() == &TokenKind::KwPermits {
            self.advance();
            loop {
                if let TokenKind::Ident(name) = self.peek_kind().clone() {
                    self.advance();
                    permits.push(name);
                    while self.peek_kind() == &TokenKind::Dot {
                        self.advance();
                        permits.pop();
                        permits.push(self.expect_ident("クラス名").map(|(name, _)| name).unwrap_or_default());
                    }
                } else {
                    break;
                }
                if self.peek_kind() == &TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        permits
    }

    /// コンストラクタに付けられるのは、アクセス修飾子だけ
    fn check_constructor_modifiers(&mut self, mods: &Modifiers) {
        let wrong = [
            (mods.is_static, "static"),
            (mods.is_final, "final"),
            (mods.is_abstract, "abstract"),
            (mods.is_default, "default"),
            (mods.is_override, "@Override"),
        ];
        if let Some((_, name)) = wrong.into_iter().find(|w| w.0) {
            self.error(format!("コンストラクタに {name} は付けられません"), self.current_span());
        }
    }

    fn parse_constructor(&mut self) -> Option<ConstructorDecl> {
        let start = self.current_span();
        self.advance(); // class name
        if !self.expect(&TokenKind::LParen, "'('") {
            return None;
        }
        let params = self.parse_param_list()?;
        if !self.expect(&TokenKind::RParen, "')'") {
            return None;
        }
        let throws = self.parse_throws_clause();
        let body = self.parse_block_stmts()?;
        Some(ConstructorDecl {
            is_private: false,
            params,
            throws,
            body,
            span: start,
        })
    }

    fn consume_modifiers_and_annotations(&mut self) -> Modifiers {
        // 新しいメンバーの始まり。前のメソッドの型パラメータは、もう使えない
        if self.class_scope_len == usize::MAX {
            self.class_scope_len = self.type_scope.len();
        }
        self.type_scope.truncate(self.class_scope_len);
        let mods = self.parse_modifiers();
        self.visible_from = if mods.is_static { self.class_scope_len } else { self.class_visible_from };
        mods
    }

    fn parse_modifiers(&mut self) -> Modifiers {
        let mut mods = Modifiers {
            is_public: false,
            is_private: false,
            is_protected: false,
            is_static: false,
            is_final: false,
            is_abstract: false,
            is_override: false,
            is_sealed: false,
            is_non_sealed: false,
            is_default: false,
        };
        let start = self.current_span();
        let mut seen: Vec<TokenKind> = Vec::new();
        let mut functional = None;
        loop {
            let kind = self.peek_kind().clone();
            if is_modifier(&kind) {
                if seen.contains(&kind) {
                    self.error("同じ修飾子が2回書かれています", self.current_span());
                }
                seen.push(kind);
            }
            match self.peek_kind() {
                TokenKind::At => {
                    self.advance();
                    if let TokenKind::Ident(ann) = self.peek_kind().clone() {
                        if ann == "Override" {
                            mods.is_override = true;
                        }
                        if ann == "FunctionalInterface" {
                            functional = Some(self.current_span());
                        }
                        self.advance();
                    }
                }
                TokenKind::Ident(s) if s == "non" => {
                    let is_non_sealed = self.tokens.get(self.pos + 1).is_some_and(|t| t.kind == TokenKind::Minus)
                        && self.tokens.get(self.pos + 2).is_some_and(|t| t.kind == TokenKind::KwSealed);
                    if is_non_sealed {
                        self.advance();
                        self.advance();
                        self.advance();
                        mods.is_non_sealed = true;
                    } else {
                        break;
                    }
                }
                TokenKind::KwPublic => {
                    mods.is_public = true;
                    self.advance();
                }
                TokenKind::KwPrivate => {
                    mods.is_private = true;
                    self.advance();
                }
                TokenKind::KwProtected => {
                    mods.is_protected = true;
                    self.advance();
                }
                TokenKind::KwDefault => {
                    mods.is_default = true;
                    self.advance();
                }
                TokenKind::KwSealed => {
                    mods.is_sealed = true;
                    self.advance();
                }
                TokenKind::KwStatic => {
                    mods.is_static = true;
                    self.advance();
                }
                TokenKind::KwFinal => {
                    mods.is_final = true;
                    self.advance();
                }
                TokenKind::KwAbstract => {
                    mods.is_abstract = true;
                    self.advance();
                }
                _ => break,
            }
        }
        if let Some(span) = functional {
            match (self.peek_kind(), self.peek_kind_at(1)) {
                (TokenKind::KwInterface, TokenKind::Ident(name)) => {
                    let name = name.clone();
                    self.functional_types.push(name);
                }
                _ => self.error("@FunctionalInterface は、インターフェースにだけ付けられます", span),
            }
        }
        if [mods.is_public, mods.is_protected, mods.is_private].iter().filter(|&&m| m).count() > 1 {
            self.error("public・protected・private は、どれか1つしか付けられません", start);
        }
        if mods.is_abstract && mods.is_final {
            self.error("abstract と final を同時に付けることはできません", start);
        }
        mods
    }

    /// `abstract` を付けたメソッドに、本体や、一緒に使えない修飾子がないか
    fn check_abstract_method(&mut self, mods: &Modifiers, m: &MethodDecl) {
        if !mods.is_abstract {
            return;
        }
        if !m.is_abstract {
            self.error(format!("抽象メソッド '{}' に本体は書けません", m.name), m.span);
        } else if mods.is_private || mods.is_static || mods.is_default {
            self.error(
                format!("抽象メソッド '{}' に private・static・default は付けられません", m.name),
                m.span,
            );
        }
    }


    #[allow(dead_code)]
    fn parse_method(
        &mut self,
        is_static: bool,
        is_override: bool,
        is_abstract: bool,
    ) -> Option<MethodDecl> {
        let start_span = self.current_span();
        let return_type = self.parse_type_ref()?;
        let (name, name_span) = self.expect_ident("メソッド名")?;
        self.parse_method_rest(
            return_type,
            name,
            start_span.merge(name_span),
            is_static,
            is_override,
            is_abstract,
        )
    }

    fn parse_method_rest(
        &mut self,
        return_type: TypeRef,
        name: String,
        span: Span,
        is_static: bool,
        is_override: bool,
        allow_abstract: bool,
    ) -> Option<MethodDecl> {
        if self.type_is_read_only {
            self.read_only_vars.push(span);
        }
        if !self.expect(&TokenKind::LParen, "'('") {
            return None;
        }
        let params = self.parse_param_list()?;
        if !self.expect(&TokenKind::RParen, "')'") {
            return None;
        }
        let throws = self.parse_throws_clause();
        if allow_abstract && self.peek_kind() == &TokenKind::Semicolon {
            self.advance();
            return Some(MethodDecl {
                name,
                type_params: Vec::new(),
                params,
                return_type,
                throws,
                body: Vec::new(),
                access: Access::Public,
                is_static,
                is_override,
                is_final: false,
                is_abstract: true,
                enclosing_class: None,
                span,
            });
        }
        let body = self.parse_block_stmts()?;
        Some(MethodDecl {
            name,
            type_params: Vec::new(),
            params,
            return_type,
            throws,
            body,
            access: Access::Public,
            is_static,
            is_override,
            is_final: false,
            is_abstract: false,
            enclosing_class: None,
            span,
        })
    }

    /// フィールド宣言の、最初の変数名より後ろ（`int a = 1, b[], c;`）
    fn parse_field_rest(
        &mut self,
        ty: TypeRef,
        name: String,
        span: Span,
        is_static: bool,
        is_final: bool,
        out: &mut Vec<FieldDecl>,
    ) {
        let has_wildcard = self.type_has_wildcard;
        let type_name = std::mem::take(&mut self.last_type_name);
        if self.type_is_read_only {
            self.read_only_vars.push(span);
        }
        let mut next = Some((name, span));
        while let Some((name, name_span)) = next.take() {
            let mut var_ty = ty.clone();
            while self.peek_kind() == &TokenKind::LBracket {
                self.advance();
                self.expect(&TokenKind::RBracket, "']'");
                var_ty.dims += 1;
            }
            let init = if self.peek_kind() == &TokenKind::Eq {
                self.advance();
                self.declared_args = ty.type_args.clone();
                let mut init = self.parse_expr_or_array_lit();
                self.declared_args.clear();
                if let Some(init) = &mut init {
                    self.check_type_args(&var_ty, has_wildcard, init);
                }
                init
            } else {
                None
            };
            let span = span.merge(name_span);
            self.note_declared_type(&type_name, &var_ty, span);
            out.push(FieldDecl {
                is_static,
                is_final,
                ty: var_ty,
                name,
                init,
                span,
            });
            if self.peek_kind() == &TokenKind::Comma {
                self.advance();
                next = self.expect_ident("フィールド名");
            }
        }
        self.expect(&TokenKind::Semicolon, "';'");
    }

    /// 次に読む型の、書かれているとおりの名前（パッケージ名は除く）
    fn peek_type_name(&self) -> String {
        let mut n = 0;
        while matches!(self.peek_kind_at(n), TokenKind::Ident(_)) && self.peek_kind_at(n + 1) == &TokenKind::Dot {
            n += 2;
        }
        match self.peek_kind_at(n) {
            TokenKind::Ident(name) => name.clone(),
            _ => String::new(),
        }
    }

    fn parse_param_list(&mut self) -> Option<Vec<Param>> {
        let mut params = Vec::new();
        if self.peek_kind() != &TokenKind::RParen {
            loop {
                let p_start = self.current_span();
                let is_final = self.peek_kind() == &TokenKind::KwFinal;
                if is_final {
                    self.advance();
                }
                self.saw_wildcard = false;
                let type_name = self.peek_type_name();
                let mut ty = self.parse_type_ref()?;
                let has_wildcard = self.saw_wildcard;
                let is_read_only = self.type_is_read_only;
                let mut is_varargs = false;
                if self.peek_kind() == &TokenKind::Dot
                    && self.peek_kind_at(1) == &TokenKind::Dot
                    && self.peek_kind_at(2) == &TokenKind::Dot
                {
                    self.advance();
                    self.advance();
                    self.advance();
                    ty.dims += 1;
                    is_varargs = true;
                }
                let (p_name, p_name_span) = self.expect_ident("仮引数名")?;
                // Also support C-style `String args[]`
                while self.peek_kind() == &TokenKind::LBracket {
                    self.advance();
                    self.expect(&TokenKind::RBracket, "']'");
                    ty.dims += 1;
                }
                if is_read_only {
                    self.read_only_vars.push(p_start.merge(p_name_span));
                }
                params.push(Param {
                    name: p_name,
                    ty,
                    is_varargs,
                    is_final,
                    has_wildcard,
                    type_name,
                    span: p_start.merge(p_name_span),
                });
                if self.peek_kind() == &TokenKind::Comma {
                    if is_varargs {
                        self.error("可変長引数（...）は、最後の引数にだけ使えます", p_start.merge(p_name_span));
                    }
                    self.advance();
                } else {
                    break;
                }
            }
        }
        Some(params)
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

    pub(crate) fn with_called_mains(mut self, names: &std::collections::HashSet<String>) -> Self {
        self.called_mains.clone_from(names);
        self
    }

    /// ほかのファイルのクラスは、標準ライブラリの同じ名前のクラスより優先する（import したものを除く）
    pub(crate) fn with_package_types(mut self, names: &std::collections::HashSet<String>) -> Self {
        let mut imported = std::collections::HashSet::new();
        for (i, _) in self.tokens.iter().enumerate().filter(|(_, t)| t.kind == TokenKind::KwImport) {
            let end = self.tokens[i..].iter().position(|t| t.kind == TokenKind::Semicolon).unwrap_or(1);
            if let TokenKind::Ident(name) = &self.tokens[i + end - 1].kind {
                imported.insert(name.clone());
            }
        }
        self.package_types = names.difference(&imported).cloned().collect();
        self.user_defined_types.extend(self.package_types.iter().cloned());
        self
    }

    pub fn with_file_index(mut self, index: usize) -> Self {
        self.file_index = index;
        self
    }

    fn is_map_entry(&self, expr: &Expr) -> bool {
        let is_user_type = |name: &str| self.user_defined_types.contains(name);
        match &expr.kind {
            ExprKind::Ident(name) => name == "Entry" && !is_user_type("Entry"),
            ExprKind::FieldAccess { target, name } => {
                name == "Entry" && matches!(&target.kind, ExprKind::Ident(q) if q == "Map" && !is_user_type("Map"))
            }
            _ => false,
        }
    }

    /// `Map.Entry.comparingByKey(...)` を `Comparator.comparing(e -> e.getKey(), ...)` に置き換える
    fn parse_entry_comparator(&mut self) -> Option<Option<ExprKind>> {
        let start = self.pos;
        let entry_type = if self.peek_kind() == &TokenKind::Lt {
            self.advance();
            let key = self.parse_type_arg()?;
            self.expect(&TokenKind::Comma, "','");
            let value = self.parse_type_arg()?;
            self.expect(&TokenKind::Gt, "'>'");
            Some(TypeRef { base: TypeAnn::Named("Map.Entry".to_string()), dims: 0, type_args: vec![key, value] })
        } else {
            None
        };
        let getter = match self.peek_kind() {
            TokenKind::Ident(name) if name == "comparingByKey" => "getKey",
            TokenKind::Ident(name) if name == "comparingByValue" => "getValue",
            _ => {
                self.pos = start;
                return Some(None);
            }
        };
        let span = self.current_span();
        self.advance();
        let expr = |kind| Expr { kind, span };
        let entry = Box::new(expr(ExprKind::Ident("__entry".to_string())));
        let body = expr(ExprKind::MethodCall { target: Some(entry), name: getter.to_string(), args: Vec::new() });
        let mut args = vec![expr(ExprKind::Lambda {
            is_class: false,
            params: vec!["__entry".to_string()],
            param_types: vec![entry_type],
            body: LambdaBody::Expr(Box::new(body)),
        })];
        args.extend(self.parse_arg_list()?);
        let target = Some(Box::new(expr(ExprKind::Ident("Comparator".to_string()))));
        Some(Some(ExprKind::MethodCall { target, name: "comparing".to_string(), args }))
    }

    /// メソッドの中の class・record・enum・interface の宣言か
    fn is_local_type_start(&self) -> bool {
        let mut i = 0;
        loop {
            match self.peek_kind_at(i) {
                TokenKind::KwFinal | TokenKind::KwAbstract | TokenKind::KwStatic => i += 1,
                // ほかのアノテーションは、先に取り除いてある
                TokenKind::At if matches!(self.peek_kind_at(i + 1), TokenKind::Ident(n) if n == "FunctionalInterface") => i += 2,
                _ => break,
            }
        }
        let is_name = matches!(self.peek_kind_at(i + 1), TokenKind::Ident(_));
        match self.peek_kind_at(i) {
            TokenKind::KwClass | TokenKind::KwEnum | TokenKind::KwInterface => is_name,
            TokenKind::KwRecord => is_name && matches!(self.peek_kind_at(i + 2), TokenKind::LParen | TokenKind::Lt),
            _ => false,
        }
    }

    fn parse_local_type(&mut self) -> Option<Stmt> {
        let start = self.current_span();
        let functional_count = self.functional_types.len();
        let mods = self.parse_modifiers();
        self.rename_local_type();
        let name = match self.peek_kind_at(1) {
            TokenKind::Ident(name) => name.clone(),
            _ => String::new(),
        };
        if let Some(functional) = self.functional_types.get_mut(functional_count) {
            functional.clone_from(&name);
        }
        let mut top_methods = Vec::new();
        let mut nested = Vec::new();
        let is_class = self.peek_kind() == &TokenKind::KwClass;
        match self.peek_kind() {
            TokenKind::KwClass => {
                self.parse_class(mods.is_abstract, mods.is_final, false, false, &mut top_methods, &mut nested);
            }
            TokenKind::KwRecord => nested.extend(self.parse_record()),
            TokenKind::KwEnum => nested.extend(self.parse_enum()),
            _ => {
                let interface = self.parse_interface(false, false, &mut top_methods, &mut nested);
                nested.extend(interface);
            }
        }
        self.anon_classes.extend(nested);
        let kind = if is_class {
            self.local_classes.push(name.clone());
            StmtKind::LocalClass(name)
        } else {
            StmtKind::Empty
        };
        Some(Stmt { kind, span: start })
    }

    /// 宣言から囲むブロックの終わりまで `名前#番号` に置き換え、外からは見えないようにする
    fn rename_local_type(&mut self) {
        let TokenKind::Ident(name) = self.peek_kind_at(1).clone() else { return };
        // 置き換え済みなら、同じ範囲に同じ名前の宣言がある（重複としてエラーになる）
        if name.contains('#') {
            return;
        }
        let renamed = format!("{name}#{}", self.pos * 1000 + self.file_index);
        let mut depth = 0usize;
        let mut after_dot = false;
        for token in &mut self.tokens[self.pos..] {
            let is_member = std::mem::replace(&mut after_dot, token.kind == TokenKind::Dot);
            match &token.kind {
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace if depth == 0 => break,
                TokenKind::RBrace => depth -= 1,
                TokenKind::Ident(n) if *n == name && !is_member => token.kind = TokenKind::Ident(renamed.clone()),
                _ => {}
            }
        }
        self.user_defined_types.insert(renamed);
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
            TokenKind::KwElse => {
                self.advance();
                self.error(
                    "'else' に対応する 'if' がありません（if の後に複数の文を書くときは { } で囲んでください）",
                    start,
                );
                None
            }
            TokenKind::LBrace => {
                let stmts = self.parse_block_stmts()?;
                Some(Stmt {
                    kind: StmtKind::Block(stmts),
                    span: start,
                })
            }
            _ if self.is_local_type_start() => self.parse_local_type(),
            TokenKind::Ident(s) if s == "synchronized" && self.peek_kind_at(1) == &TokenKind::LParen => {
                self.parse_synchronized()
            }
            TokenKind::Ident(_) if self.peek_kind_at(1) == &TokenKind::Colon => {
                let (label, _) = self.expect_ident("ラベル名")?;
                self.advance(); // ':'
                let is_type = self.is_local_type_start();
                let inner = self.parse_stmt()?;
                if is_type || matches!(inner.kind, StmtKind::VarDecl { .. } | StmtKind::Multi(_)) {
                    self.error("ラベルの後ろに、変数やクラスの宣言は書けません（{ } で囲んでください）", inner.span);
                }
                let end = inner.span;
                Some(Stmt {
                    kind: StmtKind::Labeled {
                        label,
                        stmt: Box::new(inner),
                    },
                    span: start.merge(end),
                })
            }
            TokenKind::KwIf => self.parse_if(),
            TokenKind::KwSwitch => self.parse_switch(),
            TokenKind::KwTry => self.parse_try_catch(),
            TokenKind::KwThrow => {
                self.advance();
                let expr = self.parse_expr()?;
                self.expect(&TokenKind::Semicolon, "';'");
                Some(Stmt {
                    kind: StmtKind::Throw(expr),
                    span: start,
                })
            }
            TokenKind::KwWhile => self.parse_while(),
            TokenKind::KwDo => self.parse_do_while(),
            TokenKind::KwFor => self.parse_for(),
            TokenKind::KwBreak => {
                self.advance();
                let label = if let TokenKind::Ident(lbl) = self.peek_kind().clone() {
                    self.advance();
                    Some(lbl)
                } else {
                    None
                };
                self.expect(&TokenKind::Semicolon, "';'");
                Some(Stmt {
                    kind: StmtKind::Break(label),
                    span: start,
                })
            }
            TokenKind::KwContinue => {
                self.advance();
                let label = if let TokenKind::Ident(lbl) = self.peek_kind().clone() {
                    self.advance();
                    Some(lbl)
                } else {
                    None
                };
                self.expect(&TokenKind::Semicolon, "';'");
                Some(Stmt {
                    kind: StmtKind::Continue(label),
                    span: start,
                })
            }
            TokenKind::KwReturn => {
                self.advance();
                if let Some(place) = self.jumps.no_return {
                    self.error(format!("{place}の中に return は書けません"), start);
                }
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
            TokenKind::Ident(s) if s == "assert" => {
                self.advance();
                let cond = self.parse_expr()?;
                let message = if self.peek_kind() == &TokenKind::Colon {
                    self.advance();
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                self.expect(&TokenKind::Semicolon, "';'");
                Some(Stmt { kind: StmtKind::Assert { cond, message }, span: start })
            }
            TokenKind::Ident(s)
                if s == "yield" && !matches!(self.peek_kind_at(1), TokenKind::Eq | TokenKind::LParen | TokenKind::Semicolon) =>
            {
                self.advance();
                if !self.jumps.in_switch_expr {
                    self.error("yield は switch 式の中でしか使えません", start);
                }
                let expr = self.parse_expr()?;
                self.expect(&TokenKind::Semicolon, "';'");
                Some(Stmt {
                    kind: StmtKind::Yield(expr),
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
                if self.expect(&TokenKind::Semicolon, "';'") {
                    self.check_statement_expr(&expr);
                }
                Some(match split_print_chain(expr) {
                    Ok(calls) => {
                        let body = calls.into_iter().map(|e| Stmt { span, kind: StmtKind::ExprStmt(e) }).collect();
                        Stmt { kind: StmtKind::Block(body), span }
                    }
                    Err(expr) => Stmt { kind: StmtKind::ExprStmt(expr), span },
                })
            }
        }
    }

    /// 計算するだけで結果を使わない式は、文にできない
    fn check_statement_expr(&mut self, expr: &Expr) {
        let hint = match &expr.kind {
            ExprKind::Binary { op: BinaryOp::Eq, .. } => "代入するには '==' ではなく '=' を使います",
            ExprKind::Binary { .. }
            | ExprKind::Unary { .. }
            | ExprKind::Ident(_)
            | ExprKind::FieldAccess { .. }
            | ExprKind::Index { .. }
            | ExprKind::Ternary { .. }
            | ExprKind::Cast { .. }
            | ExprKind::InstanceOf { .. }
            | ExprKind::IntLit(_)
            | ExprKind::LongLit(_)
            | ExprKind::FloatLit(_)
            | ExprKind::DoubleLit(_)
            | ExprKind::CharLit(_)
            | ExprKind::BoolLit(_)
            | ExprKind::StringLit(_)
            | ExprKind::NullLit
            | ExprKind::This
            | ExprKind::Lambda { .. }
            | ExprKind::MethodRef { .. } => "計算した値が使われていません",
            _ => return,
        };
        self.error(format!("この式だけでは文になりません（{hint}）"), expr.span);
    }

    /// `ArrayList<Integer> l = List.of(1, 2);` のように、変更できないコレクションを具体的なクラスで受けていないか
    fn check_collection_init(&mut self, declared: &str, init: &Expr) {
        let ExprKind::MethodCall { target: Some(t), name, .. } = &init.kind else { return };
        let ExprKind::Ident(owner) = &t.kind else { return };
        let is_factory = match owner.as_str() {
            "List" | "Set" | "Map" => matches!(name.as_str(), "of" | "copyOf"),
            "Arrays" => name == "asList",
            _ => false,
        };
        let is_concrete = matches!(
            declared,
            "ArrayList" | "LinkedList" | "HashSet" | "LinkedHashSet" | "TreeSet" | "HashMap" | "LinkedHashMap" | "TreeMap"
        );
        if is_factory && is_concrete {
            let msg = format!(
                "{owner}.{name}(...) の結果は {declared} 型ではありません（new {declared}<>({owner}.{name}(...)) としてください）"
            );
            self.error(msg, init.span);
        }
    }

    /// `List<Object> l = new ArrayList<String>();` のように、宣言と型引数が違うもの
    fn check_type_args(&mut self, declared: &TypeRef, has_wildcard: bool, init: &mut Expr) {
        if has_wildcard {
            // `Map<String, ?> m = new HashMap<String, Integer>()` の要素の型は、宣言のほうに合わせる
            if let ExprKind::NewMap { key_ty, val_ty, .. } = &mut init.kind {
                (*key_ty, *val_ty) = (None, None);
            }
            return;
        }
        let given: Vec<&TypeAnn> = match &init.kind {
            ExprKind::NewList { elem_ty: Some(e), .. } | ExprKind::NewSet { elem_ty: Some(e), .. } => vec![e],
            ExprKind::NewMap { key_ty: Some(k), val_ty: Some(v), .. } => vec![k, v],
            _ => return,
        };
        let is_same = given.iter().zip(&declared.type_args).all(|(a, b)| same_type_arg(a, b));
        if declared.dims == 0 && given.len() == declared.type_args.len() && !is_same {
            self.error("宣言と new の型引数が違います（new の型引数は <> と書くと省略できます）", init.span);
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
        let declared = match self.peek_kind() {
            TokenKind::Ident(n) => n.clone(),
            _ => String::new(),
        };
        let base_ty = self.parse_type_ref()?;
        let has_wildcard = self.type_has_wildcard;
        let is_read_only = self.type_is_read_only;
        let mut ty = base_ty.clone();
        let (name, name_span) = self.expect_ident("変数名")?;
        while self.peek_kind() == &TokenKind::LBracket {
            self.advance();
            self.expect(&TokenKind::RBracket, "']'");
            ty.dims += 1;
        }
        let mut init = if self.peek_kind() == &TokenKind::Eq {
            self.advance();
            let outer_args = std::mem::replace(&mut self.declared_args, base_ty.type_args.clone());
            let init = self.parse_expr_or_array_lit();
            self.declared_args = outer_args;
            Some(init?)
        } else {
            None
        };
        if let Some(init) = &mut init {
            self.check_collection_init(&declared, init);
            self.check_type_args(&ty, has_wildcard, init);
        }
        let mut end_span = init.as_ref().map(|e| e.span).unwrap_or(name_span);
        self.note_declared_type(&declared, &ty, start.merge(end_span));
        let first_stmt = Stmt {
            kind: StmtKind::VarDecl {
                is_final,
                ty,
                name,
                init,
            },
            span: start.merge(end_span),
        };
        if is_read_only {
            self.read_only_vars.push(first_stmt.span);
        }
        if self.peek_kind() == &TokenKind::Comma {
            if base_ty.base == TypeAnn::Var {
                self.error("var では、変数を1つずつ宣言してください", start);
            }
            let mut decls = vec![first_stmt];
            while self.peek_kind() == &TokenKind::Comma {
                self.advance();
                let mut next_ty = base_ty.clone();
                let (next_name, next_span) = self.expect_ident("変数名")?;
                while self.peek_kind() == &TokenKind::LBracket {
                    self.advance();
                    self.expect(&TokenKind::RBracket, "']'");
                    next_ty.dims += 1;
                }
                let next_init = if self.peek_kind() == &TokenKind::Eq {
                    self.advance();
                    Some(self.parse_expr_or_array_lit()?)
                } else {
                    None
                };
                end_span = next_init.as_ref().map(|e| e.span).unwrap_or(next_span);
                self.note_declared_type(&declared, &next_ty, next_span.merge(end_span));
                decls.push(Stmt {
                    kind: StmtKind::VarDecl {
                        is_final,
                        ty: next_ty,
                        name: next_name,
                        init: next_init,
                    },
                    span: next_span.merge(end_span),
                });
            }
            if expect_semi {
                self.expect(&TokenKind::Semicolon, "';'");
            }
            return Some(Stmt {
                kind: StmtKind::Multi(decls),
                span: start.merge(end_span),
            });
        }
        if expect_semi {
            self.expect(&TokenKind::Semicolon, "';'");
        }
        Some(first_stmt)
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
        let then_branch = Box::new(self.parse_body()?);
        let else_branch = if self.peek_kind() == &TokenKind::KwElse {
            self.advance();
            Some(Box::new(self.parse_body()?))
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
        let mut style = None;
        while !self.is_eof() && self.peek_kind() != &TokenKind::RBrace {
            let arm_start = self.current_span();
            let labels = match self.peek_kind() {
                TokenKind::KwCase => self.parse_switch_case_labels()?,
                TokenKind::KwDefault => {
                    self.advance();
                    vec![SwitchLabel::Default]
                }
                _ => {
                    self.error("switch ブロック内には 'case' または 'default' が必要です", arm_start);
                    self.advance();
                    continue;
                }
            };

            self.check_case_style(&mut style);
            let (is_arrow, body) = if self.peek_kind() == &TokenKind::Arrow {
                self.advance();
                let is_block = matches!(self.peek_kind(), TokenKind::LBrace | TokenKind::KwThrow);
                let stmt = self.parse_stmt()?;
                if !is_block && !matches!(stmt.kind, StmtKind::ExprStmt(_)) {
                    self.error("'->' の右には、式・ブロック・throw だけを書けます（{ } で囲んでください）", stmt.span);
                }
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

    /// `IOException`・`java.io.IOException`
    fn parse_exception_name(&mut self, label: &str) -> Option<String> {
        let (mut name, start) = self.expect_ident(label)?;
        let mut package = Vec::new();
        while self.peek_kind() == &TokenKind::Dot {
            self.advance();
            package.push(std::mem::replace(&mut name, self.expect_ident(label)?.0));
        }
        if package.first().is_some_and(|p| p == "java") {
            let written = package.join(".");
            let known = crate::exceptions::index_of(&name).map(|i| crate::exceptions::BUILTIN_EXCEPTIONS[i].package);
            if known.is_some_and(|k| k != written) {
                self.error(format!("パッケージ '{written}' に '{name}' はありません"), start);
            }
        }
        Some(name)
    }

    /// `synchronized (lock) { ... }`。スレッドがないので、`lock` を評価して中身を実行するだけ
    fn parse_synchronized(&mut self) -> Option<Stmt> {
        let start = self.current_span();
        self.advance();
        self.expect(&TokenKind::LParen, "'('");
        let lock = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "')'");
        let body = self.parse_block_stmts()?;
        let call = Expr {
            kind: ExprKind::MethodCall {
                target: Some(Box::new(Expr { kind: ExprKind::Ident(LOCK_CHECK.to_string()), span: start })),
                name: LOCK_CHECK.to_string(),
                args: vec![lock],
            },
            span: start,
        };
        let checked = Stmt { kind: StmtKind::ExprStmt(call), span: start };
        Some(Stmt { kind: StmtKind::Block(vec![checked, Stmt { kind: StmtKind::Block(body), span: start }]), span: start })
    }

    fn parse_try_catch(&mut self) -> Option<Stmt> {
        let start = self.current_span();
        self.advance(); // 'try'

        // Optional try-with-resources: `try (var r1 = ...; var r2 = ...) { ... }`
        let mut resource_decls: Vec<(usize, Stmt)> = Vec::new();
        let mut resource_names: Vec<(String, Span)> = Vec::new();
        if self.peek_kind() == &TokenKind::LParen {
            self.advance(); // '('
            while !self.is_eof() && self.peek_kind() != &TokenKind::RParen {
                let r_start = self.current_span();
                if self.peek_kind() == &TokenKind::KwFinal {
                    self.advance();
                }
                // `try (r)` のように、宣言済みの変数を書いたもの
                if matches!(self.peek_kind_at(1), TokenKind::RParen | TokenKind::Semicolon) {
                    let resource = self.expect_ident("リソース変数名")?;
                    resource_names.push(resource);
                    if self.peek_kind() == &TokenKind::Semicolon {
                        self.advance();
                    }
                    continue;
                }
                let ty = self.parse_type_ref()?;
                let (r_name, r_span) = self.expect_ident("リソース変数名")?;
                self.expect(&TokenKind::Eq, "'='");
                let init = self.parse_expr()?;
                let decl = Stmt {
                    kind: StmtKind::VarDecl {
                        // try の ( ) で宣言した変数は、final を書かなくても final になる
                        is_final: true,
                        ty,
                        name: r_name.clone(),
                        init: Some(init),
                    },
                    span: r_start.merge(r_span),
                };
                resource_decls.push((resource_names.len(), decl));
                resource_names.push((r_name, r_span));
                if self.peek_kind() == &TokenKind::Semicolon {
                    self.advance();
                } else {
                    break;
                }
            }
            self.expect(&TokenKind::RParen, "')'");
        }

        let try_body = self.parse_block_stmts()?;
        let mut catches = Vec::new();
        while self.peek_kind() == &TokenKind::KwCatch {
            let c_start = self.current_span();
            self.advance(); // 'catch'
            self.expect(&TokenKind::LParen, "'('");
            if self.peek_kind() == &TokenKind::KwFinal {
                self.advance();
            }
            let mut ex_type = self.parse_exception_name("例外型名（例: Exception）")?;
            // Collect multi-catch `| OtherException`
            while self.peek_kind() == &TokenKind::Pipe {
                self.advance();
                if let Some(other) = self.parse_exception_name("例外型名") {
                    ex_type.push('|');
                    ex_type.push_str(&other);
                }
            }
            let (var_name, _) = self.expect_ident("例外変数名（例: e）")?;
            self.expect(&TokenKind::RParen, "')'");
            let body = self.parse_block_stmts()?;
            catches.push(CatchClause {
                exception_type: ex_type,
                var_name,
                body,
                span: c_start,
            });
        }
        let finally_body = if self.peek_kind() == &TokenKind::KwFinally {
            self.advance();
            Some(self.parse_block_stmts()?)
        } else {
            None
        };

        if !resource_names.is_empty() {
            // catch や finally よりも先に、あとに宣言したものから順に閉じる（JLS 14.20.3）
            let mut body = try_body;
            for (i, (name, name_span)) in resource_names.into_iter().enumerate().rev() {
                let decl = match resource_decls.pop_if(|(at, _)| *at == i) {
                    Some((_, decl)) => vec![decl],
                    None => Vec::new(),
                };
                let id = format!("{}_{i}", self.pos);
                body = decl.into_iter().chain(closing_try(body, &name, name_span, &id)).collect();
            }
            if catches.is_empty() && finally_body.is_none() {
                return Some(Stmt { kind: StmtKind::Block(body), span: start });
            }
            return Some(Stmt { kind: StmtKind::TryCatch { try_body: body, catches, finally_body }, span: start });
        }

        if catches.is_empty() && finally_body.is_none() {
            self.error("try 文には catch または finally ブロックが必要です", start);
        }
        Some(Stmt {
            kind: StmtKind::TryCatch {
                try_body,
                catches,
                finally_body,
            },
            span: start,
        })
    }

    fn parse_while(&mut self) -> Option<Stmt> {
        let start = self.current_span();
        self.advance(); // 'while'
        self.expect(&TokenKind::LParen, "'('");
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "')'");
        let body = Box::new(self.parse_body()?);
        Some(Stmt {
            kind: StmtKind::While { cond, body },
            span: start,
        })
    }

    fn parse_do_while(&mut self) -> Option<Stmt> {
        let start = self.current_span();
        self.advance(); // 'do'
        let body = Box::new(self.parse_body()?);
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
            Vec::new()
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
                let body = Box::new(self.parse_body()?);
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
            let mut decls = Vec::new();
            let var_init = if self.peek_kind() == &TokenKind::Eq {
                self.advance();
                Some(self.parse_expr_or_array_lit()?)
            } else {
                None
            };
            let end_span = var_init.as_ref().map(|e| e.span).unwrap_or(name_span);
            decls.push(Stmt {
                kind: StmtKind::VarDecl {
                    is_final,
                    ty: ty.clone(),
                    name,
                    init: var_init,
                },
                span: decl_start.merge(end_span),
            });
            if self.peek_kind() == &TokenKind::Comma && ty.base == TypeAnn::Var {
                self.error("var では、変数を1つずつ宣言してください", decl_start);
            }
            while self.peek_kind() == &TokenKind::Comma {
                self.advance();
                let (next_name, next_span) = self.expect_ident("変数名")?;
                let next_init = if self.peek_kind() == &TokenKind::Eq {
                    self.advance();
                    Some(self.parse_expr_or_array_lit()?)
                } else {
                    None
                };
                let next_end = next_init.as_ref().map(|e| e.span).unwrap_or(next_span);
                decls.push(Stmt {
                    kind: StmtKind::VarDecl {
                        is_final,
                        ty: ty.clone(),
                        name: next_name,
                        init: next_init,
                    },
                    span: decl_start.merge(next_end),
                });
            }
            self.expect(&TokenKind::Semicolon, "';'");
            decls
        } else {
            let mut expr_stmts = Vec::new();
            loop {
                let expr = self.parse_expr()?;
                let span = expr.span;
                expr_stmts.push(Stmt {
                    kind: StmtKind::ExprStmt(expr),
                    span,
                });
                if self.peek_kind() == &TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
            self.expect(&TokenKind::Semicolon, "';'");
            expr_stmts
        };

        let cond = if self.peek_kind() == &TokenKind::Semicolon {
            None
        } else {
            Some(self.parse_expr()?)
        };
        self.expect(&TokenKind::Semicolon, "';'");

        let mut update = Vec::new();
        if self.peek_kind() != &TokenKind::RParen {
            loop {
                update.push(self.parse_expr()?);
                if self.peek_kind() == &TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        self.expect(&TokenKind::RParen, "')'");

        let body = Box::new(self.parse_body()?);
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
        if self.is_lambda_start() {
            return self.parse_lambda();
        }
        let lhs = self.parse_ternary()?;
        let (op, consume) = match self.peek_kind() {
            TokenKind::Eq => (AssignOp::Assign, 1),
            TokenKind::PlusEq => (AssignOp::AddAssign, 1),
            TokenKind::MinusEq => (AssignOp::SubAssign, 1),
            TokenKind::StarEq => (AssignOp::MulAssign, 1),
            TokenKind::SlashEq => (AssignOp::DivAssign, 1),
            TokenKind::PercentEq => (AssignOp::ModAssign, 1),
            TokenKind::AmpEq => (AssignOp::BitAndAssign, 1),
            TokenKind::PipeEq => (AssignOp::BitOrAssign, 1),
            TokenKind::CaretEq => (AssignOp::BitXorAssign, 1),
            TokenKind::Lt if self.peek_kind_at(1) == &TokenKind::LtEq => (AssignOp::ShlAssign, 2),
            TokenKind::Gt if self.peek_kind_at(1) == &TokenKind::GtEq => (AssignOp::ShrAssign, 2),
            TokenKind::Gt
                if self.peek_kind_at(1) == &TokenKind::Gt
                    && self.peek_kind_at(2) == &TokenKind::GtEq =>
            {
                (AssignOp::UShrAssign, 3)
            }
            _ => return Some(lhs),
        };
        for _ in 0..consume {
            self.advance();
        }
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
            ExprKind::FieldAccess { target, name } => Some(Expr {
                kind: ExprKind::FieldAssign {
                    target,
                    name,
                    op,
                    value: Box::new(rhs),
                },
                span,
            }),
            _ => {
                self.error("代入演算子の左辺は変数、フィールド、または配列要素である必要があります", lhs.span);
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
            let else_expr = if self.is_lambda_start() {
                self.parse_lambda()?
            } else {
                self.parse_ternary()?
            };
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
        let mut left = self.parse_bit_or()?;
        while self.peek_kind() == &TokenKind::AmpAmp {
            self.advance();
            let right = self.parse_bit_or()?;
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

    fn parse_bit_or(&mut self) -> Option<Expr> {
        let mut left = self.parse_bit_xor()?;
        while self.peek_kind() == &TokenKind::Pipe {
            self.advance();
            let right = self.parse_bit_xor()?;
            let span = left.span.merge(right.span);
            left = Expr {
                kind: ExprKind::Binary {
                    op: BinaryOp::BitOr,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Some(left)
    }

    fn parse_bit_xor(&mut self) -> Option<Expr> {
        let mut left = self.parse_bit_and()?;
        while self.peek_kind() == &TokenKind::Caret {
            self.advance();
            let right = self.parse_bit_and()?;
            let span = left.span.merge(right.span);
            left = Expr {
                kind: ExprKind::Binary {
                    op: BinaryOp::BitXor,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Some(left)
    }

    fn parse_bit_and(&mut self) -> Option<Expr> {
        let mut left = self.parse_equality()?;
        while self.peek_kind() == &TokenKind::Amp {
            self.advance();
            let right = self.parse_equality()?;
            let span = left.span.merge(right.span);
            left = Expr {
                kind: ExprKind::Binary {
                    op: BinaryOp::BitAnd,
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
        let mut left = self.parse_shift()?;
        loop {
            if self.peek_kind() == &TokenKind::KwInstanceof {
                self.advance();
                if self.peek_kind() == &TokenKind::KwFinal {
                    self.advance();
                }
                let target_ty = self.parse_type_ref()?;
                let (binding, record_pattern) = if self.peek_kind() == &TokenKind::LParen {
                    let comps = self.parse_record_pattern_components()?;
                    (
                        None,
                        Some(Pattern::Record {
                            record_ty: target_ty.clone(),
                            components: comps,
                        }),
                    )
                } else if let TokenKind::Ident(name) = self.peek_kind().clone() {
                    self.advance();
                    (Some(name), None)
                } else {
                    (None, None)
                };
                let end = self.prev_span();
                let span = left.span.merge(end);
                left = Expr {
                    kind: ExprKind::InstanceOf {
                        expr: Box::new(left),
                        target_ty,
                        binding,
                        record_pattern,
                    },
                    span,
                };
                continue;
            }
            let op = match self.peek_kind() {
                TokenKind::Lt if self.peek_kind_at(1) != &TokenKind::LtEq => BinaryOp::Lt,
                TokenKind::LtEq => BinaryOp::Le,
                TokenKind::Gt
                    if self.peek_kind_at(1) != &TokenKind::GtEq
                        && !(self.peek_kind_at(1) == &TokenKind::Gt
                            && self.peek_kind_at(2) == &TokenKind::GtEq) =>
                {
                    BinaryOp::Gt
                }
                TokenKind::GtEq => BinaryOp::Ge,
                _ => break,
            };
            self.advance();
            let right = self.parse_shift()?;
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

    fn parse_shift(&mut self) -> Option<Expr> {
        let mut left = self.parse_additive()?;
        loop {
            let op = if self.peek_kind() == &TokenKind::Lt && self.peek_kind_at(1) == &TokenKind::Lt {
                self.advance();
                self.advance();
                BinaryOp::Shl
            } else if self.peek_kind() == &TokenKind::Gt
                && self.peek_kind_at(1) == &TokenKind::Gt
                && self.peek_kind_at(2) == &TokenKind::Gt
            {
                self.advance();
                self.advance();
                self.advance();
                BinaryOp::Ushr
            } else if self.peek_kind() == &TokenKind::Gt
                && self.peek_kind_at(1) == &TokenKind::Gt
                && self.peek_kind_at(2) != &TokenKind::GtEq
            {
                self.advance();
                self.advance();
                BinaryOp::Shr
            } else {
                break;
            };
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
                if self.peek_kind() == &TokenKind::IntLit(i32::MIN) {
                    return self.parse_postfix();
                }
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
            TokenKind::Tilde => {
                self.advance();
                let operand = self.parse_unary()?;
                let span = start.merge(operand.span);
                Some(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::BitNot,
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
                let operand = self.parse_unary()?;
                let span = start.merge(operand.span);
                match operand.kind {
                    ExprKind::Ident(name) => Some(Expr {
                        kind: ExprKind::Update {
                            name,
                            name_span: operand.span,
                            op,
                            is_prefix: true,
                        },
                        span,
                    }),
                    ExprKind::Index { .. } | ExprKind::FieldAccess { .. } => Some(Expr {
                        kind: ExprKind::UpdatePlace {
                            target: Box::new(operand),
                            op,
                            is_prefix: true,
                        },
                        span,
                    }),
                    _ => {
                        self.error("'++' / '--' は変数に対してのみ使用できます", operand.span);
                        None
                    }
                }
            }
            TokenKind::LParen if self.is_primitive_cast() => {
                self.advance(); // '('
                let type_start = self.pos;
                let mut target_ty = self.parse_type_ann()?;
                self.skip_type_args();
                let mut dims = 0;
                while self.peek_kind() == &TokenKind::LBracket {
                    self.advance();
                    self.expect(&TokenKind::RBracket, "']'");
                    dims += 1;
                }
                if dims > 0 {
                    target_ty = TypeAnn::Array(Box::new(target_ty), dims);
                }
                self.expect(&TokenKind::RParen, "')'");
                let operand = if self.is_lambda_start() {
                    // `(Comparator<String>) (a, b) -> ...` の引数の型は、型引数で決まる
                    let after = std::mem::replace(&mut self.pos, type_start);
                    let written = self.parse_type_ref()?;
                    self.pos = after;
                    if !written.type_args.is_empty() {
                        target_ty = TypeAnn::Parameterized(Box::new(target_ty), written.type_args);
                    }
                    self.parse_lambda()?
                } else {
                    self.parse_unary()?
                };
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
                        ExprKind::Index { .. } | ExprKind::FieldAccess { .. } => {
                            let span = expr.span.merge(op_span);
                            expr = Expr {
                                kind: ExprKind::UpdatePlace {
                                    target: Box::new(expr),
                                    op,
                                    is_prefix: false,
                                },
                                span,
                            };
                        }
                        _ => {
                            self.error("'++' / '--' は変数に対してのみ使用できます", expr.span);
                            return None;
                        }
                    }
                }
                TokenKind::LBracket => {
                    // Array constructor reference: `String[]::new`, `int[][]::new`
                    let mut dims = 0;
                    while self.peek_kind_at(dims * 2) == &TokenKind::LBracket
                        && self.peek_kind_at(dims * 2 + 1) == &TokenKind::RBracket
                    {
                        dims += 1;
                    }
                    if dims > 0
                        && self.peek_kind_at(dims * 2) == &TokenKind::Dot
                        && self.peek_kind_at(dims * 2 + 1) == &TokenKind::KwClass
                    {
                        if let ExprKind::Ident(name) = &expr.kind {
                            let name = format!("{name}{}", "[]".repeat(dims));
                            self.pos += dims * 2 + 2;
                            let span = expr.span.merge(self.prev_span());
                            expr = Expr { kind: ExprKind::ClassLit(name), span };
                            continue;
                        }
                    }
                    if dims > 0 && self.peek_kind_at(dims * 2) == &TokenKind::ColonColon {
                        self.pos += dims * 2 + 1;
                        let (method, method_span) = if self.peek_kind() == &TokenKind::KwNew {
                            let sp = self.current_span();
                            self.advance();
                            ("new".to_string(), sp)
                        } else {
                            self.expect_ident("メソッド名")?
                        };
                        let mut target_parts = Vec::new();
                        collect_method_ref_target(&expr, &mut target_parts);
                        if let Some(last) = target_parts.last_mut() {
                            last.push_str(&"[]".repeat(dims));
                        }
                        let span = expr.span.merge(method_span);
                        expr = Expr {
                            kind: ExprKind::MethodRef {
                                target: target_parts,
                                method,
                                receiver: None,
                            },
                            span,
                        };
                        continue;
                    }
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
                        ExprKind::Super => {
                            expr = Expr {
                                kind: ExprKind::SuperCtorCall { args },
                                span: expr.span.merge(end_span),
                            };
                        }
                        ExprKind::This => {
                            expr = Expr {
                                kind: ExprKind::ThisCtorCall { args },
                                span: expr.span.merge(end_span),
                            };
                        }
                        _ => {
                            self.error("関数呼び出しの対象が不正です", expr.span);
                            return None;
                        }
                    }
                }
                // `Map.Entry<String, Long>::getValue`
                TokenKind::Lt if self.is_type_args_before_method_ref() => self.skip_type_args(),
                TokenKind::ColonColon => {
                    self.advance(); // '::'
                    let (method, method_span) = if self.peek_kind() == &TokenKind::KwNew {
                        let sp = self.current_span();
                        self.advance();
                        ("new".to_string(), sp)
                    } else {
                        self.expect_ident("メソッド名")?
                    };
                    let mut target_parts = Vec::new();
                    let is_named = collect_method_ref_target(&expr, &mut target_parts);
                    let span = expr.span.merge(method_span);
                    let receiver = (!is_named).then(|| Box::new(expr));
                    if receiver.is_some() {
                        target_parts = vec![format!("__recv{}", span.start)];
                    }
                    expr = Expr {
                        kind: ExprKind::MethodRef {
                            target: target_parts,
                            method,
                            receiver,
                        },
                        span,
                    };
                }
                TokenKind::Dot => {
                    self.advance(); // '.'
                    if self.peek_kind() == &TokenKind::KwSuper {
                        let end_span = self.current_span();
                        self.advance(); // 'super'
                        let span = expr.span.merge(end_span);
                        expr = Expr {
                            kind: ExprKind::FieldAccess {
                                target: Box::new(expr),
                                name: "super".to_string(),
                            },
                            span,
                        };
                        continue;
                    }
                    if self.peek_kind() == &TokenKind::KwThis {
                        let span = expr.span.merge(self.current_span());
                        self.advance(); // 'this'
                        let target = Box::new(expr);
                        expr = Expr { kind: ExprKind::FieldAccess { target, name: "this".to_string() }, span };
                        continue;
                    }
                    if self.peek_kind() == &TokenKind::KwClass {
                        let end_span = self.current_span();
                        self.advance();
                        let name = match &expr.kind {
                            ExprKind::Ident(s) => s.clone(),
                            // `java.io.IOException.class`・`Outer.Inner.class`
                            ExprKind::FieldAccess { name, .. } => name.clone(),
                            _ => "Object".to_string(),
                        };
                        expr = Expr {
                            kind: ExprKind::ClassLit(name),
                            span: expr.span.merge(end_span),
                        };
                        continue;
                    }
                    if self.peek_kind() == &TokenKind::KwNew {
                        self.advance(); // 'new'
                        let (inner_name, _) = self.expect_ident("内部クラス名")?;
                        self.skip_type_args();
                        let inner_args = self.parse_arg_list()?;
                        let end_span = self.prev_span();
                        let span = expr.span.merge(end_span);
                        let mut full_args = Vec::with_capacity(1 + inner_args.len());
                        full_args.push(expr);
                        full_args.extend(inner_args);
                        expr = Expr {
                            kind: ExprKind::NewObject {
                                class_name: inner_name,
                                type_args: Vec::new(),
                                args: full_args,
                            },
                            span,
                        };
                        continue;
                    }
                    if self.is_map_entry(&expr) {
                        if let Some(comparator) = self.parse_entry_comparator()? {
                            let span = expr.span.merge(self.prev_span());
                            expr = Expr { kind: comparator, span };
                            continue;
                        }
                    }
                    // `Optional.<String>empty()` のような型引数。要素の型が決まる呼び出しでは、結果の型として使う
                    let mut explicit_type = None;
                    if self.peek_kind() == &TokenKind::Lt {
                        self.advance();
                        let mut type_args = Vec::new();
                        while let Some(arg) = self.parse_type_arg() {
                            type_args.push(arg);
                            if self.peek_kind() != &TokenKind::Comma {
                                break;
                            }
                            self.advance();
                        }
                        self.expect(&TokenKind::Gt, "'>'");
                        explicit_type = Some(type_args);
                    }
                    let (member, member_span) = self.expect_ident("メンバー名")?;
                    if self.peek_kind() == &TokenKind::LParen {
                        let args = self.parse_arg_list()?;
                        let end_span = self.prev_span();
                        let span = expr.span.merge(end_span);
                        if let Some(type_args) = &explicit_type {
                            self.typed_calls.push((span, type_args.clone()));
                        }
                        let empty_type = match (&expr.kind, explicit_type) {
                            (ExprKind::Ident(owner), Some(type_args)) => {
                                explicit_result_type(owner, &member).map(|t| TypeAnn::Parameterized(Box::new(t), type_args))
                            }
                            _ => None,
                        };
                        expr = Expr {
                            kind: ExprKind::MethodCall {
                                target: Some(Box::new(expr)),
                                name: member,
                                args,
                            },
                            span,
                        };
                        if let Some(target_ty) = empty_type {
                            expr = Expr { kind: ExprKind::Cast { target_ty, expr: Box::new(expr) }, span };
                        }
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
        // 引数の中の `new ArrayList<>() {{ }}` は、代入先の型とは関係がない
        let declared = std::mem::take(&mut self.declared_args);
        let args = self.parse_args();
        self.declared_args = declared;
        args
    }

    fn parse_args(&mut self) -> Option<Vec<Expr>> {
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

    /// `import static` で取り込んだ名前なら、それを持つクラス
    fn static_import_owner(&self, name: &str, is_call: bool) -> Option<String> {
        if self.declared_names.contains(name) {
            return None;
        }
        self.static_imports
            .iter()
            .find(|(class, member)| member == name || (member == "*" && crate::imports::has_static_member(class, name, is_call)))
            .map(|(class, _)| class.clone())
    }

    /// 今の位置が、`::` の前に書かれた型引数の始まりか
    fn is_type_args_before_method_ref(&self) -> bool {
        let (mut k, mut depth) = (0, 0);
        loop {
            match self.peek_kind_at(k) {
                TokenKind::Lt => depth += 1,
                TokenKind::Gt => depth -= 1,
                TokenKind::Ident(_)
                | TokenKind::Comma
                | TokenKind::Dot
                | TokenKind::Question
                | TokenKind::KwExtends
                | TokenKind::KwSuper
                | TokenKind::LBracket
                | TokenKind::RBracket => {}
                kind if is_primitive_keyword(kind) => {}
                _ => return false,
            }
            k += 1;
            if depth == 0 {
                return self.peek_kind_at(k) == &TokenKind::ColonColon;
            }
        }
    }

    fn parse_primary(&mut self) -> Option<Expr> {
        let tok = self.advance().clone();
        // `int[]::new`・`int[].class`・`int.class`
        if (self.peek_kind() == &TokenKind::LBracket && self.peek_kind_at(1) == &TokenKind::RBracket)
            || (self.peek_kind() == &TokenKind::Dot && self.peek_kind_at(1) == &TokenKind::KwClass)
        {
            let primitive = match tok.kind {
                TokenKind::KwVoid => "void",
                TokenKind::KwInt => "int",
                TokenKind::KwLong => "long",
                TokenKind::KwDouble => "double",
                TokenKind::KwChar => "char",
                TokenKind::KwBoolean => "boolean",
                TokenKind::KwFloat => "float",
                TokenKind::KwByte => "byte",
                TokenKind::KwShort => "short",
                _ => "",
            };
            if !primitive.is_empty() {
                return Some(Expr { kind: ExprKind::Ident(primitive.to_string()), span: tok.span });
            }
        }
        match tok.kind {
            TokenKind::IntLit(v) => Some(Expr {
                kind: ExprKind::IntLit(v),
                span: tok.span,
            }),
            TokenKind::LongLit(v) => Some(Expr {
                kind: ExprKind::LongLit(v),
                span: tok.span,
            }),
            TokenKind::FloatLit(v) => Some(Expr {
                kind: ExprKind::FloatLit(v),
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
            TokenKind::KwThis => Some(Expr {
                kind: ExprKind::This,
                span: tok.span,
            }),
            TokenKind::KwSuper => Some(Expr {
                kind: ExprKind::Super,
                span: tok.span,
            }),
            TokenKind::Ident(name) => {
                if self.peek_kind() == &TokenKind::Dot && stdlib_package_for(&name).is_some() {
                    self.unqualified_stdlib_refs.push((name.clone(), tok.span));
                }
                let is_call = self.peek_kind() == &TokenKind::LParen;
                if let Some(class) = self.static_import_owner(&name, is_call) {
                    let owner = Box::new(Expr {
                        kind: ExprKind::Ident(class),
                        span: tok.span,
                    });
                    if !is_call {
                        return Some(Expr {
                            kind: ExprKind::FieldAccess { target: owner, name },
                            span: tok.span,
                        });
                    }
                    let args = self.parse_arg_list()?;
                    return Some(Expr {
                        kind: ExprKind::MethodCall { target: Some(owner), name, args },
                        span: tok.span.merge(self.prev_span()),
                    });
                }
                Some(Expr {
                    kind: ExprKind::Ident(name),
                    span: tok.span,
                })
            }
            TokenKind::KwRecord => Some(Expr {
                kind: ExprKind::Ident("record".to_string()),
                span: tok.span,
            }),
            TokenKind::KwNew => self.parse_new_expr(tok.span),
            TokenKind::KwSwitch => self.parse_switch_expr(tok.span),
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
        self.check_new_type_args(start);
        if matches!(base, TypeAnn::List | TypeAnn::Set | TypeAnn::Map) && !self.is_generic_array_creation() {
            self.check_new_interface(start);
        }
        let is_legacy = matches!(
            self.tokens.get(self.pos.saturating_sub(1)).map(|t| &t.kind),
            Some(TokenKind::Ident(s)) if s == "Hashtable"
        );
        let is_concurrent = matches!(
            self.tokens.get(self.pos.saturating_sub(1)).map(|t| &t.kind),
            Some(TokenKind::Ident(s)) if s == "ConcurrentHashMap"
        );
        let is_linked = matches!(
            self.tokens.get(self.pos.saturating_sub(1)).map(|t| &t.kind),
            Some(TokenKind::Ident(s)) if s == "LinkedHashMap" || s == "LinkedHashSet"
        );
        let is_sorted = matches!(
            self.tokens.get(self.pos.saturating_sub(1)).map(|t| &t.kind),
            Some(TokenKind::Ident(s)) if s == "TreeMap" || s == "TreeSet" || s == "EnumMap"
        );
        let is_stack = matches!(
            self.tokens.get(self.pos.saturating_sub(1)).map(|t| &t.kind),
            Some(TokenKind::Ident(s)) if s == "Stack"
        );
        let named = match self.tokens.get(self.pos.saturating_sub(1)).map(|t| &t.kind) {
            Some(TokenKind::Ident(s)) if s == "LinkedList" => Some("LinkedList"),
            Some(TokenKind::Ident(s)) if s == "Vector" => Some("Vector"),
            _ => None,
        };
        let is_enum_map = matches!(
            self.tokens.get(self.pos.saturating_sub(1)).map(|t| &t.kind),
            Some(TokenKind::Ident(s)) if s == "EnumMap"
        );
        let is_deque = matches!(
            self.tokens.get(self.pos.saturating_sub(1)).map(|t| &t.kind),
            Some(TokenKind::Ident(s)) if s == "ArrayDeque"
        );
        if matches!(base, TypeAnn::List | TypeAnn::Set | TypeAnn::Map) && self.is_generic_array_creation() {
            self.skip_type_args();
            return self.parse_new_array(base, start);
        }
        if base == TypeAnn::List || base == TypeAnn::Set {
            let elem_ty = if self.peek_kind() == &TokenKind::Lt {
                self.advance(); // '<'
                if self.peek_kind() == &TokenKind::Gt {
                    self.advance(); // '>' (diamond operator)
                    None
                } else {
                    let inner = self.parse_type_arg()?;
                    self.expect(&TokenKind::Gt, "'>'");
                    Some(inner)
                }
            } else {
                None
            };
            self.expect(&TokenKind::LParen, "'('");
            let init = if self.peek_kind() != &TokenKind::RParen {
                Some(Box::new(self.parse_expr()?))
            } else {
                None
            };
            self.expect(&TokenKind::RParen, "')'");
            let end = self.prev_span();
            let args: Vec<TypeAnn> = elem_ty.clone().into_iter().collect();
            let kind = if base == TypeAnn::List {
                ExprKind::NewList { elem_ty, init, stack: is_stack, deque: is_deque, named }
            } else {
                ExprKind::NewSet { elem_ty, init, linked: is_linked, sorted: is_sorted }
            };
            if self.peek_kind() == &TokenKind::LBrace {
                return self.parse_collection_body(base, args, Expr { kind, span: start.merge(end) });
            }
            return Some(Expr {
                kind,
                span: start.merge(end),
            });
        }

        if base == TypeAnn::Char && self.peek_kind() == &TokenKind::LParen {
            let args = self.parse_arg_list()?;
            let end = self.prev_span();
            return Some(Expr {
                kind: ExprKind::NewObject {
                    class_name: "Character".to_string(),
                    type_args: Vec::new(),
                    args,
                },
                span: start.merge(end),
            });
        }

        if base == TypeAnn::Object && self.peek_kind() == &TokenKind::LParen {
            let args = self.parse_arg_list()?;
            if self.peek_kind() == &TokenKind::LBrace {
                let (fields, methods) = self.parse_anon_body()?;
                return Some(self.push_anon_class("Object", Vec::new(), args, fields, methods, start));
            }
            let end = self.prev_span();
            return Some(Expr {
                kind: ExprKind::NewObject {
                    class_name: "Object".to_string(),
                    type_args: Vec::new(),
                    args,
                },
                span: start.merge(end),
            });
        }

        if base == TypeAnn::String && self.peek_kind() == &TokenKind::LParen {
            let args = self.parse_arg_list()?;
            let end = self.prev_span();
            return Some(Expr {
                kind: ExprKind::NewObject {
                    class_name: "String".to_string(),
                    type_args: Vec::new(),
                    args,
                },
                span: start.merge(end),
            });
        }

        if base == TypeAnn::StringBuilder && self.peek_kind() != &TokenKind::LBracket {
            self.expect(&TokenKind::LParen, "'('");
            let init = if self.peek_kind() != &TokenKind::RParen {
                Some(Box::new(self.parse_expr()?))
            } else {
                None
            };
            self.expect(&TokenKind::RParen, "')'");
            let end = self.prev_span();
            return Some(Expr {
                kind: ExprKind::NewStringBuilder { init },
                span: start.merge(end),
            });
        }

        if base == TypeAnn::Map {
            let (key_ty, val_ty) = if self.peek_kind() == &TokenKind::Lt {
                self.advance(); // '<'
                if self.peek_kind() == &TokenKind::Gt {
                    self.advance(); // '>'
                    (None, None)
                } else {
                    let k = self.parse_type_arg()?;
                    self.expect(&TokenKind::Comma, "','");
                    let v = self.parse_type_arg()?;
                    self.expect(&TokenKind::Gt, "'>'");
                    (Some(k), Some(v))
                }
            } else {
                (None, None)
            };
            self.expect(&TokenKind::LParen, "'('");
            let init = if self.peek_kind() != &TokenKind::RParen {
                Some(Box::new(self.parse_expr()?))
            } else {
                None
            };
            // 2番目の loadFactor は、結果に影響しないので読み飛ばす
            let mut access_order = None;
            if !is_sorted && init.is_some() && self.peek_kind() == &TokenKind::Comma {
                self.advance();
                self.parse_expr()?;
                if is_linked && self.peek_kind() == &TokenKind::Comma {
                    self.advance();
                    access_order = Some(Box::new(self.parse_expr()?));
                }
            }
            self.expect(&TokenKind::RParen, "')'");
            let end = self.prev_span();
            let args: Vec<TypeAnn> = key_ty.clone().into_iter().chain(val_ty.clone()).collect();
            let created = Expr {
                kind: ExprKind::NewMap {
                    key_ty,
                    val_ty,
                    init,
                    access_order,
                    linked: is_linked,
                    sorted: is_sorted,
                    legacy: is_legacy,
                    concurrent: is_concurrent,
                    is_enum_map,
                },
                span: start.merge(end),
            };
            if self.peek_kind() == &TokenKind::LBrace {
                return self.parse_collection_body(base, args, created);
            }
            return Some(created);
        }

        // Functional interface anonymous class: `new Runnable() { public void run() { ... } }`
        // or `new Comparator<T>() { public int compare(T a, T b) { ... } }`
        if matches!(
            base,
            TypeAnn::Runnable
                | TypeAnn::Comparator
                | TypeAnn::Predicate
                | TypeAnn::Function
                | TypeAnn::BiFunction
                | TypeAnn::UnaryOperator
                | TypeAnn::BinaryOperator
                | TypeAnn::Consumer
                | TypeAnn::Supplier
        ) {
            let is_diamond = self.peek_kind() == &TokenKind::Lt && self.peek_kind_at(1) == &TokenKind::Gt;
            let name_end = self.pos;
            if self.peek_kind() == &TokenKind::Lt {
                self.skip_type_args();
            }
            if self.peek_kind() == &TokenKind::LParen {
                let _ = self.parse_arg_list()?;
                if self.peek_kind() != &TokenKind::LBrace {
                    let end = std::mem::replace(&mut self.pos, name_end);
                    let is_reported = self.check_new_interface(start);
                    self.pos = end;
                    if is_reported {
                        return Some(Expr { kind: ExprKind::NullLit, span: start });
                    }
                }
            }
            if self.peek_kind() == &TokenKind::LBrace {
                let (fields, mut methods) = self.parse_anon_body()?;
                require_overrides(is_diamond, &mut methods);
                // フィールドや補助メソッドを持つものは、ラムダにはできない
                let name = match base {
                    TypeAnn::Runnable => "Runnable",
                    TypeAnn::Comparator => "Comparator",
                    TypeAnn::Predicate => "Predicate",
                    TypeAnn::Function => "Function",
                    TypeAnn::BiFunction => "BiFunction",
                    TypeAnn::UnaryOperator => "UnaryOperator",
                    TypeAnn::BinaryOperator => "BinaryOperator",
                    TypeAnn::Consumer => "Consumer",
                    _ => "Supplier",
                };
                // 名前の違うメソッドだけなら、抽象メソッドが残る
                let implements = |m: &MethodDecl| crate::functional::method_of(name) == Some((m.name.as_str(), m.params.len()));
                if !fields.is_empty() || !self.anon_inits.is_empty() || methods.len() != 1 || !implements(&methods[0]) {
                    return Some(self.push_anon_class(name, Vec::new(), Vec::new(), fields, methods, start));
                }
                let end = self.prev_span();
                if let Some(m) = methods.into_iter().next() {
                    if m.access != Access::Public {
                        self.error(
                            format!("インターフェースのメソッド '{}' を実装するときは public を付ける必要があります", m.name),
                            m.span,
                        );
                    }
                    let param_types: Vec<Option<TypeRef>> = m.params.iter().map(|p| Some(p.ty.clone())).collect();
                    let params: Vec<String> = m.params.into_iter().map(|p| p.name).collect();
                    return Some(Expr {
                        kind: ExprKind::Lambda {
                            is_class: true,
                            params,
                            param_types,
                            body: LambdaBody::Block(m.body),
                        },
                        span: start.merge(end),
                    });
                }
                return Some(Expr {
                    kind: ExprKind::Lambda {
                        is_class: true,
                        params: vec![],
                        param_types: vec![],
                        body: LambdaBody::Block(vec![]),
                    },
                    span: start.merge(end),
                });
            }
        }

        // Object construction: `new ClassName<...>(args...)` or anonymous class `new ClassName(args...) { ... }`
        if let TypeAnn::Named(ref class_name) = base {
            let mut type_args = Vec::new();
            let is_diamond = self.peek_kind() == &TokenKind::Lt && self.peek_kind_at(1) == &TokenKind::Gt;
            if self.peek_kind() == &TokenKind::Lt {
                self.advance();
                while !self.is_eof() && self.peek_kind() != &TokenKind::Gt {
                    type_args.push(self.parse_type_arg()?);
                    if self.peek_kind() != &TokenKind::Comma {
                        break;
                    }
                    self.advance();
                }
                self.expect(&TokenKind::Gt, "'>'");
            }
            if self.peek_kind() == &TokenKind::LParen {
                let args = self.parse_arg_list()?;
                if self.peek_kind() == &TokenKind::LBrace {
                    let (fields, mut methods) = self.parse_anon_body()?;
                    require_overrides(is_diamond, &mut methods);
                    return Some(self.push_anon_class(class_name, type_args, args, fields, methods, start));
                }
                let end = self.prev_span();
                return Some(Expr {
                    kind: ExprKind::NewObject {
                        class_name: class_name.clone(),
                        type_args,
                        args,
                    },
                    span: start.merge(end),
                });
            }
        }

        self.parse_new_array(base, start)
    }

    /// `new List<>()` のように、直前に読んだ型がインターフェースならエラーにする
    fn check_new_interface(&mut self, start: Span) -> bool {
        let Some(TokenKind::Ident(name)) = self.tokens.get(self.pos.saturating_sub(1)).map(|t| &t.kind) else {
            return false;
        };
        let example = match name.as_str() {
            "List" | "Collection" => "new ArrayList<>()",
            "Set" => "new HashSet<>()",
            "SortedSet" | "NavigableSet" => "new TreeSet<>()",
            "Map" => "new HashMap<>()",
            "SortedMap" | "NavigableMap" => "new TreeMap<>()",
            "Queue" | "Deque" => "new ArrayDeque<>()",
            "Runnable" | "Comparator" | "Predicate" | "Function" | "BiFunction" | "UnaryOperator" | "BinaryOperator" | "Consumer"
            | "Supplier" => "ラムダ式",
            _ => return false,
        };
        let message = format!("'{name}' はインターフェースなので、new で作れません（{example} などを使ってください）");
        self.error(message, start);
        true
    }

    /// `new ArrayList[3]` / `new ArrayList<?>[3]`
    /// `new List<String>[2]` と `new ArrayList<?>()` は書けない
    fn check_new_type_args(&mut self, start: Span) {
        if self.peek_kind() != &TokenKind::Lt {
            return;
        }
        if self.is_generic_array_creation() {
            let mut k = 1;
            while matches!(self.peek_kind_at(k), TokenKind::Question | TokenKind::Comma) {
                k += 1;
            }
            if k == 1 || self.peek_kind_at(k) != &TokenKind::Gt {
                self.error("型引数を付けた型の配列は作れません（new List[2] のように、型引数を省いてください）", start);
            }
            return;
        }
        let (mut k, mut depth) = (1, 1);
        while depth > 0 && !matches!(self.peek_kind_at(k), TokenKind::Eof | TokenKind::Semicolon) {
            match self.peek_kind_at(k) {
                TokenKind::Lt => depth += 1,
                TokenKind::Gt => depth -= 1,
                TokenKind::Question if depth == 1 => {
                    self.error("new で作るときの型引数に '?' は使えません（new ArrayList<>() のように書いてください）", start);
                    return;
                }
                _ => {}
            }
            k += 1;
        }
    }

    fn is_generic_array_creation(&self) -> bool {
        let mut k = 0;
        if self.peek_kind() == &TokenKind::Lt {
            let mut depth = 0i32;
            loop {
                match self.peek_kind_at(k) {
                    TokenKind::Lt => depth += 1,
                    TokenKind::Gt => depth -= 1,
                    TokenKind::Eof | TokenKind::Semicolon | TokenKind::LParen => return false,
                    _ => {}
                }
                k += 1;
                if depth == 0 {
                    break;
                }
            }
        }
        self.peek_kind_at(k) == &TokenKind::LBracket
    }

    fn parse_new_array(&mut self, base: TypeAnn, start: Span) -> Option<Expr> {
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
                if empty_dims > 0 {
                    self.error("配列の大きさは、左の [ ] から順に指定してください（例: new int[3][]）", sz.span);
                }
                sizes.push(sz);
            }
        }

        if empty_dims > 0 && self.peek_kind() == &TokenKind::LBrace {
            let mut lit = self.parse_array_literal(Some(TypeRef {
                base,
                dims: empty_dims,
                type_args: Vec::new(),
            }))?;
            lit.span = start.merge(lit.span);
            return Some(lit);
        }

        if sizes.is_empty() && matches!(self.peek_kind(), TokenKind::Lt | TokenKind::LParen) && self.check_new_interface(start) {
            return None;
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
                empty_dims,
            },
            span: start.merge(end),
        })
    }

    fn push_anon_class(
        &mut self,
        base: &str,
        type_args: Vec<TypeAnn>,
        args: Vec<Expr>,
        fields: Vec<FieldDecl>,
        methods: Vec<MethodDecl>,
        start: Span,
    ) -> Expr {
        let span = start.merge(self.prev_span());
        let name = format!("__Anon_{}_{}", self.file_index, self.anon_classes.len());
        let outer_type_params = self.type_scope[self.visible_from..].to_vec();
        let is_interface = matches!(base, "Comparable" | "AutoCloseable" | "Closeable" | "Cloneable" | "Serializable")
            && !self.user_defined_types.contains(base);
        self.anon_classes.push(ClassDecl {
            name: name.clone(),
            type_params: Vec::new(),
            super_class: Some(base.to_string()).filter(|b| b != "Object" && !is_interface),
            interfaces: if is_interface { vec![base.to_string()] } else { Vec::new() },
            super_args: vec![(base.to_string(), type_args)],
            is_record: false,
            is_enum: false,
            is_interface: false,
            is_abstract: false,
            is_final: true,
            is_static_nested: true,
            is_sealed: false,
            is_non_sealed: false,
            permits: Vec::new(),
            fields,
            constructors: Vec::new(),
            methods,
            static_inits: Vec::new(),
            instance_inits: std::mem::take(&mut self.anon_inits),
            private_fields: Vec::new(),
            enclosing_class: None,
            outer_type_params,
            span,
        });
        Expr {
            kind: ExprKind::NewObject { class_name: name, args, type_args: Vec::new() },
            span,
        }
    }

    fn parse_anon_body(&mut self) -> Option<(Vec<FieldDecl>, Vec<MethodDecl>)> {
        let class_len = std::mem::replace(&mut self.class_scope_len, self.type_scope.len());
        let visible = (self.visible_from, self.class_visible_from);
        self.class_visible_from = self.visible_from;
        let body = self.with_jumps(JumpContext::default(), Self::parse_anon_members);
        (self.visible_from, self.class_visible_from) = visible;
        self.type_scope.truncate(self.class_scope_len);
        self.class_scope_len = class_len;
        body
    }

    /// `new ArrayList<>() {{ add(1); }}` と、`removeEldestEntry` だけを上書きした `LinkedHashMap`。
    /// 普通のコレクションを作り、中に書かれた処理をする式に置き換える
    fn parse_collection_body(&mut self, base: TypeAnn, mut args: Vec<TypeAnn>, created: Expr) -> Option<Expr> {
        const METHODS: [&str; 22] = [
            "add", "addAll", "addFirst", "addLast", "push", "offer", "put", "putAll", "putIfAbsent", "merge", "remove",
            "removeIf", "get", "getOrDefault", "set", "size", "isEmpty", "contains", "containsKey", "clear", "sort",
            "forEach",
        ];
        let start = created.span;
        let name = format!("__collection{}", self.pos);
        let outer_args = std::mem::take(&mut self.declared_args);
        if args.is_empty() {
            args = outer_args.clone();
        }
        // 中の `add(1)` を、作ったコレクションの `add(1)` にする
        let (mut i, mut depth) = (self.pos, 0);
        while i < self.tokens.len() {
            match &self.tokens[i].kind {
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => depth -= 1,
                TokenKind::RParen
                    if (1..3).all(|k| self.tokens.get(i + k).is_some_and(|t| t.kind == TokenKind::LBrace)) =>
                {
                    // 入れ子の `{{ }}` は、それを読むときに置き換える
                    let mut inner = 0;
                    i += 1;
                    while i < self.tokens.len() {
                        match self.tokens[i].kind {
                            TokenKind::LBrace => inner += 1,
                            TokenKind::RBrace => inner -= 1,
                            _ => {}
                        }
                        if inner == 0 {
                            break;
                        }
                        i += 1;
                    }
                }
                TokenKind::Ident(called)
                    if METHODS.contains(&called.as_str())
                        && self.tokens.get(i + 1).is_some_and(|t| t.kind == TokenKind::LParen)
                        && !matches!(self.tokens[i - 1].kind, TokenKind::Dot | TokenKind::KwNew) =>
                {
                    let span = self.tokens[i].span;
                    self.tokens.insert(i, Token { kind: TokenKind::Dot, span });
                    self.tokens.insert(i, Token { kind: TokenKind::Ident(name.clone()), span });
                    i += 2;
                }
                _ => {}
            }
            if depth == 0 {
                break;
            }
            i += 1;
        }

        let stmt = |kind| Stmt { kind, span: start };
        let this = || Expr { kind: ExprKind::Ident(name.clone()), span: start };
        let ty = if args.is_empty() {
            TypeRef::scalar(TypeAnn::Var)
        } else {
            TypeRef { base: base.clone(), dims: 0, type_args: args }
        };
        let mut body = vec![stmt(StmtKind::VarDecl { is_final: true, ty, name: name.clone(), init: Some(created) })];
        self.advance(); // '{'
        while !self.is_eof() && self.peek_kind() != &TokenKind::RBrace {
            if self.peek_kind() == &TokenKind::LBrace {
                body.push(stmt(StmtKind::Block(self.parse_initializer(0)?.body)));
                continue;
            }
            let member = self.current_span();
            let mods = self.parse_modifiers();
            let ty = self.parse_type_ref()?;
            let (method, span) = self.expect_ident("メンバー名")?;
            if method != "removeEldestEntry" || self.peek_kind() != &TokenKind::LParen || base != TypeAnn::Map {
                self.error(
                    "コレクションの匿名クラスで上書きできるのは、LinkedHashMap の removeEldestEntry だけです。ArrayList などを継承した、名前のあるクラスにしてください",
                    member.merge(span),
                );
                // エラーが続かないように、本体の終わりまで読み飛ばす
                let mut depth = 1;
                while !self.is_eof() && depth > 0 {
                    match self.peek_kind() {
                        TokenKind::LBrace => depth += 1,
                        TokenKind::RBrace => depth -= 1,
                        _ => {}
                    }
                    self.advance();
                }
                return Some(Expr { kind: ExprKind::NullLit, span: start });
            }
            let method = self.parse_method_rest(ty, method, span, false, mods.is_override, false)?;
            let rule = Expr {
                kind: ExprKind::Lambda {
                    is_class: true,
                    params: method.params.into_iter().map(|p| p.name).collect(),
                    param_types: vec![None],
                    body: LambdaBody::Block(method.body),
                },
                span,
            };
            let call = ExprKind::MethodCall {
                target: Some(Box::new(this())),
                name: "__removeEldestWhen".to_string(),
                args: vec![rule],
            };
            body.push(stmt(StmtKind::ExprStmt(Expr { kind: call, span })));
        }
        self.expect(&TokenKind::RBrace, "'}'");
        self.declared_args = outer_args;
        body.push(stmt(StmtKind::Yield(this())));
        let arm = SwitchExprArm { labels: vec![SwitchLabel::Default], body: SwitchExprBody::Block(body), span: start };
        let selector = Box::new(Expr { kind: ExprKind::IntLit(0), span: start });
        Some(Expr { kind: ExprKind::SwitchExpr { selector, arms: vec![arm] }, span: start.merge(self.prev_span()) })
    }

    fn parse_anon_members(&mut self) -> Option<(Vec<FieldDecl>, Vec<MethodDecl>)> {
        self.expect(&TokenKind::LBrace, "'{'");
        let mut fields = Vec::new();
        let mut methods = Vec::new();
        let mut inits = Vec::new();
        while self.has_more_members() {
            let start_pos = self.pos;
            let mods = self.consume_modifiers_and_annotations();
            if self.peek_kind() == &TokenKind::Lt || self.is_type_start() {
                let mstart = self.current_span();
                let m_tp = if self.peek_kind() == &TokenKind::Lt {
                    self.parse_type_param_list()
                } else {
                    Vec::new()
                };
                if let Some(ty) = self.parse_type_ref() {
                    if let Some((mname, mspan)) = self.expect_ident("メンバー名") {
                        if self.peek_kind() == &TokenKind::LParen {
                            if let Some(mut m) = self.parse_method_rest(
                                ty,
                                mname,
                                mstart.merge(mspan),
                                mods.is_static,
                                mods.is_override,
                                false,
                            ) {
                                m.type_params = m_tp;
                                m.access = mods.access();
                                methods.push(m);
                            }
                        } else {
                            let span = mstart.merge(mspan);
                            self.parse_field_rest(ty, mname, span, mods.is_static, mods.is_final, &mut fields);
                        }
                    }
                }
            } else if self.peek_kind() == &TokenKind::LBrace && !mods.is_static {
                inits.extend(self.parse_initializer(fields.len()));
            } else {
                self.advance();
            }
            if self.pos == start_pos && !self.is_eof() {
                self.advance();
            }
        }
        self.expect(&TokenKind::RBrace, "'}'");
        self.anon_inits = inits;
        Some((fields, methods))
    }

    fn is_lambda_start(&self) -> bool {
        if matches!(self.peek_kind(), TokenKind::Ident(_))
            && self.peek_kind_at(1) == &TokenKind::Arrow
        {
            return true;
        }
        if self.peek_kind() == &TokenKind::LParen {
            let mut depth = 0usize;
            let mut k = 0usize;
            while k < 32 {
                match self.peek_kind_at(k) {
                    TokenKind::LParen => depth += 1,
                    TokenKind::RParen => {
                        depth -= 1;
                        if depth == 0 {
                            return self.peek_kind_at(k + 1) == &TokenKind::Arrow;
                        }
                    }
                    TokenKind::Eof | TokenKind::Semicolon | TokenKind::LBrace => return false,
                    _ => {}
                }
                k += 1;
            }
        }
        false
    }

    fn parse_lambda(&mut self) -> Option<Expr> {
        let start = self.current_span();
        let mut params = Vec::new();
        let mut param_types: Vec<Option<TypeRef>> = Vec::new();
        let mut has_type = Vec::new();
        if matches!(self.peek_kind(), TokenKind::Ident(_)) {
            let (name, _) = self.expect_ident("ラムダ引数名")?;
            params.push(name);
            param_types.push(None);
        } else {
            self.expect(&TokenKind::LParen, "'('");
            if self.peek_kind() != &TokenKind::RParen {
                loop {
                    // Support both `(a, b)` and `(int a, String b)`
                    if self.peek_kind() == &TokenKind::KwFinal {
                        self.advance();
                    }
                    let is_typed =
                        self.is_type_start() && !matches!(self.peek_kind_at(1), TokenKind::Comma | TokenKind::RParen);
                    has_type.push((is_typed, self.peek_kind() == &TokenKind::KwVar));
                    let explicit_ty = if is_typed {
                        Some(self.parse_type_ref()?).filter(|ty| ty.base != TypeAnn::Var)
                    } else {
                        None
                    };
                    let (name, _) = self.expect_ident("ラムダ引数名")?;
                    params.push(name);
                    param_types.push(explicit_ty);
                    if self.peek_kind() == &TokenKind::Comma {
                        self.advance();
                    } else {
                        break;
                    }
                }
            }
            self.expect(&TokenKind::RParen, "')'");
        }
        self.expect(&TokenKind::Arrow, "'->'");
        if has_type.windows(2).any(|w| w[0] != w[1]) {
            self.error("ラムダ式の引数の型は、すべてに書くか、すべて var にするか、すべて省いてください", start);
        }
        let body = self.with_jumps(JumpContext::default(), |p| {
            if p.peek_kind() == &TokenKind::LBrace {
                p.parse_block_stmts().map(LambdaBody::Block)
            } else {
                p.parse_expr().map(|expr| LambdaBody::Expr(Box::new(expr)))
            }
        })?;
        let end = self.prev_span();
        Some(Expr {
            kind: ExprKind::Lambda { params, param_types, is_class: false, body },
            span: start.merge(end),
        })
    }

    fn parse_switch_case_labels(&mut self) -> Option<Vec<SwitchLabel>> {
        self.advance(); // 'case'
        if let Some(pat) = self.try_parse_type_pattern() {
            return Some(vec![pat]);
        }
        let mut ls = Vec::new();
        loop {
            if self.peek_kind() == &TokenKind::KwDefault {
                self.advance();
                ls.push(SwitchLabel::Default);
            } else {
                ls.push(SwitchLabel::Expr(self.parse_ternary()?));
            }
            if self.peek_kind() == &TokenKind::Comma {
                self.advance();
            } else {
                break;
            }
        }
        Some(ls)
    }

    fn parse_record_pattern_components(&mut self) -> Option<Vec<Pattern>> {
        self.expect(&TokenKind::LParen, "'('");
        let mut comps = Vec::new();
        if self.peek_kind() != &TokenKind::RParen {
            loop {
                comps.push(self.parse_pattern()?);
                if self.peek_kind() == &TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        self.expect(&TokenKind::RParen, "')'");
        Some(comps)
    }

    fn parse_pattern(&mut self) -> Option<Pattern> {
        if self.peek_kind() == &TokenKind::KwFinal {
            self.advance();
        }
        if matches!(self.peek_kind(), TokenKind::Ident(s) if s == "_") {
            self.advance();
            return Some(Pattern::Binding {
                ty: None,
                var_name: "_".to_string(),
            });
        }
        let ty = self.parse_type_ref()?;
        if self.peek_kind() == &TokenKind::LParen {
            let components = self.parse_record_pattern_components()?;
            return Some(Pattern::Record {
                record_ty: ty,
                components,
            });
        }
        let (var_name, _) = self.expect_ident("パターン変数名")?;
        Some(Pattern::Binding {
            ty: Some(ty),
            var_name,
        })
    }

    fn try_parse_type_pattern(&mut self) -> Option<SwitchLabel> {
        let saved_pos = self.pos;
        let saved_diag = self.diagnostics.len();
        if self.peek_kind() == &TokenKind::KwFinal {
            self.advance();
        }
        if let Some(ty) = self.parse_type_ref() {
            // Record deconstruction pattern: `case Point(int x, int y) [when guard]`
            if self.peek_kind() == &TokenKind::LParen {
                if let Some(components) = self.parse_record_pattern_components() {
                    let next_is_valid = matches!(
                        self.peek_kind(),
                        TokenKind::Arrow | TokenKind::Colon
                    ) || matches!(self.peek_kind(), TokenKind::Ident(s) if s == "when");
                    if next_is_valid {
                        let guard = if matches!(self.peek_kind(), TokenKind::Ident(s) if s == "when") {
                            self.advance();
                            Some(self.parse_ternary()?)
                        } else {
                            None
                        };
                        return Some(SwitchLabel::RecordPattern {
                            pattern: Pattern::Record {
                                record_ty: ty,
                                components,
                            },
                            guard,
                        });
                    }
                }
            } else if let TokenKind::Ident(var_name) = self.peek_kind().clone() {
                if var_name != "when" {
                    self.advance();
                    let next_is_valid = matches!(
                        self.peek_kind(),
                        TokenKind::Arrow | TokenKind::Colon
                    ) || matches!(self.peek_kind(), TokenKind::Ident(s) if s == "when");
                    if next_is_valid {
                        let guard = if matches!(self.peek_kind(), TokenKind::Ident(s) if s == "when") {
                            self.advance();
                            Some(self.parse_ternary()?)
                        } else {
                            None
                        };
                        return Some(SwitchLabel::TypePattern {
                            ty,
                            var_name,
                            guard,
                        });
                    }
                }
            }
        }
        self.pos = saved_pos;
        self.diagnostics.truncate(saved_diag);
        None
    }

    fn parse_switch_expr(&mut self, start: Span) -> Option<Expr> {
        let jumps = JumpContext { no_return: Some("switch 式"), in_switch_expr: true };
        self.with_jumps(jumps, |p| p.parse_switch_expr_body(start))
    }

    /// `->` と `:` は、1つの switch の中で混ぜて書けない
    fn check_case_style(&mut self, style: &mut Option<bool>) {
        let is_arrow = self.peek_kind() == &TokenKind::Arrow;
        if *style.get_or_insert(is_arrow) != is_arrow {
            self.error("1つの switch の中で '->' と ':' を混ぜて書くことはできません", self.current_span());
        }
    }

    fn parse_switch_expr_body(&mut self, start: Span) -> Option<Expr> {
        self.expect(&TokenKind::LParen, "'('");
        let selector = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "')'");
        if !self.expect(&TokenKind::LBrace, "'{'") {
            return None;
        }
        let mut arms: Vec<SwitchExprArm> = Vec::new();
        let mut has_colon_arms = false;
        let mut style = None;
        while !self.is_eof() && self.peek_kind() != &TokenKind::RBrace {
            let arm_start = self.current_span();
            let labels = match self.peek_kind() {
                TokenKind::KwCase => self.parse_switch_case_labels()?,
                TokenKind::KwDefault => {
                    self.advance();
                    vec![SwitchLabel::Default]
                }
                _ => {
                    self.error("switch 式の中には 'case' または 'default' が必要です", arm_start);
                    self.advance();
                    continue;
                }
            };
            self.check_case_style(&mut style);
            if self.peek_kind() == &TokenKind::Colon {
                self.advance();
                let mut stmts = Vec::new();
                while !self.is_eof()
                    && !matches!(self.peek_kind(), TokenKind::KwCase | TokenKind::KwDefault | TokenKind::RBrace)
                {
                    let prev_pos = self.pos;
                    match self.parse_stmt() {
                        Some(s) => stmts.push(s),
                        None => self.synchronize_stmt(),
                    }
                    if self.pos == prev_pos {
                        self.advance();
                    }
                }
                arms.push(SwitchExprArm {
                    labels,
                    body: SwitchExprBody::Block(stmts),
                    span: arm_start,
                });
                has_colon_arms = true;
                continue;
            }
            self.expect(&TokenKind::Arrow, "'->'");
            let body = if self.peek_kind() == &TokenKind::LBrace {
                let stmts = self.parse_block_stmts()?;
                SwitchExprBody::Block(stmts)
            } else if self.peek_kind() == &TokenKind::KwThrow {
                let tstart = self.current_span();
                self.advance();
                let expr = self.parse_expr()?;
                let tend = expr.span;
                self.expect(&TokenKind::Semicolon, "';'");
                SwitchExprBody::Block(vec![Stmt {
                    kind: StmtKind::Throw(expr),
                    span: tstart.merge(tend),
                }])
            } else {
                let expr = self.parse_expr()?;
                self.expect(&TokenKind::Semicolon, "';'");
                SwitchExprBody::Expr(expr)
            };
            arms.push(SwitchExprArm {
                labels,
                body,
                span: arm_start,
            });
        }
        let end = self.current_span();
        self.expect(&TokenKind::RBrace, "'}'");
        if has_colon_arms {
            join_fallthrough(&mut arms);
        }
        Some(Expr {
            kind: ExprKind::SwitchExpr {
                selector: Box::new(selector),
                arms,
            },
            span: start.merge(end),
        })
    }

    fn parse_throws_clause(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        if self.peek_kind() == &TokenKind::KwThrows {
            self.advance();
            loop {
                if let TokenKind::Ident(mut name) = self.peek_kind().clone() {
                    self.advance();
                    while self.peek_kind() == &TokenKind::Dot {
                        self.advance();
                        if let TokenKind::Ident(seg) = self.peek_kind().clone() {
                            name = seg;
                            self.advance();
                        } else {
                            break;
                        }
                    }
                    out.push(name);
                } else {
                    break;
                }
                if self.peek_kind() == &TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        out
    }

    fn is_primitive_cast(&self) -> bool {
        match self.peek_kind_at(1) {
            TokenKind::KwInt
            | TokenKind::KwLong
            | TokenKind::KwShort
            | TokenKind::KwByte
            | TokenKind::KwDouble
            | TokenKind::KwFloat
            | TokenKind::KwChar
            | TokenKind::KwBoolean => {
                let mut k = 2usize;
                while self.peek_kind_at(k) == &TokenKind::LBracket && self.peek_kind_at(k + 1) == &TokenKind::RBracket {
                    k += 2;
                }
                self.peek_kind_at(k) == &TokenKind::RParen
            }
            TokenKind::Ident(_) => {
                // Support `(Type) expr` and `(Type<...>) expr`
                let mut k = 2usize;
                // `(Map.Entry<String, Integer>) o`
                while self.peek_kind_at(k) == &TokenKind::Dot && matches!(self.peek_kind_at(k + 1), TokenKind::Ident(_)) {
                    k += 2;
                }
                if self.peek_kind_at(k) == &TokenKind::Lt {
                    let mut depth = 0usize;
                    while k < 32 {
                        match self.peek_kind_at(k) {
                            TokenKind::Lt => depth += 1,
                            TokenKind::Gt => {
                                depth -= 1;
                                if depth == 0 {
                                    k += 1;
                                    break;
                                }
                            }
                            TokenKind::Eof | TokenKind::Semicolon | TokenKind::LBrace => return false,
                            _ => {}
                        }
                        k += 1;
                    }
                    if depth != 0 {
                        return false;
                    }
                }
                while self.peek_kind_at(k) == &TokenKind::LBracket && self.peek_kind_at(k + 1) == &TokenKind::RBracket {
                    k += 2;
                }
                if self.peek_kind_at(k) != &TokenKind::RParen {
                    return false;
                }
                // Reference cast `(Type) expr`: next token after `)` must start a unary/primary expression
                matches!(
                    self.peek_kind_at(k + 1),
                    TokenKind::Ident(_)
                        | TokenKind::LParen
                        | TokenKind::KwThis
                        | TokenKind::KwSuper
                        | TokenKind::KwSwitch
                        | TokenKind::KwNew
                        | TokenKind::KwNull
                        | TokenKind::StringLit(_)
                        | TokenKind::IntLit(_)
                        | TokenKind::DoubleLit(_)
                        | TokenKind::LongLit(_)
                        | TokenKind::FloatLit(_)
                        | TokenKind::CharLit(_)
                        | TokenKind::Bang
                        | TokenKind::Tilde
                        | TokenKind::KwTrue
                        | TokenKind::KwFalse
                )
            }
            _ => false,
        }
    }

    fn is_type_start(&self) -> bool {
        match self.peek_kind() {
            TokenKind::KwInt
            | TokenKind::KwLong
            | TokenKind::KwShort
            | TokenKind::KwByte
            | TokenKind::KwDouble
            | TokenKind::KwFloat
            | TokenKind::KwChar
            | TokenKind::KwBoolean
            | TokenKind::KwVoid
            | TokenKind::KwVar
            | TokenKind::Ident(_) => true,
            _ => false,
        }
    }

    fn is_var_decl_start(&self) -> bool {
        match self.peek_kind() {
            TokenKind::KwFinal
            | TokenKind::KwInt
            | TokenKind::KwLong
            | TokenKind::KwShort
            | TokenKind::KwByte
            | TokenKind::KwDouble
            | TokenKind::KwFloat
            | TokenKind::KwChar
            | TokenKind::KwBoolean
            | TokenKind::KwVar => true,
            TokenKind::Ident(_) => {
                // `Type x`, `List<T> x`, `Type[] x`, `java.util.Map<String, Integer> x`
                let mut k = 1usize;
                while matches!(self.peek_kind_at(k), TokenKind::Dot)
                    && matches!(self.peek_kind_at(k + 1), TokenKind::Ident(_))
                {
                    k += 2;
                }
                match self.peek_kind_at(k) {
                    TokenKind::Ident(_) => true,
                    TokenKind::Lt => {
                        // Look ahead past `<T>` or `<K, V>` for an identifier (disambiguate from `a < b`)
                        let mut depth = 0usize;
                        let mut found = false;
                        while k < 32 {
                            match self.peek_kind_at(k) {
                                TokenKind::Lt => depth += 1,
                                TokenKind::Gt => {
                                    depth -= 1;
                                    if depth == 0 {
                                        let mut after = k + 1;
                                        while matches!(self.peek_kind_at(after), TokenKind::LBracket)
                                            && matches!(self.peek_kind_at(after + 1), TokenKind::RBracket)
                                        {
                                            after += 2;
                                        }
                                        found = matches!(self.peek_kind_at(after), TokenKind::Ident(_));
                                        break;
                                    }
                                }
                                TokenKind::Eof | TokenKind::Semicolon | TokenKind::LBrace => break,
                                _ => {}
                            }
                            k += 1;
                        }
                        found
                    }
                    TokenKind::LBracket => {
                        // `Type[] x` (not `arr[0] = 1`)
                        matches!(self.peek_kind_at(k + 1), TokenKind::RBracket)
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn parse_type_param_list(&mut self) -> Vec<(String, Option<String>)> {
        let params = self.parse_type_params();
        self.type_scope.extend(params.iter().cloned());
        params
    }

    /// クラスの宣言を読む間だけ、その型パラメータを有効にする
    fn in_class_scope<T>(&mut self, parse: impl FnOnce(&mut Self) -> T) -> T {
        let (depth, class_len) = (self.type_scope.len(), self.class_scope_len);
        let visible = (self.visible_from, self.class_visible_from);
        self.class_scope_len = usize::MAX;
        self.class_visible_from = self.visible_from;
        let result = self.with_jumps(JumpContext::default(), parse);
        (self.visible_from, self.class_visible_from) = visible;
        self.type_scope.truncate(depth);
        self.class_scope_len = class_len;
        result
    }

    /// 型パラメータの上限として使う型。自作の型を含む2つ以上の上限には、それらを継承した型を作る
    fn type_param_bound(&mut self, bounds: Vec<(String, Span)>) -> Option<String> {
        let span = bounds.first()?.1;
        let mut names: Vec<String> = bounds.into_iter().map(|(name, _)| name).collect();
        let is_user = |n: &String| self.user_defined_types.contains(n);
        if names.len() < 2 || !names.iter().any(is_user) {
            return Some(names.swap_remove(0));
        }
        names.retain(|n| is_user(n) || n == "Comparable");
        if names.len() == 1 {
            return names.pop();
        }
        let first = names.iter().position(is_user)?;
        let name = names.join(INTERSECTION);
        if !self.intersections.iter().any(|c| c.name == name) {
            let super_class = names.remove(first);
            self.intersections.push(ClassDecl {
                name: name.clone(),
                type_params: Vec::new(),
                super_class: Some(super_class),
                interfaces: names,
                super_args: Vec::new(),
                is_record: false,
                is_enum: false,
                is_interface: false,
                is_abstract: true,
                is_final: false,
                is_static_nested: true,
                is_sealed: false,
                is_non_sealed: true,
                permits: Vec::new(),
                fields: Vec::new(),
                constructors: Vec::new(),
                methods: Vec::new(),
                static_inits: Vec::new(),
                instance_inits: Vec::new(),
                private_fields: Vec::new(),
                enclosing_class: None,
                outer_type_params: Vec::new(),
                span,
            });
        }
        Some(name)
    }

    fn parse_type_params(&mut self) -> Vec<(String, Option<String>)> {
        let mut params = Vec::new();
        if self.peek_kind() != &TokenKind::Lt {
            return params;
        }
        self.advance(); // '<'
        while !self.is_eof() && self.peek_kind() != &TokenKind::Gt {
            if let TokenKind::Ident(tp) = self.peek_kind().clone() {
                self.advance();
                let mut bound = None;
                if self.peek_kind() == &TokenKind::KwExtends {
                    let mut bounds = Vec::new();
                    loop {
                        self.advance(); // 'extends' または '&'
                        let start = self.current_span();
                        let Some(name) = self.parse_supertype_name("上限の型") else { break };
                        self.has_raw_comparable |= name == "Comparable" && self.peek_kind() != &TokenKind::Lt;
                        self.skip_type_args();
                        bounds.push((name, start));
                        if self.peek_kind() != &TokenKind::Amp {
                            break;
                        }
                    }
                    if bounds.len() > 1 {
                        self.multi_bound_params.push(tp.clone());
                    }
                    bound = self.type_param_bound(bounds);
                }
                params.push((tp, bound));
            } else {
                self.advance();
            }
            if self.peek_kind() == &TokenKind::Comma {
                self.advance();
            } else {
                break;
            }
        }
        self.expect(&TokenKind::Gt, "'>'");
        params
    }

    fn skip_type_args(&mut self) {
        if self.peek_kind() != &TokenKind::Lt {
            return;
        }
        let mut depth = 0usize;
        while !self.is_eof() {
            match self.peek_kind() {
                TokenKind::Lt => {
                    depth += 1;
                    self.advance();
                }
                TokenKind::Gt => {
                    depth -= 1;
                    self.advance();
                    if depth == 0 {
                        break;
                    }
                }
                _ => {
                    self.advance();
                }
            }
        }
    }

    /// `extends` / `implements` に書く型の名前。`java.util.Comparator` や `Outer.Inner` では、最後の名前を使う
    fn parse_supertype_name(&mut self, label: &str) -> Option<String> {
        let (mut name, span) = self.expect_ident(label)?;
        if self.peek_kind() != &TokenKind::Dot && stdlib_package_for(&name).is_some() {
            self.unqualified_stdlib_refs.push((name.clone(), span));
        }
        while self.peek_kind() == &TokenKind::Dot {
            self.advance();
            name = self.expect_ident(label)?.0;
        }
        Some(name)
    }

    /// `extends Base<String>` などの型引数があれば、`out` に加える
    fn parse_super_args(&mut self, name: &str, out: &mut Vec<(String, Vec<TypeAnn>)>) {
        if self.peek_kind() != &TokenKind::Lt {
            return;
        }
        self.advance();
        let mut args = Vec::new();
        while let Some(arg) = self.parse_type_arg() {
            args.push(arg.without_lower_bound());
            if self.peek_kind() != &TokenKind::Comma {
                break;
            }
            self.advance();
        }
        self.expect(&TokenKind::Gt, "'>'");
        out.push((name.to_string(), args));
    }

    /// `<` と `>` の間の型引数1つ
    fn parse_type_arg(&mut self) -> Option<TypeAnn> {
        if self.peek_kind() == &TokenKind::Question {
            self.advance();
            self.saw_wildcard = true;
            return match self.peek_kind() {
                TokenKind::KwExtends => {
                    self.advance();
                    Some(self.parse_type_ref()?.into_ann())
                }
                TokenKind::KwSuper => {
                    self.advance();
                    Some(TypeAnn::SuperOf(Box::new(self.parse_type_ref()?.into_ann())))
                }
                _ => Some(TypeAnn::Object),
            };
        }
        let span = self.current_span();
        let arg = self.parse_type_ref()?;
        if arg.dims == 0 && arg.base.is_primitive() {
            self.error(
                "型引数には基本型（int 等）ではなくラッパークラス（Integer 等）を指定してください",
                span,
            );
        }
        Some(arg.into_ann())
    }

    fn parse_type_ref(&mut self) -> Option<TypeRef> {
        let name = self.peek_type_name();
        let ty = self.parse_type_ref_body();
        self.last_type_name = name;
        ty
    }

    /// 型の名前を区別しない変数の、書かれているとおりの型を覚える
    fn note_declared_type(&mut self, name: &str, ty: &TypeRef, span: Span) {
        if ty.dims == 0 && is_alias(name) {
            self.declared_types.push((span, name.to_string()));
        }
    }

    fn parse_type_ref_body(&mut self) -> Option<TypeRef> {
        let base = self.parse_type_ann()?;
        let mut type_args = Vec::new();
        let outer_wildcard = std::mem::replace(&mut self.saw_wildcard, false);
        let mut is_read_only = false;
        if self.peek_kind() == &TokenKind::Lt {
            self.advance(); // '<'
            if self.peek_kind() != &TokenKind::Gt {
                loop {
                    is_read_only |= (type_args.is_empty() || base == TypeAnn::Map)
                        && self.peek_kind() == &TokenKind::Question
                        && self.peek_kind_at(1) != &TokenKind::KwSuper;
                    let arg = self.parse_type_arg()?;
                    type_args.push(if base.is_functional() { arg } else { arg.without_lower_bound() });
                    if self.peek_kind() == &TokenKind::Comma {
                        self.advance();
                    } else {
                        break;
                    }
                }
            } else {
                self.error("'<>' は new の後にだけ書けます。変数の型には List<String> のように中身の型を書いてください", self.current_span());
            }
            self.expect(&TokenKind::Gt, "'>'");
        }
        let mut dims: u8 = 0;
        while self.peek_kind() == &TokenKind::LBracket {
            self.advance();
            self.expect(&TokenKind::RBracket, "']'");
            dims += 1;
        }
        self.type_has_wildcard = self.saw_wildcard;
        self.type_is_read_only = is_read_only && dims == 0;
        self.saw_wildcard |= outer_wildcard;
        Some(TypeRef {
            base,
            dims,
            type_args,
        })
    }

    fn parse_type_ann(&mut self) -> Option<TypeAnn> {
        let tok = self.advance().clone();
        // Handle package-qualified FQN types like `java.util.List`, `java.util.HashMap`, `java.lang.Object`
        let mut was_fqn = false;
        let tok_kind = if let TokenKind::Ident(ref first) = tok.kind {
            if first.chars().next().is_some_and(|c| c.is_ascii_lowercase())
                && self.peek_kind() == &TokenKind::Dot
                && matches!(self.peek_kind_at(1), TokenKind::Ident(_))
            {
                was_fqn = true;
                let mut last = first.clone();
                while self.peek_kind() == &TokenKind::Dot
                    && matches!(self.peek_kind_at(1), TokenKind::Ident(_))
                {
                    // Stop before nested class suffix if we already reached an uppercase class name
                    if last.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                        break;
                    }
                    self.advance(); // '.'
                    if let TokenKind::Ident(seg) = self.advance().kind.clone() {
                        last = seg;
                    }
                }
                TokenKind::Ident(last)
            } else {
                tok.kind
            }
        } else {
            tok.kind
        };
        if !was_fqn {
            if let TokenKind::Ident(ref name) = tok_kind {
                if self.user_defined_types.contains(name) && self.peek_kind() != &TokenKind::Dot {
                    if self.prelude_types.contains(&name.as_str()) && stdlib_package_for(name).is_some() {
                        self.unqualified_stdlib_refs.push((name.clone(), tok.span));
                    }
                    return Some(TypeAnn::Named(name.clone()));
                }
                if stdlib_package_for(name).is_some() {
                    self.unqualified_stdlib_refs.push((name.clone(), tok.span));
                }
            }
        }
        match tok_kind {
            TokenKind::KwInt => Some(TypeAnn::Int),
            TokenKind::KwLong => Some(TypeAnn::Long),
            TokenKind::KwShort => Some(TypeAnn::Short),
            TokenKind::KwByte => Some(TypeAnn::Byte),
            TokenKind::KwDouble => Some(TypeAnn::Double),
            TokenKind::KwFloat => Some(TypeAnn::Float),
            TokenKind::KwChar => Some(TypeAnn::Char),
            TokenKind::KwBoolean => Some(TypeAnn::Boolean),
            TokenKind::KwVoid => Some(TypeAnn::Void),
            TokenKind::KwVar => Some(TypeAnn::Var),
            TokenKind::Ident(ref s) if s == "String" => Some(TypeAnn::String),
            TokenKind::Ident(ref s) if s == "Object" => Some(TypeAnn::Object),
            TokenKind::Ident(ref s) if s == "Integer" => Some(TypeAnn::BoxedInt),
            TokenKind::Ident(ref s) if s == "Long" => Some(TypeAnn::BoxedLong),
            TokenKind::Ident(ref s) if s == "Short" => Some(TypeAnn::BoxedShort),
            TokenKind::Ident(ref s) if s == "Byte" => Some(TypeAnn::BoxedByte),
            TokenKind::Ident(ref s) if s == "Double" => Some(TypeAnn::BoxedDouble),
            TokenKind::Ident(ref s) if s == "Float" => Some(TypeAnn::BoxedFloat),
            TokenKind::Ident(ref s) if s == "Character" => Some(TypeAnn::BoxedChar),
            TokenKind::Ident(ref s) if s == "Boolean" => Some(TypeAnn::BoxedBoolean),
            TokenKind::Ident(ref s)
                if matches!(
                    s.as_str(),
                    "List" | "ArrayList" | "LinkedList" | "Queue" | "Deque" | "ArrayDeque" | "Stack" | "Vector" | "Iterable"
                ) =>
            {
                Some(TypeAnn::List)
            }
            TokenKind::Ident(ref s) if s == "Collection" || s == "SequencedCollection" => Some(TypeAnn::Collection),
            TokenKind::Ident(ref s) if s == "Set" || s == "HashSet" || s == "LinkedHashSet" || s == "TreeSet" || s == "EnumSet" || s == "SortedSet" || s == "NavigableSet" || s == "SequencedSet" => Some(TypeAnn::Set),
            TokenKind::Ident(ref s) if s == "Map" && self.peek_kind() == &TokenKind::Dot && matches!(self.peek_kind_at(1), TokenKind::Ident(inner) if inner == "Entry") => {
                self.advance(); // '.'
                self.advance(); // 'Entry'
                Some(TypeAnn::Named("Map.Entry".to_string()))
            }
            TokenKind::Ident(ref s) if s == "Map" || s == "HashMap" || s == "ConcurrentHashMap" || s == "ConcurrentMap" || s == "Hashtable" || s == "LinkedHashMap" || s == "TreeMap" || s == "EnumMap" || s == "SortedMap" || s == "NavigableMap" || s == "SequencedMap" => Some(TypeAnn::Map),
            TokenKind::Ident(ref s) if s == "Optional" => Some(TypeAnn::Optional),
            TokenKind::Ident(ref s) if s == "Stream" || s == "IntStream" || s == "LongStream" || s == "DoubleStream" => Some(TypeAnn::Stream),
            // スレッドがないので、`StringBuffer` は `StringBuilder` と同じものとして扱う
            TokenKind::Ident(ref s) if s == "StringBuffer" && self.user_defined_types.contains(s) => Some(TypeAnn::Named(s.clone())),
            TokenKind::Ident(ref s) if s == "StringBuilder" || s == "StringBuffer" => Some(TypeAnn::StringBuilder),
            TokenKind::Ident(ref s) if s == "Predicate" => Some(TypeAnn::Predicate),
            TokenKind::Ident(ref s) if s == "Function" => Some(TypeAnn::Function),
            TokenKind::Ident(ref s) if s == "BiFunction" => Some(TypeAnn::BiFunction),
            TokenKind::Ident(ref s) if s == "UnaryOperator" => Some(TypeAnn::UnaryOperator),
            TokenKind::Ident(ref s) if s == "BinaryOperator" => Some(TypeAnn::BinaryOperator),
            TokenKind::Ident(ref s) if s == "Consumer" => Some(TypeAnn::Consumer),
            TokenKind::Ident(ref s) if s == "Supplier" || s == "Callable" => Some(TypeAnn::Supplier),
            TokenKind::Ident(ref s) if s == "Comparator" => Some(TypeAnn::Comparator),
            TokenKind::Ident(ref s) if s == "Runnable" => Some(TypeAnn::Runnable),
            TokenKind::Ident(mut s) => {
                // Qualified nested type name: `Outer.Inner` -> `Inner` (keep `Base64.Encoder` etc.)
                while self.peek_kind() == &TokenKind::Dot
                    && matches!(self.peek_kind_at(1), TokenKind::Ident(_))
                {
                    self.advance(); // '.'
                    if let TokenKind::Ident(inner) = self.advance().kind.clone() {
                        if s == "Base64" && (inner == "Encoder" || inner == "Decoder") {
                            s = format!("Base64.{}", inner);
                        } else {
                            s = inner;
                        }
                    }
                }
                Some(TypeAnn::Named(s))
            }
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
            TokenKind::KwRecord => {
                self.advance();
                Some(("record".to_string(), tok.span))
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
            let span = if *expected == TokenKind::Semicolon
                || (*expected == TokenKind::RBrace && self.is_eof())
            {
                self.prev_span()
            } else {
                self.current_span()
            };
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

/// `removeEldestEntry` をオーバーライドしたクラスで、中身の Map に規則を教えるメソッド
fn eldest_rule_body() -> Vec<Stmt> {
    let source = "{
        this.__backing.__removeEldestWhen(e -> this.removeEldestEntry(e));
        return true;
    }";
    let tokens = crate::lexer::Lexer::new(source).tokenize().unwrap_or_default();
    Parser::new(tokens).parse_block_stmts().unwrap_or_default()
}

/// 中身 `body` を実行したあとに、リソース `name` を閉じる文。
/// 中身と `close()` の両方で例外が起きたら、`close()` の例外は `addSuppressed` で記録する。
fn closing_try(body: Vec<Stmt>, name: &str, span: Span, id: &str) -> Vec<Stmt> {
    let source = format!(
        "{{
            Throwable __primary{id} = null;
            try {{ }} catch (Throwable __t{id}) {{
                __primary{id} = __t{id};
                throw __t{id};
            }} finally {{
                if ({name} != null) {{
                    if (__primary{id} != null) {{
                        try {{ {name}.close(); }} catch (Throwable __s{id}) {{ __primary{id}.addSuppressed(__s{id}); }}
                    }} else {{
                        {name}.close();
                    }}
                }}
            }}
        }}"
    );
    let mut tokens = crate::lexer::Lexer::new(&source).tokenize().unwrap_or_default();
    for token in &mut tokens {
        token.span = span;
    }
    let mut stmts = Parser::new(tokens).parse_block_stmts().unwrap_or_default();
    for stmt in &mut stmts {
        if let StmtKind::TryCatch { try_body, .. } = &mut stmt.kind {
            *try_body = body;
            break;
        }
    }
    stmts
}

/// `List` や `Function` などと同じ型として扱う、標準ライブラリの型の名前か
pub(crate) fn is_alias(name: &str) -> bool {
    const FUNCTIONS: [&str; 5] = ["Operator", "Function", "Predicate", "Supplier", "Consumer"];
    matches!(
        name,
        "ArrayList" | "LinkedList" | "Vector" | "Stack" | "Deque" | "Queue" | "ArrayDeque" | "PriorityQueue" | "Iterable"
            | "HashMap" | "LinkedHashMap" | "TreeMap" | "SortedMap" | "NavigableMap" | "HashSet" | "LinkedHashSet"
            | "TreeSet" | "SortedSet" | "NavigableSet" | "SequencedMap" | "StringBuffer"
    ) || FUNCTIONS.iter().any(|suffix| name.len() > suffix.len() && name.ends_with(suffix))
}

/// `<>` を使った匿名クラスには、オーバーライドするメソッドと private なメソッドしか書けない（JLS 15.9.5）
fn require_overrides(is_diamond: bool, methods: &mut [MethodDecl]) {
    for m in methods.iter_mut().filter(|m| is_diamond && m.access != Access::Private && !m.is_static) {
        m.is_override = true;
    }
}

/// 型の宣言の中身を順に見て、`private` な入れ子の型を外側のクラスの外から使っている場所を探す。
/// 入れ子の型は名前だけで区別しているので、構文解析のあとでは調べられない
#[derive(Default)]
pub struct PrivateTypes {
    /// （一番外側の型, すぐ外側の型, 名前）
    declared: Vec<(String, String, String)>,
    /// `Outer.In` と書かれた場所（ファイル, 書かれた場所の一番外側の型, `Outer`, `In`, 位置）
    used: Vec<(usize, String, String, String, Span)>,
}

impl PrivateTypes {
    pub fn add_file(&mut self, file: usize, tokens: &[Token]) {
        // 開いている `{` ごとの、型の名前（型の本体でなければ `None`）
        let mut blocks: Vec<Option<String>> = Vec::new();
        let mut pending: Option<String> = None;
        for (i, token) in tokens.iter().enumerate() {
            let after_dot = i > 0 && tokens[i - 1].kind == TokenKind::Dot;
            match &token.kind {
                TokenKind::KwClass | TokenKind::KwInterface | TokenKind::KwEnum | TokenKind::KwRecord if !after_dot => {
                    let Some(TokenKind::Ident(name)) = tokens.get(i + 1).map(|t| &t.kind) else { continue };
                    let modifiers = tokens[..i].iter().rev().take_while(|t| is_modifier(&t.kind));
                    let mut outer = blocks.iter().flatten();
                    if let Some(host) = outer.next().filter(|_| modifiers.clone().any(|t| t.kind == TokenKind::KwPrivate)) {
                        let parent = outer.next_back().unwrap_or(host);
                        self.declared.push((host.clone(), parent.clone(), name.clone()));
                    }
                    pending = Some(name.clone());
                }
                TokenKind::LBrace => blocks.push(pending.take()),
                TokenKind::RBrace => {
                    blocks.pop();
                }
                TokenKind::Ident(name) if after_dot && i > 1 => {
                    if let TokenKind::Ident(outer) = &tokens[i - 2].kind {
                        // 型の `extends` などは、その型の中とみなす
                        let host = blocks.iter().flatten().next().or(pending.as_ref()).cloned().unwrap_or_default();
                        self.used.push((file, host, outer.clone(), name.clone(), token.span));
                    }
                }
                _ => {}
            }
        }
    }

    pub fn merge(&mut self, other: Self) {
        self.declared.extend(other.declared);
        self.used.extend(other.used);
    }

    /// 使えない場所で使っているもの（ファイル, エラー）
    pub fn errors(&self) -> Vec<(usize, Diagnostic)> {
        let check = |(file, host, outer, name, span): &(usize, String, String, String, Span)| {
            let hidden = self.declared.iter().find(|(_, o, n)| o == outer && n == name)?;
            (&hidden.0 != host).then(|| {
                let message = format!("'{outer}.{name}' は private なので、'{}' の外からは使えません", hidden.0);
                (*file, Diagnostic::type_err(message, *span))
            })
        };
        self.used.iter().filter_map(check).collect()
    }
}

/// インターフェースに書いた `boolean equals(Object o);` など。どのクラスも `Object` から受け継いでいる
fn redeclares_object_method(m: &MethodDecl) -> bool {
    m.is_abstract
        && match (m.name.as_str(), m.params.as_slice()) {
            ("equals", [p]) => p.ty == TypeRef::scalar(TypeAnn::Object),
            ("toString" | "hashCode", []) => true,
            _ => false,
        }
}

/// `record`・`sealed`・`permits` は、宣言の中でだけキーワードになる。変数名などに使ったものは、名前にする
fn rename_contextual_keywords(tokens: &mut [Token]) {
    for i in 0..tokens.len() {
        let next = |n: usize| tokens.get(i + n).map(|t| &t.kind);
        let starts_type = |kind: Option<&TokenKind>| {
            kind.is_some_and(|k| is_modifier(k) || matches!(k, TokenKind::KwClass | TokenKind::KwInterface))
        };
        let (name, is_keyword) = match tokens[i].kind {
            TokenKind::KwRecord => {
                let is_header = matches!(next(1), Some(TokenKind::Ident(_)))
                    && matches!(next(2), Some(TokenKind::LParen | TokenKind::Lt));
                ("record", is_header)
            }
            TokenKind::KwSealed => ("sealed", starts_type(next(1))),
            TokenKind::KwPermits => ("permits", matches!(next(1), Some(TokenKind::Ident(_)))),
            _ => continue,
        };
        if !is_keyword {
            tokens[i].kind = TokenKind::Ident(name.to_string());
        }
    }
}

fn is_primitive_keyword(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::KwInt
            | TokenKind::KwLong
            | TokenKind::KwShort
            | TokenKind::KwByte
            | TokenKind::KwDouble
            | TokenKind::KwFloat
            | TokenKind::KwChar
            | TokenKind::KwBoolean
    )
}

/// record のすべての成分を、順に受け取るコンストラクタか
fn is_canonical(ctor: &ConstructorDecl, components: &[Param]) -> bool {
    ctor.params.len() == components.len()
        && ctor.params.iter().zip(components).all(|(p, c)| p.ty.base == c.ty.base && p.ty.dims == c.ty.dims)
}

/// 動作に影響しないアノテーションと `@interface` の宣言を取り除く。
/// `@Override` と `@FunctionalInterface` は、検査に使うので残す。
fn strip_annotations(tokens: Vec<Token>) -> (Vec<Token>, Vec<Diagnostic>) {
    const KNOWN: [&str; 9] = [
        "SuppressWarnings", "Deprecated", "SafeVarargs", "Retention", "Target", "Documented", "Inherited", "Repeatable",
        "Native",
    ];
    let name_at = |i: usize| match tokens.get(i).map(|t| &t.kind) {
        Some(TokenKind::Ident(name)) => Some(name.as_str()),
        _ => None,
    };
    let is = |i: usize, kind: &TokenKind| tokens.get(i).is_some_and(|t| &t.kind == kind);
    // `open` から、対応する `close` の次の位置まで進む
    let skip_group = |mut i: usize, open: &TokenKind, close: &TokenKind| {
        let mut depth = 0usize;
        while i < tokens.len() && tokens[i].kind != TokenKind::Eof {
            if is(i, open) {
                depth += 1;
            } else if is(i, close) {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            i += 1;
        }
        i
    };
    let declared: Vec<&str> = (0..tokens.len())
        .filter(|&i| is(i, &TokenKind::At) && is(i + 1, &TokenKind::KwInterface))
        .filter_map(|i| name_at(i + 2))
        .collect();
    let mut errors = Vec::new();
    let mut kept: Vec<Token> = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        let is_thread_modifier = match name_at(i) {
            Some("transient" | "volatile") => true,
            // Java 17 からは、付けても付けなくても同じ
            Some("strictfp") => {
                let mut end = i + 1;
                while tokens.get(end).is_some_and(|t| is_modifier(&t.kind)) {
                    end += 1;
                }
                let is_type = matches!(
                    tokens.get(end).map(|t| &t.kind),
                    Some(TokenKind::KwClass | TokenKind::KwInterface | TokenKind::KwEnum | TokenKind::KwRecord)
                );
                let start = end;
                while end < tokens.len()
                    && !matches!(
                        tokens[end].kind,
                        TokenKind::LParen | TokenKind::Semicolon | TokenKind::Eq | TokenKind::LBrace | TokenKind::Eof
                    )
                {
                    end += 1;
                }
                let is_method = end > start + 1
                    && is(end, &TokenKind::LParen)
                    && !is(skip_group(end, &TokenKind::LParen, &TokenKind::RParen), &TokenKind::Semicolon);
                if !is_type && !is_method {
                    let message = "strictfp は、クラス・インターフェースと、本体のあるメソッドにだけ付けられます";
                    errors.push(Diagnostic::parse(message, tokens[i].span));
                }
                true
            }
            Some("synchronized") => !is(i + 1, &TokenKind::LParen),
            _ => false,
        };
        if is_thread_modifier {
            // スレッドやシリアライズがないので、付いていなくても同じ
            i += 1;
        } else if !is(i, &TokenKind::At) {
            kept.push(tokens[i].clone());
            i += 1;
        } else if is(i + 1, &TokenKind::KwInterface) {
            while matches!(kept.last().map(|t| &t.kind), Some(TokenKind::KwPublic | TokenKind::KwPrivate | TokenKind::KwStatic)) {
                kept.pop();
            }
            while i < tokens.len() && !is(i, &TokenKind::LBrace) {
                i += 1;
            }
            i = skip_group(i, &TokenKind::LBrace, &TokenKind::RBrace);
        } else {
            let start = i;
            i += 2;
            while is(i, &TokenKind::Dot) && name_at(i + 1).is_some() {
                i += 2;
            }
            let name = name_at(i - 1).unwrap_or_default();
            if matches!(name, "Override" | "FunctionalInterface") {
                kept.extend([tokens[start].clone(), tokens[i - 1].clone()]);
                continue;
            }
            if !KNOWN.contains(&name) && !declared.contains(&name) {
                errors.push(Diagnostic::parse(format!("未定義のアノテーション '@{name}' です"), tokens[start].span));
            }
            if is(i, &TokenKind::LParen) {
                i = skip_group(i, &TokenKind::LParen, &TokenKind::RParen);
            }
        }
    }
    (kept, errors)
}

/// 空のコレクションを作る呼び出しの、結果の型
fn explicit_result_type(owner: &str, method: &str) -> Option<TypeAnn> {
    Some(match (owner, method) {
        ("Optional", "empty" | "of" | "ofNullable") => TypeAnn::Optional,
        ("Stream", "empty" | "of" | "ofNullable" | "iterate" | "generate") => TypeAnn::Stream,
        ("List", "of" | "copyOf") | ("Arrays", "asList") | ("Collections", "emptyList" | "singletonList") => TypeAnn::List,
        ("Set", "of" | "copyOf") | ("Collections", "emptySet" | "singleton") => TypeAnn::Set,
        ("Map", "of" | "copyOf" | "ofEntries") | ("Collections", "emptyMap" | "singletonMap") => TypeAnn::Map,
        _ => return None,
    })
}

/// `expr` を名前の並びとして取り出す。名前で書けない式なら false
fn collect_method_ref_target(expr: &Expr, out: &mut Vec<String>) -> bool {
    match &expr.kind {
        ExprKind::Ident(name) => out.push(name.clone()),
        ExprKind::This => out.push("this".to_string()),
        ExprKind::Super => out.push("super".to_string()),
        ExprKind::FieldAccess { target, name } => {
            let is_named = collect_method_ref_target(target, out);
            out.push(name.clone());
            return is_named;
        }
        _ => return false,
    }
    true
}

pub(crate) fn stdlib_package_for(name: &str) -> Option<&'static str> {
    match name {
        "Scanner"
        | "List"
        | "ArrayList"
        | "LinkedList"
        | "Set"
        | "HashSet"
        | "LinkedHashSet"
        | "TreeSet"
        | "EnumSet"
        | "Map"
        | "HashMap"
        | "LinkedHashMap"
        | "TreeMap"
        | "SortedMap"
        | "NavigableMap"
        | "SortedSet"
        | "SequencedCollection"
        | "SequencedSet"
        | "SequencedMap"
        | "NavigableSet"
        | "EnumMap"
        | "Queue"
        | "Deque"
        | "ArrayDeque"
        | "PriorityQueue"
        | "StringTokenizer"
        | "Stack"
        | "Vector"
        | "Hashtable"
        | "Collection"
        | "Arrays"
        | "Collections"
        | "Objects"
        | "Optional"
        | "Comparator"
        | "Random"
        | "UUID"
        | "StringJoiner"
        | "BitSet"
        | "Base64"
        | "HexFormat"
        | "IntSummaryStatistics"
        | "LongSummaryStatistics"
        | "DoubleSummaryStatistics"
        | "OptionalInt"
        | "OptionalLong"
        | "OptionalDouble"
        | "Iterator"
        | "ListIterator"
        | "NoSuchElementException"
        | "InputMismatchException"
        | "ConcurrentModificationException"
        | "EmptyStackException"
        | "IllegalFormatException"
        | "IllegalFormatConversionException"
        | "MissingFormatArgumentException"
        | "UnknownFormatConversionException"
        | "DuplicateFormatFlagsException"
        | "FormatFlagsConversionMismatchException"
        | "IllegalFormatArgumentIndexException"
        | "IllegalFormatFlagsException"
        | "IllegalFormatPrecisionException"
        | "IllegalFormatWidthException"
        | "MissingFormatWidthException"
        | "TimeZone"
        | "Locale" => Some("java.util"),
        "Stream" | "IntStream" | "LongStream" | "DoubleStream" | "Collectors" => Some("java.util.stream"),
        "Predicate"
        | "Function"
        | "BiFunction"
        | "UnaryOperator"
        | "BinaryOperator"
        | "Consumer"
        | "Supplier" => Some("java.util.function"),
        name if name != "Comparator" && name != "Runnable" && name != "Callable"
            && crate::functional::method_of(name).is_some() =>
        {
            Some("java.util.function")
        }
        "Pattern" | "Matcher" | "MatchResult" | "PatternSyntaxException" => Some("java.util.regex"),
        "BufferedReader"
        | "InputStreamReader"
        | "Reader"
        | "InputStream"
        | "Writer"
        | "OutputStream"
        | "BufferedWriter"
        | "OutputStreamWriter"
        | "PrintStream"
        | "BufferedOutputStream"
        | "StringReader"
        | "StringWriter"
        | "PrintWriter"
        | "ByteArrayInputStream"
        | "ByteArrayOutputStream"
        | "IOException"
        | "FileNotFoundException"
        | "UnsupportedEncodingException"
        | "EOFException"
        | "Closeable"
        | "FileReader"
        | "FileWriter"
        | "FileInputStream"
        | "FileOutputStream"
        | "BufferedInputStream"
        | "DataInputStream"
        | "DataOutputStream"
        | "File"
        | "UncheckedIOException" => Some("java.io"),
        "Files"
        | "Path"
        | "Paths"
        | "OpenOption"
        | "CopyOption"
        | "StandardOpenOption"
        | "StandardCopyOption"
        | "FileSystemException"
        | "NoSuchFileException"
        | "FileAlreadyExistsException"
        | "DirectoryNotEmptyException"
        | "NotDirectoryException" => Some("java.nio.file"),
        "CharacterCodingException" | "MalformedInputException" => Some("java.nio.charset"),
        "ConcurrentHashMap" | "ConcurrentMap" | "Callable" => Some("java.util.concurrent"),
        "MathContext" => Some("java.math"),
        "TemporalAdjuster" | "TemporalAdjusters" | "ChronoUnit" | "ChronoField" | "UnsupportedTemporalTypeException" => Some("java.time.temporal"),
        "ZoneRulesException" => Some("java.time.zone"),
        "AtomicInteger" | "AtomicLong" | "AtomicBoolean" => Some("java.util.concurrent.atomic"),
        "StandardCharsets" | "Charset" => Some("java.nio.charset"),
        "BigDecimal" | "BigInteger" | "RoundingMode" => Some("java.math"),
        "LocalDate"
        | "LocalTime"
        | "LocalDateTime"
        | "Period"
        | "Duration"
        | "Instant"
        | "Year"
        | "YearMonth"
        | "MonthDay"
        | "ZoneId"
        | "ZoneOffset"
        | "ZonedDateTime"
        | "DayOfWeek"
        | "Month"
        | "DateTimeException" => Some("java.time"),
        "DateTimeFormatter" | "DateTimeParseException" | "ResolverStyle" | "TextStyle" | "FormatStyle" => Some("java.time.format"),
        "DecimalFormat" | "NumberFormat" => Some("java.text"),
        _ => None,
    }
}

/// インスタンスメソッドの main を呼び出す、起動用の static メソッド
fn instance_main_launcher(class_name: &str, main: &MethodDecl) -> MethodDecl {
    let span = main.span;
    let expr = |kind| Expr { kind, span };
    MethodDecl {
        body: vec![Stmt {
            kind: StmtKind::ExprStmt(expr(ExprKind::MethodCall {
                target: Some(Box::new(expr(ExprKind::NewObject {
                    class_name: class_name.to_string(),
                    type_args: Vec::new(),
                    args: Vec::new(),
                }))),
                name: "main".to_string(),
                args: main.params.iter().map(|p| expr(ExprKind::Ident(p.name.clone()))).collect(),
            })),
            span,
        }],
        access: Access::Public,
        is_static: true,
        is_override: false,
        ..main.clone()
    }
}

/// 型引数として同じ型か（`Outer.In` と `In` は同じものとみなす）
fn same_type_arg(a: &TypeAnn, b: &TypeAnn) -> bool {
    match (a, b) {
        (TypeAnn::Named(a), TypeAnn::Named(b)) => a.rsplit('.').next() == b.rsplit('.').next(),
        (TypeAnn::Parameterized(a, x), TypeAnn::Parameterized(b, y)) => {
            same_type_arg(a, b) && x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_type_arg(p, q))
        }
        _ => a == b,
    }
}

/// 従来形式（`case 1:`）の switch 式で、次の case へ流れ落ちる分の文をつなげる
fn join_fallthrough(arms: &mut [SwitchExprArm]) {
    for i in (0..arms.len().saturating_sub(1)).rev() {
        let next = match &arms[i + 1].body {
            SwitchExprBody::Block(stmts) => stmts.clone(),
            SwitchExprBody::Expr(_) => continue,
        };
        if let SwitchExprBody::Block(stmts) = &mut arms[i].body {
            if !stmts.last().is_some_and(always_leaves) {
                stmts.extend(next);
            }
        }
    }
}

fn always_leaves(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Yield(_) | StmtKind::Throw(_) => true,
        StmtKind::TryCatch { try_body, catches, finally_body } => {
            let leaves = |body: &[Stmt]| body.last().is_some_and(always_leaves);
            finally_body.as_ref().is_some_and(|f| leaves(f)) || (leaves(try_body) && catches.iter().all(|c| leaves(&c.body)))
        }
        StmtKind::Block(stmts) => stmts.last().is_some_and(always_leaves),
        StmtKind::If { then_branch, else_branch: Some(e), .. } => always_leaves(then_branch) && always_leaves(e),
        _ => false,
    }
}

/// `System.out.printf("%d", 1).println();` を、`System.out.printf("%d", 1);` と `System.out.println();` に分ける
fn split_print_chain(expr: Expr) -> Result<Vec<Expr>, Expr> {
    fn is_stream(e: &Expr) -> bool {
        matches!(&e.kind, ExprKind::FieldAccess { target, name }
            if matches!(name.as_str(), "out" | "err") && matches!(&target.kind, ExprKind::Ident(c) if c == "System"))
    }
    fn stream_of(e: &Expr) -> Option<&Expr> {
        match &e.kind {
            ExprKind::MethodCall { target: Some(target), name, .. } if matches!(name.as_str(), "printf" | "format") => {
                if is_stream(target) { Some(target) } else { stream_of(target) }
            }
            _ => None,
        }
    }
    let stream = match &expr.kind {
        ExprKind::MethodCall { target: Some(target), .. } => stream_of(target).cloned(),
        _ => None,
    };
    let Some(stream) = stream else { return Err(expr) };
    let mut calls = Vec::new();
    let mut rest = expr;
    while let ExprKind::MethodCall { target: Some(target), name, args } = rest.kind {
        let is_last = is_stream(&target);
        calls.push(Expr { kind: ExprKind::MethodCall { target: Some(Box::new(stream.clone())), name, args }, span: rest.span });
        if is_last {
            break;
        }
        rest = *target;
    }
    calls.reverse();
    Ok(calls)
}
