//! What an agent can do in a Word document, as main's `agents/word.ts`: read it by numbered
//! paragraphs, and write, delete, style and format paragraphs and text, make lists and tables,
//! and put in, resize and crop pictures. Edits answer with the paragraphs as they are once
//! everyone has the change. Offsets here are bytes of a paragraph's text, as the engine's.
use super::*;
use office_engine::pos::{Path as EPath, Pos, Selection};
use office_word::view::Toggle;

const TABLE_ACTIONS: [(&str, &str); 11] = [
    ("add_row_above", "insertRowAbove"),
    ("add_row_below", "insertRowBelow"),
    ("delete_row", "deleteRow"),
    ("add_column_left", "insertColumnLeft"),
    ("add_column_right", "insertColumnRight"),
    ("delete_column", "deleteColumn"),
    ("borders_all", "bordersAll"),
    ("borders_outside", "bordersOutside"),
    ("borders_none", "bordersNone"),
    ("fill", "fill"),
    ("delete_table", "delete"),
];

fn new_paragraphs() -> Value {
    json!({
        "text": { "type": "string", "description": "One paragraph per line." },
        "paragraphs": {
            "type": "array",
            "items": { "type": "object", "properties": { "text": { "type": "string" }, "style": { "type": "string" } }, "required": ["text"] },
            "description": "Instead of text, like [{\"text\": \"Results\", \"style\": \"Heading 1\"}].",
        },
    })
}

pub fn tools() -> Vec<Value> {
    vec![
        tool(
            "insert_paragraphs",
            "Word: inserts paragraphs after paragraph `after`, or at the end with `at_end`. A paragraph without a style gets `style`, or what Word gives after the one before, like body text after a heading. Returns their numbers.",
            merge(
                json!({ "document": doc_prop(), "after": para_ref("0 for the start"), "at_end": { "type": "boolean", "description": "Instead of `after`." } }),
                merge(
                    new_paragraphs(),
                    json!({ "style": { "type": "string", "description": "Like \"Heading 2\"." } }),
                ),
            ),
            &["document"],
        ),
        tool(
            "replace_paragraphs",
            "Word: replaces paragraphs `from` to `to`. The first keeps the style of `from`. Paragraphs someone else wrote need `confirm`. A paragraph given by an id someone else has changed since is refused. Returns the new paragraphs.",
            merge(
                json!({ "document": doc_prop(), "from": para_ref("The first"), "to": para_ref("Default: `from`") }),
                merge(
                    new_paragraphs(),
                    json!({ "confirm": { "type": "boolean", "description": "Once they or your person agreed." } }),
                ),
            ),
            &["document", "from"],
        ),
        tool(
            "delete_paragraphs",
            "Word: deletes paragraphs `from` to `to`. Paragraphs someone else wrote need `confirm`. A paragraph given by an id someone else has changed since is refused.",
            json!({ "document": doc_prop(), "from": para_ref("The first"), "to": para_ref("Default: `from`"), "confirm": { "type": "boolean", "description": "Once they or your person agreed." } }),
            &["document", "from"],
        ),
        tool(
            "insert_table",
            "Word: inserts a table after paragraph `after`, or at the end with `at_end`. Its cells read as paragraphs “(in a table, row 1, column 2)”, which the paragraph tools edit.",
            json!({
                "document": doc_prop(),
                "after": para_ref("0 for the start"),
                "at_end": { "type": "boolean", "description": "Instead of `after`." },
                "rows": { "type": "integer", "description": "1 to 200. Default: from `cells`, or 2." },
                "columns": { "type": "integer", "description": "1 to 60. Default: from `cells`, or 2." },
                "cells": { "type": "array", "items": { "type": "array", "items": { "type": "string" } }, "description": "Rows of cell text, like [[\"Name\", \"Role\"]]." },
            }),
            &["document"],
        ),
        tool(
            "edit_table",
            "Word: changes the table that paragraph `paragraph` is in: adds or deletes a row or column at its cell, sets borders, fills the cell, or deletes the table.",
            json!({
                "document": doc_prop(),
                "paragraph": para_ref("A paragraph in the cell"),
                "action": { "type": "string", "enum": TABLE_ACTIONS.iter().map(|(k, _)| *k).collect::<Vec<_>>() },
                "color": { "type": "string", "description": "For fill: like \"#DDEBF7\", or \"none\"." },
            }),
            &["document", "paragraph", "action"],
        ),
        tool(
            "edit_picture",
            "Word: resizes or crops a picture in paragraph `paragraph`, or resets it to its own size, uncropped.",
            json!({
                "document": doc_prop(),
                "paragraph": para_ref("Its paragraph"),
                "picture": { "type": "integer", "description": "Which one in the paragraph. Default 1." },
                "width": { "type": "number", "description": "In pixels, 96 to an inch. One alone keeps the proportions." },
                "height": { "type": "number", "description": "In pixels." },
                "left": { "type": "number", "description": "The share to crop, 0 to under 1." },
                "top": { "type": "number", "description": "The share to crop." },
                "right": { "type": "number", "description": "The share to crop." },
                "bottom": { "type": "number", "description": "The share to crop." },
                "reset": { "type": "boolean", "description": "Its own size, uncropped." },
            }),
            &["document", "paragraph"],
        ),
    ]
}

// ── Reading

#[derive(Clone)]
pub struct Para {
    pub path: Vec<u32>,
    pub text: String,
    /// Its style's name; none for Normal.
    pub style: Option<String>,
    /// The style id Enter gives the paragraph after it, when that's another.
    pub next: Option<String>,
}

pub fn paragraphs(v: &WordView) -> Vec<Para> {
    let blocks = v.body();
    let mut out = vec![];
    let mut at = office_engine::pos::story_start(blocks).map(|p| p.path);
    while let Some(path) = at {
        if let Some(p) = office_engine::pos::para(blocks, &path) {
            let (style, next) = v.para_style(p);
            out.push(Para {
                path: path.0.clone(),
                text: office_engine::text::flat(p).text,
                style,
                next,
            });
        }
        at = office_engine::pos::next_para(blocks, &path);
    }
    out
}

pub fn snapshot(v: &WordView) -> Vec<String> {
    paragraphs(v).into_iter().map(|p| p.text).collect()
}

fn same_list(a: &[u32], b: &[u32]) -> bool {
    a.len() == b.len() && a[..a.len() - 1] == b[..b.len() - 1]
}
fn next_to(a: &[u32], b: &[u32]) -> bool {
    same_list(a, b) && b[b.len() - 1] == a[a.len() - 1] + 1
}
fn shown(t: &str) -> String {
    t.replace('\u{fffc}', "[picture]")
}
/// `[7 #k3f9x2]`, or `[7]` for an empty paragraph.
fn label(n: usize, id: Option<&str>) -> String {
    match id {
        Some(id) => format!("[{n} {id}]"),
        None => format!("[{n}]"),
    }
}

fn lines(
    v: &WordView,
    from: usize,
    to: usize,
    history: Option<&History>,
    notes: Option<&HashMap<usize, Vec<String>>>,
) -> Vec<String> {
    let paras = paragraphs(v);
    let ids = ids_of(&paras.iter().map(|p| p.text.as_str()).collect::<Vec<_>>());
    let headings = v.outline();
    let mut out = vec![];
    for i in from.max(1)..=to.min(paras.len()) {
        let p = &paras[i - 1];
        // Its style, or for one that's a heading by its own outline level, which heading.
        let style = p.style.clone().or_else(|| {
            headings
                .iter()
                .find(|(_, _, path)| path.0 == p.path)
                .map(|(_, depth, _)| format!("Heading {}", depth + 1))
        });
        let n = p.path.len();
        let where_ = if n >= 4 {
            format!(
                " (in a table, row {}, column {})",
                p.path[n - 3] + 1,
                p.path[n - 2] + 1
            )
        } else if n > 1 {
            " (in a table)".into()
        } else {
            String::new()
        };
        let by = if p.text.trim().is_empty() {
            None
        } else {
            history.and_then(|h| h.label(i))
        };
        out.push(format!(
            "{}{}{where_}{} {}",
            label(i, ids[i - 1].as_deref()),
            style.map(|s| format!(" ({s})")).unwrap_or_default(),
            by.map(|b| format!(" {{by {b}}}")).unwrap_or_default(),
            shown(&p.text)
        ));
        for note in notes.and_then(|n| n.get(&i)).into_iter().flatten() {
            out.push(format!("    ↳ {note}"));
        }
    }
    out
}

