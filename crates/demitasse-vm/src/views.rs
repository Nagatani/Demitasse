//! 元のコレクションとつながったビュー（`subList`・`keySet`・`values`・`headMap` など）。
//!
//! ビューは要素の写しを持つ。操作の前に元の変更を取り込み（`refresh_view`）、
//! 操作のあとでビューの変更を元へ書き戻す（`write_back`）。

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::hash_table::{JavaHashMap, JavaHashSet};
use crate::value::{NativeValue, Value};
use crate::vm::{Vm, VmOutcome};
use demitasse_core::bytecode::BuiltinId;

type ListRc = Rc<crate::value::Fields>;
type SetRc = Rc<RefCell<JavaHashSet>>;
type MapRc = Rc<RefCell<JavaHashMap>>;

/// 元のコレクションに `name(args)` を実行すると、ビューの中身になる
#[derive(Debug)]
pub struct CollectionView {
    name: String,
    args: Vec<Value>,
    /// 最後に取り込んだときの、元のコレクションの版
    seen: Cell<u64>,
}

impl CollectionView {
    fn source(&self) -> &Value {
        &self.args[0]
    }
}

/// `Map` や `Set` が持つビューの情報。写したものは、もうビューではない
#[derive(Debug, Default)]
pub struct ViewSlot(Option<Rc<CollectionView>>);

impl Clone for ViewSlot {
    fn clone(&self) -> Self {
        Self(None)
    }
}

#[derive(Debug)]
pub(crate) struct ListView {
    view: Weak<crate::value::Fields>,
    origin: Rc<CollectionView>,
    /// `subList` の範囲と、そのときの元のリストの長さ
    range: Cell<(usize, usize, usize)>,
}

fn is_view_method(name: &str) -> bool {
    matches!(
        name,
        "List::subList"
            | "List::reversed"
            | "Collections::unmodifiableList"
            | "Collections::unmodifiableSet"
            | "Collections::unmodifiableMap"
            | "Map::headMap"
            | "Map::tailMap"
            | "Map::subMap"
            | "Map::descendingMap"
            | "Map::descendingKeySet"
            | "Map::reversed"
            | "Set::headSet"
            | "Set::tailSet"
            | "Set::subSet"
            | "Set::descendingSet"
            | "Set::reversed"
    )
}

/// リストの中身を変えない操作
fn is_read_only(builtin: BuiltinId) -> bool {
    matches!(
        builtin,
        BuiltinId::ListGet
            | BuiltinId::ListSize
            | BuiltinId::ListIsEmpty
            | BuiltinId::ListContains
            | BuiltinId::ListModCount
            | BuiltinId::ListCheckModCount
    )
}

/// 同じ要素か（`equals` は呼ばない）
fn is_same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object { fields: x, .. }, Value::Object { fields: y, .. }) => Rc::ptr_eq(x, y),
        (Value::List(x), Value::List(y)) | (Value::Array(x), Value::Array(y)) => Rc::ptr_eq(x, y),
        (Value::Set(x), Value::Set(y)) => Rc::ptr_eq(x, y),
        (Value::Map(x), Value::Map(y)) => Rc::ptr_eq(x, y),
        (Value::Double(x), Value::Double(y)) => x.to_bits() == y.to_bits(),
        (Value::Float(x), Value::Float(y)) => x.to_bits() == y.to_bits(),
        _ => a.equals(b),
    }
}

fn is_same_list(a: &[Value], b: &[Value]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| is_same(x, y))
}

/// 操作の対象のリスト（イテレーターなら、たどっているリスト）
fn target_list(value: &Value) -> Option<ListRc> {
    match value {
        Value::List(rc) => Some(rc.clone()),
        Value::Native(NativeValue::Iterator(it)) => Some(it.borrow().backing.clone()),
        _ => None,
    }
}

/// 操作の前に見た、対象の版
pub(crate) struct ViewTarget {
    value: Value,
    version: u64,
}

