//! The layout check for agents, as main's `agents/check.ts`: check_document lists what the
//! sidebar's Check block lists for the same document, and fix_problem makes the same fixes its
//! buttons make (`check.rs` for Word, `slides_check.rs`, and the workbook's cells here).
use super::*;
use office_core::model::CellRef;
use office_sheets::view::FormatPatch;

/// One problem, as the agent sees it, and how to fix it.
struct Found {
    id: String,
    where_: String,
    text: String,
    fix: Option<String>,
    apply: Option<Apply>,
}
enum Apply {
    Word(crate::check::Problem),
    Slides(crate::slides_check::Problem),
    Number {
        sheet: usize,
        row: u32,
        col: u32,
        text: String,
    },
}

/// Cells of each kind listed per sheet, at most.
const LIMIT: usize = 50;

fn word_id(label: &str, n: usize) -> (String, String, String) {
    let (where_, text) = label.split_once(" · ").unwrap_or(("Document", label));
    let num: String = where_.chars().filter(char::is_ascii_digit).collect();
    let para: String = text
        .split("paragraph ")
        .nth(1)
        .map(|s| s.chars().take_while(char::is_ascii_digit).collect())
        .unwrap_or_default();
    let id = if text.contains("heading is empty") {
        format!("empty-heading:{num}")
    } else if text.contains("alone on the page") {
        format!(
            "{}:{para}",
            if text.contains("last line") {
                "widow"
            } else {
                "orphan"
            }
        )
    } else if text.contains("isn’t on this computer") {
        format!(
            "missing-font:{}",
            text.split(" isn’t").next().unwrap_or_default()
        )
    } else if num.is_empty() {
        format!("problem:{n}")
    } else {
        format!("mixed:{num}")
    };
    (id, where_.to_owned(), text.to_owned())
}

fn check(c: &mut Copy, host: &mut Host, fonts: &[String]) -> Vec<Found> {
    let mut out = vec![];
    match c.engine.as_mut() {
        Some(Engine::Word(v)) => {
            v.layout_full(host);
            for (n, p) in crate::check::inspect(v, fonts).into_iter().enumerate() {
                let (id, where_, text) = word_id(&p.label, n + 1);
                let fix = p.button();
                out.push(Found {
                    id,
                    where_,
                    text,
                    apply: fix.is_some().then_some(Apply::Word(p)),
                    fix,
                });
            }
        }
        Some(Engine::Slides(v)) => {
            for p in crate::slides_check::check(v, host, &mut c.styles, fonts) {
                out.push(Found {
                    id: p.id.clone(),
                    where_: p.place.clone(),
                    text: p.text.clone(),
                    fix: p.fix_label.clone(),
                    apply: p.fix_label.is_some().then_some(Apply::Slides(p)),
                });
            }
        }
        Some(Engine::Sheets(v)) => {
            for s in 0..v.sheets().len() {
                let sheet = &v.sheets()[s];
                if sheet.hidden {
                    continue;
                }
                let name = &sheet.name;
                let plain = name
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
                let shown = if plain {
                    name.clone()
                } else {
                    format!("'{}'", name.replace('\'', "''"))
                };
                let found = v.check_cells(s, LIMIT);
                let cell = |r: u32, c: u32| sheets::ref_name(r, c);
                for (row, col, text) in found.numbers {
                    out.push(Found {
                        id: format!("number-as-text:{}:{}", s + 1, cell(row, col)),
                        where_: format!("{shown}!{}", cell(row, col)),
                        text: format!(
                            "{} is stored as text, so sums and sorting skip it.",
                            text.trim()
                        ),
                        fix: Some("Make it a number".into()),
                        apply: Some(Apply::Number {
                            sheet: s,
                            row,
                            col,
                            text: text.trim().to_owned(),
                        }),
                    });
                }
                for (row, col, formula) in found.broken {
                    out.push(Found {
                        id: format!("broken-reference:{}:{}", s + 1, cell(row, col)),
                        where_: format!("{shown}!{}", cell(row, col)),
                        text: format!("{formula} refers to a cell that was deleted, so it shows #REF!. Point it at the cell it should use."),
                        fix: None,
                        apply: None,
                    });
                }
            }
        }
        None => {}
    }
    out
}

