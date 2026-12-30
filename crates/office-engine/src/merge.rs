//! Three-way merges, for two copies changing the same paragraph, slide or list at once (see
//! [`crate::collab`]). Each merge takes what both changes started from (`base`), what's there
//! now with the change that came first (`ours`), and the change that came second (`theirs`).
//! It returns `None` when both changed the same thing in different ways, unless `prefer` is
//! set: then `theirs` wins. Putting back a change that was lost uses `prefer`.
//!
//! Every copy runs the same merge on the same content, so they all get the same result.
//!
//! Content counts as the same only when its origins do too ([`same`]): a change kept only in the
//! markup the model doesn't read, such as a Word paragraph's list or a picture's crop, is a
//! change like any other.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use office_core::model::{Block, Inline, Origin, ParaProps, Paragraph, Run, RunProps};
use office_core::xml::{ns, Attr, Element, Node};
use serde::Serialize;

/// Takes out namespace declarations, which writing puts back where they're needed: markup that came
/// from another copy has them elsewhere than its own.
fn drop_declarations(e: &mut Element) {
    e.attrs.retain(|a| !a.is_ns_decl());
    e.elements_mut().for_each(drop_declarations);
}

/// An origin's markup, for comparing, without the Word paragraph ids each copy may give at a
/// different time (they aren't content).
fn origin_text(o: &Origin) -> Option<String> {
    o.get().map(|e| {
        let mut e = e.clone();
        e.remove_attr(ns::W14, "paraId");
        e.remove_attr(ns::W14, "textId");
        drop_declarations(&mut e);
        e.to_xml_string()
    })
}

/// `x` as a change sends it, origins and all (each in its place), for comparing: without the
/// hashes of what was read (`readAs`), which differ from copy to copy, or the Word paragraph
/// ids in origins (see [`origin_text`]).
fn sent<T: Serialize + ?Sized>(x: &T) -> serde_json::Value {
    fn clean(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(map) => {
                if map.get("readAs").is_some_and(|r| r.is_number() || r.is_null()) {
                    map.remove("readAs");
                }
                if let (1, Some(serde_json::Value::String(xml))) = (map.len(), map.get_mut("x")) {
                    if let Ok(e) = office_core::xml::parse_element(xml) {
                        *xml = origin_text(&Origin::new(e)).unwrap_or_default();
                    }
                }
                map.values_mut().for_each(clean);
            }
            serde_json::Value::Array(list) => list.iter_mut().for_each(clean),
            _ => {}
        }
    }
    let mut v = office_core::model::wire::encode(&[], || serde_json::to_value(x).unwrap_or_default());
    clean(&mut v);
    v
}

/// Whether two values are the same, origins included. The model's own equality leaves those out, and
/// takes markup it doesn't read for other markup when a copy sent it, with its namespaces declared.
pub fn same<T: Serialize + PartialEq + ?Sized>(a: &T, b: &T) -> bool {
    sent(a) == sent(b)
}

/// The value both sides end up with: the side that changed it, or `None` when both did,
/// differently.
pub fn pick<T: Serialize + PartialEq + Clone>(base: &T, ours: &T, theirs: &T, prefer: bool) -> Option<T> {
    if same(theirs, base) || same(theirs, ours) {
        Some(ours.clone())
    } else if same(ours, base) || prefer {
        Some(theirs.clone())
    } else {
        None
    }
}

/// Merges two lists of items that each have a key, such as a slide's frames by id: an item
/// changed on one side takes that side's version, `item` merges one changed on both, an item
/// added on either side is kept, and one deleted on a side is gone unless the other changed it.
/// The order is the side that reordered the items, with the other side's additions after the
/// item they followed there. Keys must be unique in each list.
pub fn keyed<T, K>(
    base: &[T],
    ours: &[T],
    theirs: &[T],
    key: impl Fn(&T) -> K,
    item: impl Fn(&T, &T, &T) -> Option<T>,
    prefer: bool,
) -> Option<Vec<T>>
where
    T: Clone + PartialEq + Serialize,
    K: Eq + Hash + Clone,
{
    fn index<'a, T, K: Eq + Hash>(list: &'a [T], key: &impl Fn(&T) -> K) -> Option<HashMap<K, &'a T>> {
        let mut map = HashMap::with_capacity(list.len());
        for t in list {
            if map.insert(key(t), t).is_some() {
                return None;
            }
        }
        Some(map)
    }
    let (b, o, t) = (index(base, &key)?, index(ours, &key)?, index(theirs, &key)?);

    // Each key's merged value, or `None` when it's gone.
    let mut merged: HashMap<K, Option<T>> = HashMap::new();
    let keys = base.iter().chain(ours).chain(theirs).map(&key);
    for k in keys {
        if merged.contains_key(&k) {
            continue;
        }
        let value = match (b.get(&k), o.get(&k), t.get(&k)) {
            (Some(b), Some(o), Some(t)) => Some(item(b, o, t)?),
            // Deleted on their side: gone, unless ours changed it.
            (Some(b), Some(o), None) if same(*o, *b) || prefer => None,
            (Some(_), Some(_), None) => return None,
            // Deleted on our side: gone, unless they changed it.
            (Some(b), None, Some(t)) => match (same(*t, *b), prefer) {
                (true, _) => None,
                (false, true) => Some((*t).clone()),
                (false, false) => return None,
            },
            (Some(_), None, None) => None,
            (None, Some(o), None) => Some((*o).clone()),
            (None, None, Some(t)) => Some((*t).clone()),
            // Added on both sides under the same key.
            (None, Some(o), Some(t)) if same(*o, *t) => Some((*o).clone()),
            (None, Some(_), Some(t)) if prefer => Some((*t).clone()),
            (None, Some(_), Some(_)) => return None,
            (None, None, None) => None,
        };
        merged.insert(k, value);
    }

    // The order of the items all three have, on each side.
    let common =
        |list: &[T]| -> Vec<K> { list.iter().map(&key).filter(|k| b.contains_key(k) && o.contains_key(k) && t.contains_key(k)).collect() };
    let (in_base, in_ours, in_theirs) = (common(base), common(ours), common(theirs));
    let theirs_moved = in_theirs != in_base;
    if theirs_moved && in_ours != in_base && in_ours != in_theirs && !prefer {
        return None;
    }
    let (first, second) = if theirs_moved { (theirs, ours) } else { (ours, theirs) };

    let mut out: Vec<K> = first.iter().map(&key).filter(|k| matches!(merged.get(k), Some(Some(_)))).collect();
    let mut placed: HashSet<K> = out.iter().cloned().collect();
    for (i, item) in second.iter().enumerate() {
        let k = key(item);
        if placed.contains(&k) || !matches!(merged.get(&k), Some(Some(_))) {
            continue;
        }
        // After the nearest item before it on its own side that's placed.
        let after = second[..i].iter().rev().map(&key).find(|p| placed.contains(p));
        let at = after.and_then(|p| out.iter().position(|x| *x == p)).map_or(0, |n| n + 1);
        out.insert(at, k.clone());
        placed.insert(k);
    }
    Some(out.into_iter().filter_map(|k| merged.remove(&k).flatten()).collect())
}

/// One character of a paragraph's text with its run and the run's origin markup, or an inline
/// that isn't text, for comparing paragraphs piece by piece.
#[derive(Clone, Copy)]
enum Atom<'a> {
    Char(char, &'a Run, &'a Option<String>),
    Other(&'a Inline),
}

impl PartialEq for Atom<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Atom::Char(a, r, x), Atom::Char(b, s, y)) => a == b && same_format(r, s) && x == y,
            (Atom::Other(a), Atom::Other(b)) => same(*a, *b),
            _ => false,
        }
    }
}

fn same_format(a: &Run, b: &Run) -> bool {
    a.props == b.props && a.link == b.link && a.tracked == b.tracked
}

/// Which side's inline an atom came from, and which of all there are on that side: atoms from one
/// inline go back into one run.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Ours(usize),
    Theirs(usize),
}

/// Each inline's origin markup, for [`atoms`].
fn run_origins(p: &Paragraph) -> Vec<Option<String>> {
    p.content.iter().map(|i| if let Inline::Text(r) = i { origin_text(&r.origin) } else { None }).collect()
}