impl Vm {
    fn has_list_views(&self) -> bool {
        !self.list_views.is_empty()
    }

    /// ビューか、ビューの元かもしれない値か
    pub(crate) fn may_be_view(&self, value: &Value) -> bool {
        match value {
            Value::Map(rc) => rc.borrow().view.0.is_some(),
            Value::Set(rc) => {
                let set = rc.borrow();
                set.view.0.is_some() || set.backing_map.is_some()
            }
            Value::List(_) | Value::Native(NativeValue::Iterator(_)) => self.has_list_views(),
            _ => false,
        }
    }

    fn set_contains(&mut self, set: &SetRc, item: &Value, line: u32) -> Result<bool, VmOutcome> {
        let h = self.set_key_hash(set, item, line)?;
        let set = set.borrow();
        set.contains_with_hash(h, item, |a, b| self.values_equal_vm(a, b, line))
    }

    fn list_view(&self, rc: &ListRc) -> Option<Rc<ListView>> {
        self.list_views.get(&(Rc::as_ptr(rc) as usize)).cloned()
    }

    fn version_of(&self, value: &Value) -> u64 {
        match value {
            Value::Map(rc) => rc.borrow().version,
            Value::Set(rc) => rc.borrow().version,
            Value::List(rc) => self.list_versions.get(&(Rc::as_ptr(rc) as usize)).copied().unwrap_or(0),
            _ => 0,
        }
    }

    fn bump_list_version(&mut self, rc: &ListRc) {
        if let Some(version) = self.list_versions.get_mut(&(Rc::as_ptr(rc) as usize)) {
            *version += 1;
        }
    }

    fn add_list_view(&mut self, view: &ListRc, origin: CollectionView, range: (usize, usize, usize)) {
        if self.list_views.len() >= self.list_views_limit {
            self.list_views.retain(|_, v| v.view.strong_count() > 0);
            self.list_views_limit = (self.list_views.len() * 2).max(64);
        }
        if let Value::List(source) = origin.source() {
            self.list_versions.entry(Rc::as_ptr(source) as usize).or_insert(0);
        }
        let seen = self.version_of(origin.source());
        origin.seen.set(seen);
        let entry = ListView { view: Rc::downgrade(view), origin: Rc::new(origin), range: Cell::new(range) };
        self.list_views.insert(Rc::as_ptr(view) as usize, Rc::new(entry));
    }

    /// `map.values()` の結果を、`map` のビューにする
    pub(crate) fn register_values_view(&mut self, view: &ListRc, map: MapRc) {
        let origin = CollectionView { name: "Map::values".to_string(), args: vec![Value::Map(map)], seen: Cell::new(0) };
        self.add_list_view(view, origin, (0, 0, 0));
    }

    /// `name(args)` の結果がビューなら、元のコレクションとつなぐ
    fn register_view(&mut self, name: &str, args: &[Value], result: &Value) {
        let Some(source) = args.first() else { return };
        let origin = || CollectionView {
            name: name.to_string(),
            args: args.to_vec(),
            seen: Cell::new(self.version_of(source)),
        };
        match (source, result) {
            (Value::List(list), Value::List(view)) if !Rc::ptr_eq(list, view) => {
                let origin = origin();
                let index = |i: usize| args.get(i).and_then(|v| v.as_int()).unwrap_or(0).max(0) as usize;
                let range = (index(1), index(2), list.borrow().len());
                if name == "List::reversed" {
                    self.copy_list_mutability(list, view);
                }
                self.add_list_view(view, origin, range);
            }
            (Value::Map(_), Value::Map(view)) => view.borrow_mut().view = ViewSlot(Some(Rc::new(origin()))),
            (Value::Map(_) | Value::Set(_), Value::Set(view)) => {
                view.borrow_mut().view = ViewSlot(Some(Rc::new(origin())));
            }
            _ => {}
        }
    }

