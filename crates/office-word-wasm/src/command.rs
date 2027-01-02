//! Verifies that `office_wasm::command::read` parses every Word command identically to
//! `#[serde(tag = "cmd")]`.

use office_wasm::command::read;
use serde_json::{json, Error, Value};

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
        json!({ "cmd": "columnBreak" }),
        json!({ "cmd": "tab", "shift": true }),
        json!({ "cmd": "toggle", "what": "bold" }),
        json!({ "cmd": "font", "family": "Calibri" }),
        json!({ "cmd": "size", "halfPoints": 24 }),
        json!({ "cmd": "color", "hex": "C00000" }),
        json!({ "cmd": "highlight", "name": "yellow" }),
        json!({ "cmd": "clearFormatting" }),
        json!({ "cmd": "copyFormat" }),
        json!({ "cmd": "paintFormat", "look": "{}", "elsewhere": false }),
        json!({ "cmd": "align", "to": "center" }),
        json!({ "cmd": "direction", "rtl": true }),
        json!({ "cmd": "style", "id": "Heading1" }),
        json!({ "cmd": "saveStyle", "draft": { "id": "Heading1", "basedOn": "", "take": "look", "look": { "bold": false, "spacing": 20, "indents": { "left": 720 } } } }),
        json!({ "cmd": "paraFormat", "set": { "keepNext": true } }),
        json!({ "cmd": "saveList", "draft": { "new": true, "levels": [{ "format": "upperRoman", "text": "%1." }] } }),
        json!({ "cmd": "restartList", "at": 3 }),
        json!({ "cmd": "restartList" }),
        json!({ "cmd": "tableLook", "style": "GridTable4", "part": "lastRow", "on": true }),
        json!({ "cmd": "tableCells", "set": { "split": [1, 2] } }),
        json!({ "cmd": "spacing", "value": -10 }),
        json!({ "cmd": "lineSpacing", "value": 1.5 }),
        json!({ "cmd": "list", "kind": "bullet" }),
        json!({ "cmd": "indent", "delta": -1 }),
        json!({ "cmd": "indents", "set": { "left": 720, "right": null } }),
        json!({ "cmd": "undo" }),
        json!({ "cmd": "redo" }),
        json!({ "cmd": "beginGroup" }),
        json!({ "cmd": "endGroup" }),
        json!({ "cmd": "paste", "text": "a", "json": "[]" }),
        json!({ "cmd": "pasteRich", "rich": [{ "runs": [{ "text": "a", "bold": true }], "align": "center", "list": { "numbered": true, "level": 1 } }] }),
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
        json!({ "cmd": "altText", "alt": { "text": "A dog", "decorative": false } }),
        json!({ "cmd": "cropImage", "left": 5, "top": 0, "right": 0, "bottom": 0, "widthEmu": 914400, "heightEmu": 457200, "dx": 9525, "dy": -9525 }),
        json!({ "cmd": "resetImageSize" }),
        json!({ "cmd": "layout", "draft": { "change": "columns", "to": "section", "count": 2, "space": 720, "line": true } }),
        json!({ "cmd": "insertNote", "kind": "footnote" }),
        json!({ "cmd": "references", "draft": { "do": "caption", "label": "Figure", "text": "A dog" } }),
        json!({ "cmd": "control", "draft": { "do": "check", "on": true } }),
        json!({ "cmd": "restrict", "draft": { "kind": "comments" } }),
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
        json!({ "cmd": "rewriteParagraphs", "draft": { "container": [], "from": 1, "to": 1, "shown": [["[footnote 1]"]], "lines": [{ "text": "a", "styled": false }] } }),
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
fn every_command_reads_as_it_did_with_a_tag() {
    let values = json!([
        null, true, false, 0, 1, -1, 7, 1.5, -0.0, 1e300, 4294967295u64, 4294967296u64, -2147483649i64, u64::MAX, "", "x", "1", "bold",
        "lineStart", "footnote", [], [0], [-1], [1.5], [[0], 1], [[0], 1, 2], ["0", [1], 0, 5], [["0", [1], 0, 5]], [["0", [1], 0]], ["a"],
        [{ "text": "a" }], [{ "style": "b" }], [{ "text": "a", "style": null, "more": 1 }], {}, { "left": 1 }, { "left": "1" }, { "more": 1 }
    ]);
    let mut count = 0;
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
            count += both(&some_of) as u32;
            some_of["unknown"] = json!({ "cmd": "undo" });
            count += both(&some_of) as u32;
        }
        // Anything in each of them, the rest as sent, and with nothing else.
        for f in fields {
            for v in values.as_array().unwrap() {
                let mut other = c.clone();
                other[f] = v.clone();
                count += both(&other) as u32;
                both(&json!({ "cmd": c["cmd"], f: v }));
            }
        }
    }
    assert!(count > 500, "most of these are errors: {count}");
    // Names that aren't a command's.
    for name in values.as_array().unwrap().iter().chain(&[json!("Undo"), json!("nope"), json!("comment")]) {
        assert!(!both(&json!({ "cmd": name, "text": "a" })), "{name}");
    }
    assert!(!both(&json!({ "text": "a" })));
    assert!(!both(&json!({})));
    // A field given twice: the last counts now (see office_wasm::command).
    let twice = r#"{"cmd":"insertText","text":"a","text":"b"}"#;
    assert_eq!(format!("{:?}", read::<Cmd>(twice).unwrap()), r#"InsertText { text: "b" }"#);
    assert!(serde_json::from_str::<tagged::Cmd>(twice).is_err());
    // Not a command at all: both refuse, each in its own words.
    for json in ["", "{", "null", "1", "\"undo\"", "{} {}"] {
        assert!(read::<Cmd>(json).is_err() && serde_json::from_str::<tagged::Cmd>(json).is_err(), "{json}");
    }
}
