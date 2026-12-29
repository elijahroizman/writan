//! Text: regular expressions, splitting, widths, and numbers in words.

use super::args::Args;
use super::regex::Regex;
use super::xpath;
use crate::eval::{self, R, V};

/// The most characters a cell holds.
const MOST: usize = 32_767;

fn text(s: impl Into<String>) -> R {
    let s = s.into();
    if s.len() > MOST && s.chars().count() > MOST {
        return Err("#VALUE!");
    }
    Ok(V::Text(s.into()))
}

pub(super) fn common(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    // Bytes are characters, but where the computer's own language has characters of two bytes.
    if matches!(name, "FINDB" | "SEARCHB" | "LEFTB" | "RIGHTB" | "MIDB" | "LENB") {
        return Some(eval::call(&name[..name.len() - 1], a.list, a.cx));
    }
    Some(match name {
        "ASC" => a.text(0).and_then(|s| text(narrow(&s))),
        "DBCS" | "JIS" => a.text(0).and_then(|s| text(wide(&s))),
        "BAHTTEXT" => a.num(0).and_then(|n| text(baht(n)?)),
        "REPLACE" | "REPLACEB" => replace(a),
        "UNICHAR" => a.num(0).and_then(|n| {
            // A character that isn't one, such as half of a pair, is #N/A.
            if !(1.0..1_114_112.0).contains(&n) {
                return Err("#VALUE!");
            }
            text(char::from_u32(n as u32).filter(|c| !matches!(*c as u32 & 0xffff, 0xfffe | 0xffff)).ok_or("#N/A")?)
        }),
        "UNICODE" => a.text(0).and_then(|s| Ok(V::Num(f64::from(s.chars().next().ok_or("#VALUE!")? as u32)))),
        "ENCODEURL" => a.text(0).and_then(|s| {
            let mut out = String::new();
            for b in s.bytes() {
                if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                    out.push(b as char);
                } else {
                    out.push_str(&format!("%{b:02X}"));
                }
            }
            text(out)
        }),
        "VALUETOTEXT" => (|| {
            let strict = strict(a, 1)?;
            text(written(&a.value(0)?, strict))
        })(),
        "ARRAYTOTEXT" => (|| {
            let strict = strict(a, 1)?;
            let rows = a.grid(0)?;
            let line = |row: &Vec<V>, by: &str| row.iter().map(|v| written(v, strict)).collect::<Vec<_>>().join(by);
            if strict {
                return text(format!("{{{}}}", rows.iter().map(|r| line(r, ",")).collect::<Vec<_>>().join(";")));
            }
            text(rows.iter().map(|r| line(r, ", ")).collect::<Vec<_>>().join(", "))
        })(),
        "TEXTSPLIT" => split(a),
        "PHONETIC" => a.values(0).and_then(|v| match v.into_iter().next() {
            Some(v @ V::Text(_)) => {
                // How a character is said is in the file, which the model doesn't keep.
                if matches!(&v, V::Text(t) if t.chars().any(|c| matches!(c, '\u{3400}'..='\u{9fff}'))) {
                    use crate::eval::Book;
                    a.cx.unsupported();
                }
                Ok(v)
            }
            Some(V::Err(e)) => Err(e),
            Some(V::Num(_)) => Err("#N/A"),
            _ => text(""),
        }),
        _ => return None,
    })
}

#[inline(never)]
pub(super) fn obscure(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    Some(match name {
        "REGEXTEST" | "REGEXEXTRACT" | "REGEXREPLACE" => regex(name, a),
        "FILTERXML" => filter_xml(a),
        _ => return None,
    })
}

