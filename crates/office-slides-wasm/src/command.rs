//! Reads a command from the page: `{ "cmd": "find", "query": … }`, its fields beside its name.
//!
//! serde reads that with `#[serde(tag = "cmd")]`, but then it compiles every command's fields a
//! second time, against a buffer of its own: over 100 KB of the engine. So the enum derives
//! serde's plain way, a name with its fields, and this gives it the two.
//!
//! One thing differs: of a field given twice, the last counts, where serde refused the command.
//! The page writes commands with `JSON.stringify`, which can't give one twice.

use serde::de::{DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, Error as _, VariantAccess, Visitor};
use serde_json::{Error, Value};

/// Reads `json` as one of an enum's variants, named by its `cmd`. Fields it doesn't have are
/// left out of account.
#[inline(never)]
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
    use serde_json::json;

    use super::*;
    use crate::{tagged, Cmd};

    fn commands() -> Vec<Value> {
        vec![
            json!({ "cmd": "setActive", "index": 1 }),
            json!({ "cmd": "press", "x": 10.5, "y": 20.0, "additive": false }),
            json!({ "cmd": "selectFrames", "ids": [1, 2] }),
            json!({ "cmd": "selectIn", "x0": 0, "y0": 0, "x1": 100, "y1": 50, "additive": true }),
            json!({ "cmd": "moveFrames", "ids": [1], "dx": 5.5, "dy": -3.0 }),
            json!({ "cmd": "comment", "index": 0, "op": { "kind": "add", "text": "hi" } }),
            json!({ "cmd": "editChart", "id": 3, "edit": { "field": "title", "value": "Sales" } }),
            json!({ "cmd": "setBox", "id": 2, "x": 1, "y": 2, "w": 100, "h": 50, "rot": 15 }),
            json!({ "cmd": "flip", "horizontal": true }),
            json!({ "cmd": "crop", "id": 2, "left": 0.1, "top": 0.2, "right": 0.1, "bottom": 0.0, "x": 1, "y": 2, "w": 90, "h": 40 }),
            json!({ "cmd": "delete" }),
            json!({ "cmd": "duplicate" }),
            json!({ "cmd": "pasteFrames", "json": "{}" }),
            json!({ "cmd": "restack", "how": "front" }),
            json!({ "cmd": "align", "how": "left", "toSlide": true }),
            json!({ "cmd": "distribute", "horizontal": false }),
            json!({ "cmd": "group" }),
            json!({ "cmd": "ungroup" }),
            json!({ "cmd": "textStyle", "patch": { "bold": true, "fontSize": 24 } }),
            json!({ "cmd": "textColumns", "count": 2, "gap": 12.0 }),
            json!({ "cmd": "mergeCells" }),
            json!({ "cmd": "splitCell", "rows": 2, "cols": 3 }),
            json!({ "cmd": "cellFill", "fill": { "kind": "solid", "color": "#FF0000" } }),
            json!({ "cmd": "cellBorders", "sides": ["top"], "line": { "drawn": true, "color": "#000000" } }),
            json!({ "cmd": "copyFormat" }),
            json!({ "cmd": "paintFormat", "look": "{}", "elsewhere": false }),
            json!({ "cmd": "link", "id": 2, "url": "https://example.com" }),
            json!({ "cmd": "jump", "id": 2, "place": "next", "slide": 1 }),
            json!({ "cmd": "altText", "id": 2, "alt": { "text": "desc", "decorative": false } }),
            json!({ "cmd": "bullets", "kind": "bullet" }),
            json!({ "cmd": "insertClip", "clip": { "media": "m1" } }),
            json!({ "cmd": "playClip", "id": 4, "how": { "start": "click" } }),
            json!({ "cmd": "poster", "id": 4, "media": "m2" }),
            json!({ "cmd": "fill", "hex": "#112233" }),
            json!({ "cmd": "line", "hex": "#445566", "width": 2.0 }),
            json!({ "cmd": "looks", "patch": { "fill": { "kind": "none" } } }),
            json!({ "cmd": "insertTextBox" }),
            json!({ "cmd": "insertShape", "preset": "rect", "square": true, "ends": [false, true] }),
            json!({ "cmd": "lineEnd", "id": 3, "side": 0, "x": 10, "y": 20, "to": [2, 1] }),
            json!({ "cmd": "changeShape", "preset": "ellipse" }),
            json!({ "cmd": "adjust", "id": 3, "values": [["adj", 25000]] }),
            json!({ "cmd": "insertTable", "rows": 3, "cols": 4 }),
            json!({ "cmd": "insertChart", "kind": "bar", "grouping": "clustered" }),
            json!({ "cmd": "table", "op": "header", "value": "1" }),
            json!({ "cmd": "addSlide", "after": 0, "layout": "ppt/slideLayouts/slideLayout1.xml" }),
            json!({ "cmd": "addTemplate", "after": 0, "template": "title" }),
            json!({ "cmd": "duplicateSlides", "indexes": [0, 1] }),
            json!({ "cmd": "deleteSlides", "indexes": [1] }),
            json!({ "cmd": "moveSlide", "from": 0, "to": 1, "section": "s1" }),
            json!({ "cmd": "addSection", "index": 0, "name": "Intro" }),
            json!({ "cmd": "renameSection", "id": "s1", "name": "Part 1" }),
            json!({ "cmd": "moveSection", "id": "s1", "to": 1 }),
            json!({ "cmd": "removeSection", "id": "s1", "slides": false }),
            json!({ "cmd": "removeAllSections" }),
            json!({ "cmd": "toggleHidden", "indexes": [0] }),
            json!({ "cmd": "applyLayout", "layout": "ppt/slideLayouts/slideLayout2.xml" }),
            json!({ "cmd": "applyTheme", "name": "Facet" }),
            json!({ "cmd": "editDesigns" }),
            json!({ "cmd": "loadDesigns" }),
            json!({ "cmd": "renameDesign", "index": 1000000, "name": "Custom" }),
            json!({ "cmd": "insertPlaceholder", "kind": "body" }),
            json!({ "cmd": "addLayout", "index": 1000000, "copy": true }),
            json!({ "cmd": "copyMaster", "index": 1000000 }),
            json!({ "cmd": "deleteMaster", "index": 1000000 }),
            json!({ "cmd": "moveMaster", "index": 1000000, "to": 1 }),
            json!({ "cmd": "themeColor", "index": 0, "slot": "accent1", "hex": "#FF0000" }),
            json!({ "cmd": "themeFont", "index": 0, "which": "major", "name": "Inter" }),
            json!({ "cmd": "moveLayout", "index": 1000001, "to": 0 }),
            json!({ "cmd": "deleteLayout", "index": 1000001 }),
            json!({ "cmd": "background", "indexes": [0], "fill": { "kind": "solid", "color": "#FFFFFF" } }),
            json!({ "cmd": "masterShapes", "indexes": [0], "show": false }),
            json!({ "cmd": "notes", "index": 0, "text": "hello" }),
            json!({ "cmd": "slideSize", "width": 12192000, "height": 6858000, "fill": true }),
            json!({ "cmd": "footers", "indexes": [0], "show": { "footer": "hi", "date": null, "number": true } }),
            json!({ "cmd": "footersOnTitles", "on": true }),
            json!({ "cmd": "firstNumber", "number": 2 }),
            json!({ "cmd": "animate", "index": 0, "op": { "kind": "clear" } }),
            json!({ "cmd": "transition", "indexes": [0], "transition": { "kind": "fade", "durationMs": 500, "onClick": true } }),
            json!({ "cmd": "beginEdit", "id": 2, "x": 10.0, "y": 20.0 }),
            json!({ "cmd": "endEdit" }),
            json!({ "cmd": "textClick", "x": 10.0, "y": 20.0, "extend": false, "count": 1 }),
            json!({ "cmd": "textDrag", "x": 15.0, "y": 25.0 }),
            json!({ "cmd": "insertText", "text": "hello" }),
            json!({ "cmd": "backspace", "word": false }),
            json!({ "cmd": "deleteText", "word": true }),
            json!({ "cmd": "enter" }),
            json!({ "cmd": "lineBreak" }),
            json!({ "cmd": "tab", "shift": false }),
            json!({ "cmd": "selectAllText" }),
            json!({ "cmd": "moveCaret", "to": "right", "extend": false }),
            json!({ "cmd": "undo" }),
            json!({ "cmd": "redo" }),
            json!({ "cmd": "beginGroup" }),
            json!({ "cmd": "endGroup" }),
            json!({ "cmd": "markSaved" }),
            json!({ "cmd": "selectText", "id": 2, "anchor": [[0], 0], "focus": [[0], 5] }),
            json!({ "cmd": "replaceText", "id": 2, "anchor": [[0], 0], "focus": [[0], 5], "text": "world" }),
            json!({ "cmd": "find", "query": "hello" }),
            json!({ "cmd": "replaceMatch", "index": 0, "text": "hi" }),
            json!({ "cmd": "replaceAll", "text": "hi" }),
            json!({ "cmd": "listLevel", "by": 1 }),
            json!({ "cmd": "pickEquation", "id": 2, "x": 10.0, "y": 20.0 }),
            json!({ "cmd": "updateEquation", "was": "writan:latex:{}", "omml": "<m:oMath/>", "display": true }),
        ]
    }

    fn both(command: &Value) -> bool {
        let json = command.to_string();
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
    fn every_command_reads_as_it_did_with_a_tag() {
        for c in commands() {
            assert!(both(&c), "the page sends {c}");
            let mut with_unknown = c.clone();
            with_unknown["unknownField"] = json!({ "cmd": "undo" });
            assert!(both(&with_unknown), "unknown field on {c}");
        }
        for bad in [json!({}), json!({ "text": "a" }), json!({ "cmd": "nope" }), json!({ "cmd": 123 })] {
            assert!(!both(&bad), "{bad}");
        }
        let twice = r#"{"cmd":"insertText","text":"a","text":"b"}"#;
        assert_eq!(format!("{:?}", read::<Cmd>(twice).unwrap()), r#"InsertText { text: "b" }"#);
        assert!(serde_json::from_str::<tagged::Cmd>(twice).is_err());
        for json in ["", "{", "null", "1", "\"undo\"", "{} {}"] {
            assert!(read::<Cmd>(json).is_err() && serde_json::from_str::<tagged::Cmd>(json).is_err(), "{json}");
        }
    }
}
