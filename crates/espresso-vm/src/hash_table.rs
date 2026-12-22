use std::cell::RefCell;
use std::rc::Rc;

use crate::value::{NativeValue, Value};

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
        Value::Str(s) => {
            let mut h: i32 = 0;
            for u in s.encode_utf16() {
                h = h.wrapping_mul(31).wrapping_add(u as i32);
            }
            h
        }
        Value::Array(rc) | Value::List(rc) => {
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
        Value::Object { class_id, fields } => {
            let mut h: i32 = (*class_id as i32).wrapping_mul(31);
            for f in fields.borrow().iter() {
                h = h.wrapping_mul(31).wrapping_add(java_hash_code(f));
            }
            h
        }
        Value::Optional(opt) => opt.as_deref().map(java_hash_code).unwrap_or(0),
        other => {
            let s = other.to_java_string();
            let mut h: i32 = 0;
            for u in s.encode_utf16() {
                h = h.wrapping_mul(31).wrapping_add(u as i32);
            }
            h
        }
    }
}

/// OpenJDK `HashMap.hash(Object key)`: `(h = key.hashCode()) ^ (h >>> 16)`.
#[inline]
fn jdk_spread(v: &Value) -> u32 {
    let h = java_hash_code(v) as u32;
    h ^ (h >> 16)
}

/// O(1) hash table reproducing OpenJDK `HashMap` bucket sizing, spreading, and iteration order,
/// with optional insertion-order preservation for `LinkedHashMap`.
#[derive(Debug, Clone)]
pub struct JavaHashMap {
    buckets: Vec<Vec<(u32, Value, Value, u64)>>,
    len: usize,
    linked: bool,
    sorted: bool,
    next_seq: u64,
    pub immutable: bool,
    pub mod_count: u64,
}

impl Default for JavaHashMap {
    fn default() -> Self {
        Self::new()
    }
}

impl JavaHashMap {
    pub fn new() -> Self {
        Self {
            buckets: Vec::new(),
            len: 0,
            linked: false,
            sorted: false,
            next_seq: 0,
            immutable: false,
            mod_count: 0,
        }
    }

    pub fn new_linked() -> Self {
        Self {
            buckets: Vec::new(),
            len: 0,
            linked: true,
            sorted: false,
            next_seq: 0,
            immutable: false,
            mod_count: 0,
        }
    }

    pub fn new_sorted() -> Self {
        Self {
            buckets: Vec::new(),
            len: 0,
            linked: false,
            sorted: true,
            next_seq: 0,
            immutable: false,
            mod_count: 0,
        }
    }

    pub fn from_entries(entries: Vec<(Value, Value)>) -> Self {
        let mut m = Self::new();
        for (k, v) in entries {
            m.put_with(k, v, |a, b| a.equals(b));
        }
        m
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
        if self.len > 0 {
            self.mod_count += 1;
        }
        for b in &mut self.buckets {
            b.clear();
        }
        self.len = 0;
        self.next_seq = 0;
    }

