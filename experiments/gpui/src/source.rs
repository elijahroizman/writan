// The editor owns the live buffer, selections, layout and undo history.
// Keep the on-disk representation independent of window and editor lifetime.
use anyhow::{Result, ensure};

pub struct SourceFormat {
    bom: bool,
    crlf: bool,
}
impl SourceFormat {
    pub fn read(bytes: &[u8]) -> Result<(Self, String)> {
        let (bom, body) = if let Some(b) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
            (true, b)
        } else {
            (false, bytes)
        };
        let text = std::str::from_utf8(body)?;
        ensure!(!text.contains('\0'), "Cannot open binary data as text");
        let crlf = text.contains("\r\n")
            && text
                .split_inclusive('\n')
                .all(|s| !s.ends_with('\n') || s.ends_with("\r\n"));
        Ok((
            Self { bom, crlf },
            if crlf {
                text.replace("\r\n", "\n")
            } else {
                text.to_owned()
            },
        ))
    }
    pub fn encode(&self, text: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(text.len() + 3);
        if self.bom {
            out.extend_from_slice(&[0xef, 0xbb, 0xbf]);
        }
        if self.crlf {
            for line in text.split_inclusive('\n') {
                if let Some(body) = line.strip_suffix('\n') {
                    out.extend_from_slice(body.trim_end_matches('\r').as_bytes());
                    out.extend_from_slice(b"\r\n")
                } else {
                    out.extend_from_slice(line.as_bytes())
                }
            }
        } else {
            out.extend_from_slice(text.as_bytes())
        }
        out
    }
}
#[test]
fn text_round_trip() -> Result<()> {
    for sample in [
        "",
        "a\nb\n",
        "\u{feff}Ω\r\n📝\r\n",
        "mixed\r\nline\nendings",
    ] {
        let (format, text) = SourceFormat::read(sample.as_bytes())?;
        assert_eq!(format.encode(&text), sample.as_bytes());
    }
    let (format, _) = SourceFormat::read(b"one\r\ntwo")?;
    assert_eq!(format.encode("x\ny"), b"x\r\ny");
    assert!(SourceFormat::read(&[0xff]).is_err());
    assert!(SourceFormat::read(b"a\0b").is_err());
    Ok(())
}

// Skip fenced code samples when building the outline.
pub fn headings(text: &str) -> Vec<(usize, usize, &str)> {
    let mut headings = vec![];
    let mut offset = 0;
    let mut fence = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let start = offset;
        offset += line.len();
        if let Some(delimiter) = fence {
            if trimmed.starts_with(delimiter) {
                fence = None
            }
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = Some(&trimmed[..3]);
            continue;
        }
        let level = trimmed.bytes().take_while(|&c| c == b'#').count();
        if (1..=6).contains(&level) && trimmed[level..].starts_with([' ', '\t']) {
            headings.push((start, level, trimmed[level..].trim()));
        }
    }
    headings
}
