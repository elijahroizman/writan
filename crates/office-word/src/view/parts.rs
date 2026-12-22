//! What a content control, a smart tag or a tracked change with more than plain text in it shows.
//! The model keeps each whole, as one character of the paragraph. Here it's taken apart into words
//! and tabs with their own formatting, so it wraps and looks like the text around it.

use office_core::formats::docx::read_run_props;
use office_core::model::{Change, RunProps, Tracked};
use office_core::symbols;
use office_core::xml::{ns, Element};

/// A stretch of text that a line doesn't break inside, or a tab or line break on its own.
pub(super) struct Part {
    pub text: String,
    pub props: RunProps,
    pub tracked: Tracked,
}

/// The parts of `el`, in order. Text deleted inside it is left out with `hide_deleted`.
pub(super) fn parts(el: &Element, hide_deleted: bool) -> Vec<Part> {
    let mut w = Walk { hide_deleted, fields: Vec::new(), runs: Vec::new() };
    w.element(el, &Tracked::default());
    split(w.runs)
}

struct Walk {
    hide_deleted: bool,
    /// For each field open, whether its result has started. Its instruction doesn't show.
    fields: Vec<bool>,
    runs: Vec<Part>,
}

impl Walk {
    fn element(&mut self, el: &Element, tracked: &Tracked) {
        if super::math::is_math(el) {
            let props = RunProps { font: Some("Cambria Math".into()), ..Default::default() };
            return self.push(super::math::linear(el), &props, tracked);
        }
        if el.is(ns::MC, "Fallback") {
            return;
        }
        if !el.in_ns(ns::W) {
            return el.elements().for_each(|c| self.element(c, tracked));
        }
        let change = || {
            let attr = |k: &str| el.attr_ns(ns::W, k).map(str::to_string);
            Some(Box::new(Change { id: attr("id").unwrap_or_default(), author: attr("author").unwrap_or_default(), date: attr("date") }))
        };
        match el.local.as_str() {
            "r" => self.run(el, tracked),
            "del" | "moveFrom" if self.hide_deleted => {}
            "del" | "moveFrom" => {
                let tracked = Tracked { deleted: change(), ..tracked.clone() };
                el.elements().for_each(|c| self.element(c, &tracked));
            }
            "ins" | "moveTo" => {
                let tracked = Tracked { inserted: change(), ..tracked.clone() };
                el.elements().for_each(|c| self.element(c, &tracked));
            }
            name if name.ends_with("Pr") => {}
            _ => el.elements().for_each(|c| self.element(c, tracked)),
        }
    }

    fn run(&mut self, r: &Element, tracked: &Tracked) {
        let rpr = r.child(ns::W, "rPr");
        let hidden = rpr.is_some_and(|p| p.child(ns::W, "vanish").is_some());
        let props = rpr.map(read_run_props).unwrap_or_default();
        for c in r.elements() {
            if c.is(ns::W, "fldChar") {
                match c.attr_ns(ns::W, "fldCharType") {
                    Some("begin") => self.fields.push(false),
                    Some("separate") => {
                        if let Some(started) = self.fields.last_mut() {
                            *started = true;
                        }
                    }
                    _ => drop(self.fields.pop()),
                }
                continue;
            }
            if hidden {
                continue;
            }
            let text = match c.local.as_str() {
                _ if !c.in_ns(ns::W) => {
                    self.element(c, tracked);
                    continue;
                }
                "t" | "delText" => c.text(),
                "tab" | "ptab" => "\t".into(),
                "br" | "cr" => "\n".into(),
                // The text under a phonetic guide. The guide isn't drawn.
                "ruby" => {
                    c.children_named(ns::W, "rubyBase").for_each(|base| self.element(base, tracked));
                    continue;
                }
                "sym" => {
                    self.symbol(c, &props, tracked);
                    continue;
                }
                "noBreakHyphen" => "\u{2011}".into(),
                "drawing" | "pict" | "object" => {
                    self.element(c, tracked);
                    continue;
                }
                _ => continue,
            };
            self.push(text, &props, tracked);
        }
    }

