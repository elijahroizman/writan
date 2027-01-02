//! An undo history taken along when its document is saved and opened again, which is how sharing starts: every
//! copy, the one that shares it too, opens the same bytes ([`crate::collab`]).
//!
//! Opened again a document says the same, but often in other words: bold comes back as `bold` and `boldComplex`,
//! a new picture has a part's name, and a new slide has one at all. A step of the old history only goes back
//! where what it made is there just so, or is changed by someone else. So the layer goes through the history from
//! the last change back, following what each thing was called and what it's called now. What a step made is then
//! what's there, and what it puts back is [`onto`] that. The steps before it were made on what it puts back.
//!
//! What a step would put back can need something the file no longer has, since saving leaves out what nothing
//! shows. Pictures come along ([`Before::media`]). Anything else makes the entry one that stays
//! ([`crate::history::Entry::stuck`]).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use office_core::formats::common::{from_media_ref, from_slide_ref};
use office_core::model::{wire, Document, Media, MediaData};
use office_core::opc::Package;
use office_core::xml::{ns, parse_element, Attr, Element};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};

/// What the document had besides what's in its body, when its history was taken out of it.
pub struct Before {
    media: Vec<Media>,
    package: Option<Package>,
    /// What the pictures it names are called now, and which of those the document had to get.
    called: HashMap<String, String>,
    added: Vec<String>,
}

impl Before {
    pub fn of(doc: &Document) -> Before {
        Before { media: doc.media.clone(), package: doc.package.clone(), called: HashMap::new(), added: Vec::new() }
    }

    fn bytes(&self, id: &str) -> Option<(Arc<[u8]>, String)> {
        let m = self.media.iter().find(|m| m.id == id);
        if let Some(Media { data: MediaData::Bytes(b), content_type, .. }) = m {
            return Some((b.clone(), content_type.clone()));
        }
        let pkg = self.package.as_ref()?;
        let kind = m.map(|m| m.content_type.as_str()).or_else(|| pkg.content_type(id))?;
        Some((pkg.part_arc(id).ok()?, kind.to_string()))
    }

    /// Whether `part` is in `doc` as it was.
    pub fn has_same(&self, doc: &Document, part: &str) -> bool {
        let of = |pkg: &Option<Package>| pkg.as_ref().filter(|p| p.has(part))?.part_arc(part).ok();
        of(&self.package).is_some_and(|was| of(&doc.package) == Some(was))
    }

    /// What picture `id` is called in `doc`, which gets it if it hasn't got it any more: under the same name, unless
    /// another has that now. `tag` is for one no other copy gives.
    pub fn media(&mut self, doc: &mut Document, tag: &str, id: &str) -> Option<String> {
        if let Some(now) = self.called.get(id) {
            return Some(now.clone());
        }
        let (bytes, kind) = self.bytes(id)?;
        let part = |n: &str| doc.package.as_ref().filter(|p| p.has(n)).and_then(|p| p.part_arc(n).ok());
        let now = if doc.media_bytes(id).is_ok_and(|b| b == bytes) {
            id.to_string()
        } else {
            // The file can still have it, though nothing shows it.
            let there = doc.media(id).is_none() && part(id).is_some_and(|b| b == bytes);
            let free = |n: &String| doc.media(n).is_none() && part(n).is_none();
            let new = || std::iter::once(id.to_string()).chain((1..).map(|n| format!("past-{tag}:{n}"))).find(free);
            let now = if there { id.to_string() } else { new()? };
            let data = if there { MediaData::InPackage } else { MediaData::Bytes(bytes) };
            doc.push_media(Media { id: now.clone(), content_type: kind, data });
            self.added.push(now.clone());
            now
        };
        self.called.insert(id.to_string(), now.clone());
        Some(now)
    }

    /// The pictures [`Self::media`] added to the document.
    pub fn added(self) -> Vec<String> {
        self.added
    }

    pub fn package(&self) -> Option<&Package> {
        self.package.as_ref()
    }

