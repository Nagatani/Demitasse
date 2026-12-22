//! 標準の関数型インターフェースの一覧
//!
//! プリミティブ向けの派生（`IntPredicate` など）は、専用の型を増やさず
//! 総称版の型（`Predicate<Integer>` など）として扱う。

use crate::types::{ElemType, Type};

/// 抽象メソッドの名前と引数の数
pub fn method_of(interface: &str) -> Option<(&'static str, usize)> {
    Some(match interface {
        "Runnable" => ("run", 0),
        "Callable" => ("call", 0),
        "Supplier" => ("get", 0),
        "IntSupplier" => ("getAsInt", 0),
        "LongSupplier" => ("getAsLong", 0),
        "DoubleSupplier" => ("getAsDouble", 0),
        "BooleanSupplier" => ("getAsBoolean", 0),
        "Consumer" | "IntConsumer" | "LongConsumer" | "DoubleConsumer" => ("accept", 1),
        "BiConsumer" => ("accept", 2),
        "Predicate" | "IntPredicate" | "LongPredicate" | "DoublePredicate" => ("test", 1),
        "BiPredicate" => ("test", 2),
        "Function" | "UnaryOperator" | "IntFunction" | "LongFunction" | "DoubleFunction" => ("apply", 1),
        "BiFunction" | "BinaryOperator" => ("apply", 2),
        "ToIntFunction" | "IntUnaryOperator" | "DoubleToIntFunction" | "LongToIntFunction" => ("applyAsInt", 1),
        "ToLongFunction" | "LongUnaryOperator" | "IntToLongFunction" | "DoubleToLongFunction" => ("applyAsLong", 1),
        "ToDoubleFunction" | "DoubleUnaryOperator" | "IntToDoubleFunction" | "LongToDoubleFunction" => {
            ("applyAsDouble", 1)
        }
        "ToIntBiFunction" | "IntBinaryOperator" => ("applyAsInt", 2),
        "ToLongBiFunction" | "LongBinaryOperator" => ("applyAsLong", 2),
        "ToDoubleBiFunction" | "DoubleBinaryOperator" => ("applyAsDouble", 2),
        "Comparator" => ("compare", 2),
        _ => return None,
    })
}

/// 名前と型引数から、対応する型を求める
pub fn resolve(interface: &str, args: &[ElemType]) -> Option<Type> {
    use ElemType::{Boolean, Double, Int, Long};
    let arg = |i: usize| args.get(i).copied().unwrap_or(ElemType::Object);
    Some(match interface {
        "Runnable" => Type::Runnable,
        "Callable" | "Supplier" => Type::Supplier(arg(0)),
        "IntSupplier" => Type::Supplier(Int),
        "LongSupplier" => Type::Supplier(Long),
        "DoubleSupplier" => Type::Supplier(Double),
        "BooleanSupplier" => Type::Supplier(Boolean),
        "Consumer" => Type::Consumer(arg(0)),
        "IntConsumer" => Type::Consumer(Int),
        "LongConsumer" => Type::Consumer(Long),
        "DoubleConsumer" => Type::Consumer(Double),
        "BiConsumer" => Type::BiConsumer(arg(0), arg(1)),
        "Predicate" => Type::Predicate(arg(0)),
        "IntPredicate" => Type::Predicate(Int),
        "LongPredicate" => Type::Predicate(Long),
        "DoublePredicate" => Type::Predicate(Double),
        "BiPredicate" => Type::BiFunction(arg(0), arg(1), Boolean),
        "Function" => Type::Function(arg(0), arg(1)),
        "UnaryOperator" => Type::Function(arg(0), arg(0)),
        "IntFunction" => Type::Function(Int, arg(0)),
        "LongFunction" => Type::Function(Long, arg(0)),
        "DoubleFunction" => Type::Function(Double, arg(0)),
        "ToIntFunction" => Type::Function(arg(0), Int),
        "ToLongFunction" => Type::Function(arg(0), Long),
        "ToDoubleFunction" => Type::Function(arg(0), Double),
        "IntUnaryOperator" => Type::Function(Int, Int),
        "LongUnaryOperator" => Type::Function(Long, Long),
        "DoubleUnaryOperator" => Type::Function(Double, Double),
        "IntToLongFunction" => Type::Function(Int, Long),
        "IntToDoubleFunction" => Type::Function(Int, Double),
        "LongToIntFunction" => Type::Function(Long, Int),
        "LongToDoubleFunction" => Type::Function(Long, Double),
        "DoubleToIntFunction" => Type::Function(Double, Int),
        "DoubleToLongFunction" => Type::Function(Double, Long),
        "BiFunction" => Type::BiFunction(arg(0), arg(1), arg(2)),
        "BinaryOperator" => Type::BiFunction(arg(0), arg(0), arg(0)),
        "ToIntBiFunction" => Type::BiFunction(arg(0), arg(1), Int),
        "ToLongBiFunction" => Type::BiFunction(arg(0), arg(1), Long),
        "ToDoubleBiFunction" => Type::BiFunction(arg(0), arg(1), Double),
        "IntBinaryOperator" => Type::BiFunction(Int, Int, Int),
        "LongBinaryOperator" => Type::BiFunction(Long, Long, Long),
        "DoubleBinaryOperator" => Type::BiFunction(Double, Double, Double),
        "Comparator" => Type::Comparator(arg(0)),
        _ => return None,
    })
}

/// 型引数 `i` 番目に当たる要素型（`resolve` の逆。型推論で使う）
pub fn type_argument(interface: &str, i: usize, ty: Type) -> Option<ElemType> {
    let parts: Vec<ElemType> = match (interface, ty) {
        ("IntFunction" | "LongFunction" | "DoubleFunction", Type::Function(_, r)) => vec![r],
        (_, Type::Supplier(t) | Type::Consumer(t) | Type::Predicate(t) | Type::Comparator(t)) => vec![t],
        (_, Type::BiConsumer(a, b)) => vec![a, b],
        (_, Type::Function(a, r)) => vec![a, r],
        (_, Type::BiFunction(a, b, r)) => vec![a, b, r],
        _ => return None,
    };
    parts.get(i).copied()
}

/// 関数型インターフェースの値同士として代入できるか。`Object` は型が分からない部分を表す
pub fn is_assignable(from: Type, to: Type) -> bool {
    let ok = |f: ElemType, t: ElemType| f == t || t == ElemType::Object;
    match (from, to) {
        (Type::Predicate(a), Type::Predicate(b))
        | (Type::Consumer(a), Type::Consumer(b))
        | (Type::Supplier(a), Type::Supplier(b)) => ok(a, b),
        (Type::Comparator(a), Type::Comparator(b)) => ok(a, b) || a == ElemType::Object,
        (Type::BiConsumer(a, b), Type::BiConsumer(c, d)) => ok(a, c) && ok(b, d),
        (Type::Function(_, _), Type::Function(ElemType::Object, _) | Type::Function(_, ElemType::Object)) => true,
        (Type::BiFunction(a, b, r), Type::BiFunction(c, d, s)) => ok(a, c) && ok(b, d) && ok(r, s),
        _ => false,
    }
}