    /// 元のコレクションが変わっていたら、ビューの中身を取り込み直す
    pub(crate) fn refresh_view(&mut self, value: &Value, line: u32) -> Result<(), VmOutcome> {
        match value {
            Value::Map(rc) => {
                let origin = rc.borrow().view.0.clone();
                if let Some(origin) = origin {
                    if self.source_changed(&origin, line)? {
                        if let Value::Map(fresh) = self.exec_native(&origin.name, &origin.args, line)? {
                            rc.borrow_mut().replace_contents(&fresh.borrow());
                        }
                    }
                }
            }
            Value::Set(rc) => {
                let origin = rc.borrow().view.0.clone();
                if let Some(origin) = origin {
                    if self.source_changed(&origin, line)? {
                        if let Value::Set(fresh) = self.exec_native(&origin.name, &origin.args, line)? {
                            rc.borrow_mut().replace_contents(&fresh.borrow());
                        }
                    }
                    return Ok(());
                }
                let map = rc.borrow().backing_map.clone();
                if let Some(map) = map {
                    self.refresh_view(&Value::Map(map.clone()), line)?;
                    rc.borrow_mut().refresh_from_map(&map);
                }
            }
            Value::List(rc) if self.has_list_views() => {
                if let Some(view) = self.list_view(rc) {
                    self.refresh_list(rc, &view, line)?;
                }
            }
            Value::Native(NativeValue::Iterator(it)) if self.has_list_views() => {
                let backing = it.borrow().backing.clone();
                if let Some(view) = self.list_view(&backing) {
                    self.refresh_list(&backing, &view, line)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn source_changed(&mut self, origin: &CollectionView, line: u32) -> Result<bool, VmOutcome> {
        self.refresh_view(origin.source(), line)?;
        let version = self.version_of(origin.source());
        Ok(origin.seen.replace(version) != version)
    }

    fn refresh_list(&mut self, rc: &ListRc, view: &ListView, line: u32) -> Result<(), VmOutcome> {
        if !self.source_changed(&view.origin, line)? {
            return Ok(());
        }
        let contents = match (view.origin.name.as_str(), view.origin.source()) {
            ("Map::values", Value::Map(map)) => map.borrow().values(),
            ("List::subList", Value::List(source)) => {
                let (from, to, len) = view.range.get();
                let source = source.borrow();
                if source.len() != len {
                    drop(source);
                    let message = "subList を作ったあとに、元のリストの要素が追加・削除されました（ConcurrentModificationException）";
                    // もう一度使ったときにも、同じ例外にする
                    view.origin.seen.set(u64::MAX);
                    return Err(self.raise_and_stop("ConcurrentModificationException", None, message.to_string(), line));
                }
                source[from..to].to_vec()
            }
            ("List::reversed", Value::List(source)) => source.borrow().iter().rev().cloned().collect(),
            (_, Value::List(source)) => source.borrow().clone(),
            _ => return Ok(()),
        };
        if rc.borrow().len() != contents.len() {
            self.note_structural_change(rc);
        }
        *rc.borrow_mut() = contents;
        self.bump_list_version(rc);
        Ok(())
    }

    /// 操作の前に、引数のビューを最新にする
    pub(crate) fn before_call(&mut self, args: &[Value], line: u32) -> Result<Option<ViewTarget>, VmOutcome> {
        for arg in args {
            self.refresh_view(arg, line)?;
        }
        let Some(value) = args.first() else { return Ok(None) };
        // `Set` のイテレーターは、もとの `Set` から取り除く
        if let Value::Native(NativeValue::Iterator(it)) = value {
            if let Some(set) = it.borrow().source_set.clone() {
                let version = set.borrow().version;
                return Ok(Some(ViewTarget { value: Value::Set(set), version }));
            }
        }
        Ok(self.may_be_view(value).then(|| ViewTarget { value: value.clone(), version: self.version_of(value) }))
    }

    /// 操作のあとで、変更を元のコレクションへ書き戻す
    fn after_call(&mut self, target: ViewTarget, line: u32) -> Result<(), VmOutcome> {
        if let Some(list) = target_list(&target.value) {
            self.bump_list_version(&list);
            return self.write_back_list(&list, line);
        }
        if self.version_of(&target.value) != target.version {
            self.write_back(&target.value, line)?;
        }
        Ok(())
    }

    pub(crate) fn after_builtin(&mut self, builtin: BuiltinId, target: Option<ViewTarget>, line: u32) -> Result<(), VmOutcome> {
        match target {
            Some(target) if !is_read_only(builtin) => self.after_call(target, line),
            _ => Ok(()),
        }
    }

    /// 標準ライブラリのメソッドを、ビューのつながりを保って呼ぶ
    pub(crate) fn call_native(&mut self, name: &str, args: &[Value], line: u32) -> Result<Value, VmOutcome> {
        let target = self.before_call(args, line)?;
        let list = match args.first() {
            Some(Value::List(rc)) => Some((rc, rc.borrow().len())),
            _ => None,
        };
        let result = self.exec_native(name, args, line)?;
        if let Some((rc, len)) = list {
            if rc.borrow().len() != len {
                self.note_structural_change(rc);
            }
        }
        if is_view_method(name) {
            self.register_view(name, args, &result);
        } else if let Some(target) = target {
            let is_walk = matches!(name, "Iterator::next" | "Iterator::hasNext" | "Iterator::previous" | "Iterator::hasPrevious");
            if !is_walk {
                self.after_call(target, line)?;
            }
        }
        if let (Some(Value::Native(NativeValue::Iterator(it))), "Iterator::remove" | "Iterator::add") = (args.first(), name) {
            self.accept_iterator_edit(it);
        }
        Ok(result)
    }

    /// ビューの変更を、元のコレクションへ書き戻す
    fn write_back(&mut self, value: &Value, line: u32) -> Result<(), VmOutcome> {
        match value {
            Value::List(rc) => self.write_back_list(rc, line),
            Value::Map(rc) => {
                let origin = rc.borrow().view.0.clone();
                match origin {
                    Some(origin) if !rc.borrow().immutable => self.write_back_map(rc, &origin, line),
                    _ => Ok(()),
                }
            }
            Value::Set(rc) => {
                if let Some(map) = rc.borrow().backing_map.clone() {
                    return self.write_back(&Value::Map(map), line);
                }
                let origin = rc.borrow().view.0.clone();
                match origin {
                    Some(origin) if !rc.borrow().immutable => self.write_back_set(rc, &origin, line),
                    _ => Ok(()),
                }
            }
            _ => Ok(()),
        }
    }

    fn write_back_list(&mut self, rc: &ListRc, line: u32) -> Result<(), VmOutcome> {
        let Some(view) = self.list_view(rc) else { return Ok(()) };
        let origin = view.origin.clone();
        // 操作の途中で元のコレクションが変わったときは、そちらを優先する
        if self.version_of(origin.source()) != origin.seen.get() {
            return Ok(());
        }
        let contents = rc.borrow().clone();
        match (origin.name.as_str(), origin.source()) {
            ("Map::values", Value::Map(map)) => {
                let entries = map.borrow().entries();
                if contents.len() > entries.len() {
                    *rc.borrow_mut() = map.borrow().values();
                    let message = "values() に要素は追加できません（UnsupportedOperationException）".to_string();
                    return Err(self.raise_and_stop("UnsupportedOperationException", None, message, line));
                }
                if contents.len() == entries.len() {
                    return Ok(());
                }
                // 同じ値がいくつもあるときは、前のものから取り除かれている
                let mut left = contents.len();
                for (key, value) in entries.iter().rev() {
                    if left > 0 && is_same(value, &contents[left - 1]) {
                        left -= 1;
                    } else {
                        self.map_remove(map, key, line)?;
                    }
                }
            }
            ("List::subList", Value::List(source)) => {
                let (from, to, len) = view.range.get();
                if is_same_list(&source.borrow()[from..to], &contents) {
                    return Ok(());
                }
                let new_to = from + contents.len();
                source.borrow_mut().splice(from..to, contents);
                view.range.set((from, new_to, len + new_to - to));
                if new_to != to {
                    self.note_structural_change(source);
                }
                self.bump_list_version(source);
            }
            ("List::reversed", Value::List(source)) => {
                let restored: Vec<Value> = contents.into_iter().rev().collect();
                if is_same_list(&source.borrow(), &restored) {
                    return Ok(());
                }
                if source.borrow().len() != restored.len() {
                    self.note_structural_change(source);
                }
                *source.borrow_mut() = restored;
                self.bump_list_version(source);
            }
            _ => return Ok(()),
        }
        origin.seen.set(self.version_of(origin.source()));
        self.write_back(origin.source(), line)
    }

    fn write_back_map(&mut self, rc: &MapRc, origin: &CollectionView, line: u32) -> Result<(), VmOutcome> {
        let Value::Map(source) = origin.source() else { return Ok(()) };
        if source.borrow().version != origin.seen.get() {
            return Ok(());
        }
        let Value::Map(before) = self.exec_native(&origin.name, &origin.args, line)? else { return Ok(()) };
        let (old, new) = (before.borrow().entries(), rc.borrow().entries());
        for (key, _) in &old {
            if self.map_get(rc, key, line)?.is_none() {
                self.map_remove(source, key, line)?;
            }
        }
        for (key, value) in new {
            match self.map_get(&before, &key, line)? {
                Some(current) if is_same(&current, &value) => {}
                current => {
                    self.map_put(source, key.clone(), value, line)?;
                    if current.is_none() {
                        self.check_key_in_range(origin, &key, line)?;
                    }
                }
            }
        }
        origin.seen.set(source.borrow().version);
        self.write_back(origin.source(), line)
    }

    fn write_back_set(&mut self, rc: &SetRc, origin: &CollectionView, line: u32) -> Result<(), VmOutcome> {
        if self.version_of(origin.source()) != origin.seen.get() {
            return Ok(());
        }
        let Value::Set(before) = self.exec_native(&origin.name, &origin.args, line)? else { return Ok(()) };
        let (old, new) = (before.borrow().to_vec(), rc.borrow().to_vec());
        for item in &old {
            if !self.set_contains(rc, item, line)? {
                self.remove_key(origin.source(), item, line)?;
            }
        }
        if let Value::Set(source) = origin.source() {
            for item in new {
                if !self.set_contains(&before, &item, line)? {
                    self.set_add(source, item.clone(), line)?;
                    self.check_key_in_range(origin, &item, line)?;
                }
            }
        }
        origin.seen.set(self.version_of(origin.source()));
        self.write_back(origin.source(), line)
    }

    fn remove_key(&mut self, source: &Value, key: &Value, line: u32) -> Result<(), VmOutcome> {
        match source {
            Value::Map(map) => self.map_remove(map, key, line).map(|_| ()),
            Value::Set(set) => self.set_remove(set, key, line).map(|_| ()),
            _ => Ok(()),
        }
    }

    /// `headMap` などに、範囲の外のキーを加えたら例外にする
    fn check_key_in_range(&mut self, origin: &CollectionView, key: &Value, line: u32) -> Result<(), VmOutcome> {
        let is_inside = match self.exec_native(&origin.name, &origin.args, line)? {
            Value::Map(map) => self.map_get(&map, key, line)?.is_some(),
            Value::Set(set) => self.set_contains(&set, key, line)?,
            _ => true,
        };
        if is_inside {
            return Ok(());
        }
        self.remove_key(origin.source(), key, line)?;
        let message = "範囲の外のキーは追加できません（IllegalArgumentException）".to_string();
        Err(self.raise_and_stop("IllegalArgumentException", Some("key out of range".to_string()), message, line))
    }
}
