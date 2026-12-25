//! `NullPointerException` の `getMessage()` のために、`null` になりうる式の書き方を覚えておく。
//!
//! JDK は、`Cannot invoke "String.length()" because "<local1>" is null` のように、クラスファイルの変数の番号で
//! 説明する。ここでは同じ番号になるように、`javac` と同じ順でローカル変数に番号を付ける。

use super::Compiler;
use crate::bytecode::{BuiltinId, ClassMeta, NullNote, LIBRARY_CALL, LIBRARY_CALL_END};
use crate::sema::{TypedExpr, TypedExprKind, TypedFunction, TypedProgram, TypedStmt, TypedStmtKind};
use crate::types::{qualified_name, BuiltinClass, ElemType, Type};
use std::collections::HashMap;

/// 説明の中の式を、いくつまでたどるか（JDK と同じ）
const MAX_DETAIL: u8 = 5;

/// スロットに入っている変数の、クラスファイルでの呼び名
#[derive(Clone, Copy)]
enum SlotName {
    This,
    Parameter(u16),
    Local(u16),
}

#[derive(Default)]
pub(super) struct NullNotes {
    pub(super) notes: Vec<NullNote>,
    names: HashMap<u16, SlotName>,
    /// 書かれているとおりの型の名前（`Deque` など）
    declared: HashMap<u16, String>,
    next_local: u16,
    /// これまでに使った番号の、次の番号
    max_local: u16,
    /// 関数ごとの `Main$P.getName(int)` の形の説明
    methods: Vec<String>,
    is_method_ref: bool,
    /// トップレベルのインスタンスメソッドやフィールドを使った（ラムダ式は `this` を受け取る）
    pub(super) uses_this: bool,
}

/// 標準ライブラリのメソッドの説明。引数の型は、例外が起きたときに VM が補う
fn library_call(class: &str, method: &str, args: &[String]) -> String {
    format!("{LIBRARY_CALL}{class}.{method}({}){LIBRARY_CALL_END}", args.join(","))
}

/// `ListAdd` などの、クラスのメソッド名
fn builtin_method(builtin: BuiltinId) -> Option<(&'static str, String)> {
    let (class, method) = match builtin {
        BuiltinId::StrSubstring1 | BuiltinId::StrSubstring2 => ("String", "substring"),
        BuiltinId::StrFormat => return None,
        BuiltinId::ListModCount => ("List", "iterator"),
        BuiltinId::ListAddAt => ("List", "add"),
        BuiltinId::ListRemoveValue => ("List", "remove"),
        BuiltinId::ListSortBy => ("List", "sort"),
        BuiltinId::StreamFromCollection => ("List", "stream"),
        BuiltinId::ListNew | BuiltinId::ListCopy | BuiltinId::ListCheckModCount | BuiltinId::SetNew | BuiltinId::SetCopy
        | BuiltinId::SetToList | BuiltinId::MapNew | BuiltinId::SbNew | BuiltinId::SbNewFromStr | BuiltinId::OptOf
        | BuiltinId::OptEmpty | BuiltinId::OptOfNullable => return None,
        _ => {
            let shown = format!("{builtin:?}");
            let families = [("Str", "String"), ("List", "List"), ("Set", "Set"), ("Map", "Map"), ("Sb", "StringBuilder"), ("Opt", "Optional")];
            let (class, method) = families.iter().find_map(|(prefix, class)| {
                let method = shown.strip_prefix(prefix).filter(|m| m.starts_with(|c: char| c.is_ascii_uppercase()))?;
                Some((*class, method))
            })?;
            return Some((class, method[..1].to_lowercase() + &method[1..]));
        }
    };
    Some((class, method.to_string()))
}

/// 標準ライブラリの型の、パッケージ名のない名前
fn library_class(ty: Type) -> Option<String> {
    Some(match ty {
        Type::String => "String".to_string(),
        Type::Object | Type::Any => "Object".to_string(),
        Type::List(_) => "List".to_string(),
        Type::Collection(_) => "Collection".to_string(),
        Type::Set(_) => "Set".to_string(),
        Type::Map(..) => "Map".to_string(),
        Type::MapEntry(..) => "Map$Entry".to_string(),
        Type::Optional(_) => "Optional".to_string(),
        Type::StringBuilder => "StringBuilder".to_string(),
        Type::Predicate(_) => "Predicate".to_string(),
        Type::Function(..) => "Function".to_string(),
        Type::BiFunction(..) => "BiFunction".to_string(),
        Type::Consumer(_) => "Consumer".to_string(),
        Type::BiConsumer(..) => "BiConsumer".to_string(),
        Type::Supplier(_) => "Supplier".to_string(),
        Type::Comparator(_) => "Comparator".to_string(),
        Type::Runnable => "Runnable".to_string(),
        Type::Builtin(class) => class.display_name().to_string(),
        _ => boxed_class(ty)?.0.to_string(),
    })
}

