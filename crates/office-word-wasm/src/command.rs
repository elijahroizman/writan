//! Reads a command from the page: `{ "cmd": "find", "query": … }`, its fields beside its name.
//!
//! serde reads that with `#[serde(tag = "cmd")]`, but then it compiles every command's fields a
//! second time, against a buffer of its own: 110 KB of the engine. So the enum derives serde's plain
//! way, a name with its fields, and this gives it the two.
//!
//! One thing differs: of a field given twice, the last counts, where serde refused the command. The
//! page writes commands with `JSON.stringify`, which can't give one twice.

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
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet};

    use serde::Deserialize;
    use serde_json::json;

    use super::*;
    use crate::{tagged, Cmd};

    /// Every command as the page sends it, with every field it can have. One that's missing here,
    /// or a field of one, fails `the_page_sends_every_command`.
    fn commands() -> Vec<Value> {
        vec![
            json!({ "cmd": "click", "page": 0, "x": 10.5, "y": 20, "extend": false, "count": 2 }),
            json!({ "cmd": "drag", "page": 1, "x": 10.5, "y": 20.25 }),
            json!({ "cmd": "move", "to": "lineStart", "extend": true }),
            json!({ "cmd": "selectAll" }),
            json!({ "cmd": "insertText", "text": "שלום 👋\n" }),
            json!({ "cmd": "backspace", "word": false }),
            json!({ "cmd": "delete", "word": true }),
            json!({ "cmd": "enter" }),
            json!({ "cmd": "lineBreak" }),
            json!({ "cmd": "pageBreak" }),
            json!({ "cmd": "tab", "shift": true }),
            json!({ "cmd": "toggle", "what": "bold" }),
            json!({ "cmd": "font", "family": "Calibri" }),
            json!({ "cmd": "size", "halfPoints": 24 }),
            json!({ "cmd": "color", "hex": "C00000" }),
            json!({ "cmd": "highlight", "name": "yellow" }),
            json!({ "cmd": "clearFormatting" }),
            json!({ "cmd": "align", "to": "center" }),
            json!({ "cmd": "direction", "rtl": true }),
            json!({ "cmd": "style", "id": "Heading1" }),
            json!({ "cmd": "lineSpacing", "value": 1.5 }),
            json!({ "cmd": "list", "kind": "bullet" }),
            json!({ "cmd": "indent", "delta": -1 }),
            json!({ "cmd": "indents", "set": { "left": 720, "right": null } }),
            json!({ "cmd": "undo" }),
            json!({ "cmd": "redo" }),
            json!({ "cmd": "beginGroup" }),
            json!({ "cmd": "endGroup" }),
            json!({ "cmd": "paste", "text": "a", "json": "[]" }),
            json!({ "cmd": "cut" }),
            json!({ "cmd": "copy" }),
            json!({ "cmd": "setLink", "url": "https://example.com" }),
            json!({ "cmd": "removeLink" }),
            json!({ "cmd": "find", "query": "a", "matchCase": true, "wholeWord": false }),
            json!({ "cmd": "selectMatch", "index": 3 }),
            json!({ "cmd": "replaceMatch", "index": 3, "text": "b" }),
            json!({ "cmd": "replaceAll", "text": "" }),
            json!({ "cmd": "goTo", "path": [4, 0, 1, 2] }),
            json!({ "cmd": "insertTable", "rows": 2, "cols": 3 }),
            json!({ "cmd": "table", "op": "fill", "color": "DDEBF7" }),
            json!({ "cmd": "imageSize", "widthEmu": 914400, "heightEmu": 457200 }),
            json!({ "cmd": "turnDrawing", "rot": 45.5 }),
            json!({ "cmd": "placeDrawing", "page": 1, "x": 120.5, "y": 40, "w": 200, "h": 80.25 }),
            json!({ "cmd": "nudgeDrawing", "dx": -1, "dy": 0 }),
            json!({ "cmd": "leaveTextBox" }),
            json!({ "cmd": "cropImage", "left": 0, "top": 1.5, "right": 0, "bottom": 10, "widthEmu": 914400, "heightEmu": 457200 }),
            json!({ "cmd": "resetImageSize" }),
            json!({ "cmd": "pageSetup", "widthTwips": 12240, "heightTwips": 15840, "landscape": false, "top": 1440, "bottom": 1440, "left": 1440, "right": 1440 }),
            json!({ "cmd": "insertNote", "kind": "footnote" }),
            json!({ "cmd": "updateFields" }),
            json!({ "cmd": "insertContents" }),
            json!({ "cmd": "updateContents", "block": 3, "pagesOnly": true }),
            json!({ "cmd": "removeContents", "block": 3 }),
            json!({ "cmd": "goToBookmark", "name": "_Toc200000001" }),
            json!({ "cmd": "editNote", "page": 0, "x": 300, "y": 900.5 }),
            json!({ "cmd": "editHeaderFooter", "page": 0, "which": "header" }),
            json!({ "cmd": "exitHeaderFooter" }),
            json!({ "cmd": "removeHeaderFooter" }),
            json!({ "cmd": "pageField", "field": "PAGE" }),
            json!({ "cmd": "markSaved" }),
            json!({ "cmd": "insertParagraphs", "container": [], "index": 2, "like": [1], "paras": [{ "text": "a", "style": "Heading1" }, { "text": "b" }] }),
            json!({ "cmd": "deleteBlocks", "container": [3, 0, 1], "from": 0, "to": 2 }),
            json!({ "cmd": "select", "anchor": [[0], 4], "focus": [[2, 0, 0, 0], 7] }),
            json!({ "cmd": "clearFind" }),
            json!({ "cmd": "setMarks", "set": "comments", "marks": [["0", [1], 0, 5], ["1", [2, 0, 0, 1], 3, 9]] }),
            json!({ "cmd": "patchMarks", "set": "spelling", "from": 1, "oldEnd": 2, "delta": -1, "removeIds": ["4"], "marks": [["5", [1], 0, 5]] }),
            json!({ "cmd": "resolveRevisions", "accept": true }),
            json!({ "cmd": "resolveRevision", "index": 0, "accept": false }),
            json!({ "cmd": "recordExternal", "payload": "{}" }),
            json!({ "cmd": "setTracking", "on": true }),
            json!({ "cmd": "showMarkup", "show": false }),
            json!({ "cmd": "setAuthor", "name": "Ada" }),
            json!({ "cmd": "selectRevision", "index": 1 }),
        ]
    }

    /// The names of an enum's variants and of a variant's fields, as the derive gives them.
    struct Names<'a> {
        variant: &'a str,
        found: &'a RefCell<Vec<&'static str>>,
    }

    impl<'de> Deserializer<'de> for Names<'_> {
        type Error = Error;

        fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Error> {
            Err(Error::custom("an enum"))
        }

        fn deserialize_enum<V: Visitor<'de>>(self, _: &str, variants: &'static [&'static str], visitor: V) -> Result<V::Value, Error> {
            if self.variant.is_empty() {
                self.found.borrow_mut().extend(variants);
                return Err(Error::custom("found"));
            }
            visitor.visit_enum(self)
        }

        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit
            unit_struct newtype_struct seq tuple tuple_struct map struct identifier ignored_any
        }
    }

    impl<'de> EnumAccess<'de> for Names<'_> {
        type Error = Error;
        type Variant = Self;

        fn variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<(S::Value, Self), Error> {
            Ok((seed.deserialize(Value::from(self.variant))?, self))
        }
    }

    impl<'de> VariantAccess<'de> for Names<'_> {
        type Error = Error;

        fn unit_variant(self) -> Result<(), Error> {
            Ok(())
        }

        fn struct_variant<V: Visitor<'de>>(self, fields: &'static [&'static str], _: V) -> Result<V::Value, Error> {
            self.found.borrow_mut().extend(fields);
            Err(Error::custom("found"))
        }

        fn newtype_variant_seed<S: DeserializeSeed<'de>>(self, _: S) -> Result<S::Value, Error> {
            panic!("{}'s fields have no names", self.variant)
        }

        fn tuple_variant<V: Visitor<'de>>(self, _: usize, _: V) -> Result<V::Value, Error> {
            panic!("{}'s fields have no names", self.variant)
        }
    }

    fn names(variant: &str) -> BTreeSet<&'static str> {
        let found = RefCell::new(Vec::new());
        let _ = Cmd::deserialize(Names { variant, found: &found });
        found.into_inner().into_iter().collect()
    }

    /// Reads a command both ways, which have to come to the same: the command, or the error.
    /// Returns whether it's one.
    fn both(command: &Value) -> bool {
        let json = command.to_string();
        // The same words, less where in the text it was, and how a list's right length is put.
        let said = |e: Error| {
            let e = e.to_string();
            let e = e.split(" at line ").next().unwrap();
            if e.starts_with("invalid length ") { e.split(',').next().unwrap() } else { e }.to_string()
        };
        let was = serde_json::from_str::<tagged::Cmd>(&json).map(|c| format!("{c:?}")).map_err(said);
        let now = read::<Cmd>(&json).map(|c| format!("{c:?}")).map_err(said);
        assert_eq!(now, was, "{json}");
        now.is_ok()
    }

    #[test]
    fn the_page_sends_every_command() {
        let mut sent = BTreeMap::new();
        for c in commands() {
            let mut fields: BTreeSet<String> = c.as_object().unwrap().keys().cloned().collect();
            fields.remove("cmd");
            assert!(sent.insert(c["cmd"].as_str().unwrap().to_string(), fields).is_none(), "twice: {c}");
        }
        assert_eq!(sent.keys().map(String::as_str).collect::<Vec<_>>(), names("").into_iter().collect::<Vec<_>>());
        for (name, fields) in &sent {
            assert_eq!(fields.iter().map(String::as_str).collect::<Vec<_>>(), names(name).into_iter().collect::<Vec<_>>(), "{name}");
        }
    }

    #[test]
    fn every_command_reads_as_it_did_with_a_tag() {
        let values = json!([
            null, true, false, 0, 1, -1, 7, 1.5, -0.0, 1e300, 4294967295u64, 4294967296u64, -2147483649i64, u64::MAX, "", "x", "1", "bold",
            "lineStart", "footnote", [], [0], [-1], [1.5], [[0], 1], [[0], 1, 2], ["0", [1], 0, 5], [["0", [1], 0, 5]], [["0", [1], 0]], ["a"],
            [{ "text": "a" }], [{ "style": "b" }], [{ "text": "a", "style": null, "more": 1 }], {}, { "left": 1 }, { "left": "1" }, { "more": 1 }
        ]);
        let mut read = 0;
        for c in commands() {
            assert!(both(&c), "the page sends {c}");
            let object = c.as_object().unwrap();
            let fields: Vec<&String> = object.keys().filter(|k| *k != "cmd").collect();
            // Every choice of which fields are there, and one nobody knows.
            for some in 0..1u32 << fields.len() {
                let mut some_of = c.clone();
                for (_, f) in fields.iter().enumerate().filter(|(i, _)| some & 1 << i == 0) {
                    some_of.as_object_mut().unwrap().remove(*f);
                }
                read += both(&some_of) as u32;
                some_of["unknown"] = json!({ "cmd": "undo" });
                read += both(&some_of) as u32;
            }
            // Anything in each of them, the rest as sent, and with nothing else.
            for f in fields {
                for v in values.as_array().unwrap() {
                    let mut other = c.clone();
                    other[f] = v.clone();
                    read += both(&other) as u32;
                    both(&json!({ "cmd": c["cmd"], f: v }));
                }
            }
        }
        assert!(read > 500, "most of these are errors: {read}");
        // Names that aren't a command's.
        for name in values.as_array().unwrap().iter().chain(&[json!("Undo"), json!("nope"), json!("comment")]) {
            assert!(!both(&json!({ "cmd": name, "text": "a" })), "{name}");
        }
        assert!(!both(&json!({ "text": "a" })));
        assert!(!both(&json!({})));
        // A field given twice: the last counts now (see the top).
        let twice = r#"{"cmd":"insertText","text":"a","text":"b"}"#;
        assert_eq!(format!("{:?}", super::read::<Cmd>(twice).unwrap()), r#"InsertText { text: "b" }"#);
        assert!(serde_json::from_str::<tagged::Cmd>(twice).is_err());
        // Not a command at all: both refuse, each in its own words.
        for json in ["", "{", "null", "1", "\"undo\"", "{} {}"] {
            assert!(super::read::<Cmd>(json).is_err() && serde_json::from_str::<tagged::Cmd>(json).is_err(), "{json}");
        }
    }
}