fn atoms<'a>(p: &'a Paragraph, origins: &'a [Option<String>]) -> Vec<(Atom<'a>, usize)> {
    let mut out = Vec::new();
    for (i, inline) in p.content.iter().enumerate() {
        match inline {
            // An empty run has no atoms: an empty paragraph keeps its own (see `paragraph`).
            Inline::Text(r) => out.extend(r.text.chars().map(|c| (Atom::Char(c, r, &origins[i]), i))),
            other => out.push((Atom::Other(other), i)),
        }
    }
    out
}

/// Where a side changed the base's atoms: it replaced `base[from..to]` with its own
/// `side[from..from + len]`.
struct Hunk {
    from: usize,
    to: usize,
    len: usize,
}

fn hunk<T: PartialEq>(base: &[(T, usize)], side: &[(T, usize)]) -> Hunk {
    let prefix = base.iter().zip(side).take_while(|(a, b)| a.0 == b.0).count();
    let rest = base.len().min(side.len()) - prefix;
    let suffix = base.iter().rev().zip(side.iter().rev()).take(rest).take_while(|(a, b)| a.0 == b.0).count();
    Hunk { from: prefix, to: base.len() - suffix, len: side.len() - suffix - prefix }
}

/// Which letters one side took out can't always be told from what it left: "the sat" of "the cat sat" is without
/// "cat " or without " cat", and a [`hunk`] is the last it can be. Two that can have been beside each other were,
/// so that nothing of either is left. (Two that are the same took out the same: someone's double letter, say.)
fn put_beside<T: PartialEq>(base: &[(T, usize)], a: &mut Hunk, b: &mut Hunk) {
    if a.from == b.from && a.to == b.to {
        return;
    }
    let apart = |first: &Hunk, second: &Hunk| {
        let by = first.to.saturating_sub(second.from);
        (by <= first.from && (1..=by).all(|i| base[first.from - i].0 == base[first.to - i].0)).then_some(by)
    };
    // The way that takes less.
    let (hunk, by) = match (apart(a, b), apart(b, a)) {
        (Some(x), Some(y)) if y < x => (b, y),
        (Some(x), _) => (a, x),
        (None, Some(y)) => (b, y),
        (None, None) => return,
    };
    hunk.from -= by;
    hunk.to -= by;
}

/// Whether the change from `mid` to `after`, the paragraphs of one place, is more typing where the
/// one from `base` to `mid` was. Then the two as one merge with, or lose to, just what the first
/// would. After a paragraph was split, only typing in the new one is, before the text it took along.
pub fn carries_on(base: &[&Paragraph], mid: &[&Paragraph], after: &[&Paragraph]) -> bool {
    let alike = |a: &[&Paragraph], b: &[&Paragraph]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| unchanged(a, b));
    let Some(k) = mid.iter().zip(after).position(|(m, a)| !unchanged(m, a)) else { return false };
    if mid.len() != after.len() || !alike(&mid[k + 1..], &after[k + 1..]) || !same_shell(mid[k], after[k]) {
        return false;
    }
    // Only text: two pictures can each be small enough to share, and too big as one change.
    fn others(p: &Paragraph) -> impl Iterator<Item = &Inline> {
        p.content.iter().filter(|i| !matches!(i, Inline::Text(_)))
    }
    if !others(mid[k]).eq(others(after[k])) {
        return false;
    }
    if base.len() == mid.len() {
        alike(&base[..k], &mid[..k]) && alike(&base[k + 1..], &mid[k + 1..]) && types_on(base[k], mid[k], after[k])
    } else {
        base.len() + 1 == mid.len()
            && k > 0
            && alike(&base[..k - 1], &mid[..k - 1])
            && alike(&base[k..], &mid[k + 1..])
            && types_before(base[k - 1], mid[k - 1], mid[k], after[k])
    }
}

/// [`same`] for two paragraphs, without comparing markup they share.
fn unchanged(a: &Paragraph, b: &Paragraph) -> bool {
    let ids = |p: &Paragraph| {
        let runs = p.content.iter().map(|i| if let Inline::Text(r) = i { Some(r.origin.id()) } else { None });
        runs.collect::<Option<Vec<_>>>().map(|runs| (p.origin.id(), runs))
    };
    a == b && (ids(a).is_some_and(|a| ids(b) == Some(a)) || same(a, b))
}

/// Whether two paragraphs differ in their text only.
fn same_shell(a: &Paragraph, b: &Paragraph) -> bool {
    let origins = a.origin.id() == b.origin.id() || origin_text(&a.origin) == origin_text(&b.origin);
    origins && same(&a.props, &b.props) && same(&a.mark, &b.mark)
}

/// Whether the changes from `base` to `mid` and on to `after` are, as one, where the first was: what
/// they replace of `base` is within what it replaced, and nothing at the same place when it only put
/// text in. The place is where [`paragraph`] sees it, which can move as more is typed: `ab` before
/// `abb` reads as put in between the two last letters. And the second has to be where the first was: `81` typed
/// before `8`, and `18` after it, read as one that was typed before it.
fn types_on(base: &Paragraph, mid: &Paragraph, after: &Paragraph) -> bool {
    let (bk, mk, ak) = (run_origins(base), run_origins(mid), run_origins(after));
    let (b, m, a) = (atoms(base, &bk), atoms(mid, &mk), atoms(after, &ak));
    let (first, both, second) = (hunk(&b, &m), hunk(&b, &a), hunk(&m, &a));
    let there = second.from >= first.from && second.to <= first.from + first.len;
    same_shell(base, mid) && both.from >= first.from && both.to <= first.to && there
}

/// Whether the change from `tail` to `after` leaves alone the text `tail` took along when `was` was
/// split into `head` and it.
fn types_before(was: &Paragraph, head: &Paragraph, tail: &Paragraph, after: &Paragraph) -> bool {
    let (wk, hk, tk, ak) = (run_origins(was), run_origins(head), run_origins(tail), run_origins(after));
    let (w, t) = (atoms(was, &wk), atoms(tail, &tk));
    let stayed = w.iter().zip(&atoms(head, &hk)).take_while(|(a, b)| a.0 == b.0).count();
    let along = w[stayed..].iter().rev().zip(t.iter().rev()).take_while(|(a, b)| a.0 == b.0).count();
    hunk(&t, &atoms(after, &ak)).to <= t.len() - along
}

/// Merges two changes to one paragraph's text: typing, deleting or formatting in different
/// places both count, and two insertions at the same place both go in, ours first. Changes
/// that overlap don't merge. Paragraph formatting merges as a whole, its markup (a Word list,
/// say) too.
pub fn paragraph(base: &Paragraph, ours: &Paragraph, theirs: &Paragraph) -> Option<Paragraph> {
    if let Some([base, ours, theirs]) = markup_merged([base, ours, theirs]) {
        return paragraph(&base, &ours, &theirs);
    }
    let (props, mark, origin) = shell(base, ours, theirs)?;
    let (bk, ok, tk) = (run_origins(base), run_origins(ours), run_origins(theirs));
    let (b, o, t) = (atoms(base, &bk), atoms(ours, &ok), atoms(theirs, &tk));
    let (oh, th) = (hunk(&b, &o), hunk(&b, &t));
    let theirs_changed = th.from != th.to || th.len != 0;
    let ours_changed = oh.from != oh.to || oh.len != 0;
    // Atoms of ours (`Ours`) and theirs (`Theirs`), in order.
    let mut out: Vec<(Atom, Source)> = Vec::with_capacity(o.len() + th.len);
    let ours_part = |r: std::ops::Range<usize>| o[r].iter().map(|&(a, i)| (a, Source::Ours(i)));
    let theirs_part = t[th.from..th.from + th.len].iter().map(|&(a, i)| (a, Source::Theirs(i)));
    if !theirs_changed {
        out.extend(ours_part(0..o.len()));
    } else if !ours_changed || oh.to <= th.from {
        // Ours first, or ours unchanged. Base positions from `oh.to` on are shifted in ours.
        let shift = |i: usize| if ours_changed && i >= oh.to { i - oh.to + oh.from + oh.len } else { i };
        out.extend(ours_part(0..shift(th.from)));
        out.extend(theirs_part);
        out.extend(ours_part(shift(th.to)..o.len()));
    } else if th.to <= oh.from {
        // Theirs first. Ours up to base position `oh.from` is where it was in the base.
        out.extend(ours_part(0..th.from));
        out.extend(theirs_part);
        out.extend(ours_part(th.to..o.len()));
    } else {
        return None;
    }
    let content = if out.is_empty() {
        ours.content.iter().filter(|i| matches!(i, Inline::Text(r) if r.text.is_empty())).cloned().collect()
    } else {
        build(&out, &ours.content.iter().collect::<Vec<_>>(), &theirs.content.iter().collect::<Vec<_>>())
    };
    Some(Paragraph { props, content, mark, origin })
}

