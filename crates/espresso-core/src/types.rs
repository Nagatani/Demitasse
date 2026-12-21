use std::fmt;

/// Espresso Phase 1 で扱う型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Type {
    Int,
    Double,
    Char,
    Boolean,
    String,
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
        )
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Type::Int => "int",
            Type::Double => "double",
            Type::Char => "char",
            Type::Boolean => "boolean",
            Type::String => "String",
            Type::Void => "void",
            Type::Null => "null",
            Type::Error => "<unknown>",
        }
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}
