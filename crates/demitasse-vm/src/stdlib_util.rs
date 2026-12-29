use crate::value::{ClosureValue, identity_hash, NativeValue, StringJoinerState, Value};
use crate::value::ListClass;
use crate::hash_table::{JavaHashMap, JavaHashSet};
use crate::random::{JavaRandom, RandomKind};
use crate::stdlib_stream::{LazyStream, StreamOp, StreamSource};
use crate::vm::{compare_sortable_values, ListMutability, Vm, VmOutcome};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::rc::Rc;

fn new_tree_set(vm: &mut Vm, comparator: Option<Value>, items: Vec<Value>, line: u32) -> Result<Value, VmOutcome> {
    let set = Rc::new(RefCell::new(JavaHashSet::new_sorted(comparator)));
    for item in items {
        vm.set_add(&set, item, line)?;
    }
    Ok(Value::Set(set))
}

fn new_tree_map(
    vm: &mut Vm,
    comparator: Option<Value>,
    entries: Vec<(Value, Value)>,
    line: u32,
) -> Result<Value, VmOutcome> {
    let map = Rc::new(RefCell::new(JavaHashMap::new_sorted(comparator)));
    for (k, v) in entries {
        vm.map_put(&map, k, v, line)?;
    }
    Ok(Value::Map(map))
}

fn reversed_comparator(comparator: Option<Value>) -> Option<Value> {
    use crate::value::ClosureValue;
    Some(Value::Closure(Rc::new(match comparator {
        Some(Value::Closure(c)) => ClosureValue::Reversed(c),
        _ => ClosureValue::ReverseNatural,
    })))
}

/// 順に並んだ `keys` のうち、`target` 以上になる最初の位置と、`target` より大きくなる最初の位置
fn tree_bounds(
    vm: &mut Vm,
    keys: &[Value],
    comparator: Option<&Value>,
    target: &Value,
    line: u32,
) -> Result<(usize, usize), VmOutcome> {
    let mut lower = keys.len();
    for (i, key) in keys.iter().enumerate() {
        match vm.compare_with(comparator, key, target, line)? {
            Ordering::Less => {}
            Ordering::Equal => lower = lower.min(i),
            Ordering::Greater => return Ok((lower.min(i), i)),
        }
    }
    Ok((lower, keys.len()))
}

/// `floor` / `ceiling` / `higher` / `lower` に当たる位置
fn tree_neighbor(op: &str, (lower, upper): (usize, usize)) -> Option<usize> {
    match op {
        "ceiling" => Some(lower),
        "higher" => Some(upper),
        "floor" => upper.checked_sub(1),
        _ => lower.checked_sub(1),
    }
}

/// `head` / `tail` / `sub` の範囲
fn tree_range(
    vm: &mut Vm,
    op: &str,
    keys: &[Value],
    comparator: Option<&Value>,
    args: &[Value],
    line: u32,
) -> Result<std::ops::Range<usize>, VmOutcome> {
    let flag = |i: usize, default: bool| args.get(i).and_then(|v| v.as_bool()).unwrap_or(default);
    // (下限, 下限を含むか, 上限, 上限を含むか)
    let (from, from_inc, to, to_inc) = match op {
        "head" => (None, true, args.get(1), flag(2, false)),
        "tail" => (args.get(1), flag(2, true), None, false),
        _ if args.len() >= 5 => (args.get(1), flag(2, true), args.get(3), flag(4, false)),
        _ => (args.get(1), true, args.get(2), false),
    };
    if let (Some(from), Some(to)) = (from, to) {
        if vm.compare_with(comparator, from, to, line)?.is_gt() {
            let message = "fromKey > toKey".to_string();
            return vm.raise_exception("IllegalArgumentException", message, line).map_or(Ok(0..0), Err);
        }
    }
    let start = match from {
        None => 0,
        Some(v) => {
            let (lower, upper) = tree_bounds(vm, keys, comparator, v, line)?;
            if from_inc { lower } else { upper }
        }
    };
    let end = match to {
        None => keys.len(),
        Some(v) => {
            let (lower, upper) = tree_bounds(vm, keys, comparator, v, line)?;
            if to_inc { upper } else { lower }
        }
    };
    Ok(start..end.max(start))
}

/// Returns `Some(Ok(val))` if handled, `Some(Err(outcome))` if runtime error/exception,
/// or `None` if `name` does not belong to `stdlib_util`.
/// 配列の範囲 `from..to` が正しくなければ、例外を発生させる
fn check_array_range(vm: &mut Vm, from: i32, to: i32, len: usize, line: u32) -> Option<Result<Value, VmOutcome>> {
    let (ex_type, message) = if from > to {
        ("IllegalArgumentException", format!("fromIndex({from}) > toIndex({to})"))
    } else if from < 0 || to as usize > len {
        let index = if from < 0 { from } else { to };
        ("ArrayIndexOutOfBoundsException", format!("Array index out of range: {index}"))
    } else {
        return None;
    };
    Some(vm.raise_exception(ex_type, message, line).map_or(Ok(Value::Null), Err))
}

/// 例外の `addSuppressed`・`getSuppressed`・`initCause`。
/// 自作例外では、フィールド 1 に原因、2 に抑制された例外の一覧がある
fn throwable_state(vm: &mut Vm, name: &str, args: &[Value], line: u32) -> Option<Result<Value, VmOutcome>> {
    let receiver = args.first()?;
    let given = args.get(1).cloned().unwrap_or(Value::Null);
    let is_self = given.equals(receiver);
    let result = match (name, receiver) {
        ("Exception::addSuppressed", _) if is_self => Err(("IllegalArgumentException", "Self-suppression not permitted")),
        ("Exception::addSuppressed", _) if matches!(given, Value::Null) => {
            Err(("NullPointerException", "Cannot suppress a null exception."))
        }
        ("Exception::addSuppressed", Value::Exception { state, .. }) => {
            state.borrow_mut().suppressed.push(given);
            Ok(Value::Null)
        }
        ("Exception::addSuppressed", Value::Object { fields, .. }) => {
            let mut fields = fields.borrow_mut();
            match &fields[2] {
                Value::List(list) => list.borrow_mut().push(given),
                _ => fields[2] = Value::new_list(vec![given]),
            }
            Ok(Value::Null)
        }
        ("Exception::getSuppressed", Value::Exception { state, .. }) => {
            Ok(Value::new_array(state.borrow().suppressed.clone()))
        }
        ("Exception::getSuppressed", Value::Object { fields, .. }) => Ok(Value::new_array(match &fields.borrow()[2] {
            Value::List(list) => list.borrow().clone(),
            _ => Vec::new(),
        })),
        ("Exception::initCause", _) if is_self => Err(("IllegalArgumentException", "Self-causation not permitted")),
        ("Exception::initCause", Value::Exception { cause: None, state, .. }) if state.borrow().cause.is_none() => {
            state.borrow_mut().cause = Some(given);
            Ok(receiver.clone())
        }
        ("Exception::initCause", Value::Object { fields, .. }) if matches!(fields.borrow()[1], Value::Null) => {
            fields.borrow_mut()[1] = given;
            Ok(receiver.clone())
        }
        ("Exception::initCause", Value::Exception { .. } | Value::Object { .. }) => {
            Err(("IllegalStateException", "Can't overwrite cause"))
        }
        _ => {
            let message = "null の例外のメソッドを呼び出しました（NullPointerException）".to_string();
            return Some(Err(vm.raise_and_stop("NullPointerException", None, message, line)));
        }
    };
    Some(match result {
        Ok(value) => Ok(value),
        Err((ex_type, message)) => {
            vm.raise_exception(ex_type, message.to_string(), line).map_or(Ok(Value::Null), Err)
        }
    })
}

/// `computeIfAbsent` や `merge` の処理。渡した関数の中からもう一度呼ぶ（再帰する）ことが多いので、
/// 使うスタックが小さくなるように、ほかの処理と分けてある
#[inline(never)]
pub(crate) fn call_map_compute(vm: &mut Vm, name: &str, args: &[Value], line: u32) -> Option<Result<Value, VmOutcome>> {
    match name {
        "Map::compute" => {
            if let (Some(Value::Map(rc)), Some(key), Some(Value::Closure(func))) =
                (args.first().cloned(), args.get(1).cloned(), args.get(2).cloned())
            {
                let existing = try_vm!(vm.map_get_for_compute(&rc, &key, line));
                let is_new = existing.is_none();
                let old_val = existing.unwrap_or(Value::Null);
                match vm.call_map_function(&rc, &func, vec![key.clone(), old_val], line) {
                    Ok(Value::Null) => {
                        try_vm!(vm.map_remove(&rc, &key, line));
                        return Some(Ok(Value::Null));
                    }
                    Ok(computed) => {
                        if is_new {
                            try_vm!(vm.map_insert_computed(&rc, key, computed.clone(), line));
                        } else {
                            try_vm!(vm.map_put(&rc, key, computed.clone(), line));
                        }
                        return Some(Ok(computed));
                    }
                    Err(outcome) => return Some(Err(outcome)),
                }
            }
            Some(Ok(Value::Null))
        }
        "Map::computeIfPresent" => {
            if let (Some(Value::Map(rc)), Some(key), Some(Value::Closure(func))) =
                (args.first().cloned(), args.get(1).cloned(), args.get(2).cloned())
            {
                let existing = try_vm!(vm.map_get(&rc, &key, line));
                if let Some(old_val) = existing {
                    if !matches!(old_val, Value::Null) {
                        match vm.call_map_function(&rc, &func, vec![key.clone(), old_val], line) {
                            Ok(Value::Null) => {
                                try_vm!(vm.map_remove(&rc, &key, line));
                                return Some(Ok(Value::Null));
                            }
                            Ok(computed) => {
                                try_vm!(vm.map_put(&rc, key, computed.clone(), line));
                                return Some(Ok(computed));
                            }
                            Err(outcome) => return Some(Err(outcome)),
                        }
                    }
                }
            }
            Some(Ok(Value::Null))
        }
        "Map::computeIfAbsent" => {
            if let (Some(Value::Map(rc)), Some(key), Some(Value::Closure(func))) =
                (args.first().cloned(), args.get(1).cloned(), args.get(2).cloned())
            {
                let existing = try_vm!(vm.map_get_for_compute(&rc, &key, line));
                let is_new = existing.is_none();
                if let Some(v) = existing.filter(|v| !matches!(v, Value::Null)) {
                    return Some(Ok(v));
                }
                let computed = try_vm!(vm.call_map_function(&rc, &func, vec![key.clone()], line));
                if !matches!(computed, Value::Null) {
                    if is_new {
                        try_vm!(vm.map_insert_computed(&rc, key, computed.clone(), line));
                    } else {
                        try_vm!(vm.map_put(&rc, key, computed.clone(), line));
                    }
                }
                return Some(Ok(computed));
            }
            Some(Ok(Value::Null))
        }
        "Map::merge" => {
            if let (Some(Value::Map(rc)), Some(key), Some(val), Some(Value::Closure(func))) = (
                args.first().cloned(),
                args.get(1).cloned(),
                args.get(2).cloned(),
                args.get(3).cloned(),
            ) {
                return Some(vm.map_merge(&rc, key, val, &func, line));
            }
            Some(Ok(Value::Null))
        }
        _ => None,
    }
}

/// `Map.forEach` と `Map.replaceAll`。途中で要素が増減したら、`TreeMap` はすぐに、ほかは最後に例外にする
fn for_each_entry<T>(
    vm: &mut Vm,
    map: &Rc<RefCell<JavaHashMap>>,
    line: u32,
    mut action: impl FnMut(&mut Vm, Value, Value) -> Result<T, VmOutcome>,
) -> Result<(), VmOutcome> {
    let count = map.borrow().current_mod_count();
    let before = vm.remember_count(count);
    let is_sorted = map.borrow().is_sorted();
    let entries = map.borrow().entries();
    for (k, v) in entries {
        let is_same = vm.is_replaying() || map.borrow().current_mod_count() == before;
        if !is_same && (is_sorted || vm.map_get(map, &k, line)?.is_none()) {
            continue;
        }
        action(vm, k, v)?;
    }
    vm.check_mod_count(map.borrow().current_mod_count() == before, line)
}