fn strict(a: &mut Args<'_, '_, '_>, i: usize) -> Result<bool, &'static str> {
    match a.num_or(i, 0.0)?.trunc() {
        0.0 => Ok(false),
        1.0 => Ok(true),
        _ => Err("#VALUE!"),
    }
}

/// A value as a cell shows it or, for `strict`, as a formula has it.
fn written(v: &V, strict: bool) -> String {
    match v {
        V::Err(e) => (*e).to_string(),
        V::Text(t) if strict => format!("\"{}\"", t.replace('"', "\"\"")),
        v => eval::text(v).unwrap_or_default(),
    }
}

fn replace(a: &mut Args<'_, '_, '_>) -> R {
    let s: Vec<char> = a.text(0)?.chars().collect();
    let (from, count) = (a.num(1)?, a.num(2)?);
    if from < 1.0 || count < 0.0 {
        return Err("#VALUE!");
    }
    let from = (from as usize - 1).min(s.len());
    let to = from.saturating_add(count as usize).min(s.len());
    let mut out: String = s[..from].iter().collect();
    out.push_str(&a.text(3)?);
    out.extend(&s[to..]);
    text(out)
}

/// Half-width katakana from U+FF61, and what each is at full width.
const KATAKANA: &str =
    "。「」、・ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン゛゜";

/// A voiced letter without its mark, and the mark: `ガ` is `カ` and `゛`.
fn unvoiced(c: char) -> Option<(char, char)> {
    // Each voiced letter comes right after its plain one, and P sounds after B sounds.
    let plain = |by: u32| char::from_u32(c as u32 - by);
    match c {
        'ヴ' => Some(('ウ', '゛')),
        'カ'..='ヂ' if (c as u32 - 'カ' as u32) % 2 == 1 => Some((plain(1)?, '゛')),
        'ヅ' | 'デ' | 'ド' => Some((plain(1)?, '゛')),
        'ハ'..='ポ' => match (c as u32 - 'ハ' as u32) % 3 {
            1 => Some((plain(1)?, '゛')),
            2 => Some((plain(2)?, '゜')),
            _ => None,
        },
        _ => None,
    }
}

fn half(c: char) -> Option<char> {
    KATAKANA.chars().position(|k| k == c).and_then(|i| char::from_u32(0xff61 + i as u32))
}

fn narrow(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\u{3000}' => out.push(' '),
            '\u{ff01}'..='\u{ff5e}' => out.extend(char::from_u32(c as u32 - 0xfee0)),
            c => match unvoiced(c) {
                Some((plain, mark)) => out.extend([half(plain), half(mark)].into_iter().flatten()),
                None => out.push(half(c).unwrap_or(c)),
            },
        }
    }
    out
}

fn wide(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' => out.push('\u{3000}'),
            '!'..='~' => out.extend(char::from_u32(c as u32 + 0xfee0)),
            '\u{ff61}'..='\u{ff9f}' => {
                let full = KATAKANA.chars().nth(c as usize - 0xff61).unwrap_or(c);
                // With the mark after it, one letter.
                let mark = match chars.peek() {
                    Some('\u{ff9e}') => Some('゛'),
                    Some('\u{ff9f}') => Some('゜'),
                    _ => None,
                };
                let voiced = mark.and_then(|m| ('ァ'..='ヴ').find(|v| unvoiced(*v) == Some((full, m))));
                if voiced.is_some() {
                    chars.next();
                }
                out.push(voiced.unwrap_or(full));
            }
            c => out.push(c),
        }
    }
    out
}

fn baht(n: f64) -> Result<String, &'static str> {
    const DIGITS: [&str; 10] = ["ศูนย์", "หนึ่ง", "สอง", "สาม", "สี่", "ห้า", "หก", "เจ็ด", "แปด", "เก้า"];
    const PLACES: [&str; 6] = ["", "สิบ", "ร้อย", "พัน", "หมื่น", "แสน"];
    /// Up to a million, or that many millions and the rest.
    fn words(n: u64, out: &mut String) {
        if n >= 1_000_000 {
            words(n / 1_000_000, out);
            out.push_str("ล้าน");
        }
        let n = n % 1_000_000;
        for place in (0..6).rev() {
            let digit = (n / 10u64.pow(place) % 10) as usize;
            match (digit, place) {
                (0, _) => {}
                (1, 1) => out.push_str("สิบ"),
                (2, 1) => out.push_str("ยี่สิบ"),
                // One after any tens is another word.
                (1, 0) if n % 100 > 10 => out.push_str("เอ็ด"),
                (digit, place) => {
                    out.push_str(DIGITS[digit]);
                    out.push_str(PLACES[place as usize]);
                }
            }
        }
    }
    let satang = eval::round(n.abs(), 2) * 100.0;
    if satang >= 1e17 {
        return Err("#VALUE!");
    }
    let satang = satang.round() as u64;
    let mut out = String::new();
    if n < 0.0 && satang > 0 {
        out.push_str("ลบ");
    }
    let (whole, part) = (satang / 100, satang % 100);
    if whole > 0 || part == 0 {
        if whole == 0 {
            out.push_str(DIGITS[0]);
        }
        words(whole, &mut out);
        out.push_str("บาท");
    }
    if part == 0 {
        out.push_str("ถ้วน");
    } else {
        words(part, &mut out);
        out.push_str("สตางค์");
    }
    Ok(out)
}