/// What a paragraph is besides its text, with two changes to it merged.
type Shell = (ParaProps, Option<Box<RunProps>>, Origin);

fn shell(base: &Paragraph, ours: &Paragraph, theirs: &Paragraph) -> Option<Shell> {
    let props = pick(&base.props, &ours.props, &theirs.props, false)?;
    let mark = pick(&base.mark, &ours.mark, &theirs.mark, false)?;
    let (bo, oo, to) = (origin_text(&base.origin), origin_text(&ours.origin), origin_text(&theirs.origin));
    let origin = if to == bo || to == oo {
        ours.origin.clone()
    } else if oo == bo {
        theirs.origin.clone()
    } else {
        return None;
    };
    Some((props, mark, origin))
}

/// A piece of some blocks laid end to end.
#[derive(Clone, Copy)]
enum Part<'a> {
    /// Where the paragraph with this id starts.
    Start(&'a str),
    In(Atom<'a>),
    /// A table, or anything else that isn't a paragraph.
    Block(&'a Block),
}

impl PartialEq for Part<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Part::Start(a), Part::Start(b)) => a == b,
            (Part::In(a), Part::In(b)) => a == b,
            (Part::Block(a), Part::Block(b)) => same(*a, *b),
            _ => false,
        }
    }
}

/// Merges two changes to some neighboring blocks where one of them, or both, split or joined paragraphs,
/// or put in or took out whole blocks: as [`paragraph`] does, with where a paragraph starts as one more
/// letter in the text of them all. With `at_once`, what both take out counts
/// once: for undo it may be somewhere else instead. `id` is a paragraph's: the first half of one that's split keeps it, and so
/// does the first of two that are joined, with its formatting. `None` too for a paragraph that has none.
pub fn blocks(
    base: &[&Block],
    ours: &[&Block],
    theirs: &[&Block],
    id: fn(&Paragraph) -> Option<&str>,
    at_once: bool,
) -> Option<Vec<Block>> {
    let sides = [base, ours, theirs];
    let paras = sides.map(|b| b.iter().filter_map(|b| if let Block::Paragraph(p) = b { Some(p) } else { None }).collect::<Vec<_>>());
    let origins = paras.each_ref().map(|all| all.iter().map(|p| run_origins(p)).collect::<Vec<_>>());
    let inlines = paras.each_ref().map(|all| all.iter().flat_map(|p| &p.content).collect::<Vec<_>>());
    // Each part goes with which of its side's inlines it's in.
    let laid = |side: usize| -> Option<Vec<(Part, usize)>> {
        let (mut out, mut before) = (Vec::new(), 0);
        let mut all = paras[side].iter().zip(&origins[side]);
        for b in sides[side] {
            if !matches!(b, Block::Paragraph(_)) {
                out.push((Part::Block(b), 0));
                continue;
            }
            let (p, origins) = all.next()?;
            out.push((Part::Start(id(p)?), 0));
            out.extend(atoms(p, origins).into_iter().map(|(a, i)| (Part::In(a), before + i)));
            before += p.content.len();
        }
        Some(out)
    };
    let (b, o, t) = (laid(0)?, laid(1)?, laid(2)?);
    let (mut oh, mut th) = (hunk(&b, &o), hunk(&b, &t));
    if at_once && oh.len == 0 && th.len == 0 {
        put_beside(&b, &mut oh, &mut th);
    }
    let ours_part = |r: std::ops::Range<usize>| o[r].iter().map(|&(p, i)| (p, Source::Ours(i)));
    let theirs_part = |r: std::ops::Range<usize>| t[r].iter().map(|&(p, i)| (p, Source::Theirs(i)));
    let mut out: Vec<(Part, Source)> = Vec::with_capacity(o.len() + th.len);
    if oh.from == th.from && oh.to == oh.from && th.to == th.from {
        // Both put something in at one place.
        let (mine, their) = (&o[oh.from..oh.from + oh.len], &t[th.from..th.from + th.len]);
        let starts = |side: &[(Part, usize)]| side.iter().position(|(p, _)| !matches!(p, Part::In(_)));
        // How much of each goes first: the text before the first paragraph it starts belongs to the one that's
        // there, whichever came first. At the start of one with text it belongs to that text, which the other
        // moves down.
        let first = |p: Option<&(Part, usize)>| p.is_some_and(|(p, _)| !matches!(p, Part::In(_)));
        let at_start =
            first(oh.from.checked_sub(1).and_then(|i| b.get(i))) && b.get(oh.from).is_some_and(|(p, _)| matches!(p, Part::In(_)));
        let (m, k) = match (starts(mine), starts(their)) {
            (Some(_), None) if at_start => (mine.len(), 0),
            (None, Some(_)) if at_start => (0, their.len()),
            (Some(_), Some(_)) if at_start => (mine.len(), 0),
            (m, k) => (m.unwrap_or(mine.len()), k.unwrap_or(their.len())),
        };
        let at = oh.from;
        out.extend(ours_part(0..at + m));
        out.extend(theirs_part(at..at + th.len.min(k)));
        out.extend(ours_part(at + m..at + oh.len));
        out.extend(theirs_part(at + k..at + th.len));
        out.extend(ours_part(at + oh.len..o.len()));
    } else {
        let ours_changed = oh.from != oh.to || oh.len != 0;
        let theirs_changed = th.from != th.to || th.len != 0;
        let (from, to) = if !theirs_changed {
            (o.len(), o.len())
        } else if !ours_changed || oh.to <= th.from {
            // Ours first. Places in the base from `oh.to` on are further along in ours.
            let shift = |i: usize| if ours_changed && i >= oh.to { i - oh.to + oh.from + oh.len } else { i };
            (shift(th.from), shift(th.to))
        } else if th.to <= oh.from {
            (th.from, th.to)
        } else if at_once && oh.len == 0 && th.len == 0 {
            // Both took some of it out: what of theirs ours left goes too.
            (th.from.min(oh.from), oh.from + th.to.max(oh.to) - oh.to)
        } else {
            return None;
        };
        out.extend(ours_part(0..from));
        out.extend(theirs_part(th.from..th.from + th.len));
        out.extend(ours_part(to..o.len()));
    }
    // One took out the start of a paragraph that has text the other left or put there: then it stays.
    if matches!(out.first(), Some((Part::In(_), _))) {
        let start = o.first().filter(|(p, _)| matches!(p, Part::Start(_)))?;
        out.insert(0, (start.0, Source::Ours(0)));
    }
    assembled(&out, &paras, &inlines, id)
}

/// The blocks some [`Part`]s make: `paras` and `inlines` are those of the base, ours and theirs.
fn assembled(
    parts: &[(Part, Source)],
    paras: &[Vec<&Paragraph>; 3],
    inlines: &[Vec<&Inline>; 3],
    id: fn(&Paragraph) -> Option<&str>,
) -> Option<Vec<Block>> {
    let mut out = Vec::new();
    let mut placed = HashSet::new();
    let mut rest = parts;
    while let Some(((first, _), after)) = rest.split_first() {
        let end = after.iter().position(|(p, _)| !matches!(p, Part::In(_))).unwrap_or(after.len());
        rest = &after[end..];
        let start = match first {
            Part::Start(start) => *start,
            Part::Block(b) if end == 0 => {
                out.push((*b).clone());
                continue;
            }
            // Text that isn't in a paragraph any more.
            _ => return None,
        };
        // Both can't have it at two places, or have made it.
        if !placed.insert(start) {
            return None;
        }
        let find = |side: usize| paras[side].iter().copied().find(|p| id(p) == Some(start));
        let (was, ours, theirs) = (find(0), find(1), find(2));
        let one = ours.or(theirs)?;
        let (props, mark, origin) = match (was, ours, theirs) {
            (Some(was), Some(ours), Some(theirs)) => shell(was, ours, theirs)?,
            (None, Some(_), Some(_)) => return None,
            _ => (one.props.clone(), one.mark.clone(), one.origin.clone()),
        };
        let text: Vec<(Atom, Source)> =
            after[..end].iter().filter_map(|&(p, s)| if let Part::In(a) = p { Some((a, s)) } else { None }).collect();
        let content = if text.is_empty() {
            one.content.iter().filter(|i| matches!(i, Inline::Text(r) if r.text.is_empty())).cloned().collect()
        } else {
            build(&text, &inlines[1], &inlines[2])
        };
        out.push(Block::Paragraph(Paragraph { props, content, mark, origin }));
    }
    Some(out)
}

