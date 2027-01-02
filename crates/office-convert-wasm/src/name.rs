//! Names a new document after what's in it, with a small network that points at the phrase that says
//! what the document is, or says that none does. It can't make up a word, and it runs here, so
//! nothing leaves the computer. `name-model/` trains it, and `name-model/text.py` reads a document's
//! words as this does: change both, and train again.

use std::collections::HashMap;

use crate::pdf_docx::net::{add, blend, dot, exp, relu, Linear, Norm, Reader};

/// The letters that are read, and the words: about a page.
const START: usize = 12_000;
const MOST: usize = 448;
/// The words a name can have, or letters in a script without spaces.
const LONGEST: usize = 48;
/// The letters a name can have.
const WIDEST: usize = 80;
/// The likeliest phrases a name is chosen from.
const CHOICES: usize = 40;
const BUCKETS: usize = 8192;
const FEATS: usize = 26;
const POINT: usize = 48;
const TAPS: usize = 7;
/// How likely a name has to be good to be given. `name-model/README.md` has what each choice costs.
const SURE: f32 = 0.5;

const OPEN: &str = "\"'“”‘’«»„([{¿¡「『（【<";
const CLOSE: &str = "\"'“”‘’«»)]}」』）】>.,;:!?…。、，；：！？";

/// A letter of a script without spaces, where each one is read as a word.
fn dense(c: char) -> bool {
    matches!(c, '\u{e00}'..='\u{e7f}' | '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
}

struct Word {
    /// Which of the lines, and where in it.
    line: usize,
    from: usize,
    to: usize,
    buckets: [usize; 4],
    feats: [f32; FEATS],
}

/// A line without its Markdown marks, and its kind: 0 is text, 1 to 3 headings, 4 a bullet, 5 a
/// numbered item, 6 a quote, 7 a table's cell and 8 a line that's all bold.
type Line = (usize, String);

fn hash(kind: u8, text: impl Iterator<Item = char>) -> usize {
    let mut h = (2_166_136_261u32 ^ kind as u32).wrapping_mul(16_777_619);
    let mut buffer = [0; 4];
    for c in text {
        for b in c.encode_utf8(&mut buffer).bytes() {
            h = (h ^ b as u32).wrapping_mul(16_777_619);
        }
    }
    h as usize % BUCKETS
}

/// The text without links' addresses and marks for bold, italics and code.
fn clean(text: &str) -> String {
    let all: Vec<char> = text.chars().collect();
    let mut chars = Vec::with_capacity(all.len());
    let mut i = 0;
    while i < all.len() {
        let open = i + (all[i] == '!') as usize;
        if all.get(open) == Some(&'[') {
            let label = all[open + 1..].iter().position(|c| *c == ']').map(|n| open + 1 + n);
            if let Some(end) = label.filter(|end| all.get(end + 1) == Some(&'(')) {
                if let Some(close) = all[end + 2..].iter().position(|c| *c == ')') {
                    chars.extend(&all[open + 1..end]);
                    i = end + 3 + close;
                    continue;
                }
            }
        }
        chars.push(all[i]);
        i += 1;
    }
    let word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric() || *c == '_');
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if matches!(c, '*' | '_' | '~') && chars.get(i + 1) == Some(&c) {
            i += 2;
            continue;
        }
        let mark = c == '`' || matches!(c, '*' | '_') && !(word(i.checked_sub(1).and_then(|k| chars.get(k))) && word(chars.get(i + 1)));
        if !mark {
            out.push(c);
        }
        i += 1;
    }
    out.trim().to_owned()
}

/// A line's Markdown mark, as its kind and what follows it.
fn mark(line: &str) -> (usize, &str) {
    let spaced = |rest: &'_ str| rest.starts_with(char::is_whitespace);
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && spaced(&line[hashes..]) {
        return (hashes.min(3), line[hashes..].trim_start());
    }
    if let Some(rest) = line.strip_prefix(['-', '*', '+', '•']).filter(|r| spaced(r)) {
        return (4, rest.trim_start());
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=3).contains(&digits) {
        if let Some(rest) = line[digits..].strip_prefix(['.', ')']).filter(|r| spaced(r)) {
            return (5, rest.trim_start());
        }
    }
    if let Some(rest) = line.strip_prefix('>') {
        return (6, rest.strip_prefix(char::is_whitespace).unwrap_or(rest));
    }
    (if line.starts_with('|') { 7 } else { 0 }, line)
}

