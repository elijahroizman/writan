//! The pieces an RTF file is made of: groups in braces, words after backslashes, and text.

pub enum Token<'a> {
    Open,
    Close,
    /// A word and its number: `\fs24`.
    Word(&'a str, Option<i32>),
    /// `\*`: what follows can be skipped by whoever doesn't know it.
    Optional,
    /// Bytes of text, in whatever code page the text is in: as they are, or as `\'e9`.
    Text(&'a [u8]),
    Byte(u8),
    /// Bytes that aren't text (`\bin`).
    Binary(&'a [u8]),
}

pub struct Tokens<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Tokens<'a> {
    pub fn new(data: &'a [u8]) -> Tokens<'a> {
        Tokens { data, at: 0 }
    }
}

fn hex(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let rest = &self.data[self.at..];
            match *rest.first()? {
                b'{' => {
                    self.at += 1;
                    return Some(Token::Open);
                }
                b'}' => {
                    self.at += 1;
                    return Some(Token::Close);
                }
                // The file's own lines mean nothing.
                b'\r' | b'\n' | 0 => self.at += 1,
                b'\\' => {
                    let Some(&c) = rest.get(1) else {
                        self.at += 1;
                        return None;
                    };
                    if c.is_ascii_alphabetic() {
                        let letters = rest[1..].iter().take_while(|c| c.is_ascii_alphabetic()).count();
                        let name = std::str::from_utf8(&rest[1..1 + letters]).unwrap_or("");
                        let mut len = 1 + letters;
                        let minus = rest.get(len) == Some(&b'-') && rest.get(len + 1).is_some_and(|c| c.is_ascii_digit());
                        let digits = rest[len + minus as usize..].iter().take_while(|c| c.is_ascii_digit()).count();
                        let mut value = None;
                        if digits > 0 {
                            let from = len + minus as usize;
                            let n = rest[from..from + digits].iter().fold(0i64, |n, d| (n * 10 + (d - b'0') as i64).min(1 << 40));
                            value = Some((if minus { -n } else { n }).clamp(i32::MIN as i64, i32::MAX as i64) as i32);
                            len = from + digits;
                        }
                        // One space ends the word and isn't text.
                        if rest.get(len) == Some(&b' ') {
                            len += 1;
                        }
                        self.at += len;
                        if name == "bin" {
                            let left = &self.data[self.at..];
                            let bytes = &left[..(value.unwrap_or(0).max(0) as usize).min(left.len())];
                            self.at += bytes.len();
                            return Some(Token::Binary(bytes));
                        }
                        return Some(Token::Word(name, value));
                    }
                    self.at += 2;
                    match c {
                        b'\'' => {
                            let (high, low) = (rest.get(2).copied().and_then(hex), rest.get(3).copied().and_then(hex));
                            if let (Some(high), Some(low)) = (high, low) {
                                self.at += 2;
                                return Some(Token::Byte(high << 4 | low));
                            }
                        }
                        b'*' => return Some(Token::Optional),
                        b'~' => return Some(Token::Word("~", None)),
                        b'-' => return Some(Token::Word("-", None)),
                        b'_' => return Some(Token::Word("_", None)),
                        b'\r' | b'\n' => return Some(Token::Word("par", None)),
                        b'\t' => return Some(Token::Word("tab", None)),
                        b'\\' | b'{' | b'}' => return Some(Token::Text(&rest[1..2])),
                        _ => {}
                    }
                }
                _ => {
                    let len = rest.iter().take_while(|c| !matches!(c, b'{' | b'}' | b'\\' | b'\r' | b'\n' | 0)).count();
                    self.at += len;
                    return Some(Token::Text(&rest[..len]));
                }
            }
        }
    }
}