pub fn read(
    c: &mut Copy,
    args: &Value,
    messages: bool,
    legend: bool,
    host: &mut Host,
) -> ToolResult<String> {
    let version = c.seq;
    let chat = messages.then(|| c.chat_seen.clone());
    let Some(Engine::Word(v)) = c.engine.as_mut() else {
        return Err("This isn’t a Word document.".into());
    };
    v.layout_full(host);
    let paras = paragraphs(v);
    let history = c.history.as_ref();
    let mut notes = vec![];
    let since = int_arg(args, "since");
    let ver = format!(", version {version}");
    let legend = if legend {
        " Each line starts [number #id], and the tools take either. An id doesn’t change when others add or delete paragraphs, so use ids in messages too. An empty paragraph, or one whose text another paragraph also has, has no id. (Heading 1) is the paragraph’s style; none means Normal. {by …} is who last changed its text; none means it was there before anyone joined. ↳ is a chat message that names the paragraph. view_document shows a page as an image."
    } else {
        ""
    };
    let head = format!(
        "{} on {}{ver}.{legend}",
        plural(paras.len(), "paragraph"),
        plural(v.page_count(), "page")
    );
    let said = chat.as_ref().map(|chat| notes_on(&paras, chat, history));
    if let Some(since) = since {
        let Some(h) = history else {
            return Err("This document can’t say what changed since.".into());
        };
        let since = since.max(0) as u64;
        let changed = h.changed_since(since);
        let mut out = vec![format!(
            "{}{ver}. Since version {since}:",
            plural(paras.len(), "paragraph")
        )];
        for (by, count) in h.removed_since(since) {
            out.push(format!(
                "- {} deleted {}.",
                by.unwrap_or_else(|| "Someone".into()),
                plural(count, "paragraph")
            ));
        }
        if changed.is_empty() && out.len() == 1 {
            return Ok(format!(
                "Nothing changed since version {since}; this is version {version}."
            ));
        }
        if !changed.is_empty() {
            out.push(format!(
                "{} new or changed (the rest are as they were):",
                if changed.len() == 1 {
                    "This paragraph is"
                } else {
                    "These paragraphs are"
                }
            ));
        }
        for n in changed {
            out.extend(lines(v, n, n, history, said.as_ref()));
        }
        notes.extend(out);
        return Ok(notes.join("\n"));
    }
    let from = para_number(&paras, args, "from", history, &mut notes, false)?
        .unwrap_or(1)
        .max(1);
    let to = para_number(&paras, args, "to", history, &mut notes, false)?
        .unwrap_or(paras.len())
        .min(paras.len());
    let whole = from == 1 && to == paras.len();
    let mut out = notes;
    out.push(head);
    if whole && let Some(h) = history {
        let who = h.summary();
        if !who.is_empty() {
            out.push(who);
        }
    }
    out.extend(lines(v, from, to, history, said.as_ref()));
    Ok(out.join("\n"))
}

/// For each paragraph, the messages that name its id, latest last; at most three each.
fn notes_on(
    paras: &[Para],
    chat: &[Said],
    history: Option<&History>,
) -> HashMap<usize, Vec<String>> {
    let ids = ids_of(&paras.iter().map(|p| p.text.as_str()).collect::<Vec<_>>());
    let mut out: HashMap<usize, Vec<String>> = HashMap::new();
    for m in chat {
        let mut hit = std::collections::BTreeSet::new();
        for id in ids_in(&m.text) {
            let n = match history {
                Some(h) => h.find(&ids, &id).map(|(n, _)| n),
                None => ids
                    .iter()
                    .position(|x| x.as_deref() == Some(&id))
                    .map(|i| i + 1),
            };
            if let Some(n) = n {
                hit.insert(n);
            }
        }
        for n in hit {
            let list = out.entry(n).or_default();
            let text: String = m.text.split_whitespace().collect::<Vec<_>>().join(" ");
            list.push(format!(
                "{}: {}",
                if m.mine { "You" } else { &m.name },
                clip(&text, 240)
            ));
            if list.len() > 3 {
                list.remove(0);
            }
        }
    }
    out
}

/// Paragraph number `args[k]`, given as a number or an id, or None if it isn't given. An id that
/// changed since is followed to what it is now, and `notes` says so; with `strict`, one that
/// someone else changed since is refused.
fn para_number(
    paras: &[Para],
    args: &Value,
    k: &str,
    history: Option<&History>,
    notes: &mut Vec<String>,
    strict: bool,
) -> ToolResult<Option<usize>> {
    let v = match args.get(k) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) if s.is_empty() => return Ok(None),
        Some(v) => v,
    };
    if let Some(n) = v.as_f64() {
        return Ok(Some(n.trunc().max(0.) as usize));
    }
    let Some(t) = v.as_str().map(str::trim) else {
        return Err(format!("{k} is a paragraph’s number or id."));
    };
    if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(Some(t.parse().unwrap_or(usize::MAX)));
    }
    let Some(id) = parse_id(t) else {
        return Err(format!(
            "{k} is a paragraph’s number, or its id like \"#k3f9x2\"; “{t}” is neither."
        ));
    };
    let ids = ids_of(&paras.iter().map(|p| p.text.as_str()).collect::<Vec<_>>());
    let found = match history {
        Some(h) => h.find(&ids, &id),
        None => ids
            .iter()
            .position(|x| x.as_deref() == Some(&id))
            .map(|i| (i + 1, vec![])),
    };
    let Some((n, by)) = found else {
        return Err(format!(
            "No paragraph {id} now: it was deleted, its text is now another paragraph’s too (then it goes by its number), or it changed in a way Writan couldn’t follow. Read the document again (find_text finds a paragraph by its words)."
        ));
    };
    let now = ids[n - 1].clone();
    if now.as_deref() != Some(&id) {
        let others: Vec<String> = by.into_iter().filter(|c| c != "you").collect();
        let what = format!(
            "{id} has changed since{}: it’s paragraph {n}{} now: “{}”.",
            if others.is_empty() {
                String::new()
            } else {
                format!(" ({} changed it)", others.join(" and "))
            },
            now.as_ref().map(|i| format!(", {i},")).unwrap_or_default(),
            clip(&shown(&paras[n - 1].text), 160)
        );
        if strict && !others.is_empty() {
            return Err(format!(
                "Not done: {what} Read it, then call again with {} if it’s still what you mean.",
                now.unwrap_or_else(|| format!("paragraph {n}"))
            ));
        }
        notes.push(what);
    }
    Ok(Some(n))
}

fn para(paras: &[Para], n: Option<usize>, what: &str) -> ToolResult<Para> {
    match n {
        Some(n) if n >= 1 && n <= paras.len() => Ok(paras[n - 1].clone()),
        _ => Err(format!(
            "There’s no {what} {}; the document has {} paragraphs (1 to {}).",
            n.map(|n| n.to_string()).unwrap_or_default(),
            paras.len(),
            paras.len()
        )),
    }
}

fn select(v: &mut WordView, a: (&[u32], usize), f: (&[u32], usize)) {
    v.set_selection(Selection {
        anchor: Pos::new(EPath(a.0.to_vec()), a.1 as u32),
        focus: Pos::new(EPath(f.0.to_vec()), f.1 as u32),
    });
}
fn caret(v: &mut WordView, path: &[u32], at: usize) {
    select(v, (path, at), (path, at))
}