/// A slide's own title, without the number Writan puts before it.
fn slide_title(line: &str) -> &str {
    let Some(rest) = line.strip_prefix("Slide ") else { return line };
    let after = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    match after.strip_prefix(':') {
        _ if after.len() == rest.len() => line,
        Some(title) => title.trim_start(),
        None if after.is_empty() => after,
        None => line,
    }
}

/// The lines with something in them, and `None` for the others.
fn lines(text: &str) -> impl Iterator<Item = Option<Line>> + '_ {
    let end = text.char_indices().nth(START).map_or(text.len(), |(at, _)| at);
    text[..end].split('\n').flat_map(|raw| {
        let line = raw.trim();
        if line.starts_with("```") || line.chars().all(|c| c.is_whitespace() || "|:*_=-".contains(c)) {
            return vec![None];
        }
        let (kind, rest) = mark(line);
        if kind == 7 {
            let cells = rest.trim_matches('|').split('|').map(str::trim).filter(|c| !c.is_empty());
            return cells.map(|c| Some((7, clean(c)))).collect();
        }
        let rest = if (1..=3).contains(&kind) { slide_title(rest) } else { rest };
        let bold = || {
            let inner = rest.strip_suffix(':').unwrap_or(rest).strip_prefix("**")?.strip_suffix("**")?;
            (!inner.is_empty() && !inner.contains('*')).then_some(())
        };
        let kind = if kind == 0 && bold().is_some() { 8 } else { kind };
        let out = clean(rest);
        if out.is_empty() {
            vec![]
        } else {
            vec![Some((kind, out))]
        }
    })
}

/// Where each word of a line starts and ends.
fn words(line: &str) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    // Whether the last word can go on.
    let mut open = false;
    for (at, c) in line.char_indices() {
        let end = at + c.len_utf8();
        if c.is_whitespace() {
            open = false;
        } else if dense(c) {
            out.push((at, end));
            open = false;
        } else if open {
            out.last_mut().unwrap().1 = end;
        } else {
            out.push((at, end));
            open = true;
        }
    }
    out
}

fn read(text: &str) -> (Vec<String>, Vec<Word>) {
    let mut kept: Vec<String> = Vec::new();
    let mut out: Vec<Word> = Vec::new();
    let mut bare: Vec<String> = Vec::new();
    let mut gap = 1.0;
    'lines: for line in lines(text) {
        let Some((kind, line)) = line else {
            gap = 1.0;
            continue;
        };
        let n = kept.len();
        let ws = words(&line);
        for (k, &(from, to)) in ws.iter().enumerate() {
            let w = &line[from..to];
            let core = w.trim_start_matches(|c| OPEN.contains(c));
            let plain = core.trim_end_matches(|c| CLOSE.contains(c)).to_lowercase();
            let chars: Vec<char> = plain.chars().collect();
            let last = w.chars().next_back().unwrap_or(' ');
            let yes = |b: bool| b as u8 as f32;
            let mut f = [0.0; FEATS];
            f[kind] = 1.0;
            f[9] = gap;
            f[10] = yes(k == 0);
            f[11] = yes(k + 1 == ws.len());
            f[12] = k.min(30) as f32 / 30.0;
            f[13] = ws.len().min(40) as f32 / 40.0;
            f[14] = n.min(40) as f32 / 40.0;
            f[15] = yes(n == 0);
            f[16] = yes(core.chars().next().is_some_and(char::is_uppercase));
            f[17] = yes(chars.len() > 1 && core.to_uppercase() == core && core.to_lowercase() != core);
            f[18] = yes(w.bytes().any(|b| b.is_ascii_digit()));
            f[19] = yes(".!?。！？…".contains(last));
            f[20] = yes(",;、，；".contains(last));
            f[21] = yes(":：".contains(last));
            f[22] = yes(w.starts_with(|c| OPEN.contains(c)));
            f[23] = chars.len().min(16) as f32 / 16.0;
            let part = |from: usize, to: usize| chars[from.min(chars.len())..to.min(chars.len())].iter().copied();
            let buckets = [
                hash(b'w', chars.iter().copied()),
                hash(b'p', part(0, 4)),
                hash(b's', part(chars.len().saturating_sub(3), chars.len())),
                hash(b'm', part(1, 5)),
            ];
            out.push(Word { line: n, from, to, buckets, feats: f });
            bare.push(plain);
            if out.len() >= MOST {
                kept.push(line);
                break 'lines;
            }
        }
        gap = 0.0;
        kept.push(line);
    }
    let mut count: HashMap<&str, usize> = HashMap::new();
    for w in &bare {
        *count.entry(w).or_default() += 1;
    }
    let size = out.len() as f32 / MOST as f32;
    for (word, w) in out.iter_mut().zip(&bare) {
        word.feats[24] = (count[w.as_str()] - 1).min(8) as f32 / 8.0;
        word.feats[25] = size;
        // As it learned them.
        word.feats.iter_mut().for_each(|f| *f = (*f * 120.0).round_ties_even() / 120.0);
    }
    (kept, out)
}