/// ラッパークラスと、値を取り出すメソッドの名前
fn boxed_class(ty: Type) -> Option<(&'static str, &'static str)> {
    Some(match ty {
        Type::Int => ("Integer", "intValue"),
        Type::Long => ("Long", "longValue"),
        Type::Float => ("Float", "floatValue"),
        Type::Double => ("Double", "doubleValue"),
        Type::Char => ("Character", "charValue"),
        Type::Boolean => ("Boolean", "booleanValue"),
        _ => return None,
    })
}

fn invoke(method: &str) -> String {
    format!("Cannot invoke \"{method}\"")
}

/// `(配列を読む命令の説明, 書く命令の説明)` に使う、要素の型
fn array_kind(array: Type) -> &'static str {
    match array {
        Type::Array(ElemType::Int, 1) => "int",
        Type::Array(ElemType::Long, 1) => "long",
        Type::Array(ElemType::Float, 1) => "float",
        Type::Array(ElemType::Double, 1) => "double",
        Type::Array(ElemType::Char, 1) => "char",
        Type::Array(ElemType::Boolean, 1) => "byte/boolean",
        _ => "object",
    }
}

impl Compiler {
    pub(super) fn note_methods(&mut self, program: &TypedProgram) {
        let describe = |(f, owner): (&TypedFunction, &Option<(u16, bool)>)| {
            let class = owner.map_or("Main", |(cid, _)| program.classes[cid as usize].jvm_name.as_str());
            let name = f.name.rsplit("::").next().unwrap_or_default();
            let params: Vec<&str> = f.frame.params.iter().map(|p| p.class_name.as_str()).collect();
            format!("{class}.{name}({})", params.join(", "))
        };
        let owners = program.function_owners.iter().chain(std::iter::repeat(&None));
        self.nulls.methods = program.functions.iter().zip(owners).map(describe).collect();
    }

    /// 引数と `this` に、クラスファイルと同じ番号を付ける
    pub(super) fn start_frame(&mut self, func: &TypedFunction, uses_this: bool) {
        let frame = &func.frame;
        let nulls = &mut self.nulls;
        nulls.names.clear();
        nulls.declared.clear();
        nulls.uses_this = false;
        nulls.max_local = 0;
        nulls.is_method_ref = frame.is_method_ref;
        let has_this = frame.has_this || uses_this;
        nulls.next_local = u16::from(has_this) + frame.hidden_params;
        let mut number = frame.hidden_params;
        for (i, capture) in frame.captures.iter().enumerate() {
            let slot = crate::sema::CAPTURE_SLOT_BASE + i as u16;
            if capture.is_this {
                nulls.names.insert(slot, SlotName::This);
                nulls.next_local += u16::from(!has_this);
                continue;
            }
            number += 1;
            nulls.names.insert(slot, SlotName::Parameter(number));
            nulls.next_local += capture.width;
        }
        let first = usize::from(func.param_count).saturating_sub(frame.captures.len() + frame.params.len()) as u16;
        if first > 0 {
            nulls.names.insert(0, SlotName::This);
        }
        for (slot, param) in (first..).zip(&frame.params) {
            number += 1;
            nulls.names.insert(slot, SlotName::Parameter(number));
            nulls.next_local += param.width;
            if let Some(name) = &param.declared {
                nulls.declared.insert(slot, name.clone());
            }
        }
        nulls.max_local = nulls.next_local;
    }

    pub(super) fn declare_local(&mut self, slot: u16, width: u16, declared: Option<&String>) {
        let name = SlotName::Local(self.nulls.next_local);
        self.nulls.names.insert(slot, name);
        self.nulls.next_local += width;
        self.nulls.max_local = self.nulls.max_local.max(self.nulls.next_local);
        match declared {
            Some(name) => self.nulls.declared.insert(slot, name.clone()),
            None => self.nulls.declared.remove(&slot),
        };
    }

    /// `javac` が作る、名前のない変数の分を空ける。先頭の番号を返す
    pub(super) fn skip_locals(&mut self, count: u16) -> u16 {
        let first = self.nulls.next_local;
        self.nulls.next_local += count;
        self.nulls.max_local = self.nulls.max_local.max(self.nulls.next_local);
        first
    }

    /// 例外が起きたときの `finally` では、まだ使っていない番号を使う
    pub(super) fn skip_used_locals(&mut self) {
        self.nulls.next_local = self.nulls.max_local;
    }

