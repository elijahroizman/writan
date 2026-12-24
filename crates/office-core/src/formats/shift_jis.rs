//! Shift-JIS as Windows writes it (code page 932), which Excel in Japan saves CSV files in.
//!
//! Every byte reads as something and writes back as it was: one that isn't Shift-JIS goes to a
//! private-use character of its own, so reading a file wrongly never damages it.

/// The characters of the two-byte codes, 188 to each lead byte in [`row`]'s order, as UTF-16
/// (little-endian, 0 for a code that isn't used). Made with Python's `cp932` codec.
static TABLE: &[u8; ROWS * 188 * 2] = include_bytes!("cp932.bin");
const ROWS: usize = 50;

/// Where a lead byte's characters are in [`TABLE`].
fn row(lead: u8) -> Option<usize> {
    Some(match lead {
        0x81..=0x9F => lead - 0x81,
        0xE0..=0xEF => lead - 0xE0 + 31,
        0xFA..=0xFC => lead - 0xFA + 47,
        _ => return None,
    } as usize)
}

/// The private-use characters of codes there's no other way to write back: this and the code. It's
/// either one Windows doesn't write its character with, for [`plain`] to turn into that, or a byte
/// that isn't Shift-JIS and a zero. All are past the ones icon fonts use.
const RAW: u32 = 0xF0000;

fn column(trail: u8) -> Option<usize> {
    match trail {
        0x40..=0x7E => Some(trail as usize - 0x40),
        0x80..=0xFC => Some(trail as usize - 0x41),
        _ => None,
    }
}

fn pair(lead: u8, trail: u8) -> Option<char> {
    let column = column(trail)?;
    if let 0xF0..=0xF9 = lead {
        return char::from_u32(0xE000 + (lead as u32 - 0xF0) * 188 + column as u32);
    }
    let at = (row(lead)? * 188 + column) * 2;
    char::from_u32(u16::from_le_bytes([TABLE[at], TABLE[at + 1]]) as u32).filter(|&c| c != '\0')
}

fn raw(code: u16) -> char {
    char::from_u32(RAW + code as u32).unwrap_or_default()
}

/// The character that starts at `at`, and how many bytes it takes.
fn char_at(bytes: &[u8], at: usize) -> (char, usize) {
    match bytes[at] {
        b @ 0..=0x7F => (b as char, 1),
        b @ 0xA1..=0xDF => (char::from_u32(0xFF61 + (b as u32 - 0xA1)).unwrap_or_default(), 1),
        b => match bytes.get(at + 1).and_then(|&trail| pair(b, trail)) {
            Some(c) => (c, 2),
            None => (raw(u16::from_be_bytes([b, 0])), 1),
        },
    }
}

/// Reads Shift-JIS. Some characters have two or three codes, of which Windows writes one: the
/// others are left for [`plain`], and whether there are any comes second.
pub fn decode(bytes: &[u8]) -> (String, bool) {
    let mut text = String::with_capacity(bytes.len() + bytes.len() / 4);
    let mut others = false;
    let mut codes = None;
    let mut at = 0;
    while at < bytes.len() {
        let ascii = bytes[at..].iter().position(|b| !b.is_ascii()).unwrap_or(bytes.len() - at);
        text.push_str(std::str::from_utf8(&bytes[at..at + ascii]).unwrap_or_default());
        at += ascii;
        if at == bytes.len() {
            break;
        }
        let (mut c, len) = char_at(bytes, at);
        // The rows that hold characters other rows have too.
        if len == 2 && matches!(bytes[at], 0x87 | 0xED | 0xEE | 0xFA) {
            let code = u16::from_be_bytes([bytes[at], bytes[at + 1]]);
            if codes.get_or_insert_with(Codes::new).of(c) != Some(code) {
                (c, others) = (raw(code), true);
            }
        }
        text.push(c);
        at += len;
    }
    (text, others)
}

/// The text with the characters it's meant to show, when [`decode`] left codes in it.
pub fn plain(text: &str) -> Option<String> {
    let shown = |c: char| {
        let [lead, trail] = u16::try_from((c as u32).checked_sub(RAW)?).ok()?.to_be_bytes();
        pair(lead, trail)
    };
    text.contains(|c| shown(c).is_some()).then(|| text.chars().map(|c| shown(c).unwrap_or(c)).collect())
}

/// The codes characters are written with.
pub struct Codes(Vec<u16>);