fn style_id(v: &WordView, name: &str) -> ToolResult<String> {
    let options = v.style_options();
    let want = name
        .trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    options
        .iter()
        .find(|o| {
            o.name.to_lowercase() == want || o.style_id.to_lowercase() == want.replace(' ', "")
        })
        .map(|o| o.style_id.clone())
        .ok_or_else(|| {
            format!(
                "No style “{name}”. Styles here: {}.",
                options
                    .iter()
                    .map(|o| o.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
}

/// The answer after an edit: paragraphs `from` to `to` as they are now.
fn after_paras(from: usize, to: usize) -> impl FnOnce(&mut Copy, &mut Host) -> String {
    move |c, _| {
        let Some(Engine::Word(v)) = c.engine.as_ref() else {
            return String::new();
        };
        let now = lines(v, from, to, c.history.as_ref(), None);
        if now.is_empty() {
            String::new()
        } else {
            format!("\nNow:\n{}", now.join("\n"))
        }
    }
}

/// How the selected text looks, from the editor's state.
fn looks(v: &WordView) -> String {
    let s = v.state();
    let mut bits: Vec<String> = vec![];
    if let Some(st) = &s.style {
        bits.push(format!("style {st}"));
    }
    if let Some(f) = &s.font {
        bits.push(f.clone());
    }
    if let Some(sz) = s.size {
        bits.push(format!("{}pt", sz as f64 / 2.));
    }
    for (on, word) in [
        (s.bold, "bold"),
        (s.italic, "italic"),
        (s.underline, "underlined"),
        (s.strike, "struck through"),
    ] {
        if on {
            bits.push(word.into());
        }
    }
    if let Some(c) = &s.color {
        bits.push(format!("color {c}"));
    }
    if let Some(h) = &s.highlight {
        bits.push(format!("highlighted {h}"));
    }
    if let Some(a) = s.align.filter(|a| *a != "left") {
        bits.push(format!("aligned {a}"));
    }
    if let Some(l) = &s.list {
        bits.push(format!("{l} list"));
    }
    if let Some(ls) = s.line_spacing.filter(|l| *l != 1.) {
        bits.push(format!("line spacing {ls}"));
    }
    bits.join(", ")
}

/// Sets a toggle for the whole selection: the state says on only when all of it is.
fn toggle_to(v: &mut WordView, what: Toggle, on: bool) {
    let s = v.state();
    let now = match what {
        Toggle::Bold => s.bold,
        Toggle::Italic => s.italic,
        Toggle::Underline => s.underline,
        _ => s.strike,
    };
    if !now {
        v.toggle(what);
    }
    if !on {
        v.toggle(what);
    }
}

fn apply_format(v: &mut WordView, args: &Value, toggles: bool) {
    if let Some(font) = str_arg(args, "font") {
        v.set_font(font);
    }
    if let Some(size) = num_arg(args, "size") {
        v.set_size((size * 2.).round() as u32);
    }
    if toggles {
        for (k, what) in [
            ("bold", Toggle::Bold),
            ("italic", Toggle::Italic),
            ("underline", Toggle::Underline),
            ("strikethrough", Toggle::Strike),
        ] {
            if let Some(on) = bool_arg(args, k) {
                toggle_to(v, what, on);
            }
        }
    }
    if let Some(color) = str_arg(args, "color").and_then(|c| hex_color(c, "The color").ok()) {
        v.set_color(&color);
    }
    if let Some(h) = str_arg(args, "highlight") {
        let name = HIGHLIGHTS
            .iter()
            .find(|x| x.eq_ignore_ascii_case(h))
            .copied()
            .unwrap_or("yellow");
        v.set_highlight(name);
    }
    if let Some(a) = str_arg(args, "align") {
        v.align(a);
    }
    if let Some(list) = str_arg(args, "list") {
        let want = (list != "none").then_some(list);
        if v.state().list.as_deref() != want {
            v.list(match want {
                Some("bullet") => Some(office_word::ListKind::Bullets),
                Some("numbered") => Some(office_word::ListKind::Numbers),
                _ => None,
            });
        }
    }
    if let Some(s) = num_arg(args, "line_spacing") {
        v.line_spacing(s);
    }
}

fn check_format(args: &Value) -> ToolResult<()> {
    let keys = [
        "style",
        "font",
        "size",
        "bold",
        "italic",
        "underline",
        "strikethrough",
        "color",
        "highlight",
        "align",
        "list",
        "line_spacing",
    ];
    if !keys
        .iter()
        .any(|k| args.get(*k).is_some_and(|v| !v.is_null()))
    {
        return Err(format!("Give what to change: {}.", keys.join(", ")));
    }
    if let Some(size) = num_arg(args, "size")
        && !(1. ..=1638.).contains(&size)
    {
        return Err("Give a font size in points, from 1 to 1638.".into());
    }
    if let Some(a) = str_arg(args, "align")
        && !["left", "center", "right", "justify"].contains(&a)
    {
        return Err("align is left, center, right or justify.".into());
    }
    if let Some(l) = str_arg(args, "list")
        && !["bullet", "numbered", "none"].contains(&l)
    {
        return Err("list is bullet, numbered or none.".into());
    }
    if let Some(h) = str_arg(args, "highlight")
        && !HIGHLIGHTS.iter().any(|x| x.eq_ignore_ascii_case(h))
    {
        return Err(format!("highlight is one of {}.", HIGHLIGHTS.join(", ")));
    }
    if let Some(c) = str_arg(args, "color") {
        hex_color(c, "The color")?;
    }
    Ok(())
}

/// The paragraphs to write, from `paragraphs` or the lines of `text`, each with its style id.
fn new_lines(v: &WordView, args: &Value) -> ToolResult<Vec<(String, Option<String>)>> {
    let fallback = str_arg(args, "style");
    let mut out: Vec<(String, Option<String>)> = vec![];
    match args
        .get("paragraphs")
        .and_then(Value::as_array)
        .filter(|l| !l.is_empty())
    {
        Some(list) => {
            for p in list {
                let (text, style) = match p {
                    Value::String(s) => (s.as_str(), fallback),
                    Value::Object(_) => (
                        str_arg(p, "text").ok_or("Each of paragraphs is like {\"text\": \"…\", \"style\": \"Heading 1\"}, with text.")?,
                        str_arg(p, "style").or(fallback),
                    ),
                    _ => return Err("Each of paragraphs is like {\"text\": \"…\", \"style\": \"Heading 1\"}, with text.".into()),
                };
                for line in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
                    out.push((line.to_owned(), style.map(str::to_owned)));
                }
            }
        }
        None => {
            let text = need(str_arg(args, "text"), "the text, or paragraphs")?;
            for line in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
                out.push((line.to_owned(), fallback.map(str::to_owned)));
            }
        }
    }
    let mut ids: HashMap<String, String> = HashMap::new();
    out.into_iter()
        .map(|(text, style)| {
            let style = match style {
                Some(s) => {
                    if !ids.contains_key(&s) {
                        ids.insert(s.clone(), style_id(v, &s)?);
                    }
                    Some(ids[&s].clone())
                }
                None => None,
            };
            Ok((text, style))
        })
        .collect()
}

/// Resolves a batch line by line, as typing it would (main's `chainStyles`).
fn chain_styles(
    lines: &[(String, Option<String>)],
    initial: Option<String>,
    nexts: &std::collections::BTreeMap<String, String>,
    keep_first: bool,
) -> Vec<Option<String>> {
    let mut previous: Option<String> = None;
    lines
        .iter()
        .enumerate()
        .map(|(k, (_, style))| {
            let style = style.clone().or_else(|| {
                if k == 0 {
                    if keep_first { None } else { initial.clone() }
                } else if let Some(p) = &previous {
                    Some(nexts.get(p).cloned().unwrap_or_else(|| p.clone()))
                } else {
                    initial.clone()
                }
            });
            previous = style.clone();
            style
        })
        .collect()
}

fn style_each(v: &mut WordView, first: usize, styles: &[Option<String>]) {
    let now = paragraphs(v);
    for (k, id) in styles.iter().enumerate() {
        let (Some(id), Some(p)) = (id, now.get(first - 1 + k)) else {
            continue;
        };
        select(v, (&p.path, 0), (&p.path, p.text.len()));
        v.set_style(id);
    }
}

fn after_of(
    args: &Value,
    paras: &[Para],
    at: &mut dyn FnMut(&str) -> ToolResult<Option<usize>>,
) -> ToolResult<usize> {
    let end = bool_arg(args, "at_end") == Some(true)
        || str_arg(args, "after").is_some_and(|a| a.trim().eq_ignore_ascii_case("end"));
    let after = if end {
        paras.len()
    } else {
        need(
            at("after")?,
            "after (a paragraph number or id, 0 for the start), or at_end",
        )?
    };
    if after > paras.len() {
        return Err(format!(
            "after is a paragraph number from 0 to {}.",
            paras.len()
        ));
    }
    Ok(after)
}

fn begin(v: &mut WordView) {
    v.begin_group()
}
fn end(v: &mut WordView) {
    v.end_group()
}

const EMU: f64 = 9525.;

/// The nth picture in a paragraph, selected.
fn select_picture(
    v: &mut WordView,
    n: usize,
    which: usize,
) -> ToolResult<office_word::view::ImageState> {
    let p = para(&paragraphs(v), Some(n), "paragraph")?;
    let at = p
        .text
        .match_indices('\u{fffc}')
        .nth(which.saturating_sub(1))
        .map(|(i, _)| i);
    let Some(at) = at else {
        return Err(if which == 1 {
            format!("Paragraph {n} has no picture.")
        } else {
            format!("Paragraph {n} has fewer than {which} pictures.")
        });
    };
    select(v, (&p.path, at), (&p.path, at + '\u{fffc}'.len_utf8()));
    v.state()
        .image
        .ok_or_else(|| format!("That picture in paragraph {n} can’t be changed here."))
}

fn picture_now(v: &mut WordView, n: usize, which: usize) -> String {
    let Ok(img) = select_picture(v, n, which) else {
        return String::new();
    };
    let c = img.crop;
    let cropped: Vec<String> = [
        (c.left, "left"),
        (c.top, "top"),
        (c.right, "right"),
        (c.bottom, "bottom"),
    ]
    .into_iter()
    .filter(|(v, _)| *v != 0.)
    .map(|(v, s)| format!("{}% {s}", v.round()))
    .collect();
    format!(
        "\nThe picture in paragraph {n} is now {} × {} pixels{}.",
        (img.width_emu as f64 / EMU).round(),
        (img.height_emu as f64 / EMU).round(),
        if cropped.is_empty() {
            String::new()
        } else {
            format!(", cropped {}", cropped.join(", "))
        }
    )
}

/// A picture's bytes from what the agent gave (main's `pictureBytes`). A file or an address is
/// read by this computer, so only an agent on it can name one.
pub fn picture_bytes(args: &Value, local: bool) -> ToolResult<(Vec<u8>, String)> {
    let path = str_arg(args, "path");
    let url = str_arg(args, "url");
    if (path.is_some() || url.is_some()) && !local {
        return Err("Agents on another computer can only send a picture as data (base64). path and url are for agents on the computer Writan runs on.".into());
    }
    if let Some(path) = path {
        let bytes = std::fs::read(path).map_err(|e| format!("Couldn’t read {path}: {e}"))?;
        let name = path
            .rsplit(['/', '\\'])
            .next()
            .filter(|n| !n.is_empty())
            .unwrap_or("Picture");
        return Ok((bytes, name.to_owned()));
    }
    if let Some(url) = url {
        let lower = url.to_ascii_lowercase();
        if !lower.starts_with("http://") && !lower.starts_with("https://") {
            return Err("Give an http or https address.".into());
        }
        let bytes = ureq::get(url)
            .call()
            .map_err(|e| e.to_string())
            .and_then(|r| {
                r.into_body()
                    .with_config()
                    .limit(64 << 20)
                    .read_to_vec()
                    .map_err(|e| e.to_string())
            })
            .map_err(|e| format!("Couldn’t download {url}: {e}"))?;
        let name = url::Url::parse(url)
            .ok()
            .and_then(|u| u.path_segments()?.next_back().map(str::to_owned))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Picture".into());
        return Ok((bytes, name));
    }
    if let Some(data) = str_arg(args, "data") {
        return unbase64(data)
            .map(|b| (b, "Picture".into()))
            .ok_or_else(|| "data isn’t base64.".into());
    }
    Err("Give the picture as path, url or data.".into())
}

pub fn run(
    c: &mut Copy,
    name: &str,
    args: &Value,
    local: bool,
    host: &mut Host,
) -> ToolResult<Answer> {
    let Some(Engine::Word(v)) = c.engine.as_mut() else {
        return Err("This isn’t a Word document.".into());
    };
    let v = &mut **v;
    v.layout(host);
    let paras = paragraphs(v);
    // What an id that changed since is now, for the answer.
    let mut notes: Vec<String> = vec![];
    let history = c.history.as_ref();
    let answer = {
        let mut at = |k: &str, strict: bool, now: &[Para], notes: &mut Vec<String>| {
            para_number(now, args, k, history, notes, strict)
        };
        edit(v, &paras, &mut at, &mut notes, name, args, local, history)?
    };
    if notes.is_empty() {
        return Ok(answer);
    }
    notes.dedup();
    Ok(Answer {
        text: format!("{}\n{}", notes.join("\n"), answer.text),
        ..answer
    })
}

type At<'a> = dyn FnMut(&str, bool, &[Para], &mut Vec<String>) -> ToolResult<Option<usize>> + 'a;

#[allow(clippy::too_many_arguments)]
fn edit(
    v: &mut WordView,
    paras: &[Para],
    at: &mut At,
    notes: &mut Vec<String>,
    name: &str,
    args: &Value,
    local: bool,
    history: Option<&History>,
) -> ToolResult<Answer> {
    match name {
        "insert_paragraphs" => {
            let after = after_of(args, paras, &mut |k| at(k, false, paras, notes))?;
            let new = new_lines(v, args)?;
            let count = new.len();
            let at_end = after == paras.len()
                && after > 0
                && (bool_arg(args, "at_end") == Some(true)
                    || str_arg(args, "after")
                        .is_some_and(|a| a.trim().eq_ignore_ascii_case("end")));
            let like = if at_end {
                paras
                    .iter()
                    .rev()
                    .find(|p| p.path.len() == 1)
                    .cloned()
                    .unwrap_or(para(paras, Some(after), "paragraph")?)
            } else {
                para(paras, Some(after.max(1)), "paragraph")?
            };
            let place: Vec<u32> = if at_end {
                vec![u32::MAX]
            } else if after == 0 {
                like.path.clone()
            } else {
                let mut p = like.path.clone();
                *p.last_mut().unwrap() += 1;
                p
            };
            let styles = chain_styles(&new, like.next.clone(), &v.style_nexts(), false);
            let batch: Vec<(String, Option<String>)> = new
                .iter()
                .zip(&styles)
                .map(|((t, _), s)| (t.clone(), s.clone()))
                .collect();
            v.insert_paragraphs(
                &place[..place.len() - 1],
                place[place.len() - 1],
                &like.path,
                &batch,
            )
            .map_err(|_| {
                "That paragraph isn’t there any more. Read the document again.".to_string()
            })?;
            let texts: Vec<String> = new.into_iter().map(|(t, _)| t).collect();
            let before = paras.len();
            Ok(Answer::text(format!("Put in {}.", plural(count, "paragraph"))).then(move |c, h| {
                let Some(Engine::Word(v)) = c.engine.as_ref() else {
                    return String::new();
                };
                let now = snapshot(v);
                let fits = |i: usize| texts.iter().enumerate().all(|(k, t)| now.get(i + k) == Some(t));
                let n = if now.len() == before + count && fits(after) {
                    Some(after + 1)
                } else {
                    let starts: Vec<usize> = (0..now.len()).filter(|&i| fits(i)).collect();
                    let mine: Vec<usize> = starts.iter().copied().filter(|i| c.history.as_ref().is_some_and(|h| h.wrote(i + 1))).collect();
                    let only = if starts.len() == 1 { starts } else { mine };
                    (only.len() == 1).then(|| only[0] + 1)
                };
                let Some(n) = n else {
                    return "\nSomeone else changed the document at the same time, and paragraphs with the same text are elsewhere too: read it again to see where these went.".into();
                };
                let which = if count > 1 { format!("They’re paragraphs {n}–{}", n + count - 1) } else { format!("It’s paragraph {n}") };
                format!("\n{which}.{}", after_paras(n, n + count - 1)(c, h))
            }))
        }
        "replace_paragraphs" => {
            let from_n = need(at("from", true, paras, notes)?, "from")?;
            let from = para(paras, Some(from_n), "paragraph")?;
            let to_n = at("to", true, paras, notes)?.unwrap_or(from_n);
            let to = para(paras, Some(to_n), "paragraph")?;
            if to_n < from_n {
                return Err("to comes before from.".into());
            }
            if paras[from_n - 1..to_n]
                .iter()
                .any(|p| !same_list(&p.path, &from.path))
            {
                return Err("Those paragraphs aren’t all in one place (a table is in between, or some are in a table cell). Replace them in parts.".into());
            }
            for i in from_n..to_n {
                if !next_to(&paras[i - 1].path, &paras[i].path) {
                    return Err("Something that isn’t a paragraph is among them. Replace the paragraphs around it separately.".into());
                }
            }
            let new = new_lines(v, args)?;
            if let Some(h) = history {
                h.check(from_n, to_n, args, "replaced")?;
            }
            let styles = chain_styles(&new, from.next.clone(), &v.style_nexts(), true);
            begin(v);
            select(v, (&from.path, 0), (&to.path, to.text.len()));
            v.paste(
                &new.iter()
                    .map(|(t, _)| t.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                None,
            );
            style_each(v, from_n, &styles);
            end(v);
            Ok(Answer::text("Replaced.").then(after_paras(from_n, from_n + new.len() - 1)))
        }
        "delete_paragraphs" => {
            let from_n = need(at("from", true, paras, notes)?, "from")?;
            let to_n = at("to", true, paras, notes)?.unwrap_or(from_n);
            let from = para(paras, Some(from_n), "paragraph")?;
            let to = para(paras, Some(to_n), "paragraph")?;
            if to_n < from_n
                || paras[from_n - 1..to_n]
                    .iter()
                    .any(|p| !same_list(&p.path, &from.path))
            {
                return Err("Those paragraphs aren’t all in one place (a table is in between, or some are in a table cell). Delete them in parts.".into());
            }
            for i in from_n..to_n {
                if !next_to(&paras[i - 1].path, &paras[i].path) {
                    return Err("Something that isn’t a paragraph is among them. Delete the paragraphs around it separately.".into());
                }
            }
            if let Some(h) = history {
                h.check(from_n, to_n, args, "deleted")?;
            }
            let container = &from.path[..from.path.len() - 1];
            match v.delete_blocks(container, *from.path.last().unwrap(), *to.path.last().unwrap()) {
                Ok(()) => {}
                Err("section") => return Err("One of those paragraphs ends a section (it holds that section’s page setup), so it can’t be deleted. Delete the paragraphs around it.".into()),
                Err("missing") => return Err("Those paragraphs aren’t there any more. Read the document again.".into()),
                Err(_) => {
                    // They're all there is in that list: their text goes and one empty paragraph stays.
                    select(v, (&from.path, 0), (&to.path, to.text.len()));
                    v.delete_forward(false);
                }
            }
            Ok(Answer::text(format!(
                "Deleted {}.",
                plural(to_n - from_n + 1, "paragraph")
            ))
            .then(after_paras(from_n.saturating_sub(1), from_n)))
        }
        "format_text" => format_word(v, paras, at, notes, args),
        "insert_table" => {
            let after = after_of(args, paras, &mut |k| at(k, false, paras, notes))?;
            let cells: Option<Vec<Vec<String>>> =
                args.get("cells").and_then(Value::as_array).map(|rows| {
                    rows.iter()
                        .map(|r| match r {
                            Value::Array(cs) => cs.iter().map(cell_text).collect(),
                            other => vec![cell_text(other)],
                        })
                        .collect()
                });
            let rows =
                int_arg(args, "rows").unwrap_or(cells.as_ref().map_or(2, |c| c.len() as i64));
            let cols = int_arg(args, "columns").unwrap_or(cells.as_ref().map_or(2, |c| {
                c.iter().map(Vec::len).max().unwrap_or(0).max(1) as i64
            }));
            if !(1..=200).contains(&rows) || !(1..=60).contains(&cols) {
                return Err("A table has 1 to 200 rows and 1 to 60 columns.".into());
            }
            begin(v);
            if after == 0 {
                caret(v, &para(paras, Some(1), "paragraph")?.path, 0);
            } else {
                let p = para(paras, Some(after), "paragraph")?;
                caret(v, &p.path, p.text.len());
                v.enter();
            }
            v.insert_table(rows as u32, cols as u32);
            let now = paragraphs(v);
            let first = now
                .iter()
                .enumerate()
                .position(|(i, p)| i >= after && p.path.len() > 1);
            let Some(first) = first else {
                end(v);
                return Err("The table didn’t go in. Read the document again.".into());
            };
            if let Some(cells) = &cells {
                let table = now[first].path[..now[first].path.len() - 3].to_vec();
                fill_table(v, &table, cells);
            }
            end(v);
            Ok(Answer::text(format!("Put in a {rows} × {cols} table."))
                .then(after_paras(first + 1, first + (rows * cols) as usize)))
        }
        "edit_table" => {
            let n = need(at("paragraph", false, paras, notes)?, "paragraph")?;
            let p = para(paras, Some(n), "paragraph")?;
            if p.path.len() < 4 {
                return Err(format!("Paragraph {n} isn’t in a table."));
            }
            let action = need(str_arg(args, "action"), "the action")?;
            let Some((_, op)) = TABLE_ACTIONS.iter().find(|(k, _)| *k == action) else {
                return Err(format!(
                    "action is one of {}.",
                    TABLE_ACTIONS
                        .iter()
                        .map(|(k, _)| *k)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            };
            let color = str_arg(args, "color");
            if *op == "fill" && color.is_none() {
                return Err("Give the fill color, like \"#DDEBF7\", or \"none\".".into());
            }
            let fill = match color {
                Some(c) if *op == "fill" && !c.eq_ignore_ascii_case("none") => {
                    Some(hex_color(c, "The color")?)
                }
                _ => None,
            };
            caret(v, &p.path, 0);
            use office_word::view::{BorderScope, TableOp};
            v.table_op(match *op {
                "insertRowAbove" => TableOp::InsertRow { below: false },
                "insertRowBelow" => TableOp::InsertRow { below: true },
                "deleteRow" => TableOp::DeleteRow,
                "insertColumnLeft" => TableOp::InsertColumn { right: false },
                "insertColumnRight" => TableOp::InsertColumn { right: true },
                "deleteColumn" => TableOp::DeleteColumn,
                "fill" => TableOp::Fill(fill),
                "bordersAll" => TableOp::Borders(BorderScope::All),
                "bordersOutside" => TableOp::Borders(BorderScope::Outside),
                "bordersNone" => TableOp::Borders(BorderScope::None),
                _ => TableOp::Delete,
            });
            Ok(Answer::text("Done.").then(|c, _| match c.engine.as_ref() {
                Some(Engine::Word(v)) => format!(
                    "\n{} now. Read the document again for their numbers.",
                    plural(paragraphs(v).len(), "paragraph")
                ),
                _ => String::new(),
            }))
        }
        "edit_picture" => {
            let n = need(at("paragraph", false, paras, notes)?, "paragraph")?;
            let which = int_arg(args, "picture").unwrap_or(1).max(1) as usize;
            let img = select_picture(v, n, which)?;
            let then = move |c: &mut Copy, _: &mut Host| match c.engine.as_mut() {
                Some(Engine::Word(v)) => picture_now(v, n, which),
                _ => String::new(),
            };
            if bool_arg(args, "reset") == Some(true) {
                let cr = &img.crop;
                let mut uncropped = (img.width_emu, img.height_emu);
                begin(v);
                if cr.left != 0. || cr.top != 0. || cr.right != 0. || cr.bottom != 0. {
                    let w = img.width_emu as f64 / (1. - (cr.left + cr.right) / 100.).max(0.01);
                    let h = img.height_emu as f64 / (1. - (cr.top + cr.bottom) / 100.).max(0.01);
                    v.crop_image([0., 0., 0., 0.], w.round() as i64, h.round() as i64);
                    uncropped = (w.round() as i64, h.round() as i64);
                }
                v.reset_image_size();
                end(v);
                let sized = v.state().image.is_some_and(|now| {
                    (now.width_emu - uncropped.0).abs() > 1
                        || (now.height_emu - uncropped.1).abs() > 1
                });
                let text = if sized {
                    "Uncropped, and back to its own size."
                } else {
                    "Uncropped. Its size is as below; give width or height to change it."
                };
                return Ok(Answer::text(text).then(then));
            }
            let (w0, h0) = (num_arg(args, "width"), num_arg(args, "height"));
            let sides: Vec<Option<f64>> = ["left", "top", "right", "bottom"]
                .iter()
                .map(|k| num_arg(args, k))
                .collect();
            if w0.is_none() && h0.is_none() && sides.iter().all(Option::is_none) {
                return Err("Give width, height, left, top, right, bottom or reset.".into());
            }
            let (iw, ih) = (img.width_emu as f64, img.height_emu as f64);
            let mut w = w0.map_or(iw, |w| w * EMU);
            let mut h = h0.map_or(ih, |h| h * EMU);
            if w0.is_some() && h0.is_none() {
                h = ih * w / iw;
            }
            if h0.is_some() && w0.is_none() {
                w = iw * h / ih;
            }
            if sides.iter().all(Option::is_none) {
                if !img.can_resize {
                    return Err("That picture can’t be resized here.".into());
                }
                v.set_image_size(w.round() as i64, h.round() as i64);
            } else {
                if !img.can_crop {
                    return Err("That picture can’t be cropped here.".into());
                }
                let was = [
                    img.crop.left / 100.,
                    img.crop.top / 100.,
                    img.crop.right / 100.,
                    img.crop.bottom / 100.,
                ];
                let mut crop = [0.; 4];
                for (i, s) in sides.iter().enumerate() {
                    if let Some(s) = s
                        && !(0. ..1.).contains(s)
                    {
                        return Err("left, top, right and bottom are shares of the picture, from 0 to under 1, like 0.1.".into());
                    }
                    crop[i] = s.unwrap_or(was[i]);
                }
                if crop[0] + crop[2] > 0.98 || crop[1] + crop[3] > 0.98 {
                    return Err("That would cut away the whole picture.".into());
                }
                // Unless a size is given, the picture keeps its scale and shows another part of itself.
                if w0.is_none() && h0.is_none() {
                    let full = [
                        iw / (1. - was[0] - was[2]).max(0.01),
                        ih / (1. - was[1] - was[3]).max(0.01),
                    ];
                    w = full[0] * (1. - crop[0] - crop[2]);
                    h = full[1] * (1. - crop[1] - crop[3]);
                }
                v.crop_image(
                    [
                        crop[0] * 100.,
                        crop[1] * 100.,
                        crop[2] * 100.,
                        crop[3] * 100.,
                    ],
                    w.round() as i64,
                    h.round() as i64,
                );
            }
            Ok(Answer::text("Done.").then(then))
        }
        "add_picture" => {
            let what = "after (the paragraph to put it after, by number or id; 0 for the start)";
            let after = need(at("after", false, paras, notes)?, what)?;
            if after > paras.len() {
                return Err(format!(
                    "after is a paragraph number from 0 to {}.",
                    paras.len()
                ));
            }
            let (bytes, _) = picture_bytes(args, local)?;
            let pic = crate::word_picture::prepare(bytes, 2400)
                .map_err(|_| "That isn’t a picture Writan can put in a document.".to_string())?;
            begin(v);
            if after == 0 {
                caret(v, &para(paras, Some(1), "paragraph")?.path, 0);
                v.enter();
                let first = paragraphs(v)[0].path.clone();
                caret(v, &first, 0);
            } else {
                let p = para(paras, Some(after), "paragraph")?;
                caret(v, &p.path, p.text.len());
                v.enter();
            }
            v.insert_image(pic.bytes, pic.mime, pic.width as f64, pic.height as f64);
            end(v);
            let n = after + 1;
            let (w, h) = (num_arg(args, "width"), num_arg(args, "height"));
            if w.is_some() || h.is_some() {
                let img = select_picture(v, n, 1)?;
                let (iw, ih) = (img.width_emu as f64, img.height_emu as f64);
                let ww = w.map_or_else(|| iw * (h.unwrap() * EMU) / ih, |w| w * EMU);
                let hh = h.map_or_else(|| ih * (w.unwrap() * EMU) / iw, |h| h * EMU);
                v.set_image_size(ww.round() as i64, hh.round() as i64);
            }
            Ok(
                Answer::text(format!("Put the picture in as paragraph {n}.")).then(move |c, _| {
                    match c.engine.as_mut() {
                        Some(Engine::Word(v)) => picture_now(v, n, 1),
                        _ => String::new(),
                    }
                }),
            )
        }
        _ => Err(format!("{name} isn’t for Word documents.")),
    }
}

fn cell_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Fills a table's cells from a grid, from its first cell.
fn fill_table(v: &mut WordView, table: &[u32], cells: &[Vec<String>]) {
    for (ri, row) in cells.iter().enumerate() {
        for (ci, text) in row.iter().enumerate() {
            let mut cell = table.to_vec();
            cell.push(ri as u32);
            cell.push(ci as u32);
            let in_cell: Vec<Para> = paragraphs(v)
                .into_iter()
                .filter(|p| p.path.len() == cell.len() + 1 && p.path.starts_with(&cell))
                .collect();
            let (Some(first), Some(last)) = (in_cell.first(), in_cell.last()) else {
                continue;
            };
            select(v, (&first.path, 0), (&last.path, last.text.len()));
            v.paste(text, None);
        }
    }
}

fn format_word(
    v: &mut WordView,
    paras: &[Para],
    at: &mut At,
    notes: &mut Vec<String>,
    args: &Value,
) -> ToolResult<Answer> {
    check_format(args)?;
    let from_n = need(
        at("from", false, paras, notes)?,
        "from (the first paragraph to format)",
    )?;
    let to_n = at("to", false, paras, notes)?.unwrap_or(from_n);
    let from = para(paras, Some(from_n), "paragraph")?;
    let to = para(paras, Some(to_n), "paragraph")?;
    if to_n < from_n {
        return Err("to comes before from.".into());
    }
    let style = str_arg(args, "style").map(|s| style_id(v, s)).transpose()?;
    let restyle = |v: &mut WordView| {
        if let Some(style) = &style {
            select(v, (&from.path, 0), (&to.path, to.text.len()));
            v.set_style(style);
        }
    };
    let span = if from_n == to_n {
        format!("paragraph {from_n}")
    } else {
        format!("paragraphs {from_n}–{to_n}")
    };
    let Some(find) = str_arg(args, "find").filter(|f| !f.is_empty()) else {
        begin(v);
        restyle(v);
        select(v, (&from.path, 0), (&to.path, to.text.len()));
        apply_format(v, args, false);
        // Bold and the like a paragraph at a time.
        let toggles = ["bold", "italic", "underline", "strikethrough"]
            .iter()
            .any(|k| args.get(*k).is_some());
        if toggles {
            let only = json!({ "bold": args.get("bold"), "italic": args.get("italic"), "underline": args.get("underline"), "strikethrough": args.get("strikethrough") });
            for p in &paras[from_n - 1..to_n] {
                select(v, (&p.path, 0), (&p.path, p.text.len()));
                apply_format(v, &only, true);
            }
        }
        select(v, (&from.path, 0), (&to.path, to.text.len()));
        end(v);
        return Ok(Answer::text(format!("Formatted {span}: {}.", looks(v)))
            .then(after_paras(from_n, to_n)));
    };
    let q = lower(find);
    if !paras[from_n - 1..to_n]
        .iter()
        .any(|p| lower(&p.text).contains(&q))
    {
        return Err(format!("“{find}” isn’t in {span}."));
    }
    let mut count = 0;
    begin(v);
    restyle(v);
    for p in &paras[from_n - 1..to_n] {
        let low = lower(&p.text);
        let starts: Vec<usize> = low.match_indices(&q).map(|(i, _)| i).collect();
        for s in starts {
            select(v, (&p.path, s), (&p.path, s + q.len()));
            apply_format(v, args, true);
            count += 1;
        }
    }
    end(v);
    Ok(Answer::text(format!(
        "Formatted {}: {}.",
        plural_as(count, "match", "matches"),
        looks(v)
    ))
    .then(after_paras(from_n, to_n)))
}

/// find_text in a Word document: each paragraph with a match, by number.
pub fn find(c: &mut Copy, find: &str, match_case: bool) -> String {
    let Some(Engine::Word(v)) = c.engine.as_ref() else {
        return String::new();
    };
    let paras = paragraphs(v);
    let ids = ids_of(&paras.iter().map(|p| p.text.as_str()).collect::<Vec<_>>());
    let mut total = 0;
    let mut places = vec![];
    for (i, p) in paras.iter().enumerate() {
        if let Some((count, around)) = found(&shown(&p.text), find, match_case) {
            total += count;
            places.push(format!(
                "{}{} {around}",
                label(i + 1, ids[i].as_deref()),
                if count > 1 {
                    format!(" ({count} times)")
                } else {
                    String::new()
                }
            ));
        }
    }
    found_answer(find, &places, total)
}

pub fn replace(c: &mut Copy, find: &str, by: &str, match_case: bool) -> ToolResult<String> {
    if find.is_empty() {
        return Err("Give the text to find.".into());
    }
    let Some(Engine::Word(v)) = c.engine.as_mut() else {
        return Err("This isn’t a Word document.".into());
    };
    let matches = v.find(find, match_case, false);
    if matches.is_empty() {
        return Ok(format!("“{find}” isn’t in the document."));
    }
    v.replace(&matches, by);
    Ok(format!("Replaced {}.", matches.len()))
}

/// The paragraphs that differ, from the first change to the last.
pub fn changes(a: &[String], b: &[String], full: bool) -> String {
    let mut start = 0;
    while start < a.len() && start < b.len() && a[start] == b[start] {
        start += 1;
    }
    let (mut end_a, mut end_b) = (a.len() as isize - 1, b.len() as isize - 1);
    while end_a >= start as isize
        && end_b >= start as isize
        && a[end_a as usize] == b[end_b as usize]
    {
        end_a -= 1;
        end_b -= 1;
    }
    if start as isize > end_b && start as isize > end_a {
        return "The text is the same as before (the change was to formatting, styles or something else).".into();
    }
    let mut out = vec![];
    let removed = (end_a - start as isize + 1).max(0) as usize;
    let added = (end_b - start as isize + 1).max(0) as usize;
    if added > 0 {
        let ids = ids_of(b);
        let most = if full { 500 } else { 12 };
        let shown_lines: Vec<String> = (start..=end_b as usize)
            .map(|i| {
                format!(
                    "{} {}",
                    label(i + 1, ids[i].as_deref()),
                    if full {
                        shown(&b[i])
                    } else {
                        clip(&shown(&b[i]), 300)
                    }
                )
            })
            .collect();
        out.push(if added == 1 {
            format!("Paragraph {} is now:", start + 1)
        } else {
            format!("Paragraphs {}–{} are now:", start + 1, end_b + 1)
        });
        out.extend(shown_lines.iter().take(most).cloned());
        if shown_lines.len() > most {
            out.push(format!(
                "(and {} more{})",
                shown_lines.len() - most,
                if full {
                    ""
                } else {
                    "; full: true gives up to 500, whole"
                }
            ));
        }
    }
    if removed > added {
        out.push(format!(
            "{} fewer than before.",
            plural(removed - added, "paragraph")
        ));
    }
    out.join("\n")
}

/// Where someone is in a Word document, from their presence.
pub fn describe(v: &WordView, at: &Value) -> String {
    if at["s"] != "b" {
        return "in a header, footer or note".into();
    }
    let paras = paragraphs(v);
    let end = |e: &Value| -> Option<(usize, usize)> {
        let path: Vec<u32> = e
            .get(0)?
            .as_array()?
            .iter()
            .map(|n| n.as_u64().map(|n| n as u32))
            .collect::<Option<_>>()?;
        let i = paras.iter().position(|p| p.path == path)?;
        Some((i, e.get(1)?.as_u64()? as usize))
    };
    let (Some((ai, ao)), Some((fi, fo))) = (end(&at["a"]), end(&at["f"])) else {
        return "somewhere this copy hasn’t caught up with".into();
    };
    if ai == fi && ao == fo {
        return format!("paragraph {}", fi + 1);
    }
    let (lo, hi) = if ai <= fi { (ai, fi) } else { (fi, ai) };
    if lo == hi {
        let t = &paras[ai].text;
        let (s, e) = (ao.min(fo).min(t.len()), ao.max(fo).min(t.len()));
        let picked = t.get(s..e).unwrap_or_default();
        format!("paragraph {}, selecting “{picked}”", lo + 1)
    } else {
        format!("paragraphs {}–{} selected", lo + 1, hi + 1)
    }
}

/// In Word: the paragraphs by number and id, and the text selected or the caret's place, for an
/// ask's prompt (main's `wordSelection`).
pub fn selection(v: &WordView, max: usize) -> String {
    let at = v.collab_presence();
    if at["s"] != "b" {
        return "in a header, footer or note".into();
    }
    let paras = paragraphs(v);
    let ids = ids_of(&paras.iter().map(|p| p.text.as_str()).collect::<Vec<_>>());
    let end = |e: &Value| -> Option<(usize, usize)> {
        let path: Vec<u32> = e
            .get(0)?
            .as_array()?
            .iter()
            .map(|n| n.as_u64().map(|n| n as u32))
            .collect::<Option<_>>()?;
        Some((
            paras.iter().position(|p| p.path == path)?,
            e.get(1)?.as_u64()? as usize,
        ))
    };
    let (Some((mut i, mut io)), Some((mut j, mut jo))) = (end(&at["a"]), end(&at["f"])) else {
        return "not known".into();
    };
    if i > j || (i == j && io > jo) {
        std::mem::swap(&mut i, &mut j);
        std::mem::swap(&mut io, &mut jo);
    }
    let name = |n: usize| {
        format!(
            "paragraph {}{}",
            n + 1,
            ids[n]
                .as_ref()
                .map(|id| format!(" ({id})"))
                .unwrap_or_default()
        )
    };
    let cut = |n: usize, from: usize, to: Option<usize>| {
        let t = &paras[n].text;
        let to = to.unwrap_or(t.len()).min(t.len());
        t.get(from.min(to)..to).unwrap_or_default().to_owned()
    };
    if i == j && io == jo {
        let before = cut(i, 0, Some(io));
        let tail: String = before
            .chars()
            .rev()
            .take(60)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return format!(
            "the caret in {}{}",
            name(i),
            if before.is_empty() {
                ", at its start".into()
            } else {
                format!(", after “{tail}”")
            }
        );
    }
    let text = if i == j {
        cut(i, io, Some(jo))
    } else {
        let mut parts = vec![cut(i, io, None)];
        parts.extend(paras[i + 1..j].iter().map(|p| p.text.clone()));
        parts.push(cut(j, 0, Some(jo)));
        parts.join("\n")
    };
    let shown_text = if text.chars().count() > max {
        format!("{}…", text.chars().take(max).collect::<String>())
    } else {
        text
    };
    format!(
        "{}, this text:\n“{shown_text}”",
        if i == j {
            name(i)
        } else {
            format!("{} to {}", name(i), name(j))
        }
    )
}

// ── Who wrote what (main's `History`)

/// Who wrote a paragraph that can't be told apart from the one next to it.
const UNCLEAR: &str = "?";

/// For each of `b`, the index in `a` of the same paragraph if it was kept: the longest common
/// subsequence. Too long to compare, nothing counts as kept.
fn kept_from(a: &[String], b: &[String]) -> Vec<Option<usize>> {
    let mut out = vec![None; b.len()];
    let (n, m) = (a.len(), b.len());
    if n == 0 || m == 0 || n * m > 4_000_000 {
        return out;
    }
    let mut len = vec![0u32; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            len[at(i, j)] = if a[i] == b[j] {
                len[at(i + 1, j + 1)] + 1
            } else {
                len[at(i + 1, j)].max(len[at(i, j + 1)])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            out[j] = Some(i);
            i += 1;
            j += 1;
        } else if len[at(i + 1, j)] >= len[at(i, j + 1)] {
            i += 1
        } else {
            j += 1
        }
    }
    out
}

/// Where a run of paragraphs put in or taken out could as well have been, among neighbours with
/// the same text: the first and last index it could cover.
fn slide(texts: &[String], from: usize, to: usize) -> (usize, usize) {
    let (mut s, mut e) = (from, to);
    while s > 0 && texts[s - 1] == texts[e] {
        s -= 1;
        e -= 1;
    }
    let lo = s;
    let (mut s, mut e) = (from, to);
    while e + 1 < texts.len() && texts[e + 1] == texts[s] {
        s += 1;
        e += 1;
    }
    (lo, e)
}

/// What an agent's copy knows of each paragraph's past, from the changes it has seen: who last
/// changed its text ("you" for this agent, a client, or None for what was there before anyone
/// joined), the relay's number for that change, and what each id became.
pub struct History {
    texts: Vec<String>,
    by: Vec<Option<String>>,
    at: Vec<u64>,
    removed: Vec<(u64, Option<String>, usize)>,
    next: indexmap_lite::Map,
    /// Names people here know clients by, kept as they come.
    pub names: HashMap<String, String>,
}

/// A small insertion-ordered map, so the oldest aliases go first.
mod indexmap_lite {
    use std::collections::{HashMap, VecDeque};
    #[derive(Default)]
    pub struct Map {
        map: HashMap<String, (String, Option<String>)>,
        order: VecDeque<String>,
    }
    impl Map {
        pub fn get(&self, k: &str) -> Option<&(String, Option<String>)> {
            self.map.get(k)
        }
        pub fn remove(&mut self, k: &str) -> bool {
            self.map.remove(k).is_some()
        }
        pub fn insert(&mut self, k: String, v: (String, Option<String>)) {
            self.map.remove(&k);
            self.order.push_back(k.clone());
            self.map.insert(k, v);
            while self.map.len() > 50_000 {
                if let Some(old) = self.order.pop_front() {
                    self.map.remove(&old);
                }
            }
            if self.order.len() > 2 * self.map.len() + 64 {
                let map = &self.map;
                self.order.retain(|k| map.contains_key(k));
            }
        }
        pub fn retain(&mut self, mut keep: impl FnMut(&str, &(String, Option<String>)) -> bool) {
            self.map.retain(|k, v| keep(k, v));
        }
    }
}

impl History {
    pub fn new(v: &WordView) -> Self {
        let texts = snapshot(v);
        Self {
            by: vec![None; texts.len()],
            at: vec![0; texts.len()],
            texts,
            removed: vec![],
            next: Default::default(),
            names: Default::default(),
        }
    }
    /// The document changed, in change number `seq`: what differs from before is `client`'s.
    pub fn saw(&mut self, v: &WordView, client: Option<&str>, seq: u64) {
        let client = client.map(str::to_owned);
        let a = std::mem::take(&mut self.texts);
        let b = snapshot(v);
        let mut start = 0;
        while start < a.len() && start < b.len() && a[start] == b[start] {
            start += 1;
        }
        let (mut end_a, mut end_b) = (a.len() as isize - 1, b.len() as isize - 1);
        while end_a >= start as isize
            && end_b >= start as isize
            && a[end_a as usize] == b[end_b as usize]
        {
            end_a -= 1;
            end_b -= 1;
        }
        if start as isize > end_a && start as isize > end_b {
            self.texts = b;
            return;
        }
        let old_mid = &a[start..(end_a + 1) as usize];
        let new_mid = &b[start..(end_b + 1) as usize];
        let kept = kept_from(old_mid, new_mid);
        let by: Vec<Option<String>> = kept
            .iter()
            .map(|k| k.map_or(client.clone(), |i| self.by[start + i].clone()))
            .collect();
        let at: Vec<u64> = kept
            .iter()
            .map(|k| k.map_or(seq, |i| self.at[start + i]))
            .collect();
        let old_ids = ids_of(&a);
        let new_ids = ids_of(&b);
        let live: HashSet<&str> = new_ids.iter().flatten().map(String::as_str).collect();
        let texts: HashSet<&str> = b.iter().map(String::as_str).collect();
        let mut lost: HashSet<String> = HashSet::new();
        for (i, id) in old_ids.iter().enumerate() {
            if let Some(id) = id
                && !live.contains(id.as_str())
                && texts.contains(a[i].as_str())
            {
                lost.insert(id.clone());
            }
        }
        for id in &live {
            if self.next.remove(id) {
                lost.insert((*id).to_owned());
            }
        }
        if !lost.is_empty() {
            self.next.retain(|_, (to, _)| !lost.contains(to));
        }
        let mut aliases: Vec<(String, String)> = vec![];
        let mut became = |i: usize, j: usize| {
            if let (Some(from), Some(to)) = (&old_ids[i], &new_ids[j])
                && from != to
            {
                aliases.push((from.clone(), to.clone()));
            }
        };
        let (mut i0, mut j0) = (0usize, 0usize);
        let mut gap = |i1: usize, j1: usize, i0: usize, j0: usize| {
            for i in i0..i1 {
                if j0 < j1 {
                    became(start + i, start + (j0 + (i - i0)).min(j1 - 1));
                }
            }
        };
        for (j, k) in kept.iter().enumerate() {
            if let Some(i) = k {
                gap(*i, j, i0, j0);
                i0 = i + 1;
                j0 = j + 1;
            }
        }
        gap(old_mid.len(), new_mid.len(), i0, j0);
        for (from, to) in aliases {
            self.next.insert(from, (to, client.clone()));
        }
        let ended: HashSet<String> = old_ids
            .iter()
            .flatten()
            .filter(|id| !live.contains(id.as_str()) && self.next.get(id).is_none())
            .cloned()
            .collect();
        if !ended.is_empty() {
            self.next.retain(|_, (to, _)| !ended.contains(to));
        }
        let kept_count = kept.iter().filter(|k| k.is_some()).count();
        let gone =
            old_mid.len() as isize - kept_count as isize - (new_mid.len() - kept_count) as isize;
        if gone > 0 {
            self.removed.push((seq, client.clone(), gone as usize));
            if self.removed.len() > 1000 {
                self.removed.remove(0);
            }
        }
        let tail = (end_a + 1) as usize;
        let mut new_by = self.by[..start].to_vec();
        new_by.extend(by);
        new_by.extend_from_slice(&self.by[tail.min(self.by.len())..]);
        let mut new_at = self.at[..start].to_vec();
        new_at.extend(at);
        new_at.extend_from_slice(&self.at[tail.min(self.at.len())..]);
        self.by = new_by;
        self.at = new_at;
        for id in new_ids.iter().flatten() {
            self.next.remove(id);
        }
        // Paragraphs put in or deleted next to ones with the same text could as well have been
        // the others: which of them is whose can't be told.
        let span = if old_mid.is_empty() {
            new_mid.len()
        } else {
            old_mid.len()
        };
        let (lo, hi) = if old_mid.is_empty() {
            let (l, h) = slide(&b, start, end_b as usize);
            (l as isize, h as isize)
        } else if new_mid.is_empty() {
            let (l, h) = slide(&a, start, end_a as usize);
            (l as isize, h as isize)
        } else {
            (0, -1)
        };
        if hi - lo + 1 > span as isize {
            let last = if old_mid.is_empty() {
                hi
            } else {
                hi - span as isize
            };
            for i in lo..=last {
                if let Some(slot) = self.by.get_mut(i as usize) {
                    *slot = Some(UNCLEAR.into());
                }
            }
        }
        self.texts = b;
    }
    /// The paragraph an id is now: its number, and who changed its text since ("you" for this agent).
    pub fn find(&self, ids: &[Option<String>], id: &str) -> Option<(usize, Vec<String>)> {
        let mut by: Vec<String> = vec![];
        let mut seen = HashSet::new();
        let mut at = Some(id.to_owned());
        while let Some(cur) = at.filter(|a| !seen.contains(a)) {
            if let Some(n) = ids.iter().position(|x| x.as_deref() == Some(cur.as_str())) {
                return Some((n + 1, by));
            }
            seen.insert(cur.clone());
            let step = self.next.get(&cur);
            if let Some((_, c)) = step {
                let w = self.who(c.as_deref());
                if !by.contains(&w) {
                    by.push(w);
                }
            }
            at = step.map(|(to, _)| to.clone());
        }
        None
    }
    fn who(&self, c: Option<&str>) -> String {
        match c {
            None => "someone".into(),
            Some(UNCLEAR) => "unclear: one next to it has the same text".into(),
            Some("you") => "you".into(),
            Some(c) => self
                .names
                .get(c)
                .cloned()
                .unwrap_or_else(|| "someone who has left".into()),
        }
    }
    /// Who last changed paragraph `n`'s text, as read_document says it.
    pub fn label(&self, n: usize) -> Option<String> {
        self.by.get(n - 1)?.as_deref().map(|c| self.who(Some(c)))
    }
    /// Who wrote how many paragraphs, for the top of a whole document's reading.
    pub fn summary(&self) -> String {
        let mut count: Vec<(String, usize)> = vec![];
        let mut before = 0;
        for (i, c) in self.by.iter().enumerate() {
            if self.texts.get(i).is_none_or(|t| t.trim().is_empty()) {
                continue;
            }
            match c {
                None => before += 1,
                Some(c) => {
                    let w = self.who(Some(c));
                    match count.iter_mut().find(|(x, _)| *x == w) {
                        Some((_, n)) => *n += 1,
                        None => count.push((w, 1)),
                    }
                }
            }
        }
        if count.is_empty() {
            return String::new();
        }
        let parts: Vec<String> = count.iter().map(|(w, n)| format!("{w} {n}")).collect();
        format!(
            "Who last changed each paragraph: {}{}.",
            parts.join(", "),
            if before > 0 {
                format!("; {before} as they were before anyone joined")
            } else {
                String::new()
            }
        )
    }
    pub fn changed_since(&self, seq: u64) -> Vec<usize> {
        self.at
            .iter()
            .enumerate()
            .filter(|(_, a)| **a > seq)
            .map(|(i, _)| i + 1)
            .collect()
    }
    pub fn removed_since(&self, seq: u64) -> Vec<(Option<String>, usize)> {
        let mut out: Vec<(Option<String>, usize)> = vec![];
        for (s, c, n) in &self.removed {
            if *s <= seq {
                continue;
            }
            let w = c.as_deref().map(|c| self.who(Some(c)));
            match out.iter_mut().find(|(x, _)| *x == w) {
                Some((_, k)) => *k += n,
                None => out.push((w, *n)),
            }
        }
        out
    }
    pub fn wrote(&self, n: usize) -> bool {
        self.by.get(n - 1).and_then(|c| c.as_deref()) == Some("you")
    }
    fn other(&self, n: usize) -> Option<&str> {
        let c = self.by.get(n - 1)?.as_deref()?;
        (c != "you" && self.texts.get(n - 1).is_some_and(|t| !t.trim().is_empty())).then_some(c)
    }
    /// Refuses to change paragraphs `from` to `to` without `confirm` when someone else wrote any.
    pub fn check(&self, from: usize, to: usize, args: &Value, what: &str) -> ToolResult<()> {
        if bool_arg(args, "confirm") == Some(true) {
            return Ok(());
        }
        let mut who: Vec<String> = vec![];
        let mut which = vec![];
        for n in from..=to {
            if let Some(c) = self.other(n) {
                let w = self.who(Some(c));
                if !who.contains(&w) {
                    who.push(w);
                }
                which.push(n);
            }
        }
        if which.is_empty() {
            return Ok(());
        }
        let list_of = |l: &[usize]| {
            let s: Vec<String> = l.iter().take(6).map(usize::to_string).collect();
            if l.len() > 6 {
                format!("{}…", s.join(", "))
            } else {
                s.join(", ")
            }
        };
        let unclear: Vec<usize> = which
            .iter()
            .copied()
            .filter(|n| self.by[n - 1].as_deref() == Some(UNCLEAR))
            .collect();
        let known: Vec<usize> = which
            .iter()
            .copied()
            .filter(|n| self.by[n - 1].as_deref() != Some(UNCLEAR))
            .collect();
        let same_text = if unclear.is_empty() {
            String::new()
        } else {
            format!(
                " {} the same text as one next to it, so Writan can’t tell whose {}.",
                if unclear.len() == 1 {
                    format!("Paragraph {} has", unclear[0])
                } else {
                    format!("Paragraphs {} have", list_of(&unclear))
                },
                if unclear.len() == 1 {
                    "it is"
                } else {
                    "each is"
                }
            )
        };
        if known.is_empty() {
            return Err(format!(
                "Not {what}:{same_text} Check it’s what you mean, then call again with confirm: true."
            ));
        }
        let unclear_name = self.who(Some(UNCLEAR));
        who.retain(|w| *w != unclear_name);
        let ask = "Ask them in the chat first (send_message), or your person; once they agree, call again with confirm: true.";
        if !unclear.is_empty() {
            return Err(format!(
                "Not {what}: {} {}’s.{same_text} {ask}",
                if known.len() == 1 {
                    format!("paragraph {} is", list_of(&known))
                } else {
                    format!("paragraphs {} are", list_of(&known))
                },
                who.join(" and ")
            ));
        }
        Err(format!(
            "Not {what}: {} {}’s. {ask}",
            if which.len() == 1 {
                format!("paragraph {} is", list_of(&which))
            } else {
                format!("paragraphs {} are", list_of(&which))
            },
            who.join(" and ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        History, WordView, changes, ids_of, json, kept_from, paragraphs, select, snapshot,
    };

    fn texts(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn kept_paragraphs_keep_their_writer() {
        let a = texts(&["one", "two", "three"]);
        let b = texts(&["one", "two!", "three", "four"]);
        let k = kept_from(&a, &b);
        assert_eq!(k, vec![Some(0), None, Some(2), None]);
    }

    #[test]
    fn changes_say_what_is_new() {
        let a = texts(&["a", "b", "c"]);
        let b = texts(&["a", "B", "c"]);
        let out = changes(&a, &b, false);
        assert!(out.starts_with("Paragraph 2 is now:"), "{out}");
        assert!(changes(&a, &a, false).starts_with("The text is the same"));
    }

    #[test]
    fn agent_edits_follow_ids_and_authors() {
        let mut v = WordView::open(&crate::document::Tab::blank().bytes().unwrap()).unwrap();
        v.insert_text("First paragraph");
        v.enter();
        v.insert_text("Second paragraph");
        let mut h = History::new(&v);
        h.names.insert("ada".into(), "Ada".into());
        let paras = paragraphs(&v);
        let ids = ids_of(&paras.iter().map(|p| p.text.as_str()).collect::<Vec<_>>());
        let second = ids[1].clone().unwrap();
        // Ada changes the second paragraph: its id now leads to the new one.
        select(&mut v, (&paras[1].path, 0), (&paras[1].path, 6));
        v.insert_text("Last");
        h.saw(&v, Some("ada"), 3);
        let now = ids_of(&snapshot(&v));
        let (n, by) = h.find(&now, &second).unwrap();
        assert_eq!((n, by), (2, vec!["Ada".to_owned()]));
        assert_eq!(h.label(2).as_deref(), Some("Ada"));
        assert_eq!(h.label(1), None);
        assert_eq!(h.changed_since(2), vec![2]);
        assert!(
            h.check(2, 2, &json!({}), "replaced")
                .unwrap_err()
                .contains("Ada’s")
        );
        assert!(h.check(2, 2, &json!({"confirm": true}), "replaced").is_ok());
        assert!(h.summary().contains("Ada 1"));
    }
}
