//! `class ML extends ArrayList<Integer>` のように、標準のコレクションを継承したクラス。
//!
//! パーサーは、中身を持つフィールド `__backing` と、それを呼ぶだけのメソッドを足している。
//! ここでは、そのクラスを `List` などの型としても使えるようにする。値はオブジェクトのままで、
//! `List` として操作されたときに、VM がオーバーライドしたメソッドか中身を選ぶ。

use super::*;

const BACKING: &str = "__backing";

/// 引数にコレクションを取るメソッド
const TAKES_COLLECTION: &[&str] = &["addAll", "removeAll", "retainAll", "containsAll", "putAll"];

impl Analyzer {
    /// 標準のコレクションを継承したクラスなら、その `List<Integer>` などの型
    pub(super) fn backing_type(&self, ty: Type) -> Option<Type> {
        let Type::Class(cid) = ty else { return None };
        let fields = &self.classes.get(cid as usize)?.fields;
        fields.iter().rev().find(|f| f.name == BACKING).map(|f| f.ty)
    }

    /// 標準のコレクションを継承したクラスの値を、`List<Integer>` などの型の値として扱う
    pub(super) fn as_collection(&self, value: TypedExpr) -> TypedExpr {
        TypedExpr { ty: self.backing_type(value.ty).unwrap_or(value.ty), ..value }
    }

    /// `List` などのメソッドの引数を、検査の前に整える
    pub(super) fn collection_args(&self, owner: Type, method: &str, mut args: Vec<TypedExpr>) -> Vec<TypedExpr> {
        if TAKES_COLLECTION.contains(&method) {
            return args.into_iter().map(|a| self.as_collection(a)).collect();
        }
        // 探すだけのメソッドの引数は `Object` 型なので、要素の型と違っていてもよい
        let takes_object = match owner {
            Type::Map(_, _) => matches!(method, "get" | "getOrDefault" | "remove" | "containsKey" | "containsValue"),
            _ => matches!(method, "remove" | "contains" | "indexOf" | "lastIndexOf"),
        };
        if let Some(first) = args.first_mut().filter(|a| takes_object && a.ty == Type::Object) {
            first.ty = Type::Any;
        }
        args
    }

    /// `from` のクラスを、`List` や `Iterable` などの型 `to` に代入できるか
    pub(super) fn backing_fits(&self, from: Type, to: Type) -> bool {
        self.backing_type(from).is_some_and(|b| b == to || self.is_assignable(b, to))
    }

    /// 自分では宣言していないメソッドを呼ぶときだけ、`List<Integer>` などの型の値として扱う
    pub(super) fn as_receiver(&self, value: TypedExpr, name: &str, arity: usize) -> TypedExpr {
        let Type::Class(cid) = value.ty else { return value };
        let is_object_method = matches!((name, arity), ("getClass" | "hashCode" | "toString", 0) | ("equals", 1));
        let class = &self.classes[cid as usize];
        let declared = [&class.methods, &class.static_methods]
            .iter()
            .filter_map(|m| m.get(name))
            .flatten()
            .any(|m| m.params.len() == arity || m.is_varargs);
        if is_object_method || declared {
            return value;
        }
        self.as_collection(value)
    }

    /// クラスの中で、`addAll(c)` のように修飾なしで呼べる、継承したメソッドか
    pub(super) fn inherits_collection_method(&self, cid: u16, name: &str) -> bool {
        let common = matches!(
            name,
            "add" | "remove" | "contains" | "clear" | "size" | "isEmpty" | "forEach" | "removeIf" | "stream" | "iterator" | "toArray"
        ) || TAKES_COLLECTION[..4].contains(&name);
        match self.backing_type(Type::Class(cid)) {
            Some(Type::List(_)) => {
                common
                    || matches!(
                        name,
                        "get" | "set" | "indexOf" | "lastIndexOf" | "subList" | "sort" | "replaceAll" | "getFirst" | "getLast"
                            | "removeFirst" | "removeLast" | "addFirst" | "addLast" | "reversed" | "listIterator"
                    )
            }
            Some(Type::Set(_)) => common || matches!(name, "first" | "last" | "floor" | "ceiling" | "higher" | "lower"),
            Some(Type::Map(_, _)) => matches!(
                name,
                "put" | "get" | "getOrDefault" | "remove" | "containsKey" | "containsValue" | "size" | "isEmpty" | "clear"
                    | "keySet" | "values" | "entrySet" | "putAll" | "putIfAbsent" | "computeIfAbsent" | "computeIfPresent"
                    | "compute" | "merge" | "forEach" | "replace" | "replaceAll" | "firstKey" | "lastKey" | "firstEntry"
                    | "lastEntry" | "floorKey" | "ceilingKey"
            ),
            _ => false,
        }
    }

