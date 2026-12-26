//! Lists: their levels, and the lists that count on from them or start again ([MS-DOC] 2.9.131, 2.9.147).

use std::collections::HashMap;

use office_legacy::records::{i32_at, u16_at, u32_at};

use super::file::{utf16, File, Table};
use super::props::{Names, ParaState, Run};
use super::styles::Styles;
use crate::word::model::*;

/// A number format's name ([MS-OSHARED] 2.2.1.3).
pub fn format(kind: u8) -> &'static str {
    const NAMES: [&str; 60] = [
        "decimal",
        "upperRoman",
        "lowerRoman",
        "upperLetter",
        "lowerLetter",
        "ordinal",
        "cardinalText",
        "ordinalText",
        "hex",
        "chicago",
        "ideographDigital",
        "japaneseCounting",
        "aiueo",
        "iroha",
        "decimalFullWidth",
        "decimalHalfWidth",
        "japaneseLegal",
        "japaneseDigitalTenThousand",
        "decimalEnclosedCircle",
        "decimalFullWidth2",
        "aiueoFullWidth",
        "irohaFullWidth",
        "decimalZero",
        "bullet",
        "ganada",
        "chosung",
        "decimalEnclosedFullstop",
        "decimalEnclosedParen",
        "decimalEnclosedCircleChinese",
        "ideographEnclosedCircle",
        "ideographTraditional",
        "ideographZodiac",
        "ideographZodiacTraditional",
        "taiwaneseCounting",
        "ideographLegalTraditional",
        "taiwaneseCountingThousand",
        "taiwaneseDigital",
        "chineseCounting",
        "chineseLegalSimplified",
        "chineseCountingThousand",
        "decimal",
        "koreanDigital",
        "koreanCounting",
        "koreanLegal",
        "koreanDigital2",
        "hebrew1",
        "arabicAlpha",
        "hebrew2",
        "arabicAbjad",
        "hindiVowels",
        "hindiConsonants",
        "hindiNumbers",
        "hindiCounting",
        "thaiLetters",
        "thaiNumbers",
        "thaiCounting",
        "vietnameseCounting",
        "numberInDash",
        "russianLower",
        "russianUpper",
    ];
    NAMES.get(kind as usize).copied().unwrap_or("none")
}

/// Reads a level (`LVL`), and moves `data` past it.
fn level(data: &mut &[u8], file: &File, names: &Names, styles: &Styles) -> Option<Level> {
    let head = data.get(..28)?;
    let (chars, paras) = (head[24] as usize, head[25] as usize);
    let rest = &data[28..];
    let (para_list, rest) = rest.split_at_checked(paras)?;
    let (char_list, rest) = rest.split_at_checked(chars)?;
    let len = u16_at(rest, 0)? as usize;
    let text = rest.get(2..2 + len * 2)?;
    *data = &rest[2 + len * 2..];

    let (mut para, mut run) = (ParaState::default(), Run::default());
    para.apply(para_list, &file.data);
    run.apply(char_list, 0, names, styles);
    // The levels' numbers are their places in the list, from 0.
    let mut shown = String::new();
    for c in utf16(text).chars() {
        match c {
            '\0'..='\u{8}' => shown.push_str(&format!("%{}", c as u8 + 1)),
            c => shown.push(c),
        }
    }
    let mut para = para.finish(false, None);
    (para.list, para.frame) = (None, None);
    Some(Level {
        start: i32_at(head, 0)?.max(0) as u32,
        format: format(head[4]),
        text: shown,
        suffix: [None, Some("space"), Some("nothing")].get(head[15] as usize).copied().flatten(),
        align: [None, Some("center"), Some("right")].get((head[5] & 3) as usize).copied().flatten(),
        legal: head[5] & 4 != 0,
        restart: (head[5] & 8 != 0).then_some(head[26].min(9)),
        style: None,
        para,
        chars: run.chars,
    })
}

pub fn read(file: &File, names: &Names, styles: &Styles, doc: &mut Doc) {
    let table = file.table(Table::Lists);
    let count = u16_at(table, 0).unwrap_or(0) as usize;
    // The levels follow the table, which doesn't count them as its own. Some files do.
    let mut levels = match table.get(2 + count * 28..) {
        Some(rest) if !rest.is_empty() => rest,
        _ => file.after(Table::Lists),
    };
    let mut numbers = HashMap::new();
    for list in table.get(2..).unwrap_or(&[]).as_chunks::<28>().0.iter().take(count) {
        let simple = list[26] & 1 != 0;
        let mut definition = Definition::default();
        for n in 0..if simple { 1 } else { 9 } {
            let Some(mut level) = level(&mut levels, file, names, styles) else { break };
            level.style = u16_at(list, 8 + n * 2).filter(|s| *s != 0xFFF).and_then(|s| styles.para_id(s)).map(str::to_string);
            definition.levels.push(level);
        }
        numbers.insert(u32_at(list, 0).unwrap_or(0), doc.definitions.len());
        doc.definitions.push(definition);
    }

    let table = file.table(Table::ListOverrides);
    let count = u32_at(table, 0).unwrap_or(0) as usize;
    let entries: Vec<&[u8; 16]> = table.get(4..).unwrap_or(&[]).as_chunks().0.iter().take(count).collect();
    let mut rest = table.get(4 + entries.len() * 16..).unwrap_or(&[]);
    let mut nothing = None;
    for entry in entries {
        let definition = numbers.get(&u32_at(entry, 0).unwrap_or(0)).copied();
        let definition = definition.unwrap_or_else(|| {
            *nothing.get_or_insert_with(|| {
                doc.definitions.push(Definition::default());
                doc.definitions.len() - 1
            })
        });
        let mut list = List { definition, ..List::default() };
        rest = rest.get(4..).unwrap_or(&[]);
        for _ in 0..entry[12].min(9) {
            let (Some(start), Some(flags)) = (i32_at(rest, 0), u32_at(rest, 4)) else { break };
            rest = &rest[8..];
            let number = (flags & 0xF).min(8) as u8;
            if flags & 0x20 != 0 {
                let Some(mut own) = level(&mut rest, file, names, styles) else { break };
                if flags & 0x10 != 0 {
                    list.starts.push((number, own.start));
                }
                own.style = doc.definitions[definition].levels.get(number as usize).and_then(|l| l.style.clone());
                list.levels.push((number, own));
            } else if flags & 0x10 != 0 {
                list.starts.push((number, start.max(0) as u32));
            }
        }
        doc.lists.push(list);
    }
}
