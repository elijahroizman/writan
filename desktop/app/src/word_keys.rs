// Keys the Word editor handles itself, as typed actions. Text goes through
// the input handler (ime.rs). Each platform keeps its own conventions:
// Option moves by word and Command by line on macOS, Control moves by word
// and paragraph elsewhere.
use gpui::Keystroke;
use office_word::view::{Move, Toggle};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WordKey {
    Move(Move, bool),
    Backspace {
        word: bool,
    },
    /// Command+Backspace on macOS removes the line up to the caret.
    DeleteToLineStart,
    Delete {
        word: bool,
    },
    Enter,
    LineBreak,
    PageBreak,
    Tab {
        shift: bool,
    },
    Escape,
    Undo,
    Redo,
    Toggle(Toggle),
    SelectAll,
    Copy,
    Cut,
    Paste,
}

pub const MAC: bool = cfg!(target_os = "macos");

pub fn word_key(k: &Keystroke, mac: bool) -> Option<WordKey> {
    let m = k.modifiers;
    // Control on macOS and Windows or Super on Linux and Windows are system keys.
    let primary = if mac { m.platform } else { m.control };
    if (mac && m.control) || (!mac && m.platform) {
        return None;
    }
    let by_word = if mac { m.alt } else { m.control };
    let shift = m.shift;
    let go = |to| Some(WordKey::Move(to, shift));
    match k.key.as_str() {
        "left" if mac && m.platform => go(Move::LineStart),
        "right" if mac && m.platform => go(Move::LineEnd),
        "left" if by_word => go(Move::WordLeft),
        "right" if by_word => go(Move::WordRight),
        "left" => go(Move::Left),
        "right" => go(Move::Right),
        "up" if mac && m.platform => go(Move::DocStart),
        "down" if mac && m.platform => go(Move::DocEnd),
        "up" if by_word => go(Move::ParagraphUp),
        "down" if by_word => go(Move::ParagraphDown),
        "up" => go(Move::Up),
        "down" => go(Move::Down),
        "home" if primary => go(Move::DocStart),
        "end" if primary => go(Move::DocEnd),
        "home" => go(Move::LineStart),
        "end" => go(Move::LineEnd),
        "pageup" => go(Move::PageUp),
        "pagedown" => go(Move::PageDown),
        "backspace" if mac && m.platform => Some(WordKey::DeleteToLineStart),
        "backspace" => Some(WordKey::Backspace { word: by_word }),
        "delete" => Some(WordKey::Delete { word: by_word }),
        "enter" if primary => Some(WordKey::PageBreak),
        "enter" if shift => Some(WordKey::LineBreak),
        "enter" => Some(WordKey::Enter),
        "tab" if primary || m.alt => None,
        "tab" => Some(WordKey::Tab { shift }),
        "escape" => Some(WordKey::Escape),
        // Alt with Control is AltGr on Windows, which types characters.
        _ if !primary || m.alt => None,
        "a" if !shift => Some(WordKey::SelectAll),
        "z" if shift => Some(WordKey::Redo),
        "z" => Some(WordKey::Undo),
        "y" if !mac && !shift => Some(WordKey::Redo),
        "b" if !shift => Some(WordKey::Toggle(Toggle::Bold)),
        "i" if !shift => Some(WordKey::Toggle(Toggle::Italic)),
        "u" if !shift => Some(WordKey::Toggle(Toggle::Underline)),
        "c" if !shift => Some(WordKey::Copy),
        "x" if !shift => Some(WordKey::Cut),
        "v" if !shift => Some(WordKey::Paste),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{WordKey as K, *};
    use office_word::view::Move as M;

    fn key(s: &'static str, mac: bool) -> Option<WordKey> {
        word_key(&Keystroke::parse(s).expect("keystroke"), mac)
    }

    #[test]
    fn macos_moves_by_word_with_option_and_by_line_with_command() {
        assert_eq!(key("alt-left", true), Some(K::Move(M::WordLeft, false)));
        assert_eq!(
            key("alt-shift-right", true),
            Some(K::Move(M::WordRight, true))
        );
        assert_eq!(key("cmd-left", true), Some(K::Move(M::LineStart, false)));
        assert_eq!(key("cmd-right", true), Some(K::Move(M::LineEnd, false)));
        assert_eq!(key("cmd-up", true), Some(K::Move(M::DocStart, false)));
        assert_eq!(key("cmd-shift-down", true), Some(K::Move(M::DocEnd, true)));
        assert_eq!(key("alt-up", true), Some(K::Move(M::ParagraphUp, false)));
        assert_eq!(
            key("alt-shift-down", true),
            Some(K::Move(M::ParagraphDown, true))
        );
        assert_eq!(key("cmd-backspace", true), Some(K::DeleteToLineStart));
        assert_eq!(
            key("alt-backspace", true),
            Some(K::Backspace { word: true })
        );
        assert_eq!(key("alt-delete", true), Some(K::Delete { word: true }));
        assert_eq!(key("cmd-shift-z", true), Some(K::Redo));
        // Command+Y is not Redo on macOS, and Control is left to the system.
        assert_eq!(key("cmd-y", true), None);
        assert_eq!(key("ctrl-left", true), None);
        assert_eq!(key("ctrl-b", true), None);
    }

    #[test]
    fn windows_and_linux_move_by_word_and_paragraph_with_control() {
        assert_eq!(key("ctrl-left", false), Some(K::Move(M::WordLeft, false)));
        assert_eq!(
            key("ctrl-shift-right", false),
            Some(K::Move(M::WordRight, true))
        );
        assert_eq!(key("ctrl-up", false), Some(K::Move(M::ParagraphUp, false)));
        assert_eq!(
            key("ctrl-shift-down", false),
            Some(K::Move(M::ParagraphDown, true))
        );
        assert_eq!(key("ctrl-home", false), Some(K::Move(M::DocStart, false)));
        assert_eq!(key("shift-end", false), Some(K::Move(M::LineEnd, true)));
        assert_eq!(
            key("ctrl-backspace", false),
            Some(K::Backspace { word: true })
        );
        assert_eq!(key("ctrl-delete", false), Some(K::Delete { word: true }));
        assert_eq!(key("ctrl-y", false), Some(K::Redo));
        assert_eq!(key("ctrl-shift-z", false), Some(K::Redo));
        assert_eq!(key("ctrl-enter", false), Some(K::PageBreak));
        assert_eq!(key("shift-enter", false), Some(K::LineBreak));
        assert_eq!(key("ctrl-b", false), Some(K::Toggle(Toggle::Bold)));
        // Alt alone does not move by word, and Super belongs to the system.
        assert_eq!(key("alt-left", false), Some(K::Move(M::Left, false)));
        assert_eq!(key("super-left", false), None);
    }

    #[test]
    fn altgr_and_modified_tab_are_left_alone() {
        // AltGr+E types € on many layouts and arrives as Control+Alt+E.
        assert_eq!(key("ctrl-alt-e", false), None);
        assert_eq!(key("ctrl-alt-z", false), None);
        assert_eq!(key("ctrl-tab", false), None);
        assert_eq!(key("alt-tab", true), None);
        assert_eq!(key("shift-tab", false), Some(K::Tab { shift: true }));
        // Plain letters are text, handled by the input handler.
        assert_eq!(key("b", false), None);
        assert_eq!(key("shift-b", true), None);
    }
}