/// Whether `now` says all that `base` does, with something put in at one place, such as the start of a new
/// paragraph.
pub fn put_in(base: &[&Block], now: &[&Block]) -> bool {
    let text = |all: &[&Block]| {
        let mut out = String::new();
        for b in all {
            let Block::Paragraph(p) = b else { return None };
            out.push('\n');
            out.push_str(&crate::text::flat(p).text);
        }
        Some(out)
    };
    let (Some(b), Some(n)) = (text(base), text(now)) else { return false };
    let same = b.bytes().zip(n.bytes()).take_while(|(a, b)| a == b).count();
    let end = b.bytes().rev().zip(n.bytes().rev()).take_while(|(a, b)| a == b).count();
    n.len() >= b.len() && same + end >= b.len()
}

/// The three with each piece of raw markup that changed on both sides as it is with both changes, such as a
/// text box that one side moved and the other typed in. `None` where there's nothing like that.
fn markup_merged(all: [&Paragraph; 3]) -> Option<[Paragraph; 3]> {
    fn raw(p: &Paragraph) -> impl Iterator<Item = (usize, &Element)> {
        p.content.iter().enumerate().filter_map(|(i, x)| if let Inline::Raw { xml } = x { Some((i, xml)) } else { None })
    }
    let count = raw(all[0]).count();
    if count == 0 || all.iter().any(|p| raw(p).count() != count) {
        return None;
    }
    let mut out: Option<[Paragraph; 3]> = None;
    for (((i, b), (j, o)), (k, t)) in raw(all[0]).zip(raw(all[1])).zip(raw(all[2])) {
        if b == o || b == t {
            continue;
        }
        let Some(merged) = markup(b, o, t, true).or_else(|| markup(b, o, t, false)) else { continue };
        let out = out.get_or_insert_with(|| all.map(Clone::clone));
        for (p, at) in out.iter_mut().zip([i, j, k]) {
            p.content[at] = Inline::Raw { xml: merged.clone() };
        }
    }
    out
}

/// [`same`] for two paragraphs, where the raw markup in them only has to be [`alike`].
pub fn same_paragraph(a: &Paragraph, b: &Paragraph) -> bool {
    let inline = |(a, b): (&Inline, &Inline)| match (a, b) {
        (Inline::Raw { xml: a }, Inline::Raw { xml: b }) => alike(a, b),
        _ => same(a, b),
    };
    same_shell(a, b) && a.content.len() == b.content.len() && a.content.iter().zip(&b.content).all(inline)
}

/// Whether two elements are the same but for the namespaces they declare, and whether they say to keep their
/// spaces: markup that was sent declares more than what's in the file, and merged text always says so ([`joined`]).
pub fn alike(a: &Element, b: &Element) -> bool {
    let inside = |(a, b): (&Node, &Node)| match (a, b) {
        (Node::Element(a), Node::Element(b)) => alike(a, b),
        _ => a == b,
    };
    a.local == b.local
        && a.ns == b.ns
        && alike_attrs(&a.attrs, &b.attrs)
        && a.children.len() == b.children.len()
        && a.children.iter().zip(&b.children).all(inside)
}

fn alike_attrs(a: &[Attr], b: &[Attr]) -> bool {
    let counts = |a: &&Attr| !a.is_ns_decl() && !(a.local == "space" && a.ns.as_deref() == Some(ns::XML));
    a.iter().filter(counts).eq(b.iter().filter(counts))
}

/// Whether text or paragraphs were put in `base` to make `now`, and nothing taken out.
fn typed(base: &Element, now: &Element) -> bool {
    // (Marking text deleted takes it out.)
    let stays = |b: &Piece, now: Option<&Piece>| now.is_some_and(|n| n.is_in("del") == b.is_in("del"));
    let more = |b: &[Piece], n: &[Piece]| n.len() > b.len() && kept(b, n).iter().zip(b).all(|(k, b)| stays(b, k.map(|k| &n[k])));
    if now.is(ns::W, "t") {
        let (b, n) = (base.text(), now.text());
        let mut rest = n.chars();
        return n.len() > b.len() && b.chars().all(|c| rest.any(|x| x == c));
    }
    if ["p", "hyperlink", "ins"].iter().any(|holder| now.is(ns::W, holder)) {
        return more(&pieces(base), &pieces(now));
    }
    let inside = |(b, n): (&Node, &Node)| matches!((b, n), (Node::Element(b), Node::Element(n)) if typed(b, n));
    [base, now].iter().all(|e| e.elements().any(|p| p.is(ns::W, "p"))) && more(&paragraphs(base), &paragraphs(now))
        || base.children.len() == now.children.len() && base.children.iter().zip(&now.children).any(inside)
}

/// Merges two changes to some markup that are in different parts of it. The same change on both sides counts
/// once, but with `twice`, the same text typed on both (and a paragraph
/// both made) is there twice.
fn markup(base: &Element, ours: &Element, theirs: &Element, twice: bool) -> Option<Element> {
    if alike(theirs, base) {
        return Some(ours.clone());
    }
    if alike(ours, base) {
        return Some(theirs.clone());
    }
    if alike(theirs, ours) {
        if !twice || !typed(base, ours) {
            return Some(ours.clone());
        }
        // Letter by letter, in what the paragraph is in.
        if ours.is(ns::W, "p") || ours.is(ns::W, "t") {
            return None;
        }
    }
    if [ours, theirs].iter().any(|e| e.local != base.local || e.ns != base.ns) {
        return None;
    }
    let attrs = if alike_attrs(&theirs.attrs, &base.attrs) || alike_attrs(&theirs.attrs, &ours.attrs) {
        ours.attrs.clone()
    } else if alike_attrs(&ours.attrs, &base.attrs) {
        theirs.attrs.clone()
    } else {
        return None;
    };
    let children = children_merged(&base.children, &ours.children, &theirs.children, twice).or_else(|| {
        // Both changed the same paragraph, or one split it.
        let all = [base, ours, theirs];
        if !all.iter().all(|e| e.elements().any(|p| p.is(ns::W, "p"))) {
            return None;
        }
        let pieces = all.map(paragraphs);
        Some(joined(&both(&pieces[0], &pieces[1], &pieces[2])?))
    })?;
    Some(Element { attrs, children, ..ours.clone() })
}

/// Merges two changes to the paragraphs of a drawing's text (`a:p`) as [`markup`] does those of Word, whose names they
/// go by meanwhile. What `first` typed where `second` did comes first, and so does how it made a letter look.
pub fn drawing_text(base: &Element, first: &Element, second: &Element) -> Option<Element> {
    fn named(e: &mut Element, from: &str, to: &Element) {
        if e.is(from, "t") {
            e.attrs.clear();
        }
        // (What's in the formatting keeps its name.)
        if ["p", "r"].iter().any(|holder| e.is(from, holder)) {
            e.elements_mut().filter(|c| ["r", "t", "pPr", "rPr"].contains(&c.local.as_str())).for_each(|c| named(c, from, to));
            // It ends a paragraph, whoever typed there.
            e.children.sort_by_key(|n| matches!(n, Node::Element(c) if c.local == "endParaRPr"));
        }
        (e.ns, e.prefix) = (to.ns.clone(), to.prefix.clone());
    }
    let all = |e: &Element, from: &str, to: &str| {
        let (mut e, to) = (e.clone(), Element::new(to, "p"));
        e.elements_mut().filter(|p| p.is(from, "p")).for_each(|p| named(p, from, &to));
        e
    };
    let [b, o, t] = [base, first, second].map(|e| all(e, ns::A, ns::W));
    let merged = markup(&b, &o, &t, true).or_else(|| markup(&b, &o, &t, false))?;
    Some(all(&merged, ns::W, ns::A))
}

