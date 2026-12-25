//! null を渡すと `NullPointerException` になる、標準ライブラリの引数の検査

use crate::hash_table::JavaHashMap;
use crate::value::{Fields, Value};
use crate::vm::{ListMutability, Vm, VmOutcome};
use std::cell::RefCell;
use std::rc::Rc;

/// null を受け付けない引数か（`index` は、インスタンスメソッドなら 0 が呼び出す対象）
fn rejects_null(owner: &str, method: &str, index: usize, count: usize) -> bool {
    match (owner, method) {
        ("String", "formatArray" | "join") => index == 0,
        ("String", _) => true,
        // 数値の `toString` などは、`null` の表示にも使う
        (
            "LocalDate" | "LocalTime" | "LocalDateTime" | "ZonedDateTime" | "Instant" | "Duration" | "Period" | "YearMonth"
            | "BigDecimal" | "BigInteger" | "Pattern",
            _,
        ) => method != "toString" && (method != "equals" || index == 0),
        ("StringJoiner", "add") => index == 0,
        ("StringJoiner", _) => true,
        ("StringBuilder", "indexOf" | "lastIndexOf") => true,
        ("List" | "Set" | "PriorityQueue", "addAll" | "containsAll" | "removeAll" | "retainAll") | ("Map", "putAll") => {
            index + 1 == count
        }
        ("List" | "Set" | "Map", "copyOf") => true,
        ("PriorityQueue", "add" | "offer") => index == 1,
        ("Map", "merge") => index == 2,
        _ => false,
    }
}

impl Vm {
    /// `args` の中の null が、`name` のメソッドで使えないものなら例外にする
    pub(crate) fn check_null_args(&mut self, name: &str, args: &[Value], line: u32) -> Result<(), VmOutcome> {
        let Some((owner, method)) = name.split_once("::") else { return Ok(()) };
        if let Some(Value::List(list)) = args.first() {
            let adds = matches!(method, "offer" | "addLast" | "addFirst" | "push" | "offerFirst" | "offerLast");
            if owner == "List" && (adds || matches!(method, "indexOf" | "lastIndexOf")) {
                self.reject_list_null(list, args.get(1).unwrap_or(&Value::Null), adds, line)?;
            }
        }
        let is_null = |i: usize| matches!(args[i], Value::Null) && rejects_null(owner, method, i, args.len());
        match (0..args.len()).find(|&i| is_null(i)) {
            Some(_) => self.reject_null(&Value::Null, &format!("{owner}.{method}"), line),
            None => Ok(()),
        }
    }

    /// `List.of` のリストの `contains(null)` と、`ArrayDeque` に null を追加することは、例外になる
    pub(crate) fn reject_list_null(&mut self, list: &Rc<Fields>, value: &Value, adds: bool, line: u32) -> Result<(), VmOutcome> {
        if !matches!(value, Value::Null) {
            return Ok(());
        }
        match self.list_kind(list) {
            Some(ListMutability::ListOf) if !adds => self.reject_null(value, "List.of で作ったリストの contains や indexOf", line),
            Some(ListMutability::Deque) if adds => self.reject_null(value, "ArrayDeque", line),
            _ => Ok(()),
        }
    }

    /// `Map.of` と `ConcurrentHashMap` では、null を調べることもできない
    pub(crate) fn reject_map_null(&mut self, map: &Rc<RefCell<JavaHashMap>>, values: &[&Value], line: u32) -> Result<(), VmOutcome> {
        if values.iter().any(|v| matches!(v, Value::Null)) && map.borrow().rejects_null {
            return self.reject_null(&Value::Null, "Map.of で作った Map や ConcurrentHashMap", line);
        }
        Ok(())
    }
}
