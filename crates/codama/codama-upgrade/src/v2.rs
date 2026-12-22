//! Writing v2 nodes and the strings they hold.

use crate::v1::{invalid, optional};
use crate::{Result, UpgradeError};
use serde_json::{Map, Number, Value};

/// A v2 node being written. Attributes that are missing, null or empty lists
/// are left out, as upstream's constructors do.
pub(crate) struct Node(Map<String, Value>);

pub(crate) fn node(kind: &str) -> Node {
    Node(Map::from_iter([("kind".to_string(), kind.into())]))
}

impl Node {
    pub(crate) fn set(mut self, attribute: &str, value: impl Into<Value>) -> Self {
        let value = value.into();
        let empty = value.is_null() || value.as_array().is_some_and(Vec::is_empty);
        if !empty {
            self.0.insert(attribute.to_string(), value);
        }
        self
    }

    /// Carries over attributes that are the same in both specs. They hold no
    /// nodes: a list or an object there is refused.
    pub(crate) fn copy(mut self, from: &Value, attributes: &[&'static str]) -> Result<Self> {
        for attribute in attributes {
            match optional(from, attribute) {
                Some(Value::Array(_) | Value::Object(_)) => return Err(invalid(from, attribute)),
                Some(value) => self = self.set(attribute, value.clone()),
                None => {}
            }
        }
        Ok(self)
    }

    pub(crate) fn docs(self, from: &Value) -> Result<Self> {
        let docs = docs(from)?;
        Ok(self.set("docs", docs))
    }

    pub(crate) fn build(self) -> Value {
        Value::Object(self.0)
    }
}

/// v1 docs are lines, and v2 docs one text.
pub(crate) fn docs(from: &Value) -> Result<Option<String>> {
    match optional(from, "docs") {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone()).filter(|text| !text.is_empty())),
        Some(Value::Array(lines)) => {
            let lines: Option<Vec<&str>> = lines.iter().map(Value::as_str).collect();
            let lines = lines.ok_or_else(|| invalid(from, "docs"))?;
            Ok((!lines.is_empty()).then(|| lines.join("\n")))
        }
        Some(_) => Err(invalid(from, "docs")),
    }
}

/// The v2 identifier of a v1 name. The dashes of names written by hand, such
/// as `token-2022`, become underscores.
pub(crate) fn identifier(name: &str) -> Result<String> {
    checked(name, is_identifier, "identifier")
}

/// The v2 path of a v1 field name.
pub(crate) fn path(name: &str) -> Result<String> {
    checked(name, is_identifier, "path")
}

/// The v2 path of a v1 argument, or of a field inside one: `args.decimals`.
/// Upstream refuses the dot. The IDLs this app ships use it, and the display
/// reads it as v2 does.
pub(crate) fn argument_path(name: &str) -> Result<String> {
    checked(name, is_dotted, "path")
}

pub(crate) fn namespace(name: &str) -> Result<String> {
    checked(name, is_dotted, "namespace")
}

fn checked(name: &str, valid: fn(&str) -> bool, expected: &'static str) -> Result<String> {
    let value = name.replace('-', "_");
    if valid(&value) {
        return Ok(value);
    }
    Err(UpgradeError::InvalidString {
        actual: name.to_string(),
        expected,
    })
}

fn is_identifier(value: &str) -> bool {
    !value.starts_with(|first: char| first.is_ascii_digit())
        && !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn is_dotted(value: &str) -> bool {
    value.split('.').all(is_identifier)
}

pub(crate) fn is_integer(number: &Number) -> bool {
    number.is_i64()
        || number.is_u64()
        || number
            .as_f64()
            .is_some_and(|value| value.is_finite() && value.fract() == 0.0)
}

/// A whole number in base 10. One of up to 64 bits keeps every digit, where
/// JavaScript rounds past 2^53.
pub(crate) fn integer_string(number: &Number) -> Result<String> {
    if number.is_i64() || number.is_u64() {
        return Ok(number.to_string());
    }
    match number.as_f64() {
        // Adding zero turns -0 into 0.
        Some(value) if is_integer(number) => Ok(format!("{:.0}", value + 0.0)),
        _ => Err(UpgradeError::InvalidString {
            actual: number.to_string(),
            expected: "integer",
        }),
    }
}

/// A number in base 10 with no exponent: the shortest that reads back as the
/// same `f64`.
pub(crate) fn decimal_string(number: &Number) -> Result<String> {
    match number.as_f64() {
        Some(value) if value.is_finite() => Ok(value.to_string()),
        _ => Err(UpgradeError::InvalidString {
            actual: number.to_string(),
            expected: "decimal",
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(json: &str) -> Number {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn names_keep_their_spelling_except_for_dashes() {
        assert_eq!(identifier("transferTokens").unwrap(), "transferTokens");
        assert_eq!(identifier("token-2022").unwrap(), "token_2022");
        for name in ["2fast", "my token", "", "a.b", "é"] {
            assert!(identifier(name).is_err(), "{name}");
        }
        assert_eq!(namespace("explorer-hints").unwrap(), "explorer_hints");
        assert_eq!(namespace("codama.resolver").unwrap(), "codama.resolver");
        assert!(namespace("explorer hints").is_err());
    }

    #[test]
    fn only_an_argument_is_named_by_a_dotted_path() {
        assert_eq!(argument_path("args.fee-rate").unwrap(), "args.fee_rate");
        for name in ["args.", ".args", "args..fee", "fees.0"] {
            assert!(argument_path(name).is_err(), "{name}");
        }
        assert!(path("args.decimals").is_err());
    }

    #[test]
    fn integers_are_written_whole() {
        for (json, expected) in [
            ("42", "42"),
            ("-7", "-7"),
            ("-0", "0"),
            ("8.0", "8"),
            ("1e21", "1000000000000000000000"),
            // Past 64 bits: the double nearest to 2^70, digit for digit.
            ("1180591620717411303424", "1180591620717411303424"),
            // JavaScript would read this one as 12048014319693668352.
            ("12048014319693667524", "12048014319693667524"),
            ("18446744073709551615", "18446744073709551615"),
        ] {
            assert_eq!(integer_string(&number(json)).unwrap(), expected);
        }
        assert!(integer_string(&number("1.5")).is_err());
    }

    #[test]
    fn decimals_are_written_without_an_exponent() {
        for (json, expected) in [
            ("1.5", "1.5"),
            ("-0.25", "-0.25"),
            ("42", "42"),
            ("1e21", "1000000000000000000000"),
            ("1.5e21", "1500000000000000000000"),
            ("1e-7", "0.0000001"),
            ("-1.25e-7", "-0.000000125"),
            ("-0.0", "-0"),
        ] {
            assert_eq!(decimal_string(&number(json)).unwrap(), expected);
        }
    }
}
