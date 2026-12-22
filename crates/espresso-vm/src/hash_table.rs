use crate::value::Value;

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

/// O(1) hash table reproducing OpenJDK `HashMap` bucket sizing, spreading, and iteration order.
#[derive(Debug, Clone)]
pub struct JavaHashMap {
    buckets: Vec<Vec<(u32, Value, Value)>>,
    len: usize,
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
        for b in &mut self.buckets {
            b.clear();
        }
        self.len = 0;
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
        let mut new_buckets: Vec<Vec<(u32, Value, Value)>> = vec![Vec::new(); new_cap];
        let mask = new_cap - 1;
        for bucket in self.buckets.drain(..) {
            for (h, k, v) in bucket {
                let idx = (h as usize) & mask;
                new_buckets[idx].push((h, k, v));
            }
        }
        self.buckets = new_buckets;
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
        for (eh, ek, ev) in &mut self.buckets[idx] {
            if *eh == h && eq(ek, &key) {
                let prev = std::mem::replace(ev, value);
                return Some(prev);
            }
        }
        self.buckets[idx].push((h, key, value));
        self.len += 1;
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
        for (eh, ek, ev) in &self.buckets[idx] {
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
            .any(|b| b.iter().any(|(_, _, ev)| eq(ev, val)))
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
        if let Some(pos) = bucket.iter().position(|(eh, ek, _)| *eh == h && eq(ek, key)) {
            let (_, _, v) = bucket.remove(pos);
            self.len -= 1;
            Some(v)
        } else {
            None
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Value, &Value)> {
        self.buckets
            .iter()
            .flat_map(|b| b.iter().map(|(_, k, v)| (k, v)))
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

/// O(1) hash set reproducing OpenJDK `HashSet` bucket sizing, spreading, and iteration order.
#[derive(Debug, Clone)]
pub struct JavaHashSet {
    buckets: Vec<Vec<(u32, Value)>>,
    len: usize,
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
        }
    }

    pub fn from_elems(elems: Vec<Value>) -> Self {
        let mut s = Self::new();
        for e in elems {
            s.add_with(e, |a, b| a.equals(b));
        }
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
        for b in &mut self.buckets {
            b.clear();
        }
        self.len = 0;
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
        let mut new_buckets: Vec<Vec<(u32, Value)>> = vec![Vec::new(); new_cap];
        let mask = new_cap - 1;
        for bucket in self.buckets.drain(..) {
            for (h, v) in bucket {
                let idx = (h as usize) & mask;
                new_buckets[idx].push((h, v));
            }
        }
        self.buckets = new_buckets;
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
        for (eh, ev) in &self.buckets[idx] {
            if *eh == h && eq(ev, &val) {
                return false;
            }
        }
        self.buckets[idx].push((h, val));
        self.len += 1;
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
        self.buckets[idx].iter().any(|(eh, ev)| *eh == h && eq(ev, val))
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
        if let Some(pos) = bucket.iter().position(|(eh, ev)| *eh == h && eq(ev, val)) {
            bucket.remove(pos);
            self.len -= 1;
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
            b.retain(|(_, v)| keep(v));
            new_len += b.len();
        }
        self.len = new_len;
        self.len != before
    }

    pub fn iter(&self) -> impl Iterator<Item = &Value> {
        self.buckets.iter().flat_map(|b| b.iter().map(|(_, v)| v))
    }

    pub fn to_vec(&self) -> Vec<Value> {
        self.iter().cloned().collect()
    }
}