struct Attend {
    norm: Norm,
    qkv: Linear,
    mix: Linear,
}

struct Block {
    /// How far apart the words its filter looks at are.
    apart: usize,
    norm: Norm,
    /// The filter's weights, a row of the width for each of its taps, and its biases.
    near: Vec<f32>,
    bias: Vec<f32>,
    up: Linear,
    down: Linear,
    attend: Option<Attend>,
}

pub(crate) struct Net {
    heads: usize,
    embed: usize,
    words: Vec<f32>,
    inp: Linear,
    blocks: Vec<Block>,
    norm: Norm,
    ends: Linear,
    size: Vec<f32>,
    none: Linear,
}

impl Net {
    pub(crate) fn read(bytes: &[u8]) -> Option<Net> {
        let mut r = Reader(bytes);
        let head = r.take(8)?;
        if &head[..4] != b"WNM1" {
            return None;
        }
        let (width, heads, embed, layers) = (head[4] as usize * 8, head[5] as usize, head[6] as usize * 8, head[7] as usize);
        // A damaged file says anything.
        if width == 0 || embed == 0 || heads == 0 || width % heads != 0 {
            return None;
        }
        let net = Net {
            heads,
            embed,
            words: r.rows(BUCKETS, embed)?,
            inp: r.linear(embed + FEATS, width)?,
            blocks: (0..layers)
                .map(|_| {
                    let (apart, attends) = (r.take(1)?[0] as usize, r.take(1)?[0] == 1);
                    let norm = r.norm(width)?;
                    let bias = r.floats(width)?;
                    let by_word = r.rows(width, TAPS)?;
                    Some(Block {
                        apart,
                        norm,
                        near: (0..TAPS * width).map(|i| by_word[i % width * TAPS + i / width]).collect(),
                        bias,
                        up: r.linear(width, 3 * width)?,
                        down: r.linear(3 * width, width)?,
                        attend: match attends {
                            true => Some(Attend { norm: r.norm(width)?, qkv: r.linear(width, 3 * width)?, mix: r.linear(width, width)? }),
                            false => None,
                        },
                    })
                })
                .collect::<Option<_>>()?,
            norm: r.norm(width)?,
            ends: r.linear(width, 2 + 2 * POINT)?,
            size: r.floats(LONGEST)?,
            none: r.linear(width, 1)?,
        };
        r.0.is_empty().then_some(net)
    }

    /// The likeliest phrases: how likely each is the name, and its first and last word.
    fn run(&self, words: &[Word]) -> Vec<(f32, usize, usize)> {
        let n = words.len();
        let width = self.inp.outputs();
        let mut x = Vec::with_capacity(n * (self.embed + FEATS));
        for w in words {
            let mut sum = vec![0.0; self.embed];
            w.buckets.iter().for_each(|b| add(&mut sum, &self.words[b * self.embed..][..self.embed]));
            x.extend(sum);
            x.extend(w.feats);
        }
        let mut z = self.inp.run(&x);
        for block in &self.blocks {
            let y = block.norm.run(&z);
            let mut near = vec![0.0f32; n * width];
            for (t, out) in near.chunks_exact_mut(width).enumerate() {
                out.copy_from_slice(&block.bias);
                for tap in 0..TAPS {
                    let Some(from) = (t + tap * block.apart).checked_sub(TAPS / 2 * block.apart).filter(|at| *at < n) else { continue };
                    let (w, y) = (&block.near[tap * width..][..width], &y[from * width..][..width]);
                    out.iter_mut().zip(w.iter().zip(y)).for_each(|(o, (w, y))| *o += w * y);
                }
            }
            let mut up = block.up.run(&near);
            relu(&mut up);
            add(&mut z, &block.down.run(&up));
            if let Some(attend) = &block.attend {
                let mixed = self.attend(attend, &z, n, width);
                add(&mut z, &mixed);
            }
        }
        let z = self.norm.run(&z);
        let ends = self.ends.run(&z);
        let end = |i: usize| &ends[i * (2 + 2 * POINT)..][..2 + 2 * POINT];
        let k = 1.0 / (POINT as f32).sqrt();
        let mut scores = Vec::with_capacity(n * LONGEST);
        for i in 0..n {
            for j in i..n.min(i + LONGEST) {
                if words[j].line != words[i].line {
                    break;
                }
                let (a, z) = (end(i), end(j));
                scores.push((a[0] + z[1] + dot(&a[2..2 + POINT], &z[2 + POINT..]) * k + self.size[j - i], i, j));
            }
        }
        let mut mean = vec![0.0; width];
        z.chunks_exact(width).for_each(|row| add(&mut mean, row));
        mean.iter_mut().for_each(|v| *v /= n as f32);
        let none = self.none.run(&mean)[0];
        let top = scores.iter().map(|s| s.0).fold(none, f32::max);
        let sum: f32 = scores.iter().map(|s| exp(s.0 - top)).sum::<f32>() + exp(none - top);
        scores.iter_mut().for_each(|s| s.0 = exp(s.0 - top) / sum);
        scores.sort_by(|a, b| b.0.total_cmp(&a.0));
        scores.truncate(CHOICES);
        scores
    }