    pub(super) fn release_locals(&mut self, first: u16) {
        self.nulls.next_local = first;
    }

    /// `body` の中で宣言した変数の番号を、終わったら使い直す
    pub(super) fn in_scope(&mut self, body: impl FnOnce(&mut Self)) {
        let saved = self.nulls.next_local;
        body(self);
        self.nulls.next_local = saved;
    }

    /// 最後に出した命令で `null` だったときの説明を覚える
    fn note(&mut self, action: String, reason: Option<String>) {
        let pc = self.code.len() as u32 - 1;
        let (action, reason) = if self.nulls.is_method_ref { Default::default() } else { (action, reason) };
        self.nulls.notes.push(NullNote { pc, action, reason: reason.unwrap_or_default() });
    }

    fn call_text(&self, expr: &TypedExpr) -> Option<String> {
        match &expr.kind {
            TypedExprKind::CallUser { func_id, .. } => self.nulls.methods.get(*func_id as usize).cloned(),
            TypedExprKind::CallVirtual { receiver, method_name, args, .. } => {
                let Type::Class(cid) = receiver.ty else {
                    let method = method_name.split('(').next()?;
                    return self.library_text(receiver, None, method, args);
                };
                let class = self.class_of(cid);
                let func = class.vtable.iter().find(|(key, _)| key == method_name).map(|&(_, id)| id);
                let shown = func.or_else(|| self.abstract_methods.get(&(self.origin_of(cid), method_name.clone())).copied());
                // 親クラスのメソッドでも、呼び出しに書いた型のクラスの名前になる
                let shown = shown.and_then(|id| self.nulls.methods.get(id as usize)).and_then(|m| m.split_once('('));
                Some(match shown {
                    Some((_, params)) => format!("{}.{}({params}", class.jvm_name, method_name.split('(').next()?),
                    None => format!("{}.{method_name}", class.jvm_name),
                })
            }
            TypedExprKind::CallBuiltin { builtin, args } => {
                let (class, method) = builtin_method(*builtin)?;
                let (receiver, rest) = args.split_first()?;
                let is_value = matches!(builtin, BuiltinId::ListRemoveValue);
                if is_value {
                    let class = self.receiver_class(receiver).unwrap_or(class.to_string());
                    return Some(library_call(&class, &method, &["Object".to_string()]));
                }
                self.library_text(receiver, Some(class), &method, rest)
            }
            TypedExprKind::CallNative { name, args } => {
                let (class, method) = name.split_once("::")?;
                // `Objects.requireNonNull(s)` などの static メソッドは、最初の引数の型とは関係がない
                let is_instance = matches!(
                    class,
                    "String" | "StringBuilder" | "StringBuffer" | "List" | "Deque" | "Queue" | "Stack" | "ArrayDeque" | "LinkedList"
                        | "Set" | "Map" | "Map.Entry" | "Iterator" | "Optional" | "Scanner" | "Collection" | "PriorityQueue" | "Object"
                );
                let is_stream = BuiltinClass::from_name(class).is_some_and(|c| c.parent().or(Some(c)).is_some_and(|p| {
                    matches!(p, BuiltinClass::Reader | BuiltinClass::Writer | BuiltinClass::InputStream | BuiltinClass::OutputStream)
                }));
                if !is_instance && !(is_stream && method != "new") {
                    return None;
                }
                let (receiver, rest) = args.split_first()?;
                self.library_text(receiver, Some(class), method, rest)
            }
            TypedExprKind::CallClosure { callee, args } => {
                let class = self.receiver_class(callee)?;
                let method = match class.as_str() {
                    "Predicate" | "BiPredicate" => "test",
                    "Function" | "BiFunction" | "UnaryOperator" | "BinaryOperator" => "apply",
                    "Consumer" | "BiConsumer" => "accept",
                    "Supplier" => "get",
                    "Comparator" => "compare",
                    "Runnable" if args.is_empty() => "run",
                    _ => return None,
                };
                Some(format!("{}.{method}({})", qualified_name(&class), vec!["Object"; args.len()].join(", ")))
            }
            TypedExprKind::UnboxCheck(inner) => {
                let (class, method) = boxed_class(inner.ty)?;
                Some(format!("java.lang.{class}.{method}()"))
            }
            _ => None,
        }
    }

    /// `Box<String>` のように型引数を付けた型でも、元のクラスを返す
    fn class_of(&self, cid: u16) -> &ClassMeta {
        &self.classes[self.origin_of(cid) as usize]
    }

    fn origin_of(&self, cid: u16) -> u16 {
        self.class_origins.get(cid as usize).copied().unwrap_or(cid)
    }

