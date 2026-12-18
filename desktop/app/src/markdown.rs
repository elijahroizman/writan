// Keep selection, parsing and heading navigation with the Markdown tab.
// The source editor remains the sole owner of edits, undo and saved bytes.
use gpui::*;
use gpui_base::text::{CaretAffinity, TextView, TextViewState, TextViewStyle};
use gpui_component::input::EditorState;

pub struct Preview {
    pub view: Entity<TextViewState>,
    scroll: ScrollHandle,
}

fn align(scroll: &ScrollHandle, bounds: Bounds<Pixels>) {
    let mut offset = scroll.offset();
    offset.y += (scroll.bounds().origin.y + px(18.)) - bounds.origin.y;
    offset.y = offset.y.clamp(-scroll.max_offset().y, px(0.));
    scroll.set_offset(offset);
}

impl Preview {
    pub fn new(source: &str, cx: &mut App) -> Self {
        Self {
            view: cx.new(|cx| {
                TextViewState::markdown(source, cx)
                    .scrollable(false)
                    .selectable(true)
                    .hit_testable(true)
            }),
            scroll: ScrollHandle::new(),
        }
    }
    /// Scrolls the preview to a fraction of its height, for the probe.
    pub fn scroll_to(&self, fraction: f32) {
        let max = self.scroll.max_offset().y;
        self.scroll.set_offset(point(px(0.), -max * fraction));
    }
    pub fn jump(&self, offset: usize, cx: &mut App) {
        let state = self.view.read(cx);
        if let Some(bounds) = state.bounds_for_source_offset(offset, CaretAffinity::Downstream) {
            align(&self.scroll, bounds);
        } else {
            let text = state.rendered_text();
            if let Some(range) = text.range_for_source(offset..offset + 1) {
                self.view.update(cx, |state, cx| {
                    let _ = state.reveal_range(range, cx);
                });
            }
        }
    }
    pub fn render(&self, editor: &Entity<EditorState>) -> impl IntoElement + use<> {
        let scroll = self.scroll.clone();
        let editor = editor.clone();
        let text = TextView::new(&self.view)
            .style(style())
            .code_block_highlighter(|block| {
                let Some(lang) = block.lang() else {
                    return vec![];
                };
                highlight(&lang.to_ascii_lowercase(), &block.code())
            })
            .on_reveal(move |bounds, w, _| {
                align(&scroll, bounds);
                w.refresh();
            })
            .on_link_click(|url, _, _, cx| {
                if crate::native::allowed_link(url)
                    || url.starts_with("mailto:") && !url.chars().any(char::is_control)
                {
                    cx.open_url(url);
                }
            })
            .on_task_toggle(move |event, w, cx| {
                // Validate the source range again in case a split-pane edit
                // happened while the Markdown parser was catching up.
                let range = event.marker_range();
                editor.update(cx, |input, cx| {
                    let source = input.value();
                    let replacement = match source.get(range.clone()) {
                        Some("[ ]") => "[x]",
                        Some("[x]" | "[X]") => "[ ]",
                        Some(" ") => "x",
                        Some("x" | "X") => " ",
                        _ => return,
                    };
                    input.set_selected_range(range, cx);
                    input.replace(replacement, w, cx);
                });
            });
        div()
            .id("preview")
            .h_full()
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .mx_auto()
                    .w_full()
                    .max_w(px(760.))
                    .pt(px(48.))
                    .pb(px(140.))
                    .px(px(48.))
                    .text_size(px(15.5))
                    .line_height(px(26.35))
                    .child(text),
            )
    }
}

fn style() -> TextViewStyle {
    let code_bg = rgb(0xf0f0f0);
    let line = rgb(0xe4e4e4);
    TextViewStyle::default()
        .with_foreground(rgb(0x171717).into())
        .with_muted_foreground(rgb(0x696969).into())
        .with_border(line.into())
        .with_link(rgb(0x2563eb).into())
        .with_code_background(code_bg.into())
        .with_paragraph_gap(rems(1.065625))
        .with_heading(|level| {
            let size = 15.5
                * match level {
                    1 => 2.,
                    2 => 1.5,
                    3 => 1.22,
                    4 => 1.05,
                    _ => 0.95,
                };
            let mut h = StyleRefinement::default()
                .text_size(px(size))
                .line_height(px(size * 1.25))
                .font_weight(FontWeight(650.))
                .pb(px(size * 0.6));
            if level == 2 {
                h = h
                    .mt(px(17.))
                    .border_b_1()
                    .border_color(rgb(0xe4e4e4))
                    .pb(px(size * 0.3))
                    .mb(px(size * 0.6));
            }
            h
        })
        .with_inline_code_style(StyleRefinement::default().text_size(px(13.95)).bg(code_bg))
        .with_code_block(
            StyleRefinement::default()
                .px(px(18.))
                .py(px(14.))
                .rounded(px(8.))
                .text_size(px(13.02))
                .line_height(px(20.18))
                .bg(code_bg),
        )
        .with_table_head(
            StyleRefinement::default()
                .bg(code_bg)
                .font_weight(FontWeight(650.)),
        )
        .with_table_cell(StyleRefinement::default().py(px(6.)).px(px(12.)))
}