    fn ensure_cap(&mut self) {
        if self.buckets.is_empty() {
            self.buckets = vec![Vec::new(); 16];
            return;
        }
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

    pub fn put_with_hash<E, F>(&mut self, h: u32, key: Value, value: Value, mut eq: F) -> Result<Option<Value>, E>
    where
        F: FnMut(&Value, &Value) -> Result<bool, E>,
    {
        if self.buckets.is_empty() {
            self.buckets = vec![Vec::new(); 16];
        }
        let mask = self.buckets.len() - 1;
        let idx = (h as usize) & mask;
        for (eh, ek, ev, _) in &mut self.buckets[idx] {
            if *eh == h && eq(ek, &key)? {
                let prev = std::mem::replace(ev, value);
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

    pub fn get_with_hash<E, F>(&self, h: u32, key: &Value, mut eq: F) -> Result<Option<Value>, E>
    where
        F: FnMut(&Value, &Value) -> Result<bool, E>,
    {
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
        if self.buckets.is_empty() {
            self.buckets = vec![Vec::new(); 16];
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
        self.buckets
            .iter()
            .any(|b| b.iter().any(|(_, _, ev, _)| eq(ev, val)))
    }

    pub fn remove_with<F>(&mut self, key: &Value, eq: F) -> Option<Value>
    where
        F: Fn(&Value, &Value) -> bool,
    {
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
        if self.sorted {
            let mut ordered: Vec<(&Value, &Value)> = Vec::with_capacity(self.len);
            for b in &self.buckets {
                for (_, k, v, _) in b {
                    ordered.push((k, v));
                }
            }
            ordered.sort_by(|(k1, _), (k2, _)| crate::vm::compare_sortable_values(k1, k2));
            ordered.into_iter()
        } else if self.linked {
            let mut items: Vec<(u64, &Value, &Value)> = Vec::with_capacity(self.len);
            for b in &self.buckets {
                for (_, k, v, seq) in b {
                    items.push((*seq, k, v));
                }
            }
            items.sort_by_key(|(seq, _, _)| *seq);
            let ordered: Vec<(&Value, &Value)> = items.into_iter().map(|(_, k, v)| (k, v)).collect();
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

/// O(1) hash set reproducing OpenJDK `HashSet` bucket sizing, spreading, and iteration order,
/// with optional insertion-order preservation (`LinkedHashSet` / `Map.entrySet()` / `Map.keySet()`).
#[derive(Debug, Clone)]
pub struct JavaHashSet {
    buckets: Vec<Vec<(u32, Value, u64)>>,
    len: usize,
    linked: bool,
    sorted: bool,
    next_seq: u64,
    pub backing_map: Option<Rc<RefCell<JavaHashMap>>>,
    pub immutable: bool,
    pub mod_count: u64,
}

impl Default for JavaHashSet {
    fn default() -> Self {
        Self::new()
    }
}

impl JavaHashSet {
    pub fn new() -> Self {
        Self {
            buckets: Vec::new(),
            len: 0,
            linked: false,
            sorted: false,
            next_seq: 0,
            backing_map: None,
            immutable: false,
            mod_count: 0,
        }
    }

    pub fn new_linked() -> Self {
        Self {
            buckets: Vec::new(),
            len: 0,
            linked: true,
            sorted: false,
            next_seq: 0,
            backing_map: None,
            immutable: false,
            mod_count: 0,
        }
    }

    pub fn new_sorted() -> Self {
        Self {
            buckets: Vec::new(),
            len: 0,
            linked: false,
            sorted: true,
            next_seq: 0,
            backing_map: None,
            immutable: false,
            mod_count: 0,
        }
    }

    pub fn current_mod_count(&self) -> u64 {
        if let Some(ref map) = self.backing_map {
            map.borrow().mod_count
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

    pub fn from_map_entries(map: Rc<RefCell<JavaHashMap>>) -> Self {
        let mut s = Self::new_linked();
        {
            let m = map.borrow();
            for (k, v) in m.iter() {
                let entry = Value::Native(NativeValue::MapEntry(Box::new((k.clone(), v.clone()))));
                s.add_with(entry, |a, b| a.equals(b));
            }
        }
        s.backing_map = Some(map);
        s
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
        if self.len > 0 {
            self.mod_count += 1;
        }
        for b in &mut self.buckets {
            b.clear();
        }
        self.len = 0;
        self.next_seq = 0;
        if let Some(ref map) = self.backing_map {
            map.borrow_mut().clear();
        }
    }

    fn ensure_cap(&mut self) {
        if self.buckets.is_empty() {
            self.buckets = vec![Vec::new(); 16];
            return;
        }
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

    pub fn add_with_hash<E, F>(&mut self, h: u32, val: Value, mut eq: F) -> Result<bool, E>
    where
        F: FnMut(&Value, &Value) -> Result<bool, E>,
    {
        if self.buckets.is_empty() {
            self.buckets = vec![Vec::new(); 16];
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
        if self.buckets.is_empty() {
            self.buckets = vec![Vec::new(); 16];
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
                    map.borrow_mut().remove_with(&pair.0, |a, b| a.equals(b));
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
        let before = self.len;
        let mut new_len = 0;
        for b in &mut self.buckets {
            b.retain(|(_, v, _)| keep(v));
            new_len += b.len();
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
        if self.sorted {
            let mut ordered: Vec<&Value> = Vec::with_capacity(self.len);
            for b in &self.buckets {
                for (_, v, _) in b {
                    ordered.push(v);
                }
            }
            ordered.sort_by(|a, b| crate::vm::compare_sortable_values(a, b));
            ordered.into_iter()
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
