use crate::value::ClassLabel;
use crate::views::ViewSlot;
use std::cell::RefCell;
use std::rc::Rc;

use crate::value::{identity_hash, NativeValue, Value};

/// Java-compatible `Object.hashCode()` for primitive/String/built-in values.
pub fn java_hash_code(v: &Value) -> i32 {
    match v {
        Value::Null => 0,
        Value::Int(n) => *n,
        Value::Long(n) => {
            let bits = *n as u64;
            (bits ^ (bits >> 32)) as i32
        }
        Value::Float(f) => f.to_bits() as i32,
        Value::Bool(b) => if *b { 1231 } else { 1237 },
        Value::Char(c) => *c as i32,
        Value::Double(d) => {
            let bits = d.to_bits();
            (bits ^ (bits >> 32)) as i32
        }
        Value::Str(s) => string_hash(s),
        Value::Array(rc) => identity_hash(rc),
        // `ArrayDeque` は、`hashCode()` と `equals()` を定義していない
        Value::List(rc) if rc.is_deque() => identity_hash(rc),
        Value::List(rc) => {
            let mut h: i32 = 1;
            for el in rc.borrow().iter() {
                h = h.wrapping_mul(31).wrapping_add(java_hash_code(el));
            }
            h
        }
        Value::Set(rc) => {
            let mut h: i32 = 0;
            for el in rc.borrow().iter() {
                h = h.wrapping_add(java_hash_code(el));
            }
            h
        }
        Value::Map(rc) => {
            let mut h: i32 = 0;
            for (k, v) in rc.borrow().iter() {
                h = h.wrapping_add(java_hash_code(k) ^ java_hash_code(v));
            }
            h
        }
        Value::Object { fields, .. } => identity_hash(fields),
        Value::Native(NativeValue::MapEntry(pair)) => java_hash_code(&pair.key) ^ java_hash_code(&pair.value()),
        Value::Native(native) => native_hash_code(native).unwrap_or_else(|| string_hash(&v.to_java_string())),
        Value::Optional(opt) => opt.as_deref().map(java_hash_code).unwrap_or(0),
        other => string_hash(&other.to_java_string()),
    }
}

fn string_hash(s: &str) -> i32 {
    s.encode_utf16().fold(0i32, |h, u| h.wrapping_mul(31).wrapping_add(i32::from(u)))
}

fn long_hash(n: i64) -> i32 {
    (n ^ (n as u64 >> 32) as i64) as i32
}

/// JDK で決まった計算をする、数や日付の `hashCode()`
fn native_hash_code(native: &NativeValue) -> Option<i32> {
    let date = |year: i32, month: u8, day: u8| {
        (year & !0x7ff) ^ (year << 11).wrapping_add(i32::from(month) << 6).wrapping_add(i32::from(day))
    };
    let time = |hour: u8, minute: u8, second: u8, nano: u32| {
        let seconds = i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second);
        long_hash(seconds * 1_000_000_000 + i64::from(nano))
    };
    Some(match native {
        // `equals()` を定義していないので、同じオブジェクトだけが等しい
        NativeValue::PriorityQueue(rc) => identity_hash(rc),
        NativeValue::StringJoiner(rc) => identity_hash(rc),
        NativeValue::BigInteger { digits, negative } => crate::stdlib_math::big_integer_hash(digits, *negative),
        NativeValue::BigDecimal { digits, scale, negative } => crate::stdlib_math::big_decimal_hash(digits, *scale, *negative),
        NativeValue::LocalDate { year, month, day } => date(*year, *month, *day),
        NativeValue::LocalTime { hour, minute, second, nano } => time(*hour, *minute, *second, *nano),
        NativeValue::LocalDateTime { year, month, day, hour, minute, second, nano } => {
            date(*year, *month, *day) ^ time(*hour, *minute, *second, *nano)
        }
        NativeValue::Instant { epoch_sec, nano } => long_hash(*epoch_sec).wrapping_add(51i32.wrapping_mul(*nano as i32)),
        NativeValue::Duration { seconds, nanos } => long_hash(*seconds).wrapping_add(51i32.wrapping_mul(*nanos)),
        NativeValue::Period { years, months, days } => {
            years.wrapping_add(months.rotate_left(8)).wrapping_add(days.rotate_left(16))
        }
        NativeValue::Year(year) => *year,
        NativeValue::YearMonth { year, month } => year ^ (i32::from(*month) << 27),
        NativeValue::MonthDay { month, day } => (i32::from(*month) << 6) + i32::from(*day),
        _ => return None,
    })
}

#[inline]
fn first_cap(initial_cap: usize) -> usize {
    if initial_cap == 0 { 16 } else { initial_cap }
}

