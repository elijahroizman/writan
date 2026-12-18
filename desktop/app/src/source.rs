// Text files save in the encoding they were opened in, as main's textdecode.ts
// and textcodec.ts do: UTF-8 (with its byte-order mark if it had one), UTF-16
// or UTF-32 with a byte-order mark, or Windows-1252 for bytes that aren't
// UTF-8. The editor sees `\n` only. Lines the edit didn't touch keep their own
// ending, and new lines take the file's first ending. The editor owns the live
// buffer, selections, layout and undo history.
use anyhow::{Result, bail};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Utf32Le,
    Utf32Be,
    Windows1252,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    Lf,
    CrLf,
    Cr,
}
impl Ending {
    fn text(self) -> &'static str {
        match self {
            Ending::Lf => "\n",
            Ending::CrLf => "\r\n",
            Ending::Cr => "\r",
        }
    }
}

pub struct SourceFormat {
    encoding: Encoding,
    /// The first line ending, which new lines take.
    ending: Ending,
    /// A file with more than one kind of ending: its text as the editor first
    /// saw it and each line's ending, so lines the edit missed keep theirs.
    mixed: Option<Box<(String, Vec<Ending>)>>,
    /// A file whose bytes don't decode cleanly. It saves unchanged or not at all.
    malformed: Option<Box<[u8]>>,
}

// Bytes 0x80 to 0x9F in Windows-1252. The five unassigned bytes map to the C1
// controls, as the WHATWG decoder does, so every byte reads and writes back.
const CP1252: [char; 32] = [
    '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}', '\u{8f}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}', '\u{178}',
];

fn cp1252_byte(c: char) -> Option<u8> {
    match c as u32 {
        n @ (0..=0x7f | 0xa0..=0xff) => Some(n as u8),
        _ => CP1252.iter().position(|&x| x == c).map(|i| 0x80 + i as u8),
    }
}

/// `FF FE 00 00` starts UTF-32LE and also a UTF-16LE file whose first
/// character is U+0000. Treat it as UTF-32 when it reads as UTF-32, or when a
/// truncated file's first character looks like UTF-32, so a lossy save is caught.
fn utf32_le(b: &[u8]) -> bool {
    if b.len() == 4 || (b.len() >= 8 && b[6] == 0 && b[7] == 0 && (b[4] != 0 || b[5] != 0)) {
        return true;
    }
    b.len().is_multiple_of(4)
        && b[4..].as_chunks::<4>().0.iter().all(|c| {
            let n = u32::from_le_bytes(*c);
            char::from_u32(n).is_some()
        })
}

/// The text and its encoding, and whether decoding replaced anything.
pub fn decode(b: &[u8]) -> (String, Encoding, bool) {
    if let Some(body) = b.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        let text = String::from_utf8_lossy(body);
        let bad = matches!(text, std::borrow::Cow::Owned(_));
        return (text.into_owned(), Encoding::Utf8Bom, bad);
    }
    let utf32 = |le: bool| {
        let body = &b[4..];
        let mut bad = !body.len().is_multiple_of(4);
        let mut text: String = body
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| {
                let n = if le {
                    u32::from_le_bytes(c)
                } else {
                    u32::from_be_bytes(c)
                };
                char::from_u32(n).unwrap_or_else(|| {
                    bad = true;
                    '\u{fffd}'
                })
            })
            .collect();
        if !body.len().is_multiple_of(4) {
            text.push('\u{fffd}');
        }
        (text, bad)
    };
    if b.starts_with(&[0xff, 0xfe, 0, 0]) && utf32_le(b) {
        let (text, bad) = utf32(true);
        return (text, Encoding::Utf32Le, bad);
    }
    if b.starts_with(&[0, 0, 0xfe, 0xff]) {
        let (text, bad) = utf32(false);
        return (text, Encoding::Utf32Be, bad);
    }
    for (bom, le, encoding) in [
        ([0xff, 0xfe], true, Encoding::Utf16Le),
        ([0xfe, 0xff], false, Encoding::Utf16Be),
    ] {
        if let Some(body) = b.strip_prefix(&bom) {
            let units = body.as_chunks::<2>().0.iter().map(|&c| {
                if le {
                    u16::from_le_bytes(c)
                } else {
                    u16::from_be_bytes(c)
                }
            });
            let mut bad = !body.len().is_multiple_of(2);
            let mut text: String = char::decode_utf16(units)
                .map(|c| {
                    c.unwrap_or_else(|_| {
                        bad = true;
                        '\u{fffd}'
                    })
                })
                .collect();
            if !body.len().is_multiple_of(2) {
                text.push('\u{fffd}');
            }
            return (text, encoding, bad);
        }
    }
    match std::str::from_utf8(b) {
        Ok(text) => (text.to_owned(), Encoding::Utf8, false),
        Err(_) => (
            b.iter()
                .map(|&c| match c {
                    0x80..=0x9f => CP1252[c as usize - 0x80],
                    _ => c as char,
                })
                .collect(),
            Encoding::Windows1252,
            false,
        ),
    }
}

