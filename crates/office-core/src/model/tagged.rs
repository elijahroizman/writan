//! Reading the enums written with their variant's name in a `type` field.
//!
//! serde's `#[serde(tag = "type")]` reads one through a buffer of its own, and compiles everything
//! inside it once more for that buffer: 89 KB of Word's engine, with the whole model below
//! [`Block`](super::Block). What's read here is JSON, so these buffer it as JSON, whose code is
//! there anyway. They're still written by `#[derive(Serialize)]`.
//!
//! An enum added to the model with `#[serde(tag = …)]` and a derived `Deserialize` brings all of it back.

use serde::de::{DeserializeOwned, Error};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// The variant's name and its other fields.
pub fn open<'de, D: Deserializer<'de>>(d: D) -> Result<(String, Value), D::Error> {
    let Value::Object(mut fields) = Value::deserialize(d)? else { return Err(D::Error::custom("expected an object")) };
    match fields.remove("type") {
        Some(Value::String(kind)) => Ok((kind, Value::Object(fields))),
        _ => Err(D::Error::missing_field("type")),
    }
}

/// What a variant holds, from its fields.
pub fn read<T: DeserializeOwned, E: Error>(fields: Value) -> Result<T, E> {
    T::deserialize(fields).map_err(E::custom)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::drawing::ColorBase;
    use crate::model::{wire, Block, BreakKind, Image, Inline, Origin, Paragraph, Run, Table};
    use crate::xml::{ns, Element};

    /// Every variant, as it's written, reads back as it was: from text and from a value.
    #[test]
    fn every_variant_reads_back_as_written() {
        let origin = Origin::new(Element::new(ns::W, "p"));
        let inlines = vec![
            Inline::Text(Run { text: "a".into(), origin: origin.clone(), ..Default::default() }),
            Inline::Break { kind: BreakKind::Page, origin: origin.clone() },
            Inline::Break { kind: BreakKind::Column, origin: Origin::default() },
            Inline::Image(Image {
                media: "m".into(),
                width: crate::units::Emu(1),
                height: crate::units::Emu(2),
                name: String::new(),
                description: None,
                decorative: false,
                origin: Origin::default(),
            }),
            Inline::Raw { xml: Element::new(ns::W, "r") },
        ];
        let paragraph = Block::Paragraph(Paragraph { content: inlines, origin, ..Default::default() });
        let raw = Block::Raw { xml: Element::new(ns::W, "sdt"), preview: vec![paragraph.clone()].into() };
        let blocks = vec![paragraph, Block::Table(Table::default()), raw];
        let written = |blocks: &Vec<Block>| wire::encode(&[], || serde_json::to_value(blocks).unwrap());
        let value = written(&blocks);
        let from_text: Vec<Block> = wire::decode(Vec::new(), || serde_json::from_str(&value.to_string()).unwrap());
        let from_value: Vec<Block> = wire::decode(Vec::new(), || serde_json::from_value(value.clone()).unwrap());
        assert_eq!(from_text, from_value);
        assert_eq!(written(&from_value), value);
        assert!(value[0]["content"][1]["origin"]["x"].is_string() && value[2]["preview"][0]["origin"]["x"].is_string(), "{value}");

        for color in [
            json!({"type": "rgb", "value": "00FF00"}),
            json!({"type": "scheme", "name": "accent1"}),
            json!({"type": "system", "name": "windowText", "last": "FF0000"}),
            json!({"type": "system", "name": "windowText", "last": null}),
            json!({"type": "preset", "name": "red"}),
            json!({"type": "hsl", "hue": 1, "sat": 2, "lum": -3}),
            json!({"type": "scRgb", "r": 1, "g": 2, "b": 3}),
        ] {
            assert_eq!(serde_json::to_value(serde_json::from_value::<ColorBase>(color.clone()).unwrap()).unwrap(), color);
        }
    }
}