    fn attend(&self, a: &Attend, z: &[f32], n: usize, width: usize) -> Vec<f32> {
        let size = width / self.heads;
        let scale = 1.0 / (size as f32).sqrt();
        let qkv = a.qkv.run(&a.norm.run(z));
        let mut mixed = vec![0.0f32; n * width];
        let mut p = vec![0.0f32; n];
        for h in 0..self.heads {
            let part = |i: usize, which: usize| &qkv[i * 3 * width + which * width + h * size..][..size];
            // Every word's key, one number of them all after another, and their values in turn.
            let mut keys = vec![0.0f32; size * n];
            for i in 0..n {
                part(i, 1).iter().enumerate().for_each(|(d, v)| keys[d * n + i] = *v);
            }
            let values: Vec<f32> = (0..n).flat_map(|i| part(i, 2)).copied().collect();
            for i in 0..n {
                let q: Vec<f32> = part(i, 0).iter().map(|v| v * scale).collect();
                p.fill(0.0);
                blend(&mut p, &q, &keys, n);
                let top = p.iter().copied().fold(f32::MIN, f32::max);
                p.iter_mut().for_each(|p| *p = exp(*p - top));
                let sum: f32 = p.iter().sum();
                p.iter_mut().for_each(|p| *p /= sum);
                blend(&mut mixed[i * width + h * size..][..size], &p, &values, size);
            }
        }
        a.mix.run(&mixed)
    }
}

