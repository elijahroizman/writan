// The password prompt for a locked PDF, as main's PasswordPrompt: opening
// one asks for its password, a wrong one asks again with a note, and the
// right one opens the tab. Saving encrypts the file again with the same
// password (picture.rs).
use crate::Workspace;
use crate::file::File;
use gpui::{AppContext, Context, Focusable, Window};
use gpui_component::input::InputState;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

pub const ASK: &str = "This PDF is password protected";
pub const RETRY: &str = "That password didn’t work. Try again.";

/// The file waiting for its password.
struct Locked {
    path: Option<PathBuf>,
    name: String,
    data: Arc<[u8]>,
}
thread_local! {
    static LOCKED: RefCell<Option<Locked>> = const { RefCell::new(None) };
}

/// Asks for the password once the current update is done.
pub fn ask(
    path: Option<&std::path::Path>,
    name: &str,
    data: Arc<[u8]>,
    w: &mut Window,
    cx: &mut Context<Workspace>,
) {
    LOCKED.with(|l| {
        *l.borrow_mut() = Some(Locked {
            path: path.map(|p| p.to_owned()),
            name: name.into(),
            data,
        })
    });
    cx.defer_in(w, |a, w, cx| a.show_password_prompt(false, w, cx));
}

impl Workspace {
    fn show_password_prompt(&mut self, retry: bool, w: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(w, cx).masked(true).placeholder("Password"));
        input.focus_handle(cx).focus(w, cx);
        self.dialog = Some((if retry { RETRY } else { ASK }.into(), input, None));
        // The open attempt reported the lock as an error; the prompt says it.
        self.status.clear();
        cx.notify();
    }

    /// Unlock with the password typed. Returns whether the dialog was the
    /// password prompt.
    pub fn apply_pdf_password(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((name, input, _)) = &self.dialog else {
            return false;
        };
        if name != ASK && name != RETRY {
            return false;
        }
        let password = input.read(cx).value().to_string();
        let Some(locked) = LOCKED.with(|l| l.borrow_mut().take()) else {
            self.dialog = None;
            return true;
        };
        self.dialog = None;
        match File::unlock(
            locked.path.as_deref(),
            &locked.name,
            locked.data.clone(),
            &password,
            w,
            cx,
        ) {
            Ok(mut file) => {
                // A recovery copy stays one; another file goes in Recent.
                if let Some(path) = &locked.path
                    && !crate::recovery::adopt(&mut file, path, cx)
                {
                    self.prefs.remember(path.clone());
                    self.save_preferences();
                }
                self.show(file, w, cx);
            }
            Err(e)
                if e.downcast_ref::<crate::picture::OpenError>()
                    == Some(&crate::picture::OpenError::Password) =>
            {
                LOCKED.with(|l| *l.borrow_mut() = Some(locked));
                self.show_password_prompt(true, w, cx);
            }
            Err(e) => self.status = format!("Cannot open {} · {e}", locked.name),
        }
        cx.notify();
        true
    }
}
