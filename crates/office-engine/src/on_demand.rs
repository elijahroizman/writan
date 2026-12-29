//! Drawing that only some documents need. In the app its code is a WebAssembly file of its own,
//! loaded when a document that needs it opens, so opening the others doesn't download it.
//!
//! A format lists the functions that lead to it with [`on_demand!`](crate::on_demand!), and
//! `scripts/engine.mjs` splits the module after it's built: whatever can only be reached through
//! them goes in the second file. Both share one memory, so nothing is copied between them. Calling a
//! function that hasn't loaded would end the document, so the only way in is the macro, which
//! checks first. A closure passed as `&dyn Fn` stays in the first file, with all it calls, so this
//! code shouldn't have any that call much.
//!
//! What undo, a save or someone else's edit does to the document must never depend on what has loaded:
//! people editing together would end up with different documents. So only layout and drawing belong
//! here, and commands that do nothing at all until it's here, whose steps need none of it.

use std::cell::Cell;

thread_local! {
    /// Whether the second file is here. Everywhere but in the app the code is all in one.
    static HERE: Cell<bool> = const { Cell::new(cfg!(not(target_arch = "wasm32"))) };
    static WANTED: Cell<bool> = const { Cell::new(false) };
}

/// The app has loaded the second file into this module.
pub fn arrived() {
    HERE.set(true);
    WANTED.set(false);
}

pub fn is_here() -> bool {
    HERE.get()
}

/// Whether something was drawn without the second file: the app then loads it, and lays the
/// document out again.
pub fn wanted() -> bool {
    WANTED.get()
}

/// [`is_here`], noting that it's wanted if not. For the macro.
pub fn here() -> bool {
    HERE.get() || {
        WANTED.set(true);
        false
    }
}

/// For tests, which have it all in one.
#[doc(hidden)]
pub fn set_here(here: bool) {
    HERE.set(here);
    WANTED.set(false);
}

/// Functions whose code loads on demand. Each gives what follows `else` until it has.
#[macro_export]
macro_rules! on_demand {
    ($($(#[$attr:meta])* fn $name:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty, else $without:expr; $body:block)*) => {
        $($(#[$attr])* pub(super) fn $name($($arg: $ty),*) -> $ret {
            if $crate::on_demand::here() { split::$name($($arg),*) } else { $without }
        })*
        /// `scripts/engine.mjs` knows these by this module's name.
        mod split {
            use super::*;
            $($(#[$attr])* #[inline(never)] pub(super) fn $name($($arg: $ty),*) -> $ret $body)*
        }
    };
}