// Return byte ranges in the original fence. Unknown languages stay plain.
fn highlight(lang: &str, source: &str) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let comment = match lang {
        "py" | "python" | "sh" | "bash" | "shell" | "zsh" | "rb" | "ruby" | "yaml" | "yml"
        | "toml" => "#",
        "sql" | "lua" => "--",
        "rs" | "rust" | "c" | "cpp" | "c++" | "csharp" | "cs" | "swift" | "go" | "java" | "js"
        | "javascript" | "ts" | "tsx" | "jsx" | "typescript" | "json" | "jsonc" | "kotlin"
        | "php" => "//",
        _ => return vec![],
    };
    let mut spans = Vec::new();
    let mut chars = source.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        let color = if source[start..].starts_with(comment) {
            while chars.next_if(|(_, ch)| *ch != '\n').is_some() {}
            0x6a737d
        } else if comment == "//" && source[start..].starts_with("/*") {
            chars.next();
            let mut star = false;
            for (_, ch) in chars.by_ref() {
                if star && ch == '/' {
                    break;
                }
                star = ch == '*';
            }
            0x6a737d
        } else if matches!(c, '"' | '\'' | '`') {
            while let Some((_, ch)) = chars.next() {
                if ch == '\\' {
                    chars.next();
                } else if ch == c || (ch == '\n' && c != '`') {
                    break;
                }
            }
            0x0a5079
        } else if c.is_ascii_digit() {
            while chars
                .next_if(|(_, c)| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
                .is_some()
            {}
            0x986801
        } else if c.is_alphabetic() || c == '_' {
            while chars
                .next_if(|(_, c)| c.is_alphanumeric() || *c == '_')
                .is_some()
            {}
            let end = chars.peek().map_or(source.len(), |x| x.0);
            match &source[start..end] {
                "true" | "false" | "null" | "None" | "True" | "False" | "nil" | "undefined" => {
                    0xbc4c00
                }
                "string" | "number" | "boolean" | "int" | "char" | "str" | "float" | "double"
                | "bool" | "void" | "usize" | "i32" | "u32" | "self" | "this" => 0x4c6daf,
                "var" | "let" | "const" | "mut" | "function" | "def" | "fn" | "pub" | "use"
                | "type" | "class" | "struct" | "impl" | "enum" | "interface" | "async"
                | "await" | "new" | "return" | "if" | "elif" | "else" | "for" | "in" | "while"
                | "loop" | "match" | "switch" | "case" | "continue" | "break" | "from"
                | "import" | "export" | "as" | "try" | "except" | "catch" | "throw" | "default"
                | "public" | "private" | "static" | "select" | "SELECT" | "FROM" | "WHERE" => {
                    0xa626a4
                }
                _ if chars.peek().is_some_and(|(_, c)| *c == '(') => 0x3368b7,
                _ => continue,
            }
        } else {
            continue;
        };
        let end = chars.peek().map_or(source.len(), |x| x.0);
        spans.push((
            start..end,
            HighlightStyle {
                color: Some(rgb(color).into()),
                ..Default::default()
            },
        ));
    }
    spans
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn code_ranges_follow_utf8_and_quoted_delimiters() {
    let code = r#"let оne = get("a\"//b", 42); /* 三 */ // end"#;
    let spans = highlight("ts", code);
    assert_eq!(
        spans.into_iter().map(|(r, _)| &code[r]).collect::<Vec<_>>(),
        ["let", "get", r#""a\"//b""#, "42", "/* 三 */", "// end"]
    );
    assert!(highlight("plaintext", code).is_empty());
}