    /// Whether what `el` names by relationships is the same in the document now: `part` is where they're from, in
    /// each. A picture's own (`image`) is made anew when it's saved.
    fn relates(&mut self, doc: &mut Document, tag: &str, part: (&str, &str), el: &Element, image: bool) -> bool {
        let own = |a: &Attr| image && el.local == "blip" && a.local == "embed";
        let mut names = el.attrs.iter().filter(|a| a.ns.as_deref().is_some_and(|n| ns::same(n, ns::R)) || a.local == "relid");
        let there = names.all(|a| match from_media_ref(&a.value) {
            _ if a.value.is_empty() || own(a) => true,
            Some(media) => self.media(doc, tag, media).is_some_and(|now| now == media),
            None => from_slide_ref(&a.value).is_some() || self.same_target(doc, part, &a.value),
        });
        there && el.elements().all(|e| self.relates(doc, tag, part, e, image))
    }

    fn same_target(&self, doc: &Document, (was, now): (&str, &str), id: &str) -> bool {
        let same = || {
            let (old, new) = (self.package.as_ref()?, doc.package.as_ref()?);
            let (old_rels, new_rels) = (old.rels_shared(was).ok()?, new.rels_shared(now).ok()?);
            let (a, b) = (old_rels.get(id)?, new_rels.get(id)?);
            let same = a.rel_type == b.rel_type && a.external == b.external;
            Some(match (old.target(was, a), new.target(now, b)) {
                (Some(a), Some(b)) => same && a == b && old.part_arc(&a).ok()? == new.part_arc(&b).ok()?,
                _ => same && a.external && a.target == b.target,
            })
        };
        same().unwrap_or(false)
    }
}

/// Where what a step puts back goes: into `doc`, as copy `tag`, in `part` (as it was and as it is).
pub struct Here<'a> {
    pub before: &'a mut Before,
    pub doc: &'a mut Document,
    pub tag: &'a str,
    pub part: (&'a str, &'a str),
    /// What else the layer looks for in markup that comes back: whether all it names is there.
    pub there: &'a dyn Fn(&Document, &Element) -> bool,
}

/// `to`, which a step made of `was` or `was` of it, in a document that has `now` for `was`. What the step leaves
/// alone is as it is now, so someone's change next to it is next to it. Without `was` it's all as `to` has it.
/// `None` when it needs something the document hasn't got.
pub fn onto<T: Serialize + DeserializeOwned>(was: Option<(&T, &T)>, to: &T, at: Here) -> Option<T> {
    let write = |v: &T| serde_json::to_writer(std::io::sink(), v);
    let (_, mut origins) = wire::collect(|| was.map(|(was, now)| (write(was), write(now))));
    let (_, new) = wire::collect(|| write(to));
    let (_, there) = wire::collect(|| was.map(|(_, now)| write(now)));
    let there: HashSet<usize> = there.iter().map(|o| Arc::as_ptr(o) as usize).collect();
    origins.extend(new);
    let say = |v: &T| wire::encode(&origins, || serde_json::to_value(v)).ok();
    let (mut has, mut fits) = (HashSet::new(), true);
    let mut out = match was {
        Some((was, now)) => {
            let mut now = say(now)?;
            each_named(&mut now, &mut |named| match named {
                Named::Picture(text) => _ = has.insert(text.clone()),
                Named::Markup(text) => _ = has.insert(text.to_string()),
                Named::Origin(..) => {}
            });
            put(&say(was)?, &now, say(to)?)
        }
        None => say(to)?,
    };
    let Here { before, doc, tag, part, there: also } = at;
    each_named(&mut out, &mut |named| match named {
        Named::Picture(id) => {
            if !has.contains(id) {
                match before.media(doc, tag, id) {
                    Some(now) => *id = now,
                    None => fits = false,
                }
            }
        }
        Named::Markup(xml) => {
            let there = has.contains(xml);
            fits &= there || parse_element(xml).is_ok_and(|el| before.relates(doc, tag, part, &el, false) && also(doc, &el));
        }
        Named::Origin(i, image) => {
            let of = origins.get(i).filter(|o| !there.contains(&(Arc::as_ptr(o) as usize)));
            fits &= of.is_none_or(|o| before.relates(doc, tag, part, o, image) && also(doc, o));
        }
    });
    if !fits {
        return None;
    }
    wire::decode(origins, || serde_json::from_value(out).ok())
}

