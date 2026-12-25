//! 標準ライブラリのメソッドに渡す引数の、個数と型の検査。
//!
//! `signatures.txt` は、Demitasse が扱うメソッドの引数の型を JDK 25 から取り出したもの。
//! `@クラス` の後に、`.static メソッド` か `#インスタンスメソッド` と、`|` で区切ったオーバーロードが並ぶ。
//! 型は `i`（int）などの1文字、`S`（String）、`Q`（CharSequence）、`A`（配列）、`*`（調べない）、
//! `T`（例外）、`R`（そのほかの参照型）、`LocalDate` などのクラス名。`+` は可変長引数。

use super::*;

const SIGNATURES: &str = include_str!("signatures.txt");

/// `LocalDate` の `.of` などの、引数の型の並び
fn overloads(class: &str, method: &str, is_static: bool) -> Option<Vec<Vec<&'static str>>> {
    let mark = if is_static { '.' } else { '#' };
    let mut lines = SIGNATURES.lines().skip_while(|l| l.strip_prefix('@') != Some(class)).skip(1);
    let found = lines.by_ref().take_while(|l| !l.starts_with('@')).find_map(|l| {
        let (name, params) = l.strip_prefix(mark)?.split_once(' ').unwrap_or((&l[1..], ""));
        (name == method).then_some(params)
    })?;
    Some(found.split('|').map(|o| o.split(',').filter(|p| !p.is_empty()).collect()).collect())
}

/// `ty` の値を、`code` の引数に渡せるか。はっきり違うときだけ `false`
fn accepts(code: &str, ty: Type) -> bool {
    let is_primitive = matches!(ty, Type::Int | Type::Long | Type::Float | Type::Double | Type::Char | Type::Boolean);
    if matches!(ty, Type::Any | Type::Object | Type::Error) {
        return true;
    }
    match code {
        "*" => ty != Type::Void,
        "i" | "s" | "b" => matches!(ty, Type::Int | Type::Char),
        "j" => matches!(ty, Type::Int | Type::Char | Type::Long),
        "f" => matches!(ty, Type::Int | Type::Char | Type::Long | Type::Float),
        "d" => matches!(ty, Type::Int | Type::Char | Type::Long | Type::Float | Type::Double),
        "c" => ty == Type::Char,
        "z" => ty == Type::Boolean,
        "T" => matches!(ty, Type::Exception(_) | Type::Class(_) | Type::Null),
        "S" => matches!(ty, Type::String | Type::Null),
        "Q" => matches!(ty, Type::String | Type::StringBuilder | Type::Null | Type::Class(_)),
        "A" => ty.is_array() || ty == Type::Null,
        "R" => !is_primitive && ty != Type::Void,
        _ if matches!(ty, Type::Class(_)) => true,
        class => match ty {
            Type::Builtin(BuiltinClass::ZoneOffset) if class == "ZoneId" => true,
            Type::Builtin(bc) => bc.display_name() == class,
            _ => ty == Type::Null,
        },
    }
}

fn fits(params: &[&str], args: usize, types: Option<&[TypedExpr]>) -> bool {
    let variadic = params.last().and_then(|p| p.strip_prefix('+'));
    let fixed = params.len() - usize::from(variadic.is_some());
    if args < fixed || (variadic.is_none() && args > fixed) {
        return false;
    }
    let Some(types) = types else { return true };
    let is_array = args == fixed + 1 && types[fixed].ty.is_array();
    types.iter().enumerate().all(|(i, a)| match params.get(i).filter(|_| i < fixed) {
        Some(code) => accepts(code, a.ty),
        None => is_array || accepts(variadic.unwrap_or("*"), a.ty),
    })
}

/// 標準ライブラリの static メソッドで、同じ名前のインスタンスメソッドがないもの
pub(super) fn is_static_only(class: &str, method: &str) -> bool {
    overloads(class, method, true).is_some() && overloads(class, method, false).is_none()
}

fn class_of_receiver(ty: Type) -> Option<&'static str> {
    Some(match ty {
        Type::String => "String",
        Type::StringBuilder => "StringBuilder",
        Type::List(_) => "List",
        Type::Set(_) => "Set",
        Type::Map(..) => "Map",
        Type::Optional(_) => "Optional",
        Type::Builtin(bc) => bc.display_name(),
        _ => return None,
    })
}