    fn library_text(&self, receiver: &TypedExpr, class: Option<&str>, method: &str, args: &[TypedExpr]) -> Option<String> {
        let class = match (class, self.receiver_class(receiver)) {
            (Some("Object"), _) | (_, None) => class?.to_string(),
            (_, Some(class)) => class,
        };
        let args: Vec<String> = args.iter().map(|a| self.type_text(a)).collect();
        Some(library_call(&class, method, &args))
    }

    /// 呼び出す相手の型。`Deque` のように書いてあれば、その名前を使う
    fn receiver_class(&self, expr: &TypedExpr) -> Option<String> {
        self.declared_class(expr).cloned().or_else(|| library_class(expr.ty))
    }

    fn declared_class(&self, expr: &TypedExpr) -> Option<&String> {
        match &expr.kind {
            TypedExprKind::LocalGet(slot) => self.nulls.declared.get(slot),
            TypedExprKind::GlobalGet(slot) => self.global_labels.get(slot)?.declared.as_ref(),
            TypedExprKind::GetField { target, field_idx } => {
                let Type::Class(cid) = target.ty else { return None };
                let name = self.class_of(cid).field_names.get(*field_idx as usize)?;
                let mut class = Some(self.origin_of(cid));
                while let Some(id) = class {
                    if let Some(declared) = self.field_classes.get(&(id, name.clone())) {
                        return Some(declared);
                    }
                    class = self.classes[id as usize].parent;
                }
                None
            }
            _ => None,
        }
    }

    fn type_text(&self, expr: &TypedExpr) -> String {
        // `sb.append(1)` の引数は、先に文字列にしている
        if let TypedExprKind::ToString(inner) = &expr.kind {
            if boxed_class(inner.ty).is_some() {
                return self.type_text(inner);
            }
        }
        match expr.ty {
            Type::Int => "int".to_string(),
            Type::Long => "long".to_string(),
            Type::Float => "float".to_string(),
            Type::Double => "double".to_string(),
            Type::Char => "char".to_string(),
            Type::Boolean => "boolean".to_string(),
            _ => library_class(expr.ty).unwrap_or_else(|| "Object".to_string()),
        }
    }

    /// `null` だった値の説明（` because ` の後ろ）。書けなければ `None`
    fn why_null(&self, expr: &TypedExpr) -> Option<String> {
        let is_call = |e: &TypedExpr| match &e.kind {
            TypedExprKind::CallUser { .. }
            | TypedExprKind::CallVirtual { .. }
            | TypedExprKind::CallBuiltin { .. }
            | TypedExprKind::CallNative { .. }
            | TypedExprKind::CallClosure { .. } => true,
            _ => false,
        };
        let mut inner = expr;
        while let TypedExprKind::CheckCast { expr, .. } = &inner.kind {
            inner = expr;
        }
        let shown = self.source_text(inner, MAX_DETAIL)?;
        Some(if is_call(inner) { format!("the return value of \"{shown}\"") } else { format!("\"{shown}\"") })
    }

    fn source_text(&self, expr: &TypedExpr, detail: u8) -> Option<String> {
        if detail == 0 {
            return None;
        }
        match &expr.kind {
            TypedExprKind::NullLit => Some("null".to_string()),
            TypedExprKind::IntLit(v) if i16::try_from(*v).is_ok() => Some(v.to_string()),
            TypedExprKind::LocalGet(slot) | TypedExprKind::ShareStream(slot) => Some(match self.nulls.names.get(slot)? {
                SlotName::This => "this".to_string(),
                SlotName::Parameter(n) => format!("<parameter{n}>"),
                SlotName::Local(n) => format!("<local{n}>"),
            }),
            TypedExprKind::GlobalGet(slot) => self.global_labels.get(slot).map(|g| g.shown.clone()),
            TypedExprKind::GetField { target, field_idx } => {
                let Type::Class(cid) = target.ty else { return None };
                let class = self.class_of(cid);
                let outer;
                let field = match class.field_names.get(*field_idx as usize)? {
                    // 外側のインスタンス。`javac` は、入れ子の深さを番号にする
                    name if name == "__outer" => {
                        outer = format!("this${}", class.jvm_name.matches('$').count().saturating_sub(1));
                        &outer
                    }
                    name => name,
                };
                Some(match self.source_text(target, detail - 1) {
                    Some(target) => format!("{target}.{field}"),
                    None => field.clone(),
                })
            }
            TypedExprKind::ArrayGet { target, index } => {
                let target = self.source_text(target, detail - 1).unwrap_or_else(|| "<array>".to_string());
                let index = self.source_text(index, detail - 1).unwrap_or_else(|| "...".to_string());
                Some(format!("{target}[{index}]"))
            }
            TypedExprKind::CheckCast { expr, .. } => self.source_text(expr, detail),
            _ => self.call_text(expr),
        }
    }

