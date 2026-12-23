use crate::resolver::Run;
use crate::value_to_address;
use codama_dynamic_codecs_v2::{NumberValue, Value};
use codama_dynamic_core::DynamicResult;

impl Run<'_, '_> {
    /// Whether a value somebody provides is the one a condition asks for.
    /// Numbers are equal by what they count, lists by their items, an address
    /// may be in base58, and a variant without data may be its name alone.
    pub(crate) fn equal(&self, actual: &Value, expected: &Value) -> DynamicResult<bool> {
        let _level = self.evaluator.enter(1)?;
        self.evaluator.spend(1)?;
        Ok(match (actual, expected) {
            (Value::Number(a), Value::Number(b)) => same_number(a, b),
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Bytes(a), Value::Bytes(b)) => a == b,
            (Value::PublicKey(a), Value::PublicKey(b)) => a == b,
            (text @ Value::String(_), Value::PublicKey(key)) => {
                value_to_address(text).is_ok_and(|address| address.as_array() == key)
            }
            (Value::String(a), Value::Enum { variant, data }) => a == variant && data.is_none(),
            (
                Value::Array(a) | Value::Set(a) | Value::Tuple(a),
                Value::Array(b) | Value::Set(b) | Value::Tuple(b),
            ) => {
                a.len() == b.len() && {
                    let pairs = a.iter().zip(b).map(|(a, b)| self.equal(a, b));
                    all(pairs)?
                }
            }
            (Value::Struct(a), Value::Struct(b)) => {
                a.len() == b.len() && {
                    let pairs = b.iter().map(|(name, b)| match a.get(name) {
                        Some(a) => self.equal(a, b),
                        None => Ok(false),
                    });
                    all(pairs)?
                }
            }
            (Value::Map(a), Value::Map(b)) => {
                a.len() == b.len() && {
                    let entries = b.iter().map(|(key, b)| {
                        for (name, a) in a {
                            if self.equal(name, key)? {
                                return self.equal(a, b);
                            }
                        }
                        Ok(false)
                    });
                    all(entries)?
                }
            }
            (
                Value::Enum { variant, data },
                Value::Enum {
                    variant: other,
                    data: b,
                },
            ) => variant == other && self.same_inside(data.as_deref(), b.as_deref())?,
            (Value::Option(a), Value::Option(b)) => self.same_inside(a.as_deref(), b.as_deref())?,
            _ => false,
        })
    }

    fn same_inside(&self, a: Option<&Value>, b: Option<&Value>) -> DynamicResult<bool> {
        match (a, b) {
            (Some(a), Some(b)) => self.equal(a, b),
            (a, b) => Ok(a.is_none() && b.is_none()),
        }
    }
}

fn all(results: impl Iterator<Item = DynamicResult<bool>>) -> DynamicResult<bool> {
    for result in results {
        if !result? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn same_number(a: &NumberValue, b: &NumberValue) -> bool {
    match (a.to_integer::<u128>(), b.to_integer::<u128>()) {
        (Some(a), Some(b)) => return a == b,
        (None, None) => {}
        _ => return false,
    }
    match (a.to_integer::<i128>(), b.to_integer::<i128>()) {
        (Some(a), Some(b)) => a == b,
        (None, None) => a.as_f64() == b.as_f64(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_the_same_by_what_they_count() {
        let (u, i, f) = (
            NumberValue::Unsigned,
            NumberValue::Signed,
            NumberValue::Float,
        );
        for (a, b, same) in [
            (u(2), i(2), true),
            (u(2), f(2.0), true),
            (i(-2), f(-2.0), true),
            (f(0.5), f(0.5), true),
            (f(-0.0), u(0), true),
            (i(-1), u(u128::MAX), false),
            (f(0.5), u(0), false),
            (u((1 << 53) + 1), f(9_007_199_254_740_992.0), false),
            (f(f64::NAN), f(f64::NAN), false),
        ] {
            assert_eq!(same_number(&a, &b), same, "{a:?} {b:?}");
            assert_eq!(same_number(&b, &a), same, "{b:?} {a:?}");
        }
    }
}
