use crate::value::{NativeValue, StringJoinerState, Value};
use crate::vm::{compare_sortable_values, Vm, VmOutcome};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::rc::Rc;

/// Returns `Some(Ok(val))` if handled, `Some(Err(outcome))` if runtime error/exception,
/// or `None` if `name` does not belong to `stdlib_util`.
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
            Some(Ok(Value::Bool(deep_equals(vm, a, b))))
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
                let msg = args
                    .get(1)
                    .map(|v| vm.format_value(v))
                    .unwrap_or_else(|| "Objects.requireNonNull に null が渡されました".to_string());
                if let Some(outcome) = vm.raise_exception("NullPointerException", msg, line) {
                    return Some(Err(outcome));
                }
                return Some(Ok(Value::Null));
            }
            Some(Ok(a.clone()))
        }
        "Objects::requireNonNullElse" => {
            let a = args.first().unwrap_or(&Value::Null);
            let def = args.get(1).unwrap_or(&Value::Null);
            if !matches!(a, Value::Null) {
                Some(Ok(a.clone()))
            } else if !matches!(def, Value::Null) {
                Some(Ok(def.clone()))
            } else {
                if let Some(outcome) = vm.raise_exception(
                    "NullPointerException",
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
                Some(Ok(Value::str(vm.format_value(a))))
            }
        }
        "Objects::hashCode" => {
            let a = args.first().unwrap_or(&Value::Null);
            Some(Ok(Value::Int(hash_value(vm, a))))
        }
        "Objects::hash" => {
            let mut h: i32 = 1;
            for a in args {
                h = h.wrapping_mul(31).wrapping_add(hash_value(vm, a));
            }
            Some(Ok(Value::Int(h)))
        }

        // ===== java.util.Collections =====
        "Collections::sort" => {
            if let Some(Value::List(rc)) = args.first() {
                let mut items = rc.borrow().clone();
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
                let mut v = rc.borrow_mut();
                let n = v.len();
                for i in (1..n).rev() {
                    let j = (vm.next_random_u64() as usize) % (i + 1);
                    v.swap(i, j);
                }
            }
            Some(Ok(Value::Null))
        }
        "Collections::min" => {
            let items = extract_collection(args.first());
            if items.is_empty() {
                if let Some(o) = vm.raise_exception(
                    "NoSuchElementException",
                    "空のコレクションから min を取得できません".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
                return Some(Ok(Value::Null));
            }
            let mut best = items[0].clone();
            for item in &items[1..] {
                match vm.compare_values_natural(item, &best, line) {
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
                if let Some(o) = vm.raise_exception(
                    "NoSuchElementException",
                    "空のコレクションから max を取得できません".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
                return Some(Ok(Value::Null));
            }
            let mut best = items[0].clone();
            for item in &items[1..] {
                match vm.compare_values_natural(item, &best, line) {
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
            let count = items.iter().filter(|x| vm.values_equal(x, target)).count() as i32;
            Some(Ok(Value::Int(count)))
        }
        "Collections::swap" => {
            if let Some(Value::List(rc)) = args.first() {
                let i = args.get(1).and_then(|v| v.as_int()).unwrap_or(0) as usize;
                let j = args.get(2).and_then(|v| v.as_int()).unwrap_or(0) as usize;
                let mut v = rc.borrow_mut();
                if i < v.len() && j < v.len() {
                    v.swap(i, j);
                }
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
                vm.mark_list_mutability(rc, crate::vm::ListMutability::Immutable);
            }
            Some(Ok(v))
        }
        "Collections::emptySet" => {
            let v = Value::new_set(Vec::new());
            if let Value::Set(ref rc) = v {
                rc.borrow_mut().immutable = true;
            }
            Some(Ok(v))
        }
        "Collections::emptyMap" => {
            let v = Value::new_map(Vec::new());
            if let Value::Map(ref rc) = v {
                rc.borrow_mut().immutable = true;
            }
            Some(Ok(v))
        }
        "Collections::singletonList" => {
            let v = args.first().cloned().unwrap_or(Value::Null);
            let list = Value::new_list(vec![v]);
            if let Value::List(ref rc) = list {
                vm.mark_list_mutability(rc, crate::vm::ListMutability::Immutable);
            }
            Some(Ok(list))
        }
        "Collections::singleton" => {
            let v = args.first().cloned().unwrap_or(Value::Null);
            let set = Value::new_set(vec![v]);
            if let Value::Set(ref rc) = set {
                rc.borrow_mut().immutable = true;
            }
            Some(Ok(set))
        }
        "Collections::unmodifiableList" => {
            let items = extract_collection(args.first());
            let list = Value::new_list(items);
            if let Value::List(ref rc) = list {
                vm.mark_list_mutability(rc, crate::vm::ListMutability::Immutable);
            }
            Some(Ok(list))
        }
        "Collections::unmodifiableSet" => {
            let items = extract_collection(args.first());
            let set = Value::new_set(items);
            if let Value::Set(ref rc) = set {
                rc.borrow_mut().immutable = true;
            }
            Some(Ok(set))
        }
        "Collections::unmodifiableMap" => {
            if let Some(Value::Map(rc)) = args.first() {
                let mut cloned = rc.borrow().clone();
                cloned.immutable = true;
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
                vm.mark_list_mutability(rc, crate::vm::ListMutability::Immutable);
            }
            Some(Ok(list))
        }
        "Collections::binarySearch" => {
            let items = extract_collection(args.first());
            let key = args.get(1).unwrap_or(&Value::Null);
            let idx = match items.binary_search_by(|x| compare_sortable_values(x, key)) {
                Ok(i) => i as i32,
                Err(ins) => -(ins as i32) - 1,
            };
            Some(Ok(Value::Int(idx)))
        }
        "Collections::disjoint" => {
            let a = extract_collection(args.first());
            let b = extract_collection(args.get(1));
            let any_common = a.iter().any(|x| b.iter().any(|y| vm.values_equal(x, y)));
            Some(Ok(Value::Bool(!any_common)))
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
                    let mut s = rc.borrow_mut();
                    for item in &args[1..] {
                        if s.add_with(item.clone(), |a, b| vm.values_equal(a, b)) {
                            changed = true;
                        }
                    }
                }
                _ => {}
            }
            Some(Ok(Value::Bool(changed)))
        }

        // ===== java.util.Arrays extras =====
        "Arrays::copyOf" => {
            let new_len = args.get(1).and_then(|v| v.as_int()).unwrap_or(0).max(0) as usize;
            if let Some(Value::Array(rc)) = args.first() {
                let src = rc.borrow();
                let mut out = Vec::with_capacity(new_len);
                let fill = src.first().map(zero_like).unwrap_or(Value::Null);
                for i in 0..new_len {
                    if i < src.len() {
                        out.push(src[i].clone());
                    } else {
                        out.push(fill.clone());
                    }
                }
                return Some(Ok(Value::new_array(out)));
            }
            Some(Ok(Value::new_array(Vec::new())))
        }
        "Arrays::copyOfRange" => {
            let from = args.get(1).and_then(|v| v.as_int()).unwrap_or(0).max(0) as usize;
            let to = args.get(2).and_then(|v| v.as_int()).unwrap_or(0).max(0) as usize;
            if let Some(Value::Array(rc)) = args.first() {
                let src = rc.borrow();
                let new_len = to.saturating_sub(from);
                let fill = src.first().map(zero_like).unwrap_or(Value::Null);
                let mut out = Vec::with_capacity(new_len);
                for i in from..to {
                    if i < src.len() {
                        out.push(src[i].clone());
                    } else {
                        out.push(fill.clone());
                    }
                }
                return Some(Ok(Value::new_array(out)));
            }
            Some(Ok(Value::new_array(Vec::new())))
        }
        "Arrays::fill" => {
            if let Some(Value::Array(rc)) = args.first() {
                let val = args.get(1).cloned().unwrap_or(Value::Null);
                let mut v = rc.borrow_mut();
                for slot in v.iter_mut() {
                    *slot = val.clone();
                }
            }
            Some(Ok(Value::Null))
        }
        "Arrays::equals" => {
            let eq = match (args.first(), args.get(1)) {
                (Some(Value::Null), Some(Value::Null)) => true,
                (Some(Value::Array(a)), Some(Value::Array(b))) => {
                    let av = a.borrow();
                    let bv = b.borrow();
                    av.len() == bv.len()
                        && av.iter().zip(bv.iter()).all(|(x, y)| vm.values_equal(x, y))
                }
                _ => false,
            };
            Some(Ok(Value::Bool(eq)))
        }
        "Arrays::asList" => {
            let list = if args.len() == 1 {
                if let Value::Array(rc) = &args[0] {
                    Value::new_list(rc.borrow().clone())
                } else {
                    Value::new_list(args.to_vec())
                }
            } else {
                Value::new_list(args.to_vec())
            };
            if let Value::List(ref rc) = list {
                vm.mark_list_mutability(rc, crate::vm::ListMutability::FixedSize);
            }
            Some(Ok(list))
        }
        "Arrays::binarySearch" => {
            let key = args.get(1).unwrap_or(&Value::Null);
            if let Some(Value::Array(rc)) = args.first() {
                let arr = rc.borrow();
                let idx = match arr.binary_search_by(|x| compare_sortable_values(x, key)) {
                    Ok(i) => i as i32,
                    Err(ins) => -(ins as i32) - 1,
                };
                return Some(Ok(Value::Int(idx)));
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
                let snap = Rc::new(RefCell::new(rev));
                return Some(Ok(Value::Native(NativeValue::Iterator(Rc::new(
                    RefCell::new(crate::value::IteratorState {
                        backing: snap,
                        index: 0,
                        can_remove: false,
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
        "List::removeFirst" | "List::pop" => {
            if let Some(Value::List(rc)) = args.first() {
                let mut v = rc.borrow_mut();
                if v.is_empty() {
                    if let Some(o) = vm.raise_exception(
                        "NoSuchElementException",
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
                if let Some(o) = vm.raise_exception(
                    "NoSuchElementException",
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
                if let Some(o) = vm.raise_exception(
                    "NoSuchElementException",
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
                if let Some(o) = vm.raise_exception(
                    "NoSuchElementException",
                    "空のリストから末尾要素を取得できません".to_string(),
                    line,
                ) {
                    return Some(Err(o));
                }
            }
            Some(Ok(Value::Null))
        }
        "List::addAll" => {
            let items = extract_collection(args.get(1));
            let changed = !items.is_empty();
            if let Some(Value::List(rc)) = args.first() {
                rc.borrow_mut().extend(items);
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
            let from = args.get(1).and_then(|v| v.as_int()).unwrap_or(0).max(0) as usize;
            let to = args.get(2).and_then(|v| v.as_int()).unwrap_or(0).max(0) as usize;
            if let Some(Value::List(rc)) = args.first() {
                let slice = {
                    let v = rc.borrow();
                    let to = to.min(v.len());
                    let from = from.min(to);
                    (from, to, v[from..to].to_vec())
                };
                let sub = Value::new_list(slice.2);
                if let Value::List(ref sub_rc) = sub {
                    vm.register_sublist_view(sub_rc, rc.clone(), slice.0, slice.1);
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
                vm.mark_list_mutability(rc, crate::vm::ListMutability::Immutable);
            }
            Some(Ok(list))
        }
        "List::replaceAll" => {
            if let (Some(Value::List(rc)), Some(Value::Closure(func))) = (args.first(), args.get(1).cloned()) {
                let items = rc.borrow().clone();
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
                            Ok(Value::Exception { ex_type, message, cause }) => {
                                let jp = message.clone().unwrap_or_else(|| ex_type.clone());
                                if let Some(o) = vm.raise_exception_with_cause(&ex_type, message, cause, jp, line) {
                                    return Some(Err(o));
                                }
                                return Some(Ok(Value::Null));
                            }
                            Ok(v) => {
                                let msg = vm.format_value(&v);
                                if let Some(o) = vm.raise_exception("NoSuchElementException", msg, line) {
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
                let mut items = rc.borrow().to_vec();
                items.sort_by(compare_sortable_values);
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
                let mut items = rc.borrow().to_vec();
                items.sort_by(compare_sortable_values);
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
            let target = args.get(1).unwrap_or(&Value::Null);
            if let Some(Value::Set(rc)) = args.first() {
                let mut items = rc.borrow().to_vec();
                items.sort_by(compare_sortable_values);
                let res = match name {
                    "Set::ceiling" => items.into_iter().find(|x| compare_sortable_values(x, target) != std::cmp::Ordering::Less),
                    "Set::higher" => items.into_iter().find(|x| compare_sortable_values(x, target) == std::cmp::Ordering::Greater),
                    "Set::floor" => items.into_iter().rev().find(|x| compare_sortable_values(x, target) != std::cmp::Ordering::Greater),
                    "Set::lower" => items.into_iter().rev().find(|x| compare_sortable_values(x, target) == std::cmp::Ordering::Less),
                    _ => None,
                };
                return Some(Ok(res.unwrap_or(Value::Null)));
            }
            Some(Ok(Value::Null))
        }
        "Set::headSet" => {
            let to = args.get(1).unwrap_or(&Value::Null);
            let inclusive = args.get(2).and_then(|v| v.as_bool()).unwrap_or(false);
            if let Some(Value::Set(rc)) = args.first() {
                let mut items = rc.borrow().to_vec();
                items.sort_by(compare_sortable_values);
                let filtered: Vec<Value> = items
                    .into_iter()
                    .filter(|x| {
                        let o = compare_sortable_values(x, to);
                        o == std::cmp::Ordering::Less || (inclusive && o == std::cmp::Ordering::Equal)
                    })
                    .collect();
                return Some(Ok(Value::Set(Rc::new(RefCell::new(
                    crate::hash_table::JavaHashSet::from_ordered_elems(filtered),
                )))));
            }
            Some(Ok(Value::new_set(Vec::new())))
        }
        "Set::tailSet" => {
            let from = args.get(1).unwrap_or(&Value::Null);
            let inclusive = args.get(2).and_then(|v| v.as_bool()).unwrap_or(true);
            if let Some(Value::Set(rc)) = args.first() {
                let mut items = rc.borrow().to_vec();
                items.sort_by(compare_sortable_values);
                let filtered: Vec<Value> = items
                    .into_iter()
                    .filter(|x| {
                        let o = compare_sortable_values(x, from);
                        o == std::cmp::Ordering::Greater || (inclusive && o == std::cmp::Ordering::Equal)
                    })
                    .collect();
                return Some(Ok(Value::Set(Rc::new(RefCell::new(
                    crate::hash_table::JavaHashSet::from_ordered_elems(filtered),
                )))));
            }
            Some(Ok(Value::new_set(Vec::new())))
        }
        "Set::subSet" => {
            let from = args.get(1).unwrap_or(&Value::Null);
            let to = args.get(2).unwrap_or(&Value::Null);
            if let Some(Value::Set(rc)) = args.first() {
                let mut items = rc.borrow().to_vec();
                items.sort_by(compare_sortable_values);
                let filtered: Vec<Value> = items
                    .into_iter()
                    .filter(|x| {
                        compare_sortable_values(x, from) != std::cmp::Ordering::Less
                            && compare_sortable_values(x, to) == std::cmp::Ordering::Less
                    })
                    .collect();
                return Some(Ok(Value::Set(Rc::new(RefCell::new(
                    crate::hash_table::JavaHashSet::from_ordered_elems(filtered),
                )))));
            }
            Some(Ok(Value::new_set(Vec::new())))
        }
        "Set::pollFirst" | "Set::pollLast" => {
            if let Some(Value::Set(rc)) = args.first() {
                let mut items = rc.borrow().to_vec();
                items.sort_by(compare_sortable_values);
                let chosen = if name == "Set::pollFirst" {
                    items.into_iter().next()
                } else {
                    items.into_iter().last()
                };
                if let Some(val) = chosen {
                    rc.borrow_mut().remove_with(&val, |a, b| vm.values_equal(a, b));
                    return Some(Ok(val));
                }
            }
            Some(Ok(Value::Null))
        }
        "Set::addAll" => {
            let items = extract_collection(args.get(1));
            let mut changed = false;
            if let Some(Value::Set(rc)) = args.first() {
                let mut s = rc.borrow_mut();
                for item in items {
                    if s.add_with(item, |a, b| vm.values_equal(a, b)) {
                        changed = true;
                    }
                }
            }
            Some(Ok(Value::Bool(changed)))
        }
        "Set::removeAll" => {
            let items = extract_collection(args.get(1));
            let mut changed = false;
            if let Some(Value::Set(rc)) = args.first() {
                let mut s = rc.borrow_mut();
                for item in &items {
                    if s.remove_with(item, |a, b| vm.values_equal(a, b)) {
                        changed = true;
                    }
                }
            }
            Some(Ok(Value::Bool(changed)))
        }
        "Set::retainAll" => {
            let items = extract_collection(args.get(1));
            let mut changed = false;
            if let Some(Value::Set(rc)) = args.first() {
                let mut s = rc.borrow_mut();
                changed = s.retain(|x| items.iter().any(|y| vm.values_equal(x, y)));
            }
            Some(Ok(Value::Bool(changed)))
        }
        "Set::copyOf" => {
            let items = extract_collection(args.first());
            let mut out = crate::hash_table::JavaHashSet::new();
            for item in items {
                out.add_with(item, |a, b| vm.values_equal(a, b));
            }
            out.immutable = true;
            Some(Ok(Value::Set(Rc::new(RefCell::new(out)))))
        }
        "Set::forEach" => {
            if let (Some(Value::Set(rc)), Some(Value::Closure(func))) = (args.first(), args.get(1).cloned()) {
                let items = rc.borrow().to_vec();
                for item in items {
                    if let Err(outcome) = vm.call_closure_sync(&func, vec![item], line) {
                        return Some(Err(outcome));
                    }
                }
            }
            Some(Ok(Value::Null))
        }

        // ===== Map extras =====
        "Map::floorKey" | "Map::ceilingKey" | "Map::higherKey" | "Map::lowerKey" => {
            let target = args.get(1).unwrap_or(&Value::Null);
            if let Some(Value::Map(rc)) = args.first() {
                let mut entries = rc.borrow().entries();
                entries.sort_by(|a, b| compare_sortable_values(&a.0, &b.0));
                let res = match name {
                    "Map::ceilingKey" => entries.into_iter().find(|(k, _)| compare_sortable_values(k, target) != std::cmp::Ordering::Less).map(|(k, _)| k),
                    "Map::higherKey" => entries.into_iter().find(|(k, _)| compare_sortable_values(k, target) == std::cmp::Ordering::Greater).map(|(k, _)| k),
                    "Map::floorKey" => entries.into_iter().rev().find(|(k, _)| compare_sortable_values(k, target) != std::cmp::Ordering::Greater).map(|(k, _)| k),
                    "Map::lowerKey" => entries.into_iter().rev().find(|(k, _)| compare_sortable_values(k, target) == std::cmp::Ordering::Less).map(|(k, _)| k),
                    _ => None,
                };
                return Some(Ok(res.unwrap_or(Value::Null)));
            }
            Some(Ok(Value::Null))
        }
        "Set::descendingSet" => {
            if let Some(Value::Set(rc)) = args.first() {
                let mut items = rc.borrow().to_vec();
                items.sort_by(|a, b| compare_sortable_values(b, a));
                let mut s = crate::hash_table::JavaHashSet::new_linked();
                for it in items {
                    s.add_with(it, |a, b| vm.values_equal(a, b));
                }
                return Some(Ok(Value::Set(Rc::new(RefCell::new(s)))));
            }
            Some(Ok(Value::Null))
        }
        "Set::descendingIterator" => {
            if let Some(Value::Set(rc)) = args.first() {
                let mut items = rc.borrow().to_vec();
                items.sort_by(|a, b| compare_sortable_values(b, a));
                let state = crate::value::IteratorState {
                    backing: Rc::new(RefCell::new(items)),
                    index: 0,
                    can_remove: false,
                };
                return Some(Ok(Value::Native(NativeValue::Iterator(Rc::new(RefCell::new(state))))));
            }
            Some(Ok(Value::Null))
        }
        "Map::firstEntry" | "Map::lastEntry" | "Map::pollFirstEntry" | "Map::pollLastEntry" => {
            if let Some(Value::Map(rc)) = args.first() {
                let mut entries = rc.borrow().entries();
                entries.sort_by(|a, b| compare_sortable_values(&a.0, &b.0));
                let chosen = if name == "Map::firstEntry" || name == "Map::pollFirstEntry" {
                    entries.into_iter().next()
                } else {
                    entries.into_iter().last()
                };
                if let Some((k, v)) = chosen {
                    if name == "Map::pollFirstEntry" || name == "Map::pollLastEntry" {
                        rc.borrow_mut().remove_with(&k, |a, b| vm.values_equal(a, b));
                    }
                    return Some(Ok(Value::Native(NativeValue::MapEntry(Box::new((k, v))))));
                }
            }
            Some(Ok(Value::Null))
        }
        "Map::descendingMap" => {
            if let Some(Value::Map(rc)) = args.first() {
                let mut entries = rc.borrow().entries();
                entries.sort_by(|a, b| compare_sortable_values(&b.0, &a.0));
                let mut m = crate::hash_table::JavaHashMap::new_linked();
                for (k, v) in entries {
                    m.put_with(k, v, |a, b| vm.values_equal(a, b));
                }
                return Some(Ok(Value::Map(Rc::new(RefCell::new(m)))));
            }
            Some(Ok(Value::Null))
        }
        "Map::descendingKeySet" => {
            if let Some(Value::Map(rc)) = args.first() {
                let mut entries = rc.borrow().entries();
                entries.sort_by(|a, b| compare_sortable_values(&b.0, &a.0));
                let mut s = crate::hash_table::JavaHashSet::new_linked();
                for (k, _) in entries {
                    s.add_with(k, |a, b| vm.values_equal(a, b));
                }
                return Some(Ok(Value::Set(Rc::new(RefCell::new(s)))));
            }
            Some(Ok(Value::Null))
        }
        "Map::headMap" | "Map::tailMap" | "Map::subMap" => {
            if let Some(Value::Map(rc)) = args.first() {
                let mut entries = rc.borrow().entries();
                entries.sort_by(|a, b| compare_sortable_values(&a.0, &b.0));
                let mut m = crate::hash_table::JavaHashMap::new_linked();
                match name {
                    "Map::headMap" => {
                        let to = args.get(1).unwrap_or(&Value::Null);
                        let inc = args.get(2).and_then(|v| v.as_bool()).unwrap_or(false);
                        for (k, v) in entries {
                            let o = compare_sortable_values(&k, to);
                            if o == std::cmp::Ordering::Less || (inc && o == std::cmp::Ordering::Equal) {
                                m.put_with(k, v, |a, b| vm.values_equal(a, b));
                            }
                        }
                    }
                    "Map::tailMap" => {
                        let from = args.get(1).unwrap_or(&Value::Null);
                        let inc = args.get(2).and_then(|v| v.as_bool()).unwrap_or(true);
                        for (k, v) in entries {
                            let o = compare_sortable_values(&k, from);
                            if o == std::cmp::Ordering::Greater || (inc && o == std::cmp::Ordering::Equal) {
                                m.put_with(k, v, |a, b| vm.values_equal(a, b));
                            }
                        }
                    }
                    _ => {
                        let from = args.get(1).unwrap_or(&Value::Null);
                        let to = args.get(2).unwrap_or(&Value::Null);
                        for (k, v) in entries {
                            if compare_sortable_values(&k, from) != std::cmp::Ordering::Less
                                && compare_sortable_values(&k, to) == std::cmp::Ordering::Less
                            {
                                m.put_with(k, v, |a, b| vm.values_equal(a, b));
                            }
                        }
                    }
                }
                return Some(Ok(Value::Map(Rc::new(RefCell::new(m)))));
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
                        items.extend(rc.borrow().items.iter().cloned());
                    }
                    _ => {}
                }
            }
            if let Some(ref c) = comparator {
                let comp_val = Value::Closure(c.clone());
                if let Err(e) = vm.sort_values_with_comparator_value(&mut items, &comp_val, line) {
                    return Some(Err(e));
                }
            } else {
                items.sort_by(compare_sortable_values);
            }
            Some(Ok(Value::Native(NativeValue::PriorityQueue(Rc::new(RefCell::new(
                crate::value::PriorityQueueState { items, comparator },
            ))))))
        }
        "PriorityQueue::add" | "PriorityQueue::offer" => {
            if let Some(Value::Native(NativeValue::PriorityQueue(rc))) = args.first() {
                let val = args.get(1).cloned().unwrap_or(Value::Null);
                let comp = rc.borrow().comparator.clone();
                let mut items = rc.borrow().items.clone();
                items.push(val);
                if let Some(c) = comp {
                    let comp_val = Value::Closure(c);
                    if let Err(e) = vm.sort_values_with_comparator_value(&mut items, &comp_val, line) {
                        return Some(Err(e));
                    }
                } else if let Err(e) = vm.sort_values_natural(&mut items, line) {
                    return Some(Err(e));
                }
                rc.borrow_mut().items = items;
                return Some(Ok(Value::Bool(true)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "PriorityQueue::addAll" => {
            if let Some(Value::Native(NativeValue::PriorityQueue(rc))) = args.first() {
                let added = extract_collection(args.get(1));
                let changed = !added.is_empty();
                let comp = rc.borrow().comparator.clone();
                let mut items = rc.borrow().items.clone();
                items.extend(added);
                if let Some(c) = comp {
                    let comp_val = Value::Closure(c);
                    if let Err(e) = vm.sort_values_with_comparator_value(&mut items, &comp_val, line) {
                        return Some(Err(e));
                    }
                } else if let Err(e) = vm.sort_values_natural(&mut items, line) {
                    return Some(Err(e));
                }
                rc.borrow_mut().items = items;
                return Some(Ok(Value::Bool(changed)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "PriorityQueue::poll" => {
            if let Some(Value::Native(NativeValue::PriorityQueue(rc))) = args.first() {
                let mut st = rc.borrow_mut();
                if st.items.is_empty() {
                    return Some(Ok(Value::Null));
                }
                return Some(Ok(st.items.remove(0)));
            }
            Some(Ok(Value::Null))
        }
        "PriorityQueue::peek" => {
            if let Some(Value::Native(NativeValue::PriorityQueue(rc))) = args.first() {
                return Some(Ok(rc.borrow().items.first().cloned().unwrap_or(Value::Null)));
            }
            Some(Ok(Value::Null))
        }
        "PriorityQueue::remove" => {
            if let Some(Value::Native(NativeValue::PriorityQueue(rc))) = args.first() {
                if args.len() == 1 {
                    let mut st = rc.borrow_mut();
                    if st.items.is_empty() {
                        drop(st);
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
                    return Some(Ok(st.items.remove(0)));
                } else {
                    let target = args.get(1).unwrap_or(&Value::Null);
                    let mut st = rc.borrow_mut();
                    if let Some(pos) = st.items.iter().position(|x| vm.values_equal(x, target)) {
                        st.items.remove(pos);
                        return Some(Ok(Value::Bool(true)));
                    }
                    return Some(Ok(Value::Bool(false)));
                }
            }
            Some(Ok(Value::Bool(false)))
        }
        "PriorityQueue::size" => {
            let len = match args.first() {
                Some(Value::Native(NativeValue::PriorityQueue(rc))) => rc.borrow().items.len() as i32,
                _ => 0,
            };
            Some(Ok(Value::Int(len)))
        }
        "PriorityQueue::isEmpty" => {
            let empty = match args.first() {
                Some(Value::Native(NativeValue::PriorityQueue(rc))) => rc.borrow().items.is_empty(),
                _ => true,
            };
            Some(Ok(Value::Bool(empty)))
        }
        "PriorityQueue::clear" => {
            if let Some(Value::Native(NativeValue::PriorityQueue(rc))) = args.first() {
                rc.borrow_mut().items.clear();
            }
            Some(Ok(Value::Null))
        }
        "PriorityQueue::contains" => {
            let target = args.get(1).unwrap_or(&Value::Null);
            let found = match args.first() {
                Some(Value::Native(NativeValue::PriorityQueue(rc))) => {
                    rc.borrow().items.iter().any(|x| vm.values_equal(x, target))
                }
                _ => false,
            };
            Some(Ok(Value::Bool(found)))
        }
        "Map::copyOf" => {
            if let Some(Value::Map(rc)) = args.first() {
                let mut cloned = rc.borrow().clone();
                cloned.immutable = true;
                Some(Ok(Value::Map(Rc::new(RefCell::new(cloned)))))
            } else {
                let mut m = crate::hash_table::JavaHashMap::new();
                m.immutable = true;
                Some(Ok(Value::Map(Rc::new(RefCell::new(m)))))
            }
        }
        "Map::copy" => {
            if let Some(Value::Map(rc)) = args.first() {
                let mut cloned = rc.borrow().clone();
                cloned.immutable = false;
                Some(Ok(Value::Map(Rc::new(RefCell::new(cloned)))))
            } else {
                Some(Ok(Value::new_map(Vec::new())))
            }
        }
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
                let mut d = dest.borrow_mut();
                for (k, v) in entries {
                    d.put_with(k, v, |a, b| vm.values_equal(a, b));
                }
            }
            Some(Ok(Value::Null))
        }
        "Map::putIfAbsent" => {
            if let Some(Value::Map(rc)) = args.first() {
                let key = args.get(1).cloned().unwrap_or(Value::Null);
                let val = args.get(2).cloned().unwrap_or(Value::Null);
                let mut m = rc.borrow_mut();
                if let Some(existing) = m.get_with(&key, |a, b| vm.values_equal(a, b)) {
                    return Some(Ok(existing.clone()));
                }
                m.put_with(key, val, |a, b| vm.values_equal(a, b));
            }
            Some(Ok(Value::Null))
        }
        "Map::replace" => {
            if let Some(Value::Map(rc)) = args.first() {
                let key = args.get(1).cloned().unwrap_or(Value::Null);
                let val = args.get(2).cloned().unwrap_or(Value::Null);
                let mut m = rc.borrow_mut();
                if m.contains_key_with(&key, |a, b| vm.values_equal(a, b)) {
                    let old = m.put_with(key, val, |a, b| vm.values_equal(a, b)).unwrap_or(Value::Null);
                    return Some(Ok(old));
                }
            }
            Some(Ok(Value::Null))
        }
        "Map::compute" => {
            if let (Some(Value::Map(rc)), Some(key), Some(Value::Closure(func))) =
                (args.first().cloned(), args.get(1).cloned(), args.get(2).cloned())
            {
                let old_val = rc
                    .borrow()
                    .get_with(&key, |a, b| vm.values_equal(a, b))
                    .cloned()
                    .unwrap_or(Value::Null);
                match vm.call_closure_sync(&func, vec![key.clone(), old_val], line) {
                    Ok(Value::Null) => {
                        rc.borrow_mut().remove_with(&key, |a, b| vm.values_equal(a, b));
                        return Some(Ok(Value::Null));
                    }
                    Ok(computed) => {
                        rc.borrow_mut().put_with(key, computed.clone(), |a, b| vm.values_equal(a, b));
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
                let existing = rc
                    .borrow()
                    .get_with(&key, |a, b| vm.values_equal(a, b))
                    .cloned();
                if let Some(old_val) = existing {
                    if !matches!(old_val, Value::Null) {
                        match vm.call_closure_sync(&func, vec![key.clone(), old_val], line) {
                            Ok(Value::Null) => {
                                rc.borrow_mut().remove_with(&key, |a, b| vm.values_equal(a, b));
                                return Some(Ok(Value::Null));
                            }
                            Ok(computed) => {
                                rc.borrow_mut().put_with(key, computed.clone(), |a, b| vm.values_equal(a, b));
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
                if let Some(existing) = rc.borrow().get_with(&key, |a, b| vm.values_equal(a, b)) {
                    return Some(Ok(existing.clone()));
                }
                match vm.call_closure_sync(&func, vec![key.clone()], line) {
                    Ok(computed) => {
                        if !matches!(computed, Value::Null) {
                            rc.borrow_mut().put_with(key, computed.clone(), |a, b| vm.values_equal(a, b));
                        }
                        return Some(Ok(computed));
                    }
                    Err(outcome) => return Some(Err(outcome)),
                }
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
                let existing = rc
                    .borrow()
                    .get_with(&key, |a, b| vm.values_equal(a, b))
                    .cloned();
                let new_val = if let Some(old_v) = existing {
                    match vm.call_closure_sync(&func, vec![old_v, val], line) {
                        Ok(res) => res,
                        Err(outcome) => return Some(Err(outcome)),
                    }
                } else {
                    val
                };
                rc.borrow_mut().put_with(key, new_val.clone(), |a, b| vm.values_equal(a, b));
                return Some(Ok(new_val));
            }
            Some(Ok(Value::Null))
        }
        "Map::forEach" => {
            if let (Some(Value::Map(rc)), Some(Value::Closure(func))) = (args.first(), args.get(1).cloned()) {
                let entries = rc.borrow().entries();
                for (k, v) in entries {
                    if let Err(outcome) = vm.call_closure_sync(&func, vec![k, v], line) {
                        return Some(Err(outcome));
                    }
                }
            }
            Some(Ok(Value::Null))
        }
        "TreeMap::new" => {
            let mut m = crate::hash_table::JavaHashMap::new_sorted();
            if let Some(Value::Map(src)) = args.first() {
                for (k, v) in src.borrow().entries() {
                    m.put_with(k, v, |a, b| vm.values_equal(a, b));
                }
            }
            Some(Ok(Value::Map(Rc::new(RefCell::new(m)))))
        }
        "TreeSet::new" => {
            let mut s = crate::hash_table::JavaHashSet::new_sorted();
            match args.first() {
                Some(Value::List(src)) => {
                    for e in src.borrow().iter().cloned() {
                        s.add_with(e, |a, b| vm.values_equal(a, b));
                    }
                }
                Some(Value::Set(src)) => {
                    for e in src.borrow().to_vec() {
                        s.add_with(e, |a, b| vm.values_equal(a, b));
                    }
                }
                _ => {}
            }
            Some(Ok(Value::Set(Rc::new(RefCell::new(s)))))
        }
        "LinkedHashMap::new" => {
            let mut m = crate::hash_table::JavaHashMap::new_linked();
            if let Some(Value::Map(src)) = args.first() {
                for (k, v) in src.borrow().entries() {
                    m.put_with(k, v, |a, b| vm.values_equal(a, b));
                }
            }
            Some(Ok(Value::Map(Rc::new(RefCell::new(m)))))
        }
        "LinkedHashSet::new" => {
            let mut s = crate::hash_table::JavaHashSet::new_linked();
            match args.first() {
                Some(Value::List(src)) => {
                    for e in src.borrow().iter().cloned() {
                        s.add_with(e, |a, b| vm.values_equal(a, b));
                    }
                }
                Some(Value::Set(src)) => {
                    for e in src.borrow().to_vec() {
                        s.add_with(e, |a, b| vm.values_equal(a, b));
                    }
                }
                _ => {}
            }
            Some(Ok(Value::Set(Rc::new(RefCell::new(s)))))
        }
        "Set::removeIf" => {
            if let (Some(Value::Set(rc)), Some(Value::Closure(pred))) = (args.first(), args.get(1).cloned()) {
                let items = rc.borrow().to_vec();
                let mut to_remove = Vec::new();
                for item in items {
                    match vm.call_closure_sync(&pred, vec![item.clone()], line) {
                        Ok(Value::Bool(true)) => to_remove.push(item),
                        Ok(_) => {}
                        Err(outcome) => return Some(Err(outcome)),
                    }
                }
                let removed_any = !to_remove.is_empty();
                let backing_map = rc.borrow().backing_map.clone();
                for item in to_remove {
                    rc.borrow_mut().remove_with(&item, |a, b| vm.values_equal(a, b));
                    if let Some(ref map) = backing_map {
                        let key_to_remove = match &item {
                            Value::Native(NativeValue::MapEntry(pair)) => &pair.0,
                            other => other,
                        };
                        map.borrow_mut().remove_with(key_to_remove, |a, b| vm.values_equal(a, b));
                    }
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
        "Map.Entry::getKey" => {
            if let Some(Value::Native(NativeValue::MapEntry(pair))) = args.first() {
                return Some(Ok(pair.0.clone()));
            }
            Some(Ok(Value::Null))
        }
        "Map.Entry::getValue" => {
            if let Some(Value::Native(NativeValue::MapEntry(pair))) = args.first() {
                return Some(Ok(pair.1.clone()));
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
                    }),
                )))));
            }
            Some(Ok(Value::Null))
        }
        "Set::iterator" => {
            if let Some(Value::Set(rc)) = args.first() {
                let snap = Rc::new(RefCell::new(rc.borrow().to_vec()));
                return Some(Ok(Value::Native(NativeValue::Iterator(Rc::new(
                    RefCell::new(crate::value::IteratorState {
                        backing: snap,
                        index: 0,
                        can_remove: false,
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
                    }),
                )))));
            }
            Some(Ok(Value::Null))
        }
        "Iterator::hasNext" => {
            if let Some(Value::Native(NativeValue::Iterator(it))) = args.first() {
                let st = it.borrow();
                let len = st.backing.borrow().len();
                return Some(Ok(Value::Bool(st.index < len)));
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
                return Some(match vm.raise_exception(
                    "NoSuchElementException",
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
                if st.can_remove && st.index > 0 {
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
                let mut st = it.borrow_mut();
                let item = st.backing.borrow().get(st.index).cloned();
                if let Some(v) = item {
                    st.index += 1;
                    st.can_remove = true;
                    return Some(Ok(v));
                }
                return Some(match vm.raise_exception(
                    "NoSuchElementException",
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
                let mut st = it.borrow_mut();
                if st.can_remove && st.index > 0 {
                    st.index -= 1;
                    let idx = st.index;
                    {
                        let mut b = st.backing.borrow_mut();
                        if idx < b.len() {
                            b.remove(idx);
                        }
                    }
                    st.can_remove = false;
                }
            }
            Some(Ok(Value::Null))
        }
        "List::removeAll" => {
            let mut changed = false;
            if let (Some(Value::List(rc)), Some(other)) = (args.first(), args.get(1)) {
                let to_remove = extract_collection(Some(other));
                let mut list = rc.borrow_mut();
                let before = list.len();
                list.retain(|x| !to_remove.iter().any(|y| vm.values_equal(x, y)));
                changed = list.len() != before;
            }
            Some(Ok(Value::Bool(changed)))
        }
        "List::retainAll" => {
            let mut changed = false;
            if let (Some(Value::List(rc)), Some(other)) = (args.first(), args.get(1)) {
                let to_keep = extract_collection(Some(other));
                let mut list = rc.borrow_mut();
                let before = list.len();
                list.retain(|x| to_keep.iter().any(|y| vm.values_equal(x, y)));
                changed = list.len() != before;
            }
            Some(Ok(Value::Bool(changed)))
        }
        "List::containsAll" | "Set::containsAll" => {
            if let (Some(coll), Some(other)) = (args.first(), args.get(1)) {
                let items = extract_collection(Some(coll));
                let req = extract_collection(Some(other));
                let ok = req.iter().all(|r| items.iter().any(|x| vm.values_equal(x, r)));
                return Some(Ok(Value::Bool(ok)));
            }
            Some(Ok(Value::Bool(false)))
        }
        "Map::firstKey" => {
            if let Some(Value::Map(rc)) = args.first() {
                let entries = rc.borrow();
                if let Some((k, _)) = entries.iter().min_by(|(k1, _), (k2, _)| compare_sortable_values(k1, k2)) {
                    return Some(Ok(k.clone()));
                }
                return Some(match vm.raise_exception(
                    "NoSuchElementException",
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
                if let Some((k, _)) = entries.iter().max_by(|(k1, _), (k2, _)| compare_sortable_values(k1, k2)) {
                    return Some(Ok(k.clone()));
                }
                return Some(match vm.raise_exception(
                    "NoSuchElementException",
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
                let start = vals.iter().position(|v| vm.values_equal(v, from));
                let end = vals.iter().position(|v| vm.values_equal(v, to));
                if let (Some(s), Some(e)) = (start, end) {
                    if s <= e {
                        return Some(Ok(Value::new_set(vals[s..=e].to_vec())));
                    }
                }
            }
            Some(Ok(Value::new_set(Vec::new())))
        }
        "EnumSet::complementOf" => {
            if let (Some(Value::Array(all)), Some(existing)) = (args.first(), args.get(1)) {
                let ex = extract_collection(Some(existing));
                let comp: Vec<Value> = all
                    .borrow()
                    .iter()
                    .filter(|v| !ex.iter().any(|x| vm.values_equal(v, x)))
                    .cloned()
                    .collect();
                return Some(Ok(Value::new_set(comp)));
            }
            Some(Ok(Value::new_set(Vec::new())))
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
            Some(Value::Str(s)) => Some(Ok(Value::Int(s.chars().count() as i32))),
            Some(Value::Array(rc)) => Some(Ok(Value::Int(rc.borrow().len() as i32))),
            _ => Some(Ok(Value::Int(0))),
        },
        "Dynamic::compareTo" => {
            let a = args.first().unwrap_or(&Value::Null);
            let b = args.get(1).unwrap_or(&Value::Null);
            let n = match compare_sortable_values(a, b) {
                Ordering::Less => -1,
                Ordering::Equal => 0,
                Ordering::Greater => 1,
            };
            Some(Ok(Value::Int(n)))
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
            let seed = if let Some(v) = args.first() {
                let s = v.as_int().unwrap_or(0) as u64;
                if s == 0 { 0x9E37_79B9_7F4A_7C15 } else { s ^ 0x5DEECE66D }
            } else {
                vm.next_random_u64()
            };
            Some(Ok(Value::Native(NativeValue::Random(Rc::new(RefCell::new(seed))))))
        }
        "Random::nextInt" => {
            if let Some(Value::Native(NativeValue::Random(rc))) = args.first() {
                let raw = xorshift_next(&mut rc.borrow_mut());
                let res = if args.len() == 1 {
                    raw as i32
                } else if args.len() == 2 {
                    let bound = args[1].as_int().unwrap_or(1);
                    if bound <= 0 {
                        if let Some(o) = vm.raise_exception(
                            "IllegalArgumentException",
                            "Random.nextInt(bound) の bound は正の整数である必要があります".to_string(),
                            line,
                        ) {
                            return Some(Err(o));
                        }
                        return Some(Ok(Value::Int(0)));
                    }
                    (raw % (bound as u64)) as i32
                } else {
                    let origin = args[1].as_int().unwrap_or(0);
                    let bound = args[2].as_int().unwrap_or(1);
                    if bound <= origin {
                        if let Some(o) = vm.raise_exception(
                            "IllegalArgumentException",
                            "Random.nextInt(origin, bound) は origin < bound である必要があります".to_string(),
                            line,
                        ) {
                            return Some(Err(o));
                        }
                        return Some(Ok(Value::Int(origin)));
                    }
                    origin + ((raw % ((bound - origin) as u64)) as i32)
                };
                return Some(Ok(Value::Int(res)));
            }
            Some(Ok(Value::Int(0)))
        }
        "Random::nextDouble" => {
            if let Some(Value::Native(NativeValue::Random(rc))) = args.first() {
                let raw = xorshift_next(&mut rc.borrow_mut());
                let d = ((raw >> 11) as f64) * (1.0 / ((1u64 << 53) as f64));
                let res = if args.len() >= 2 {
                    d * args[1].as_double().unwrap_or(1.0)
                } else {
                    d
                };
                return Some(Ok(Value::Double(res)));
            }
            Some(Ok(Value::Double(0.0)))
        }
        "Random::nextBoolean" => {
            if let Some(Value::Native(NativeValue::Random(rc))) = args.first() {
                let raw = xorshift_next(&mut rc.borrow_mut());
                return Some(Ok(Value::Bool((raw & 1) != 0)));
            }
            Some(Ok(Value::Bool(false)))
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

fn xorshift_next(state: &mut u64) -> u64 {
    let mut x = *state;
    if x == 0 {
        x = 0x9E37_79B9_7F4A_7C15;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

fn extract_collection(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::List(rc)) | Some(Value::Array(rc)) => rc.borrow().clone(),
        Some(Value::Set(rc)) => rc.borrow().to_vec(),
        _ => Vec::new(),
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

fn deep_equals(vm: &Vm, a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => {
            let xv = x.borrow();
            let yv = y.borrow();
            xv.len() == yv.len() && xv.iter().zip(yv.iter()).all(|(e1, e2)| deep_equals(vm, e1, e2))
        }
        _ => vm.values_equal(a, b),
    }
}

fn hash_value(vm: &Vm, v: &Value) -> i32 {
    match v {
        Value::Null => 0,
        Value::Int(n) => *n,
        Value::Bool(b) => if *b { 1231 } else { 1237 },
        Value::Char(c) => *c as i32,
        Value::Double(d) => {
            let bits = d.to_bits();
            (bits ^ (bits >> 32)) as i32
        }
        Value::Str(s) => {
            let mut h: i32 = 0;
            for ch in s.encode_utf16() {
                h = h.wrapping_mul(31).wrapping_add(ch as i32);
            }
            h
        }
        other => {
            let s = vm.format_value(other);
            let mut h: i32 = 0;
            for ch in s.encode_utf16() {
                h = h.wrapping_mul(31).wrapping_add(ch as i32);
            }
            h
        }
    }
}
