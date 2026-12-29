//! Reads a command from the page: `{ "cmd": "find", "query": … }`, its fields beside its name.
//!
//! serde reads that with `#[serde(tag = "cmd")]`, but then it compiles every command's fields a
//! second time, against a buffer of its own: 110 KB of the engine. So the enum derives serde's
//! plain way, a name with its fields, and this gives it the two.
//!
//! One thing differs: of a field given twice, the last counts, where serde refused the command.
//! The page writes commands with `JSON.stringify`, which can't give one twice.

use serde::de::{DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, Error as _, VariantAccess, Visitor};
use serde_json::{Error, Value};

/// Reads `json` as one of an enum's variants, named by its `cmd`. Fields it doesn't have are
/// left out of account.
pub fn read<T: DeserializeOwned>(json: &str) -> Result<T, Error> {
    let mut fields: Value = serde_json::from_str(json)?;
    let name = fields.get_mut("cmd").ok_or_else(|| Error::missing_field("cmd"))?.take();
    T::deserialize(Command { name, fields })
}

struct Command {
    name: Value,
    fields: Value,
}

impl<'de> Deserializer<'de> for Command {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_enum(self)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit
        unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier ignored_any
    }
}

impl<'de> EnumAccess<'de> for Command {
    type Error = Error;
    type Variant = Fields;

    fn variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<(S::Value, Fields), Error> {
        Ok((seed.deserialize(self.name)?, Fields(self.fields)))
    }
}

struct Fields(Value);

impl<'de> VariantAccess<'de> for Fields {
    type Error = Error;

    fn unit_variant(self) -> Result<(), Error> {
        Ok(())
    }

    fn struct_variant<V: Visitor<'de>>(self, fields: &'static [&'static str], visitor: V) -> Result<V::Value, Error> {
        self.0.deserialize_struct("", fields, visitor)
    }

    // A command's fields have names.
    fn newtype_variant_seed<S: DeserializeSeed<'de>>(self, _: S) -> Result<S::Value, Error> {
        Err(self.unnamed())
    }

    fn tuple_variant<V: Visitor<'de>>(self, _: usize, _: V) -> Result<V::Value, Error> {
        Err(self.unnamed())
    }
}

impl Fields {
    fn unnamed(&self) -> Error {
        Error::custom("a command's fields need names")
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use serde_json::json;

    use super::*;

    #[derive(Debug, PartialEq, Deserialize)]
    #[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
    enum SampleCmd {
        Undo,
        InsertText {
            text: String,
        },
        Find {
            query: String,
            #[serde(default)]
            match_case: bool,
            #[serde(default)]
            limit: Option<u32>,
        },
    }

    #[derive(Debug, PartialEq, Deserialize)]
    #[serde(tag = "cmd", rename_all = "camelCase", rename_all_fields = "camelCase")]
    enum TaggedSampleCmd {
        Undo,
        InsertText {
            text: String,
        },
        Find {
            query: String,
            #[serde(default)]
            match_case: bool,
            #[serde(default)]
            limit: Option<u32>,
        },
    }

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    enum BadCmd {
        #[allow(dead_code)]
        Newtype(String),
        #[allow(dead_code)]
        Tuple(u32, u32),
    }

    #[test]
    fn reads_unit_and_struct_variants_matching_tagged_serde() {
        let cases = [
            json!({ "cmd": "undo" }),
            json!({ "cmd": "undo", "ignored": 123 }),
            json!({ "cmd": "insertText", "text": "hello 👋" }),
            json!({ "cmd": "find", "query": "abc" }),
            json!({ "cmd": "find", "query": "abc", "matchCase": true, "limit": 10, "extra": { "nested": 1 } }),
            json!({ "cmd": "find", "query": "abc", "limit": null }),
        ];
        for case in cases {
            let text = case.to_string();
            let plain = read::<SampleCmd>(&text).unwrap();
            let tagged = serde_json::from_str::<TaggedSampleCmd>(&text).unwrap();
            assert_eq!(format!("{plain:?}"), format!("{tagged:?}"), "{text}");
        }
    }

    #[test]
    fn rejects_missing_or_invalid_cmd_and_bad_fields() {
        for bad in [
            "",
            "{",
            "null",
            "1",
            "\"undo\"",
            "{}",
            r#"{"text":"a"}"#,
            r#"{"cmd":123}"#,
            r#"{"cmd":"unknown"}"#,
            r#"{"cmd":"insertText"}"#,
            r#"{"cmd":"insertText","text":42}"#,
            r#"{"cmd":"find","query":"a","matchCase":"yes"}"#,
        ] {
            assert!(read::<SampleCmd>(bad).is_err(), "{bad}");
            assert!(serde_json::from_str::<TaggedSampleCmd>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn duplicate_field_uses_last_value() {
        let twice = r#"{"cmd":"insertText","text":"first","text":"second"}"#;
        assert_eq!(read::<SampleCmd>(twice).unwrap(), SampleCmd::InsertText { text: "second".into() });
    }

    #[test]
    fn rejects_unnamed_variants() {
        for json in [r#"{"cmd":"newtype"}"#, r#"{"cmd":"tuple"}"#] {
            let err = read::<BadCmd>(json).unwrap_err().to_string();
            assert!(err.contains("a command's fields need names"), "{err}");
        }
    }
}
