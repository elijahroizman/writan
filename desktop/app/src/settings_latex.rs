// Settings › LaTeX: whether LaTeX is on, TeX and how soon the PDF updates.
// Half B of the GPUI finish draws this page; the Settings window
// (settings.rs) calls it. Until then it shows TeX's state and the delay.
use super::*;

impl crate::storage::Preferences {
    /// Whether LaTeX documents are offered.
    pub fn latex_on(&self) -> bool {
        true
    }
}

impl Workspace {
    pub fn settings_latex(&self, cx: &Context<Self>) -> Div {
        self.tex_settings(cx)
    }
}
