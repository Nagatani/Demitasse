//! 仮想ファイル（`files.java` の `__ExtraFileStore`）を、VM を使う側から置いたり読んだりする
//!
//! 実行前に置いたファイルは、プログラムが最初にファイルを使うときに `__ExtraFileStore` が取り込む。
//! 実行後は、`__ExtraFileStore` の表を直接読む。

use crate::value::{NativeValue, Value};
use crate::vm::Vm;
use std::collections::BTreeMap;

const STORE: &str = "__ExtraFileStore";
const HOME: &str = "/work";

/// 正規化した絶対パス（`files.java` の `key` と同じ）
fn absolute(path: &str) -> String {
    let full = if path.starts_with('/') { path.to_string() } else { format!("{HOME}/{path}") };
    let mut names: Vec<&str> = Vec::new();
    for name in full.split('/') {
        match name {
            "" | "." => {}
            ".." => {
                names.pop();
            }
            _ => names.push(name),
        }
    }
    format!("/{}", names.join("/"))
}

/// カレントフォルダーの中のものは、そこからの相対パスにする
fn shown(path: &str) -> String {
    path.strip_prefix(HOME).and_then(|p| p.strip_prefix('/')).unwrap_or(path).to_string()
}

impl Vm {
    /// プログラムが使うファイルを置く。フォルダーがなければ作る。
    /// 実行を始めたあとや、ファイルにできないパス（フォルダーと同じ名前など）なら、置かずに `false` を返す
    pub fn write_file(&mut self, path: &str, content: Vec<u8>) -> bool {
        let key = absolute(path);
        let is_inside = |inner: &str, outer: &str| inner.strip_prefix(outer).is_some_and(|rest| rest.starts_with('/'));
        let is_folder = path.is_empty() || path.ends_with('/') || key == "/" || key == HOME || key == "/tmp";
        let conflicts = self.host_files.keys().any(|k| is_inside(k, &key) || is_inside(&key, k));
        if self.steps() > 0 || is_folder || conflicts {
            return false;
        }
        self.host_files.insert(key, content);
        true
    }

    /// いまあるファイルの名前。カレントフォルダーの中は相対パス、ほかは絶対パスで、フォルダーは含まない
    pub fn file_names(&self) -> Vec<String> {
        self.stored_files().keys().map(|path| shown(path)).collect()
    }

    /// ファイルの内容。なければ `None`
    pub fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        self.stored_files().remove(&absolute(path))
    }

    fn stored_files(&self) -> BTreeMap<String, Vec<u8>> {
        // プログラムがまだファイルを使っていなければ、置いたまま
        self.files_in_store().unwrap_or_else(|| self.host_files.clone())
    }

    /// `__ExtraFileStore.NODES` の中身
    fn files_in_store(&self) -> Option<BTreeMap<String, Vec<u8>>> {
        let store = self.program.classes.iter().position(|c| c.name == STORE)?;
        if !self.is_class_initialized(store) {
            return None;
        }
        let nodes = self.globals().iter().zip(&self.program.global_owner_class).find_map(|(value, owner)| match value {
            Value::Map(map) if *owner == Some(store as u16) => Some(map.clone()),
            _ => None,
        })?;
        let entries = nodes.borrow().entries();
        let files = entries.iter().filter_map(|(key, node)| match key {
            Value::Str(path) => Some((path.to_string(), self.content_of(node)?)),
            _ => None,
        });
        Some(files.collect())
    }

    /// `__ExtraFileNode.content()` と同じもの。フォルダーなら `None`
    fn content_of(&self, node: &Value) -> Option<Vec<u8>> {
        let Value::Object { class_id, fields } = node else { return None };
        let names = &self.program.classes[*class_id as usize].field_names;
        let field = |name: &str| fields.borrow().get(names.iter().position(|n| n == name)?).cloned();
        let Some(Value::Native(NativeValue::ByteArrayOutputStream(written))) = field("written") else { return None };
        let mut content = written.borrow().clone();
        if let Some(Value::Array(old)) = field("old") {
            content.extend(old.borrow().iter().skip(content.len()).map(|b| b.as_int().unwrap_or(0) as u8));
        }
        Some(content)
    }
}

/// `__HostFiles.path(i)` と `__HostFiles.content(i)`: 置かれた `i` 番目のファイル
pub(crate) fn dispatch(vm: &Vm, name: &str, args: &[Value]) -> Option<Value> {
    let file = args.first().and_then(|i| i.as_int()).and_then(|i| vm.host_files.iter().nth(i as usize));
    match name {
        "__HostFiles::path" => Some(file.map_or(Value::Null, |(path, _)| Value::str(path.clone()))),
        "__HostFiles::content" => {
            Some(file.map_or(Value::Null, |(_, c)| Value::new_array(c.iter().map(|&b| Value::Int(i32::from(b as i8))).collect())))
        }
        _ => None,
    }
}
