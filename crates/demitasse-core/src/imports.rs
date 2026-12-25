//! `import` に書いた、JDK の型やパッケージの名前の検査。
//!
//! `jdk_types.txt` は、JDK 25 で公開されているパッケージの一覧。
//! よく使うパッケージには、公開されている型の名前も並べてある。

const JDK_TYPES: &str = include_str!("jdk_types.txt");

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
        return None;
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
