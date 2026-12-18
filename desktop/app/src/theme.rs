// The app's colors, as main's color roles (src/lib/themeRuntime.ts and the
// custom properties in src/styles/app.css). Every piece of chrome reads its
// colors from `c()`, so a theme or dark mode changes them all at once.
// Documents keep their own colors; dark pages are `word_dark.rs`.
use gpui::{Hsla, Rgba, rgb, rgba};
use std::cell::Cell;

/// One appearance's colors. Field names follow main's roles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub dark: bool,
    /// Behind documents and Home.
    pub canvas: Hsla,
    /// The tab bar and the window around everything.
    pub chrome: Hsla,
    /// Sidebars, the inspector and Settings.
    pub panel: Hsla,
    /// Menus, cards, dialogs and popovers.
    pub raised: Hsla,
    pub tab_active: Hsla,
    /// A block inside a panel, like an inspector card.
    pub block: Hsla,
    /// Text boxes, buttons and pickers.
    pub field: Hsla,
    pub field_hover: Hsla,
    /// A row or icon under the pointer.
    pub hover: Hsla,
    pub press: Hsla,
    pub selected: Hsla,
    pub fg: Hsla,
    pub fg_muted: Hsla,
    pub fg_faint: Hsla,
    pub line: Hsla,
    pub line_soft: Hsla,
    pub scrollbar: Hsla,
    pub accent: Hsla,
    pub accent_fg: Hsla,
    pub accent_soft: Hsla,
    /// The accent as text or an icon.
    pub accent_ink: Hsla,
    pub focus_strong: Hsla,
    pub danger: Hsla,
    pub menu_danger: Hsla,
    pub success: Hsla,
    pub md_paper: Hsla,
    pub md_code_bg: Hsla,
    pub md_code: Hsla,
    pub txt_paper: Hsla,
    /// Word, PowerPoint, Excel and PDF pages in dark mode, and the light text
    /// the documents' black turns into.
    pub page: Hsla,
    pub page_ink: Hsla,
    /// Behind a dialog or a menu that takes the window.
    pub scrim: Hsla,
}

fn hex(v: u32) -> Hsla {
    rgb(v).into()
}
fn hexa(v: u32) -> Hsla {
    rgba(v).into()
}

/// app.css's `:root[data-theme='light']`.
pub fn light() -> Colors {
    Colors {
        dark: false,
        canvas: hex(0xf7f7f7),
        chrome: hex(0xececec),
        panel: hex(0xf7f7f7),
        raised: hex(0xffffff),
        tab_active: hex(0xf7f7f7),
        block: hex(0xffffff),
        field: hex(0xf1f1f2),
        field_hover: hex(0xe9e9eb),
        hover: hexa(0x0000000a),
        press: hexa(0x00000011),
        selected: hexa(0x00000011),
        fg: hex(0x18181a),
        fg_muted: hex(0x66666d),
        fg_faint: hex(0x8b8b91),
        line: hexa(0x00000012),
        line_soft: hexa(0x0000000c),
        scrollbar: hexa(0x00000033),
        accent: hex(0x4f8cff),
        accent_fg: hex(0xffffff),
        accent_soft: hexa(0x2f6fec1a),
        accent_ink: hex(0x2f66d8),
        focus_strong: hex(0x3b69bf),
        danger: hex(0xf2555a),
        menu_danger: hex(0xc4282d),
        success: hex(0x3ecf8e),
        md_paper: hex(0xffffff),
        md_code_bg: hex(0xf1f1f2),
        md_code: hex(0x18181a),
        txt_paper: hex(0xffffff),
        page: hex(0xffffff),
        page_ink: hex(0x000000),
        scrim: hexa(0x00000020),
    }
}

/// app.css's `:root[data-theme='dark']`.
pub fn dark() -> Colors {
    Colors {
        dark: true,
        canvas: hex(0x111112),
        chrome: hex(0x000000),
        panel: hex(0x111112),
        raised: hex(0x1c1c1f),
        tab_active: hex(0x111112),
        block: hex(0x18181a),
        field: hex(0x202023),
        field_hover: hex(0x26262a),
        hover: hexa(0xffffff0b),
        press: hexa(0xffffff13),
        selected: hexa(0xffffff13),
        fg: hex(0xededee),
        fg_muted: hex(0x9a9aa0),
        fg_faint: hex(0x75757c),
        line: hexa(0xffffff11),
        line_soft: hexa(0xffffff0b),
        scrollbar: hexa(0xffffff33),
        accent: hex(0x4f8cff),
        accent_fg: hex(0xffffff),
        accent_soft: hexa(0x4f8cff24),
        accent_ink: hex(0x84afff),
        focus_strong: hex(0x7ba9ff),
        danger: hex(0xf2555a),
        menu_danger: hex(0xff6b6f),
        success: hex(0x3ecf8e),
        md_paper: hex(0x18181a),
        md_code_bg: hex(0x222225),
        md_code: hex(0xededee),
        txt_paper: hex(0x18181a),
        page: hex(0x1e1e20),
        page_ink: hex(0xe4e4e6),
        scrim: hexa(0x00000066),
    }
}

thread_local! {
    // GPUI draws on one thread. A theme change leaks one small copy, which
    // happens only when someone picks a theme or the system turns dark.
    static CURRENT: Cell<&'static Colors> = Cell::new(Box::leak(Box::new(light())));
}

/// The colors in use.
pub fn c() -> &'static Colors {
    CURRENT.with(Cell::get)
}

/// Changes the colors in use. Returns whether they changed.
pub fn set(colors: Colors) -> bool {
    if *c() == colors {
        return false;
    }
    CURRENT.with(|cell| cell.set(Box::leak(Box::new(colors))));
    true
}

/// A color as GPUI's `Rgba`, for code that paints with it.
pub fn rgba_of(color: Hsla) -> Rgba {
    color.to_rgb()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_changes_the_colors_once() {
        assert!(!c().dark);
        assert!(set(dark()));
        assert!(c().dark);
        assert!(!set(dark()));
        assert!(set(light()));
        assert!(!c().dark);
    }
}