impl Analyzer {
    /// `new IllegalStateException("a", e)` など、標準の例外に渡す引数の、個数と型を調べる
    pub(super) fn check_exception_args(&mut self, class: &str, args: &[TypedExpr], span: Span) {
        let Some(found) = overloads(class, "new", true) else { return };
        if !found.iter().any(|params| fits(params, args.len(), Some(args))) {
            let shown: Vec<String> = args.iter().map(|a| self.format_type(a.ty)).collect();
            self.error(format!("'{class}' のコンストラクタに渡す引数の個数か型が正しくありません（渡した引数: {}）", shown.join(", ")), span);
        }
    }

    /// `new BigInteger(null)` のように、どのコンストラクタを呼ぶのか決められない `null`
    pub(super) fn check_null_constructor(&mut self, class: &str, args: &[TypedExpr], span: Span) {
        if matches!(class, "BigInteger" | "BigDecimal" | "String") && matches!(args, [only] if only.ty == Type::Null) {
            self.error(format!("null を渡しているため、'{class}' のどのコンストラクタを呼ぶのか決められません（(String) null のように型を書いてください）"), span);
        }
    }

    /// `new ArrayList<>("a")` のように、コレクションでも容量でもない値を渡していないか
    pub(super) fn check_collection_source(&mut self, class: &str, source: Option<&TypedExpr>, span: Span) {
        let Some(source) = source else { return };
        if matches!(source.ty, Type::String | Type::StringBuilder | Type::Boolean | Type::Double | Type::Float | Type::Long)
            || source.ty.is_array()
        {
            let shown = self.format_type(source.ty);
            self.error(format!("'{class}' のコンストラクタに {shown} 型の値は渡せません"), span);
        }
    }

    /// 解析し終わった標準ライブラリの呼び出し `call` の、引数の個数と型を調べる。
    /// 深い入れ子の式でスタックを使いすぎないように、呼び出し元には埋め込まない
    #[inline(never)]
    pub(super) fn check_library_args(&mut self, target: Option<&Expr>, method: &str, args: usize, call: &TypedExpr, span: Span) {
        let Some(target) = target else { return };
        let typed: &[TypedExpr] = match &call.kind {
            TypedExprKind::CallNative { args, .. } | TypedExprKind::CallBuiltin { args, .. } => args,
            _ => &[],
        };
        let class = extract_java_qualified_class(target).filter(|q| {
            !self.class_name_to_id.contains_key(q) && self.lookup_var(q).is_none() && self.lookup_type_param(q).is_none()
        });
        // `Pattern.matches(…)` のように、表にないクラスの static メソッドは調べない
        let is_class = class.as_ref().is_some_and(|q| q.starts_with(|c: char| c.is_ascii_uppercase()));
        let as_static = class.and_then(|q| Some((overloads(&q, method, true)?, q)));
        if is_class && as_static.is_none() {
            return;
        }
        let (overloads, class, types) = match as_static {
            Some((found, q)) => (found, q, (typed.len() == args).then_some(typed)),
            None => {
                let Some(class) = typed.first().and_then(|receiver| class_of_receiver(receiver.ty)) else { return };
                let is_call = matches!(&call.kind, TypedExprKind::CallNative { name, .. } if name.ends_with(&format!("::{method}")))
                    || matches!(call.kind, TypedExprKind::CallBuiltin { .. });
                let Some(found) = overloads(class, method, false).filter(|_| is_call) else { return };
                (found, class.to_string(), (typed.len() == args + 1).then(|| &typed[1..]))
            }
        };
        if overloads.iter().any(|params| fits(params, args, types)) {
            return;
        }
        let shown = match types {
            Some([]) | None => format!("{args}個"),
            Some(types) => types.iter().map(|a| self.format_type(a.ty)).collect::<Vec<_>>().join(", "),
        };
        self.error(format!("'{class}.{method}' に渡す引数の個数か型が正しくありません（渡した引数: {shown}）"), span);
    }
}
