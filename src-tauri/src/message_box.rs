//! The system's own message boxes, for the page's questions, warnings and errors
//! (`src/lib/dialogs.ts`). Each system puts the buttons in its own order. A button that throws
//! something away is never the one Enter presses, which the dialog plugin can't promise.

use serde::{Deserialize, Serialize};
use tauri::{Runtime, WebviewWindow};
use tokio::sync::oneshot;

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Info,
    Warning,
    Error,
}

#[derive(Deserialize, Clone)]
pub struct Button {
    label: String,
    value: String,
    /// What the box leads to.
    #[serde(default)]
    primary: bool,
    /// It throws something away.
    #[serde(default)]
    danger: bool,
    /// What Enter presses instead of the primary one.
    #[serde(default)]
    focus: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    kind: Kind,
    title: String,
    message: Option<String>,
    buttons: Vec<Button>,
    /// What Escape answers.
    cancel_value: String,
    /// It came up by itself, maybe while the person types: its buttons work after a moment.
    #[serde(default)]
    unasked: bool,
}

#[derive(Serialize)]
pub struct Answer {
    value: String,
}

/// How long the buttons of an `unasked` one do nothing.
const SETTLE: std::time::Duration = std::time::Duration::from_secs(1);

impl Request {
    /// The button Enter presses: none that throws something away.
    fn enter(&self) -> Option<usize> {
        let safe = |b: &Button| !b.danger;
        let at = |f: &dyn Fn(&Button) -> bool| self.buttons.iter().position(f);
        at(&|b| b.focus && safe(b)).or_else(|| at(&|b| b.primary && safe(b)))
    }

    fn cancel(&self) -> Option<usize> {
        self.buttons
            .iter()
            .position(|b| b.value == self.cancel_value)
    }

    /// The buttons with the main one first and the one that changes nothing last, as on Windows.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn main_first(&self) -> Vec<usize> {
        let cancel = self.cancel();
        let mut order: Vec<usize> = (0..self.buttons.len()).collect();
        order.sort_by_key(|&i| {
            (
                Some(i) == cancel && !self.buttons[i].primary,
                !self.buttons[i].primary,
            )
        });
        order
    }
}

/// Whether `message_box` is here, for an interface that also runs where it isn't.
#[tauri::command]
pub fn has_message_box() -> bool {
    true
}