/// `Hashtable` に、`entries` の順で入れたときの並び
fn hashtable_order<'a>(entries: Vec<(&'a Value, &'a Value)>) -> Vec<(&'a Value, &'a Value)> {
    let slot = |key: &Value, len: usize| (java_hash_code(key) & 0x7fff_ffff) as usize % len;
    // 新しい要素は、同じ場所の先頭に入る。取り出すときは、大きい番号の場所から順に読む
    let mut table: Vec<Vec<(&Value, &Value)>> = vec![Vec::new(); 11];
    for (count, entry) in entries.into_iter().enumerate() {
        if count >= table.len() * 3 / 4 {
            let mut wider = vec![Vec::new(); table.len() * 2 + 1];
            for chain in table.iter().rev() {
                for &(k, v) in chain {
                    let i = slot(k, wider.len());
                    wider[i].insert(0, (k, v));
                }
            }
            table = wider;
        }
        let i = slot(entry.0, table.len());
        table[i].insert(0, entry);
    }
    table.into_iter().rev().flatten().collect()
}

/// `n` 個の要素をまとめて入れるときに、JDK が用意する表の大きさ
pub fn capacity_for(n: usize) -> usize {
    (n * 4).div_ceil(3)
}

#[inline]
fn jdk_spread(v: &Value) -> u32 {
    let h = java_hash_code(v) as u32;
    h ^ (h >> 16)
}

/// `TreeMap` / `TreeSet` の要素。順序どおりに並べて持つ。
/// 比較に自作の `compareTo` や `Comparator` が必要なときは、VM が先に位置を調べて `set_cursor` で渡す。
#[derive(Debug, Clone)]
struct TreeEntries<V> {
    entries: Vec<(Value, V)>,
    comparator: Option<Value>,
    /// VM が調べた位置（キー、見つかった位置または挿入位置、調べたときの mod_count）
    cursor: RefCell<Option<(Value, Result<usize, usize>, u64)>>,
}

impl<V> TreeEntries<V> {
    fn new(comparator: Option<Value>) -> Self {
        Self {
            entries: Vec::new(),
            comparator,
            cursor: RefCell::new(None),
        }
    }

    fn find(&self, key: &Value, mod_count: u64) -> Result<usize, usize> {
        if let Some((k, pos, at)) = &*self.cursor.borrow() {
            if *at == mod_count && k.equals(key) {
                return *pos;
            }
        }
        self.entries
            .binary_search_by(|(k, _)| crate::vm::compare_sortable_values(k, key))
    }
}

/// 独自に実装したハッシュ表。表示の順序が `HashMap` と同じになるように、表の大きさとキーの置き場所の決め方を合わせてある。
/// `LinkedHashMap` のように、追加した順に並べることもできる。
#[derive(Debug, Clone)]
pub struct JavaHashMap {
    buckets: Vec<Vec<(u32, Value, Value, u64)>>,
    len: usize,
    linked: bool,
    tree: Option<TreeEntries<Value>>,
    next_seq: u64,
    pub immutable: bool,
    /// `Set.of` や `Map.of` のように、`contains(null)` や `get(null)` も例外になるか
    pub rejects_null: bool,
    pub mod_count: u64,
    /// 中身が変わるたびに増える（値だけの変更も数える）
    pub version: u64,
    pub view: ViewSlot,
    pub label: ClassLabel,
    /// 最初に作る表の大きさ（0 なら 16）
    initial_cap: usize,
    /// 使った順に並べる（`new LinkedHashMap<>(16, 0.75f, true)`）
    pub access_order: bool,
    /// `Hashtable` の順に並べる
    pub legacy: bool,
    /// `ConcurrentHashMap`。たどっている途中で変更しても、例外にならない
    pub concurrent: bool,
    /// `removeEldestEntry`。追加したあとに呼び、true なら最初の要素を消す
    pub eldest_rule: Option<Rc<crate::value::ClosureValue>>,
}

/// 深い入れ子の Map を片付けるときに、Rust のスタックがあふれないようにする
impl Drop for JavaHashMap {
    fn drop(&mut self) {
        let mut nested = Vec::new();
        let buckets = self.buckets.iter_mut().flatten().map(|(_, _, value, _)| value);
        let tree = self.tree.iter_mut().flat_map(|tree| tree.entries.iter_mut().map(|(_, value)| value));
        for value in buckets.chain(tree).filter(|v| !crate::value::is_flat(v)) {
            nested.push(std::mem::replace(value, Value::Null));
        }
        if !nested.is_empty() {
            crate::value::release(nested);
        }
    }
}

impl Default for JavaHashMap {
    fn default() -> Self {
        Self::new()
    }
}

impl JavaHashMap {
    /// `keySet()`・`entrySet()`・`values()` のクラス名
    pub(crate) fn view_classes(&self) -> Option<[&'static str; 3]> {
        if self.immutable || self.legacy || self.label.0.is_some() {
            return None;
        }
        Some(if self.concurrent {
            [
                "java.util.concurrent.ConcurrentHashMap$KeySetView",
                "java.util.concurrent.ConcurrentHashMap$EntrySetView",
                "java.util.concurrent.ConcurrentHashMap$ValuesView",
            ]
        } else if self.is_sorted() {
            ["java.util.TreeMap$KeySet", "java.util.TreeMap$EntrySet", "java.util.TreeMap$Values"]
        } else if self.is_linked() {
            [
                "java.util.LinkedHashMap$LinkedKeySet",
                "java.util.LinkedHashMap$LinkedEntrySet",
                "java.util.LinkedHashMap$LinkedValues",
            ]
        } else {
            ["java.util.HashMap$KeySet", "java.util.HashMap$EntrySet", "java.util.HashMap$Values"]
        })
    }

