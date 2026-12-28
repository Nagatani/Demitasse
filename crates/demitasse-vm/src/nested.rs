//! 入れ子になったコレクションや record の `equals`・`hashCode`・`toString`。
//! 何千段も入れ子にできるように、再帰ではなく繰り返しでたどる

use demitasse_core::bytecode::BytecodeProgram;

use crate::value::{NativeValue, Value};
use crate::vm::{Vm, VmOutcome};

/// たどれる入れ子の深さ。超えたら `StackOverflowError` にする
const MAX_VALUE_DEPTH: usize = 10_000;

/// `Set` の比較や、Map のキーの比較では再帰する。その深さの上限
const MAX_NESTED_COMPARISONS: usize = 300;

/// 表示の途中の、コレクションなど
struct Frame {
    owner: Value,
    items: std::vec::IntoIter<Value>,
    /// すでに表示した要素の数
    shown: usize,
    /// record の成分の名前
    names: Vec<String>,
    /// 要素が、キーと値の組になっているか
    is_pairs: bool,
    close: &'static str,
}

/// 表示の始まりの文字列と、中の要素。中に要素を持たない値なら `None`
fn open_value(program: &BytecodeProgram, value: &Value) -> Option<(String, Frame)> {
    let mut frame = Frame {
        owner: value.clone(),
        items: Vec::new().into_iter(),
        shown: 0,
        names: Vec::new(),
        is_pairs: false,
        close: "]",
    };
    let mut open = "[".to_string();
    let pairs = |entries: Vec<(Value, Value)>| entries.into_iter().flat_map(|(k, v)| [k, v]).collect();
    let items: Vec<Value> = match value {
        Value::List(rc) => rc.borrow().clone(),
        Value::Set(rc) => rc.borrow().to_vec(),
        Value::Native(NativeValue::PriorityQueue(queue)) => queue.borrow().items.borrow().clone(),
        Value::Map(rc) => {
            (open, frame.close, frame.is_pairs) = ("{".to_string(), "}", true);
            pairs(rc.borrow().entries())
        }
        Value::Native(NativeValue::MapEntry(entry)) => {
            (open, frame.close, frame.is_pairs) = (String::new(), "", true);
            vec![entry.key.clone(), entry.value()]
        }
        Value::Optional(Some(item)) => {
            open = "Optional[".to_string();
            vec![(**item).clone()]
        }
        Value::Object { class_id, fields } => {
            let class = program.classes.get(usize::from(*class_id)).filter(|class| class.is_record)?;
            open = format!("{}[", class.name);
            frame.names = class.field_names.clone();
            fields.borrow().iter().take(class.field_names.len()).cloned().collect()
        }
        _ => return None,
    };
    frame.items = items.into_iter();
    Some((open, frame))
}

/// `value` を表示する。`text_of` は、中の要素をたどらずに表示できる値なら、その文字列を返す。
/// 入れ子が深すぎるときは `Err(None)`
fn render<E>(
    program: &BytecodeProgram,
    value: &Value,
    text_of: &mut dyn FnMut(&Value) -> Result<Option<String>, E>,
) -> Result<String, Option<E>> {
    let mut out = String::new();
    let mut frames: Vec<Frame> = Vec::new();
    let mut next = Some(value.clone());
    loop {
        if let Some(value) = next.take() {
            match text_of(&value).map_err(Some)? {
                Some(text) => out.push_str(&text),
                None => {
                    if frames.len() >= MAX_VALUE_DEPTH {
                        return Err(None);
                    }
                    if let Some((open, frame)) = open_value(program, &value) {
                        out.push_str(&open);
                        frames.push(frame);
                    }
                }
            }
        }
        let Some(frame) = frames.last_mut() else { return Ok(out) };
        let Some(item) = frame.items.next() else {
            out.push_str(frame.close);
            frames.pop();
            continue;
        };
        if frame.is_pairs && frame.shown % 2 == 1 {
            out.push('=');
        } else if frame.shown > 0 {
            out.push_str(", ");
        }
        if let Some(name) = frame.names.get(frame.shown) {
            out.push_str(name);
            out.push('=');
        }
        frame.shown += 1;
        if matches!(item, Value::List(_) | Value::Set(_) | Value::Map(_)) && item.equals(&frame.owner) {
            out.push_str(if frame.is_pairs { "(this Map)" } else { "(this Collection)" });
        } else {
            next = Some(item);
        }
    }
}

