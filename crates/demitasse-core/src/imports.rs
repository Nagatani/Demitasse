//! `import` に書いた、JDK の型やパッケージの名前の検査。
//!
//! `jdk_types.txt` は、JDK 25 で公開されているパッケージの一覧。
//! よく使うパッケージには、公開されている型の名前も並べてある。

const JDK_TYPES: &str = include_str!("jdk_types.txt");

/// よく使うパッケージの型の、static メンバー。`@パッケージ` の後に、`型 メンバー …` が並ぶ。メソッドは `(` で終わる。
/// `*` は、一覧を省いた型
const JDK_STATIC: &str = include_str!("jdk_static.txt");

/// `package` の `ty`（`Map` や `Map.Entry`）の static メンバー。パッケージの一覧がなければ `None`
fn static_members(package: &str, ty: &str) -> Option<&'static str> {
    let mut lines = JDK_STATIC.lines().skip_while(|l| l.strip_prefix('@') != Some(package));
    lines.next()?;
    let types = lines.take_while(|l| !l.starts_with('@'));
    let found = types.filter_map(|l| l.split_once(' ')).find(|(name, _)| *name == ty);
    Some(found.map_or("", |f| f.1))
}

/// `import static 型.*;` で使える名前か。`class` は、パッケージ名のない型の名前
pub(crate) fn has_static_member(class: &str, name: &str, is_call: bool) -> bool {
    let types = JDK_STATIC.lines().filter_map(|l| l.split_once(' ')).filter(|(ty, _)| ty.rsplit('.').next() == Some(class));
    types.flat_map(|(_, members)| members.split(' ')).any(|m| match m.strip_suffix('(') {
        Some(method) => is_call && method == name,
        None => !is_call && m == name,
    })
}

/// 型の後ろに書いた、static メンバーや入れ子の型の名前の誤り
fn member_error(package: &str, ty: &str, is_static: bool) -> Option<String> {
    let (owner, member) = ty.rsplit_once('.')?;
    let members = static_members(package, owner)?;
    let is_known = members.split(' ').any(|m| m == "*" || m.strip_suffix('(').unwrap_or(m) == member);
    let kind = if is_static { "static メンバー" } else { "型" };
    (!is_known).then(|| format!("'{owner}' に、{kind} '{member}' は存在しません"))
}

/// JDK のどこかのパッケージにある型の名前か。`java.sql` などの、型の一覧がないパッケージの例外も含める
pub(crate) fn is_jdk_type(name: &str) -> bool {
    const OTHERS: [&str; 6] =
        ["SQLException", "NamingException", "ParserConfigurationException", "SAXException", "TransformerException", "ScriptException"];
    OTHERS.contains(&name) || packages().any(|(p, types)| p != "MODULES" && types.split(' ').any(|t| t == name))
}

/// `package` にある型の名前か
pub(crate) fn is_type_in(package: &str, name: &str) -> bool {
    packages().any(|(p, types)| p == package && types.split(' ').any(|t| t == name))
}

fn packages() -> impl Iterator<Item = (&'static str, &'static str)> {
    JDK_TYPES.lines().map(|l| l.split_once(' ').unwrap_or((l, "")))
}

/// `import` に書いた名前の誤り。`path` は `java.util.List` や `java.util.*`。
/// `java`・`javax` で始まらないものは、一緒に渡されたほかのファイルかもしれないので調べない
pub(crate) fn import_error(path: &str, is_static: bool) -> Option<String> {
    if let Some(module) = path.strip_prefix("module ") {
        let modules = packages().find(|(p, _)| *p == "MODULES").map_or("", |p| p.1);
        let is_known = !module.starts_with("java.") || modules.split(' ').any(|m| m == module);
        return (!is_known).then(|| format!("モジュール '{module}' は存在しません"));
    }
    let root = path.split('.').next().unwrap_or_default();
    if !matches!(root.to_ascii_lowercase().as_str(), "java" | "javax") || !path.contains('.') {
        return None;
    }
    let is_star = path.ends_with(".*");
    let name = path.strip_suffix(".*").unwrap_or(path);
    // `import static java.lang.Math.max;` の `max` は、メンバーの名前
    let name = if is_static && !is_star { name.rsplit_once('.')?.0 } else { name };
    if is_star && !is_static && packages().any(|(p, _)| p == name) {
        return None;
    }
    // 一番長く一致するパッケージと、その後ろの型の名前
    let found = packages().filter_map(|(p, types)| Some((p, types, name.strip_prefix(p)?.strip_prefix('.')?)));
    let Some((package, types, rest)) = found.max_by_key(|f| f.0.len()) else {
        let package = if is_star { name } else { name.rsplit_once('.').map_or(name, |n| n.0) };
        return Some(format!("パッケージ '{package}' は存在しません"));
    };
    let ty = rest.split('.').next().unwrap_or_default();
    if types.split(' ').any(|t| t == ty) {
        let full = path.strip_prefix(package).and_then(|r| r.strip_prefix('.')).unwrap_or(rest);
        return member_error(package, full.strip_suffix(".*").unwrap_or(full), is_static && !is_star);
    }
    if types.is_empty() {
        // 型の名前を並べていないパッケージでは、小文字で始まる名前（パッケージの書き間違い）だけを調べる
        return ty.starts_with(|c: char| c.is_ascii_lowercase()).then(|| format!("パッケージ '{package}.{ty}' は存在しません"));
    }
    let is_package = is_star && !is_static && ty.starts_with(|c: char| c.is_ascii_lowercase());
    if is_package {
        return Some(format!("パッケージ '{name}' は存在しません"));
    }
    let similar = types.split(' ').find(|t| t.eq_ignore_ascii_case(ty));
    let hint = similar.map(|t| format!("（'{t}' の間違いではありませんか）")).unwrap_or_default();
    Some(format!("パッケージ '{package}' に、クラス '{ty}' は存在しません{hint}"))
}
