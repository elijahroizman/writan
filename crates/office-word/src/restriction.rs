//! What a document lets people do with it (`w:documentProtection` in its settings, Word's Restrict Editing).

use office_core::model::Document;
use office_core::xml::{ns, Element};
use serde::{Deserialize, Serialize};

use crate::{word, word_mut};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Restriction {
    ReadOnly,
    Comments,
    TrackedChanges,
    Forms,
}

impl Restriction {
    /// What a setting restricts, if anything. (Word goes by one that doesn't say whether it does, by [MS-OE376] 2.1.410.)
    fn of(el: &Element) -> Option<Restriction> {
        if el.attr_ns(ns::W, "enforcement").is_some_and(|v| matches!(v, "0" | "false" | "off")) {
            return None;
        }
        Some(match el.attr_ns(ns::W, "edit")? {
            "readOnly" => Restriction::ReadOnly,
            "comments" => Restriction::Comments,
            "trackedChanges" => Restriction::TrackedChanges,
            "forms" => Restriction::Forms,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Restriction::ReadOnly => "readOnly",
            Restriction::Comments => "comments",
            Restriction::TrackedChanges => "trackedChanges",
            Restriction::Forms => "forms",
        }
    }
}

/// What the document restricts now.
pub fn restriction(doc: &Document) -> Option<Restriction> {
    word(doc)?.protection.as_ref().and_then(Restriction::of)
}

/// The setting itself, which has the password's hash.
pub fn protection(doc: &Document) -> Option<&Element> {
    word(doc)?.protection.as_ref()
}

pub(crate) fn set_protection(doc: &mut Document, to: Option<Element>) {
    let w = word_mut(doc);
    w.protection = to;
    w.protection_changed = true;
}