fn children_merged<'a>(b: &'a [Node], o: &'a [Node], t: &'a [Node], twice: bool) -> Option<Vec<Node>> {
    if b.len() != o.len() || b.len() != t.len() {
        let whole = |side: &'a [Node]| side.iter().map(Piece::Whole).collect::<Vec<_>>();
        return Some(joined(&both(&whole(b), &whole(o), &whole(t))?));
    }
    let one = |((b, o), t): ((&Node, &Node), &Node)| match (b, o, t) {
        (Node::Element(b), Node::Element(o), Node::Element(t)) => markup(b, o, t, twice).map(Node::Element),
        _ if t == b || t == o => Some(o.clone()),
        _ if o == b => Some(t.clone()),
        _ => None,
    };
    b.iter().zip(o).zip(t).map(one).collect()
}

/// The most two lists are compared item by item, as the product of their lengths. Past it, all between the
/// first and the last change counts as replaced.
const MOST_COMPARED: usize = 1 << 20;

/// Where each of some pieces is in what they changed into, if it's still there. The same letter can be there
/// more than once, such as in a link and typed before it, or deleted and in what was put in instead. It's the
/// one that looks as it did, or else the one that keeps the most letters together that looked the same:
/// accepting or rejecting changes takes or leaves all of one.
fn kept(from: &[Piece], to: &[Piece]) -> Vec<Option<usize>> {
    let count = |all: &[Option<usize>]| all.iter().flatten().count();
    let any = lined_up(from, to, |a, b| a.same(b));
    let alike = lined_up(from, to, |a, b| a.same(b) && a.looks_like(b));
    if count(&alike) == count(&any) {
        return alike;
    }
    let accepted = lined_up(from, to, |a, b| a.same(b) && (b.is_in("del") || !a.is_in("del")));
    let rejected = lined_up(from, to, |a, b| a.same(b) && (b.is_in("ins") || !a.is_in("ins")));
    let splits = |all: &[Option<usize>]| {
        (1..from.len()).filter(|&i| all[i - 1].is_some() != all[i].is_some() && from[i - 1].looks_like(&from[i])).count()
    };
    let most = count(&any);
    [any, accepted, rejected].into_iter().filter(|all| count(all) == most).min_by_key(|all| splits(all)).unwrap_or_default()
}

/// The most of some pieces that are in others too, in order: where each is there.
fn lined_up(from: &[Piece], to: &[Piece], same: impl Fn(&Piece, &Piece) -> bool) -> Vec<Option<usize>> {
    let start = from.iter().zip(to).take_while(|(a, b)| same(a, b)).count();
    let rest = from.len().min(to.len()) - start;
    let end = from.iter().rev().zip(to.iter().rev()).take(rest).take_while(|(a, b)| same(a, b)).count();
    let (a, b) = (&from[start..from.len() - end], &to[start..to.len() - end]);
    let mut out: Vec<Option<usize>> = (0..start).map(Some).collect();
    if a.len() * b.len() <= MOST_COMPARED {
        // How long what they share is from each place in both on.
        let wide = b.len() + 1;
        let mut shared = vec![0u32; (a.len() + 1) * wide];
        for i in (0..a.len()).rev() {
            for k in (0..b.len()).rev() {
                let skip = shared[(i + 1) * wide + k].max(shared[i * wide + k + 1]);
                shared[i * wide + k] = if same(&a[i], &b[k]) { shared[(i + 1) * wide + k + 1] + 1 } else { skip };
            }
        }
        let mut k = 0;
        for i in 0..a.len() {
            while k < b.len() && !same(&a[i], &b[k]) && shared[i * wide + k + 1] > shared[(i + 1) * wide + k] {
                k += 1;
            }
            let here = k < b.len() && same(&a[i], &b[k]);
            out.push(here.then_some(start + k));
            k += here as usize;
        }
    }
    out.resize(from.len() - end, None);
    out.extend((to.len() - end..to.len()).map(Some));
    out
}

/// Some pieces with what each side put in, took out and formatted: `None` when both changed the same thing in
/// them that isn't text.
#[inline(never)]
fn both<'a>(base: &[Piece<'a>], ours: &[Piece<'a>], theirs: &[Piece<'a>]) -> Option<Vec<Piece<'a>>> {
    let sides = [(ours, kept(base, ours)), (theirs, kept(base, theirs))];
    let (mut out, mut at) = (Vec::new(), [0, 0]);
    // The elements each side put in since the last piece it kept.
    let mut put: [Vec<&str>; 2] = Default::default();
    for i in 0..=base.len() {
        // (What both put in the same place is in both, ours first.)
        for (n, (side, kept)) in sides.iter().enumerate() {
            let next = kept[i..].iter().flatten().next().copied().unwrap_or(side.len());
            put[n].extend(side[at[n]..next].iter().filter_map(|p| p.element()));
            out.extend_from_slice(&side[at[n]..next]);
            at[n] = next;
        }
        let was = base.get(i);
        let here = [0, 1].map(|n| sides[n].1.get(i).copied().flatten());
        // One changed what the other changed or took out, or both put in something there's only one of.
        let gone = here == [None, None] && was.is_some_and(|w| w.element().is_some());
        let again = |name: &&str| !matches!(*name, "p" | "r" | "tbl") && put[1].contains(name);
        if gone && put.iter().any(|p| !p.is_empty()) || put[0].iter().any(again) {
            return None;
        }
        let Some(was) = was else { break };
        if let [Some(o), Some(t)] = here {
            out.push(ours[o].with_look_of(was, &theirs[t])?);
        }
        for n in 0..2 {
            if let Some(k) = here[n] {
                at[n] = k + 1;
                put[n].clear();
            }
        }
    }
    Some(out)
}

/// What text in a run can be in, outermost first, as Word nests them (and [`Run`] has them).
const HOLDERS: [&str; 3] = ["hyperlink", "ins", "del"];

/// How a letter looks: its run's attributes and formatting, and the [`HOLDERS`] it's in. For the end of a
/// paragraph, the paragraph's attributes and settings.
#[derive(Clone, Copy)]
struct Look<'a> {
    attrs: &'a [Attr],
    props: Option<&'a Element>,
    within: [Option<&'a Element>; HOLDERS.len()],
}

impl Look<'_> {
    fn same(&self, other: &Self) -> bool {
        self.same_format(other) && self.within.iter().zip(other.within).all(|(a, b)| same_holder(*a, b))
    }

    fn same_format(&self, other: &Self) -> bool {
        alike_attrs(self.attrs, other.attrs)
            && self.props.zip(other.props).map_or(self.props.is_none() && other.props.is_none(), |(a, b)| alike(a, b))
    }
}

/// Whether two are the same link or tracked change, whatever is in them.
fn same_holder(a: Option<&Element>, b: Option<&Element>) -> bool {
    a.zip(b).map_or(a.is_none() && b.is_none(), |(a, b)| alike_attrs(&a.attrs, &b.attrs))
}

/// A letter in a paragraph's markup (or a tab or a break, with its element), or anything else in it.
#[derive(Clone, Copy)]
enum Piece<'a> {
    Letter(char, Option<&'a Element>, Look<'a>),
    Whole(&'a Node),
    /// The end of a paragraph, and something between two paragraphs.
    End(Look<'a>),
    Between(&'a Node),
}

impl<'a> Piece<'a> {
    /// Whether it's the same piece, however it looks.
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Piece::Letter(a, ..), Piece::Letter(b, ..)) => a == b,
            (Piece::End(..), Piece::End(..)) => true,
            (Piece::Whole(a), Piece::Whole(b)) | (Piece::Between(a), Piece::Between(b)) => match (a, b) {
                (Node::Element(a), Node::Element(b)) => alike(a, b),
                _ => a == b,
            },
            _ => false,
        }
    }

    /// Whether two that are the same look the same too.
    fn looks_like(&self, other: &Self) -> bool {
        match (self, other) {
            (Piece::Letter(.., a) | Piece::End(a), Piece::Letter(.., b) | Piece::End(b)) => a.same(b),
            _ => true,
        }
    }

    /// Our version of the piece `was`, with what they changed in how it looks: `None` when both put it in
    /// different links.
    fn with_look_of(mut self, was: &Self, theirs: &Self) -> Option<Self> {
        if let (Piece::Letter(.., o) | Piece::End(o), Piece::Letter(.., w) | Piece::End(w), Piece::Letter(.., t) | Piece::End(t)) =
            (&mut self, was, theirs)
        {
            if o.same_format(w) {
                (o.attrs, o.props) = (t.attrs, t.props);
            }
            for (i, ours) in o.within.iter_mut().enumerate() {
                let (was, theirs) = (w.within[i], t.within[i]);
                if same_holder(*ours, was) {
                    *ours = theirs;
                } else if HOLDERS[i] == "hyperlink" && !same_holder(theirs, was) && !same_holder(theirs, *ours) {
                    return None;
                }
            }
        }
        Some(self)
    }

    /// The element it's written as, when it's a tab or a break.
    fn mark(&self) -> Option<&'a Element> {
        if let Piece::Letter(_, mark, _) = self {
            *mark
        } else {
            None
        }
    }

    /// Whether it's a letter in one of the [`HOLDERS`].
    fn is_in(&self, holder: &str) -> bool {
        matches!(self, Piece::Letter(.., look) if look.within.iter().flatten().any(|e| e.local == *holder))
    }

    /// The name of the element it is, if it's one.
    fn element(&self) -> Option<&'a str> {
        match self {
            Piece::Whole(Node::Element(e)) | Piece::Between(Node::Element(e)) => Some(e.local.as_str()),
            _ => None,
        }
    }
}

