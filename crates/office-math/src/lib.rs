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

/// Laid-out equations and rendered SVG path lists by caller key, so repeated paints, scrolls and
/// duplicate equations skip parsing, layout and outline formatting. Bounded: when full it starts
/// over, and [`clear_cache`] drops every entry when a document closes.
const MAX_CACHED: usize = 512;

pub type CachedPaths = Rc<[(Option<u32>, String)]>;

#[derive(Default)]
struct Caches {
    layouts: HashMap<u64, Rc<Layout>>,
    paths: HashMap<(u64, u64), CachedPaths>,
}

thread_local! {
    static CACHE: RefCell<Caches> = RefCell::new(Caches::default());
}

/// The layout cached under `key`, or `make`'s, cached if it gives one.
pub fn cached(key: u64, make: impl FnOnce() -> Option<Layout>) -> Option<Rc<Layout>> {
    if let Some(l) = CACHE.with(|c| c.borrow().layouts.get(&key).cloned()) {
        return Some(l);
    }
    let l = Rc::new(make()?);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.layouts.len() >= MAX_CACHED {
            c.layouts.clear();
            c.paths.clear();
        }
        c.layouts.insert(key, l.clone());
    });
    Some(l)
}

/// The rendered SVG paths for `l` scaled by `k`, cached under `(key, k)`.
pub fn cached_paths(key: u64, k: f64, l: &Layout) -> CachedPaths {
    // Quantise the scale key to 1e-4 so tiny floating-point jitter still hits the cache.
    let sk = (k * 10_000.0).round().to_bits();
    if let Some(p) = CACHE.with(|c| c.borrow().paths.get(&(key, sk)).cloned()) {
        return p;
    }
    let p: CachedPaths = render::paths_scaled(l, k).into();
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.paths.len() >= MAX_CACHED {
            c.paths.clear();
        }
        c.paths.insert((key, sk), p.clone());
    });
    p
}

/// Forgets every cached layout and rendered path (a document closed).
pub fn clear_cache() {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.layouts.clear();
        c.paths.clear();
    });
    render::clear_glyph_paths();
}

/// TeX to Office Math for Word or a slide, at `font_size_pt` in `color` (`0xRRGGBB`).
pub fn tex_to_omml(src: &str, display: bool, font_size_pt: f64, color: u32, target: OmmlTarget) -> Result<Omml, String> {
    if src.trim().is_empty() {
        return Err("Enter a LaTeX expression.".into());
    }
    let math = tex::parse(src, display)?;
    Ok(omml::write(&math, target, font_size_pt.clamp(6.0, 144.0), color))
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

#[inline]
fn fnv_bytes(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

/// A fast 64-bit hash of `s` mixed with `seed`, for [`cached`] keys.
#[inline]
pub fn hash_str(s: &str, seed: u64) -> u64 {
    let h = fnv_bytes(FNV_OFFSET ^ seed, s.as_bytes());
    h ^ (h >> 33)
}

/// A hash of an OMML element's content, for [`cached`] keys.
#[cfg(feature = "omml-read")]
pub fn hash_element(el: &office_core::xml::Element, seed: u64) -> u64 {
    fn walk(el: &office_core::xml::Element, mut h: u64) -> u64 {
        h = fnv_bytes(h, el.local.as_str().as_bytes());
        h = fnv_bytes(h, &[1]);
        for a in &el.attrs {
            h = fnv_bytes(h, a.local.as_str().as_bytes());
            h = fnv_bytes(h, &[2]);
            h = fnv_bytes(h, a.value.as_bytes());
            h = fnv_bytes(h, &[3]);
        }
        for n in &el.children {
            match n {
                office_core::xml::Node::Element(c) => h = walk(c, h),
                office_core::xml::Node::Text(t) => {
                    h = fnv_bytes(h, &[4]);
                    h = fnv_bytes(h, t.as_bytes());
                }
                _ => {}
            }
        }
        fnv_bytes(h, &[0])
    }
    let h = walk(el, FNV_OFFSET ^ seed);
    h ^ (h >> 33)
}
