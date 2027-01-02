//! What the document engine's WebAssembly modules share: the app's text measurer (`Host`),
//! moving bytes and text offsets across to JavaScript, and the bindings every document class
//! has ([`impl_wasm_doc_common!`]).
//!
//! It exports nothing itself. Each format is its own module, so opening a Word document loads
//! only Word's code: `office-word-wasm` (`WordDoc`), `office-slides-wasm` (`SlidesDoc`),
//! `office-sheets-wasm` (`SheetsDoc`), and `office-convert-wasm` for converting between formats
//! in a worker.
//!
//! Text is measured by the app (`Host`), with the same fonts the page draws in, so what the
//! engine lays out is exactly what shows.

pub mod command;

use office_engine::measure::{Font, Measurer, Metrics};
use wasm_bindgen::prelude::*;

/// For [`impl_wasm_doc_common!`], which runs in the crates that use it.
#[doc(hidden)]
pub use js_sys as __js_sys;
#[doc(hidden)]
pub use serde_json as __serde_json;

/// Generates the bindings that take a document's undo history along when it's opened again (see
/// `office_engine::reopened`): `$past`, which holds it for the page meanwhile, and `historyOut` and `historyIn`.
#[macro_export]
macro_rules! impl_wasm_past {
    ($ty:ty, $past:ident, $of:ty) => {
        #[::wasm_bindgen::prelude::wasm_bindgen]
        pub struct $past($of);

        #[::wasm_bindgen::prelude::wasm_bindgen]
        impl $ty {
            /// Takes the undo history out, for the same document opened again from the bytes it was just saved as.
            #[wasm_bindgen(js_name = historyOut)]
            pub fn history_out(&mut self) -> $past {
                $past(self.view.history_out())
            }

            /// Goes on with the history of this document from before it was opened again.
            #[wasm_bindgen(js_name = historyIn)]
            pub fn history_in(&mut self, past: $past) {
                self.view.history_in(past.0);
            }
        }
    };
}