/// The phrase as a name, without the marks around it.
fn tidy(phrase: &str) -> String {
    let has = |c: char| phrase.chars().filter(|x| *x == c).count();
    let open = if has('(') <= has(')') && !phrase.starts_with('(') { OPEN } else { "\"'“”‘’«»„" };
    let mut s = phrase.trim_start_matches(|c| open.contains(c)).trim_end_matches(|c| ".,;:。、，；： ".contains(c));
    for (open, close) in [('(', ')'), ('“', '”'), ('«', '»'), ('「', '」'), ('『', '』'), ('（', '）')] {
        if let Some(rest) = s.strip_suffix(close).filter(|_| !s.contains(open)) {
            s = rest;
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether a phrase can be a name: with letters, no address, and not too long.
fn fits(phrase: &str) -> bool {
    let letters = phrase.chars().filter(|c| c.is_alphabetic()).count();
    phrase.chars().count() <= WIDEST
        && !["@", "://", "www."].iter().any(|a| phrase.contains(a))
        && letters >= if phrase.contains(dense) { 2 } else { 3 }
}

/// The phrase that names a document best, and how sure that is, from 0 to 1. `text` is the document
/// as Markdown.
pub(crate) fn likeliest(text: &str, net: &Net) -> Option<(String, f32)> {
    let (lines, words) = read(text);
    if words.is_empty() {
        return None;
    }
    let phrase = |from: usize, to: usize| &lines[words[from].line][words[from].from..words[to].to];
    let mut likely = net.run(&words);
    // One as long as the limit was cut off by it.
    likely.retain(|(p, from, to)| *p > 1e-6 && to - from + 1 < LONGEST && fits(phrase(*from, *to)));
    // Much the same phrase can be there with a word more or less, each only a little likely. So it's
    // the one that has the most in common with all of them.
    let shared = |(from, to): (usize, usize)| -> f32 {
        likely.iter().map(|&(p, a, b)| p * 2.0 * (to.min(b) + 1).saturating_sub(from.max(a)) as f32 / (to - from + b - a + 2) as f32).sum()
    };
    let mut best: Option<(f32, usize, usize)> = None;
    for &(_, from, to) in &likely {
        let sure = shared((from, to));
        if best.is_none_or(|b| sure > b.0) {
            best = Some((sure, from, to));
        }
    }
    let (sure, mut from, mut to) = best?;
    // In a script without spaces a phrase can end inside a word, so one that's most of its line is the line.
    if phrase(from, to).contains(dense) {
        let line = words[from].line;
        let start = words.partition_point(|w| w.line < line);
        let end = words.partition_point(|w| w.line <= line) - 1;
        if (to - from + 1) * 10 >= (end - start + 1) * 7 && fits(phrase(start, end)) {
            (from, to) = (start, end);
        }
    }
    Some((tidy(phrase(from, to)), sure))
}

/// A name for a document, or `None` when nothing in it clearly is one. `model` is `src/lib/nameModel.bin`.
pub fn name_document(text: &str, model: &[u8]) -> Option<String> {
    likeliest(text, &Net::read(model)?).filter(|(name, sure)| *sure >= SURE && !name.is_empty()).map(|(name, _)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: &[u8] = include_bytes!("../../../src/lib/nameModel.bin");

    /// `name-model/same.py` writes these with what the network says in Python.
    #[test]
    fn it_says_the_same_as_in_training() {
        let samples: Vec<(String, String, f32)> = serde_json::from_str(include_str!("../name-model/same.json")).unwrap();
        assert!(samples.len() > 10);
        let net = Net::read(MODEL).unwrap();
        for (text, name, sure) in samples {
            let (here, sure_here) = likeliest(&text, &net).unwrap();
            assert_eq!(here, name, "{text}");
            assert!((sure - sure_here).abs() < 0.01, "{name}: {sure} and {sure_here}");
        }
    }

    #[test]
    fn a_title_names_a_document_and_a_greeting_does_not() {
        let body = "Dear Ms Okafor,\n\nThank you for coming to see us last week. We all enjoyed it, and the children still talk about the songs.\n\nYours sincerely,\nTom Ferris";
        assert_eq!(name_document(body, MODEL), None);
        let title = "Effect of Temperature on the Rate of Yeast Fermentation";
        assert_eq!(
            name_document(
                &format!("# {title}\n\n## Aim\n\nTo find out how temperature changes how much gas yeast makes in ten minutes."),
                MODEL
            )
            .as_deref(),
            Some(title)
        );
        assert_eq!(name_document("", MODEL), None);
    }

    #[test]
    fn a_damaged_network_names_nothing() {
        let text = "# A title\n\nAnd some text under it.";
        for end in [0, 3, 8, 1000, MODEL.len() - 1] {
            assert_eq!(name_document(text, &MODEL[..end]), None);
        }
        for byte in 4..8 {
            let mut model = MODEL.to_vec();
            model[byte] ^= 0xff;
            assert_eq!(name_document(text, &model), None);
        }
    }

    #[test]
    fn a_long_title_without_spaces_is_whole() {
        let body = "今年业务有所增长，各部门完成了主要任务。下面说明具体情况和问题。";
        for title in
            ["二〇二六年第三季度华东地区销售情况总结及下一季度工作计划", "东部地区停车场与道路照明设施改造工程的调查报告书及后续安排"]
        {
            assert_eq!(name_document(&format!("# {title}\n\n{body}"), MODEL).as_deref(), Some(title));
        }
    }

    #[test]
    fn a_strange_text_does_not_hold_up_the_rest() {
        let started = std::time::Instant::now();
        let net = net();
        for text in ["[".repeat(200_000), "![".repeat(100_000), "é".repeat(200_000), "a ".repeat(200_000)] {
            likeliest(&text, net);
        }
        // A second or so here without optimizing. It took minutes when all of it was read.
        assert!(started.elapsed().as_secs() < 60);
    }

    fn net() -> &'static Net {
        static NET: std::sync::OnceLock<Net> = std::sync::OnceLock::new();
        NET.get_or_init(|| Net::read(MODEL).unwrap())
    }

    proptest::proptest! {
        #[test]
        fn a_name_is_in_the_text(text in "([a-zA-Z#*|>_`()!“”.:,0-9 é書類の\\n-]{0,200})") {
            let (lines, words) = read(&text);
            for w in &words {
                proptest::prop_assert!(!lines[w.line][w.from..w.to].is_empty());
            }
            if let Some((name, _)) = likeliest(&text, net()) {
                let squash = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
                proptest::prop_assert!(squash(&text).contains(&squash(&name)));
            }
        }
    }
}
