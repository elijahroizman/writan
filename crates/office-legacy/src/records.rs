//! Records: the headers and lengths every part of a `.ppt` file is made of ([MS-PPT] 2.3.1,
//! [MS-ODRAW] 2.2.1).
//!
//! Nothing here trusts a length. A record that says it's longer than what holds it is cut there, so
//! the rest of a damaged file still reads, and each step moves on by at least a header.

pub fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

pub fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

pub fn i32_at(data: &[u8], at: usize) -> Option<i32> {
    u32_at(data, at).map(|v| v as i32)
}

/// Reads values one after another.
#[derive(Clone)]
pub struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    pub fn u16(&mut self) -> Option<u16> {
        self.take(2).and_then(|b| u16_at(b, 0))
    }

    pub fn i16(&mut self) -> Option<i16> {
        self.u16().map(|v| v as i16)
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.take(4).and_then(|b| u32_at(b, 0))
    }
}

#[derive(Clone, Copy)]
pub struct Record<'a> {
    pub instance: u16,
    pub kind: u16,
    pub data: &'a [u8],
}

impl<'a> Record<'a> {
    /// The record whose header is at `at`.
    pub fn at(data: &'a [u8], at: usize) -> Option<Record<'a>> {
        records(data.get(at..)?).next()
    }

    pub fn children(&self) -> Records<'a> {
        records(self.data)
    }

    pub fn child(&self, kind: u16) -> Option<Record<'a>> {
        self.children().find(|r| r.kind == kind)
    }
}

pub struct Records<'a>(&'a [u8]);

pub fn records(data: &[u8]) -> Records<'_> {
    Records(data)
}

impl<'a> Iterator for Records<'a> {
    type Item = Record<'a>;

    fn next(&mut self) -> Option<Record<'a>> {
        let mut head = Bytes(self.0);
        let (version, kind, len) = (head.u16()?, head.u16()?, head.u32()?);
        let (data, rest) = head.0.split_at(head.0.len().min(len as usize));
        self.0 = rest;
        Some(Record { instance: version >> 4, kind, data })
    }
}

/// Text stored as UTF-16, up to the first NUL.
pub fn utf16(data: &[u8]) -> String {
    let units = data.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).take_while(|&u| u != 0);
    char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
}

/// Record types ([MS-PPT] 2.13.24 and [MS-ODRAW] 2.2).
pub mod kind {
    pub const DOCUMENT: u16 = 0x03E8;
    pub const DOCUMENT_ATOM: u16 = 0x03E9;
    pub const SLIDE: u16 = 0x03EE;
    pub const SLIDE_ATOM: u16 = 0x03EF;
    pub const NOTES: u16 = 0x03F0;
    pub const NOTES_ATOM: u16 = 0x03F1;
    pub const ENVIRONMENT: u16 = 0x03F2;
    pub const SLIDE_PERSIST: u16 = 0x03F3;
    pub const MAIN_MASTER: u16 = 0x03F8;
    pub const SLIDE_SHOW: u16 = 0x03F9;
    pub const EXTERNAL_OBJECTS: u16 = 0x0409;
    pub const DRAWING_GROUP: u16 = 0x040B;
    pub const DRAWING: u16 = 0x040C;
    pub const FOOTER_PLACEHOLDER: u16 = 0x0420;
    pub const LIST: u16 = 0x07D0;
    pub const FONTS: u16 = 0x07D5;
    pub const COLOR_SCHEME: u16 = 0x07F0;
    pub const BULLET_PICTURES: u16 = 0x07F8;
    pub const BULLET_PICTURE: u16 = 0x07F9;
    pub const PLACEHOLDER: u16 = 0x0BC3;
    pub const OUTLINE_REF: u16 = 0x0F9E;
    pub const TEXT_HEADER: u16 = 0x0F9F;
    pub const TEXT_CHARS: u16 = 0x0FA0;
    pub const TEXT_STYLE: u16 = 0x0FA1;
    pub const MASTER_LEVELS: u16 = 0x0FA2;
    pub const MASTER_STYLE: u16 = 0x0FA3;
    pub const DEFAULT_CHARS: u16 = 0x0FA4;
    pub const DEFAULT_PARA: u16 = 0x0FA5;
    pub const RULER: u16 = 0x0FA6;
    pub const TEXT_BYTES: u16 = 0x0FA8;
    pub const DEFAULT_LANGUAGE: u16 = 0x0FA9;
    pub const LANGUAGES: u16 = 0x0FAA;
    pub const TEXT_STYLE_9: u16 = 0x0FAC;
    pub const MASTER_STYLE_9: u16 = 0x0FAD;
    pub const OUTLINE_STYLES_9: u16 = 0x0FAE;
    pub const OUTLINE_STYLES_HEADER: u16 = 0x0FAF;
    pub const FONT: u16 = 0x0FB7;
    pub const STRING: u16 = 0x0FBA;
    pub const HYPERLINK_ATOM: u16 = 0x0FD3;
    pub const HYPERLINK: u16 = 0x0FD7;
    pub const NUMBER_FIELD: u16 = 0x0FD8;
    pub const FOOTERS: u16 = 0x0FD9;
    pub const FOOTERS_ATOM: u16 = 0x0FDA;
    pub const TEXT_LINK_RANGE: u16 = 0x0FDF;
    pub const SLIDE_LIST: u16 = 0x0FF0;
    pub const LINK: u16 = 0x0FF2;
    pub const LINK_ATOM: u16 = 0x0FF3;
    pub const USER_EDIT: u16 = 0x0FF5;
    pub const DATE_FIELD: u16 = 0x0FF7;
    pub const GENERIC_DATE_FIELD: u16 = 0x0FF8;
    pub const HEADER_FIELD: u16 = 0x0FF9;
    pub const FOOTER_FIELD: u16 = 0x0FFA;
    pub const RTF_DATE_FIELD: u16 = 0x1015;
    pub const TAGS: u16 = 0x1388;
    pub const BINARY_TAG: u16 = 0x138A;
    pub const TAG_DATA: u16 = 0x138B;
    pub const PERSIST_DIRECTORY: u16 = 0x1772;
    pub const COMMENT: u16 = 0x2EE0;
    pub const COMMENT_ATOM: u16 = 0x2EE1;

    pub const DRAWINGS: u16 = 0xF000;
    pub const PICTURES: u16 = 0xF001;
    pub const SLIDE_DRAWING: u16 = 0xF002;
    pub const GROUP: u16 = 0xF003;
    pub const SHAPE: u16 = 0xF004;
    pub const SOLVER: u16 = 0xF005;
    pub const PICTURE: u16 = 0xF007;
    pub const GROUP_BOUNDS: u16 = 0xF009;
    pub const SHAPE_ATOM: u16 = 0xF00A;
    pub const PROPS: u16 = 0xF00B;
    pub const TEXT_BOX: u16 = 0xF00D;
    pub const CHILD_ANCHOR: u16 = 0xF00F;
    pub const ANCHOR: u16 = 0xF010;
    pub const CLIENT_DATA: u16 = 0xF011;
    pub const CONNECTION: u16 = 0xF012;
    pub const PROPS_2: u16 = 0xF121;
    pub const PROPS_3: u16 = 0xF122;
}
