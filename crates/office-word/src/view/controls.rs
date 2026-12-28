//! Content controls, as far as every document needs them: whether there's one where something happens. The rest is in
//! Word's second file (`control_edit`, `control_make`), which the app loads with a document that has a control to fill
//! in, or once one comes in. What's in a control is text like any other
//! (`office_core::formats::docx::controls` says how that's kept), so undo, sharing and tracked changes need nothing here.

use office_core::formats::docx::controls as marks;
use office_core::model::{Block, Paragraph};
use office_core::xml::{ns, Element};
use office_engine::edit::{Edit, Splice};
use office_engine::pos::{self, Path, Selection};
use serde::{Deserialize, Serialize};

use super::{on_demand, StoryId, WordView};

/// The style of a placeholder's text.
pub(super) const PROMPT_STYLE: &str = "PlaceholderText";
/// Says a control's own placeholder, on its element, until saving puts that where Word looks for it.
pub(super) const PROMPT: &str = "prompt";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ControlKind {
    Text,
    CheckBox,
    DropDown,
    ComboBox,
    Date,
    Picture,
    /// A group, a building block, a repeating section, or a kind Writan doesn't know. Its text can be edited.
    Other,
}

impl ControlKind {
    pub(super) fn of(control: &Element) -> ControlKind {
        let Some(pr) = control.child(ns::W, "sdtPr") else {
            return if control.is(ns::W, "sdt") { ControlKind::Text } else { ControlKind::Other };
        };
        for e in pr.elements() {
            return match &*e.local {
                "checkbox" => ControlKind::CheckBox,
                "dropDownList" => ControlKind::DropDown,
                "comboBox" => ControlKind::ComboBox,
                "date" => ControlKind::Date,
                "picture" => ControlKind::Picture,
                "group" | "docPartObj" | "docPartList" | "repeatingSection" | "repeatingSectionItem" | "entityPicker" => ControlKind::Other,
                _ => continue,
            };
        }
        ControlKind::Text
    }

    /// What's in it is picked, not typed.
    pub(super) fn picked(self) -> bool {
        matches!(self, ControlKind::CheckBox | ControlKind::DropDown | ControlKind::Picture)
    }
}

/// What the page has to know of the control the caret is in.
#[derive(Clone, Debug, Serialize)]
pub struct ControlState {
    pub kind: ControlKind,
    pub key: String,
    /// Its content can't be changed.
    pub locked: bool,
}

/// The placeholder made for a control here, and what it goes by.
pub(crate) fn own_prompt(control: &Element) -> Option<&str> {
    control.attr_ns(marks::OWN, PROMPT)
}

pub(super) fn has_marks(p: &Paragraph) -> bool {
    p.content.iter().any(|i| marks::starts(i).is_some() || marks::ends(i).is_some())
}

pub(super) fn marked(b: &Block) -> bool {
    marks::held(b).next().is_some()
        || match b {
            Block::Paragraph(p) => has_marks(p),
            Block::Table(t) => {
                t.rows.iter().flat_map(|r| &r.cells).any(|c| marks::around(c).next().is_some() || c.blocks.iter().any(marked))
            }
            Block::Raw { .. } => false,
        }
}

pub(super) fn keys(b: &Block) -> Vec<&str> {
    marks::held(b).filter_map(marks::key).collect()
}

/// Whether two blocks beside each other are in the same controls, so their text can be joined.
pub(crate) fn same_controls(a: &Block, b: &Block) -> bool {
    keys(a) == keys(b)
}

/// Leaves only what the controls in some blocks' paragraphs say.
pub(super) fn without_controls(blocks: &mut [Block]) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => p.content.retain(|i| marks::starts(i).is_none() && marks::ends(i).is_none()),
            Block::Table(t) => t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| without_controls(&mut c.blocks)),
            Block::Raw { .. } => {}
        }
    }
}

/// Whether some blocks have a control that's there to be filled in or is locked, not one Word puts around a page number, say.
pub(super) fn fillable(blocks: &[Block]) -> bool {
    let fills = |c: &Element| {
        c.local == "sdt" && (c.path(ns::W, &["sdtPr", "docPartObj"]).is_none() || c.path(ns::W, &["sdtPr", "lock"]).is_some())
    };
    blocks.iter().any(|b| {
        marks::held(b).any(fills)
            || match b {
                Block::Paragraph(p) => p.content.iter().filter_map(marks::starts).any(fills),
                Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).any(|c| marks::around(c).any(fills) || fillable(&c.blocks)),
                Block::Raw { .. } => false,
            }
    })
}