    /// `List` などの型の値に対するメソッド呼び出し。引数の型は求めてある
    pub(super) fn collection_call(
        &mut self,
        receiver: TypedExpr,
        name: &str,
        typed_args: Vec<TypedExpr>,
        args: &[Expr],
        span: Span,
    ) -> TypedExpr {
        match receiver.ty {
            Type::List(e) => self.analyze_list_method(receiver, e, name, typed_args, args, span),
            Type::Set(e) => self.analyze_set_method(receiver, e, name, typed_args, args, span),
            Type::Map(k, v) => self.analyze_map_method(receiver, k, v, name, typed_args, args, span),
            _ => error_typed_expr(span.line),
        }
    }

    /// 標準のコレクションのメソッドを、オーバーライドを飛ばして呼ぶ `super.add(x)`
    pub(super) fn collection_super_call(&mut self, cid: u16, name: &str, args: &[Expr], span: Span) -> Option<TypedExpr> {
        let field = self.lookup_class_field(cid, BACKING)?;
        let line = span.line;
        let slot = self.resolve_this_slot(span);
        let this = TypedExpr { kind: TypedExprKind::LocalGet(slot), ty: Type::Class(cid), line };
        let backing = TypedExpr {
            kind: TypedExprKind::GetField { target: Box::new(this.clone()), field_idx: field.idx },
            ty: field.ty,
            line,
        };
        let typed_args: Vec<TypedExpr> = args.iter().map(|a| self.analyze_expr(a)).collect();
        let object_method = match (name, &typed_args[..]) {
            ("toString", []) => Some((TypedExprKind::ToString(Box::new(backing.clone())), Type::String)),
            ("hashCode", []) => {
                let (name, args) = ("Objects::hashCode".to_string(), vec![backing.clone()]);
                Some((TypedExprKind::CallNative { name, args }, Type::Int))
            }
            ("equals", [other]) => {
                let (name, args) = ("Object::equals".to_string(), vec![backing.clone(), other.clone()]);
                Some((TypedExprKind::CallNative { name, args }, Type::Boolean))
            }
            _ => None,
        };
        if let Some((kind, ty)) = object_method {
            return Some(TypedExpr { kind, ty, line });
        }
        let mut call = self.collection_call(backing, name, typed_args, args, span);
        // `HashSet` の `addAll` は、要素ごとに `add` を呼ぶ
        if let TypedExprKind::CallNative { name, args } = &mut call.kind {
            if name == "Set::addAll" {
                *name = "HashSet::addAll".to_string();
                args[0] = this;
            }
        }
        Some(call)
    }

    /// 拡張 for 文は、`get` や `size` をオーバーライドしていても、中身を順に取り出す
    pub(super) fn loop_source(&self, value: TypedExpr) -> TypedExpr {
        let value = self.as_collection(value);
        let is_collection = matches!(value.ty, Type::List(_) | Type::Set(_) | Type::Collection(_));
        if !is_collection || !self.classes.iter().any(|c| c.fields.iter().any(|f| f.name == BACKING)) {
            return value;
        }
        TypedExpr {
            ty: value.ty,
            line: value.line,
            kind: TypedExprKind::CallNative { name: "Collection::contents".to_string(), args: vec![value] },
        }
    }
}