pub(crate) fn dispatch_util(
    vm: &mut Vm,
    name: &str,
    args: &[Value],
    line: u32,
) -> Option<Result<Value, VmOutcome>> {
    match name {
        // ===== java.util.Objects =====
        "Objects::equals" => {
            let a = args.first().unwrap_or(&Value::Null);
            let b = args.get(1).unwrap_or(&Value::Null);
            match vm.values_equal_vm(a, b, line) {
                Ok(eq) => Some(Ok(Value::Bool(eq))),
                Err(e) => Some(Err(e)),
            }
        }
        "Objects::deepEquals" => {
            let a = args.first().unwrap_or(&Value::Null);
            let b = args.get(1).unwrap_or(&Value::Null);
            Some(deep_equals(vm, a, b, line).map(Value::Bool))
        }
        "Objects::isNull" => {
            let a = args.first().unwrap_or(&Value::Null);
            Some(Ok(Value::Bool(matches!(a, Value::Null))))
        }
        "Objects::nonNull" => {
            let a = args.first().unwrap_or(&Value::Null);
            Some(Ok(Value::Bool(!matches!(a, Value::Null))))
        }
        "Objects::requireNonNull" => {
            let a = args.first().unwrap_or(&Value::Null);
            if matches!(a, Value::Null) {
                let jdk = args.get(1).map(|v| vm.format_value(v));
                let msg = jdk.clone().unwrap_or_else(|| "Objects.requireNonNull に null が渡されました".to_string());
                if let Some(outcome) = vm.raise_exception_jdk("NullPointerException", jdk, msg, line) {
                    return Some(Err(outcome));
                }
                return Some(Ok(Value::Null));
            }
            Some(Ok(a.clone()))
        }
        "Objects::checkIndex" => {
            let as_long = |i: usize| args.get(i).and_then(Value::as_long).unwrap_or(0);
            let (index, length) = (as_long(0), as_long(1));
            if (0..length).contains(&index) {
                return Some(Ok(args[0].clone()));
            }
            let message = format!("Index {index} out of bounds for length {length}");
            let shown = format!("添字 {index} は、長さ {length} の範囲の外です");
            let raised = vm.raise_exception_jdk("IndexOutOfBoundsException", Some(message), shown, line);
            Some(raised.map_or(Ok(Value::Null), Err))
        }
        "Objects::requireNonNullElse" => {
            let a = args.first().unwrap_or(&Value::Null);
            let def = args.get(1).unwrap_or(&Value::Null);
            if !matches!(a, Value::Null) {
                Some(Ok(a.clone()))
            } else if !matches!(def, Value::Null) {
                Some(Ok(def.clone()))
            } else {
                if let Some(outcome) = vm.raise_exception_jdk(
                    "NullPointerException",
                    Some("defaultObj".to_string()),
                    "Objects.requireNonNullElse のデフォルト値が null です".to_string(),
                    line,
                ) {
                    return Some(Err(outcome));
                }
                Some(Ok(Value::Null))
            }
        }
        "Objects::toString" => {
            let a = args.first().unwrap_or(&Value::Null);
            if matches!(a, Value::Null) {
                let def = args
                    .get(1)
                    .map(|v| vm.format_value(v))
                    .unwrap_or_else(|| "null".to_string());
                Some(Ok(Value::str(def)))
            } else {
                Some(vm.format_element_with_tostring(a, line).map(Value::str))
            }
        }
        "Map::removeEldestWhen" => {
            if let (Some(Value::Map(map)), Some(Value::Closure(rule))) = (args.first(), args.get(1)) {
                map.borrow_mut().eldest_rule = Some(rule.clone());
            }
            Some(Ok(Value::Null))
        }
        "Object::defaultToString" => {
            let value = args.first().unwrap_or(&Value::Null);
            Some(vm.default_string(value, line).map(|text| Value::str(text.unwrap_or_else(|| vm.format_value(value)))))
        }
        "Object::defaultHashCode" => {
            Some(Ok(Value::Int(crate::hash_table::java_hash_code(args.first().unwrap_or(&Value::Null)))))
        }
        "Object::defaultEquals" => Some(Ok(Value::Bool(match (args.first(), args.get(1)) {
            (Some(Value::Object { fields: a, .. }), Some(Value::Object { fields: b, .. })) => Rc::ptr_eq(a, b),
            _ => false,
        }))),
        "Object::clone" => {
            let Some(Value::Object { class_id, fields }) = args.first() else { return None };
            if !matches!(args.get(1), Some(Value::Bool(true))) {
                let name = vm.class_name_of(&args[0]);
                let message = format!("'{name}' は Cloneable を実装していないので、複製できません（CloneNotSupportedException）");
                return Some(Err(vm.raise_and_stop("CloneNotSupportedException", Some(name), message, line)));
            }
            let copied = fields.borrow().clone();
            Some(Ok(Value::Object { class_id: *class_id, fields: Rc::new(crate::value::Fields::new(copied)) }))
        }
        "System::identityHashCode" => {
            let hash = match args.first() {
                None | Some(Value::Null) => 0,
                Some(Value::List(rc)) => identity_hash(rc),
                Some(Value::Set(rc)) => identity_hash(rc),
                Some(Value::Map(rc)) => identity_hash(rc),
                Some(Value::Str(rc)) => identity_hash(rc),
                Some(other) => crate::hash_table::java_hash_code(other),
            };
            Some(Ok(Value::Int(hash)))
        }
        // Java で書いて補ったメソッドの、レシーバー
        "Extra::receiver" => {
            let label = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            Some(vm.reject_null(args.first()?, &label, line).map(|()| args[0].clone()))
        }
        "Objects::hashCode" => {
            let a = args.first().unwrap_or(&Value::Null);
            Some(vm.value_hash(a, line).map(Value::Int))
        }
        "Objects::compare" => {
            let (a, b) = (args.first().cloned()?, args.get(1).cloned()?);
            if a.ref_equals(&b) {
                return Some(Ok(Value::Int(0)));
            }
            let Some(Value::Closure(comparator)) = args.get(2).cloned() else {
                return Some(vm.natural_compare_result(&a, &b, line).map(Value::Int));
            };
            Some(vm.call_closure_sync(&comparator, vec![a, b], line))
        }
        "Objects::hash" => {
            Some(vm.combined_hash(1, args, line).map(Value::Int))
        }

        // ===== java.util.Collections =====
        "Collections::sort" => {
            if let Some(Value::List(rc)) = args.first() {
                let mut items = vm.remember_items(rc.borrow().clone());
                if let Some(comp) = args.get(1) {
                    if let Err(outcome) = vm.sort_values_with_comparator_value(&mut items, comp, line) {
                        return Some(Err(outcome));
                    }
                } else if let Err(outcome) = vm.sort_values_natural(&mut items, line) {
                    return Some(Err(outcome));
                }
                *rc.borrow_mut() = items;
            }
            Some(Ok(Value::Null))
        }
        "Collections::reverseOrder" => {
            Some(Ok(Value::Closure(Rc::new(crate::value::ClosureValue::ReverseNatural))))
        }
        "Collections::reverse" => {
            if let Some(Value::List(rc)) = args.first() {
                rc.borrow_mut().reverse();
            }
            Some(Ok(Value::Null))
        }
        "Collections::shuffle" => {
            if let Some(Value::List(rc)) = args.first() {
                let random = match args.get(1) {
                    Some(Value::Native(NativeValue::Random(r))) => r.clone(),
                    _ => Rc::new(RefCell::new(JavaRandom::new(vm.next_random_u64() as i64))),
                };
                let mut v = rc.borrow_mut();
                for i in (2..=v.len()).rev() {
                    let j = random.borrow_mut().next_int_bound(i as i32);
                    v.swap(i - 1, j as usize);
                }
            }
            Some(Ok(Value::Null))
        }
        "Collections::min" => {
            let items = extract_collection(args.first());
            if items.is_empty() {
                if let Some(o) = vm.raise_exception_jdk(
                    "NoSuchElementException",
                    None,
                    "空のコレクションから min を取得できません".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
                return Some(Ok(Value::Null));
            }
            let mut best = items[0].clone();
            for item in &items[1..] {
                match vm.compare_with(args.get(1), item, &best, line) {
                    Ok(Ordering::Less) => best = item.clone(),
                    Ok(_) => {}
                    Err(e) => return Some(Err(e)),
                }
            }
            Some(Ok(best))
        }
        "Collections::max" => {
            let items = extract_collection(args.first());
            if items.is_empty() {
                if let Some(o) = vm.raise_exception_jdk(
                    "NoSuchElementException",
                    None,
                    "空のコレクションから max を取得できません".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
                return Some(Ok(Value::Null));
            }
            let mut best = items[0].clone();
            for item in &items[1..] {
                match vm.compare_with(args.get(1), item, &best, line) {
                    Ok(Ordering::Greater) => best = item.clone(),
                    Ok(_) => {}
                    Err(e) => return Some(Err(e)),
                }
            }
            Some(Ok(best))
        }
        "Collections::frequency" => {
            let items = extract_collection(args.first());
            let target = args.get(1).unwrap_or(&Value::Null);
            let same = try_vm!(vm.filter_contained(items, std::slice::from_ref(target), true, line));
            Some(Ok(Value::Int(same.len() as i32)))
        }
        "Collections::rotate" => {
            if let Some(Value::List(list)) = args.first() {
                let mut items = list.borrow_mut();
                if !items.is_empty() {
                    let distance = args.get(1).and_then(Value::as_int).unwrap_or(0).rem_euclid(items.len() as i32);
                    items.rotate_right(distance as usize);
                }
            }
            Some(Ok(Value::Null))
        }
        "List::toArray" => {
            let mut items = extract_collection(args.first());
            if let Some(Value::Array(given)) = args.get(1) {
                let len = given.borrow().len();
                if items.len() <= len {
                    let mut given = given.borrow_mut();
                    if items.len() < len {
                        items.push(Value::Null);
                    }
                    for (slot, item) in given.iter_mut().zip(items) {
                        *slot = item;
                    }
                    return Some(Ok(args[1].clone()));
                }
            }
            Some(Ok(Value::new_array(items)))
        }
        "Collections::swap" => {
            if let Some(Value::List(rc)) = args.first() {
                let (i, j) = (args.get(1)?.as_int()?, args.get(2)?.as_int()?);
                let len = rc.borrow().len();
                let is_outside = |i: &i32| usize::try_from(*i).map_or(true, |i| i >= len);
                if let Some(index) = [i, j].into_iter().find(is_outside) {
                    let message = format!("Index {index} out of bounds for length {len}");
                    return Some(vm.raise_exception("IndexOutOfBoundsException", message, line).map_or(Ok(Value::Null), Err));
                }
                if let Err(outcome) = vm.check_list_element_edit(rc, line) {
                    return Some(outcome.map_or(Ok(Value::Null), Err));
                }
                rc.borrow_mut().swap(i as usize, j as usize);
            }
            Some(Ok(Value::Null))
        }
        "Collections::fill" => {
            if let Some(Value::List(rc)) = args.first() {
                let val = args.get(1).cloned().unwrap_or(Value::Null);
                let mut v = rc.borrow_mut();
                for slot in v.iter_mut() {
                    *slot = val.clone();
                }
            }
            Some(Ok(Value::Null))
        }
        "Collections::copy" => {
            if let (Some(Value::List(dest)), Some(Value::List(src))) = (args.first(), args.get(1)) {
                let s = src.borrow().clone();
                let mut d = dest.borrow_mut();
                for (i, item) in s.into_iter().enumerate() {
                    if i < d.len() {
                        d[i] = item;
                    }
                }
            }
            Some(Ok(Value::Null))
        }
        "Collections::emptyList" => {
            let v = Value::new_list(Vec::new());
            if let Value::List(ref rc) = v {
                vm.mark_list_mutability(rc, ListMutability::Immutable);
                rc.set_list_class(ListClass::Empty);
            }
            Some(Ok(v))
        }
        "Collections::emptySet" => {
            let v = Value::new_set(Vec::new());
            if let Value::Set(ref rc) = v {
                rc.borrow_mut().immutable = true;
                rc.borrow_mut().label.0 = Some("java.util.Collections$EmptySet");
            }
            Some(Ok(v))
        }
        "Collections::emptyMap" => {
            let v = Value::new_map(Vec::new());
            if let Value::Map(ref rc) = v {
                rc.borrow_mut().immutable = true;
                rc.borrow_mut().label.0 = Some("java.util.Collections$EmptyMap");
            }
            Some(Ok(v))
        }
        "Collections::singletonList" => {
            let v = args.first().cloned().unwrap_or(Value::Null);
            let list = Value::new_list(vec![v]);
            if let Value::List(ref rc) = list {
                vm.mark_list_mutability(rc, ListMutability::Immutable);
                rc.set_list_class(ListClass::Singleton);
            }
            Some(Ok(list))
        }
        "Collections::singleton" => {
            let v = args.first().cloned().unwrap_or(Value::Null);
            let set = try_vm!(vm.make_set(vec![v], line));
            if let Value::Set(ref rc) = set {
                rc.borrow_mut().immutable = true;
                rc.borrow_mut().label.0 = Some("java.util.Collections$SingletonSet");
            }
            Some(Ok(set))
        }
        "Collections::unmodifiableList" => {
            let items = extract_collection(args.first());
            let list = Value::new_list(items);
            if let Value::List(ref rc) = list {
                vm.mark_list_mutability(rc, ListMutability::Immutable);
                let is_linked = matches!(args.first(), Some(Value::List(source)) if source.list_class() == ListClass::Linked);
                rc.set_list_class(ListClass::Unmodifiable { is_linked });
            }
            Some(Ok(list))
        }
        "Collections::unmodifiableSet" => {
            let mut set = match args.first() {
                Some(Value::Set(rc)) => rc.borrow().clone(),
                _ => JavaHashSet::new(),
            };
            set.immutable = true;
            set.label.0 = Some("java.util.Collections$UnmodifiableSet");
            Some(Ok(Value::Set(Rc::new(RefCell::new(set)))))
        }
        "Collections::unmodifiableMap" => {
            if let Some(Value::Map(rc)) = args.first() {
                let mut cloned = rc.borrow().clone();
                cloned.immutable = true;
                cloned.label.0 = Some("java.util.Collections$UnmodifiableMap");
                Some(Ok(Value::Map(Rc::new(RefCell::new(cloned)))))
            } else {
                let v = Value::new_map(Vec::new());
                if let Value::Map(ref rc) = v {
                    rc.borrow_mut().immutable = true;
                }
                Some(Ok(v))
            }
        }
        "Collections::nCopies" => {
            let n = args.first().and_then(|v| v.as_int()).unwrap_or(0).max(0) as usize;
            let o = args.get(1).cloned().unwrap_or(Value::Null);
            let list = Value::new_list(vec![o; n]);
            if let Value::List(ref rc) = list {
                vm.mark_list_mutability(rc, ListMutability::Immutable);
                rc.set_list_class(ListClass::Copies);
            }
            Some(Ok(list))
        }
        "Collections::binarySearch" => {
            let items = extract_collection(args.first());
            let key = args.get(1).unwrap_or(&Value::Null);
            Some(Ok(Value::Int(binary_search(&items, key))))
        }
        "Collections::singletonMap" => {
            let entry = (args.first().cloned().unwrap_or(Value::Null), args.get(1).cloned().unwrap_or(Value::Null));
            let map = Value::new_map(vec![entry]);
            if let Value::Map(rc) = &map {
                rc.borrow_mut().immutable = true;
                rc.borrow_mut().label.0 = Some("java.util.Collections$SingletonMap");
            }
            Some(Ok(map))
        }
        "Collections::replaceAll" => {
            let Some(Value::List(list)) = args.first() else { return None };
            let (old, new) = (args.get(1).cloned().unwrap_or(Value::Null), args.get(2).cloned().unwrap_or(Value::Null));
            let items = list.borrow().clone();
            let mut changed = false;
            for (i, item) in items.iter().enumerate() {
                if try_vm!(vm.values_equal_vm(&old, item, line)) {
                    list.borrow_mut()[i] = new.clone();
                    changed = true;
                }
            }
            Some(Ok(Value::Bool(changed)))
        }
        "Collections::indexOfSubList" | "Collections::lastIndexOfSubList" => {
            let (all, part) = (extract_collection(args.first()), extract_collection(args.get(1)));
            let mut starts: Vec<usize> = (0..(all.len() + 1).saturating_sub(part.len())).collect();
            if name == "Collections::lastIndexOfSubList" {
                starts.reverse();
            }
            for start in starts {
                if try_vm!(vm.slices_equal(&all[start..start + part.len()], &part, line)) {
                    return Some(Ok(Value::Int(start as i32)));
                }
            }
            Some(Ok(Value::Int(-1)))
        }
        "Collections::disjoint" => {
            let a = extract_collection(args.first());
            let b = extract_collection(args.get(1));
            let common = try_vm!(vm.filter_contained(a, &b, true, line));
            Some(Ok(Value::Bool(common.is_empty())))
        }
        "Collections::addAll" => {
            let mut changed = false;
            match args.first() {
                Some(Value::List(rc)) => {
                    let mut v = rc.borrow_mut();
                    for item in &args[1..] {
                        v.push(item.clone());
                        changed = true;
                    }
                }
                Some(Value::Set(rc)) => {
                    for item in &args[1..] {
                        changed |= try_vm!(vm.set_add(rc, item.clone(), line));
                    }
                }
                _ => {}
            }
            Some(Ok(Value::Bool(changed)))
        }

        // ===== java.util.Arrays extras =====
        "Arrays::copyOf" => {
            let new_len = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            if new_len < 0 {
                return Some(vm.raise_exception("NegativeArraySizeException", new_len.to_string(), line).map_or(Ok(Value::Null), Err));
            }
            let new_len = new_len as usize;
            if let Some(Value::Array(rc)) = args.first() {
                let src = rc.borrow();
                let mut out = Vec::with_capacity(new_len);
                let fill = empty_element(rc);
                for i in 0..new_len {
                    if i < src.len() {
                        out.push(src[i].clone());
                    } else {
                        out.push(fill.clone());
                    }
                }
                return Some(Ok(Value::array_like(rc, out)));
            }
            Some(Ok(Value::new_array(Vec::new())))
        }
        // `Arrays::streamRange` は、`Arrays.stream(array, from, to)` に渡す部分
        "Arrays::copyOfRange" | "Arrays::streamRange" => {
            let from = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            let to = args.get(2).and_then(|v| v.as_int()).unwrap_or(0);
            if let Some(Value::Array(rc)) = args.first() {
                let len = rc.borrow().len() as i32;
                let kind = if vm.class_name_of(&args[0]).contains('L') { "object array" } else { "int" };
                let failure = match name {
                    "Arrays::streamRange" if from > to => {
                        Some(("ArrayIndexOutOfBoundsException", format!("origin({from}) > fence({to})")))
                    }
                    "Arrays::streamRange" if from < 0 || to > len => {
                        let index = if from < 0 { from } else { to };
                        Some(("ArrayIndexOutOfBoundsException", format!("Array index out of range: {index}")))
                    }
                    _ if from > to => Some(("IllegalArgumentException", format!("{from} > {to}"))),
                    _ if from < 0 => Some((
                        "ArrayIndexOutOfBoundsException",
                        format!("arraycopy: source index {from} out of bounds for {kind}[{len}]"),
                    )),
                    _ if from > len => {
                        Some(("ArrayIndexOutOfBoundsException", format!("arraycopy: length {} is negative", len - from)))
                    }
                    _ => None,
                };
                if let Some((class, message)) = failure {
                    return Some(vm.raise_exception(class, message, line).map_or(Ok(Value::Null), Err));
                }
                let (from, to) = (from as usize, to as usize);
                let src = rc.borrow();
                let new_len = to.saturating_sub(from);
                let fill = empty_element(rc);
                let mut out = Vec::with_capacity(new_len);
                for i in from..to {
                    if i < src.len() {
                        out.push(src[i].clone());
                    } else {
                        out.push(fill.clone());
                    }
                }
                return Some(Ok(Value::array_like(rc, out)));
            }
            Some(Ok(Value::new_array(Vec::new())))
        }
        "Arrays::setAll" => {
            if let (Some(Value::Array(rc)), Some(Value::Closure(generator))) = (args.first(), args.get(1)) {
                let len = rc.borrow().len();
                for i in 0..len {
                    match vm.call_closure_sync(generator, vec![Value::Int(i as i32)], line) {
                        // やり直しているときは、もう書き込んである
                        Ok(_) if vm.is_replaying() => {}
                        Ok(v) => rc.borrow_mut()[i] = v,
                        Err(o) => return Some(Err(o)),
                    }
                }
            }
            Some(Ok(Value::Null))
        }
        "Arrays::fill" => {
            if let Some(Value::Array(rc)) = args.first() {
                let len = rc.borrow().len();
                let (from, to) = if args.len() == 4 {
                    (args[1].as_int().unwrap_or(0), args[2].as_int().unwrap_or(0))
                } else {
                    (0, len as i32)
                };
                if let Some(outcome) = check_array_range(vm, from, to, len, line) {
                    return Some(outcome);
                }
                let val = args.last().cloned().unwrap_or(Value::Null);
                rc.borrow_mut()[from as usize..to as usize].fill(val);
            }
            Some(Ok(Value::Null))
        }
        "Arrays::sortRange" => {
            let Some(Value::Array(array)) = args.first() else {
                let message = "null に対して Arrays.sort を呼び出しました（NullPointerException）".to_string();
                return Some(Err(vm.raise_and_stop("NullPointerException", None, message, line)));
            };
            let mut items = vm.remember_items(array.borrow().clone());
            let (from, to) = (args[1].as_int().unwrap_or(0), args[2].as_int().unwrap_or(0));
            if let Some(outcome) = check_array_range(vm, from, to, items.len(), line) {
                return Some(outcome);
            }
            let order = args.get(3).cloned().unwrap_or(Value::Null);
            try_vm!(vm.sort_values_with_comparator_value(&mut items[from as usize..to as usize], &order, line));
            *array.borrow_mut() = items;
            Some(Ok(Value::Null))
        }
        "Arrays::deepEquals" => {
            let null = Value::Null;
            let equal = deep_equals(vm, args.first().unwrap_or(&null), args.get(1).unwrap_or(&null), line);
            Some(equal.map(Value::Bool))
        }
        "Arrays::parallelPrefix" => {
            if let (Some(Value::Array(array)), Some(Value::Closure(op))) = (args.first(), args.get(1)) {
                let len = array.borrow().len();
                for i in 1..len {
                    let pair = array.borrow()[i - 1..=i].to_vec();
                    let combined = try_vm!(vm.call_closure_sync(op, pair, line));
                    if !vm.is_replaying() {
                        array.borrow_mut()[i] = combined;
                    }
                }
            }
            Some(Ok(Value::Null))
        }
        "Comparator::nullsFirst" | "Comparator::nullsLast" | "BinaryOperator::maxBy" | "BinaryOperator::minBy" => {
            let order = match args.first() {
                Some(Value::Closure(order)) => order.clone(),
                _ => Rc::new(ClosureValue::Natural),
            };
            Some(Ok(Value::Closure(Rc::new(match name {
                "Comparator::nullsFirst" | "Comparator::nullsLast" => {
                    ClosureValue::NullsOrder { order, nulls_first: name.ends_with("First") }
                }
                _ => ClosureValue::PickBy { order, max: name.ends_with("maxBy") },
            }))))
        }
        "Optional::or" => match (args.first(), args.get(1)) {
            (Some(Value::Optional(None)), Some(Value::Closure(supplier))) => {
                Some(vm.call_closure_sync(supplier, Vec::new(), line))
            }
            (receiver, _) => Some(Ok(receiver.cloned().unwrap_or(Value::Null))),
        },
        "Thread::sleep" => {
            let millis = args.first().and_then(|v| v.as_long()).unwrap_or(0);
            if millis < 0 {
                let message = "timeout value is negative".to_string();
                return Some(vm.raise_exception("IllegalArgumentException", message, line).map_or(Ok(Value::Null), Err));
            }
            vm.slept_millis = vm.slept_millis.saturating_add(millis);
            Some(Ok(Value::Null))
        }
        "String::translateEscapes" => {
            let text = args.first().map(|v| v.to_java_string()).unwrap_or_default();
            match demitasse_core::lexer::unescape_text_block(&text) {
                Ok(text) => Some(Ok(Value::str(text))),
                Err(c) => {
                    let message = format!("Invalid escape sequence: \\{c} \\\\u{:04X}", c as u32);
                    Some(vm.raise_exception("IllegalArgumentException", message, line).map_or(Ok(Value::Null), Err))
                }
            }
        }
        "Exception::addSuppressed" | "Exception::getSuppressed" | "Exception::initCause" => {
            throwable_state(vm, name, args, line)
        }
        "Arrays::deepHashCode" => match args.first() {
            Some(array @ Value::Array(_)) => Some(deep_hash(vm, array, line).map(Value::Int)),
            _ => Some(Ok(Value::Int(0))),
        },
        "Arrays::hashCode" => match args.first() {
            Some(Value::Array(items)) => {
                let items = items.borrow().clone();
                Some(vm.combined_hash(1, &items, line).map(Value::Int))
            }
            _ => Some(Ok(Value::Int(0))),
        },
        "Arrays::compare" | "Arrays::mismatch" => {
            let (Some(Value::Array(a)), Some(Value::Array(b))) = (args.first(), args.get(1)) else {
                if name == "Arrays::compare" {
                    let is_null = |i: usize| matches!(args.get(i), Some(Value::Null));
                    return Some(Ok(Value::Int(i32::from(is_null(1)) - i32::from(is_null(0)))));
                }
                let message = "Arrays.mismatch に null は渡せません（NullPointerException）".to_string();
                return Some(Err(vm.raise_and_stop("NullPointerException", None, message, line)));
            };
            let (a, b) = (a.borrow().clone(), b.borrow().clone());
            for (i, (x, y)) in a.iter().zip(&b).enumerate() {
                if try_vm!(vm.values_equal_vm(x, y, line)) {
                    continue;
                }
                return Some(Ok(Value::Int(if name == "Arrays::mismatch" {
                    i as i32
                } else {
                    match (x, y) {
                        (Value::Null, _) => -1,
                        (_, Value::Null) => 1,
                        (Value::Char(x), Value::Char(y)) => i32::from(*x) - i32::from(*y),
                        (Value::Str(x), Value::Str(y)) => crate::vm::compare_strings(x, y),
                        _ => try_vm!(vm.compare_values_natural(x, y, line)) as i32,
                    }
                })));
            }
            Some(Ok(Value::Int(match name {
                "Arrays::compare" => a.len() as i32 - b.len() as i32,
                _ if a.len() == b.len() => -1,
                _ => a.len().min(b.len()) as i32,
            })))
        }
        "Arrays::equals" => {
            let eq = match (args.first(), args.get(1)) {
                (Some(Value::Null), Some(Value::Null)) => true,
                (Some(Value::Array(a)), Some(Value::Array(b))) => {
                    let (av, bv) = (a.borrow().clone(), b.borrow().clone());
                    try_vm!(vm.slices_equal(&av, &bv, line))
                }
                _ => false,
            };
            Some(Ok(Value::Bool(eq)))
        }
        "Arrays::asList" => {
            let list = if args.len() == 1 {
                if let Value::Array(rc) = &args[0] {
                    // 配列と中身を共有する（どちらを変更しても、もう一方に反映される）
                    Value::List(rc.clone())
                } else {
                    Value::new_list(args.to_vec())
                }
            } else {
                Value::new_list(args.to_vec())
            };
            if let Value::List(ref rc) = list {
                vm.mark_list_mutability(rc, ListMutability::FixedSize);
            }
            Some(Ok(list))
        }
        "Arrays::binarySearch" => {
            let key = args.get(1).unwrap_or(&Value::Null);
            if let Some(Value::Array(rc)) = args.first() {
                return Some(Ok(Value::Int(binary_search(&rc.borrow(), key))));
            }
            Some(Ok(Value::Int(-1)))
        }

        // ===== List / Queue / Deque / Stack extras =====
        "List::offer" | "List::addLast" => {
            if let Some(Value::List(rc)) = args.first() {
                rc.borrow_mut().push(args.get(1).cloned().unwrap_or(Value::Null));
            }
            Some(Ok(Value::Bool(true)))
        }
        "List::addFirst" | "List::push" => {
            if let Some(Value::List(rc)) = args.first() {
                if name == "List::push" && vm.is_stack(rc) {
                    let value = args.get(1).cloned().unwrap_or(Value::Null);
                    rc.borrow_mut().push(value.clone());
                    return Some(Ok(value));
                }
            }
            if let Some(Value::List(rc)) = args.first() {
                rc.borrow_mut().insert(0, args.get(1).cloned().unwrap_or(Value::Null));
            }
            Some(Ok(Value::Null))
        }
        "List::offerFirst" => {
            if let Some(Value::List(rc)) = args.first() {
                rc.borrow_mut().insert(0, args.get(1).cloned().unwrap_or(Value::Null));
            }
            Some(Ok(Value::Bool(true)))
        }
        "List::offerLast" => {
            if let Some(Value::List(rc)) = args.first() {
                rc.borrow_mut().push(args.get(1).cloned().unwrap_or(Value::Null));
            }
            Some(Ok(Value::Bool(true)))
        }
        "List::descendingIterator" => {
            if let Some(Value::List(rc)) = args.first() {
                let mut rev = rc.borrow().clone();
                rev.reverse();
                let snap = Rc::new(crate::value::Fields::new(rev));
                return Some(Ok(Value::Native(NativeValue::Iterator(Rc::new(
                    RefCell::new(crate::value::IteratorState {
                        backing: snap,
                        index: 0,
                        can_remove: false,
                        source_set: None,
                        queue: None,
                        expected_mod_count: 0,
                    }),
                )))));
            }
            Some(Ok(Value::Null))
        }
        "List::poll" | "List::pollFirst" => {
            if let Some(Value::List(rc)) = args.first() {
                let mut v = rc.borrow_mut();
                if v.is_empty() {
                    return Some(Ok(Value::Null));
                }
                return Some(Ok(v.remove(0)));
            }
            Some(Ok(Value::Null))
        }
        "List::pollLast" => {
            if let Some(Value::List(rc)) = args.first() {
                return Some(Ok(rc.borrow_mut().pop().unwrap_or(Value::Null)));
            }
            Some(Ok(Value::Null))
        }
        "List::peek" | "List::peekFirst" => {
            if let Some(Value::List(rc)) = args.first() {
                if name == "List::peek" && vm.is_stack(rc) {
                    let top = rc.borrow().last().cloned();
                    return Some(match top {
                        Some(v) => Ok(v),
                        None => match vm.raise_exception_jdk(
                            "EmptyStackException",
                            None,
                            "空の Stack に対して peek() を呼び出しました（EmptyStackException）".to_string(),
                            line,
                        ) {
                            Some(o) => Err(o),
                            None => Ok(Value::Null),
                        },
                    });
                }
            }
            if let Some(Value::List(rc)) = args.first() {
                return Some(Ok(rc.borrow().first().cloned().unwrap_or(Value::Null)));
            }
            Some(Ok(Value::Null))
        }
        "List::peekLast" => {
            if let Some(Value::List(rc)) = args.first() {
                return Some(Ok(rc.borrow().last().cloned().unwrap_or(Value::Null)));
            }
            Some(Ok(Value::Null))
        }
        // `SequencedCollection` として扱う Set
        "List::getFirst" | "List::getLast" | "List::removeFirst" | "List::removeLast" | "List::reversed"
            if matches!(args.first(), Some(Value::Set(_))) =>
        {
            let name = match name {
                "List::getFirst" => "Set::first",
                "List::getLast" => "Set::last",
                "List::reversed" => "Set::reversed",
                other => {
                    let is_empty = matches!(args.first(), Some(Value::Set(rc)) if rc.borrow().is_empty());
                    match (is_empty, other) {
                        (true, _) => "Set::first",
                        (_, "List::removeFirst") => "Set::pollFirst",
                        _ => "Set::pollLast",
                    }
                }
            };
            dispatch_util(vm, name, args, line)
        }
        "List::removeFirst" | "List::pop" => {
            if let Some(Value::List(rc)) = args.first() {
                if name == "List::pop" && vm.is_stack(rc) {
                    let top = rc.borrow_mut().pop();
                    return Some(match top {
                        Some(v) => Ok(v),
                        None => match vm.raise_exception_jdk(
                            "EmptyStackException",
                            None,
                            "空の Stack に対して pop() を呼び出しました（EmptyStackException）".to_string(),
                            line,
                        ) {
                            Some(o) => Err(o),
                            None => Ok(Value::Null),
                        },
                    });
                }
            }
            if let Some(Value::List(rc)) = args.first() {
                let mut v = rc.borrow_mut();
                if v.is_empty() {
                    if let Some(o) = vm.raise_exception_jdk(
                        "NoSuchElementException",
                        None,
                        "空のコレクションから要素を取り出せません".to_string(),
                        line,
                    ) {
                        return Some(Err(o));
                    }
                    return Some(Ok(Value::Null));
                }
                return Some(Ok(v.remove(0)));
            }
            Some(Ok(Value::Null))
        }
        "List::removeLast" => {
            if let Some(Value::List(rc)) = args.first() {
                let mut v = rc.borrow_mut();
                if let Some(val) = v.pop() {
                    return Some(Ok(val));
                }
                if let Some(o) = vm.raise_exception_jdk(
                    "NoSuchElementException",
                    None,
                    "空のコレクションから末尾要素を取り出せません".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
            }
            Some(Ok(Value::Null))
        }
        "List::getFirst" => {
            if let Some(Value::List(rc)) = args.first() {
                if let Some(val) = rc.borrow().first().cloned() {
                    return Some(Ok(val));
                }
                if let Some(o) = vm.raise_exception_jdk(
                    "NoSuchElementException",
                    None,
                    "空のリストから先頭要素を取得できません".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
            }
            Some(Ok(Value::Null))
        }
        "List::getLast" => {
            if let Some(Value::List(rc)) = args.first() {
                if let Some(val) = rc.borrow().last().cloned() {
                    return Some(Ok(val));
                }
                if let Some(o) = vm.raise_exception_jdk(
                    "NoSuchElementException",
                    None,
                    "空のリストから末尾要素を取得できません".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
            }
            Some(Ok(Value::Null))
        }
        "List::addAll" => {
            let items = extract_collection(args.last());
            let changed = !items.is_empty();
            if let Some(Value::List(rc)) = args.first() {
                let len = rc.borrow().len();
                let at = if args.len() == 3 {
                    args[1].as_int().unwrap_or(0)
                } else {
                    len as i32
                };
                if at < 0 || at as usize > len {
                    return Some(match vm.raise_exception(
                        "IndexOutOfBoundsException",
                        format!("Index: {}, Size: {}", at, len),
                        line,
                    ) {
                        Some(o) => Err(o),
                        None => Ok(Value::Null),
                    });
                }
                rc.borrow_mut().splice(at as usize..at as usize, items);
            }
            Some(Ok(Value::Bool(changed)))
        }
        "List::indexOf" => {
            let target = args.get(1).unwrap_or(&Value::Null);
            if let Some(Value::List(rc)) = args.first() {
                let elems = rc.borrow().clone();
                for (i, el) in elems.iter().enumerate() {
                    match vm.values_equal_vm(el, target, line) {
                        Ok(true) => return Some(Ok(Value::Int(i as i32))),
                        Ok(false) => {}
                        Err(e) => return Some(Err(e)),
                    }
                }
            }
            Some(Ok(Value::Int(-1)))
        }
        "List::lastIndexOf" => {
            let target = args.get(1).unwrap_or(&Value::Null);
            if let Some(Value::List(rc)) = args.first() {
                let elems = rc.borrow().clone();
                for (i, el) in elems.iter().enumerate().rev() {
                    match vm.values_equal_vm(el, target, line) {
                        Ok(true) => return Some(Ok(Value::Int(i as i32))),
                        Ok(false) => {}
                        Err(e) => return Some(Err(e)),
                    }
                }
            }
            Some(Ok(Value::Int(-1)))
        }
        "List::subList" => {
            let from = args.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            let to = args.get(2).and_then(|v| v.as_int()).unwrap_or(0);
            if let Some(Value::List(rc)) = args.first() {
                let len = rc.borrow().len() as i32;
                let bad = if from < 0 {
                    Some(("IndexOutOfBoundsException", format!("fromIndex = {from}")))
                } else if to > len {
                    Some(("IndexOutOfBoundsException", format!("toIndex = {to}")))
                } else if from > to {
                    Some(("IllegalArgumentException", format!("fromIndex({from}) > toIndex({to})")))
                } else {
                    None
                };
                if let Some((ex_type, message)) = bad {
                    let diag = format!("List.subList({from}, {to}) の範囲が正しくありません（サイズ: {len}）");
                    let outcome = vm.raise_exception_jdk(ex_type, Some(message), diag, line);
                    return Some(outcome.map_or(Ok(Value::Null), Err));
                }
                let (from, to) = (from as usize, to as usize);
                let slice = {
                    let v = rc.borrow();
                    (from, to, v[from..to].to_vec())
                };
                let sub = Value::new_list(slice.2);
                if let Value::List(ref sub_rc) = sub {
                    vm.copy_list_mutability(rc, sub_rc);
                    if rc.list_class() == ListClass::Plain {
                        sub_rc.set_list_class(ListClass::Sub);
                    }
                }
                return Some(Ok(sub));
            }
            Some(Ok(Value::new_list(Vec::new())))
        }
        "List::reversed" => {
            if let Some(Value::List(rc)) = args.first() {
                let mut v = rc.borrow().clone();
                v.reverse();
                return Some(Ok(Value::new_list(v)));
            }
            Some(Ok(Value::new_list(Vec::new())))
        }
        "List::copyOf" => {
            let items = extract_collection(args.first());
            let list = Value::new_list(items);
            if let Value::List(ref rc) = list {
                vm.mark_list_mutability(rc, ListMutability::ListOf);
            }
            Some(Ok(list))
        }
        "List::replaceAll" => {
            if let (Some(Value::List(rc)), Some(Value::Closure(func))) = (args.first(), args.get(1).cloned()) {
                let items = vm.remember_items(rc.borrow().clone());
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    match vm.call_closure_sync(&func, vec![item], line) {
                        Ok(v) => out.push(v),
                        Err(o) => return Some(Err(o)),
                    }
                }
                *rc.borrow_mut() = out;
            }
            Some(Ok(Value::Null))
        }
        "List::ensureCapacity" => Some(Ok(Value::Null)),
        "Optional::orElseThrow" => {
            match args.first() {
                Some(Value::Optional(Some(v))) => Some(Ok((**v).clone())),
                _ => {
                    if let Some(Value::Closure(sup)) = args.get(1).cloned() {
                        match vm.call_closure_sync(&sup, vec![], line) {
                            Ok(v) => {
                                if let Some(o) = vm.raise_value(v, line) {
                                    return Some(Err(o));
                                }
                                return Some(Ok(Value::Null));
                            }
                            Err(o) => return Some(Err(o)),
                        }
                    }
                    if let Some(o) = vm.raise_exception_jdk(
                        "NoSuchElementException",
                        Some("No value present".to_string()),
                        "Optional に値が存在しません（NoSuchElementException）".to_string(),
                        line,
                    ) {
                        return Some(Err(o));
                    }
                    Some(Ok(Value::Null))
                }
            }
        }

        // ===== Set extras =====
        "Set::first" => {
            if let Some(Value::Set(rc)) = args.first() {
                let items = rc.borrow().to_vec();
                if let Some(first) = items.into_iter().next() {
                    return Some(Ok(first));
                }
            }
            if let Some(o) = vm.raise_exception_jdk(
                "NoSuchElementException",
                None,
                "空の Set に対して first() を呼び出しました（NoSuchElementException）".to_string(),
                line,
            ) {
                return Some(Err(o));
            }
            Some(Ok(Value::Null))
        }
        "Set::last" => {
            if let Some(Value::Set(rc)) = args.first() {
                let items = rc.borrow().to_vec();
                if let Some(last) = items.into_iter().last() {
                    return Some(Ok(last));
                }
            }
            if let Some(o) = vm.raise_exception_jdk(
                "NoSuchElementException",
                None,
                "空の Set に対して last() を呼び出しました（NoSuchElementException）".to_string(),
                line,
            ) {
                return Some(Err(o));
            }
            Some(Ok(Value::Null))
        }
        "Set::ceiling" | "Set::floor" | "Set::higher" | "Set::lower" => {
            if let (Some(Value::Set(rc)), Some(target)) = (args.first(), args.get(1)) {
                let items = rc.borrow().to_vec();
                let comparator = rc.borrow().comparator();
                let bounds = try_vm!(tree_bounds(vm, &items, comparator.as_ref(), target, line));
                let found = tree_neighbor(&name["Set::".len()..], bounds).and_then(|i| items.get(i).cloned());
                return Some(Ok(found.unwrap_or(Value::Null)));
            }
            Some(Ok(Value::Null))
        }
        "Set::headSet" | "Set::tailSet" | "Set::subSet" => {
            if let Some(Value::Set(rc)) = args.first() {
                let items = rc.borrow().to_vec();
                let comparator = rc.borrow().comparator();
                let op = name["Set::".len()..].trim_end_matches("Set");
                let range = try_vm!(tree_range(vm, op, &items, comparator.as_ref(), args, line));
                return Some(new_tree_set(vm, comparator, items[range].to_vec(), line));
            }
            Some(Ok(Value::new_set(Vec::new())))
        }
        "Set::pollFirst" | "Set::pollLast" => {
            if let Some(Value::Set(rc)) = args.first() {
                let items = rc.borrow().to_vec();
                let chosen = if name == "Set::pollFirst" {
                    items.into_iter().next()
                } else {
                    items.into_iter().last()
                };
                if let Some(val) = chosen {
                    try_vm!(vm.set_remove(rc, &val, line));
                    return Some(Ok(val));
                }
            }
            Some(Ok(Value::Null))
        }
        "Set::addAll" => {
            let items = extract_collection(args.get(1));
            let mut changed = false;
            if let Some(Value::Set(rc)) = args.first() {
                for item in items {
                    changed |= try_vm!(vm.set_add(rc, item, line));
                }
            }
            Some(Ok(Value::Bool(changed)))
        }
        "Set::removeAll" => {
            let items = extract_collection(args.get(1));
            let mut changed = false;
            if let Some(Value::Set(rc)) = args.first() {
                for item in &items {
                    changed |= try_vm!(vm.set_remove(rc, item, line));
                }
            }
            Some(Ok(Value::Bool(changed)))
        }
        "Set::retainAll" => {
            let items = extract_collection(args.get(1));
            let mut changed = false;
            if let Some(Value::Set(rc)) = args.first() {
                let current = rc.borrow().to_vec();
                for item in try_vm!(vm.filter_contained(current, &items, false, line)) {
                    changed |= try_vm!(vm.set_remove(rc, &item, line));
                }
            }
            Some(Ok(Value::Bool(changed)))
        }
        "Set::copyOf" => {
            let items = extract_collection(args.first());
            let set = try_vm!(vm.make_set(items, line));
            if let Value::Set(ref rc) = set {
                let mut set = rc.borrow_mut();
                set.immutable = true;
                set.rejects_null = true;
            }
            Some(Ok(set))
        }
        "Set::forEach" => {
            if let (Some(Value::Set(rc)), Some(Value::Closure(func))) = (args.first(), args.get(1).cloned()) {
                let count = rc.borrow().current_mod_count();
                let before = vm.remember_count(count);
                let items = vm.remember(Value::new_array(rc.borrow().to_vec()));
                let Value::Array(items) = items else { return None };
                let items = items.borrow().clone();
                for item in items {
                    // 最後の要素で変更したときは、例外にならない
                    let is_same = vm.is_replaying() || rc.borrow().current_mod_count() == before;
                    try_vm!(vm.check_mod_count(is_same, line));
                    try_vm!(vm.call_closure_sync(&func, vec![item], line));
                }
            }
            Some(Ok(Value::Null))
        }

        // ===== Map extras =====
        "Map::floorEntry" | "Map::ceilingEntry" | "Map::higherEntry" | "Map::lowerEntry" => {
            if let (Some(Value::Map(rc)), Some(target)) = (args.first(), args.get(1)) {
                let keys = rc.borrow().keys();
                let comparator = rc.borrow().comparator();
                let bounds = try_vm!(tree_bounds(vm, &keys, comparator.as_ref(), target, line));
                let op = name["Map::".len()..].trim_end_matches("Entry");
                let found = tree_neighbor(op, bounds).and_then(|i| rc.borrow().entries().get(i).cloned());
                return Some(Ok(match found {
                    Some((k, v)) => Value::Native(NativeValue::MapEntry(new_entry(k, v, true))),
                    None => Value::Null,
                }));
            }
            Some(Ok(Value::Null))
        }
        "Stack::search" => {
            let (Some(Value::List(list)), Some(value)) = (args.first(), args.get(1)) else {
                return Some(Ok(Value::Null));
            };
            let items = list.borrow().clone();
            for (depth, item) in items.iter().rev().enumerate() {
                if try_vm!(vm.values_equal_vm(item, value, line)) {
                    return Some(Ok(Value::Int(depth as i32 + 1)));
                }
            }
            Some(Ok(Value::Int(-1)))
        }
        "Map::floorKey" | "Map::ceilingKey" | "Map::higherKey" | "Map::lowerKey" => {
            if let (Some(Value::Map(rc)), Some(target)) = (args.first(), args.get(1)) {
                let keys = rc.borrow().keys();
                let comparator = rc.borrow().comparator();
                let bounds = try_vm!(tree_bounds(vm, &keys, comparator.as_ref(), target, line));
                let op = name["Map::".len()..].trim_end_matches("Key");
                let found = tree_neighbor(op, bounds).and_then(|i| keys.get(i).cloned());
                return Some(Ok(found.unwrap_or(Value::Null)));
            }
            Some(Ok(Value::Null))
        }
        "Set::descendingSet" => {
            if let Some(Value::Set(rc)) = args.first() {
                let items = rc.borrow().to_vec();
                let comparator = reversed_comparator(rc.borrow().comparator());
                return Some(new_tree_set(vm, comparator, items, line));
            }
            Some(Ok(Value::Null))
        }
        "Set::descendingIterator" => {
            if let Some(Value::Set(rc)) = args.first() {
                let mut items = rc.borrow().to_vec();
                items.reverse();
                let state = crate::value::IteratorState {
                    backing: Rc::new(crate::value::Fields::new(items)),
                    index: 0,
                    can_remove: false,
                    source_set: None,
                    queue: None,
                    expected_mod_count: 0,
                };
                return Some(Ok(Value::Native(NativeValue::Iterator(Rc::new(RefCell::new(state))))));
            }
            Some(Ok(Value::Null))
        }
        "Map::firstEntry" | "Map::lastEntry" | "Map::pollFirstEntry" | "Map::pollLastEntry" => {
            if let Some(Value::Map(rc)) = args.first() {
                let entries = rc.borrow().entries();
                let chosen = if name == "Map::firstEntry" || name == "Map::pollFirstEntry" {
                    entries.into_iter().next()
                } else {
                    entries.into_iter().last()
                };
                if let Some((k, v)) = chosen {
                    if name == "Map::pollFirstEntry" || name == "Map::pollLastEntry" {
                        try_vm!(vm.map_remove(rc, &k, line));
                    }
                    return Some(Ok(Value::Native(NativeValue::MapEntry(new_entry(k, v, true)))));
                }
            }
            Some(Ok(Value::Null))
        }
        "Map::descendingMap" => {
            if let Some(Value::Map(rc)) = args.first() {
                let entries = rc.borrow().entries();
                let comparator = reversed_comparator(rc.borrow().comparator());
                return Some(new_tree_map(vm, comparator, entries, line));
            }
            Some(Ok(Value::Null))
        }
        "Map::descendingKeySet" => {
            if let Some(Value::Map(rc)) = args.first() {
                let keys = rc.borrow().keys();
                let comparator = reversed_comparator(rc.borrow().comparator());
                return Some(new_tree_set(vm, comparator, keys, line));
            }
            Some(Ok(Value::Null))
        }
        "Map::headMap" | "Map::tailMap" | "Map::subMap" => {
            if let Some(Value::Map(rc)) = args.first() {
                let entries = rc.borrow().entries();
                let keys = rc.borrow().keys();
                let comparator = rc.borrow().comparator();
                let op = name["Map::".len()..].trim_end_matches("Map");
                let range = try_vm!(tree_range(vm, op, &keys, comparator.as_ref(), args, line));
                return Some(new_tree_map(vm, comparator, entries[range].to_vec(), line));
            }
            Some(Ok(Value::new_map(Vec::new())))
        }
        "PriorityQueue::new" => {
            let mut items = Vec::new();
            let mut comparator = None;
            for arg in args {
                match arg {
                    Value::Closure(c) => comparator = Some(c.clone()),
                    Value::List(rc) => items.extend(rc.borrow().iter().cloned()),
                    Value::Set(rc) => items.extend(rc.borrow().to_vec()),
                    Value::Native(NativeValue::PriorityQueue(rc)) => {
                        items.extend(rc.borrow().items.borrow().iter().cloned());
                        comparator = rc.borrow().comparator.clone();
                    }
                    _ => {}
                }
            }
            let comp = comparator.clone().map(Value::Closure);
            for i in (0..items.len() / 2).rev() {
                try_vm!(heap_sift_down(vm, &mut items, comp.as_ref(), i, line));
            }
            Some(Ok(Value::Native(NativeValue::PriorityQueue(Rc::new(RefCell::new(
                crate::value::PriorityQueueState { items: Rc::new(crate::value::Fields::new(items)), comparator },
            ))))))
        }
        "PriorityQueue::add" | "PriorityQueue::offer" => {
            if let Some(Value::Native(NativeValue::PriorityQueue(rc))) = args.first() {
                try_vm!(heap_add(vm, rc, args.get(1).cloned().unwrap_or(Value::Null), line));
                return Some(Ok(Value::Bool(true)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "PriorityQueue::addAll" => {
            if let Some(Value::Native(NativeValue::PriorityQueue(rc))) = args.first() {
                let added = extract_collection(args.get(1));
                let changed = !added.is_empty();
                for v in added {
                    try_vm!(heap_add(vm, rc, v, line));
                }
                return Some(Ok(Value::Bool(changed)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "PriorityQueue::poll" => {
            if let Some(Value::Native(NativeValue::PriorityQueue(rc))) = args.first() {
                if rc.borrow().items.borrow().is_empty() {
                    return Some(Ok(Value::Null));
                }
                return Some(heap_remove(vm, rc, 0, line).map(|(removed, _)| removed));
            }
            Some(Ok(Value::Null))
        }
        "PriorityQueue::peek" => {
            if let Some(Value::Native(NativeValue::PriorityQueue(rc))) = args.first() {
                return Some(Ok(rc.borrow().items.borrow().first().cloned().unwrap_or(Value::Null)));
            }
            Some(Ok(Value::Null))
        }
        "PriorityQueue::element" => {
            let Some(Value::Native(NativeValue::PriorityQueue(rc))) = args.first() else {
                return Some(Ok(Value::Null));
            };
            let first = rc.borrow().items.borrow().first().cloned();
            if let Some(v) = first {
                return Some(Ok(v));
            }
            let outcome = vm.raise_exception_jdk(
                "NoSuchElementException",
                None,
                "空の PriorityQueue に対して element() を呼び出しました（NoSuchElementException）".to_string(),
                line,
            );
            Some(outcome.map_or(Ok(Value::Null), Err))
        }
        "PriorityQueue::remove" => {
            if let Some(Value::Native(NativeValue::PriorityQueue(rc))) = args.first() {
                if args.len() == 1 {
                    if rc.borrow().items.borrow().is_empty() {
                        if let Some(o) = vm.raise_exception_jdk(
                            "NoSuchElementException",
                            None,
                            "空の PriorityQueue に対して remove() を呼び出しました（NoSuchElementException）".to_string(),
                            line,
                        ) {
                            return Some(Err(o));
                        }
                        return Some(Ok(Value::Null));
                    }
                    return Some(heap_remove(vm, rc, 0, line).map(|(removed, _)| removed));
                } else {
                    let target = args.get(1).unwrap_or(&Value::Null);
                    let items = rc.borrow().items.borrow().clone();
                    let pos = try_vm!(vm.position_of(&items, target, line));
                    if let Some(pos) = pos {
                        try_vm!(heap_remove(vm, rc, pos, line));
                        return Some(Ok(Value::Bool(true)));
                    }
                    return Some(Ok(Value::Bool(false)));
                }
            }
            Some(Ok(Value::Bool(false)))
        }
        "PriorityQueue::size" => {
            let len = match args.first() {
                Some(Value::Native(NativeValue::PriorityQueue(rc))) => rc.borrow().items.borrow().len() as i32,
                _ => 0,
            };
            Some(Ok(Value::Int(len)))
        }
        "PriorityQueue::isEmpty" => {
            let empty = match args.first() {
                Some(Value::Native(NativeValue::PriorityQueue(rc))) => rc.borrow().items.borrow().is_empty(),
                _ => true,
            };
            Some(Ok(Value::Bool(empty)))
        }
        "PriorityQueue::clear" => {
            if let Some(Value::Native(NativeValue::PriorityQueue(rc))) = args.first() {
                let items = rc.borrow().items.clone();
                items.borrow_mut().clear();
                vm.note_structural_change(&items);
            }
            Some(Ok(Value::Null))
        }
        "PriorityQueue::contains" => {
            let target = args.get(1).unwrap_or(&Value::Null);
            let found = match args.first() {
                Some(Value::Native(NativeValue::PriorityQueue(rc))) => {
                    let items = rc.borrow().items.borrow().clone();
                    try_vm!(vm.position_of(&items, target, line)).is_some()
                }
                _ => false,
            };
            Some(Ok(Value::Bool(found)))
        }
        "PriorityQueue::removeIf" | "PriorityQueue::removeAll" | "PriorityQueue::retainAll" => {
            let Some(Value::Native(NativeValue::PriorityQueue(rc))) = args.first() else { return None };
            let items = vm.remember_items(rc.borrow().items.borrow().clone());
            let before = items.len();
            let kept = if let ("PriorityQueue::removeIf", Some(Value::Closure(pred))) = (name, args.get(1)) {
                let mut kept = Vec::new();
                for item in items {
                    if !matches!(try_vm!(vm.call_closure_sync(pred, vec![item.clone()], line)), Value::Bool(true)) {
                        kept.push(item);
                    }
                }
                kept
            } else {
                let other = extract_collection(args.get(1));
                try_vm!(vm.filter_contained(items, &other, name == "PriorityQueue::retainAll", line))
            };
            let is_changed = kept.len() != before;
            if is_changed {
                let mut kept = kept;
                let comp = rc.borrow().comparator.clone().map(Value::Closure);
                for i in (0..kept.len() / 2).rev() {
                    try_vm!(heap_sift_down(vm, &mut kept, comp.as_ref(), i, line));
                }
                replace_heap(vm, rc, kept);
            }
            Some(Ok(Value::Bool(is_changed)))
        }
        "Map::copyOf" => {
            if let Some(Value::Map(rc)) = args.first() {
                let mut cloned = rc.borrow().clone();
                cloned.immutable = true;
                cloned.rejects_null = true;
                Some(Ok(Value::Map(Rc::new(RefCell::new(cloned)))))
            } else {
                let mut m = crate::hash_table::JavaHashMap::new();
                m.immutable = true;
                Some(Ok(Value::Map(Rc::new(RefCell::new(m)))))
            }
        }
        "Map::copy" | "HashMap::new" => match args.first() {
            Some(Value::Map(src)) => {
                let map = Rc::new(RefCell::new(JavaHashMap::new()));
                let entries = src.borrow().entries();
                map.borrow_mut().reserve(entries.len());
                for (k, v) in entries {
                    try_vm!(vm.map_put(&map, k, v, line));
                }
                Some(Ok(Value::Map(map)))
            }
            Some(Value::Int(cap)) => Some(vm.new_hash_map(*cap, line)),
            _ => Some(Ok(Value::new_map(Vec::new()))),
        },
        "Collection::comparator" => Some(Ok(match args.first() {
            Some(Value::Map(rc)) => rc.borrow().comparator().unwrap_or(Value::Null),
            Some(Value::Set(rc)) => rc.borrow().comparator().unwrap_or(Value::Null),
            Some(Value::Native(NativeValue::PriorityQueue(rc))) => rc.borrow().comparator.clone().map_or(Value::Null, Value::Closure),
            _ => Value::Null,
        })),
        "Collection::clone" => match args.first() {
            Some(Value::Map(rc)) => Some(Ok(Value::Map(Rc::new(RefCell::new(rc.borrow().duplicate()))))),
            Some(Value::Set(rc)) => Some(Ok(Value::Set(Rc::new(RefCell::new(rc.borrow().duplicate()))))),
            Some(Value::List(rc)) => {
                let copy = Rc::new(crate::value::Fields::new(rc.borrow().clone()));
                copy.set_list_class(rc.list_class());
                if let Some(kind @ (ListMutability::Stack | ListMutability::Deque)) = vm.list_kind(rc) {
                    vm.mark_list_mutability(&copy, kind);
                }
                Some(Ok(Value::List(copy)))
            }
            Some(null @ Value::Null) => vm.reject_null(null, "clone", line).err().map(Err),
            _ => None,
        },
        "Map::putAll" => {
            if let (Some(Value::Map(dest)), Some(Value::Map(src))) = (args.first(), args.get(1)) {
                if dest.borrow().immutable {
                    if let Some(o) = vm.raise_exception_jdk(
                        "UnsupportedOperationException",
                        None,
                        "不変の Map に対して putAll はできません（UnsupportedOperationException）".to_string(),
                        line,
                    ) {
                        return Some(Err(o));
                    }
                    return Some(Ok(Value::Null));
                }
                let entries = src.borrow().entries();
                dest.borrow_mut().reserve(entries.len());
                for (k, v) in entries {
                    try_vm!(vm.map_put(dest, k, v, line));
                }
            }
            Some(Ok(Value::Null))
        }
        "Map::putIfAbsent" | "Map::replace" => {
            if let Some(Value::Map(rc)) = args.first() {
                let key = args.get(1).cloned().unwrap_or(Value::Null);
                let val = args.get(2).cloned().unwrap_or(Value::Null);
                let existing = try_vm!(vm.map_get(rc, &key, line));
                let writes = match name {
                    "Map::replace" => existing.is_some(),
                    _ => matches!(existing, None | Some(Value::Null)),
                };
                if writes {
                    try_vm!(vm.map_put(rc, key, val, line));
                }
                return Some(Ok(existing.unwrap_or(Value::Null)));
            }
            Some(Ok(Value::Null))
        }
        "Map::removeEntry" | "Map::replaceEntry" => {
            let (Some(Value::Map(rc)), Some(key), Some(expected)) = (args.first(), args.get(1), args.get(2)) else { return None };
            if rc.borrow().immutable {
                let message = "変更できない Map を変更しようとしました（UnsupportedOperationException）".to_string();
                return Some(Err(vm.raise_and_stop("UnsupportedOperationException", None, message, line)));
            }
            let Some(current) = try_vm!(vm.map_get(rc, key, line)) else { return Some(Ok(Value::Bool(false))) };
            let matches = try_vm!(vm.values_equal_vm(&current, expected, line));
            if matches {
                match args.get(3) {
                    Some(value) => try_vm!(vm.map_put(rc, key.clone(), value.clone(), line)),
                    None => try_vm!(vm.map_remove(rc, key, line)),
                };
            }
            Some(Ok(Value::Bool(matches)))
        }
        "Map::putFirst" | "Map::putLast" => {
            let (Some(Value::Map(rc)), Some(key), Some(value)) = (args.first(), args.get(1), args.get(2)) else { return None };
            if rc.borrow().immutable || rc.borrow().is_sorted() {
                let message = "この Map では、先頭や末尾を指定して追加できません（UnsupportedOperationException）".to_string();
                return Some(Err(vm.raise_and_stop("UnsupportedOperationException", None, message, line)));
            }
            let old = try_vm!(vm.map_remove(rc, key, line));
            let rest = if name == "Map::putFirst" { rc.borrow().entries() } else { Vec::new() };
            if name == "Map::putFirst" {
                rc.borrow_mut().clear();
            }
            try_vm!(vm.map_put(rc, key.clone(), value.clone(), line));
            for (k, v) in rest {
                try_vm!(vm.map_put(rc, k, v, line));
            }
            Some(Ok(old.unwrap_or(Value::Null)))
        }
        "Map::reversed" => {
            let Some(Value::Map(rc)) = args.first() else { return None };
            let mut entries = rc.borrow().entries();
            if rc.borrow().is_sorted() {
                let comparator = reversed_comparator(rc.borrow().comparator());
                return Some(new_tree_map(vm, comparator, entries, line));
            }
            entries.reverse();
            let map = Rc::new(RefCell::new(JavaHashMap::new_linked()));
            for (k, v) in entries {
                try_vm!(vm.map_put(&map, k, v, line));
            }
            Some(Ok(Value::Map(map)))
        }
        "Set::reversed" => {
            let Some(Value::Set(rc)) = args.first() else { return None };
            let mut items = rc.borrow().to_vec();
            if rc.borrow().is_sorted() {
                let comparator = reversed_comparator(rc.borrow().comparator());
                return Some(new_tree_set(vm, comparator, items, line));
            }
            items.reverse();
            Some(Ok(Value::Set(Rc::new(RefCell::new(JavaHashSet::from_ordered_elems(items))))))
        }
        "Map::forEach" => {
            if let (Some(Value::Map(rc)), Some(Value::Closure(func))) = (args.first(), args.get(1).cloned()) {
                try_vm!(for_each_entry(vm, rc, line, |vm, k, v| vm.call_closure_sync(&func, vec![k, v], line)));
            }
            Some(Ok(Value::Null))
        }
        "TreeMap::new" => match args.first() {
            Some(Value::Map(src)) => {
                let comparator = src.borrow().comparator();
                let entries = src.borrow().entries();
                Some(new_tree_map(vm, comparator, entries, line))
            }
            Some(comparator @ (Value::Closure(_) | Value::Object { .. })) => {
                Some(new_tree_map(vm, Some(comparator.clone()), Vec::new(), line))
            }
            _ => Some(new_tree_map(vm, None, Vec::new(), line)),
        },
        "TreeSet::new" => match args.first() {
            Some(comparator @ (Value::Closure(_) | Value::Object { .. })) => {
                Some(new_tree_set(vm, Some(comparator.clone()), Vec::new(), line))
            }
            Some(src) => {
                let comparator = match src {
                    Value::Set(set) => set.borrow().comparator(),
                    _ => None,
                };
                Some(new_tree_set(vm, comparator, extract_collection(Some(src)), line))
            }
            None => Some(new_tree_set(vm, None, Vec::new(), line)),
        },
        "EnumSet::noneOf" => args.first().cloned().map(Ok),
        "EnumSet::of" => Some(new_enum_set(vm, args.to_vec(), line)),
        // `new LinkedList<>()` など。作ったリストに、クラスの名前を付ける
        "LinkedList::of" | "Vector::of" => {
            let list = args.first().cloned()?;
            if let Value::List(rc) = &list {
                rc.set_list_class(if name == "Vector::of" { ListClass::Vector } else { ListClass::Linked });
            }
            Some(Ok(list))
        }
        "EnumMap::of" => {
            let map = args.first().cloned()?;
            if let Value::Map(rc) = &map {
                rc.borrow_mut().label.0 = Some("java.util.EnumMap");
            }
            Some(Ok(map))
        }
        "Stack::new" => {
            let list = Rc::new(crate::value::Fields::new(Vec::new()));
            vm.mark_list_mutable(&list);
            vm.mark_list_mutability(&list, ListMutability::Stack);
            Some(Ok(Value::List(list)))
        }
        "ArrayDeque::new" => {
            let items = match args.first() {
                None | Some(Value::Int(_)) => Vec::new(),
                Some(null @ Value::Null) => return vm.reject_null(null, "ArrayDeque のコンストラクタ", line).err().map(Err),
                source => extract_collection(source),
            };
            for item in &items {
                try_vm!(vm.reject_null(item, "ArrayDeque", line));
            }
            let list = Rc::new(crate::value::Fields::new(items));
            vm.mark_list_mutable(&list);
            vm.mark_list_mutability(&list, ListMutability::Deque);
            Some(Ok(Value::List(list)))
        }
        "ConcurrentHashMap::new" => {
            let map = Rc::new(RefCell::new(JavaHashMap::new()));
            if let Some(Value::Map(src)) = args.first() {
                let entries = src.borrow().entries();
                map.borrow_mut().reserve(entries.len());
                for (k, v) in entries {
                    try_vm!(vm.map_put(&map, k, v, line));
                }
            }
            {
                let mut map = map.borrow_mut();
                map.concurrent = true;
                map.rejects_null = true;
            }
            Some(Ok(Value::Map(map)))
        }
        "Hashtable::new" => {
            let map = Rc::new(RefCell::new(JavaHashMap::new_linked()));
            map.borrow_mut().legacy = true;
            if let Some(Value::Map(src)) = args.first() {
                let entries = src.borrow().entries();
                for (k, v) in entries {
                    try_vm!(vm.map_put(&map, k, v, line));
                }
            }
            Some(Ok(Value::Map(map)))
        }
        "LinkedHashMap::new" => {
            let map = Rc::new(RefCell::new(JavaHashMap::new_linked()));
            map.borrow_mut().access_order = matches!(args.first(), Some(Value::Bool(true)));
            if let Some(Value::Map(src)) = args.first() {
                let entries = src.borrow().entries();
                for (k, v) in entries {
                    try_vm!(vm.map_put(&map, k, v, line));
                }
            }
            Some(Ok(Value::Map(map)))
        }
        "LinkedHashSet::new" => {
            let set = Rc::new(RefCell::new(JavaHashSet::new_linked()));
            for item in extract_collection(args.first()) {
                try_vm!(vm.set_add(&set, item, line));
            }
            Some(Ok(Value::Set(set)))
        }
        "Set::removeIf" => {
            if let (Some(Value::Set(rc)), Some(Value::Closure(pred))) = (args.first(), args.get(1).cloned()) {
                let items = vm.remember_items(rc.borrow().to_vec());
                let mut to_remove = Vec::new();
                for item in items {
                    match vm.call_closure_sync(&pred, vec![item.clone()], line) {
                        Ok(Value::Bool(true)) => to_remove.push(item),
                        Ok(_) => {}
                        Err(outcome) => return Some(Err(outcome)),
                    }
                }
                let removed_any = !to_remove.is_empty();
                vm.stop_restarting();
                for item in to_remove {
                    try_vm!(vm.set_remove(rc, &item, line));
                }
                return Some(Ok(Value::Bool(removed_any)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Map::entrySet" => {
            if let Some(Value::Map(rc)) = args.first() {
                let set = crate::hash_table::JavaHashSet::from_map_entries(rc.clone());
                return Some(Ok(Value::Set(Rc::new(RefCell::new(set)))));
            }
            Some(Ok(Value::new_set(Vec::new())))
        }
        "Map.Entry::new" => {
            let (key, value) = (args.first().cloned()?, args.get(1).cloned()?);
            let is_immutable = matches!(args.get(2), Some(Value::Bool(true)));
            if is_immutable {
                try_vm!(vm.reject_null(&key, "Map.entry", line));
                try_vm!(vm.reject_null(&value, "Map.entry", line));
            }
            Some(Ok(Value::Native(NativeValue::MapEntry(new_entry(key, value, is_immutable)))))
        }
        "Map.Entry::setValue" => {
            let (Some(Value::Native(NativeValue::MapEntry(entry))), Some(value)) = (args.first(), args.get(1)) else {
                return Some(Ok(Value::Null));
            };
            if entry.is_immutable {
                let message = "この Map.Entry の値は変更できません（UnsupportedOperationException）".to_string();
                return Some(Err(vm.raise_and_stop("UnsupportedOperationException", Some("not supported".to_string()), message, line)));
            }
            try_vm!(vm.entry_value(entry, line));
            if let Some(map) = &entry.map {
                try_vm!(vm.map_put(map, entry.key.clone(), value.clone(), line));
            }
            Some(Ok(entry.value.replace(value.clone())))
        }
        "Map::ofEntries" => {
            let mut items = Vec::new();
            for arg in args {
                if let Value::Native(NativeValue::MapEntry(entry)) = arg {
                    items.extend([entry.key.clone(), entry.value()]);
                }
            }
            Some(vm.build_map_of(&items, line))
        }
        "Map::replaceAll" => {
            let (Some(Value::Map(map)), Some(Value::Closure(func))) = (args.first(), args.get(1)) else {
                return Some(Ok(Value::Null));
            };
            if map.borrow().immutable {
                let message = "変更できない Map に対して replaceAll() を呼び出しました（UnsupportedOperationException）".to_string();
                return Some(Err(vm.raise_and_stop("UnsupportedOperationException", None, message, line)));
            }
            try_vm!(for_each_entry(vm, map, line, |vm, k, v| {
                let value = vm.call_closure_sync(func, vec![k.clone(), v], line)?;
                // 値の置き換えは、要素の増減として数えない
                let count = map.borrow().mod_count;
                vm.map_put(map, k, value, line)?;
                map.borrow_mut().mod_count = count;
                Ok(())
            }));
            Some(Ok(Value::Null))
        }
        "System::arraycopy" => {
            for i in [0, 2] {
                if matches!(args.get(i), Some(Value::Null)) {
                    let message = "System.arraycopy に null は渡せません（NullPointerException）".to_string();
                    return Some(Err(vm.raise_and_stop("NullPointerException", None, message, line)));
                }
            }
            let kind = |i: usize| args.get(i).map(|v| v.to_java_string()).unwrap_or_default();
            let mismatch = [(0, "source"), (2, "destination")]
                .iter()
                .find(|(i, _)| !matches!(args.get(*i), Some(Value::Array(_))))
                .map(|(i, side)| format!("{side} type {} is not an array", vm.class_name_of(&args[*i])))
                .or_else(|| {
                    let (from, to) = (kind(5), kind(6));
                    (from != to).then(|| format!("type mismatch: can not copy {from}[] into {to}[]"))
                });
            let (Some(Value::Array(src)), Some(Value::Array(dest)), None) = (args.first(), args.get(2), &mismatch) else {
                let message = "System.arraycopy に渡した配列の型が合いません（ArrayStoreException）".to_string();
                let jdk = mismatch.map(|m| format!("arraycopy: {m}"));
                return Some(Err(vm.raise_and_stop("ArrayStoreException", jdk, message, line)));
            };
            let int = |i: usize| i64::from(args.get(i).and_then(Value::as_int).unwrap_or(0));
            let (from, to, count) = (int(1), int(3), int(4));
            let shape = |i: usize, len: usize| {
                format!("{}[{len}]", kind(i))
            };
            let (src_len, dest_len) = (src.borrow().len(), dest.borrow().len());
            let problem = if from < 0 {
                Some(format!("source index {from} out of bounds for {}", shape(5, src_len)))
            } else if to < 0 {
                Some(format!("destination index {to} out of bounds for {}", shape(6, dest_len)))
            } else if count < 0 {
                Some(format!("length {count} is negative"))
            } else if from + count > src_len as i64 {
                Some(format!("last source index {} out of bounds for {}", from + count, shape(5, src_len)))
            } else if to + count > dest_len as i64 {
                Some(format!("last destination index {} out of bounds for {}", to + count, shape(6, dest_len)))
            } else {
                None
            };
            if let Some(problem) = problem {
                let message = format!("System.arraycopy の範囲が正しくありません（{from} から {count} 個を、{to} の位置へ）");
                let jdk = Some(format!("arraycopy: {problem}"));
                return Some(Err(vm.raise_and_stop("ArrayIndexOutOfBoundsException", jdk, message, line)));
            }
            let items = src.borrow()[from as usize..(from + count) as usize].to_vec();
            dest.borrow_mut()[to as usize..(to + count) as usize].clone_from_slice(&items);
            Some(Ok(Value::Null))
        }
        "Map.Entry::getKey" => {
            if let Some(Value::Native(NativeValue::MapEntry(pair))) = args.first() {
                return Some(Ok(pair.key.clone()));
            }
            Some(Ok(Value::Null))
        }
        "Map.Entry::getValue" => {
            if let Some(Value::Native(NativeValue::MapEntry(pair))) = args.first() {
                return Some(vm.entry_value(pair, line));
            }
            Some(Ok(Value::Null))
        }
        "List::iterator" => {
            if let Some(Value::List(rc)) = args.first() {
                return Some(Ok(Value::Native(NativeValue::Iterator(Rc::new(
                    RefCell::new(crate::value::IteratorState {
                        backing: rc.clone(),
                        index: 0,
                        can_remove: false,
                        source_set: None,
                        queue: None,
                        expected_mod_count: vm.current_list_mod_count(rc),
                    }),
                )))));
            }
            Some(Ok(Value::Null))
        }
        "Set::iterator" => {
            if let Some(Value::Set(rc)) = args.first() {
                let snap = Rc::new(crate::value::Fields::new(rc.borrow().to_vec()));
                return Some(Ok(Value::Native(NativeValue::Iterator(Rc::new(
                    RefCell::new(crate::value::IteratorState {
                        backing: snap,
                        index: 0,
                        can_remove: false,
                        source_set: Some(rc.clone()),
                        queue: None,
                        expected_mod_count: rc.borrow().current_mod_count(),
                    }),
                )))));
            }
            Some(Ok(Value::Null))
        }
        "List::listIterator" => {
            if let Some(Value::List(rc)) = args.first() {
                let start = args.get(1).and_then(|v| v.as_int()).unwrap_or(0).max(0) as usize;
                return Some(Ok(Value::Native(NativeValue::Iterator(Rc::new(
                    RefCell::new(crate::value::IteratorState {
                        backing: rc.clone(),
                        index: start.min(rc.borrow().len()),
                        can_remove: false,
                        source_set: None,
                        queue: None,
                        expected_mod_count: vm.current_list_mod_count(rc),
                    }),
                )))));
            }
            Some(Ok(Value::Null))
        }
        "Iterator::forEachRemaining" => {
            let (Some(Value::Native(NativeValue::Iterator(it))), Some(Value::Closure(action))) = (args.first(), args.get(1)) else {
                return None;
            };
            loop {
                try_vm!(vm.check_iterator(it, line));
                let item = {
                    let mut st = it.borrow_mut();
                    let Some(item) = st.backing.borrow().get(st.index).cloned() else { break };
                    st.index += 1;
                    st.can_remove = true;
                    item
                };
                try_vm!(vm.call_closure_sync(action, vec![item], line));
            }
            Some(Ok(Value::Null))
        }
        "Iterator::hasNext" => {
            if let Some(Value::Native(NativeValue::Iterator(it))) = args.first() {
                let st = it.borrow();
                let len = st.backing.borrow().len();
                // 要素が減って行き過ぎたときも `true` にし、next() で例外にする（`ArrayList` と同じ）
                let has_forgotten = st.queue.as_ref().is_some_and(|q| !q.forgotten.is_empty());
                let has_next = if st.queue.is_some() { st.index < len } else { st.index != len };
                return Some(Ok(Value::Bool(has_next || has_forgotten)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Iterator::hasPrevious" => {
            if let Some(Value::Native(NativeValue::Iterator(it))) = args.first() {
                return Some(Ok(Value::Bool(it.borrow().index > 0)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Iterator::nextIndex" => {
            if let Some(Value::Native(NativeValue::Iterator(it))) = args.first() {
                return Some(Ok(Value::Int(it.borrow().index as i32)));
            }
            Some(Ok(Value::Int(0)))
        }
        "Iterator::previousIndex" => {
            if let Some(Value::Native(NativeValue::Iterator(it))) = args.first() {
                return Some(Ok(Value::Int(it.borrow().index as i32 - 1)));
            }
            Some(Ok(Value::Int(-1)))
        }
        "Iterator::previous" => {
            if let Some(Value::Native(NativeValue::Iterator(it))) = args.first() {
                try_vm!(vm.check_iterator(it, line));
                let mut st = it.borrow_mut();
                if st.index > 0 {
                    st.index -= 1;
                    let idx = st.index;
                    let item = st.backing.borrow().get(idx).cloned();
                    if let Some(v) = item {
                        st.can_remove = true;
                        return Some(Ok(v));
                    }
                }
                return Some(match vm.raise_exception_jdk(
                    "NoSuchElementException",
                    None,
                    "イテレータに前の要素がありません".to_string(),
                    line,
                ) {
                    Some(o) => Err(o),
                    None => Ok(Value::Null),
                });
            }
            Some(Ok(Value::Null))
        }
        "Iterator::set" => {
            if let Some(Value::Native(NativeValue::Iterator(it))) = args.first() {
                let val = args.get(1).cloned().unwrap_or(Value::Null);
                let st = it.borrow();
                if !st.can_remove {
                    drop(st);
                    let outcome = vm.raise_exception_jdk(
                        "IllegalStateException",
                        None,
                        "Iterator.remove() は、next() を呼んだ後に1回だけ呼び出せます（IllegalStateException）".to_string(),
                        line,
                    );
                    return Some(outcome.map_or(Ok(Value::Null), Err));
                }
                drop(st);
                try_vm!(vm.check_iterator(it, line));
                let st = it.borrow();
                if st.index > 0 {
                    let idx = st.index - 1;
                    let mut b = st.backing.borrow_mut();
                    if idx < b.len() {
                        b[idx] = val;
                    }
                }
            }
            Some(Ok(Value::Null))
        }
        "Iterator::add" => {
            if let Some(Value::Native(NativeValue::Iterator(it))) = args.first() {
                try_vm!(vm.check_iterator(it, line));
                let val = args.get(1).cloned().unwrap_or(Value::Null);
                let mut st = it.borrow_mut();
                let idx = st.index;
                st.backing.borrow_mut().insert(idx, val);
                st.index += 1;
                st.can_remove = false;
            }
            Some(Ok(Value::Null))
        }
        "Iterator::next" => {
            if let Some(Value::Native(NativeValue::Iterator(it))) = args.first() {
                try_vm!(vm.check_iterator(it, line));
                let mut st = it.borrow_mut();
                let item = st.backing.borrow().get(st.index).cloned();
                if let Some(cursor) = &mut st.queue {
                    cursor.taken = None;
                    if item.is_none() && !cursor.forgotten.is_empty() {
                        let forgotten = cursor.forgotten.remove(0);
                        cursor.taken = Some(forgotten.clone());
                        st.can_remove = true;
                        return Some(Ok(forgotten));
                    }
                }
                if let Some(v) = item {
                    st.index += 1;
                    st.can_remove = true;
                    return Some(Ok(v));
                }
                return Some(match vm.raise_exception_jdk(
                    "NoSuchElementException",
                    None,
                    "イテレータに次の要素がありません".to_string(),
                    line,
                ) {
                    Some(o) => Err(o),
                    None => Ok(Value::Null),
                });
            }
            Some(Ok(Value::Null))
        }
        "Iterator::remove" => {
            if let Some(Value::Native(NativeValue::Iterator(it))) = args.first() {
                let st = it.borrow_mut();
                if !st.can_remove {
                    drop(st);
                    let outcome = vm.raise_exception_jdk(
                        "IllegalStateException",
                        None,
                        "Iterator.remove() は、next() を呼んだ後に1回だけ呼び出せます（IllegalStateException）".to_string(),
                        line,
                    );
                    return Some(outcome.map_or(Ok(Value::Null), Err));
                }
                drop(st);
                try_vm!(vm.check_iterator(it, line));
                let cursor = it.borrow().queue.clone();
                if let Some(cursor) = cursor {
                    let index = it.borrow().index;
                    let at = match &cursor.taken {
                        Some(taken) => {
                            let items = cursor.queue.borrow().items.borrow().clone();
                            try_vm!(vm.position_of(&items, taken, line))
                        }
                        None => index.checked_sub(1),
                    };
                    let Some(at) = at else { return Some(Ok(Value::Null)) };
                    let (_, moved) = try_vm!(heap_remove(vm, &cursor.queue, at, line));
                    let mut st = it.borrow_mut();
                    st.can_remove = false;
                    match moved {
                        _ if cursor.taken.is_some() => {}
                        Some(moved) => {
                            if let Some(cursor) = &mut st.queue {
                                cursor.forgotten.push(moved);
                            }
                        }
                        None => st.index -= 1,
                    }
                    return Some(Ok(Value::Null));
                }
                let mut st = it.borrow_mut();
                if st.index > 0 {
                    st.index -= 1;
                    st.can_remove = false;
                    let idx = st.index;
                    let removed = {
                        let mut b = st.backing.borrow_mut();
                        (idx < b.len()).then(|| b.remove(idx))
                    };
                    let source = st.source_set.clone();
                    drop(st);
                    if let (Some(set), Some(item)) = (source, removed) {
                        try_vm!(vm.set_remove(&set, &item, line));
                    }
                }
            }
            Some(Ok(Value::Null))
        }
        "List::removeLastOccurrence" => {
            let Some(Value::List(rc)) = args.first() else { return None };
            let mut items = rc.borrow().clone();
            items.reverse();
            let found = try_vm!(vm.position_of(&items, args.get(1)?, line));
            if let Some(i) = found {
                rc.borrow_mut().remove(items.len() - 1 - i);
                vm.note_structural_change(rc);
            }
            Some(Ok(Value::Bool(found.is_some())))
        }
        "List::removeAll" => {
            let mut changed = false;
            if let (Some(Value::List(rc)), Some(other)) = (args.first(), args.get(1)) {
                let to_remove = extract_collection(Some(other));
                let items = rc.borrow().clone();
                let before = items.len();
                let kept = try_vm!(vm.filter_contained(items, &to_remove, false, line));
                changed = kept.len() != before;
                *rc.borrow_mut() = kept;
            }
            Some(Ok(Value::Bool(changed)))
        }
        "List::retainAll" => {
            let mut changed = false;
            if let (Some(Value::List(rc)), Some(other)) = (args.first(), args.get(1)) {
                let to_keep = extract_collection(Some(other));
                let items = rc.borrow().clone();
                let before = items.len();
                let kept = try_vm!(vm.filter_contained(items, &to_keep, true, line));
                changed = kept.len() != before;
                *rc.borrow_mut() = kept;
            }
            Some(Ok(Value::Bool(changed)))
        }
        "List::containsAll" | "Set::containsAll" => {
            if let (Some(coll), Some(other)) = (args.first(), args.get(1)) {
                let items = extract_collection(Some(coll));
                let req = extract_collection(Some(other));
                return Some(vm.contains_all(&items, &req, line).map(Value::Bool));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Map::firstKey" => {
            if let Some(Value::Map(rc)) = args.first() {
                let entries = rc.borrow();
                if let Some((k, _)) = entries.iter().next() {
                    return Some(Ok(k.clone()));
                }
                return Some(match vm.raise_exception_jdk(
                    "NoSuchElementException",
                    None,
                    "空の Map に対して firstKey() を呼び出しました".to_string(),
                    line,
                ) {
                    Some(o) => Err(o),
                    None => Ok(Value::Null),
                });
            }
            Some(Ok(Value::Null))
        }
        "Map::lastKey" => {
            if let Some(Value::Map(rc)) = args.first() {
                let entries = rc.borrow();
                if let Some((k, _)) = entries.iter().last() {
                    return Some(Ok(k.clone()));
                }
                return Some(match vm.raise_exception_jdk(
                    "NoSuchElementException",
                    None,
                    "空の Map に対して lastKey() を呼び出しました".to_string(),
                    line,
                ) {
                    Some(o) => Err(o),
                    None => Ok(Value::Null),
                });
            }
            Some(Ok(Value::Null))
        }
        "EnumSet::range" => {
            if let (Some(Value::Array(all)), Some(from), Some(to)) = (args.first(), args.get(1), args.get(2)) {
                let vals = all.borrow();
                let start = vals.iter().position(|v| v.equals(from));
                let end = vals.iter().position(|v| v.equals(to));
                if let (Some(s), Some(e)) = (start, end) {
                    if s <= e {
                        return Some(new_enum_set(vm, vals[s..=e].to_vec(), line));
                    }
                }
            }
            Some(new_enum_set(vm, Vec::new(), line))
        }
        "EnumSet::complementOf" => {
            if let (Some(Value::Array(all)), Some(existing)) = (args.first(), args.get(1)) {
                let ex = extract_collection(Some(existing));
                let comp: Vec<Value> = all
                    .borrow()
                    .iter()
                    .filter(|v| !ex.iter().any(|x| v.equals(x)))
                    .cloned()
                    .collect();
                return Some(new_enum_set(vm, comp, line));
            }
            Some(new_enum_set(vm, Vec::new(), line))
        }
        "Dynamic::getKey" | "Dynamic::getValue" => {
            let getter = &name["Dynamic::".len()..];
            Some(vm.exec_native(&format!("Map.Entry::{getter}"), args, line))
        }
        "Dynamic::stream" => match args.first() {
            Some(Value::List(rc)) | Some(Value::Array(rc)) => {
                Some(Ok(Value::Stream(rc.borrow().clone())))
            }
            Some(Value::Set(rc)) => Some(Ok(Value::Stream(rc.borrow().to_vec()))),
            Some(Value::Optional(Some(v))) => Some(Ok(Value::Stream(vec![(**v).clone()]))),
            Some(Value::Optional(None)) => Some(Ok(Value::Stream(Vec::new()))),
            _ => Some(Ok(Value::Stream(Vec::new()))),
        },
        "Dynamic::size" => match args.first() {
            Some(Value::List(rc)) | Some(Value::Array(rc)) => {
                Some(Ok(Value::Int(rc.borrow().len() as i32)))
            }
            Some(Value::Set(rc)) => Some(Ok(Value::Int(rc.borrow().len() as i32))),
            Some(Value::Map(rc)) => Some(Ok(Value::Int(rc.borrow().len() as i32))),
            _ => Some(Ok(Value::Int(0))),
        },
        "Dynamic::length" => match args.first() {
            Some(text @ (Value::Str(_) | Value::StringBuilder(_))) => {
                Some(Ok(Value::Int(vm.format_value(text).encode_utf16().count() as i32)))
            }
            Some(Value::Array(rc)) => Some(Ok(Value::Int(rc.borrow().len() as i32))),
            _ => Some(Ok(Value::Int(0))),
        },
        "Dynamic::compareTo" => {
            let a = args.first().unwrap_or(&Value::Null);
            let b = args.get(1).unwrap_or(&Value::Null);
            Some(vm.natural_compare_result(a, b, line).map(Value::Int))
        }
        "Dynamic::toUpperCase" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(Value::str(s.to_uppercase())))
        }
        "Dynamic::toLowerCase" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(Value::str(s.to_lowercase())))
        }
        "Dynamic::trim" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(Value::str(s.trim().to_string())))
        }
        "Dynamic::name" => {
            if let Some(Value::Object { fields, .. }) = args.first() {
                if let Some(Value::Str(s)) = fields.borrow().first() {
                    return Some(Ok(Value::Str(s.clone())));
                }
            }
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(Value::str(s)))
        }
        "Dynamic::ordinal" => {
            let ordinal = match args.first() {
                Some(Value::Object { fields, .. }) => fields.borrow().get(1).cloned(),
                _ => None,
            };
            Some(Ok(ordinal.unwrap_or(Value::Int(0))))
        }
        "Dynamic::isEmpty" => match args.first() {
            Some(Value::Str(s)) => Some(Ok(Value::Bool(s.is_empty()))),
            Some(Value::List(rc)) | Some(Value::Array(rc)) => {
                Some(Ok(Value::Bool(rc.borrow().is_empty())))
            }
            Some(Value::Set(rc)) => Some(Ok(Value::Bool(rc.borrow().is_empty()))),
            Some(Value::Map(rc)) => Some(Ok(Value::Bool(rc.borrow().is_empty()))),
            _ => Some(Ok(Value::Bool(true))),
        },
        "Dynamic::isBlank" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(Value::Bool(s.trim().is_empty())))
        }
        "Dynamic::test" => {
            if let Some(Value::Closure(func)) = args.first().cloned() {
                let arg = args.get(1).cloned().unwrap_or(Value::Null);
                match vm.call_closure_sync(&func, vec![arg], line) {
                    Ok(v) => return Some(Ok(v)),
                    Err(o) => return Some(Err(o)),
                }
            }
            Some(Ok(Value::Bool(false)))
        }
        "Dynamic::apply" => {
            if let Some(Value::Closure(func)) = args.first().cloned() {
                let call_args: Vec<Value> = args[1..].to_vec();
                match vm.call_closure_sync(&func, call_args, line) {
                    Ok(v) => return Some(Ok(v)),
                    Err(o) => return Some(Err(o)),
                }
            }
            Some(Ok(Value::Null))
        }

        // ===== java.util.Random =====
        "Random::new" => {
            let seed = args.first().and_then(|v| v.as_long()).unwrap_or_else(|| vm.next_random_u64() as i64);
            Some(Ok(Value::Native(NativeValue::Random(Rc::new(RefCell::new(JavaRandom::new(seed)))))))
        }
        _ if name.starts_with("Random::") && name != "Random::nextBytes" => {
            let Some(Value::Native(NativeValue::Random(rc))) = args.first() else {
                return Some(Ok(Value::Null));
            };
            Some(random_method(vm, &name["Random::".len()..], rc, &args[1..], line))
        }

        // ===== java.util.UUID =====
        "UUID::randomUUID" => {
            let a = vm.next_random_u64();
            let b = vm.next_random_u64();
            // UUID v4 format: xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx
            let p1 = (a >> 32) as u32;
            let p2 = ((a >> 16) & 0xFFFF) as u16;
            let p3 = (((a & 0xFFFF) as u16) & 0x0FFF) | 0x4000;
            let p4 = (((b >> 48) as u16) & 0x3FFF) | 0x8000;
            let p5 = b & 0xFFFF_FFFF_FFFF;
            let uuid = format!("{:08x}-{:04x}-{:04x}-{:04x}-{:012x}", p1, p2, p3, p4, p5);
            Some(Ok(Value::Native(NativeValue::Uuid(uuid))))
        }
        "UUID::fromString" => {
            let s = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            Some(Ok(Value::Native(NativeValue::Uuid(s))))
        }

        // ===== java.util.StringJoiner =====
        "StringJoiner::new" => {
            let delim = args.first().map(|v| vm.format_value(v)).unwrap_or_default();
            let prefix = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
            let suffix = args.get(2).map(|v| vm.format_value(v)).unwrap_or_default();
            let sj = StringJoinerState {
                delimiter: delim,
                prefix,
                suffix,
                empty_value: None,
                items: Vec::new(),
            };
            Some(Ok(Value::Native(NativeValue::StringJoiner(Rc::new(RefCell::new(sj))))))
        }
        "StringJoiner::add" => {
            if let Some(Value::Native(NativeValue::StringJoiner(rc))) = args.first() {
                let s = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
                rc.borrow_mut().items.push(s);
                return Some(Ok(args[0].clone()));
            }
            Some(Ok(Value::Null))
        }
        "StringJoiner::merge" => {
            if let (
                Some(Value::Native(NativeValue::StringJoiner(a))),
                Some(Value::Native(NativeValue::StringJoiner(b))),
            ) = (args.first(), args.get(1))
            {
                let other = b.borrow();
                if !other.items.is_empty() {
                    let joined = other.items.join(&other.delimiter);
                    drop(other);
                    a.borrow_mut().items.push(joined);
                }
                return Some(Ok(args[0].clone()));
            }
            Some(Ok(Value::Null))
        }
        "StringJoiner::setEmptyValue" => {
            if let Some(Value::Native(NativeValue::StringJoiner(rc))) = args.first() {
                let s = args.get(1).map(|v| vm.format_value(v)).unwrap_or_default();
                rc.borrow_mut().empty_value = Some(s);
                return Some(Ok(args[0].clone()));
            }
            Some(Ok(Value::Null))
        }
        "StringJoiner::length" => {
            if let Some(Value::Native(NativeValue::StringJoiner(rc))) = args.first() {
                let len = rc.borrow().render().chars().count() as i32;
                return Some(Ok(Value::Int(len)));
            }
            Some(Ok(Value::Int(0)))
        }
        "StringJoiner::toString" => {
            if let Some(Value::Native(NativeValue::StringJoiner(rc))) = args.first() {
                return Some(Ok(Value::str(rc.borrow().render())));
            }
            Some(Ok(Value::str(String::new())))
        }

        _ => None,
    }
}

/// 範囲が空なら IllegalArgumentException を投げる
fn check_random_range(vm: &mut Vm, valid: bool, message: &str, line: u32) -> Result<(), VmOutcome> {
    if !valid {
        if let Some(o) = vm.raise_exception("IllegalArgumentException", message.to_string(), line) {
            return Err(o);
        }
    }
    Ok(())
}

fn random_method(
    vm: &mut Vm,
    method: &str,
    random: &Rc<RefCell<JavaRandom>>,
    args: &[Value],
    line: u32,
) -> Result<Value, VmOutcome> {
    const RANGE: &str = "bound must be greater than origin";
    const POSITIVE: &str = "bound must be positive";
    let int = |i: usize| args.get(i).and_then(|v| v.as_int()).unwrap_or(0);
    let long = |i: usize| args.get(i).and_then(|v| v.as_long()).unwrap_or(0);
    let double = |i: usize| args.get(i).and_then(|v| v.as_double()).unwrap_or(0.0);
    Ok(match (method, args.len()) {
        ("setSeed", _) => {
            random.borrow_mut().set_seed(long(0));
            Value::Null
        }
        ("nextInt", 0) => Value::Int(random.borrow_mut().next_int()),
        ("nextInt", 1) => {
            check_random_range(vm, int(0) > 0, POSITIVE, line)?;
            Value::Int(random.borrow_mut().next_int_bound(int(0)))
        }
        ("nextInt", _) => {
            check_random_range(vm, int(0) < int(1), RANGE, line)?;
            Value::Int(random.borrow_mut().next_int_range(int(0), int(1)))
        }
        ("nextLong", 0) => Value::Long(random.borrow_mut().next_long()),
        ("nextLong", 1) => {
            check_random_range(vm, long(0) > 0, POSITIVE, line)?;
            Value::Long(random.borrow_mut().next_long_range(0, long(0)))
        }
        ("nextLong", _) => {
            check_random_range(vm, long(0) < long(1), RANGE, line)?;
            Value::Long(random.borrow_mut().next_long_range(long(0), long(1)))
        }
        ("nextDouble", 0) => Value::Double(random.borrow_mut().next_double()),
        ("nextDouble", 1) => {
            check_random_range(vm, double(0) > 0.0, "bound must be finite and positive", line)?;
            Value::Double(random.borrow_mut().next_double_range(0.0, double(0)))
        }
        ("nextDouble", _) => {
            check_random_range(vm, double(0) < double(1), RANGE, line)?;
            Value::Double(random.borrow_mut().next_double_range(double(0), double(1)))
        }
        ("nextFloat", _) => Value::Float(random.borrow_mut().next_float()),
        ("nextBoolean", _) => Value::Bool(random.borrow_mut().next_boolean()),
        ("nextGaussian", _) => Value::Double(random.borrow_mut().next_gaussian()),
        ("ints" | "longs" | "doubles", n) => {
            // 引数は（個数）、（下限, 上限）、（個数, 下限, 上限）のどれか
            let count = (n % 2 == 1).then(|| long(0));
            let at = n % 2;
            let ranged = n >= 2;
            check_random_range(vm, count.is_none_or(|c| c >= 0), "size must be non-negative", line)?;
            let kind = match method {
                "ints" => {
                    check_random_range(vm, !ranged || int(at) < int(at + 1), RANGE, line)?;
                    RandomKind::Int(ranged.then(|| (int(at), int(at + 1))))
                }
                "longs" => {
                    check_random_range(vm, !ranged || long(at) < long(at + 1), RANGE, line)?;
                    RandomKind::Long(ranged.then(|| (long(at), long(at + 1))))
                }
                _ => {
                    check_random_range(vm, !ranged || double(at) < double(at + 1), RANGE, line)?;
                    RandomKind::Double(ranged.then(|| (double(at), double(at + 1))))
                }
            };
            let ops = count.map(|c| StreamOp::Limit(c as usize)).into_iter().collect();
            Value::LazyStream(Rc::new(LazyStream { source: StreamSource::Random(random.clone(), kind), ops }))
        }
        _ => Value::Null,
    })
}

/// JDK と同じ順に調べる。並んでいない配列や、同じ値が並ぶ配列でも、同じ結果になる
fn binary_search(items: &[Value], key: &Value) -> i32 {
    let (mut low, mut high) = (0, items.len());
    while low < high {
        // JDK の `high` は、範囲に含まれる最後の位置
        let mid = (low + high - 1) / 2;
        match compare_sortable_values(&items[mid], key) {
            std::cmp::Ordering::Less => low = mid + 1,
            std::cmp::Ordering::Greater => high = mid,
            std::cmp::Ordering::Equal => return mid as i32,
        }
    }
    -(low as i32) - 1
}

fn extract_collection(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::List(rc)) | Some(Value::Array(rc)) => rc.borrow().clone(),
        Some(Value::Set(rc)) => rc.borrow().to_vec(),
        Some(Value::Native(NativeValue::PriorityQueue(rc))) => rc.borrow().items.borrow().clone(),
        _ => Vec::new(),
    }
}

/// 配列を広げたときの、新しい要素の値
fn empty_element(array: &crate::value::Fields) -> Value {
    use demitasse_core::bytecode::{ArrayBase, ArrayType};
    match array.array_type() {
        Some(ArrayType { base: ArrayBase::Primitive(letter), dims: 1 }) => match letter {
            b'J' => Value::Long(0),
            b'F' => Value::Float(0.0),
            b'D' => Value::Double(0.0),
            b'C' => Value::Char(0),
            b'Z' => Value::Bool(false),
            _ => Value::Int(0),
        },
        Some(_) => Value::Null,
        None => array.borrow().first().map_or(Value::Null, zero_like),
    }
}

fn zero_like(v: &Value) -> Value {
    match v {
        Value::Int(_) => Value::Int(0),
        Value::Double(_) => Value::Double(0.0),
        Value::Char(_) => Value::Char(0),
        Value::Bool(_) => Value::Bool(false),
        _ => Value::Null,
    }
}

fn new_entry(key: Value, value: Value, is_immutable: bool) -> Rc<crate::value::MapEntry> {
    Rc::new(crate::value::MapEntry { key, value: RefCell::new(value), map: None, seen: Default::default(), is_immutable })
}

fn deep_equals(vm: &mut Vm, a: &Value, b: &Value, line: u32) -> Result<bool, VmOutcome> {
    let (Value::Array(x), Value::Array(y)) = (a, b) else {
        return vm.values_equal_vm(a, b, line);
    };
    let (x, y) = (x.borrow().clone(), y.borrow().clone());
    if x.len() != y.len() {
        return Ok(false);
    }
    for (e1, e2) in x.iter().zip(&y) {
        if !deep_equals(vm, e1, e2, line)? {
            return Ok(false);
        }
    }
    Ok(true)
}

type Queue = RefCell<crate::value::PriorityQueueState>;

// PriorityQueue の二分ヒープ。表示や反復の順序も一致するように、JDK と同じ手順で並べ替える

fn heap_sift_up(vm: &mut Vm, items: &mut [Value], comp: Option<&Value>, mut k: usize, line: u32) -> Result<usize, VmOutcome> {
    while k > 0 {
        let parent = (k - 1) / 2;
        if vm.compare_with(comp, &items[k], &items[parent], line)?.is_ge() {
            break;
        }
        items.swap(k, parent);
        k = parent;
    }
    Ok(k)
}

/// 最後に落ち着いた位置を返す
fn heap_sift_down(vm: &mut Vm, items: &mut [Value], comp: Option<&Value>, mut k: usize, line: u32) -> Result<usize, VmOutcome> {
    while k < items.len() / 2 {
        let mut child = 2 * k + 1;
        if child + 1 < items.len() && vm.compare_with(comp, &items[child], &items[child + 1], line)?.is_gt() {
            child += 1;
        }
        if vm.compare_with(comp, &items[k], &items[child], line)?.is_le() {
            break;
        }
        items.swap(k, child);
        k = child;
    }
    Ok(k)
}

fn heap_add(vm: &mut Vm, queue: &Queue, value: Value, line: u32) -> Result<(), VmOutcome> {
    let comp = queue.borrow().comparator.clone().map(Value::Closure);
    let mut items = queue.borrow().items.borrow().clone();
    items.push(value);
    let last = items.len() - 1;
    heap_sift_up(vm, &mut items, comp.as_ref(), last, line)?;
    replace_heap(vm, queue, items);
    Ok(())
}

fn replace_heap(vm: &mut Vm, queue: &Queue, items: Vec<Value>) {
    let shared = queue.borrow().items.clone();
    *shared.borrow_mut() = items;
    vm.note_structural_change(&shared);
}

/// 取り除いた要素と、並べ直すときに `i` より前へ動いた要素
fn heap_remove(vm: &mut Vm, queue: &Queue, i: usize, line: u32) -> Result<(Value, Option<Value>), VmOutcome> {
    let comp = queue.borrow().comparator.clone().map(Value::Closure);
    let mut items = queue.borrow().items.borrow().clone();
    let removed = items.swap_remove(i);
    let mut moved = None;
    if i < items.len() && heap_sift_down(vm, &mut items, comp.as_ref(), i, line)? == i {
        let last = items[i].clone();
        if heap_sift_up(vm, &mut items, comp.as_ref(), i, line)? != i {
            moved = Some(last);
        }
    }
    replace_heap(vm, queue, items);
    Ok((removed, moved))
}

fn deep_hash(vm: &mut Vm, value: &Value, line: u32) -> Result<i32, VmOutcome> {
    let Value::Array(items) = value else { return vm.combined_hash(0, std::slice::from_ref(value), line) };
    let items = items.borrow().clone();
    items.iter().try_fold(1i32, |h, item| Ok(h.wrapping_mul(31).wrapping_add(deep_hash(vm, item, line)?)))
}

fn new_enum_set(vm: &mut Vm, items: Vec<Value>, line: u32) -> Result<Value, VmOutcome> {
    let set = new_tree_set(vm, None, items, line)?;
    if let Value::Set(rc) = &set {
        rc.borrow_mut().label.0 = Some("java.util.RegularEnumSet");
    }
    Ok(set)
}
