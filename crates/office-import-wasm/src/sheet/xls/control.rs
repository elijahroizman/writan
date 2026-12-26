//! Form controls: buttons, check boxes, lists and the like, from what `Obj` says of them
//! ([MS-XLS] 2.4.181). Their macros stay behind.

use std::fmt::Write;

use office_legacy::records::{u16_at, Bytes};
use office_legacy::xml::escape;

use super::super::book::{Color, Control, Text};
use super::super::formula::From;
use super::super::write;
use super::Globals;

/// What `Obj`'s number for a control is in a new file.
fn name(kind: u16) -> Option<&'static str> {
    Some(match kind {
        7 => "Button",
        0xB => "Checkbox",
        0xC => "Radio",
        0xD => "Edit",
        0xE => "Label",
        0x10 => "Spin",
        0x11 => "Scroll",
        0x12 => "List",
        0x13 => "GBox",
        0x14 => "Drop",
        _ => return None,
    })
}

/// A formula in an object, which only names cells.
fn link(globals: &Globals, d: &[u8]) -> Option<String> {
    let mut data = Bytes(d);
    data.u16()?;
    let len = data.u16()? as usize & 0x7FFF;
    data.take(4)?;
    globals.formula(data.take(len)?, &[], (0, 0), From::Cell).filter(|f| !f.contains("#REF!"))
}

fn add(out: &mut String, tag: &str, v: &str) {
    let _ = write!(out, "<x:{tag}>{}</x:{tag}>", escape(v));
}

pub fn read(globals: &Globals, kind: u16, d: &[u8], text: &Text, align: (u16, u16), anchor: [u32; 8]) -> Option<Control> {
    let name = name(kind)?;
    let flags = u16_at(d, 8)?;
    // The arrows of a filter, and lists of a cell's choices, which Excel makes itself.
    if kind == 0x14 && flags & 0x100 != 0 {
        return None;
    }
    let mut data = String::new();
    let mut rest = Bytes(d);
    while let (Some(part), Some(len)) = (rest.u16(), rest.u16()) {
        // A list's length says something else, and it's the last.
        let own = if part == 0x13 { rest.0 } else { rest.take((len as usize).min(rest.0.len())).unwrap_or(&[]) };
        let short = |at: usize| u16_at(own, at).unwrap_or(0) as i16;
        match part {
            // Some files have it only in the first, which the specification says means nothing.
            0x0A | 0x12 if matches!(short(0), 1 | 2) && !data.contains("<x:Checked>") => add(&mut data, "Checked", &short(0).to_string()),
            0x0C if matches!(kind, 0x10..=0x12 | 0x14) => {
                for (tag, at) in [("Val", 4), ("Min", 6), ("Max", 8), ("Inc", 10), ("Page", 12)] {
                    add(&mut data, tag, &short(at).to_string());
                }
                if short(14) != 0 {
                    data.push_str("<x:Horiz/>");
                }
                let _ = write!(data, "<x:Dx>{}</x:Dx>", short(16).max(0));
            }
            0x14 | 0x0E => {
                if let Some(f) = link(globals, own) {
                    add(&mut data, "FmlaLink", &f);
                }
            }
            0x13 => {
                if let Some(f) = link(globals, own) {
                    add(&mut data, "FmlaRange", &f);
                }
                let after = 2 + u16_at(own, 0).unwrap_or(0) as usize;
                add(&mut data, "Sel", &short(after + 2).to_string());
                if kind == 0x14 {
                    add(&mut data, "DropStyle", "Combo");
                    add(&mut data, "DropLines", "8");
                }
                break;
            }
            0 => break,
            _ => {}
        }
    }
    if flags & 0x80 != 0 {
        add(&mut data, "Disabled", "True");
    }
    let across = [None, None, Some("Center"), Some("Right"), Some("Justify")].get(align.0 as usize).copied().flatten();
    let down = [None, None, Some("Center"), Some("Bottom"), Some("Justify")].get(align.1 as usize).copied().flatten();
    for (tag, side) in [("TextHAlign", across), ("TextVAlign", down)] {
        if let Some(side) = side {
            add(&mut data, tag, side);
        }
    }
    Some(Control { kind: name, anchor, data, text: html(globals, text) })
}

/// A control's words, as VML has them.
fn html(globals: &Globals, text: &Text) -> String {
    let mut out = String::new();
    for (piece, font) in &text.0 {
        let words: Vec<_> = write::cut(piece, 4000).split('\n').map(|l| escape(l).into_owned()).collect();
        let words = words.join("<br/>");
        if words.is_empty() {
            continue;
        }
        let Some(f) = font.and_then(|n| globals.looks.placed_font(n)) else {
            out.push_str(&words);
            continue;
        };
        let color = match f.color {
            Some(Color::Rgb([r, g, b])) => format!("#{r:02x}{g:02x}{b:02x}"),
            _ => "auto".into(),
        };
        let marks = [("b", f.bold), ("i", f.italic), ("u", f.underline != 0)];
        let (open, close): (String, String) =
            marks.iter().filter(|m| m.1).fold(Default::default(), |(a, b), (m, _)| (format!("{a}<{m}>"), format!("</{m}>{b}")));
        let _ = write!(out, "<font face=\"{}\" size=\"{}\" color=\"{color}\">{open}{words}{close}</font>", escape(&f.name), f.size);
    }
    out
}
