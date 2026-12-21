use std::fmt;

/// 配列・リストの基本要素型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ElemType {
    Int,
    Double,
    Char,
    Boolean,
    String,
    Class(u16),
    Object,
}

impl ElemType {
    pub fn to_type(self) -> Type {
        match self {
            ElemType::Int => Type::Int,
            ElemType::Double => Type::Double,
            ElemType::Char => Type::Char,
            ElemType::Boolean => Type::Boolean,
            ElemType::String => Type::String,
            ElemType::Class(id) => Type::Class(id),
            ElemType::Object => Type::Object,
        }
    }

    pub fn display_name(self) -> String {
        match self {
            ElemType::Int => "int".to_string(),
            ElemType::Double => "double".to_string(),
            ElemType::Char => "char".to_string(),
            ElemType::Boolean => "boolean".to_string(),
            ElemType::String => "String".to_string(),
            ElemType::Class(id) => format!("Class#{}", id),
            ElemType::Object => "Object".to_string(),
        }
    }
}

/// Espresso で扱う型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Type {
    Int,
    Double,
    Char,
    Boolean,
    String,
    /// 最上位参照型 Object
    Object,
    /// ユーザー定義クラス / record
    Class(u16),
    /// 多次元配列（dims = 1 で T[], dims = 2 で T[][]）
    Array(ElemType, u8),
    /// List<T> / ArrayList<T>
    List(ElemType),
    /// Set<T> / HashSet<T>
    Set(ElemType),
    /// Map<K, V> / HashMap<K, V>
    Map(ElemType, ElemType),
    /// Optional<T>
    Optional(ElemType),
    /// Stream<T> / IntStream
    Stream(ElemType),
    /// StringBuilder
    StringBuilder,
    /// 標準関数型インターフェース（Predicate, Function, Consumer, Supplier, BiFunction, Comparator 等）
    Predicate(ElemType),
    Function(ElemType, ElemType),
    BiFunction(ElemType, ElemType, ElemType),
    Consumer(ElemType),
    Supplier(ElemType),
    Comparator(ElemType),
    /// 汎用クロージャ（型推論前や Runnable 等）
    Runnable,
    /// catch ブロック内の例外オブジェクト
    Exception,
    Void,
    /// `null` リテラルの型（参照型に代入可能）
    Null,
    /// エラー回復用のプレースホルダ型
    Error,
}

impl Type {
    pub fn is_numeric(self) -> bool {
        matches!(self, Type::Int | Type::Double | Type::Char)
    }

    pub fn is_array(self) -> bool {
        matches!(self, Type::Array(_, _))
    }

    pub fn is_list(self) -> bool {
        matches!(self, Type::List(_))
    }

    pub fn is_class(self) -> bool {
        matches!(self, Type::Class(_))
    }

    pub fn is_reference(self) -> bool {
        matches!(
            self,
            Type::String
                | Type::Object
                | Type::Class(_)
                | Type::Array(_, _)
                | Type::List(_)
                | Type::Set(_)
                | Type::Map(_, _)
                | Type::Optional(_)
                | Type::Stream(_)
                | Type::StringBuilder
                | Type::Predicate(_)
                | Type::Function(_, _)
                | Type::BiFunction(_, _, _)
                | Type::Consumer(_)
                | Type::Supplier(_)
                | Type::Comparator(_)
                | Type::Runnable
        )
    }

    pub fn array_element_type(self) -> Option<Type> {
        match self {
            Type::Array(elem, 1) => Some(elem.to_type()),
            Type::Array(elem, d) if d > 1 => Some(Type::Array(elem, d - 1)),
            _ => None,
        }
    }

    pub fn list_element_type(self) -> Option<Type> {
        match self {
            Type::List(elem) => Some(elem.to_type()),
            _ => None,
        }
    }

    pub fn is_assignable_to(self, target: Type) -> bool {
        if self == Type::Error || target == Type::Error {
            return true;
        }
        if self == target || target == Type::Object && self != Type::Void {
            return true;
        }
        matches!(
            (self, target),
            (Type::Int, Type::Double)
                | (Type::Char, Type::Int)
                | (Type::Char, Type::Double)
                | (Type::Null, Type::String)
                | (Type::Null, Type::Class(_))
                | (Type::Null, Type::Array(_, _))
                | (Type::Null, Type::List(_))
                | (Type::Null, Type::Set(_))
                | (Type::Null, Type::Map(_, _))
                | (Type::Null, Type::Optional(_))
                | (Type::Null, Type::Stream(_))
                | (Type::Null, Type::StringBuilder)
                | (Type::Null, Type::Predicate(_))
                | (Type::Null, Type::Function(_, _))
                | (Type::Null, Type::BiFunction(_, _, _))
                | (Type::Null, Type::Consumer(_))
                | (Type::Null, Type::Supplier(_))
                | (Type::Null, Type::Comparator(_))
                | (Type::Null, Type::Runnable)
        )
    }

    pub fn display_name(self) -> String {
        match self {
            Type::Int => "int".to_string(),
            Type::Double => "double".to_string(),
            Type::Char => "char".to_string(),
            Type::Boolean => "boolean".to_string(),
            Type::String => "String".to_string(),
            Type::Object => "Object".to_string(),
            Type::Class(id) => format!("Class#{}", id),
            Type::Array(elem, dims) => {
                let mut s = elem.display_name();
                for _ in 0..dims {
                    s.push_str("[]");
                }
                s
            }
            Type::List(elem) => format!("List<{}>", elem.display_name()),
            Type::Set(elem) => format!("Set<{}>", elem.display_name()),
            Type::Map(k, v) => format!("Map<{}, {}>", k.display_name(), v.display_name()),
            Type::Optional(t) => format!("Optional<{}>", t.display_name()),
            Type::Stream(t) => format!("Stream<{}>", t.display_name()),
            Type::StringBuilder => "StringBuilder".to_string(),
            Type::Predicate(t) => format!("Predicate<{}>", t.display_name()),
            Type::Function(a, r) => format!("Function<{}, {}>", a.display_name(), r.display_name()),
            Type::BiFunction(a, b, r) => {
                format!("BiFunction<{}, {}, {}>", a.display_name(), b.display_name(), r.display_name())
            }
            Type::Consumer(t) => format!("Consumer<{}>", t.display_name()),
            Type::Supplier(t) => format!("Supplier<{}>", t.display_name()),
            Type::Comparator(t) => format!("Comparator<{}>", t.display_name()),
            Type::Runnable => "Runnable".to_string(),
            Type::Exception => "Exception".to_string(),
            Type::Void => "void".to_string(),
            Type::Null => "null".to_string(),
            Type::Error => "<unknown>".to_string(),
        }
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_name())
    }
}