#[tauri::command]
pub async fn message_box<R: Runtime>(
    window: WebviewWindow<R>,
    request: Request,
) -> Result<Answer, String> {
    if request.buttons.is_empty() {
        return Err("A message box needs a button.".into());
    }
    let values: Vec<String> = request.buttons.iter().map(|b| b.value.clone()).collect();
    let cancel = request.cancel_value.clone();
    let picked = platform::ask(window, request).await?;
    Ok(Answer {
        value: picked
            .and_then(|i| values.get(i).cloned())
            .unwrap_or(cancel),
    })
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::cell::{Cell, RefCell};

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSButton, NSModalResponse, NSWindow,
    };
    use objc2_foundation::NSString;

    type Up = (Retained<NSAlert>, Vec<Retained<NSButton>>);
    thread_local! {
        /// The box that's up, and its buttons.
        static UP: RefCell<Option<Up>> = const { RefCell::new(None) };
    }

    /// A sheet on the window. The place of the button pressed, in the page's list.
    pub async fn ask<R: Runtime>(
        window: WebviewWindow<R>,
        request: Request,
    ) -> Result<Option<usize>, String> {
        let (tx, answer) = oneshot::channel();
        let unasked = request.unasked;
        let owner = window.clone();
        window
            .run_on_main_thread(move || {
                let Some(mtm) = MainThreadMarker::new() else {
                    return;
                };
                let Ok(parent) = owner.ns_window() else {
                    return;
                };
                let alert = NSAlert::new(mtm);
                alert.setAlertStyle(match request.kind {
                    Kind::Info => NSAlertStyle::Informational,
                    Kind::Warning => NSAlertStyle::Warning,
                    Kind::Error => NSAlertStyle::Critical,
                });
                alert.setMessageText(&NSString::from_str(&request.title));
                alert.setInformativeText(&NSString::from_str(
                    request.message.as_deref().unwrap_or(""),
                ));
                // The main one is added first, which puts it on the right.
                let order: Vec<usize> = (0..request.buttons.len()).rev().collect();
                let (enter, cancel) = (request.enter(), request.cancel());
                let mut buttons = Vec::new();
                for &i in &order {
                    let b = &request.buttons[i];
                    let button = alert.addButtonWithTitle(&NSString::from_str(&b.label));
                    button.setHasDestructiveAction(b.danger);
                    button.setKeyEquivalent(&NSString::from_str(if Some(i) == enter {
                        "\r"
                    } else if Some(i) == cancel {
                        "\u{1b}"
                    } else {
                        ""
                    }));
                    button.setEnabled(!request.unasked);
                    buttons.push(button);
                }
                let tx = Cell::new(Some(tx));
                let done = RcBlock::new(move |response: NSModalResponse| {
                    UP.with(|up| up.borrow_mut().take());
                    let at = response - NSAlertFirstButtonReturn;
                    if let Some(tx) = tx.take() {
                        let _ = tx.send(
                            usize::try_from(at)
                                .ok()
                                .and_then(|at| order.get(at).copied()),
                        );
                    }
                });
                let parent: &NSWindow = unsafe { &*parent.cast() };
                alert.beginSheetModalForWindow_completionHandler(parent, Some(&done));
                UP.with(|up| *up.borrow_mut() = Some((alert, buttons)));
            })
            .map_err(|e| e.to_string())?;
        if unasked {
            tokio::time::sleep(SETTLE).await;
            let _ = window.run_on_main_thread(|| {
                UP.with(|up| {
                    for button in up.borrow().iter().flat_map(|(_, buttons)| buttons) {
                        button.setEnabled(true);
                    }
                });
            });
        }
        answer.await.map_err(|e| e.to_string())
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::time::Instant;

    use windows::core::{HRESULT, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, S_OK, WPARAM};
    use windows::Win32::UI::Controls::*;
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

    /// The first button's number. Below it are Windows' own, such as Cancel's.
    const FIRST: i32 = 100;

    struct Settling {
        since: Instant,
        buttons: usize,
        done: bool,
    }

    /// Runs its own message loop, so it has a thread of its own.
    pub async fn ask<R: Runtime>(
        window: WebviewWindow<R>,
        request: Request,
    ) -> Result<Option<usize>, String> {
        let owner = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
        let (tx, answer) = oneshot::channel();
        std::thread::spawn(move || drop(tx.send(show(owner, &request))));
        answer
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
    }

    fn show(owner: isize, request: &Request) -> windows::core::Result<Option<usize>> {
        let title = HSTRING::from(crate::identity::APP);
        let heading = HSTRING::from(&request.title);
        let message = HSTRING::from(request.message.as_deref().unwrap_or(""));
        let order = request.main_first();
        let labels: Vec<HSTRING> = order
            .iter()
            .map(|&i| HSTRING::from(request.buttons[i].label.replace('&', "&&")))
            .collect();
        let buttons: Vec<TASKDIALOG_BUTTON> = order
            .iter()
            .zip(&labels)
            .map(|(&i, label)| TASKDIALOG_BUTTON {
                nButtonID: FIRST + i as i32,
                pszButtonText: PCWSTR(label.as_ptr()),
            })
            .collect();
        let settling = std::cell::RefCell::new(Settling {
            since: Instant::now(),
            buttons: request.buttons.len(),
            done: !request.unasked,
        });
        let mut config = TASKDIALOGCONFIG {
            cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
            hwndParent: HWND(owner as _),
            dwFlags: TDF_ALLOW_DIALOG_CANCELLATION
                | TDF_POSITION_RELATIVE_TO_WINDOW
                | TDF_SIZE_TO_CONTENT
                | TDF_CALLBACK_TIMER,
            pszWindowTitle: PCWSTR(title.as_ptr()),
            pszMainInstruction: PCWSTR(heading.as_ptr()),
            pszContent: PCWSTR(message.as_ptr()),
            cButtons: buttons.len() as u32,
            pButtons: buttons.as_ptr(),
            // Without a safe one, the one that changes nothing.
            nDefaultButton: request
                .enter()
                .or(request.cancel())
                .map_or(0, |i| FIRST + i as i32),
            pfCallback: Some(heard),
            lpCallbackData: &settling as *const _ as isize,
            ..Default::default()
        };
        config.Anonymous1.pszMainIcon = match request.kind {
            Kind::Info => TD_INFORMATION_ICON,
            Kind::Warning => TD_WARNING_ICON,
            Kind::Error => TD_ERROR_ICON,
        };
        let mut pressed = 0;
        unsafe { TaskDialogIndirect(&config, Some(&mut pressed), None, None)? };
        Ok(usize::try_from(pressed - FIRST).ok())
    }

    unsafe extern "system" fn heard(
        hwnd: HWND,
        what: TASKDIALOG_NOTIFICATIONS,
        _: WPARAM,
        _: LPARAM,
        data: isize,
    ) -> HRESULT {
        let settling = &*(data as *const std::cell::RefCell<Settling>);
        // Turning a button on or off can call this again.
        let Ok(mut s) = settling.try_borrow_mut() else {
            return S_OK;
        };
        if s.done {
            return S_OK;
        }
        let on = s.since.elapsed() >= SETTLE;
        if what == TDN_CREATED || (what == TDN_TIMER && on) {
            s.done = on;
            for i in 0..s.buttons {
                SendMessageW(
                    hwnd,
                    TDM_ENABLE_BUTTON.0 as u32,
                    Some(WPARAM(FIRST as usize + i)),
                    Some(LPARAM(on as isize)),
                );
            }
        }
        S_OK
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::cell::Cell;

    use gtk::prelude::*;
    use gtk::{DialogFlags, MessageDialog, MessageType, ResponseType};

    pub async fn ask<R: Runtime>(
        window: WebviewWindow<R>,
        request: Request,
    ) -> Result<Option<usize>, String> {
        let (tx, answer) = oneshot::channel();
        let owner = window.clone();
        window
            .run_on_main_thread(move || {
                let dialog = MessageDialog::new(
                    owner.gtk_window().ok().as_ref(),
                    DialogFlags::MODAL | DialogFlags::DESTROY_WITH_PARENT,
                    match request.kind {
                        Kind::Info => MessageType::Info,
                        Kind::Warning => MessageType::Warning,
                        Kind::Error => MessageType::Error,
                    },
                    gtk::ButtonsType::None,
                    &request.title,
                );
                dialog.set_secondary_text(request.message.as_deref());
                for (i, b) in request.buttons.iter().enumerate() {
                    let button = dialog
                        .add_button(&b.label.replace('_', "__"), ResponseType::Other(i as u16));
                    if b.danger {
                        button.style_context().add_class("destructive-action");
                    } else if b.primary {
                        button.style_context().add_class("suggested-action");
                    }
                }
                let respond = |on: bool, dialog: &MessageDialog, count: usize| {
                    (0..count).for_each(|i| {
                        dialog.set_response_sensitive(ResponseType::Other(i as u16), on)
                    });
                };
                let (first, count) = (request.enter().or(request.cancel()), request.buttons.len());
                let focus = move |dialog: &MessageDialog| {
                    if let Some(i) = first {
                        dialog.set_default_response(ResponseType::Other(i as u16));
                        if let Some(button) =
                            dialog.widget_for_response(ResponseType::Other(i as u16))
                        {
                            button.grab_focus();
                        }
                    }
                };
                if request.unasked {
                    respond(false, &dialog, count);
                    let dialog = dialog.downgrade();
                    gtk::glib::timeout_add_local_once(SETTLE, move || {
                        if let Some(dialog) = dialog.upgrade() {
                            respond(true, &dialog, count);
                            focus(&dialog);
                        }
                    });
                }
                focus(&dialog);
                let tx = Cell::new(Some(tx));
                dialog.connect_response(move |dialog, response| {
                    // Escape and the window's close button answer with one of GTK's own.
                    let at = match response {
                        ResponseType::Other(i) => Some(i as usize),
                        _ => None,
                    };
                    if let Some(tx) = tx.take() {
                        let _ = tx.send(at);
                    }
                    unsafe { dialog.destroy() };
                });
                dialog.show_all();
            })
            .map_err(|e| e.to_string())?;
        answer.await.map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(buttons: &[(&str, bool, bool)]) -> Request {
        Request {
            kind: Kind::Warning,
            title: "Delete it?".into(),
            message: None,
            buttons: buttons
                .iter()
                .map(|&(value, primary, danger)| Button {
                    label: value.into(),
                    value: value.into(),
                    primary,
                    danger,
                    focus: false,
                })
                .collect(),
            cancel_value: "cancel".into(),
            unasked: false,
        }
    }

    #[test]
    fn enter_never_throws_anything_away() {
        assert_eq!(
            request(&[("cancel", false, false), ("delete", true, true)]).enter(),
            None
        );
        assert_eq!(
            request(&[
                ("discard", false, true),
                ("cancel", false, false),
                ("save", true, false)
            ])
            .enter(),
            Some(2)
        );
    }

    #[test]
    fn windows_has_the_main_button_first_and_cancel_last() {
        assert_eq!(
            request(&[
                ("discard", false, true),
                ("cancel", false, false),
                ("save", true, false)
            ])
            .main_first(),
            [2, 0, 1]
        );
        assert_eq!(
            request(&[("cancel", false, false), ("delete", true, true)]).main_first(),
            [1, 0]
        );
        // A message with only OK, which is also what Escape answers.
        assert_eq!(request(&[("cancel", true, false)]).main_first(), [0]);
    }
}