impl Codes {
    /// Windows' codes.
    pub fn new() -> Codes {
        let mut codes = vec![0u16; 0x10000];
        // Of a character's codes Windows writes the first, with rows ED and EE after the rest.
        let leads = (0x81..=0x9F).chain(0xE0..=0xEC).chain(0xFA..=0xFC).chain(0xED..=0xEE);
        for lead in leads {
            for trail in 0x40..=0xFC {
                if let Some(c) = pair(lead, trail) {
                    let code = &mut codes[c as usize & 0xFFFF];
                    if *code == 0 {
                        *code = u16::from_be_bytes([lead, trail]);
                    }
                }
            }
        }
        // What a Mac types for characters Windows has others for, which look the same.
        for (typed, same) in [('〜', '～'), ('−', '－'), ('‖', '∥'), ('—', '―'), ('¢', '￠'), ('£', '￡'), ('¬', '￢')] {
            codes[typed as usize] = codes[same as usize];
        }
        Codes(codes)
    }

    /// A character's code: one byte below 0x100, else two.
    pub fn of(&self, c: char) -> Option<u16> {
        match c as u32 {
            n @ 0..=0x7F => Some(n as u16),
            n @ 0xFF61..=0xFF9F => Some((n - 0xFF61 + 0xA1) as u16),
            n @ 0xE000..=0xE757 => {
                let (lead, column) = ((n - 0xE000) / 188 + 0xF0, (n - 0xE000) % 188);
                Some((lead << 8 | (column + if column < 63 { 0x40 } else { 0x41 })) as u16)
            }
            n @ RAW..=0xFFFFF => match ((n - RAW) as u16).to_be_bytes() {
                [byte @ 0x80..=0xFF, 0] => Some(byte as u16),
                [lead, trail] => pair(lead, trail).map(|_| (n - RAW) as u16),
            },
            n => self.0.get(n as usize).copied().filter(|&code| code != 0),
        }
    }
}