fn regex(name: &str, a: &mut Args<'_, '_, '_>) -> R {
    let s: Vec<char> = a.text(0)?.chars().collect();
    let pattern = a.text(1)?;
    let case = match name {
        "REGEXTEST" => 2,
        "REGEXEXTRACT" => 3,
        _ => 4,
    };
    let ignore_case = match a.num_or(case, 0.0)?.trunc() {
        0.0 => false,
        1.0 => true,
        _ => return Err("#VALUE!"),
    };
    let regex = Regex::new(&pattern, ignore_case)?;
    let part = |at: Option<(usize, usize)>| V::Text(at.map(|(from, to)| s[from..to].iter().collect::<String>()).unwrap_or_default().into());
    match name {
        "REGEXTEST" => Ok(V::Bool(regex.find(&s, 0)?.is_some())),
        "REGEXEXTRACT" => match a.num_or(2, 0.0)?.trunc() {
            0.0 => Ok(part(regex.find(&s, 0)?.ok_or("#N/A")?[0])),
            1.0 => {
                let all = regex.find_all(&s)?;
                if all.is_empty() {
                    return Err("#N/A");
                }
                Ok(eval::shaped(vec![all.into_iter().map(|m| part(m[0])).collect()]))
            }
            2.0 => {
                let m = regex.find(&s, 0)?.ok_or("#N/A")?;
                if regex.groups == 0 {
                    return Err("#N/A");
                }
                Ok(eval::shaped(vec![m[1..].iter().map(|g| part(*g)).collect()]))
            }
            _ => Err("#VALUE!"),
        },
        _ => {
            let with = a.text(2)?;
            let which = a.num_or(3, 0.0)?.trunc();
            let all = regex.find_all(&s)?;
            // 0 is every one, and less counts from the end.
            let only = match which {
                0.0 => None,
                n if n > 0.0 => Some(n as usize - 1),
                n => Some(all.len().wrapping_sub(-n as usize)),
            };
            let (mut out, mut last) = (String::new(), 0);
            for (i, m) in all.iter().enumerate() {
                let Some((from, to)) = m[0].filter(|_| only.is_none_or(|n| n == i)) else { continue };
                out.extend(&s[last..from]);
                regex.expand(&with, &s, m, &mut out)?;
                last = to;
            }
            out.extend(&s[last..]);
            text(out)
        }
    }
}

fn split(a: &mut Args<'_, '_, '_>) -> R {
    let s = a.text(0)?;
    let delimiters = |a: &mut Args<'_, '_, '_>, i: usize| -> Result<Vec<String>, &'static str> {
        if !a.has(i) {
            return Ok(Vec::new());
        }
        let all: Vec<String> = a.values(i)?.iter().map(eval::text).collect::<Result<_, _>>()?;
        if all.iter().any(String::is_empty) {
            return Err("#VALUE!");
        }
        Ok(all)
    };
    let (across, down) = (delimiters(a, 1)?, delimiters(a, 2)?);
    if across.is_empty() && down.is_empty() {
        return Err("#VALUE!");
    }
    let (skip, any_case) = (a.truth_or(3, false)?, a.num_or(4, 0.0)? != 0.0);
    let pad = if a.has(5) { a.value(5)? } else { V::Err("#N/A") };
    let pieces = |s: &str, by: &[String]| -> Vec<String> {
        let mut out = Vec::new();
        let mut last = 0;
        if !by.is_empty() {
            for (from, to) in eval::delimiter_hits(s, by, any_case, false) {
                out.push(s[last..from].to_string());
                last = to;
            }
        }
        out.push(s[last..].to_string());
        out.retain(|p| !(skip && p.is_empty()));
        out
    };
    let rows: Vec<Vec<String>> = pieces(&s, &down).iter().map(|row| pieces(row, &across)).filter(|r| !r.is_empty()).collect();
    let wide = rows.iter().map(Vec::len).max().ok_or("#CALC!")?;
    if !crate::array_fits(rows.len(), wide) {
        return Err("#NUM!");
    }
    let row = |r: Vec<String>| {
        let mut out: Vec<V> = r.into_iter().map(|p| V::Text(p.into())).collect();
        out.resize(wide, pad.clone());
        out
    };
    Ok(eval::shaped(rows.into_iter().map(row).collect()))
}

fn filter_xml(a: &mut Args<'_, '_, '_>) -> R {
    let (xml, path) = (a.text(0)?, a.text(1)?);
    let root = office_core::xml::parse_element(xml.trim()).map_err(|_| "#VALUE!")?;
    // As typing it would read it.
    let read = |t: String| match eval::text_number(&t) {
        Some(n) => V::Num(n),
        None => V::Text(t.into()),
    };
    match xpath::find(&root, &path).ok_or("#VALUE!")? {
        xpath::Answer::Texts(all) if all.is_empty() => Err("#VALUE!"),
        xpath::Answer::Texts(all) => Ok(eval::shaped(all.into_iter().map(|t| vec![read(t)]).collect())),
        xpath::Answer::Text(t) => Ok(read(t)),
        xpath::Answer::Number(n) => eval::finite(n),
        xpath::Answer::Bool(b) => Ok(V::Bool(b)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_go_there_and_back() {
        for (full, short) in
            [("ＡＢＣ　１２３！", "ABC 123!"), ("ガギグパビプ", "ｶﾞｷﾞｸﾞﾊﾟﾋﾞﾌﾟ"), ("ヴァイオリン・ドーム", "ｳﾞｧｲｵﾘﾝ･ﾄﾞｰﾑ"), ("ヂヅデッツ", "ﾁﾞﾂﾞﾃﾞｯﾂ")]
        {
            assert_eq!(narrow(full), short);
            assert_eq!(wide(short), full);
        }
    }
}
