//! Drawing that only some documents need. In the app its code is a WebAssembly file of its own,
//! loaded when a document that needs it opens, so starting Writan doesn't download it.
//!
//! `scripts/engine.mjs` splits the module after it's built: whatever can only be reached through
//! the functions below goes in the second file. Both share one memory, so nothing is copied
//! between them. Calling a function that hasn't loaded would end the document, so the only way in
//! is [`on_demand!`], which checks first.
//!
//! Only layout and drawing belong here. What a command, undo, a save or someone else's edit does
//! to the document must never depend on what has loaded: people editing together would end up with
//! different documents.

use std::cell::Cell;

use office_core::formats::diagram;
use office_core::model::{Block, Body, Document, Inline};
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item};
use office_engine::para::Ctx;

thread_local! {
    /// Whether the second file is here. Everywhere but in the app the code is all in one.
    static HERE: Cell<bool> = const { Cell::new(cfg!(not(target_arch = "wasm32"))) };
    static WANTED: Cell<bool> = const { Cell::new(false) };
}

/// The app has loaded the second file into this module.
pub fn arrived() {
    HERE.set(true);
    WANTED.set(false);
}

pub fn is_here() -> bool {
    HERE.get()
}

/// Whether something was drawn without the second file: the app then loads it, and lays the
/// document out again.
pub fn wanted() -> bool {
    WANTED.get()
}

fn here() -> bool {
    HERE.get() || {
        WANTED.set(true);
        false
    }
}

/// Functions whose code loads on demand. Each gives what follows `else` until it has.
macro_rules! on_demand {
    ($($(#[$doc:meta])* fn $name:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty, else $without:expr; $body:block)*) => {
        $($(#[$doc])* pub(super) fn $name($($arg: $ty),*) -> $ret {
            if here() { split::$name($($arg),*) } else { $without }
        })*
        /// `scripts/engine.mjs` knows these by this module's name.
        mod split {
            use super::*;
            $(#[inline(never)] pub(super) fn $name($($arg: $ty),*) -> $ret $body)*
        }
    };
}

on_demand! {
    /// The shapes of the SmartArt diagram `data`, which sits in `part`.
    fn diagram(doc: &Document, ctx: &mut Ctx, part: &str, data: &Element, size: (Emu, Emu), w: f64, h: f64) -> Vec<Item>, else placeholder(w, h);
    {
        office_slides::view::paint_diagram(doc, ctx, part, data, size, w, h)
    }
}

/// A quiet box where something is that isn't drawn, or not yet.
pub(super) fn placeholder(w: f64, h: f64) -> Vec<Item> {
    if w <= 4.0 || h <= 4.0 {
        return Vec::new();
    }
    vec![Item::Path {
        x: 0.0,
        y: 0.0,
        d: format!("M0 0H{0}V{1}H0Z", r(w), r(h)),
        fill: Some("rgba(127,127,127,0.06)".into()),
        stroke: Some("rgba(127,127,127,0.35)".into()),
        sw: 1.0,
        dash: "dash",
        ink: false,
    }]
}

/// Whether `doc` shows anything drawn from here, so the app can load it before the first layout.
/// It may say yes to a document that turns out not to.
pub fn needed(doc: &Document) -> bool {
    let body = match &doc.body {
        Body::Flow { blocks } => any(blocks),
        _ => false,
    };
    body || crate::word(doc).is_some_and(|w| w.headers.iter().any(|s| any(&s.blocks)) || w.notes.iter().any(|n| any(&n.blocks)))
}

fn any(blocks: &[Block]) -> bool {
    blocks.iter().any(|b| match b {
        Block::Paragraph(p) => p.content.iter().any(|i| matches!(i, Inline::Raw { xml } if draws(xml))),
        Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).any(|c| any(&c.blocks)),
        Block::Raw { preview, .. } => any(preview),
    })
}

fn draws(el: &Element) -> bool {
    (el.is(ns::A, "graphicData") && diagram::is_diagram(el)) || el.elements().any(draws)
}

#[cfg(test)]
pub fn set_here(here: bool) {
    HERE.set(here);
    WANTED.set(false);
}
