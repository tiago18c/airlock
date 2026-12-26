use indexmap::IndexMap;

/// A dynamic value: the currency that codecs encode from and decode into.
///
/// This is the Rust counterpart of the plain JavaScript values the TypeScript
/// dynamic codecs operate on. A custom enum (rather than `serde_json::Value`)
/// is used so that integer widths, public keys and byte buffers are represented
/// losslessly and struct field order is preserved.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// An integer or floating-point number, tagged by signedness/precision.
    Number(NumberValue),
    Bool(bool),
    String(String),
    /// A raw byte buffer.
    Bytes(Vec<u8>),
    /// A 32-byte public key.
    PublicKey([u8; 32]),
    Array(Vec<Value>),
    Set(Vec<Value>),
    Tuple(Vec<Value>),
    Map(Vec<(Value, Value)>),
    /// An ordered struct. Field order matters for encoding.
    Struct(IndexMap<String, Value>),
    /// An enum variant, named as in the IDL, and its data when it has any.
    Enum {
        variant: String,
        data: Option<Box<Value>>,
    },
    /// An optional value (`OptionTypeNode`, `RemainderOptionTypeNode`, ...).
    Option(Option<Box<Value>>),
}

/// A numeric value, preserving signedness and precision so it can be encoded
/// against any [`codama_nodes::IntegerFormat`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NumberValue {
    Unsigned(u128),
    Signed(i128),
    Float(f64),
}

impl Value {
    /// An enum variant without data.
    pub fn unit_enum(variant: impl Into<String>) -> Self {
        Value::Enum {
            variant: variant.into(),
            data: None,
        }
    }

    /// An enum variant with data.
    pub fn data_enum(variant: impl Into<String>, data: Value) -> Self {
        Value::Enum {
            variant: variant.into(),
            data: Some(Box::new(data)),
        }
    }

    /// Builds a struct value from name/value pairs, preserving order.
    pub fn struct_from(fields: impl IntoIterator<Item = (String, Value)>) -> Self {
        Value::Struct(fields.into_iter().collect())
    }
}

macro_rules! impl_from_unsigned {
    ($($t:ty),*) => {$(
        impl From<$t> for Value {
            fn from(n: $t) -> Self { Value::Number(NumberValue::Unsigned(n as u128)) }
        }
    )*};
}
macro_rules! impl_from_signed {
    ($($t:ty),*) => {$(
        impl From<$t> for Value {
            fn from(n: $t) -> Self { Value::Number(NumberValue::Signed(n as i128)) }
        }
    )*};
}
impl_from_unsigned!(u8, u16, u32, u64, u128);
impl_from_signed!(i8, i16, i32, i64, i128);

impl From<f32> for Value {
    fn from(n: f32) -> Self {
        Value::Number(NumberValue::Float(n as f64))
    }
}
impl From<f64> for Value {
    fn from(n: f64) -> Self {
        Value::Number(NumberValue::Float(n))
    }
}
impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}
impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::String(s)
    }
}
impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::String(s.to_string())
    }
}
impl From<Vec<u8>> for Value {
    fn from(b: Vec<u8>) -> Self {
        Value::Bytes(b)
    }
}
impl From<[u8; 32]> for Value {
    fn from(k: [u8; 32]) -> Self {
        Value::PublicKey(k)
    }
}

impl Value {
    /// What kind of value this is, for an error. Never the value itself, which
    /// may be long.
    pub(crate) fn describe(&self) -> String {
        let (kind, length) = match self {
            Value::Number(NumberValue::Unsigned(n)) => return format!("the number {n}"),
            Value::Number(NumberValue::Signed(n)) => return format!("the number {n}"),
            Value::Number(NumberValue::Float(n)) => return format!("the number {n}"),
            Value::Bool(b) => return format!("{b}"),
            Value::PublicKey(_) => return "a public key".into(),
            Value::Enum { .. } => return "an enum variant".into(),
            Value::Option(_) => return "an option".into(),
            Value::String(s) => ("a string", s.len()),
            Value::Bytes(b) => ("bytes", b.len()),
            Value::Array(items) => ("an array", items.len()),
            Value::Set(items) => ("a set", items.len()),
            Value::Tuple(items) => ("a tuple", items.len()),
            Value::Map(entries) => ("a map", entries.len()),
            Value::Struct(fields) => ("a struct", fields.len()),
        };
        format!("{kind} of length {length}")
    }
}

impl NumberValue {
    /// The number as an integer of type `T`. `None` when `T` cannot hold it,
    /// or it is a float that is not whole.
    pub fn to_integer<T: TryFrom<u128> + TryFrom<i128>>(&self) -> Option<T> {
        match *self {
            NumberValue::Unsigned(n) => T::try_from(n).ok(),
            NumberValue::Signed(n) => T::try_from(n).ok(),
            // The bounds are powers of two, which a float holds exactly. A
            // cast past them would give the nearest integer instead.
            NumberValue::Float(n) if n.fract() != 0.0 => None,
            NumberValue::Float(n) if (0.0..2f64.powi(128)).contains(&n) => {
                T::try_from(n as u128).ok()
            }
            NumberValue::Float(n) if (-(2f64.powi(127))..0.0).contains(&n) => {
                T::try_from(n as i128).ok()
            }
            NumberValue::Float(_) => None,
        }
    }

    /// Whether the number is zero.
    pub fn is_zero(&self) -> bool {
        self.as_f64() == 0.0
    }

    /// Reinterprets the number as `f64` for float encoding.
    pub fn as_f64(&self) -> f64 {
        match self {
            NumberValue::Unsigned(n) => *n as f64,
            NumberValue::Signed(n) => *n as f64,
            NumberValue::Float(n) => *n,
        }
    }
}
