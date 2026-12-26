//! The compound file a protected document is kept in.

use std::io::{Cursor, Read, Write};

use cfb::{CompoundFile, Version};

use crate::crypto::utf16;
use crate::Error;

pub struct Streams {
    /// How the document is encrypted.
    pub info: Vec<u8>,
    /// Its size, and then the document, encrypted.
    pub package: Vec<u8>,
}

pub fn read(file: &[u8]) -> Result<Streams, Error> {
    let mut cfb = CompoundFile::open(Cursor::new(file)).map_err(|_| Error::DAMAGED)?;
    // Rights management keeps the key on a server, and has no password.
    if cfb.is_storage("/\u{6}DataSpaces/TransformInfo/DRMEncryptedTransform") {
        return Err(Error::Unreadable(
            "This file is protected by your organization’s rights management, not a password, so Writan can’t open it.",
        ));
    }
    let mut stream = |name: &str| {
        let mut bytes = Vec::new();
        cfb.open_stream(name).and_then(|mut s| s.read_to_end(&mut bytes)).map_err(|_| Error::DAMAGED)?;
        Ok(bytes)
    };
    Ok(Streams { info: stream("EncryptionInfo")?, package: stream("EncryptedPackage")? })
}

pub fn write(info: &[u8], package: &[u8]) -> Vec<u8> {
    let write = || -> std::io::Result<Vec<u8>> {
        // Version 3 is what Office writes.
        let mut cfb =
            CompoundFile::create_with_version(Version::V3, Cursor::new(Vec::with_capacity(package.len() + package.len() / 64 + 16384)))?;
        // What the EncryptedPackage stream is encrypted with, which is the same for every file.
        cfb.create_storage_all("/\u{6}DataSpaces/DataSpaceInfo")?;
        cfb.create_storage_all("/\u{6}DataSpaces/TransformInfo/StrongEncryptionTransform")?;
        let mut stream = |name: &str, bytes: &[u8]| cfb.create_new_stream(name)?.write_all(bytes);
        stream("/\u{6}DataSpaces/Version", &[name("Microsoft.Container.DataSpaces"), words(&[1, 1, 1])].concat())?;
        let entry = [words(&[1, 0]), name("EncryptedPackage"), name("StrongEncryptionDataSpace")].concat();
        stream("/\u{6}DataSpaces/DataSpaceMap", &[words(&[8, 1, entry.len() as u32 + 4]), entry].concat())?;
        stream("/\u{6}DataSpaces/DataSpaceInfo/StrongEncryptionDataSpace", &[words(&[8, 1]), name("StrongEncryptionTransform")].concat())?;
        let id = name("{FF9A3F03-56EF-4613-BDD5-5A41C1D07246}");
        let transform =
            [words(&[id.len() as u32 + 8, 1]), id, name("Microsoft.Container.EncryptionTransform"), words(&[1, 1, 1, 0, 0, 0, 4])];
        stream("/\u{6}DataSpaces/TransformInfo/StrongEncryptionTransform/\u{6}Primary", &transform.concat())?;
        stream("/EncryptionInfo", info)?;
        stream("/EncryptedPackage", package)?;
        cfb.flush()?;
        Ok(cfb.into_inner().into_inner())
    };
    write().expect("writing to memory doesn’t fail")
}

fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// A name after its length, filled up to four bytes.
fn name(name: &str) -> Vec<u8> {
    let name = utf16(name);
    let mut out = words(&[name.len() as u32]);
    out.extend(&name);
    out.resize(out.len().next_multiple_of(4), 0);
    out
}