    pub fn new() -> Self {
        Self {
            buckets: Vec::new(),
            len: 0,
            linked: false,
            tree: None,
            next_seq: 0,
            immutable: false,
            rejects_null: false,
            mod_count: 0,
            version: 0,
            view: ViewSlot::default(),
            label: ClassLabel::default(),
            initial_cap: 0,
            access_order: false,
            legacy: false,
            concurrent: false,
            eldest_rule: None,
        }
    }

    pub fn new_linked() -> Self {
        Self {
            buckets: Vec::new(),
            len: 0,
            linked: true,
            tree: None,
            next_seq: 0,
            immutable: false,
            rejects_null: false,
            mod_count: 0,
            version: 0,
            view: ViewSlot::default(),
            label: ClassLabel::default(),
            initial_cap: 0,
            access_order: false,
            legacy: false,
            concurrent: false,
            eldest_rule: None,
        }
    }

    pub fn new_sorted(comparator: Option<Value>) -> Self {
        Self {
            buckets: Vec::new(),
            len: 0,
            linked: false,
            tree: Some(TreeEntries::new(comparator)),
            next_seq: 0,
            immutable: false,
            rejects_null: false,
            mod_count: 0,
            version: 0,
            view: ViewSlot::default(),
            label: ClassLabel::default(),
            initial_cap: 0,
            access_order: false,
            legacy: false,
            concurrent: false,
            eldest_rule: None,
        }
    }

    /// 要素の追加・削除を調べるための番号
    pub fn current_mod_count(&self) -> u64 {
        if self.concurrent { 0 } else { self.mod_count }
    }

    pub fn from_entries(entries: Vec<(Value, Value)>) -> Self {
        let mut m = Self::new();
        for (k, v) in entries {
            m.put_with(k, v, |a, b| a.equals(b));
        }
        m
    }

    pub fn is_linked(&self) -> bool {
        self.linked
    }

    pub fn is_sorted(&self) -> bool {
        self.tree.is_some()
    }

    pub fn comparator(&self) -> Option<Value> {
        self.tree.as_ref().and_then(|t| t.comparator.clone())
    }

    /// 順序付きのとき、`i` 番目のキー
    pub fn key_at(&self, i: usize) -> Option<Value> {
        self.tree.as_ref()?.entries.get(i).map(|(k, _)| k.clone())
    }