fn apply(c: &mut Copy, a: Apply, host: &mut Host) -> bool {
    match (a, c.engine.as_mut()) {
        (Apply::Word(p), Some(Engine::Word(v))) => p.select(v, true).is_ok(),
        (Apply::Slides(p), Some(Engine::Slides(v))) => {
            p.fix(v, host, &mut c.styles);
            true
        }
        (
            Apply::Number {
                sheet,
                row,
                col,
                text,
            },
            Some(Engine::Sheets(v)),
        ) => {
            let at = CellRef::new(row, col);
            // A cell formatted as text keeps what's typed as text.
            if v.cell_info(sheet, at).number_format == "@" {
                let range = office_core::model::Range { start: at, end: at };
                v.format(
                    sheet,
                    range,
                    &FormatPatch {
                        number_format: Some("General".into()),
                        ..Default::default()
                    },
                );
            }
            v.set_input(sheet, at, &text);
            true
        }
        _ => false,
    }
}

fn line(p: &Found) -> String {
    format!(
        "- {} ({}): {}{}",
        p.id,
        p.where_,
        p.text,
        match (&p.fix, &p.apply) {
            (Some(f), Some(_)) => format!(" Fix: {f}."),
            _ => String::new(),
        }
    )
}

/// The problems as an answer: each on a line, and how to fix them.
fn listing(problems: &[Found]) -> String {
    if problems.is_empty() {
        return "No layout problems found.".into();
    }
    let fixable = problems.iter().filter(|p| p.apply.is_some()).count();
    let mut out = vec![format!("{}:", plural(problems.len(), "problem"))];
    out.extend(problems.iter().map(line));
    out.push(if fixable > 0 {
        format!(
            "fix_problem with problem: an id fixes one; \"all\" fixes {} with a fix.",
            if fixable == 1 {
                "the one".into()
            } else {
                format!("all {fixable}")
            }
        )
    } else {
        "None has a fix Writan can make; change those parts yourself.".into()
    });
    out.join("\n")
}

/// Makes the fix and says whether it worked: the problem is gone, or there are fewer.
fn resolves(c: &mut Copy, p: Found, host: &mut Host, fonts: &[String]) -> bool {
    let before = check(c, host, fonts).len();
    let (pid, text) = (p.id.clone(), p.text.clone());
    let Some(a) = p.apply else { return false };
    if !apply(c, a, host) {
        return false;
    }
    let after = check(c, host, fonts);
    after.len() < before || !after.iter().any(|x| x.id == pid && x.text == text)
}

pub fn run(
    c: &mut Copy,
    name: &str,
    args: &Value,
    host: &mut Host,
    fonts: &[String],
) -> ToolResult<Answer> {
    if name == "check_document" {
        return Ok(Answer::text(listing(&check(c, host, fonts))));
    }
    let id = need(
        str_arg(args, "problem"),
        "problem, an id from check_document or \"all\"",
    )?
    .trim()
    .to_owned();
    let mut done = vec![];
    // Makes the fix and says whether it worked: the problem is gone, or there are fewer.
    if id == "all" {
        // Each fix moves things, so the document is checked again before the next one.
        let mut stuck: HashSet<String> = HashSet::new();
        for _ in 0..60 {
            let Some(next) = check(c, host, fonts)
                .into_iter()
                .find(|p| p.apply.is_some() && !stuck.contains(&format!("{}\n{}", p.id, p.text)))
            else {
                break;
            };
            let (key, fix, pid) = (
                format!("{}\n{}", next.id, next.text),
                next.fix.clone().unwrap_or_default(),
                next.id.clone(),
            );
            if resolves(c, next, host, fonts) {
                done.push(format!("- {pid}: {fix}."));
            } else {
                stuck.insert(key);
            }
        }
        if done.is_empty() {
            return Err(if stuck.is_empty() {
                "Nothing to fix: no problem has a fix. check_document lists them.".into()
            } else {
                "Writan tried every fix, and none of them removed its problem. check_document lists them.".into()
            });
        }
    } else {
        let Some(p) = check(c, host, fonts).into_iter().find(|x| x.id == id) else {
            return Err(format!(
                "There’s no problem “{id}” now. It may be fixed already; check_document lists what’s left."
            ));
        };
        if p.apply.is_none() {
            return Err(format!("{} has no fix Writan can make. {}", p.id, p.text));
        }
        let (pid, fix) = (p.id.clone(), p.fix.clone().unwrap_or_default());
        if !resolves(c, p, host, fonts) {
            return Err(format!(
                "Writan made the fix ({fix}), but {pid} is still there. Fix it yourself, or undo."
            ));
        }
        done.push(format!("- {pid}: {fix}."));
    }
    let fonts = fonts.to_vec();
    Ok(Answer::text(format!(
        "Fixed {}:\n{}",
        plural(done.len(), "problem"),
        done.join("\n")
    ))
    .then(move |c, host| {
        let left = check(c, host, &fonts);
        format!(
            "\nNow: {}",
            if left.is_empty() {
                "no layout problems.".into()
            } else {
                listing(&left)
            }
        )
    }))
}