/// Whether bytes that aren't UTF-8 are Japanese and not Western European.
///
/// Most Western files are also possible Shift-JIS (`it’s` is `it痴`), so this counts what the
/// bytes would be in each: common kana and kanji that make no sense in Western text (`‚±‚ñ` for
/// こん), against an accented letter, quote or dash where one would be. Only a file that is clearly
/// Japanese is read as such. Half-width katakana (`±²³`) say nothing.
pub fn detect(bytes: &[u8]) -> bool {
    /// Characters one reading has to lead by to be taken without going through the rest.
    const SURE: usize = 1000;
    let edge = |b: Option<&u8>| b.is_none_or(|b| matches!(b, b',' | b';' | b'\t' | b'"' | b'\n' | b'\r'));
    let (mut japanese, mut western) = (0usize, 0usize);
    // The last character was Japanese, and how many just before this one could be either. Those
    // next to one that's Japanese are too.
    let (mut after, mut unsure) = (false, 0usize);
    // The field has had nothing but common kanji and kana so far.
    let mut whole = false;
    let mut at = 0;
    while at < bytes.len() && japanese.abs_diff(western) <= SURE {
        let lead = bytes[at];
        let (_, len) = char_at(bytes, at);
        let before = at.checked_sub(1).map(|i| bytes[i]);
        at += len;
        if lead.is_ascii() || (0xA1..=0xDF).contains(&lead) {
            (after, unsure, whole) = (false, 0, false);
            continue;
        }
        // Not Shift-JIS, or a code for people's own characters, which is where `ñ`, `ó` and `ö` are.
        if len == 1 || (0xF0..=0xF9).contains(&lead) {
            western += 10;
            (after, unsure, whole) = (false, 0, false);
            continue;
        }
        let trail = bytes[at - 1];
        whole |= edge(before.as_ref());
        // One such byte between letters is a letter or an apostrophe, whatever the encoding.
        let in_word = trail.is_ascii_alphabetic()
            && before.is_some_and(|b| b.is_ascii_alphabetic())
            && !after
            && !(whole && !matches!(lead, 0x95..=0x97));
        // Two quotes, bullets or dashes can stand together, and `|` can come after any symbol.
        let in_row = matches!(lead, 0x91..=0x97) && matches!(trail, 0x91..=0x97);
        if in_word || in_row || (trail == b'|' && lead >= 0x84 && !after) {
            western += 1;
            (after, unsure, whole) = (false, 0, false);
            continue;
        }
        let latin = trail.is_ascii_alphabetic() || trail >= 0xC0;
        // Those, and Š, Œ, Ž, š, œ, ž and Ÿ.
        let letter = latin || matches!(trail, 0x8A | 0x8C | 0x8E | 0x9A | 0x9C | 0x9E | 0x9F);
        let common = lead <= 0x97 || (lead == 0x98 && trail < 0x9F);
        whole &= common;
        let sure = match lead {
            // Š, Œ and Ž, and „ before a letter.
            0x84 | 0x8A | 0x8C | 0x8E => !latin,
            // An opening quote doesn't follow a digit. It can be before a letter, `¡` or `¿`.
            0x91 | 0x93 => !(letter || matches!(trail, 0xA1 | 0xBF)) || before.is_some_and(|b| b.is_ascii_digit()),
            0x92 => !letter,
            // A closing quote is before a space or the like, or a letter in `2”x4”`. But `1”N` is
            // 1年, the first year.
            0x94 => trail == b'N' || !trail.is_ascii_alphabetic(),
            // Bullets and dashes can be before most things, as in `£5–£10` and `—¿Qué?`.
            0x95..=0x97 => !letter && (0x80..0xA0).contains(&trail),
            // Kanji past the common ones are rare enough that `é` and `n` are likelier.
            _ => common,
        };
        // A whole field of them, such as 男, isn't accented letters or quotes and a letter each.
        let field = whole && edge(bytes.get(at)) && (unsure > 0 || !matches!(lead, 0x95..=0x97));
        if sure || field || after {
            japanese += 1 + unsure;
            western -= unsure;
            (after, unsure) = (true, 0);
        } else {
            western += 1;
            unsure += 1;
        }
    }
    japanese >= 2 && japanese > 2 * western
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(text: &str) -> Vec<u8> {
        let codes = Codes::new();
        text.chars().map(|c| codes.of(c).unwrap()).flat_map(|c| if c < 0x100 { vec![c as u8] } else { c.to_be_bytes().to_vec() }).collect()
    }

    #[test]
    fn any_bytes_write_back_as_they_were() {
        let mut bytes = Vec::new();
        for lead in 0x80..=0xFF {
            for trail in 0..=0xFF {
                bytes.extend([lead, trail, b',', lead, lead, trail, b'\n']);
            }
        }
        bytes.push(0x81);
        assert_eq!(encode(&decode(&bytes).0), bytes);
    }

    #[test]
    fn characters_with_two_codes_are_written_as_windows_does() {
        // ∩, Ⅰ, ㈱ and 髙: the code Windows writes, then another.
        for (shown, code, other) in [("∩", 0x81BFu16, 0x879Bu16), ("Ⅰ", 0x8754, 0xFA4A), ("㈱", 0x878A, 0xFA58), ("髙", 0xFBFC, 0xEEE0)]
        {
            assert_eq!(decode(&code.to_be_bytes()), (shown.into(), false));
            let (text, others) = decode(&other.to_be_bytes());
            assert_eq!((plain(&text).as_deref(), others), (Some(shown), true));
            assert_eq!(encode(shown), code.to_be_bytes());
        }
        // What a Mac types for the same characters.
        assert_eq!(encode("〜−"), b"\x81\x60\x81\x7C");
        assert_eq!(Codes::new().of('é'), None);
        assert_eq!(Codes::new().of('😀'), None);
        assert_eq!(Codes::new().of('\u{F0080}'), None, "an icon");
    }

    #[test]
    fn only_clearly_japanese_text_is_detected() {
        for text in [
            "年度,金額\n2026,100\n",
            "基準日,1年,2年,3年\n",
            "氏名,性別,ﾌﾘｶﾞﾅ\n田中,男,ﾀﾅｶ\n",
            "前兆,男役,徹底的\n",
            "コスト,データ\n",
            "はい,いいえ\n",
            "日付,氏名\n2026/01/05,遠藤\n",
            "Account,Debit\n売掛金,100\n",
        ] {
            let bytes = encode(text);
            assert!(detect(&bytes), "{text}");
            // A character cut in half, as programs with fixed field lengths leave, changes nothing.
            assert!(detect(&[&bytes.repeat(20)[..], b"\x93,1\n"].concat()), "{text}");
        }
        // Windows-1252, all but the last few of it possible Shift-JIS.
        for western in [
            &b"it\x92s,don\x92t,rock\x92n\x92roll,l\x92\xE9t\xE9s\n"[..], // it’s, rock’n’roll, l’étés
            b"g\xE9n\xE9r\xE9s,\xE9n\xE9s\n",
            b"\x97|\x97|\x97|5\n\x97|\x97|\x97|1\n", // —|—|—|5
            b"\x93\x91x\x92\x94\n",                  // “‘x’”
            b"\x97\x97,\x97\x97\n",
            b"2\x94x4,1/2\x94x3,5\x94x7\n",
            b"\x8Ekoda,\x8Aime,\x8Cuvre\n",
            b"\xB1\xB2\xB3,\xC4\xD6\xDC\n",
            b"caf\xE9,Stra\xDFe\n",
            b"\x80 5,\x80 6\n",
            b"Socks,\xA320\x96\xA350\nShirt,\xA350\x96\xA3100\n", // £20–£50
            b"\x97\xA1Hola!\n\x97\xBFQui\xE9n?\n",                // —¡Hola!
        ] {
            assert!(!detect(western), "{}", String::from_utf8_lossy(western));
        }
        // One Japanese name doesn't make a Western file Japanese.
        assert!(!detect(&[&b"it\x92s,caf\xE9\n".repeat(10)[..], &encode("東京,大阪\n")].concat()));
    }
}