    pub fn set_cursor(&self, key: Value, pos: Result<usize, usize>) {
        if let Some(t) = &self.tree {
            *t.cursor.borrow_mut() = Some((key, pos, self.mod_count));
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.version += 1;
        if self.len > 0 {
            self.mod_count += 1;
        }
        for b in &mut self.buckets {
            b.clear();
        }
        if let Some(t) = &mut self.tree {
            t.entries.clear();
        }
        self.len = 0;
        self.next_seq = 0;
    }

    /// `clone()`。`HashMap` と `HashSet` は、要素の数に合わせた大きさの表に入れ直すので、並びが変わることがある
    pub(crate) fn duplicate(&self) -> Self {
        let mut copy = self.clone();
        if self.linked || self.tree.is_some() {
            return copy;
        }
        let size = if self.len == 0 { 16 } else { capacity_for(self.len).next_power_of_two() };
        let mut buckets = vec![Vec::new(); size];
        for (h, k, v, seq) in self.buckets.iter().flatten() {
            buckets[*h as usize & (size - 1)].push((*h, k.clone(), v.clone(), *seq));
        }
        copy.buckets = buckets;
        copy
    }

    /// `new HashMap(cap)` のように、最初の表の大きさを決める
    pub fn set_initial_capacity(&mut self, cap: usize) {
        self.initial_cap = self.initial_cap.max(cap.max(1).next_power_of_two());
    }

    fn ensure_cap(&mut self) {
        let cap = self.buckets.len();
        let threshold = (cap * 3) / 4;
        if self.len > threshold {
            self.resize(cap * 2);
        }
    }

    fn resize(&mut self, new_cap: usize) {
        let mut new_buckets: Vec<Vec<(u32, Value, Value, u64)>> = vec![Vec::new(); new_cap];
        let mask = new_cap - 1;
        for bucket in self.buckets.drain(..) {
            for (h, k, v, seq) in bucket {
                let idx = (h as usize) & mask;
                new_buckets[idx].push((h, k, v, seq));
            }
        }
        self.buckets = new_buckets;
    }

    fn tree_put(&mut self, key: Value, value: Value) -> Option<Value> {
        self.version += 1;
        let t = self.tree.as_mut()?;
        match t.find(&key, self.mod_count) {
            Ok(i) => Some(std::mem::replace(&mut t.entries[i].1, value)),
            Err(i) => {
                t.entries.insert(i, (key, value));
                self.len += 1;
                self.mod_count += 1;
                None
            }
        }
    }

    fn tree_remove(&mut self, key: &Value) -> Option<Value> {
        self.version += 1;
        let t = self.tree.as_mut()?;
        let i = t.find(key, self.mod_count).ok()?;
        let (_, v) = t.entries.remove(i);
        self.len -= 1;
        self.mod_count += 1;
        Some(v)
    }

    pub fn put_with_hash<E, F>(&mut self, h: u32, key: Value, value: Value, mut eq: F) -> Result<Option<Value>, E>
    where
        F: FnMut(&Value, &Value) -> Result<bool, E>,
    {
        self.version += 1;
        if self.tree.is_some() {
            return Ok(self.tree_put(key, value));
        }
        if self.buckets.is_empty() {
            self.buckets = vec![Vec::new(); first_cap(self.initial_cap)];
        }
        let mask = self.buckets.len() - 1;
        let idx = (h as usize) & mask;
        for (eh, ek, ev, seq) in &mut self.buckets[idx] {
            if *eh == h && eq(ek, &key)? {
                let prev = std::mem::replace(ev, value);
                if self.access_order {
                    *seq = self.next_seq;
                    self.next_seq += 1;
                    self.mod_count += 1;
                }
                return Ok(Some(prev));
            }
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        self.buckets[idx].push((h, key, value, seq));
        self.len += 1;
        self.mod_count += 1;
        self.ensure_cap();
        Ok(None)
    }

    /// `putAll` やコピーで、これから `n` 個を入れるときに表を広げておく
    pub fn reserve(&mut self, n: usize) {
        if n == 0 || self.tree.is_some() {
            return;
        }
        if self.buckets.is_empty() {
            self.set_initial_capacity(capacity_for(n));
        } else {
            while n > self.buckets.len() * 3 / 4 {
                self.resize(self.buckets.len() * 2);
            }
        }
    }

    /// `merge` / `compute` / `computeIfAbsent` は、値を調べる前に表を広げる
    pub fn grow_before_compute(&mut self) {
        if !self.buckets.is_empty() {
            self.ensure_cap();
        }
    }

    /// `merge` / `compute` / `computeIfAbsent` で、まだないキーを加える。JDK では、同じバケットの先頭に入る
    pub fn insert_first(&mut self, h: u32, key: Value, value: Value) {
        self.version += 1;
        if self.tree.is_some() {
            self.tree_put(key, value);
            return;
        }
        if self.buckets.is_empty() {
            self.buckets = vec![Vec::new(); first_cap(self.initial_cap)];
        }
        let idx = (h as usize) & (self.buckets.len() - 1);
        self.buckets[idx].insert(0, (h, key, value, self.next_seq));
        self.next_seq += 1;
        self.len += 1;
        self.mod_count += 1;
    }

    /// アクセス順の Map で、使われたキーを最後へ移す
    pub fn touch<E, F>(&mut self, h: u32, key: &Value, mut eq: F) -> Result<(), E>
    where
        F: FnMut(&Value, &Value) -> Result<bool, E>,
    {
        if !self.access_order || self.buckets.is_empty() {
            return Ok(());
        }
        self.version += 1;
        let idx = (h as usize) & (self.buckets.len() - 1);
        for (eh, ek, _, seq) in &mut self.buckets[idx] {
            if *eh == h && eq(ek, key)? {
                *seq = self.next_seq;
                self.next_seq += 1;
                self.mod_count += 1;
                break;
            }
        }
        Ok(())
    }

    pub fn get_with_hash<E, F>(&self, h: u32, key: &Value, mut eq: F) -> Result<Option<Value>, E>
    where
        F: FnMut(&Value, &Value) -> Result<bool, E>,
    {
        if let Some(t) = &self.tree {
            return Ok(t.find(key, self.mod_count).ok().map(|i| t.entries[i].1.clone()));
        }
        if self.buckets.is_empty() {
            return Ok(None);
        }
        let idx = (h as usize) & (self.buckets.len() - 1);
        for (eh, ek, ev, _) in &self.buckets[idx] {
            if *eh == h && eq(ek, key)? {
                return Ok(Some(ev.clone()));
            }
        }
        Ok(None)
    }

    pub fn remove_with_hash<E, F>(&mut self, h: u32, key: &Value, mut eq: F) -> Result<Option<Value>, E>
    where
        F: FnMut(&Value, &Value) -> Result<bool, E>,
    {
        self.version += 1;
        if self.tree.is_some() {
            return Ok(self.tree_remove(key));
        }
        if self.buckets.is_empty() {
            return Ok(None);
        }
        let idx = (h as usize) & (self.buckets.len() - 1);
        let mut found_pos = None;
        for (pos, (eh, ek, _, _)) in self.buckets[idx].iter().enumerate() {
            if *eh == h && eq(ek, key)? {
                found_pos = Some(pos);
                break;
            }
        }
        if let Some(pos) = found_pos {
            let (_, _, v, _) = self.buckets[idx].remove(pos);
            self.len -= 1;
            self.mod_count += 1;
            Ok(Some(v))
        } else {
            Ok(None)
        }
    }

    pub fn put_with<F>(&mut self, key: Value, value: Value, eq: F) -> Option<Value>
    where
        F: Fn(&Value, &Value) -> bool,
    {
        self.version += 1;
        if self.tree.is_some() {
            return self.tree_put(key, value);
        }
        if self.buckets.is_empty() {
            self.buckets = vec![Vec::new(); first_cap(self.initial_cap)];
        }
        let h = jdk_spread(&key);
        let mask = self.buckets.len() - 1;
        let idx = (h as usize) & mask;
        for (eh, ek, ev, _) in &mut self.buckets[idx] {
            if *eh == h && eq(ek, &key) {
                let prev = std::mem::replace(ev, value);
                return Some(prev);
            }
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        self.buckets[idx].push((h, key, value, seq));
        self.len += 1;
        self.mod_count += 1;
        self.ensure_cap();
        None
    }

    pub fn get_with<F>(&self, key: &Value, eq: F) -> Option<&Value>
    where
        F: Fn(&Value, &Value) -> bool,
    {
        if let Some(t) = &self.tree {
            return t.find(key, self.mod_count).ok().map(|i| &t.entries[i].1);
        }
        if self.buckets.is_empty() {
            return None;
        }
        let h = jdk_spread(key);
        let idx = (h as usize) & (self.buckets.len() - 1);
        for (eh, ek, ev, _) in &self.buckets[idx] {
            if *eh == h && eq(ek, key) {
                return Some(ev);
            }
        }
        None
    }

    pub fn contains_key_with<F>(&self, key: &Value, eq: F) -> bool
    where
        F: Fn(&Value, &Value) -> bool,
    {
        self.get_with(key, eq).is_some()
    }

    pub fn contains_value_with<F>(&self, val: &Value, eq: F) -> bool
    where
        F: Fn(&Value, &Value) -> bool,
    {
        self.iter().any(|(_, ev)| eq(ev, val))
    }

    pub fn remove_with<F>(&mut self, key: &Value, eq: F) -> Option<Value>
    where
        F: Fn(&Value, &Value) -> bool,
    {
        self.version += 1;
        if self.tree.is_some() {
            return self.tree_remove(key);
        }
        if self.buckets.is_empty() {
            return None;
        }
        let h = jdk_spread(key);
        let idx = (h as usize) & (self.buckets.len() - 1);
        let bucket = &mut self.buckets[idx];
        if let Some(pos) = bucket.iter().position(|(eh, ek, _, _)| *eh == h && eq(ek, key)) {
            let (_, _, v, _) = bucket.remove(pos);
            self.len -= 1;
            self.mod_count += 1;
            Some(v)
        } else {
            None
        }
    }

    pub fn iter(&self) -> std::vec::IntoIter<(&Value, &Value)> {
        if let Some(t) = &self.tree {
            t.entries.iter().map(|(k, v)| (k, v)).collect::<Vec<_>>().into_iter()
        } else if self.linked {
            let mut items: Vec<(u64, &Value, &Value)> = Vec::with_capacity(self.len);
            for b in &self.buckets {
                for (_, k, v, seq) in b {
                    items.push((*seq, k, v));
                }
            }
            items.sort_by_key(|(seq, _, _)| *seq);
            let ordered: Vec<(&Value, &Value)> = items.into_iter().map(|(_, k, v)| (k, v)).collect();
            if self.legacy {
                return hashtable_order(ordered).into_iter();
            }
            ordered.into_iter()
        } else {
            let mut ordered: Vec<(&Value, &Value)> = Vec::with_capacity(self.len);
            for b in &self.buckets {
                for (_, k, v, _) in b {
                    ordered.push((k, v));
                }
            }
            ordered.into_iter()
        }
    }

    /// ビューの中身を、`fresh` のものに置き換える
    pub fn replace_contents(&mut self, fresh: &Self) {
        self.buckets.clone_from(&fresh.buckets);
        self.tree.clone_from(&fresh.tree);
        self.next_seq = fresh.next_seq;
        if self.len != fresh.len {
            self.mod_count += 1;
        }
        if let Some(t) = &self.tree {
            t.cursor.replace(None);
        }
        self.version += 1;
        self.len = fresh.len;
    }

    pub fn keys(&self) -> Vec<Value> {
        self.iter().map(|(k, _)| k.clone()).collect()
    }

    pub fn values(&self) -> Vec<Value> {
        self.iter().map(|(_, v)| v.clone()).collect()
    }

    pub fn entries(&self) -> Vec<(Value, Value)> {
        self.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }
}

/// 独自に実装したハッシュ集合。表示の順序が `HashSet` と同じになるように、表の大きさと要素の置き場所の決め方を合わせてある。
/// with optional insertion-order preservation (`LinkedHashSet` / `Map.entrySet()` / `Map.keySet()`).
#[derive(Debug, Clone)]
pub struct JavaHashSet {
    buckets: Vec<Vec<(u32, Value, u64)>>,
    len: usize,
    linked: bool,
    tree: Option<TreeEntries<()>>,
    next_seq: u64,
    pub backing_map: Option<Rc<RefCell<JavaHashMap>>>,
    /// `entrySet()` か（`backing_map` があるとき）
    is_entry_set: bool,
    /// 最後に取り込んだときの、`backing_map` の版
    seen: u64,
    pub immutable: bool,
    /// `Set.of` や `Map.of` のように、`contains(null)` や `get(null)` も例外になるか
    pub rejects_null: bool,
    pub mod_count: u64,
    /// 中身が変わるたびに増える（値だけの変更も数える）
    pub version: u64,
    pub view: ViewSlot,
    pub label: ClassLabel,
    /// 最初に作る表の大きさ（0 なら 16）
    initial_cap: usize,
}

impl Default for JavaHashSet {
    fn default() -> Self {
        Self::new()
    }
}

impl JavaHashSet {
    /// `map.keySet()` などのビューのクラス名
    pub(crate) fn view_class(&self) -> Option<&'static str> {
        let map = self.backing_map.as_ref()?.borrow();
        let names = map.view_classes()?;
        Some(if self.is_entry_set { names[1] } else { names[0] })
    }

    pub fn new() -> Self {
        Self {
            buckets: Vec::new(),
            len: 0,
            linked: false,
            tree: None,
            next_seq: 0,
            backing_map: None,
            is_entry_set: false,
            seen: 0,
            immutable: false,
            rejects_null: false,
            mod_count: 0,
            version: 0,
            view: ViewSlot::default(),
            label: ClassLabel::default(),
            initial_cap: 0,
        }
    }

    pub fn new_linked() -> Self {
        Self {
            buckets: Vec::new(),
            len: 0,
            linked: true,
            tree: None,
            next_seq: 0,
            backing_map: None,
            is_entry_set: false,
            seen: 0,
            immutable: false,
            rejects_null: false,
            mod_count: 0,
            version: 0,
            view: ViewSlot::default(),
            label: ClassLabel::default(),
            initial_cap: 0,
        }
    }

    pub fn new_sorted(comparator: Option<Value>) -> Self {
        Self {
            buckets: Vec::new(),
            len: 0,
            linked: false,
            tree: Some(TreeEntries::new(comparator)),
            next_seq: 0,
            backing_map: None,
            is_entry_set: false,
            seen: 0,
            immutable: false,
            rejects_null: false,
            mod_count: 0,
            version: 0,
            view: ViewSlot::default(),
            label: ClassLabel::default(),
            initial_cap: 0,
        }
    }

    pub fn current_mod_count(&self) -> u64 {
        if let Some(ref map) = self.backing_map {
            map.borrow().current_mod_count()
        } else {
            self.mod_count
        }
    }

    pub fn from_elems(elems: Vec<Value>) -> Self {
        let mut s = Self::new();
        for e in elems {
            s.add_with(e, |a, b| a.equals(b));
        }
        s
    }

    pub fn from_ordered_elems(elems: Vec<Value>) -> Self {
        let mut s = Self::new_linked();
        for e in elems {
            s.add_with(e, |a, b| a.equals(b));
        }
        s
    }

    /// ビューの中身を、`fresh` のものに置き換える
    pub fn replace_contents(&mut self, fresh: &Self) {
        self.buckets.clone_from(&fresh.buckets);
        self.tree.clone_from(&fresh.tree);
        self.next_seq = fresh.next_seq;
        self.mod_count += 1;
        self.version += 1;
        self.len = fresh.len;
    }

    pub fn from_map_keys(map: Rc<RefCell<JavaHashMap>>) -> Self {
        let mut s = Self::from_ordered_elems(map.borrow().keys());
        s.seen = map.borrow().version;
        s.backing_map = Some(map);
        s
    }

    /// `keySet()` や `entrySet()` に、元の Map の変更を取り込む
    pub fn refresh_from_map(&mut self, map: &Rc<RefCell<JavaHashMap>>) {
        if self.seen != map.borrow().version {
            let fresh = if self.is_entry_set { Self::from_map_entries(map.clone()) } else { Self::from_map_keys(map.clone()) };
            self.replace_contents(&fresh);
            self.seen = fresh.seen;
        }
    }

    /// 元の Map からも同じ要素を取り除いたので、取り込み直さなくてよい
    pub fn mark_synced(&mut self) {
        if let Some(map) = &self.backing_map {
            self.seen = map.borrow().version;
        }
    }

    pub fn from_map_entries(map: Rc<RefCell<JavaHashMap>>) -> Self {
        let mut s = Self::new_linked();
        {
            let m = map.borrow();
            for (k, v) in m.iter() {
                let entry = Value::Native(NativeValue::MapEntry(Rc::new(crate::value::MapEntry {
                    key: k.clone(),
                    value: RefCell::new(v.clone()),
                    map: Some(map.clone()),
                    seen: std::cell::Cell::new(m.version),
                    is_immutable: m.immutable,
                })));
                s.add_with(entry, |a, b| a.equals(b));
            }
        }
        s.is_entry_set = true;
        s.seen = map.borrow().version;
        s.backing_map = Some(map);
        s
    }

    pub fn is_linked(&self) -> bool {
        self.linked
    }

    pub fn is_sorted(&self) -> bool {
        self.tree.is_some()
    }

    pub fn comparator(&self) -> Option<Value> {
        self.tree.as_ref().and_then(|t| t.comparator.clone())
    }

    /// 順序付きのとき、`i` 番目のキー
    pub fn key_at(&self, i: usize) -> Option<Value> {
        self.tree.as_ref()?.entries.get(i).map(|(k, _)| k.clone())
    }

    pub fn set_cursor(&self, key: Value, pos: Result<usize, usize>) {
        if let Some(t) = &self.tree {
            *t.cursor.borrow_mut() = Some((key, pos, self.mod_count));
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.version += 1;
        if self.len > 0 {
            self.mod_count += 1;
        }
        for b in &mut self.buckets {
            b.clear();
        }
        if let Some(t) = &mut self.tree {
            t.entries.clear();
        }
        self.len = 0;
        self.next_seq = 0;
        if let Some(ref map) = self.backing_map {
            map.borrow_mut().clear();
        }
        self.mark_synced();
    }

    /// `clone()`。`HashMap` と `HashSet` は、要素の数に合わせた大きさの表に入れ直すので、並びが変わることがある
    pub(crate) fn duplicate(&self) -> Self {
        let mut copy = self.clone();
        if self.linked || self.tree.is_some() {
            return copy;
        }
        let size = if self.len == 0 { 16 } else { capacity_for(self.len).next_power_of_two() };
        let mut buckets = vec![Vec::new(); size];
        for (h, v, seq) in self.buckets.iter().flatten() {
            buckets[*h as usize & (size - 1)].push((*h, v.clone(), *seq));
        }
        copy.buckets = buckets;
        copy
    }

    /// `new HashMap(cap)` のように、最初の表の大きさを決める
    pub fn set_initial_capacity(&mut self, cap: usize) {
        self.initial_cap = self.initial_cap.max(cap.max(1).next_power_of_two());
    }

    fn ensure_cap(&mut self) {
        let cap = self.buckets.len();
        let threshold = (cap * 3) / 4;
        if self.len > threshold {
            self.resize(cap * 2);
        }
    }

    fn resize(&mut self, new_cap: usize) {
        let mut new_buckets: Vec<Vec<(u32, Value, u64)>> = vec![Vec::new(); new_cap];
        let mask = new_cap - 1;
        for bucket in self.buckets.drain(..) {
            for (h, v, seq) in bucket {
                let idx = (h as usize) & mask;
                new_buckets[idx].push((h, v, seq));
            }
        }
        self.buckets = new_buckets;
    }

    fn tree_add(&mut self, val: Value) -> bool {
        self.version += 1;
        let Some(t) = self.tree.as_mut() else {
            return false;
        };
        let Err(i) = t.find(&val, self.mod_count) else {
            return false;
        };
        t.entries.insert(i, (val, ()));
        self.len += 1;
        self.mod_count += 1;
        true
    }

    fn tree_remove(&mut self, val: &Value) -> bool {
        self.version += 1;
        let Some(t) = self.tree.as_mut() else {
            return false;
        };
        let Ok(i) = t.find(val, self.mod_count) else {
            return false;
        };
        t.entries.remove(i);
        self.len -= 1;
        self.mod_count += 1;
        true
    }

    pub fn add_with_hash<E, F>(&mut self, h: u32, val: Value, mut eq: F) -> Result<bool, E>
    where
        F: FnMut(&Value, &Value) -> Result<bool, E>,
    {
        self.version += 1;
        if self.tree.is_some() {
            return Ok(self.tree_add(val));
        }
        if self.buckets.is_empty() {
            self.buckets = vec![Vec::new(); first_cap(self.initial_cap)];
        }
        let mask = self.buckets.len() - 1;
        let idx = (h as usize) & mask;
        for (eh, ev, _) in &self.buckets[idx] {
            if *eh == h && eq(ev, &val)? {
                return Ok(false);
            }
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        self.buckets[idx].push((h, val, seq));
        self.len += 1;
        self.mod_count += 1;
        self.ensure_cap();
        Ok(true)
    }

    pub fn contains_with_hash<E, F>(&self, h: u32, val: &Value, mut eq: F) -> Result<bool, E>
    where
        F: FnMut(&Value, &Value) -> Result<bool, E>,
    {
        if let Some(t) = &self.tree {
            return Ok(t.find(val, self.mod_count).is_ok());
        }
        if self.buckets.is_empty() {
            return Ok(false);
        }
        let idx = (h as usize) & (self.buckets.len() - 1);
        for (eh, ev, _) in &self.buckets[idx] {
            if *eh == h && eq(ev, val)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn remove_with_hash<E, F>(&mut self, h: u32, val: &Value, mut eq: F) -> Result<bool, E>
    where
        F: FnMut(&Value, &Value) -> Result<bool, E>,
    {
        self.version += 1;
        if self.tree.is_some() {
            return Ok(self.tree_remove(val));
        }
        if self.buckets.is_empty() {
            return Ok(false);
        }
        let idx = (h as usize) & (self.buckets.len() - 1);
        let mut found_pos = None;
        for (pos, (eh, ev, _)) in self.buckets[idx].iter().enumerate() {
            if *eh == h && eq(ev, val)? {
                found_pos = Some(pos);
                break;
            }
        }
        if let Some(pos) = found_pos {
            self.buckets[idx].remove(pos);
            self.len -= 1;
            self.mod_count += 1;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn add_with<F>(&mut self, val: Value, eq: F) -> bool
    where
        F: Fn(&Value, &Value) -> bool,
    {
        self.version += 1;
        if self.tree.is_some() {
            return self.tree_add(val);
        }
        if self.buckets.is_empty() {
            self.buckets = vec![Vec::new(); first_cap(self.initial_cap)];
        }
        let h = jdk_spread(&val);
        let idx = (h as usize) & (self.buckets.len() - 1);
        for (eh, ev, _) in &self.buckets[idx] {
            if *eh == h && eq(ev, &val) {
                return false;
            }
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        self.buckets[idx].push((h, val, seq));
        self.len += 1;
        self.mod_count += 1;
        self.ensure_cap();
        true
    }

    pub fn contains_with<F>(&self, val: &Value, eq: F) -> bool
    where
        F: Fn(&Value, &Value) -> bool,
    {
        if let Some(t) = &self.tree {
            return t.find(val, self.mod_count).is_ok();
        }
        if self.buckets.is_empty() {
            return false;
        }
        let h = jdk_spread(val);
        let idx = (h as usize) & (self.buckets.len() - 1);
        self.buckets[idx].iter().any(|(eh, ev, _)| *eh == h && eq(ev, val))
    }

    pub fn remove_with<F>(&mut self, val: &Value, eq: F) -> bool
    where
        F: Fn(&Value, &Value) -> bool,
    {
        self.version += 1;
        if self.tree.is_some() {
            return self.tree_remove(val);
        }
        if self.buckets.is_empty() {
            return false;
        }
        let h = jdk_spread(val);
        let idx = (h as usize) & (self.buckets.len() - 1);
        let bucket = &mut self.buckets[idx];
        if let Some(pos) = bucket.iter().position(|(eh, ev, _)| *eh == h && eq(ev, val)) {
            let (_, removed, _) = bucket.remove(pos);
            self.len -= 1;
            self.mod_count += 1;
            if let Some(ref map) = self.backing_map {
                if let Value::Native(NativeValue::MapEntry(pair)) = removed {
                    map.borrow_mut().remove_with(&pair.key, |a, b| a.equals(b));
                }
            }
            true
        } else {
            false
        }
    }

    pub fn retain<F>(&mut self, mut keep: F) -> bool
    where
        F: FnMut(&Value) -> bool,
    {
        self.version += 1;
        let before = self.len;
        let mut new_len = 0;
        for b in &mut self.buckets {
            b.retain(|(_, v, _)| keep(v));
            new_len += b.len();
        }
        if let Some(t) = &mut self.tree {
            t.entries.retain(|(k, _)| keep(k));
            new_len = t.entries.len();
        }
        self.len = new_len;
        if self.len != before {
            self.mod_count += 1;
            true
        } else {
            false
        }
    }

    pub fn iter(&self) -> std::vec::IntoIter<&Value> {
        if let Some(t) = &self.tree {
            t.entries.iter().map(|(k, _)| k).collect::<Vec<_>>().into_iter()
        } else if self.linked {
            let mut items: Vec<(u64, &Value)> = Vec::with_capacity(self.len);
            for b in &self.buckets {
                for (_, v, seq) in b {
                    items.push((*seq, v));
                }
            }
            items.sort_by_key(|(seq, _)| *seq);
            let ordered: Vec<&Value> = items.into_iter().map(|(_, v)| v).collect();
            ordered.into_iter()
        } else {
            let mut ordered: Vec<&Value> = Vec::with_capacity(self.len);
            for b in &self.buckets {
                for (_, v, _) in b {
                    ordered.push(v);
                }
            }
            ordered.into_iter()
        }
    }

    pub fn to_vec(&self) -> Vec<Value> {
        self.iter().cloned().collect()
    }
}