/// 中の要素をたどって表示する値か
fn has_items(program: &BytecodeProgram, value: &Value) -> bool {
    match value {
        Value::List(_) | Value::Set(_) | Value::Map(_) | Value::Optional(Some(_)) => true,
        Value::Native(native) => matches!(native, NativeValue::PriorityQueue(_) | NativeValue::MapEntry(_)),
        Value::Object { class_id, .. } => program.classes.get(usize::from(*class_id)).is_some_and(|class| class.is_record),
        _ => false,
    }
}

/// 比較の途中の、まだ比べていないもの
enum Comparison {
    Values(Value, Value),
    /// Map に、同じキーと値の組があるか
    Entry(std::rc::Rc<std::cell::RefCell<crate::hash_table::JavaHashMap>>, Value, Value),
}

/// ハッシュ値の計算の途中の、コレクションなど
struct Hashing {
    items: std::vec::IntoIter<Value>,
    result: i32,
    /// 要素の順番が結果に影響するか
    is_ordered: bool,
    /// 要素がキーと値の組のとき、値を待っているキーのハッシュ値
    key: Option<i32>,
    is_pairs: bool,
}

impl Hashing {
    fn new(seed: i32, items: Vec<Value>, is_ordered: bool, is_pairs: bool) -> Self {
        Self { items: items.into_iter(), result: seed, is_ordered, key: None, is_pairs }
    }

    fn add(&mut self, hash: i32) {
        if self.is_ordered {
            self.result = self.result.wrapping_mul(31).wrapping_add(hash);
        } else if !self.is_pairs {
            self.result = self.result.wrapping_add(hash);
        } else if let Some(key) = self.key.take() {
            self.result = self.result.wrapping_add(key ^ hash);
        } else {
            self.key = Some(hash);
        }
    }
}

enum HashStep {
    Done(i32),
    Items(Hashing),
}

impl Vm {
    fn value_too_deep(&mut self, line: u32) -> VmOutcome {
        let message = format!(
            "コレクションや record の入れ子の深さが上限（{MAX_VALUE_DEPTH}）を超えました。自分自身を含んでいませんか？"
        );
        self.raise_and_stop("StackOverflowError", None, message, line)
    }

    /// `toString()` の結果。中の要素に自作の `toString()` があれば、それを使う
    pub(crate) fn format_element_with_tostring(&mut self, value: &Value, line: u32) -> Result<String, VmOutcome> {
        if let Value::Closure(f) = value {
            // 関数型インターフェースを実装したオブジェクト
            if let crate::value::ClosureValue::Method { receiver, .. } = &**f {
                return self.format_element_with_tostring(receiver, line);
            }
        }
        if !matches!(value, Value::Object { .. }) && !has_items(&self.program, value) {
            return Ok(self.format_leaf(value));
        }
        let program = self.program.clone();
        let text = render(&program, value, &mut |value| {
            if let Some(text) = self.user_string(value, line)? {
                return Ok(Some(text));
            }
            if let Value::Closure(_) = value {
                return self.format_element_with_tostring(value, line).map(Some);
            }
            Ok((!has_items(&program, value)).then(|| self.format_leaf(value)))
        });
        text.map_err(|outcome| outcome.unwrap_or_else(|| self.value_too_deep(line)))
    }