/// Generates the shared `collabStart`/`collabStop`/`collabTake`/`collabStage`/`collabReceive`/`collabPending`,
/// `collabLost`/`collabRestore`/`collabDismiss`, `collabWatch`/`collabUndo` and `save` bindings (and, with `presence`, the `collabPresence`/`remoteOverlay` bindings) for
/// a WebAssembly document class: a struct with a `view` and a `host`.
///
/// The bindings are exported by the crate that uses the macro, which must depend on
/// `wasm-bindgen` itself.
#[macro_export]
macro_rules! impl_wasm_doc_common {
    ($ty:ty) => {
        #[::wasm_bindgen::prelude::wasm_bindgen]
        impl $ty {
            /// Starts sharing the document as copy `client` (see `office_engine::collab`).
            #[wasm_bindgen(js_name = collabStart)]
            pub fn collab_start(&mut self, client: &str) {
                self.view.collab_start(client);
            }

            #[wasm_bindgen(js_name = collabStop)]
            pub fn collab_stop(&mut self) {
                self.view.collab_stop();
            }

            /// The changes made here since the last call, as JSON for the relay, if there are any.
            #[wasm_bindgen(js_name = collabTake)]
            pub fn collab_take(&mut self) -> ::core::option::Option<::std::string::String> {
                self.view.collab_take().map(|v| v.to_string())
            }

            /// Stages what changed here without sending it, while a reconnecting copy is offline.
            #[wasm_bindgen(js_name = collabStage)]
            pub fn collab_stage(&mut self) {
                self.view.collab_stage();
            }

            /// What changed here and hasn't come back from the relay, as JSON, for `collabPutBack` in
            /// another run.
            #[wasm_bindgen(js_name = collabUnsent)]
            pub fn collab_unsent(&mut self) -> ::std::string::String {
                self.view.collab_unsent().to_string()
            }

            /// The change that's out with the relay, as `collabTake` gave it, to send it again.
            #[wasm_bindgen(js_name = collabOut)]
            pub fn collab_out(&mut self) -> ::core::option::Option<::std::string::String> {
                self.view.collab_out().map(|v| v.to_string())
            }

            /// Makes those changes this copy's own; returns how many of them it took. `count` is
            /// where the numbers in its ids go on from.
            #[wasm_bindgen(js_name = collabPutBack)]
            pub fn collab_put_back(&mut self, changes: &str, count: f64) -> u32 {
                $crate::__serde_json::from_str(changes).map_or(0, |changes| self.view.collab_put_back(&changes, count as u64) as u32)
            }

            /// Takes the changes of a history that isn't followed any more as this copy's own: `ops` as they came, with
            /// U+001E between them, and on top of them what was unsent there, as in `collabPutBack`. Returns how many of that it took.
            #[wasm_bindgen(js_name = collabAdopt)]
            pub fn collab_adopt(&mut self, ops: &str, unsent: &str, count: f64) -> u32 {
                let ops: ::std::vec::Vec<_> = ops.split('\u{1e}').filter_map(|op| $crate::__serde_json::from_str(op).ok()).collect();
                let Ok(unsent) = $crate::__serde_json::from_str(unsent) else { return 0 };
                self.view.collab_adopt(&ops, &unsent, count as u64) as u32
            }

            /// Applies a change from the relay (JSON); returns whether the document changed.
            #[wasm_bindgen(js_name = collabReceive)]
            pub fn collab_receive(&mut self, op: &str) -> bool {
                $crate::__serde_json::from_str(op).is_ok_and(|op| self.view.collab_receive(&op))
            }

            /// The same for many, with U+001E between them, which is in no JSON: so one that can't be read costs only
            /// itself. With changes of this copy's waiting, it takes far less time than one after another.
            #[wasm_bindgen(js_name = collabReceiveAll)]
            pub fn collab_receive_all(&mut self, ops: &str) -> bool {
                let ops = ops.split('\u{1e}').filter_map(|op| $crate::__serde_json::from_str(op).ok());
                self.view.collab_receive_all(&ops.collect::<::std::vec::Vec<_>>())
            }

            /// Whether changes made here haven't come back from the relay yet.
            #[wasm_bindgen(js_name = collabPending)]
            pub fn collab_pending(&self) -> bool {
                self.view.collab_pending()
            }

            /// Changes made here that another copy's change to the same thing beat, as JSON (see
            /// the view's `collab_lost`).
            #[wasm_bindgen(js_name = collabLost)]
            pub fn collab_lost(&self) -> ::std::string::String {
                self.view.collab_lost().to_string()
            }

            /// Puts lost change `id` back over what's there now; returns whether the document changed.
            #[wasm_bindgen(js_name = collabRestore)]
            pub fn collab_restore(&mut self, id: u32) -> bool {
                self.view.collab_restore(u64::from(id))
            }

            /// Forgets lost change `id` without putting it back.
            #[wasm_bindgen(js_name = collabDismiss)]
            pub fn collab_dismiss(&mut self, id: u32) {
                self.view.collab_dismiss(u64::from(id));
            }

            /// What the last undo or redo left as it is, since someone else changed the same thing
            /// after: 0 for nothing, 1 for some of the change it undid, 2 for all of one, so it went
            /// on to the one before, and 3 when that's for what it needs, which the document hasn't got any more.
            #[wasm_bindgen(js_name = undoStays)]
            pub fn undo_stays(&self) -> u32 {
                self.view.undo_stays() as u32
            }

            /// Changes by copy `client`, an agent's, can be undone here from now on (see
            /// `office_engine::trail`).
            #[wasm_bindgen(js_name = collabWatch)]
            pub fn collab_watch(&mut self, client: &str) {
                self.view.collab_watch(client);
            }

            /// Takes back the changes agents' copies `clients` (one a line) made from the relay's
            /// number `from` on, and no one else's; with `dry`, only says what it would do:
            /// `[changed, kept]` (see `office_engine::trail::Undone`).
            #[wasm_bindgen(js_name = collabUndo)]
            pub fn collab_undo(&mut self, clients: &str, from: f64, dry: bool) -> ::std::vec::Vec<u32> {
                let done = self.view.collab_undo(clients, from as u64, dry);
                ::std::vec![done.changed as u32, done.kept as u32]
            }

            /// Starts or resets the local crash-recovery op journal at the current document state.
            #[wasm_bindgen(js_name = recoveryStart)]
            pub fn recovery_start(&mut self) {
                self.view.recovery_start();
            }

            /// Drains pending recovery ops as JSON, `""` if unchanged, or `undefined` if a full snapshot is required.
            #[wasm_bindgen(js_name = recoveryTake)]
            pub fn recovery_take(&mut self) -> ::core::option::Option<::std::string::String> {
                match self.view.recovery_take() {
                    ::office_engine::collab::JournalTake::Invalidated => ::core::option::Option::None,
                    ::office_engine::collab::JournalTake::Empty => ::core::option::Option::Some(::std::string::String::new()),
                    ::office_engine::collab::JournalTake::Delta(v) => ::core::option::Option::Some(v.to_string()),
                }
            }

            /// Replays one recovery op delta onto the document during crash recovery.
            #[wasm_bindgen(js_name = recoveryApply)]
            pub fn recovery_apply(&mut self, op: &str) -> bool {
                $crate::__serde_json::from_str(op).is_ok_and(|op| self.view.recovery_apply(&op))
            }

            pub fn save(&mut self) -> ::core::result::Result<$crate::__js_sys::Uint8Array, ::wasm_bindgen::JsError> {
                let bytes = self.view.save().map_err($crate::err)?;
                Ok($crate::byte_array(&bytes))
            }
        }
    };
    ($ty:ty, presence) => {
        $crate::impl_wasm_doc_common!($ty);

        #[::wasm_bindgen::prelude::wasm_bindgen]
        impl $ty {
            /// Where this copy's caret is, for the others (see the view's `collab_presence`).
            #[wasm_bindgen(js_name = collabPresence)]
            pub fn collab_presence(&self) -> ::std::string::String {
                self.view.collab_presence().to_string()
            }

            /// Where another copy's caret and selection show here, from what its `collabPresence` gave.
            #[wasm_bindgen(js_name = remoteOverlay)]
            pub fn remote_overlay(&mut self, presence: &str) -> ::std::string::String {
                let ::core::result::Result::Ok(presence) = $crate::__serde_json::from_str(presence) else { return "null".into() };
                let mut m = $crate::JsMeasurer(&self.host);
                $crate::json(&self.view.remote_overlay(&mut m, &presence))
            }
        }
    };
}