/// What's taken whole: half of one look and half of another is neither.
const WHOLE: [&str; 2] = ["props", "mark"];

/// The change from `was` to `to`, made to `now`.
fn put(was: &Value, now: &Value, to: Value) -> Value {
    if *was == to {
        return now.clone();
    }
    match (was, now, to) {
        (Value::Object(was), Value::Object(now), Value::Object(to)) if !is_origin(&to) && was.get("type") == to.get("type") => {
            let mut out = Map::new();
            // What came with saving, such as a slide's part.
            out.extend(now.iter().filter(|(k, _)| !was.contains_key(*k) && !to.contains_key(*k)).map(|(k, v)| (k.clone(), v.clone())));
            for (k, to) in to {
                match (was.get(&k), now.get(&k)) {
                    (Some(Value::Array(was)), Some(Value::Array(now))) if k == "content" => {
                        let to = to.as_array().cloned().unwrap_or_default();
                        let out_k = put_text(was, now, &to).unwrap_or(Value::Array(to));
                        out.insert(k, out_k);
                    }
                    (Some(was), None) if *was == to => {}
                    (Some(was), Some(now)) if *was == to || !WHOLE.contains(&k.as_str()) => _ = out.insert(k, put(was, now, to)),
                    _ => _ = out.insert(k, to),
                }
            }
            Value::Object(out)
        }
        (Value::Array(was), Value::Array(now), Value::Array(to)) if was.len() == now.len() => Value::Array(put_list(was, now, to)),
        (_, _, to) => to,
    }
}

/// A letter of a paragraph's text, or something else in it, with which run it's in.
#[derive(Clone)]
struct Letter {
    run: usize,
    c: Option<char>,
}

fn letters(runs: &[Value]) -> Vec<Letter> {
    let mut out = Vec::new();
    for (run, r) in runs.iter().enumerate() {
        match r.get("text").and_then(Value::as_str) {
            Some(text) => out.extend(text.chars().map(|c| Letter { run, c: Some(c) })),
            None => out.push(Letter { run, c: None }),
        }
    }
    out
}

/// Whether it's a mark of where a comment is, which saving puts in the text of a Word document.
fn is_comment_mark(r: &Value) -> bool {
    r.get("xml").and_then(Value::as_str).is_some_and(|xml| xml.contains("commentR"))
}

/// Where each of `was`'s letters is in `now`, and the end: that can have marks of comments besides.
fn places(was: &[Letter], now: &[Letter], marks: &[bool]) -> Option<Vec<usize>> {
    let (mut out, mut k) = (Vec::with_capacity(was.len() + 1), 0);
    for l in was {
        while now.get(k).is_some_and(|n| marks[n.run] && n.c != l.c) {
            k += 1;
        }
        now.get(k).filter(|n| n.c == l.c)?;
        out.push(k);
        k += 1;
    }
    out.push(now.len());
    now[k..].iter().all(|n| marks[n.run]).then_some(out)
}