    /// 表示する。自作の `toString()` は使わない
    pub(crate) fn format_value(&self, value: &Value) -> String {
        if !has_items(&self.program, value) {
            return self.format_leaf(value);
        }
        let text = render(&self.program, value, &mut |value| {
            Ok::<_, ()>((!has_items(&self.program, value)).then(|| self.format_leaf(value)))
        });
        text.unwrap_or_else(|_| "（入れ子が深すぎるため、表示できません）".to_string())
    }

    /// `equals` の結果
    pub(crate) fn values_equal_vm(&mut self, a: &Value, b: &Value, line: u32) -> Result<bool, VmOutcome> {
        if self.nested_comparisons >= MAX_NESTED_COMPARISONS {
            return Err(self.value_too_deep(line));
        }
        self.nested_comparisons += 1;
        let result = self.compare_all(a, b, line);
        self.nested_comparisons -= 1;
        result
    }

    fn compare_all(&mut self, a: &Value, b: &Value, line: u32) -> Result<bool, VmOutcome> {
        let mut waiting = Vec::new();
        if !self.compare_step(a, b, 0, &mut waiting, line)? {
            return Ok(false);
        }
        while let Some((comparison, depth)) = waiting.pop() {
            if depth > MAX_VALUE_DEPTH {
                return Err(self.value_too_deep(line));
            }
            let is_equal = match comparison {
                Comparison::Values(a, b) => self.compare_step(&a, &b, depth, &mut waiting, line)?,
                Comparison::Entry(map, key, value) => match self.map_get(&map, &key, line)? {
                    Some(other) => self.compare_step(&value, &other, depth, &mut waiting, line)?,
                    None => false,
                },
            };
            if !is_equal {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// 1段だけ比べる。中の要素は `waiting` に加える
    fn compare_step(
        &mut self,
        a: &Value,
        b: &Value,
        depth: usize,
        waiting: &mut Vec<(Comparison, usize)>,
        line: u32,
    ) -> Result<bool, VmOutcome> {
        if let Value::Object { class_id, .. } = a {
            if matches!(b, Value::Null) {
                return Ok(false);
            }
            if let Some(func_id) = self.find_vtable_method(*class_id, "equals(Object)") {
                let result = self.call_method_sync(func_id, vec![a.clone(), b.clone()], line)?;
                return Ok(result.as_bool().unwrap_or(false));
            }
        }
        let contents = (self.collection_contents(a), self.collection_contents(b));
        if contents.0.is_some() || contents.1.is_some() {
            let pair = Comparison::Values(contents.0.unwrap_or_else(|| a.clone()), contents.1.unwrap_or_else(|| b.clone()));
            waiting.push((pair, depth + 1));
            return Ok(true);
        }
        // 先に比べるものを、最後に入れる
        let mut add_pairs = |x: &[Value], y: &[Value]| {
            let pairs = x.iter().zip(y).rev();
            waiting.extend(pairs.map(|(x, y)| (Comparison::Values(x.clone(), y.clone()), depth + 1)));
            x.len() == y.len()
        };
        match (a, b) {
            // `Double.equals` は `==` と違い、NaN どうしは等しく、0.0 と -0.0 は等しくない
            (Value::Double(x), Value::Double(y)) => Ok(x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan())),
            (Value::Float(x), Value::Float(y)) => Ok(x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan())),
            (Value::List(_), Value::List(_)) | (Value::Set(_), Value::Set(_)) | (Value::Map(_), Value::Map(_)) if a.equals(b) => {
                Ok(true)
            }
            (Value::List(x), Value::List(y)) if x.is_deque() || y.is_deque() => Ok(false),
            (Value::List(x), Value::List(y)) => Ok(x.borrow().len() == y.borrow().len() && add_pairs(&x.borrow(), &y.borrow())),
            (Value::Set(x), Value::Set(y)) => {
                let (x, y) = (x.borrow().to_vec(), y.borrow().to_vec());
                Ok(x.len() == y.len() && self.contains_all(&y, &x, line)?)
            }
            (Value::Map(x), Value::Map(y)) => {
                let entries = x.borrow().entries();
                let is_same_size = entries.len() == y.borrow().len();
                let entries = entries.into_iter().rev();
                waiting.extend(entries.map(|(k, v)| (Comparison::Entry(y.clone(), k, v), depth + 1)));
                Ok(is_same_size)
            }
            (Value::Object { class_id: ca, fields: x }, Value::Object { class_id: cb, fields: y })
                if ca == cb && has_items(&self.program, a) =>
            {
                Ok(std::rc::Rc::ptr_eq(x, y) || add_pairs(&x.borrow(), &y.borrow()))
            }
            (Value::Optional(Some(x)), Value::Optional(Some(y))) => {
                Ok(add_pairs(std::slice::from_ref(x), std::slice::from_ref(y)))
            }
            (Value::Native(NativeValue::MapEntry(x)), Value::Native(NativeValue::MapEntry(y))) => {
                Ok(add_pairs(&[x.key.clone(), x.value()], &[y.key.clone(), y.value()]))
            }
            _ => Ok(a.equals(b)),
        }
    }

    /// `hashCode()` の値。自作の `hashCode()` があれば呼び出し、record とコレクションは中の値から求める
    pub(crate) fn value_hash(&mut self, value: &Value, line: u32) -> Result<i32, VmOutcome> {
        match self.hash_step(value, line)? {
            HashStep::Done(hash) => Ok(hash),
            HashStep::Items(hashing) => self.finish_hashing(hashing, line),
        }
    }

    pub(crate) fn combined_hash(&mut self, seed: i32, items: &[Value], line: u32) -> Result<i32, VmOutcome> {
        self.finish_hashing(Hashing::new(seed, items.to_vec(), true, false), line)
    }

    fn finish_hashing(&mut self, mut current: Hashing, line: u32) -> Result<i32, VmOutcome> {
        let mut outer = Vec::new();
        loop {
            match current.items.next() {
                Some(item) => match self.hash_step(&item, line)? {
                    HashStep::Done(hash) => current.add(hash),
                    HashStep::Items(_) if outer.len() >= MAX_VALUE_DEPTH => return Err(self.value_too_deep(line)),
                    HashStep::Items(inner) => outer.push(std::mem::replace(&mut current, inner)),
                },
                None => {
                    let hash = current.result;
                    let Some(parent) = outer.pop() else { return Ok(hash) };
                    current = parent;
                    current.add(hash);
                }
            }
        }
    }

    fn hash_step(&mut self, value: &Value, line: u32) -> Result<HashStep, VmOutcome> {
        let mut contents = None;
        if let Value::Object { class_id, .. } = value {
            let func_id = self.find_vtable_method(*class_id, "hashCode()").or_else(|| self.find_vtable_method(*class_id, "hashCode"));
            if let Some(func_id) = func_id {
                let result = self.call_method_sync(func_id, vec![value.clone()], line)?;
                return Ok(HashStep::Done(result.as_int().unwrap_or(0)));
            }
            contents = self.collection_contents(value);
        }
        let value = contents.as_ref().unwrap_or(value);
        Ok(HashStep::Items(match value {
            Value::Object { fields, .. } if has_items(&self.program, value) => {
                Hashing::new(0, fields.borrow().clone(), true, false)
            }
            Value::List(rc) if !rc.is_deque() => Hashing::new(1, rc.borrow().clone(), true, false),
            Value::Set(rc) => Hashing::new(0, rc.borrow().to_vec(), false, false),
            Value::Map(rc) => {
                Hashing::new(0, rc.borrow().entries().into_iter().flat_map(|(k, v)| [k, v]).collect(), false, true)
            }
            Value::Native(NativeValue::MapEntry(entry)) => {
                Hashing::new(0, vec![entry.key.clone(), entry.value()], false, true)
            }
            Value::Optional(Some(item)) => Hashing::new(0, vec![(**item).clone()], false, false),
            other => return Ok(HashStep::Done(crate::hash_table::java_hash_code(other))),
        }))
    }
}