    /// 呼び出しの命令を出したあとに呼ぶ
    pub(super) fn note_call(&mut self, expr: &TypedExpr) {
        let receiver = match &expr.kind {
            TypedExprKind::CallVirtual { receiver, .. } => receiver,
            TypedExprKind::CallClosure { callee, .. } => callee,
            TypedExprKind::CallBuiltin { args, .. } | TypedExprKind::CallNative { args, .. } => match args.first() {
                Some(receiver) => receiver,
                None => return,
            },
            _ => return,
        };
        // `null` にならないもの
        if matches!(receiver.kind, TypedExprKind::StringLit(_) | TypedExprKind::NewObject { .. }) {
            return;
        }
        if let TypedExprKind::CallNative { name, .. } = &expr.kind {
            if name == crate::parser::LOCK_CHECK {
                return self.note("Cannot enter synchronized block".to_string(), self.why_null(receiver));
            }
        }
        if let Some(method) = self.call_text(expr) {
            self.note(invoke(&method), self.why_null(receiver));
        }
    }

    /// 基本型として使った `value` が `null` だったとき
    pub(super) fn note_unbox(&mut self, value: &TypedExpr) {
        if let Some((class, method)) = boxed_class(value.ty) {
            self.note(invoke(&format!("java.lang.{class}.{method}()")), self.why_null(value));
        }
    }

    /// `n++` などで、変数 `slot` が `null` だったとき
    pub(super) fn note_unbox_local(&mut self, slot: u16, ty: Type, line: u32) {
        self.note_unbox(&TypedExpr { kind: TypedExprKind::LocalGet(slot), ty, line });
    }

    pub(super) fn note_field(&mut self, target: &TypedExpr, field_idx: u16, is_write: bool) {
        let Type::Class(cid) = target.ty else { return };
        if let Some(field) = self.class_of(cid).field_names.get(field_idx as usize) {
            let verb = if is_write { "assign" } else { "read" };
            self.note(format!("Cannot {verb} field \"{field}\""), self.why_null(target));
        }
    }

    pub(super) fn note_array(&mut self, target: &TypedExpr, is_write: bool) {
        let verb = if is_write { "store to" } else { "load from" };
        self.note(format!("Cannot {verb} {} array", array_kind(target.ty)), self.why_null(target));
    }

    pub(super) fn note_length(&mut self, target: &TypedExpr) {
        self.note("Cannot read the array length".to_string(), self.why_null(target));
    }

    pub(super) fn note_throw(&mut self, value: &TypedExpr) {
        self.note("Cannot throw exception".to_string(), self.why_null(value));
    }

    /// `for (T x : list)` の `list.iterator()`
    pub(super) fn note_iterator(&mut self, iterable: &TypedExpr) {
        let class = self.receiver_class(iterable).unwrap_or_else(|| "List".to_string());
        self.note(invoke(&library_call(&class, "iterator", &[])), self.why_null(iterable));
    }

    /// `for (T x : array)` の配列の長さ。配列は、番号 `local` の変数に入っている
    pub(super) fn note_copied_array(&mut self, local: u16) {
        self.note("Cannot read the array length".to_string(), Some(format!("\"<local{local}>\"")));
    }

    /// `switch` の対象が `null` だったとき。`javac` が作る変数の分の番号も空ける
    pub(super) fn note_switch(&mut self, selector: &TypedExpr, is_plain: bool) {
        match selector.ty {
            // パターンを使う switch は `Objects.requireNonNull` を呼ぶので、メッセージがない
            _ if !is_plain => {
                self.skip_locals(2);
            }
            Type::String => {
                let copied = self.skip_locals(2);
                self.note(invoke("String.hashCode()"), Some(format!("\"<local{copied}>\"")));
            }
            Type::Class(cid) => {
                let class = self.class_of(cid).jvm_name.clone();
                self.note(invoke(&format!("{class}.ordinal()")), self.why_null(selector));
            }
            _ => self.note_unbox(selector),
        }
    }
}

/// `int a, b;` を分けた宣言の並びか（中の変数は、外側のブロックのもの）
pub(super) fn is_multi_decl(stmts: &[TypedStmt]) -> bool {
    let [first, rest @ ..] = stmts else { return false };
    matches!(first.kind, TypedStmtKind::Empty) && rest.iter().all(|s| matches!(s.kind, TypedStmtKind::VarDecl { .. }))
}