    /// A letter of a symbol font, Unicode by now, in a font that has it.
    fn symbol(&mut self, sym: &Element, props: &RunProps, tracked: &Tracked) {
        let font = props.font.as_deref().and_then(symbols::text_font).map(str::to_string);
        let props = RunProps { font: font.or(props.font.clone()), ..props.clone() };
        self.push(super::resolve::symbol(sym).map(String::from).unwrap_or_default(), &props, tracked);
    }

    fn push(&mut self, text: String, props: &RunProps, tracked: &Tracked) {
        if !text.is_empty() && !self.fields.contains(&false) {
            self.runs.push(Part { text, props: props.clone(), tracked: tracked.clone() });
        }
    }
}

/// Cuts runs where a line may break and around tabs and line breaks. Words with a change of
/// formatting inside stay in two parts, which the layout keeps together.
fn split(runs: Vec<Part>) -> Vec<Part> {
    let all: String = runs.iter().map(|r| r.text.as_str()).collect();
    let mut cuts = office_engine::para::break_offsets(&all).into_iter().peekable();
    let mut out = Vec::new();
    let mut at = 0;
    for run in runs {
        let end = at + run.text.len();
        let mut from = at;
        let mut push = |from: &mut usize, to: usize| {
            if to > *from {
                out.push(Part { text: all[*from..to].to_string(), props: run.props.clone(), tracked: run.tracked.clone() });
                *from = to;
            }
        };
        for (i, c) in run.text.char_indices() {
            let i = at + i;
            while cuts.next_if(|&cut| cut < i).is_some() {}
            if matches!(c, '\t' | '\n') {
                push(&mut from, i);
                push(&mut from, i + 1);
            } else if cuts.peek() == Some(&i) {
                push(&mut from, i);
            }
        }
        push(&mut from, end);
        at = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(inside: &str, hide_deleted: bool) -> Vec<String> {
        let xml =
            format!(r#"<w:sdt xmlns:w="{}"><w:sdtPr><w:rPr><w:b/></w:rPr></w:sdtPr><w:sdtContent>{inside}</w:sdtContent></w:sdt>"#, ns::W);
        parts(&office_core::xml::parse_element(&xml).unwrap(), hide_deleted).into_iter().map(|p| p.text).collect()
    }

    #[test]
    fn words_tabs_and_results_show_and_field_codes_do_not() {
        let r = |x: &str| format!("<w:r>{x}</w:r>");
        let field = [
            r#"<w:fldChar w:fldCharType="begin"/>"#,
            "<w:instrText>REF a</w:instrText>",
            r#"<w:fldChar w:fldCharType="separate"/>"#,
            "<w:t>result</w:t>",
            r#"<w:fldChar w:fldCharType="end"/>"#,
        ]
        .map(r)
        .concat();
        assert_eq!(
            shown(&(r("<w:t>See </w:t>") + &field + &r("<w:t>s, then</w:t><w:tab/><w:t>end</w:t>")), false),
            ["See ", "result", "s, ", "then", "\t", "end"]
        );
        let del = r#"<w:r><w:t>kept </w:t></w:r><w:del w:id="1" w:author="A"><w:r><w:delText>gone</w:delText></w:r></w:del>"#;
        assert_eq!((shown(del, false).len(), shown(del, true).len()), (2, 1));
        assert_eq!(shown(r#"<w:r><w:sym w:font="Symbol" w:char="F067"/></w:r>"#, false), ["γ"]);
        let ruby =
            "<w:r><w:ruby><w:rt><w:r><w:t>guide</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>base</w:t></w:r></w:rubyBase></w:ruby></w:r>";
        assert_eq!(shown(ruby, false), ["base"]);
    }
}