/// Whether what's at `path` is in a control, or has one in it.
fn near(blocks: &[Block], path: &Path) -> bool {
    let block = pos::blocks_at(blocks, path.container()).and_then(|b| b.get(path.block() as usize));
    block.is_some_and(|b| marks::held(b).next().is_some() || matches!(b, Block::Paragraph(p) if has_marks(p))) || in_cell(blocks, path)
}

/// Whether there's a control around a cell that `path` is in, or around that one's table.
fn in_cell(blocks: &[Block], path: &Path) -> bool {
    let mut path = path.clone();
    while let Some((table, row, col)) = path.cell() {
        if let Some(b @ Block::Table(t)) = pos::blocks_at(blocks, table.container()).and_then(|b| b.get(table.block() as usize)) {
            let cell = t.rows.get(row as usize).and_then(|r| r.cells.get(col as usize));
            if marks::held(b).next().is_some() || cell.is_some_and(|c| marks::around(c).next().is_some()) {
                return true;
            }
        }
        path = table;
    }
    false
}

impl WordView {
    fn near_control(&self) -> bool {
        near(self.blocks(self.story), &self.sel.focus.path)
    }

    pub(super) fn control_state(&self) -> Option<ControlState> {
        self.near_control().then(|| on_demand::control_state(self)).flatten()
    }

    /// What the control the caret is in takes up, to outline it, and whether that's whole paragraphs.
    pub(super) fn control_shown(&self) -> Option<(Selection, bool)> {
        self.near_control().then(|| on_demand::control_outline(self)).flatten()
    }

    /// Before something goes in at the selection: takes away the placeholder that's there. Answers whether it did,
    /// which begins a group of changes for the caller to end.
    pub(super) fn leave_prompt(&mut self) -> bool {
        self.near_control() && on_demand::drop_prompt(self)
    }

    /// Selects the placeholder the caret is in, which goes as one when something's typed.
    pub(super) fn pick_prompt(&mut self) {
        if self.near_control() {
            on_demand::select_prompt(self);
        }
    }

    /// What Enter, or a new line in what's pasted, comes to in the control the caret is in: nothing special (`None`), a
    /// line break (`true`), or nothing at all.
    pub(super) fn breaks_line(&self) -> Option<bool> {
        self.near_control().then(|| on_demand::line_ends(self)).flatten()
    }

    /// Whether the controls some changes were made in don't allow them. If they do, the changes keep the controls right.
    pub(super) fn locked_out(&mut self, story: StoryId, splices: &mut Vec<Splice>) -> bool {
        let blocks = self.blocks(story);
        let touched = splices.iter().any(|s| {
            // What's put in between two blocks of a control goes in it too.
            let list = pos::blocks_at(blocks, &s.container).unwrap_or(&[]);
            let beside = [s.index.checked_sub(1), Some(s.index + s.inserted.len() as u32)];
            let [before, after] = beside.map(|i| marks::key(marks::held(list.get(i? as usize)?).next()?));
            s.removed.iter().chain(&s.inserted).any(marked)
                || in_cell(blocks, &Path([&s.container[..], &[s.index]].concat()))
                || s.removed.is_empty() && before.is_some() && before == after
        });
        touched && on_demand::guard_controls(self, story, splices)
    }

    /// Puts back where `e` leaves the caret the marks it took out of controls whose other mark is still there.
    pub(super) fn keep_marks(&mut self, e: Edit) -> Edit {
        let lost = e.splices.iter().flat_map(|s| &s.removed).any(|b| matches!(b, Block::Paragraph(p) if has_marks(p)));
        if lost {
            on_demand::put_marks_back(self, e)
        } else {
            e
        }
    }

    /// Gives the controls in blocks that are pasted keys of their own.
    pub(super) fn own_controls(&self, blocks: &mut [Block]) {
        if blocks.iter().any(marked) {
            on_demand::rekey_pasted(self, blocks);
        }
    }

    /// `p`, from a version of the document, with the controls it still has going by the keys those have in `now`.
    pub(super) fn known_controls(&self, p: &Paragraph, now: &Paragraph) -> Paragraph {
        if has_marks(p) {
            on_demand::rekey_version(self, p, now)
        } else {
            p.clone()
        }
    }
}
