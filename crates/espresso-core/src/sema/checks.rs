//! 宣言や式のうち、javac がエラーにするものの検査
use super::*;

/// クラスの宣言から得た、メソッド1つ分の情報（名前, 解決済みの情報, static か, @Override があるか, 位置）
pub(super) type OwnMethod = (String, ClassMethodInfo, bool, bool, Span);

impl Analyzer {
    /// 継承関係やメンバーの宣言を検査する
    pub(super) fn check_declarations(&mut self, program: &Program, own_methods: &[Vec<OwnMethod>]) {
        for (i, cls) in program.classes.iter().enumerate() {
            let implements_comparable = |c: u16| {
                program.classes.get(c as usize).is_some_and(|d| d.is_enum || d.interfaces.iter().any(|n| n == "Comparable"))
            };
            self.classes[i].is_comparable = self.ancestors(i as u16).into_iter().any(implements_comparable);
            if is_anon_class_name(&cls.name) {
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

    /// `Double d = 1;` のように、別の基本型からラッパー型へは変換できない
    pub(super) fn check_boxing(&mut self, value: &TypedExpr, target: Type, span: Span) {
        fn is_plain(e: &TypedExpr) -> bool {
            match &e.kind {
                TypedExprKind::IntLit(_) | TypedExprKind::LongLit(_) | TypedExprKind::LocalGet(_) => true,
                TypedExprKind::Unary { operand, .. } => is_plain(operand),
                TypedExprKind::Binary { left, right, .. } => is_plain(left) && is_plain(right),
                _ => false,
            }
        }
        let is_widening = value.ty.is_numeric() && matches!(target, Type::Long | Type::Float | Type::Double);
        if is_widening && value.ty != target && is_plain(value) {
            let (from, wrapper) = (self.format_type(value.ty), ElemType::from_type(target));
            let wrapper = wrapper.map_or_else(String::new, |e| e.boxed_display_name());
            self.error(
                format!("{from} 型の値を {wrapper} 型の変数に直接代入することはできません（{target} 型の値が必要です）"),
                span,
            );
        }
    }

    /// `List<Animal>` の引数に `List<Dog>` の変数を渡していないか
    pub(super) fn check_invariance(&mut self, func_id: u16, params: &[Type], args: &[TypedExpr], span: Span) {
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

    /// 仮引数のうち、型引数がワイルドカードでも型パラメータでもない `List<クラス>` を覚えておく
    pub(super) fn note_invariant_params(&mut self, func_id: u16, params: &[Param]) {
        for (i, p) in params.iter().enumerate() {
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

    /// 仮引数を宣言する
    pub(super) fn declare_param(&mut self, p: &Param, ty: Type) -> u16 {
        let slot = self.declare_var(&p.name, ty, p.is_final, true, p.span);
        self.mark_primitive(&p.name, &p.ty);
        slot
    }

    /// `int` などの基本型として宣言した変数に印を付ける
    pub(super) fn mark_primitive(&mut self, name: &str, ty: &TypeRef) {
        if ty.dims == 0 && ty.base.is_primitive() {
            if let Some(v) = self.scopes.last_mut().and_then(|s| s.get_mut(name)) {
                v.is_primitive = true;
            }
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
