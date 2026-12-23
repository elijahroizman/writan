//! Small helpers for writing DrawingML.

use std::borrow::Cow;

/// Master units (576 to an inch) as the units DrawingML measures in (914,400 to an inch).
pub fn emu(units: i32) -> i64 {
    units as i64 * 3175 / 2
}

/// What a box is measured in: a slide's master units, or a group's own, which can be DrawingML's
/// already. Those would no longer fit if they were scaled as well.
#[derive(Clone, Copy, PartialEq)]
pub enum Units {
    Master,
    Fine,
}

impl Units {
    pub fn emu(self, v: i32) -> i64 {
        match self {
            Units::Master => emu(v),
            Units::Fine => v as i64,
        }
    }
}

/// Text as XML holds it. Characters XML has no way to hold are left out.
pub fn escape(text: &str) -> Cow<'_, str> {
    let plain = |c: char| !matches!(c, '&' | '<' | '>' | '"' | '\0'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}');
    if text.chars().all(plain) {
        return text.into();
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#9;"),
            _ if plain(c) => out.push(c),
            _ => {}
        }
    }
    out.into()
}