/// [`put`] for what's in a paragraph, letter by letter: a step that made some of a run bold split it, and the rest of it
/// is still as it is now. `None` when `now` has other text than `was`.
fn put_text(was: &[Value], now: &[Value], to: &[Value]) -> Option<Value> {
    if was == to {
        return Some(Value::Array(now.to_vec()));
    }
    let look = |r: &Value| {
        let mut r = r.clone();
        if let Some(r) = r.as_object_mut().filter(|r| r.contains_key("text")) {
            r.remove("text");
        }
        r
    };
    let looks = |runs: &[Value]| runs.iter().map(look).collect::<Vec<_>>();
    let (w, n, t) = (letters(was), letters(now), letters(to));
    let had_marks = was.iter().any(is_comment_mark);
    let marks: Vec<bool> = now.iter().map(|r| !had_marks && is_comment_mark(r)).collect();
    let places = places(&w, &n, &marks)?;
    let (wl, nl, tl) = (looks(was), looks(now), looks(to));
    let same = |(a, b): &(&Letter, &Letter)| a.c == b.c && wl[a.run] == tl[b.run];
    let start = w.iter().zip(&t).take_while(same).count();
    let rest = w.len().min(t.len()) - start;
    let end = w.iter().rev().zip(t.iter().rev()).take(rest).take_while(same).count();
    let mut out: Vec<(Value, Option<String>)> = Vec::new();
    let mut add = |look: &Value, c: Option<char>| match (out.last_mut(), c) {
        (Some((last, Some(text))), Some(c)) if last == look => text.push(c),
        _ => out.push((look.clone(), c.map(String::from))),
    };
    // What's the same on either side is as it is now, with the marks there, and between them are those of what went.
    let (from, until) = (places.get(start).copied()?, places.get(w.len() - end).copied()?);
    let from = if start > 0 { places[start - 1] + 1 } else { from.min(until) };
    n[..from].iter().for_each(|l| add(&nl[l.run], l.c));
    t[start..t.len() - end].iter().for_each(|l| add(&tl[l.run], l.c));
    n[from..until].iter().filter(|l| marks[l.run]).for_each(|l| add(&nl[l.run], l.c));
    n[until..].iter().for_each(|l| add(&nl[l.run], l.c));
    let run = |(mut look, text): (Value, Option<String>)| {
        if let (Some(r), Some(text)) = (look.as_object_mut(), text) {
            r.insert("text".into(), Value::String(text));
        }
        look
    };
    Some(Value::Array(out.into_iter().map(run).collect()))
}

fn put_list(was: &[Value], now: &[Value], to: Vec<Value>) -> Vec<Value> {
    let alike = was.len() == to.len();
    let start = was.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let rest = was.len().min(to.len()) - start;
    let end = was.iter().rev().zip(to.iter().rev()).take(rest).take_while(|(a, b)| a == b).count();
    let (last_was, last_to) = (was.len() - end, to.len() - end);
    let mut free: Vec<usize> = (start..last_was).collect();
    let mut take = |is: &dyn Fn(usize) -> bool| free.iter().position(|&i| is(i)).map(|at| free.remove(at));
    let mut from: Vec<Option<usize>> = vec![None; to.len()];
    for (i, v) in to.iter().enumerate().take(last_to).skip(start) {
        from[i] = take(&|k| was[k] == *v);
    }
    for (i, v) in to.iter().enumerate().take(last_to).skip(start) {
        if from[i].is_none() {
            let id = v.get("id").filter(|id| !id.is_null());
            from[i] = match id {
                Some(id) => take(&|k| was[k].get("id") == Some(id)),
                None => take(&|k| alike && k == i),
            };
        }
    }
    let n = to.len();
    to.into_iter()
        .enumerate()
        .map(|(i, v)| match from[i] {
            _ if i < start => now[i].clone(),
            _ if i >= last_to => now[now.len() - (n - i)].clone(),
            Some(k) => put(&was[k], &now[k], v),
            None => v,
        })
        .collect()
}

fn is_origin(v: &Map<String, Value>) -> bool {
    v.len() == 1 && (v.contains_key("r") || v.contains_key("x"))
}