/// The pieces of the paragraphs in some markup.
fn paragraphs(el: &Element) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    for node in &el.children {
        match node {
            Node::Element(p) if p.is(ns::W, "p") => {
                out.extend(pieces(p).into_iter().filter(|x| !matches!(x, Piece::Whole(Node::Element(e)) if e.is(ns::W, "pPr"))));
                out.push(Piece::End(Look { attrs: &p.attrs, props: p.child(ns::W, "pPr"), within: Default::default() }));
            }
            _ => out.push(Piece::Between(node)),
        }
    }
    out
}

fn pieces(p: &Element) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    for node in &p.children {
        let start = out.len();
        if !matches!(node, Node::Element(e) if letters(e, Default::default(), &mut out)) {
            out.truncate(start);
            out.push(Piece::Whole(node));
        }
    }
    out
}

/// Adds the letters of a run of text, or of the runs in a link or a tracked change. Whether text is all
/// there is in it: what else a run can hold isn't edited as text (see `is_plain_run` in `office-core`).
fn letters<'a>(el: &'a Element, mut within: [Option<&'a Element>; HOLDERS.len()], out: &mut Vec<Piece<'a>>) -> bool {
    if let Some(i) = HOLDERS.iter().position(|holder| el.is(ns::W, holder)) {
        let nests = within[i..].iter().all(Option::is_none);
        within[i] = Some(el);
        return nests && el.elements().all(|e| letters(e, within, out));
    }
    let look = Look { attrs: &el.attrs, props: el.child(ns::W, "rPr"), within };
    let text = if look.within[2].is_some() { "delText" } else { "t" };
    el.is(ns::W, "r")
        && el.elements().all(|e| {
            let c = match e.local.as_str() {
                _ if !e.in_ns(ns::W) => return false,
                name if name == text => {
                    out.extend(e.text().chars().map(|c| Piece::Letter(c, None, look)));
                    return true;
                }
                // (Word writes where a page ended again.)
                "rPr" | "lastRenderedPageBreak" => return true,
                "tab" => '\t',
                "br" if matches!(e.attr_ns(ns::W, "type"), Some("page" | "column")) => '\u{c}',
                "br" | "cr" => '\n',
                "noBreakHyphen" => '\u{2011}',
                "softHyphen" => '\u{ad}',
                _ => return false,
            };
            out.push(Piece::Letter(c, Some(e), look));
            true
        })
}

/// The markup of some pieces: letters that look the same are a run, and runs in the same link or tracked
/// change are in one. What was between two paragraphs that are one now goes before it.
fn joined(pieces: &[Piece]) -> Vec<Node> {
    let one = |a: &Piece, b: &Piece| matches!((a, b), (Piece::Letter(..), Piece::Letter(..))) && a.looks_like(b);
    let (mut done, mut out) = (Vec::new(), Vec::new());
    for run in pieces.chunk_by(one) {
        match &run[0] {
            Piece::Whole(node) => out.push((*node).clone()),
            Piece::Between(node) => done.push((*node).clone()),
            Piece::End(look) => {
                let mut p = Element::new(ns::W, "p");
                p.attrs = look.attrs.to_vec();
                p.children.extend(look.props.map(|l| Node::Element(l.clone())));
                p.children.append(&mut out);
                done.push(Node::Element(p));
            }
            Piece::Letter(.., look) => {
                let mut r = Element::new(ns::W, "r");
                r.attrs = look.attrs.to_vec();
                r.children.extend(look.props.map(|l| Node::Element(l.clone())));
                let name = if run[0].is_in("del") { "delText" } else { "t" };
                for part in run.chunk_by(|a, b| a.mark().is_none() && b.mark().is_none()) {
                    r.push(part[0].mark().cloned().unwrap_or_else(|| {
                        let text: String = part.iter().filter_map(|p| if let Piece::Letter(c, ..) = p { Some(*c) } else { None }).collect();
                        Element::new(ns::W, name).with_attr(ns::XML, "space", "preserve").with_text(text)
                    }));
                }
                // In what it's in, going on in the one before it if that's the same.
                let mut to = &mut out;
                for holder in look.within.into_iter().flatten() {
                    let goes_on =
                        matches!(to.last(), Some(Node::Element(e)) if e.is(ns::W, &holder.local) && same_holder(Some(e), Some(holder)));
                    if !goes_on {
                        to.push(Node::Element(Element { children: Vec::new(), ..holder.clone() }));
                    }
                    let Some(Node::Element(e)) = to.last_mut() else { unreachable!() };
                    to = &mut e.children;
                }
                to.push(Node::Element(r));
            }
        }
    }
    done.append(&mut out);
    done
}