/// `text` in `encoding`. Windows-1252 text with a character it has no byte
/// for, like an emoji typed in, saves as UTF-8 so nothing typed is lost.
pub fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 4);
    match encoding {
        Encoding::Utf8 => out.extend_from_slice(text.as_bytes()),
        Encoding::Utf8Bom => {
            out.extend_from_slice(&[0xef, 0xbb, 0xbf]);
            out.extend_from_slice(text.as_bytes())
        }
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let le = encoding == Encoding::Utf16Le;
            for unit in std::iter::once(0xfeff).chain(text.encode_utf16()) {
                out.extend_from_slice(&if le {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                })
            }
        }
        Encoding::Utf32Le | Encoding::Utf32Be => {
            let le = encoding == Encoding::Utf32Le;
            for c in std::iter::once('\u{feff}').chain(text.chars()) {
                out.extend_from_slice(&if le {
                    (c as u32).to_le_bytes()
                } else {
                    (c as u32).to_be_bytes()
                })
            }
        }
        Encoding::Windows1252 => {
            for c in text.chars() {
                match cp1252_byte(c) {
                    Some(b) => out.push(b),
                    None => return encode(text, Encoding::Utf8),
                }
            }
        }
    }
    out
}

/// The text with `\n` endings, and each line's ending in the original.
fn split_endings(raw: &str) -> (String, Vec<Ending>) {
    let mut text = String::with_capacity(raw.len());
    let mut endings = Vec::new();
    let mut rest = raw;
    while let Some(i) = rest.find(['\r', '\n']) {
        text.push_str(&rest[..i]);
        text.push('\n');
        let ending = if rest[i..].starts_with("\r\n") {
            Ending::CrLf
        } else if rest.as_bytes()[i] == b'\r' {
            Ending::Cr
        } else {
            Ending::Lf
        };
        rest = &rest[i + ending.text().len()..];
        endings.push(ending);
    }
    text.push_str(rest);
    (text, endings)
}

