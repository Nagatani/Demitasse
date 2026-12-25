//! 使う機会の少ない標準ライブラリのメソッド。ほかのメソッドに置き換えるか、VM の関数を呼ぶ。

use super::*;

fn native(name: &str, args: Vec<TypedExpr>, ty: Type, line: u32) -> TypedExpr {
    TypedExpr { kind: TypedExprKind::CallNative { name: name.to_string(), args }, ty, line }
}

/// `クラス名.メソッド(引数)`
fn static_call(class: &str, name: &str, args: Vec<Expr>, span: Span) -> Expr {
    let target = Some(Box::new(Expr { kind: ExprKind::Ident(class.to_string()), span }));
    Expr { kind: ExprKind::MethodCall { target, name: name.to_string(), args }, span }
}

/// `Thread.currentThread()`
fn is_current_thread(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::MethodCall { target: Some(t), name, args }
        if name == "currentThread" && args.is_empty() && matches!(&t.kind, ExprKind::Ident(q) if q == "Thread"))
}

impl Analyzer {
    pub(super) fn analyze_library_static(
        &mut self,
        class: &str,
        name: &str,
        args: &[Expr],
        expected: Option<Type>,
        span: Span,
    ) -> Option<TypedExpr> {
        let line = span.line;
        match (class, name, args) {
            ("Arrays", "parallelSort", _) => {
                Some(self.analyze_expr(&static_call(class, "sort", args.to_vec(), span)))
            }
            ("Arrays", "stream", [_, _, _]) => {
                let part = static_call(class, "copyOfRange", args.to_vec(), span);
                Some(self.analyze_expr(&static_call(class, name, vec![part], span)))
            }
            ("Arrays", "sort", [array, from, to, order @ ..]) if order.len() <= 1 => {
                let array = self.analyze_expr(array);
                let Type::Array(elem, 1) = array.ty else {
                    self.error("Arrays.sort の最初の引数は 1次元配列である必要があります", span);
                    return Some(error_typed_expr(line));
                };
                let mut typed = vec![array];
                for bound in [from, to] {
                    let value = self.analyze_expr(bound);
                    typed.push(self.coerce_to_primitive(value, Type::Int, bound.span, "Arrays.sort の範囲"));
                }
                for order in order {
                    typed.push(self.analyze_expr_with_expected(order, Some(Type::Comparator(elem))));
                }
                Some(native("Arrays::sortRange", typed, Type::Void, line))
            }
            ("Arrays", "deepEquals", [a, b]) => {
                let typed = vec![self.analyze_expr(a), self.analyze_expr(b)];
                Some(native("Arrays::deepEquals", typed, Type::Boolean, line))
            }
            ("Arrays", "parallelPrefix", [array, op]) => {
                let array = self.analyze_expr(array);
                let Type::Array(elem, 1) = array.ty else {
                    self.error("Arrays.parallelPrefix の最初の引数は 1次元配列である必要があります", span);
                    return Some(error_typed_expr(line));
                };
                let op = self.analyze_expr_with_expected(op, Some(Type::BiFunction(elem, elem, elem)));
                Some(native("Arrays::parallelPrefix", vec![array, op], Type::Void, line))
            }
            ("Comparator", "nullsFirst" | "nullsLast", [order]) => {
                let expected = match expected {
                    Some(Type::Comparator(e)) => Type::Comparator(e),
                    _ => Type::Comparator(ElemType::Object),
                };
                let order = self.analyze_expr_with_expected(order, Some(expected));
                let ty = if matches!(order.ty, Type::Comparator(_)) { order.ty } else { expected };
                Some(native(&format!("Comparator::{name}"), vec![order], ty, line))
            }
            ("BinaryOperator", "maxBy" | "minBy", [order]) => {
                let elem = match expected {
                    Some(Type::BiFunction(e, ..)) => e,
                    _ => ElemType::Object,
                };
                let order = self.analyze_expr_with_expected(order, Some(Type::Comparator(elem)));
                let elem = match (elem, order.ty) {
                    (ElemType::Object, Type::Comparator(e)) => e,
                    _ => elem,
                };
                let ty = expected.unwrap_or(Type::BiFunction(elem, elem, elem));
                Some(native(&format!("BinaryOperator::{name}"), vec![order], ty, line))
            }
            ("Predicate", "isEqual", [value]) => {
                let param = "__other".to_string();
                let other = Expr { kind: ExprKind::Ident(param.clone()), span };
                let body = static_call("Objects", "equals", vec![value.clone(), other], span);
                let expected = expected.unwrap_or(Type::Predicate(ElemType::Object));
                Some(self.analyze_lambda(&[param], &[], &LambdaBody::Expr(Box::new(body)), Some(expected), span))
            }
            ("String", "copyValueOf", [_] | [_, _, _]) => {
                let kind = ExprKind::NewObject { class_name: "String".to_string(), args: args.to_vec(), type_args: Vec::new() };
                Some(self.analyze_expr(&Expr { kind, span }))
            }
            ("Math", "ceilDiv" | "ceilMod", [_, _]) => {
                let mut typed: Vec<TypedExpr> = args.iter().map(|a| self.analyze_expr(a)).collect();
                // ceilMod(long, int) だけは int を返す
                let is_long = |a: &TypedExpr| a.ty == Type::Long;
                let wide = is_long(&typed[1]) || (name == "ceilDiv" && is_long(&typed[0]));
                for (value, arg) in typed.iter_mut().zip(args) {
                    let given = std::mem::replace(value, error_typed_expr(line));
                    *value = self.coerce_to_primitive(given, Type::Long, arg.span, &format!("Math.{name} の引数"));
                }
                let (suffix, ty) = if wide { ("Long", Type::Long) } else { ("", Type::Int) };
                Some(native(&format!("Math::{name}{suffix}"), typed, ty, line))
            }
            ("Thread", "sleep", [millis]) => {
                self.check_thrown_exception("InterruptedException", span);
                let value = self.analyze_expr(millis);
                let value = self.coerce_to_primitive(value, Type::Long, millis.span, "Thread.sleep の引数");
                Some(native("Thread::sleep", vec![value], Type::Void, line))
            }
            _ => None,
        }
    }