enum Named<'a> {
    Picture(&'a mut String),
    /// Markup the model keeps whole.
    Markup(&'a str),
    /// The place of one in the list, and whether it's a picture's.
    Origin(usize, bool),
}

fn each_named(v: &mut Value, f: &mut impl FnMut(Named)) {
    match v {
        Value::Object(map) => {
            // A picture's own markup, or that of the frame it's in.
            let image = map.get("media").is_some_and(Value::is_string) || map.get("content").is_some_and(|c| c.get("image").is_some());
            for (k, v) in map {
                match v {
                    Value::String(id) if image && k == "media" => f(Named::Picture(id)),
                    Value::String(xml) if k == "xml" => f(Named::Markup(xml)),
                    Value::Object(o) if is_origin(o) => {
                        if let Some(r) = o.get("r").and_then(Value::as_u64) {
                            f(Named::Origin(r as usize, image));
                        }
                    }
                    v => each_named(v, f),
                }
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|v| each_named(v, f)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_a_step_leaves_alone_is_as_it_is_now() {
        // Typing in the first of two runs, both of which say more since they were saved.
        let was = json!([{ "text": "ab", "props": { "b": true } }, { "text": "c", "props": { "b": true } }]);
        let now = json!([{ "text": "ab", "props": { "b": true, "bCs": true } }, { "text": "c", "props": { "b": true, "bCs": true } }]);
        let to = json!([{ "text": "a", "props": { "b": true } }, { "text": "c", "props": { "b": true } }]);
        let out = put(&was, &now, to);
        assert_eq!(
            out,
            json!([{ "text": "a", "props": { "b": true, "bCs": true } }, { "text": "c", "props": { "b": true, "bCs": true } }])
        );
    }

    #[test]
    fn a_run_a_step_split_is_as_it_is_now_but_for_what_it_changed() {
        let run = |text: &str, look: &str| json!({ "type": "text", "text": text, "props": { "look": look } });
        let p = |runs: Vec<Value>| json!({ "content": runs });
        let was = p(vec![run("ab", "bold"), run("cd", "plain")]);
        let now = p(vec![run("ab", "bold now"), run("cd", "plain now")]);
        // Undoing the bold joins the two.
        assert_eq!(put(&was, &now, p(vec![run("abcd", "plain")])), p(vec![run("ab", "plain"), run("cd", "plain now")]));
        // And what was typed between them.
        assert_eq!(put(&was, &now, p(vec![run("a", "bold"), run("d", "plain")])), p(vec![run("a", "bold now"), run("d", "plain now")]));
        // Where a comment is stays there.
        let mark = json!({ "type": "raw", "xml": "<w:commentRangeStart w:id=\"1\"/>" });
        let marked = p(vec![mark.clone(), run("ab", "bold now"), mark.clone(), run("cd", "plain now"), mark.clone()]);
        assert_eq!(
            put(&was, &marked, p(vec![run("ab", "bold"), run("c", "plain")])),
            p(vec![mark.clone(), run("ab", "bold now"), mark.clone(), run("c", "plain now"), mark.clone()])
        );
        // A file that says something else isn't gone by.
        assert_eq!(put(&was, &p(vec![run("x", "plain")]), p(vec![run("a", "bold")])), p(vec![run("a", "bold")]));
    }

    #[test]
    fn a_look_goes_back_whole() {
        let was = json!({ "text": "a", "props": { "b": true, "i": true } });
        let now = json!({ "text": "a", "props": { "b": true, "bCs": true, "i": true, "iCs": true } });
        assert_eq!(put(&was, &now, json!({ "text": "a", "props": { "i": true } })), json!({ "text": "a", "props": { "i": true } }));
        assert_eq!(put(&was, &now, json!({ "text": "a" })), json!({ "text": "a" }));
    }

    #[test]
    fn things_with_an_id_are_told_by_it() {
        let was = json!([{ "id": 1, "x": 1 }, { "id": 2, "x": 1 }, { "id": 3, "x": 1 }]);
        let now = json!([{ "id": 1, "x": 1, "n": 1 }, { "id": 2, "x": 1, "n": 2 }, { "id": 3, "x": 1, "n": 3 }]);
        let to = json!([{ "id": 3, "x": 2 }, { "id": 9, "x": 1 }, { "id": 1, "x": 1 }]);
        assert_eq!(put(&was, &now, to), json!([{ "id": 3, "x": 2, "n": 3 }, { "id": 9, "x": 1 }, { "id": 1, "x": 1, "n": 1 }]));
    }
}
