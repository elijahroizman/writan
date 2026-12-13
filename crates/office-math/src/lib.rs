//! Math for Writan's documents: TeX and Office Math (OMML) read into one tree ([`node`]), laid
//! out with an OpenType MATH font ([`layout`]) and drawn as outlines ([`render`]). Word, slides,
//! Markdown and the equation editor all draw equations through it, so they look the same on
//! screen and in exported PDFs.
//!
//! The font arrives from the app (see [`set_font`]): it is about 700 KB, so it's fetched only
//! once a document has an equation. Until then [`layout`] answers `None` and [`font_wanted`]
//! says the app should send it.

pub mod font;
pub mod layout;
pub mod mhchem;
pub mod node;
pub mod omml;
pub mod render;
pub mod symbols;
pub mod tex;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

pub use font::set_font;
pub use layout::{Layout, Prim};
pub use node::Math;
pub use omml::{Omml, OmmlTarget};

static WANTED: AtomicBool = AtomicBool::new(false);

/// Whether the math font has been given.
pub fn has_font() -> bool {
    font::font().is_some()
}

/// Whether something asked to lay out math before the font arrived. The app sends the font
/// when it sees this, then lays the document out again.
pub fn font_wanted() -> bool {
    WANTED.load(Ordering::Relaxed) && !has_font()
}

/// Lays out an equation at `size` pixels per em; `None` (and the font marked wanted) until the
/// font is given.
pub fn layout(math: &Math, size: f64) -> Option<Layout> {
    let l = layout::layout(math, size);
    if l.is_none() {
        WANTED.store(true, Ordering::Relaxed);
    }
    l
}

/// Laid-out equations by a key the caller makes from what the equation is and its size, so a
/// page drawn again doesn't lay its equations out again. Bounded: when full it starts over.
const MAX_CACHED: usize = 512;

thread_local! {
    static CACHE: RefCell<HashMap<u64, Rc<Layout>>> = RefCell::new(HashMap::new());
}

/// The layout cached under `key`, or `make`'s, cached if it gives one.
pub fn cached(key: u64, make: impl FnOnce() -> Option<Layout>) -> Option<Rc<Layout>> {
    if let Some(l) = CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return Some(l);
    }
    let l = Rc::new(make()?);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= MAX_CACHED {
            c.clear();
        }
        c.insert(key, l.clone());
    });
    Some(l)
}

/// Forgets every cached layout (a document closed).
pub fn clear_cache() {
    CACHE.with(|c| c.borrow_mut().clear());
}

/// TeX to Office Math for Word or a slide, at `font_size_pt` in `color` (`0xRRGGBB`).
pub fn tex_to_omml(src: &str, display: bool, font_size_pt: f64, color: u32, target: OmmlTarget) -> Result<Omml, String> {
    if src.trim().is_empty() {
        return Err("Enter a LaTeX expression.".into());
    }
    let math = tex::parse(src, display)?;
    Ok(omml::write(&math, target, font_size_pt.clamp(6.0, 144.0), color))
}

/// A hash of an OMML element's content, for [`cached`] keys.
pub fn hash_element(el: &office_core::xml::Element, seed: u64) -> u64 {
    use std::hash::{Hash, Hasher};
    fn walk(el: &office_core::xml::Element, h: &mut std::collections::hash_map::DefaultHasher) {
        el.local.as_str().hash(h);
        for a in &el.attrs {
            a.local.as_str().hash(h);
            a.value.hash(h);
        }
        for n in &el.children {
            match n {
                office_core::xml::Node::Element(c) => walk(c, h),
                office_core::xml::Node::Text(t) => t.hash(h),
                _ => {}
            }
        }
        0u8.hash(h);
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    seed.hash(&mut h);
    walk(el, &mut h);
    h.finish()
}