#[wasm_bindgen]
extern "C" {
    /// The app's side: measures text with a canvas.
    pub type Host;

    /// The advance width of `text` in the CSS font `font`.
    #[wasm_bindgen(method)]
    fn width(this: &Host, font: &str, text: &str) -> f64;

    /// The font's ascent, descent and line gap, as `[ascent, descent, gap]`, and the ascent the page draws it with
    /// when that's another.
    #[wasm_bindgen(method)]
    fn metrics(this: &Host, font: &str) -> Vec<f64>;

    /// `text` in parts: every second one is emoji that `font` shows in colors of their own.
    #[wasm_bindgen(method)]
    fn colored(this: &Host, font: &str, text: &str) -> Vec<String>;

    /// Today's date or the time, as Office's field `kind` shows it in the language `lang`.
    #[wasm_bindgen(method)]
    fn date(this: &Host, kind: &str, lang: &str) -> Option<String>;

    /// Whether the page draws a box's own shadow fast. It does if this isn't there.
    #[wasm_bindgen(method, getter, js_name = boxShadows)]
    fn box_shadows(this: &Host) -> Option<bool>;
}

/// The host as the engine's measurer.
pub struct JsMeasurer<'a>(pub &'a Host);

impl Measurer for JsMeasurer<'_> {
    fn width(&mut self, font: &Font, text: &str) -> f64 {
        self.0.width(&font.css(), text)
    }

    fn width_100(&mut self, _font_100: &Font, css_100: &str, text: &str) -> f64 {
        self.0.width(css_100, text)
    }

    fn metrics(&mut self, font: &Font) -> Metrics {
        let m = self.0.metrics(&font.css());
        let ascent = m.first().copied().unwrap_or(font.px() * 0.8);
        Metrics {
            ascent,
            descent: m.get(1).copied().unwrap_or(font.px() * 0.2),
            gap: m.get(2).copied().unwrap_or(0.0),
            drawn: m.get(3).copied().unwrap_or(ascent),
        }
    }

    fn colored(&mut self, font: &Font, text: &str) -> Vec<String> {
        self.0.colored(&font.css(), text)
    }

    fn date(&self, kind: &str, lang: &str) -> Option<String> {
        self.0.date(kind, lang)
    }

    fn monotonic_ascii(&self) -> bool {
        true
    }

    fn box_shadows(&self) -> bool {
        self.0.box_shadows().unwrap_or(true)
    }
}

pub fn json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".into())
}

pub fn err(e: impl std::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

/// Resolves a media URL through a JS callback `(id: string) => string | undefined`.
pub fn resolve_media(cb: &js_sys::Function, id: &str) -> Option<String> {
    cb.call1(&JsValue::NULL, &JsValue::from_str(id)).ok()?.as_string().filter(|s| !s.is_empty())
}

/// Copies bytes straight into the JavaScript array handed back, without first making another
/// full-size Rust vector inside WebAssembly memory.
pub fn byte_array(bytes: &[u8]) -> js_sys::Uint8Array {
    let out = js_sys::Uint8Array::new_with_length(bytes.len() as u32);
    out.copy_from(bytes);
    out
}

/// Copies JavaScript bytes once into shared Rust memory. Taking the array itself, rather than a
/// borrowed slice, avoids wasm-bindgen first copying it into temporary WebAssembly memory: that
/// temporary peak never comes down, because WebAssembly memory does not shrink.
pub fn shared_bytes(bytes: &js_sys::Uint8Array) -> std::sync::Arc<[u8]> {
    let mut data = std::sync::Arc::new_uninit_slice(bytes.length() as usize);
    bytes.copy_to_uninit(std::sync::Arc::get_mut(&mut data).expect("a new Arc is unique"));
    // SAFETY: `copy_to_uninit` panics on a length mismatch and otherwise writes every byte.
    unsafe { data.assume_init() }
}

/// A UTF-16 offset into a paragraph's text as a byte offset into its flat text.
pub fn byte_offset(text: &str, units: u32) -> u32 {
    let mut n = 0;
    for (i, c) in text.char_indices() {
        if n >= units {
            return i as u32;
        }
        n += c.len_utf16() as u32;
    }
    text.len() as u32
}

/// A byte offset into flat text as UTF-16 units.
pub fn utf16_offset(text: &str, bytes: u32) -> u32 {
    let mut end = (bytes as usize).min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].encode_utf16().count() as u32
}
