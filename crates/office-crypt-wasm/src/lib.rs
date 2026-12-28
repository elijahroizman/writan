//! Word, PowerPoint and Excel files protected with a password.
//!
//! Such a file is a compound file ([MS-CFB]) with the ordinary `.docx`, `.pptx` or `.xlsx` inside,
//! encrypted, as [MS-OFFCRYPTO] says. It's a WebAssembly module of its own, loaded only when someone
//! opens or saves a protected file.
//!
//! - [`agile`] is how Office 2010 and later protect a file, and the only way this writes one.
//! - [`standard`] is Office 2007's way, which is only read.
//! - [`container`] is the compound file around either.
//! - [`restriction`] is the password that takes a restriction off a Word document, which is only compared.

mod agile;
mod container;
mod crypto;
mod restriction;
mod standard;

#[cfg(test)]
mod tests;

use wasm_bindgen::prelude::*;

/// Why a file didn't open.
#[derive(Debug, PartialEq)]
pub enum Error {
    WrongPassword,
    /// Why, for the person who tried to open it.
    Unreadable(&'static str),
}

impl Error {
    const DAMAGED: Error = Error::Unreadable("This file is damaged, so it can’t be opened.");
}

/// The document in a protected file.
pub fn open(file: &[u8], password: &str) -> Result<Vec<u8>, Error> {
    let container::Streams { info, mut package } = container::read(file)?;
    let password = crypto::utf16(password);
    let version = info.first_chunk::<4>().ok_or(Error::DAMAGED)?;
    let (major, minor) = (u16::from_le_bytes([version[0], version[1]]), u16::from_le_bytes([version[2], version[3]]));
    // The document's size, then the document.
    let size = package.first_chunk::<8>().ok_or(Error::DAMAGED)?;
    let size = usize::try_from(u64::from_le_bytes(*size)).map_err(|_| Error::DAMAGED)?;
    match (major, minor) {
        (4, 4) => agile::open(&info[4..], &mut package, &password)?,
        (2..=4, 2) => standard::open(&info[4..], &mut package[8..], &password)?,
        _ => return Err(Error::Unreadable("This file is protected in a way Writan can’t open.")),
    }
    package.drain(..8);
    // The last block is filled up.
    if size > package.len() {
        return Err(Error::DAMAGED);
    }
    package.truncate(size);
    Ok(package)
}

/// How many random bytes [`protect`] needs.
pub const RANDOM: usize = agile::RANDOM;

/// A document as a file that opens only with `password`. `random` has to be new each time.
pub fn protect(document: &[u8], password: &str, random: &[u8; RANDOM]) -> Vec<u8> {
    let (info, package) = agile::protect(document, &crypto::utf16(password), random);
    container::write(&info, &package)
}

fn byte_array(bytes: &[u8]) -> js_sys::Uint8Array {
    let out = js_sys::Uint8Array::new_with_length(bytes.len() as u32);
    out.copy_from(bytes);
    out
}

/// The document in a protected file, or undefined when the password is wrong.
#[wasm_bindgen(js_name = openProtected)]
pub fn open_protected(file: &js_sys::Uint8Array, password: &str) -> Result<Option<js_sys::Uint8Array>, JsError> {
    match open(&file.to_vec(), password) {
        Ok(document) => Ok(Some(byte_array(&document))),
        Err(Error::WrongPassword) => Ok(None),
        Err(Error::Unreadable(why)) => Err(JsError::new(why)),
    }
}

/// How many random bytes `protectDocument` needs.
#[wasm_bindgen(js_name = randomNeeded)]
pub fn random_needed() -> usize {
    RANDOM
}

/// A document as a file that opens only with `password`. `random` has to be new each time.
#[wasm_bindgen(js_name = protectDocument)]
pub fn protect_document(document: &js_sys::Uint8Array, password: &str, random: &[u8]) -> Result<js_sys::Uint8Array, JsError> {
    let random = random.try_into().map_err(|_| JsError::new("the wrong amount of random bytes"))?;
    Ok(byte_array(&protect(&document.to_vec(), password, random)))
}

/// The hash of the password that takes a restriction off a Word document, or undefined when it's hashed in a way that
/// isn't known here. `plain` hashes the password itself, not Word's older key made of it. Without an algorithm it's the
/// two bytes Excel had for a sheet before 2013.
#[wasm_bindgen(js_name = restrictionHash)]
pub fn restriction_hash(password: &str, algorithm: &str, salt: &[u8], times: u32, plain: bool) -> Option<js_sys::Uint8Array> {
    restriction::hash(password, algorithm, salt, times, plain).map(|h| byte_array(&h))
}
