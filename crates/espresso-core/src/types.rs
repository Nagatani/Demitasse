use std::fmt;

/// 配列の基本要素型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ElemType {
    Int,
    Double,
    Char,
    Boolean,
    String,
}

impl ElemType {
    pub fn to_type(self) -> Type {
        match self {
            ElemType::Int => Type::Int,
            ElemType::Double => Type::Double,
            ElemType::Char => Type::Char,
            ElemType::Boolean => Type::Boolean,
            ElemType::String => Type::String,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            ElemType::Int => "int",
            ElemType::Double => "double",
            ElemType::Char => "char",
            ElemType::Boolean => "boolean",
            ElemType::String => "String",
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
    /// 多次元配列（dims = 1 で T[], dims = 2 で T[][]）
    Array(ElemType, u8),
    /// List<T> / ArrayList<T>
    List(ElemType),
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

    pub fn list_element_type(self) -> Option<Type> {
        match self {
            Type::List(elem) => Some(elem.to_type()),
            _ => None,
        }
    }

    pub fn array_element_type(self) -> Option<Type> {
        match self {
            Type::Array(elem, 1) => Some(elem.to_type()),
            Type::Array(elem, d) if d > 1 => Some(Type::Array(elem, d - 1)),
            _ => None,
        }
    }

    pub fn is_assignable_to(self, target: Type) -> bool {
        if self == Type::Error || target == Type::Error {
            return true;
        }
        if self == target {
            return true;
        }
        matches!(
            (self, target),
            (Type::Int, Type::Double)
                | (Type::Char, Type::Int)
                | (Type::Char, Type::Double)
                | (Type::Null, Type::String)
                | (Type::Null, Type::Array(_, _))
                | (Type::Null, Type::List(_))
        )
    }

    pub fn display_name(self) -> String {
        match self {
            Type::Int => "int".to_string(),
            Type::Double => "double".to_string(),
            Type::Char => "char".to_string(),
            Type::Boolean => "boolean".to_string(),
            Type::String => "String".to_string(),
            Type::Array(elem, dims) => {
                let mut s = elem.display_name().to_string();
                for _ in 0..dims {
                    s.push_str("[]");
                }
                s
            }
            Type::List(elem) => format!("List<{}>", elem.display_name()),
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
