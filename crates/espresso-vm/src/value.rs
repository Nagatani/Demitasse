use std::cell::RefCell;
use std::rc::Rc;

/// VM の実行時値
#[derive(Debug, Clone)]
pub enum Value {
    Int(i32),
    Double(f64),
    Char(char),
    Bool(bool),
    Str(String),
    Array(Rc<RefCell<Vec<Value>>>),
    List(Rc<RefCell<Vec<Value>>>),
    Set(Rc<RefCell<Vec<Value>>>),
    Map(Rc<RefCell<Vec<(Value, Value)>>>),
    Optional(Option<Box<Value>>),
    Stream(Vec<Value>),
    StringBuilder(Rc<RefCell<String>>),
    Closure(Rc<ClosureValue>),
    Object {
        class_id: u16,
        fields: Rc<RefCell<Vec<Value>>>,
    },
    Null,
}

#[derive(Debug, Clone)]
pub enum ClosureValue {
    Function {
        func_id: u16,
        captures: Vec<Value>,
    },
    Negate(Rc<ClosureValue>),
    And(Rc<ClosureValue>, Rc<ClosureValue>),
    Or(Rc<ClosureValue>, Rc<ClosureValue>),
    AndThen(Rc<ClosureValue>, Rc<ClosureValue>),
    Compose(Rc<ClosureValue>, Rc<ClosureValue>),
    Comparing(Rc<ClosureValue>),
    Reversed(Rc<ClosureValue>),
    ThenComparing(Rc<ClosureValue>, Rc<ClosureValue>),
}

impl Value {
    pub fn new_array(elems: Vec<Value>) -> Self {
        Value::Array(Rc::new(RefCell::new(elems)))
    }

    pub fn new_list(elems: Vec<Value>) -> Self {
        Value::List(Rc::new(RefCell::new(elems)))
    }

    pub fn new_set(elems: Vec<Value>) -> Self {
        Value::Set(Rc::new(RefCell::new(elems)))
    }

    pub fn new_map(entries: Vec<(Value, Value)>) -> Self {
        Value::Map(Rc::new(RefCell::new(entries)))
    }

    pub fn new_sb(initial: String) -> Self {
        Value::StringBuilder(Rc::new(RefCell::new(initial)))
    }

    pub fn new_object(class_id: u16, fields: Vec<Value>) -> Self {
        Value::Object {
            class_id,
            fields: Rc::new(RefCell::new(fields)),
        }
    }

    /// Java 互換の文字列表現へ変換する
    pub fn to_java_string(&self) -> String {
        match self {
            Value::Int(n) => n.to_string(),
            Value::Double(d) => format_java_double(*d),
            Value::Char(c) => c.to_string(),
            Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            Value::Str(s) => s.clone(),
            Value::Array(_) => "[Array]".to_string(),
            Value::List(rc) | Value::Set(rc) => {
                let borrow = rc.borrow();
                let mut out = String::from("[");
                for (i, el) in borrow.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&el.to_java_string());
                }
                out.push(']');
                out
            }
            Value::Map(rc) => {
                let borrow = rc.borrow();
                let mut out = String::from("{");
                for (i, (k, v)) in borrow.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&k.to_java_string());
                    out.push('=');
                    out.push_str(&v.to_java_string());
                }
                out.push('}');
                out
            }
            Value::Optional(opt) => match opt {
                Some(v) => format!("Optional[{}]", v.to_java_string()),
                None => "Optional.empty".to_string(),
            },
            Value::Stream(_) => "<Stream>".to_string(),
            Value::StringBuilder(rc) => rc.borrow().clone(),
            Value::Closure(_) => "<lambda>".to_string(),
            Value::Object { class_id, .. } => format!("Object#{}", class_id),
            Value::Null => "null".to_string(),
        }
    }

    /// Arrays.toString 形式
    pub fn array_to_string(&self, deep: bool) -> String {
        match self {
            Value::Null => "null".to_string(),
            Value::Array(rc) => {
                let borrow = rc.borrow();
                let mut out = String::from("[");
                for (i, el) in borrow.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    if deep && matches!(el, Value::Array(_)) {
                        out.push_str(&el.array_to_string(true));
                    } else {
                        out.push_str(&el.to_java_string());
                    }
                }
                out.push(']');
                out
            }
            other => other.to_java_string(),
        }
    }

    pub fn as_int(&self) -> Option<i32> {
        match self {
            Value::Int(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_double(&self) -> Option<f64> {
        match self {
            Value::Double(d) => Some(*d),
            _ => None,
        }
    }

    pub fn as_char(&self) -> Option<char> {
        match self {
            Value::Char(c) => Some(*c),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn equals(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Double(a), Value::Double(b)) => a == b,
            (Value::Char(a), Value::Char(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Array(a), Value::Array(b)) => Rc::ptr_eq(a, b),
            (Value::List(a), Value::List(b)) => Rc::ptr_eq(a, b),
            (Value::Set(a), Value::Set(b)) => Rc::ptr_eq(a, b),
            (Value::Map(a), Value::Map(b)) => Rc::ptr_eq(a, b),
            (Value::Optional(a), Value::Optional(b)) => match (a, b) {
                (None, None) => true,
                (Some(x), Some(y)) => x.equals(y),
                _ => false,
            },
            (Value::StringBuilder(a), Value::StringBuilder(b)) => Rc::ptr_eq(a, b),
            (Value::Closure(a), Value::Closure(b)) => Rc::ptr_eq(a, b),
            (
                Value::Object {
                    class_id: ca,
                    fields: fa,
                },
                Value::Object {
                    class_id: cb,
                    fields: fb,
                },
            ) => ca == cb && Rc::ptr_eq(fa, fb),
            (Value::Null, Value::Null) => true,
            _ => false,
        }
    }
}

fn format_java_double(d: f64) -> String {
    if d.is_nan() {
        return "NaN".to_string();
    }
    if d.is_infinite() {
        return if d.is_sign_positive() {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    if d.fract() == 0.0 && d.abs() < 1e15 {
        format!("{:.1}", d)
    } else {
        format!("{}", d)
    }
}
