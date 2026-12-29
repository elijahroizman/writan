//! Reads a command from the page: `{ "cmd": "find", "query": … }`, its fields beside its name.
//!
//! serde reads that with `#[serde(tag = "cmd")]`, but then it compiles every command's fields a
//! second time against its internal `Content` buffer. Deriving serde's plain externally-tagged
//! representation and supplying the tag from `"cmd"` avoids that codegen bloat.

use serde::de::{DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, Error as _, VariantAccess, Visitor};
use serde_json::{Error, Value};

/// Reads `json` as one of an enum's variants, named by its `cmd` field.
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

    fn newtype_variant_seed<S: DeserializeSeed<'de>>(self, _: S) -> Result<S::Value, Error> {
        Err(Error::custom("a command's fields need names"))
    }

    fn tuple_variant<V: Visitor<'de>>(self, _: usize, _: V) -> Result<V::Value, Error> {
        Err(Error::custom("a command's fields need names"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cmd;

    #[test]
    fn reads_unit_and_struct_commands() {
        assert!(matches!(read::<Cmd>(r#"{"cmd":"undo"}"#), Ok(Cmd::Undo)));
        assert!(matches!(read::<Cmd>(r#"{"cmd":"redo"}"#), Ok(Cmd::Redo)));
        assert!(matches!(read::<Cmd>(r#"{"cmd":"addSheet"}"#), Ok(Cmd::AddSheet)));
        assert!(matches!(
            read::<Cmd>(r#"{"cmd":"select","sheet":0,"anchor":[1,2],"focus":[3,4]}"#),
            Ok(Cmd::Select { sheet: 0, anchor: (1, 2), focus: (3, 4) })
        ));
        assert!(matches!(
            read::<Cmd>(r#"{"cmd":"input","sheet":0,"row":1,"col":2,"text":"hi","inPlace":true}"#),
            Ok(Cmd::Input { sheet: 0, row: 1, col: 2, text, in_place: Some(true) }) if text == "hi"
        ));
        assert!(matches!(
            read::<Cmd>(r#"{"cmd":"find","query":"abc"}"#),
            Ok(Cmd::Find { query }) if query == "abc"
        ));
        assert!(matches!(
            read::<Cmd>(r#"{"cmd":"addChart","sheet":0,"range":{"r0":0,"c0":0,"r1":5,"c1":2},"kind":"column"}"#),
            Ok(Cmd::AddChart { sheet: 0, combine: false, .. })
        ));
        assert!(read::<Cmd>(r#"{"text":"missing cmd"}"#).is_err());
        assert!(read::<Cmd>(r#"{"cmd":"unknownCmd"}"#).is_err());
        assert!(read::<Cmd>("not json").is_err());
    }
}