impl SourceFormat {
    pub fn read(bytes: &[u8]) -> Result<(Self, String)> {
        let (raw, encoding, bad) = decode(bytes);
        let (text, endings) = split_endings(&raw);
        let ending = endings.first().copied().unwrap_or(Ending::Lf);
        let mixed = endings
            .iter()
            .any(|&e| e != ending)
            .then(|| Box::new((text.clone(), endings)));
        Ok((
            Self {
                encoding,
                ending,
                mixed,
                malformed: bad.then(|| bytes.into()),
            },
            text,
        ))
    }
    #[cfg(test)]
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }
    /// The bytes to save. Fails for a malformed file that was edited, as main does.
    pub fn encode(&self, text: &str) -> Result<Vec<u8>> {
        let raw = self.with_endings(text);
        if let Some(original) = &self.malformed {
            let (same, ..) = decode(original);
            if same == raw {
                return Ok(original.to_vec());
            }
            let kind = match self.encoding {
                Encoding::Utf16Le | Encoding::Utf16Be => "UTF-16",
                Encoding::Utf32Le | Encoding::Utf32Be => "UTF-32",
                _ => "UTF-8",
            };
            bail!(
                "This file contains invalid {kind} bytes. Saving edits would replace them. Undo your edits or repair the file’s encoding before saving."
            );
        }
        Ok(encode(&raw, self.encoding))
    }
    fn with_endings(&self, text: &str) -> String {
        let Some(mixed) = &self.mixed else {
            return match self.ending {
                Ending::Lf => text.to_owned(),
                e => text.replace('\n', e.text()),
            };
        };
        let (original, endings) = &**mixed;
        let old: Vec<&str> = original.split('\n').collect();
        let new: Vec<&str> = text.split('\n').collect();
        let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let mut out = String::with_capacity(text.len() + text.len() / 32);
        // Lines in the changed middle that match a nearby old line keep its ending.
        let mut at = prefix;
        let end = old.len() - suffix;
        for (i, line) in new.iter().enumerate() {
            out.push_str(line);
            if i + 1 == new.len() {
                break;
            }
            let ending = if i < prefix {
                endings[i]
            } else if i >= new.len() - suffix {
                endings[old.len() - (new.len() - i)]
            } else {
                match (at..end.min(at + 64)).find(|&j| old[j] == *line) {
                    Some(j) => {
                        at = j + 1;
                        endings.get(j).copied().unwrap_or(self.ending)
                    }
                    None => self.ending,
                }
            };
            out.push_str(ending.text());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_round_trip() -> Result<()> {
        for sample in [
            "",
            "a\nb\n",
            "\u{feff}Ω\r\n📝\r\n",
            "mixed\r\nline\nendings\rold mac\r\n",
            "a\0b",
        ] {
            let (format, text) = SourceFormat::read(sample.as_bytes())?;
            assert!(!text.contains('\r'));
            assert_eq!(format.encode(&text)?, sample.as_bytes());
        }
        let (format, _) = SourceFormat::read(b"one\r\ntwo")?;
        assert_eq!(format.encode("x\ny")?, b"x\r\ny");
        let (format, text) = SourceFormat::read(b"old\rmac")?;
        assert_eq!(text, "old\nmac");
        assert_eq!(format.encode("old\nmac\nnew")?, b"old\rmac\rnew");
        Ok(())
    }

    #[test]
    fn untouched_lines_keep_their_endings() -> Result<()> {
        let (format, text) = SourceFormat::read(b"a\r\nb\nc\r\nd\ne")?;
        assert_eq!(text, "a\nb\nc\nd\ne");
        // An edit on one line, a new line and a removed line.
        let edited = "a\nB\nnew\nc\ne";
        assert_eq!(format.encode(edited)?, b"a\r\nB\r\nnew\r\nc\r\ne");
        // Undoing restores the original bytes.
        assert_eq!(format.encode(&text)?, b"a\r\nb\nc\r\nd\ne");
        Ok(())
    }

    #[test]
    fn encodings_round_trip() -> Result<()> {
        let text = "Grüße, 日本 😀\nnext";
        for encoding in [
            Encoding::Utf8Bom,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
            Encoding::Utf32Le,
            Encoding::Utf32Be,
        ] {
            let bytes = encode(text, encoding);
            let (format, read) = SourceFormat::read(&bytes)?;
            assert_eq!((read.as_str(), format.encoding()), (text, encoding));
            assert_eq!(format.encode(&read)?, bytes);
        }
        Ok(())
    }

    #[test]
    fn windows_1252_reads_every_byte_and_saves_emoji_as_utf8() -> Result<()> {
        let bytes: Vec<u8> = (0..=255u8).filter(|&b| b != b'\r' && b != b'\n').collect();
        let (format, text) = SourceFormat::read(&bytes)?;
        assert_eq!(format.encoding(), Encoding::Windows1252);
        assert!(text.contains('€') && text.contains('—'));
        assert_eq!(format.encode(&text)?, bytes);
        let (format, text) = SourceFormat::read(b"caf\xe9")?;
        assert_eq!(text, "café");
        assert_eq!(format.encode("café 😀")?, "café 😀".as_bytes());
        Ok(())
    }

    #[test]
    fn malformed_files_save_only_unchanged() -> Result<()> {
        let mut bytes = vec![0xef, 0xbb, 0xbf];
        bytes.extend_from_slice(b"ok \xff bad");
        let (format, text) = SourceFormat::read(&bytes)?;
        assert_eq!(format.encode(&text)?, bytes);
        let error = format.encode("edited").unwrap_err().to_string();
        assert!(error.contains("invalid UTF-8 bytes"), "{error}");
        // A truncated UTF-16 file is malformed too.
        let (format, text) = SourceFormat::read(&[0xff, 0xfe, b'a', 0, b'b'])?;
        assert_eq!(format.encode(&text)?, [0xff, 0xfe, b'a', 0, b'b']);
        assert!(format.encode("x").is_err());
        Ok(())
    }
}
