//! Table rows that go on on the next page.

use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos};

use super::layout_tests::{all_text, laid_out, markup, off_paper, with_notes};
use super::*;

/// Paper with room for 20 lines of 20 px, in 624 px of text.
const SHORT: &str = r#"<w:sectPr><w:pgSz w:w="12240" w:h="8880"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;

/// A paragraph a line long, with nothing between it and the next.
fn line(text: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="300" w:lineRule="exact"/></w:pPr><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
    )
}

fn lines(name: &str, n: usize) -> String {
    (1..=n).map(|i| line(&format!("{name}{i}."))).collect()
}

fn cell(tc_pr: &str, content: &str) -> String {
    format!("<w:tc><w:tcPr>{tc_pr}</w:tcPr>{content}</w:tc>")
}

fn table(cols: usize, rows: &str) -> String {
    let grid = format!(r#"<w:gridCol w:w="{}"/>"#, 9000 / cols).repeat(cols);
    format!(
        r#"<w:tbl><w:tblPr><w:tblCellMar><w:left w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid>{grid}</w:tblGrid>{rows}</w:tbl>"#
    )
}

fn row(tr_pr: &str, cells: &[String]) -> String {
    format!("<w:tr><w:trPr>{tr_pr}</w:trPr>{}</w:tr>", cells.concat())
}

/// The text of each page, in the order it's drawn, that starts with one of `names`.
fn pages(v: &mut WordView, host: &mut FixedMeasurer) -> Vec<Vec<String>> {
    fn walk(items: &[Item], out: &mut Vec<String>) {
        for i in items {
            match i {
                Item::Text { text, .. } if !text.trim().is_empty() => out.push(text.trim().to_string()),
                Item::Group { items, .. } => walk(items, out),
                _ => {}
            }
        }
    }
    (0..v.page_count())
        .map(|p| {
            let mut out = Vec::new();
            walk(&v.paint(host, p).items, &mut out);
            out
        })
        .collect()
}

fn numbered(name: &str, from: usize, to: usize) -> Vec<String> {
    (from..=to).map(|i| format!("{name}{i}.")).collect()
}

#[test]
fn a_row_goes_on_on_the_next_page_with_each_cell_after_its_last_line_that_fits() {
    let tall = [cell("", &lines("a", 50)), cell("", &lines("b", 12)), cell("", &lines("c", 25))];
    let body = [lines("x", 5), table(3, &row("", &tall)), line("after.")].concat();
    let (mut v, mut host) = laid_out(&markup(&body, Some(SHORT)));
    let got = pages(&mut v, &mut host);
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!(got[0], [numbered("x", 1, 5), numbered("a", 1, 15), numbered("b", 1, 12), numbered("c", 1, 15)].concat());
    assert_eq!(got[1], [numbered("a", 16, 35), numbered("c", 16, 25)].concat());
    assert_eq!(got[2], [numbered("a", 36, 50), vec!["after.".to_string()]].concat());
    assert_eq!(off_paper(&mut v, &mut host), Vec::<String>::new());
    // Under a cell's last line on a page is that line, not the next page's.
    let (x, bottom) = (v.pages[0].body_x + 5.0, v.pages[0].notes_bottom - 1.0);
    assert_eq!(v.hit(&mut host, 0, x, bottom).unwrap().path, Path(vec![5, 0, 0, 14]));
    assert_eq!(v.hit(&mut host, 0, x + 220.0, bottom).unwrap().path, Path(vec![5, 0, 1, 11]));
    // Each line is clicked and found where it's drawn.
    let paths: Vec<Path> = (0..50).map(|k| Path(vec![5, 0, 0, k])).collect();
    for (k, path) in paths.iter().enumerate() {
        v.set_selection(Selection::caret(Pos::new(path.clone(), 1)));
        let (page, x, y, h) = v.overlay(&mut host).caret.unwrap();
        assert_eq!(page, if k < 15 { 0 } else { 1 + (k - 15) / 20 }, "line {k}");
        assert_eq!(v.hit(&mut host, page, x, y + h / 2.0).unwrap().path, *path);
    }
}

#[test]
fn a_row_that_cant_split_goes_on_the_next_page_and_splits_only_when_its_taller_than_that() {
    let body = |n: usize| [lines("x", 5), table(1, &row("<w:cantSplit/>", &[cell("", &lines("a", n))]))].concat();
    let (mut v, mut host) = laid_out(&markup(&body(18), Some(SHORT)));
    assert_eq!(pages(&mut v, &mut host), [numbered("x", 1, 5), numbered("a", 1, 18)]);
    let (mut v, mut host) = laid_out(&markup(&body(30), Some(SHORT)));
    assert_eq!(pages(&mut v, &mut host), [numbered("x", 1, 5), numbered("a", 1, 20), numbered("a", 21, 30)]);
}

#[test]
fn a_split_row_starts_with_something_of_every_cell_and_keeps_what_belongs_together() {
    let long = |name: &str, n: usize, ppr: &str| {
        let text = (1..=n).map(|i| format!("{name}{i}.")).collect::<Vec<_>>().join(r#"</w:t><w:br/><w:t>"#);
        format!(
            r#"<w:p><w:pPr>{ppr}<w:spacing w:before="0" w:after="0" w:line="300" w:lineRule="exact"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    // Room for 2 lines. In a table Word leaves a paragraph's first line alone, widow control or not.
    let two = |a: String, b: String| {
        let body = [lines("x", 18), table(2, &row("", &[cell("", &a), cell("", &b)]))].concat();
        let (mut v, mut host) = laid_out(&markup(&body, Some(SHORT)));
        pages(&mut v, &mut host)
    };
    let got = two(line("a.") + &long("b", 3, "<w:widowControl/>"), lines("c", 4));
    assert_eq!(got[0], [numbered("x", 1, 18), vec!["a.".into(), "b1.".into()], numbered("c", 1, 2)].concat());
    assert_eq!(got[1], [numbered("b", 2, 3), numbered("c", 3, 4)].concat());
    // A heading goes with what it's over, and lines kept together stay together.
    let got = two(line("a.") + &long("h", 1, "<w:keepNext/>") + &long("b", 3, "<w:keepLines/>"), lines("c", 4));
    assert_eq!(got[0], [numbered("x", 1, 18), vec!["a.".into()], numbered("c", 1, 2)].concat());
    // With no room for the start of one cell, the row goes on the next page.
    let got = two(long("b", 3, "<w:keepLines/>"), lines("c", 4));
    assert_eq!(got[0], numbered("x", 1, 18));
}

#[test]
fn merged_cells_and_tables_in_cells_go_on_too() {
    let merged = |v: &str| format!(r#"<w:vMerge{v}/>"#);
    let rows = [
        row("", &[cell(&merged(r#" w:val="restart""#), &lines("m", 30)), cell("", &lines("a", 8))]),
        row("", &[cell(&merged(""), &line("")), cell("", &lines("b", 8))]),
        row("", &[cell(&merged(""), &line("")), cell("", &lines("c", 2))]),
    ];
    let body = [lines("x", 4), table(2, &rows.concat()), line("after.")].concat();
    let (mut v, mut host) = laid_out(&markup(&body, Some(SHORT)));
    let got = pages(&mut v, &mut host);
    let sorted = |mut v: Vec<String>| (v.sort(), v).1;
    assert_eq!(
        sorted(got[0].clone()),
        sorted([numbered("x", 1, 4), numbered("m", 1, 16), numbered("a", 1, 8), numbered("b", 1, 8)].concat())
    );
    assert_eq!(sorted(got[1].clone()), sorted([numbered("m", 17, 30), numbered("c", 1, 2), vec!["after.".into()]].concat()));

    let inner = table(1, &[row("", &[cell("", &lines("i", 6))]), row("", &[cell("", &lines("j", 30))])].concat());
    let body = [lines("x", 4), table(2, &row("", &[cell("", &(inner + &line("end."))), cell("", &lines("a", 22))]))].concat();
    let (mut v, mut host) = laid_out(&markup(&body, Some(SHORT)));
    let got = pages(&mut v, &mut host);
    assert_eq!(got[0], [numbered("x", 1, 4), numbered("i", 1, 6), numbered("j", 1, 10), numbered("a", 1, 16)].concat());
    assert_eq!(got[1], [numbered("j", 11, 30), numbered("a", 17, 22)].concat());
    assert_eq!(got[2], ["end."]);
}

#[test]
fn a_repeated_header_and_footnotes_go_with_the_part_of_the_row_on_each_page() {
    let noted = |text: &str, id: usize| line(text).replace("</w:p>", &format!(r#"<w:r><w:footnoteReference w:id="{id}"/></w:r></w:p>"#));
    let tall = [lines("a", 9), noted("early.", 1), lines("b", 20), noted("late.", 2), lines("c", 5)].concat();
    let rows = [row("<w:tblHeader/>", &[cell("", &line("Header"))]), row("", &[cell("", &tall)])].concat();
    let body = [table(1, &rows), line("after.")].concat();
    let notes = [("1", "First note"), ("2", "Second note")];
    let (mut v, mut host) = laid_out(&with_notes(&body, &notes, SHORT));
    let got = pages(&mut v, &mut host);
    for (i, p) in got.iter().enumerate() {
        let has = |t: &str| p.iter().any(|x| x.contains(t));
        assert!(has("Header"), "page {i}: {p:?}");
        assert_eq!(has("early."), has("First"), "page {i}: {p:?}");
        assert_eq!(has("late."), has("Second"), "page {i}: {p:?}");
    }
    assert!(got[0].iter().any(|x| x.contains("First")) && got[1].iter().any(|x| x.contains("Second")), "{got:?}");
    assert_eq!(off_paper(&mut v, &mut host), Vec::<String>::new());
    // One whose note's line is the last that fits.
    let body = table(1, &row("", &[cell("", &[lines("a", 19), noted("noted.", 1), lines("b", 3)].concat())]));
    let (v, _) = laid_out(&with_notes(&body, &notes[..1], SHORT));
    let low = super::note_places(&v.pages[1]).iter().map(|n| n.y + n.slice.bottom).fold(0.0, f64::max);
    assert!(v.pages[0].footnotes.is_empty() && !v.pages[1].footnotes.is_empty() && low <= v.pages[1].notes_bottom + 0.01);
}

/// A document of tables with rows of every kind, and how many paragraphs it numbers (`p7q`).
fn random_tables(next: &mut dyn FnMut(u32) -> u32) -> (Vec<u8>, u32) {
    let (mut id, mut notes) = (0, Vec::<String>::new());
    let mut body = String::new();
    fn paras(next: &mut dyn FnMut(u32) -> u32, id: &mut u32, notes: &mut Vec<String>, most: u32) -> String {
        (0..1 + next(most))
            .map(|_| {
                *id += 1;
                let most = [2, 6, 30][next(3) as usize];
                let text = "some words of text ".repeat(next(most) as usize);
                let ppr = ["", "<w:keepNext/>", "<w:keepLines/>", "<w:widowControl w:val=\"0\"/>", r#"<w:spacing w:before="200" w:after="300"/>"#]
                    [next(9).min(4) as usize];
                let note = if next(12) == 0 {
                    notes.push("note words ".repeat(1 + next(40) as usize));
                    format!(r#"<w:r><w:footnoteReference w:id="{}"/></w:r>"#, notes.len())
                } else {
                    String::new()
                };
                let more = "more ".repeat(next(30) as usize);
                format!(r#"<w:p><w:pPr>{ppr}</w:pPr><w:r><w:t xml:space="preserve">p{id}q {text}</w:t></w:r>{note}<w:r><w:t xml:space="preserve">{more}</w:t></w:r></w:p>"#)
            })
            .collect()
    }
    fn random_table(next: &mut dyn FnMut(u32) -> u32, id: &mut u32, notes: &mut Vec<String>, depth: u32) -> String {
        let cols = 1 + next(if depth > 0 { 2 } else { 3 }) as usize;
        let mut open = [false; 3];
        let n = 1 + next(4);
        let headers = next(3).saturating_sub(1);
        let rows: String = (0..n)
            .map(|r| {
                let mut pr = String::new();
                if r < headers && depth == 0 {
                    pr += "<w:tblHeader/>";
                }
                pr += ["", "", "<w:cantSplit/>", r#"<w:trHeight w:val="900"/>"#, r#"<w:trHeight w:val="3000"/>"#][next(5) as usize];
                let cells: Vec<String> = (0..cols)
                    .map(|c| {
                        let start = next(4) == 0;
                        let goes_on = open[c] && !start && next(3) > 0;
                        open[c] = start || goes_on;
                        let merge = if goes_on {
                            "<w:vMerge/>"
                        } else if start {
                            r#"<w:vMerge w:val="restart"/>"#
                        } else {
                            ""
                        };
                        let more = [
                            "",
                            "",
                            "",
                            r#"<w:tcMar><w:top w:w="150" w:type="dxa"/><w:bottom w:w="90" w:type="dxa"/></w:tcMar>"#,
                            r#"<w:vAlign w:val="center"/>"#,
                            r#"<w:vAlign w:val="bottom"/>"#,
                        ][next(6) as usize];
                        if goes_on {
                            return cell(merge, "<w:p/>");
                        }
                        let most = [2, 5][next(2) as usize];
                        let mut content = if r < headers { (*id += 1, line(&format!("h{id}"))).1 } else { paras(next, id, notes, most) };
                        if depth < 2 && r >= headers && next(7) == 0 {
                            content = random_table(next, id, notes, depth + 1) + &content;
                        }
                        cell(&format!("{merge}{more}"), &content)
                    })
                    .collect();
                row(&pr, &cells)
            })
            .collect();
        let t = table(cols, &rows);
        if depth == 0 && next(6) == 0 {
            return format!("<w:sdt><w:sdtContent>{t}</w:sdtContent></w:sdt>");
        }
        t
    }
    let mut sect = SHORT.to_string();
    for s in 0..1 + next(2) {
        if s > 0 {
            body += &format!("<w:p><w:pPr>{sect}</w:pPr></w:p>");
        }
        let cols = [
            "",
            "",
            r#"<w:cols w:num="2" w:space="720"/>"#,
            r#"<w:cols w:num="2" w:equalWidth="0"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols>"#,
        ][next(4) as usize];
        let ty = ["", r#"<w:type w:val="continuous"/>"#][next(2) as usize];
        sect = SHORT.replace("<w:sectPr>", &format!("<w:sectPr>{ty}")).replace("</w:sectPr>", &format!("{cols}</w:sectPr>"));
        for _ in 0..1 + next(2) {
            body += &paras(next, &mut id, &mut notes, 3);
            body += &random_table(next, &mut id, &mut notes, 0);
        }
        body += &paras(next, &mut id, &mut notes, 2);
    }
    let notes: Vec<(String, String)> = notes.into_iter().enumerate().map(|(i, n)| ((i + 1).to_string(), n)).collect();
    let notes: Vec<(&str, &str)> = notes.iter().map(|(i, n)| (i.as_str(), n.as_str())).collect();
    (with_notes(&body, &notes, &sect), id)
}

/// What's wrong with where the text of [`random_tables`] went, if anything is.
fn misplaced_rows(v: &mut WordView, host: &mut FixedMeasurer, paras: u32) -> Option<String> {
    let text = all_text(v, host).join(" ");
    if let Some(i) = (1..=paras).find(|i| text.matches(&format!("p{i}q")).count() > 1) {
        return Some(format!("p{i}q is drawn twice"));
    }
    // Each line is on one page, all of it.
    let mut off = None;
    for (si, s) in v.sections.iter().enumerate() {
        let parts: Vec<PagePart> = v.pages.iter().flat_map(Page::parts).filter(|q| q.section == si).collect();
        each_line(&s.flow, 0.0, &mut |path, i, top, bottom| {
            if off.is_none() && !parts.iter().any(|q| top >= q.top - 0.02 && bottom <= q.bottom + 0.02) {
                off = Some(format!("line {i} of {:?} at {top:.1}..{bottom:.1} isn't on one page", path.0));
            }
        });
    }
    if off.is_some() {
        return off;
    }
    let words = v.blocks(StoryId::Body).iter().map(words_in).sum::<usize>();
    // (Each word it counts has one m, and nothing else does. A narrow cell can cut a word.)
    let drawn = text.matches('m').count();
    // (Typing can go in a header row, which is drawn again on every page.)
    if paras > 0 && words != drawn {
        return Some(format!("{drawn} words drawn of {words}"));
    }
    // Each footnote is shown once, all of it.
    let count = word(&v.doc).map_or(0, |w| w.notes.iter().filter(|n| n.kind == crate::NoteKind::Footnote).count());
    for n in 0..count {
        let slices: Vec<(usize, NoteSlice)> =
            v.pages.iter().enumerate().flat_map(|(i, p)| p.footnotes.iter().map(move |s| (i, *s))).filter(|s| s.1.note == n).collect();
        let whole = slices.first().is_some_and(|s| s.1.top == 0.0) && slices.windows(2).all(|w| (w[0].1.bottom - w[1].1.top).abs() < 0.01);
        if !whole {
            return Some(format!("footnote {n} is shown as {slices:?}"));
        }
    }
    for (i, p) in v.pages.clone().iter().enumerate() {
        let low = |q: &PagePart| q.body_y + q.content_bottom - q.top;
        if let Some(q) = p.parts().find(|q| low(q) > q.notes_bottom + 0.6) {
            return Some(format!("page {i} runs {:.1} past its bottom", low(&q) - q.notes_bottom));
        }
        for n in super::note_places(p) {
            // (The space after its last line can go below the page's.)
            let last = v.note_cached(host, n.slice.note, n.width).and_then(|c| c.lines.last().map(|l| l.1)).unwrap_or(0.0);
            let low = n.y + n.slice.bottom.min(last) - p.notes_bottom;
            if low > 0.6 {
                return Some(format!("page {i}'s footnote {} runs {low:.1} past its bottom", n.slice.note));
            }
        }
    }
    None
}

/// Every line of a flow, in cells too: its paragraph, its number, and its top and bottom in the flow.
fn each_line(flow: &FlowLayout, dy: f64, f: &mut dyn FnMut(&Path, usize, f64, f64)) {
    for b in &flow.blocks {
        match b {
            BlockBox::Para(p) => {
                p.layout.lines.iter().enumerate().for_each(|(i, l)| f(&p.path, i, dy + p.y + l.top, dy + p.y + l.top + l.height));
            }
            BlockBox::Table(t) => t.cells.iter().for_each(|c| each_line(&c.content, dy + t.y + c.y + c.content_y, f)),
            BlockBox::Preview { y, flow, .. } => each_line(flow, dy + y, f),
            BlockBox::Empty { .. } => {}
        }
    }
}

fn words_in(b: &Block) -> usize {
    match b {
        Block::Paragraph(p) => p.plain_text().matches('m').count(),
        Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).flat_map(|c| &c.blocks).map(words_in).sum(),
        Block::Raw { preview, .. } => preview.iter().map(words_in).sum(),
    }
}

#[test]
fn random_tables_lay_out_the_same_after_edits_and_lose_nothing() {
    // (`SEEDS=1-9000` tries others.)
    let seeds = std::env::var("SEEDS").unwrap_or("1-300".into());
    let (from, to): (u64, u64) =
        seeds.split_once('-').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).expect("SEEDS is like 1-300");
    let mut bad = std::collections::BTreeMap::<String, Vec<(usize, u64)>>::new();
    let mut cuts = 0;
    for seed in from..=to {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut next = move |n: u32| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 11) % u64::from(n)) as u32
        };
        let (bytes, paras) = random_tables(&mut next);
        let mut check = || -> Option<String> {
            let (mut v, mut host) = laid_out(&bytes);
            cuts += v.sections.iter().flat_map(|s| &s.flow.blocks).filter(|b| b.is_cut()).count();
            if let Some(m) = misplaced_rows(&mut v, &mut host, paras) {
                return Some(m);
            }
            for step in 0..5 {
                let block = next(v.body_block_count() as u32);
                let path = match &v.blocks(StoryId::Body)[block as usize] {
                    Block::Table(t) => {
                        let r = next(t.rows.len() as u32);
                        let c = t.rows[r as usize].cells.iter().position(|c| !c.covered).unwrap_or(0) as u32;
                        let blocks = &t.rows[r as usize].cells[c as usize].blocks;
                        let k = blocks.iter().rposition(|b| matches!(b, Block::Paragraph(_))).unwrap_or(0) as u32;
                        Path(vec![block, r, c, k])
                    }
                    Block::Raw { .. } => continue,
                    _ => Path::top(block),
                };
                v.set_selection(Selection::caret(Pos::new(path, 0)));
                match next(5) {
                    0 => drop(v.undo()),
                    1 => v.enter(),
                    2 => v.insert_text(&"more words in it ".repeat(1 + next(12) as usize)),
                    3 => v.insert_text(&"more words in it ".repeat(50 + next(80) as usize)),
                    _ => v.insert_text("x"),
                }
                v.layout(&mut host);
                let typed: Vec<_> = (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect();
                let tops = |v: &WordView| {
                    v.sections
                        .iter()
                        .map(|s| (s.flow.height, s.flow.blocks.iter().map(BlockBox::top_y).collect::<Vec<_>>()))
                        .collect::<Vec<_>>()
                };
                let was = tops(&v);
                v.layout_full(&mut host);
                let opened: Vec<_> = (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect();
                if typed != opened {
                    return Some(format!("an edit lays out differently from opening at step {step}"));
                }
                for (a, b) in was.iter().zip(&tops(&v)) {
                    if (a.0 - b.0).abs() > 0.01 || a.1.iter().zip(&b.1).any(|(a, b)| (a - b).abs() > 0.01) {
                        return Some(format!("an edit leaves blocks elsewhere at step {step}"));
                    }
                }
                if let Some(m) = misplaced_rows(&mut v, &mut host, 0) {
                    return Some(format!("{m} after an edit"));
                }
            }
            None
        };
        if let Some(m) = check() {
            let key = m.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect::<String>().replace("##", "#").replace("##", "#");
            bad.entry(key).or_default().push((bytes.len(), seed));
        }
    }
    bad.values_mut().for_each(|v| v.sort());
    assert!(
        bad.is_empty(),
        "{:#?}",
        bad.iter().map(|(k, v)| format!("{k}: {} {:?}", v.len(), v.iter().take(6).map(|s| s.1).collect::<Vec<_>>())).collect::<Vec<_>>()
    );
    assert!(cuts > 300 || seeds != "1-300", "only {cuts} tables were cut");
}