/// The inlines for a merged paragraph's atoms. Atoms from one inline go back into one run; a run
/// of theirs joins a run of ours beside it with the same formatting, and so do two pieces of one
/// run of ours, so typing into a run leaves one run.
fn build(atoms: &[(Atom, Source)], ours: &[&Inline], theirs: &[&Inline]) -> Vec<Inline> {
    let inline = |s: Source| match s {
        Source::Ours(i) => ours[i],
        Source::Theirs(i) => theirs[i],
    };
    let mut out: Vec<(Inline, Source)> = Vec::new();
    for &(atom, source) in atoms {
        match atom {
            Atom::Other(_) => out.push((inline(source).clone(), source)),
            Atom::Char(c, run, _) => {
                if let Some((Inline::Text(last), last_source)) = out.last_mut() {
                    let sides_differ =
                        matches!((*last_source, source), (Source::Ours(_), Source::Theirs(_)) | (Source::Theirs(_), Source::Ours(_)));
                    let joins = *last_source == source
                        || sides_differ && same_format(last, run) && origin_text(&last.origin) == origin_text(&run.origin);
                    if joins {
                        last.text.push(c);
                        // Two pieces of one run of ours belong together again past a run of theirs.
                        if let Source::Ours(_) = source {
                            *last_source = source;
                        }
                        continue;
                    }
                }
                out.push((Inline::Text(Run { text: c.to_string(), ..run.clone() }), source));
            }
        }
    }
    out.into_iter().map(|(i, _)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn para(text: &str) -> Paragraph {
        Paragraph::text(text)
    }

    fn text(p: &Paragraph) -> String {
        crate::text::flat(p).text
    }

    #[test]
    fn changes_to_the_same_markup_are_both_kept() {
        let w = |inside: &str| office_core::xml::word_markup(&format!(r#"<w:box xmlns:w="{}">{inside}</w:box>"#, ns::W));
        let merged = |b: &str, o: &str, t: &str| {
            markup(&w(b), &w(o), &w(t), true).map(|m| m.elements().map(|e| e.local.clone()).collect::<Vec<_>>())
        };
        // There's one of a setting, unless what they put in are in different places.
        assert_eq!(merged("<w:b/>", r#"<w:b/><w:x w:v="1"/>"#, r#"<w:b/><w:x w:v="2"/>"#), None);
        assert_eq!(merged("<w:b/>", r#"<w:b/><w:x w:v="1"/>"#, r#"<w:b/><w:y w:v="2"/>"#).unwrap(), ["b", "x", "y"]);
        assert_eq!(merged("<w:b/><w:c/>", r#"<w:x w:v="1"/><w:b/><w:c/>"#, r#"<w:b/><w:x w:v="2"/><w:c/>"#).unwrap(), ["x", "b", "x", "c"]);
        assert_eq!(merged("<w:b/>", r#"<w:b/><w:r w:v="1"/>"#, r#"<w:b/><w:r w:v="2"/>"#).unwrap(), ["b", "r", "r"]);
        // Markup that was sent declares more namespaces than what's in the file.
        let sent = r#"<w:b><w:c xmlns:q="urn:q"/></w:b>"#;
        assert_eq!(merged("<w:b><w:c/></w:b>", &format!("{sent}<w:x/>"), &format!("<w:y/>{sent}")).unwrap(), ["y", "b", "x"]);
        // A table put between two paragraphs that the other one made one.
        let p = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
        assert_eq!(merged(&(p("a") + &p("b")), &p("ab"), &(p("a!") + "<w:tbl/>" + &p("b"))).unwrap(), ["tbl", "p"]);
    }

    /// Text both typed is there twice, but anything else both did the same counts once.
    #[test]
    fn the_same_change_to_a_box_counts_once_unless_its_typing() {
        let boxed = |at: u32, inside: &str| {
            let xml = format!(r#"<w:r xmlns:w="{}"><w:at x="{at}"/><w:box>{inside}</w:box></w:r>"#, ns::W);
            Paragraph { content: vec![Inline::Raw { xml: office_core::xml::word_markup(&xml) }], ..Default::default() }
        };
        let p = |look: &str, text: &str| format!("<w:p>{look}<w:r><w:t>{text}</w:t></w:r></w:p>");
        let cell = |text: &str| format!("<w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>{}", p("", text), p("", "z"));
        let link = |text: &str| format!("<w:p><w:hyperlink><w:r><w:t>{text}</w:t></w:r></w:hyperlink></w:p>");
        const DEL: &str = r#"<w:del w:id="2" w:author="A"><w:r><w:delText>eh</w:delText></w:r></w:del>"#;
        let ins = |text: &str| format!(r#"<w:ins w:id="1" w:author="A"><w:r><w:t>{text}</w:t></w:r></w:ins>"#);
        let inserted = |text: &str| format!("<w:p>{}</w:p>", ins(text));
        let merged = |b: &Paragraph, o: &Paragraph, t: &Paragraph| {
            let m = paragraph(b, o, t).unwrap();
            let Inline::Raw { xml } = &m.content[0] else { panic!("{m:?}") };
            let x = xml.child(ns::W, "at").unwrap().attr("x").unwrap().to_string();
            let mut texts = Vec::new();
            fn walk(e: &Element, texts: &mut Vec<String>) {
                if e.is(ns::W, "p") {
                    texts.push(String::new());
                }
                if e.is(ns::W, "t") || e.is(ns::W, "delText") {
                    texts.last_mut().unwrap().push_str(&e.text());
                }
                e.elements().for_each(|e| walk(e, texts));
            }
            walk(xml, &mut texts);
            (x, texts.join("|"), xml.to_xml_string().matches("<w:jc").count())
        };
        let center = "<w:pPr><w:jc/></w:pPr>";
        for (base, both, want) in [
            (p("", "ab"), p("", "axb"), ("axxb", 0)),
            (p("", ""), p("", "x"), ("xx", 0)),
            (p("", "ab") + &p("", "cd"), p("", "ab") + &p("", "cdx"), ("ab|cdxx", 0)),
            (cell("ab"), cell("abx"), ("abxx|z", 0)),
            (p("", "ab"), p(center, "ab"), ("ab", 1)),
            (p("", "abc"), p("", "ac"), ("ac", 0)),
            // The same mistake put right.
            (p("", "teh"), p("", "the"), ("the", 0)),
            (link("ab"), link("abx"), ("abxx", 0)),
            (inserted("ab"), inserted("axb"), ("axxb", 0)),
            // The same typo put right in tracked changes, and the same link made.
            (p("", "teh"), format!("<w:p><w:r><w:t>t</w:t></w:r>{DEL}{}</w:p>", ins("he")), ("tehhe", 0)),
            (p("", "ab"), link("ab"), ("ab", 0)),
        ] {
            let (b, o) = (boxed(1, &base), boxed(1, &both));
            assert_eq!(merged(&b, &o, &o), ("1".into(), want.0.into(), want.1), "{both}");
            // One or both moved it too.
            for (ours, theirs) in [(5, 1), (1, 5), (5, 5)] {
                assert_eq!(merged(&b, &boxed(ours, &both), &boxed(theirs, &both)), ("5".into(), want.0.into(), want.1), "{both}");
            }
        }
    }

    #[test]
    fn text_in_links_and_tracked_changes_merges_letter_by_letter() {
        let link = |id: u32, inside: &str| format!(r#"<w:hyperlink w:anchor="{id}">{inside}</w:hyperlink>"#);
        let ins = |id: u32, inside: &str| format!(r#"<w:ins w:id="{id}">{inside}</w:ins>"#);
        let del =
            |id: u32, text: &str| format!(r#"<w:del w:id="{id}"><w:r><w:delText xml:space="preserve">{text}</w:delText></w:r></w:del>"#);
        let t = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
        let bold = |text: &str| format!(r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#);
        let boxed = |inside: &str| office_core::xml::word_markup(&format!(r#"<w:box xmlns:w="{}"><w:p>{inside}</w:p></w:box>"#, ns::W));
        let field = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#;
        for (base, ours, theirs, want) in [
            (link(1, &t("ab")), link(1, &t("abx")), link(1, &t("yab")), Some(link(1, &t("yabx")))),
            (link(1, &t("ab")), link(1, &t("abx")), link(1, &(t("ab") + &ins(7, &t("y")))), Some(link(1, &(t("abx") + &ins(7, &t("y")))))),
            // Two make a link of the same text.
            (t("ab"), link(1, &t("ab")), link(2, &t("ab")), None),
            (t("ab"), link(1, &t("ab")), t("a") + &del(5, "b"), Some(link(1, &(t("a") + &del(5, "b"))))),
            // Each tracked change keeps its own id, author and date.
            (
                t("ab"),
                t("a") + &ins(4, &t("x")) + &t("b"),
                t("a") + &ins(5, &t("y")) + &t("b"),
                Some(t("a") + &ins(4, &t("x")) + &ins(5, &t("y")) + &t("b")),
            ),
            (ins(4, &t("ab")), ins(4, &t("axb")), ins(4, &(t("a") + &del(5, "b"))), Some(ins(4, &(t("ax") + &del(5, "b"))))),
            // One accepts what the other types in, and formats what the other takes out.
            (ins(4, &t("ab")), t("ab"), ins(4, &t("ab")) + &ins(5, &t("y")), Some(t("ab") + &ins(5, &t("y")))),
            (t("abc"), bold("abc"), t("a") + &del(5, "bc"), Some(bold("a") + &del(5, "bc").replace("<w:r>", "<w:r><w:rPr><w:b/></w:rPr>"))),
            // One accepts or rejects a word put in instead of another, as the other one deletes or types in it.
            (del(4, "cat") + &ins(5, &t("cart")), t("cart"), del(4, "cat"), Some(String::new())),
            (
                del(4, "cat") + &ins(5, &t("cart")),
                t("cart"),
                del(4, "cat") + &ins(5, &t("cxart")),
                Some(t("c") + &ins(5, &t("x")) + &t("art")),
            ),
            (ins(5, &t("cart")) + &del(4, "cat"), t("cat"), ins(5, &t("cxart")) + &del(4, "cat"), Some(ins(5, &t("x")) + &t("cat"))),
            // Two delete the same text, which goes once.
            (t("abc"), del(4, "ab") + &t("c"), t("a") + &del(5, "bc"), Some(del(4, "ab") + &del(5, "c"))),
            // The letter put in is the one outside the link.
            (link(1, &t("ab")), t("a") + &link(1, &t("ab")), link(2, &t("ab")), Some(t("a") + &link(2, &t("ab")))),
            // What isn't text stays as it is.
            (
                link(1, &(field.to_string() + &t("ab"))) + &t("c"),
                link(1, &(field.to_string() + &t("ab"))) + &t("cx"),
                link(1, &(field.to_string() + &t("ab"))) + &t("yc"),
                Some(link(1, &(field.to_string() + &t("ab"))) + &t("ycx")),
            ),
        ] {
            let merged = markup(&boxed(&base), &boxed(&ours), &boxed(&theirs), true).map(|m| m.to_xml_string());
            let want = want.map(|w| boxed(&w).to_xml_string());
            assert_eq!(merged, want, "{ours} and {theirs}");
        }
    }

    #[test]
    fn typing_at_the_same_place_keeps_both_first_first() {
        let m = paragraph(&para("Same"), &para("SameA"), &para("SameB")).unwrap();
        assert_eq!(text(&m), "SameAB");
        let m = paragraph(&para(""), &para("A"), &para("B")).unwrap();
        assert_eq!(text(&m), "AB");
    }

    #[test]
    fn overlapping_changes_dont_merge() {
        assert!(paragraph(&para("one two three"), &para("one 2 three"), &para("one too three")).is_none());
    }

    #[test]
    fn deleting_and_typing_elsewhere_both_count() {
        let m = paragraph(&para("one two three"), &para("one three"), &para("one two three four")).unwrap();
        assert_eq!(text(&m), "one three four");
    }

    #[test]
    fn same_ignores_read_as_and_word_para_ids() {
        use office_core::model::{Fingerprint, Origin, Slide};
        use office_core::xml::parse_element;
        let mut a = Slide { part: Some("ppt/slides/slide1.xml".into()), read_as: Fingerprint(Some(111)), ..Default::default() };
        let mut b = a.clone();
        b.read_as = Fingerprint(Some(222));
        assert!(same(&a, &b));
        b.read_as = Fingerprint(None);
        assert!(same(&a, &b));
        a.read_as = Fingerprint(None);
        assert!(same(&a, &b));

        let mut p1 = para("hi");
        p1.origin = Origin::new(
            parse_element(&format!(r#"<w:p xmlns:w="{}" xmlns:w14="{}" w14:paraId="1A2B3C4D" w14:textId="77777777"/>"#, ns::W, ns::W14))
                .unwrap(),
        );
        let mut p2 = para("hi");
        p2.origin = Origin::new(parse_element(&format!(r#"<w:p xmlns:w="{}"/>"#, ns::W)).unwrap());
        assert_eq!(origin_text(&p1.origin), origin_text(&p2.origin));
        assert!(same(&p1, &p2));
    }

    #[test]
    fn a_text_box_merges_part_by_part() {
        let with = |xml: &str, text: &str| {
            let mut p = para(text);
            p.content.push(Inline::Raw { xml: office_core::xml::parse_element(xml).unwrap() });
            p
        };
        let xml = |p: &Paragraph| match &p.content[1] {
            Inline::Raw { xml } => xml.to_xml_string(),
            _ => panic!("{p:?}"),
        };
        let base = with("<b><at x='1'/><t><p>one</p><p>two</p></t></b>", "a");
        // Moved and typed in, with text beside it.
        let merged = paragraph(
            &base,
            &with("<b><at x='5'/><t><p>one</p><p>two</p></t></b>", "ab"),
            &with("<b><at x='1'/><t><p>one!</p><p>two</p></t></b>", "a"),
        )
        .unwrap();
        assert_eq!(
            (text(&merged).chars().next_back(), xml(&merged)),
            (text(&merged).chars().next_back(), "<b><at x=\"5\"/><t><p>one!</p><p>two</p></t></b>".into())
        );
        assert!(text(&merged).starts_with("ab"));
        // One adds a paragraph where the other doesn't type, whichever came first.
        let (more, typed) = (
            with("<b><at x='1'/><t><p>one</p><p>two</p><p>3</p></t></b>", "a"),
            with("<b><at x='1'/><t><p>uno</p><p>two</p></t></b>", "a"),
        );
        for (o, t) in [(&more, &typed), (&typed, &more)] {
            assert_eq!(xml(&paragraph(&base, o, t).unwrap()), "<b><at x=\"1\"/><t><p>uno</p><p>two</p><p>3</p></t></b>");
        }
        // Not two changes to one thing.
        assert!(paragraph(&base, &typed, &with("<b><at x='1'/><t><p>ein</p><p>two</p></t></b>", "a")).is_none());
        assert!(paragraph(&base, &typed, &with("<b/>", "a")).is_none());
    }

    #[test]
    fn keyed_lists_merge_by_key() {
        let k = |x: &(u32, &'static str)| x.0;
        let item = |b: &(u32, &'static str), o: &(u32, &'static str), t: &(u32, &'static str)| pick(b, o, t, false);
        let base = [(1, "a"), (2, "b"), (3, "c")];
        let ours = [(1, "A"), (2, "b"), (3, "c"), (4, "d")];
        let theirs = [(1, "a"), (2, "B"), (5, "e")];
        // Theirs' addition follows the item it followed there; ours' follows one theirs deleted.
        assert_eq!(keyed(&base, &ours, &theirs, k, item, false).unwrap(), [(1, "A"), (2, "B"), (5, "e"), (4, "d")]);
        // Both changed the same item.
        assert!(keyed(&base, &[(1, "x"), (2, "b"), (3, "c")], &[(1, "y"), (2, "b"), (3, "c")], k, item, false).is_none());
        // One side deletes what the other changed.
        assert!(keyed(&base, &[(1, "x"), (2, "b"), (3, "c")], &[(2, "b"), (3, "c")], k, item, false).is_none());
        // Theirs moved an item; ours added one after the second.
        let m = keyed(&base, &[(1, "a"), (2, "b"), (6, "f"), (3, "c")], &[(3, "c"), (1, "a"), (2, "b")], k, item, false).unwrap();
        assert_eq!(m, [(3, "c"), (1, "a"), (2, "b"), (6, "f")]);
    }

    /// Every text of up to four letters over two, every place to type two letters in it (over a
    /// letter or not), and every one letter someone else puts in, takes out or changes.
    #[test]
    fn joined_typing_collides_only_with_what_its_first_key_would() {
        let words = |n: u32| (0..1u32 << n).map(move |bits| (0..n).map(|i| if bits >> i & 1 == 0 { 'a' } else { 'b' }).collect::<String>());
        let mut joined = 0;
        for base in (0..=4).flat_map(words) {
            let n = base.len();
            let edits: Vec<String> = (0..=n)
                .flat_map(|at| (at..=n.min(at + 1)).flat_map(move |end| ["", "a", "b", "c"].map(move |c| (at, end, c))))
                .map(|(at, end, c)| format!("{}{c}{}", &base[..at], &base[end..]))
                .filter(|t| *t != base)
                .collect();
            for (at, over) in (0..=n).flat_map(|at| (at..=n.min(at + 1)).map(move |end| (at, end - at))) {
                for typed in words(2) {
                    let after = |k: usize| para(&format!("{}{}{}", &base[..at], &typed[..k], &base[at + over..]));
                    let (b, first, both) = (para(&base), after(1), after(2));
                    if !carries_on(&[&b], &[&first], &[&both]) {
                        continue;
                    }
                    joined += 1;
                    for theirs in &edits {
                        let theirs = para(theirs);
                        let one = paragraph(&b, &theirs, &first);
                        let two = paragraph(&b, &theirs, &both);
                        assert!(one.is_none() || two.is_some(), "{base}: {typed} at {at}, over {over}, against {}", text(&theirs));
                        assert!(
                            paragraph(&b, &first, &theirs).is_none() || paragraph(&b, &both, &theirs).is_some(),
                            "{base}: {typed} at {at}, over {over}"
                        );
                    }
                }
            }
        }
        assert!(joined > 300, "{joined}");
        // Typing "ab" before "abb" reads as put in further along with the second key.
        assert!(!carries_on(&[&para("abb")], &[&para("aabb")], &[&para("ababb")]));
        assert!(carries_on(&[&para("one two")], &[&para("one xtwo")], &[&para("one xytwo")]));
        // And typing after "8" what ends as what was typed before it did isn't typing there.
        assert!(!carries_on(&[&para("8")], &[&para("78")], &[&para("7818")]));
    }

    #[test]
    fn after_a_split_only_typing_before_the_text_it_took_along_carries_on() {
        let on = |mid: [&str; 2], after: [&str; 2]| {
            let (mid, after) = (mid.map(para), after.map(para));
            carries_on(&[&para("one two")], &[&mid[0], &mid[1]], &[&after[0], &after[1]])
        };
        assert!(on(["one", " two"], ["one", "x two"]));
        assert!(on(["one", "xy two"], ["one", "x two"]), "taking back what was typed there");
        assert!(!on(["one", " two"], ["one", "two"]));
        assert!(!on(["one", "x two"], ["one", "x two."]));
        assert!(!on(["one", "x two"], ["one", "xtwo"]));
        assert!(!on(["one", " two"], ["on", " two"]));
        assert!(!on(["one", " two"], ["one!", " two"]));
    }
}
