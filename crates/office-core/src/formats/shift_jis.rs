//! Shift-JIS as Windows has it (code page 932), which Excel saves CSV files in on a Japanese
//! computer. Nothing in such a file says so, so [`decode`] takes only one it can be sure of.

use std::collections::HashMap;

/// The two-byte characters as little-endian UTF-16, by lead byte (0x81–0x9F, 0xE0–0xFC) then
/// trail byte (0x40–0x7E, 0x80–0xFC). 0 is none. Made from Python's `cp932` codec.
static TABLE: &[u8] = include_bytes!("shift_jis.bin");
const TRAILS: usize = 188;

fn pair(lead: u8, trail: u8) -> Option<char> {
    let row = match lead {
        0x81..=0x9F => lead - 0x81,
        0xE0..=0xFC => lead - 0xE0 + 31,
        _ => return None,
    };
    let col = match trail {
        0x40..=0x7E => trail - 0x40,
        0x80..=0xFC => trail - 0x41,
        _ => return None,
    };
    let at = (usize::from(row) * TRAILS + usize::from(col)) * 2;
    char::from_u32(u32::from(u16::from_le_bytes([TABLE[at], TABLE[at + 1]]))).filter(|&c| c != '\0')
}

/// The text of `bytes` if they're Shift-JIS beyond doubt: they decode whole, encode back to the
/// same bytes, and somewhere have three Japanese characters in a row.
///
/// Windows-1252 text can decode too, as its curly quotes and dashes are lead bytes (`it’s` is
/// `it痴`), but such a character stands alone or, in a line of dashes, repeats itself.
pub(super) fn decode(bytes: &[u8]) -> Option<String> {
    let mut text = String::with_capacity(bytes.len() * 3 / 2);
    let mut run: Vec<char> = Vec::new();
    let mut sure = false;
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        i += 1;
        match b {
            0..=0x7F => text.push(char::from(b)),
            // Half-width katakana.
            0xA1..=0xDF => text.push(char::from_u32(0xFF61 + u32::from(b - 0xA1))?),
            _ => {
                let c = pair(b, *bytes.get(i)?)?;
                i += 1;
                text.push(c);
                // The common characters. Text in other old encodings has its letters above these.
                if b <= 0x9F {
                    run.push(c);
                    sure = sure || run.len() >= 3 && run.iter().any(|&r| r != run[0]);
                    continue;
                }
            }
        }
        run.clear();
    }
    (sure && Encode::new().bytes(&text).as_deref() == Some(bytes)).then_some(text)
}

/// Characters to their two bytes.
pub(super) struct Encode(HashMap<char, [u8; 2]>);

impl Encode {
    pub(super) fn new() -> Encode {
        let mut map = HashMap::with_capacity(TABLE.len() / 2);
        // A few hundred characters have two codes. Windows writes the first of these.
        for lead in (0x81..=0x9F).chain(0xE0..=0xEC).chain(0xFA..=0xFC).chain(0xED..=0xEE) {
            for trail in 0x40..=0xFC {
                if let Some(c) = pair(lead, trail) {
                    map.entry(c).or_insert([lead, trail]);
                }
            }
        }
        Encode(map)
    }

    /// Puts `c` at the end of `out`, or says it has no code.
    pub(super) fn push(&self, c: char, out: &mut Vec<u8>) -> Option<()> {
        match c {
            '\0'..='\x7F' => out.push(c as u8),
            '\u{FF61}'..='\u{FF9F}' => out.push((c as u32 - 0xFF61) as u8 + 0xA1),
            _ => out.extend(self.0.get(&c)?),
        }
        Some(())
    }

    fn bytes(&self, text: &str) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(text.len());
        text.chars().try_for_each(|c| self.push(c, &mut out))?;
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_japanese_text_is_shift_jis() {
        // 国債金利情報,1年 and ﾃｽﾄ
        let rates = b"\x8d\x91\x8d\xc2\x8b\xe0\x97\x98\x8f\xee\x95\xf1,1\x94N,\xc3\xbd\xc4\r\n";
        assert_eq!(decode(rates).as_deref(), Some("国債金利情報,1年,ﾃｽﾄ\r\n"));
        for western in [
            &b"it\x92s,don\x92t,\x93Hello\x94 \x96 caf\xe9\n"[..],
            b"\x97\x97\x97\x97\x97\x97\x97\x97,\x96\x96\x96\x96\x96\x96\n",
            b"\x85\x85\x85\x85\x85\x85 \x91\x92\x91\x92\x91\x92\n",
            b"Stra\xdfe;Gr\xf6\xdfe;\xfcber\n",
            // Windows-1251, GBK and EUC-JP.
            b"\xcf\xf0\xe8\xe2\xe5\xf2,\xec\xe8\xf0\n",
            b"\xd6\xd0\xb9\xfa\xc8\xcb\xc3\xf1\n",
            b"\xc6\xfc\xcb\xdc\xb8\xec\xa4\xc7\xa4\xb9\n",
            b"\x8d\x91\x8d\xc2\x8b\xe0\x97",
        ] {
            assert_eq!(decode(western), None, "{western:x?}");
        }
    }

    #[test]
    fn every_character_encodes() {
        let encode = Encode::new();
        for lead in 0x81..=0xFC {
            for trail in 0x40..=0xFC {
                if let Some(c) = pair(lead, trail) {
                    let bytes = encode.bytes(&c.to_string()).unwrap();
                    assert_eq!(pair(bytes[0], bytes[1]), Some(c));
                }
            }
        }
        assert_eq!(encode.bytes("é"), None);
        // Of a character's two codes, the one Windows writes.
        assert_eq!(encode.bytes("纊∪Ⅰ").unwrap(), b"\xfa\x5c\x81\xbe\x87\x54");
    }
}
