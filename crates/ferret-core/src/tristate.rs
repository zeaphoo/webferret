//! A three-state field: absent, present-and-null, present-with-a-value.
//!
//! The wire format has at least one field that genuinely distinguishes all three,
//! and the distinction carries meaning: `fetch.solve_method` is **absent** when
//! the failure was not an anti-bot challenge, **null** when a challenge blocked
//! the page (no rung of the ladder cleared it), and a method when one did.
//!
//! `Option<Option<T>>` cannot express this in serde. Its generated `Deserialize`
//! maps JSON `null` to the outer `None`, so `Some(None)` is unreachable from the
//! wire and "absent" and "null" collapse into the same value — losing exactly the
//! information the field exists to carry. Hence this type.
//!
//! ```
//! # use ferret_core::TriState;
//! // Absent must not be serialized at all.
//! assert!(TriState::<String>::Absent.is_absent());
//! // Present-null is a real value.
//! let null: TriState<String> = serde_json::from_str("null").unwrap();
//! assert_eq!(null, TriState::Present(None));
//! let value: TriState<String> = serde_json::from_str("\"ai_solve\"").unwrap();
//! assert_eq!(value, TriState::Present(Some("ai_solve".into())));
//! ```

use std::fmt;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Absent / present-null / present-value.
///
/// The `Default` is [`TriState::Absent`], which is what `#[serde(default)]` needs
/// for a missing key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TriState<T> {
    /// The key is not in the object. Serialized as nothing.
    #[default]
    Absent,
    /// The key is in the object and its value is `null`.
    Present(Option<T>),
}

impl<T> TriState<T> {
    pub const fn is_absent(&self) -> bool {
        matches!(self, TriState::Absent)
    }

    /// The value, if the key was present and non-null.
    pub fn value(&self) -> Option<&T> {
        match self {
            TriState::Absent => None,
            TriState::Present(v) => v.as_ref(),
        }
    }

    /// True when the key was in the object, whatever it held.
    pub const fn is_present(&self) -> bool {
        matches!(self, TriState::Present(_))
    }
}

impl<T> From<Option<T>> for TriState<T> {
    fn from(v: Option<T>) -> Self {
        TriState::Present(v)
    }
}

impl<T: Serialize> Serialize for TriState<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            // Reached only if a caller forgets `skip_serializing_if`. Failing loudly
            // beats emitting `null` where the wire requires a missing key.
            TriState::Absent => Err(serde::ser::Error::custom(
                "TriState::Absent cannot be serialized; use \
                 #[serde(default, skip_serializing_if = \"TriState::is_absent\")]",
            )),
            TriState::Present(v) => v.serialize(s),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for TriState<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // `Option<T>` maps `null` to `None` and a value to `Some`, which is exactly
        // the "present" half. The "absent" half comes from `#[serde(default)]` on
        // the field, because a missing key never reaches this function.
        Option::<T>::deserialize(d).map(TriState::Present)
    }
}

impl<T: JsonSchema> JsonSchema for TriState<T> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        format!("TriState_{}", T::schema_name()).into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        // On the wire a present value is either null or T; a missing key is the
        // caller's `#[serde(default)]` concern, not the schema's.
        Option::<T>::json_schema(generator)
    }
}

impl<T: fmt::Display> fmt::Display for TriState<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TriState::Absent => f.write_str("<absent>"),
            TriState::Present(None) => f.write_str("null"),
            TriState::Present(Some(v)) => v.fmt(f),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct Holder {
        #[serde(default, skip_serializing_if = "TriState::is_absent")]
        field: TriState<String>,
    }

    fn round(raw: &str) -> String {
        let h: Holder = serde_json::from_str(raw).unwrap();
        serde_json::to_string(&h).unwrap()
    }

    #[test]
    fn absent_stays_absent() {
        assert_eq!(round("{}"), "{}");
    }

    #[test]
    fn null_stays_null() {
        assert_eq!(round(r#"{"field":null}"#), r#"{"field":null}"#);
    }

    #[test]
    fn value_stays_value() {
        assert_eq!(round(r#"{"field":"ai_solve"}"#), r#"{"field":"ai_solve"}"#);
    }

    /// The whole reason this type exists: absent and null must not collapse.
    #[test]
    fn absent_and_null_are_distinguishable() {
        let absent: Holder = serde_json::from_str("{}").unwrap();
        let null: Holder = serde_json::from_str(r#"{"field":null}"#).unwrap();

        assert!(absent.field.is_absent());
        assert!(null.field.is_present());
        assert_ne!(absent.field, null.field);
    }

    #[test]
    fn serializing_absent_without_skip_is_an_error() {
        let err = serde_json::to_string(&TriState::<String>::Absent);
        assert!(err.is_err(), "absent must not silently serialize as null");
    }
}