    /// `Thread.currentThread()` のメソッド
    pub(super) fn analyze_current_thread(&self, target: &Expr, name: &str, args: &[Expr], line: u32) -> Option<TypedExpr> {
        if !is_current_thread(target) || !args.is_empty() || self.class_name_to_id.contains_key("Thread") {
            return None;
        }
        match name {
            "getName" => Some(TypedExpr { kind: TypedExprKind::StringLit("main".to_string()), ty: Type::String, line }),
            // 割り込みを受け取る処理がないので、何もしない
            "interrupt" => {
                let zero = TypedExpr { kind: TypedExprKind::LongLit(0), ty: Type::Long, line };
                Some(native("Thread::sleep", vec![zero], Type::Void, line))
            }
            _ => None,
        }
    }

    pub(super) fn analyze_library_instance(
        &mut self,
        receiver: &TypedExpr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<TypedExpr> {
        let line = span.line;
        let as_text = |e: TypedExpr| TypedExpr { kind: TypedExprKind::ToString(Box::new(e)), ty: Type::String, line };
        match (receiver.ty, name, args) {
            (Type::List(_) | Type::Set(_) | Type::Collection(_), "parallelStream", []) => {
                self.analyze_stream_source(receiver, span)
            }
            // 順番に処理しても、結果は同じ
            (Type::Stream(_), "parallel" | "sequential" | "unordered", []) => Some(receiver.clone()),
            (Type::Optional(elem), "or", [supplier]) => {
                let supplier = self.analyze_expr_with_expected(supplier, Some(Type::Supplier(ElemType::Object)));
                Some(native("Optional::or", vec![receiver.clone(), supplier], Type::Optional(elem), line))
            }
            (Type::Class(cid), "getDeclaringClass", []) if self.classes[cid as usize].is_enum => {
                Some(self.class_object(self.classes[cid as usize].jvm_name.clone(), line))
            }
            (Type::Builtin(BuiltinClass::Class), "getSuperclass", []) => {
                let ty = Type::Builtin(BuiltinClass::Class);
                Some(native("Class::getSuperclass", vec![receiver.clone()], ty, line))
            }
            (Type::String, "subSequence", [_, _]) => {
                let typed = args.iter().map(|a| self.analyze_expr(a)).collect();
                Some(self.analyze_string_method(receiver.clone(), "substring", typed, args, span))
            }
            (Type::String, "contentEquals", [other]) => {
                let other = self.analyze_expr(other);
                Some(native("String::contentEquals", vec![receiver.clone(), if other.ty == Type::StringBuilder { as_text(other) } else { other }], Type::Boolean, line))
            }
            (Type::String, "translateEscapes", []) => {
                Some(native("String::translateEscapes", vec![receiver.clone()], Type::String, line))
            }
            (Type::String, "transform", [f]) => {
                let expected = Type::Function(ElemType::String, ElemType::Object);
                let function = self.analyze_expr_with_expected(f, Some(expected));
                self.try_analyze_functional_call(&function, "apply", &[receiver.clone()], args, span)
            }
            (Type::StringBuilder, "chars", []) => {
                Some(self.analyze_string_method(as_text(receiver.clone()), "chars", Vec::new(), args, span))
            }
            _ => None,
        }
    }

    fn analyze_stream_source(&mut self, receiver: &TypedExpr, span: Span) -> Option<TypedExpr> {
        let (Type::List(elem) | Type::Set(elem) | Type::Collection(elem)) = receiver.ty else { return None };
        Some(TypedExpr {
            kind: TypedExprKind::CallBuiltin { builtin: BuiltinId::StreamFromCollection, args: vec![receiver.clone()] },
            ty: Type::Stream(elem),
            line: span.line,
        })
    }

    /// 例外の `addSuppressed`・`getSuppressed`・`initCause`
    pub(super) fn analyze_throwable_state(
        &mut self,
        receiver: &TypedExpr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<TypedExpr> {
        let is_throwable = match receiver.ty {
            Type::Exception(_) => true,
            Type::Class(cid) => {
                self.exception_root(cid).is_some() && !self.classes[cid as usize].methods.contains_key(name)
            }
            _ => false,
        };
        if !is_throwable {
            return None;
        }
        let elem = ElemType::from_type(Type::THROWABLE).unwrap_or(ElemType::Object);
        let ty = match (name, args.len()) {
            ("addSuppressed", 1) => Type::Void,
            ("getSuppressed", 0) => Type::Array(elem, 1),
            ("initCause", 1) => Type::THROWABLE,
            _ => return None,
        };
        let mut typed = vec![receiver.clone()];
        for arg in args {
            let value = self.analyze_expr(arg);
            typed.push(self.coerce_for_assignment(value, Type::THROWABLE, arg.span, &format!("{name} の引数")));
        }
        Some(native(&format!("Exception::{name}"), typed, ty, span.line))
    }
}
