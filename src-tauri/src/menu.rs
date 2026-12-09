#![cfg_attr(target_os = "linux", allow(dead_code))]
//! The native menu bar. Every custom item emits a `menu` event carrying its id;
//! the frontend routes it to the active tab. Standard Edit items (undo, copy,
//! paste…) are predefined so they go straight to the focused text field.
//!
//! On Windows, WebView2 keeps keystrokes to itself, so menu accelerators never
//! fire while a document has focus. There the frontend handles every shortcut,
//! and the menu only shows the keys next to each item (Win32 right-aligns the
//! text after a tab).
//!
//! Shortcuts changed in Settings arrive through `set_menu_shortcuts`, which
//! rebuilds the menu with them.

use std::collections::HashMap;

use tauri::menu::{AboutMetadataBuilder, Menu, MenuItem, MenuItemBuilder, Submenu, SubmenuBuilder};
use tauri::{AppHandle, Runtime};

/// Menu item id → accelerator ("CmdOrCtrl+Shift+N"); an empty one removes the shortcut.
type Shortcuts = HashMap<String, String>;

enum Entry<'a> {
    Item(&'a str, &'a str, Option<&'a str>),
    Sep,
}

fn item<R: Runtime>(
    app: &AppHandle<R>,
    keys: &Shortcuts,
    id: &str,
    label: &str,
    default: Option<&str>,
) -> tauri::Result<MenuItem<R>> {
    let accel = match keys.get(id) {
        Some(custom) if custom.is_empty() => None,
        Some(custom) => Some(custom.as_str()),
        None => default,
    };
    #[cfg(target_os = "macos")]
    {
        if let Some(accel) = accel {
            // A shortcut the menu can't parse leaves the item without one rather than losing the menu.
            if let Ok(built) = MenuItemBuilder::with_id(id, label)
                .accelerator(accel)
                .build(app)
            {
                return Ok(built);
            }
        }
        MenuItemBuilder::with_id(id, label).build(app)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let label = match accel {
            Some(accel) => format!("{label}\t{}", accel.replace("CmdOrCtrl", "Ctrl")),
            None => label.to_string(),
        };
        MenuItemBuilder::with_id(id, label).build(app)
    }
}

fn append_entries<'a, R: Runtime>(
    mut builder: SubmenuBuilder<'a, R, AppHandle<R>>,
    app: &'a AppHandle<R>,
    keys: &Shortcuts,
    entries: &[Entry<'_>],
) -> tauri::Result<SubmenuBuilder<'a, R, AppHandle<R>>> {
    for entry in entries {
        builder = match *entry {
            Entry::Item(id, label, accel) => builder.item(&item(app, keys, id, label, accel)?),
            Entry::Sep => builder.separator(),
        };
    }
    Ok(builder)
}

/// The menu with the default shortcuts, for startup.
pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    build_with(app, &Shortcuts::new())
}

/// Rebuild the menu bar with the shortcuts chosen in Settings.
#[tauri::command]
pub fn set_menu_shortcuts<R: Runtime>(
    app: AppHandle<R>,
    shortcuts: Shortcuts,
) -> Result<(), String> {
    // Linux's commands are in the web tab strip, which reads the same shortcut store itself;
    // attaching a GTK menu would add back the window band it removed.
    if cfg!(target_os = "linux") {
        return Ok(());
    }
    crate::frontend::remember_shortcuts(&shortcuts);
    let menu = build_with(&app, &shortcuts).map_err(|e| e.to_string())?;
    app.set_menu(menu).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    if let Some(window) = tauri::Manager::get_webview_window(&app, "main") {
        crate::window_chrome::menu_replaced(&window);
    }
    Ok(())
}

fn build_with<R: Runtime>(app: &AppHandle<R>, keys: &Shortcuts) -> tauri::Result<Menu<R>> {
    use Entry::{Item, Sep};

    let about = AboutMetadataBuilder::new()
        .name(Some("Writan"))
        .version(Some(env!("CARGO_PKG_VERSION")))
        .comments(Some(
            "Word, PowerPoint, PDF, Markdown and text files in one tabbed window.",
        ))
        .build();

    let reveal_label = if cfg!(target_os = "macos") {
        "Show in Finder"
    } else if cfg!(windows) {
        "Show in File Explorer"
    } else {
        "Show in Folder"
    };

    let file_menu = append_entries(
        SubmenuBuilder::new(app, "File"),
        app,
        keys,
        &[
            Item("new-tab", "New Tab", Some("CmdOrCtrl+T")),
            Item("duplicate-tab", "Duplicate Tab", Some("CmdOrCtrl+Shift+D")),
            Item("new", "New…", Some("CmdOrCtrl+N")),
            Item("open", "Open…", Some("CmdOrCtrl+O")),
            Item("open-folder", "Open Folder…", None),
            Item("close-folder", "Close Folder", None),
            Sep,
            Item("save", "Save", Some("CmdOrCtrl+S")),
            Item("save-as", "Save As…", Some("CmdOrCtrl+Shift+S")),
            Item("revert", "Reload from Disk", Some("CmdOrCtrl+R")),
            Item("version-history", "Version History…", None),
            Item("report-render", "This Document Looks Wrong…", None),
            Item("share", "Share…", None),
            Sep,
            Item("convert-file", "Convert File…", None),
            Item("edit-as-word", "Edit PDF as Word Document", None),
            Item(
                "ocr-document",
                "Recognize Text (OCR)…",
                Some("CmdOrCtrl+Alt+O"),
            ),
            Item("copy-markdown", "Copy as Markdown (for LLMs)", None),
            Item("export-markdown", "Export as Markdown (.md)", None),
            Item("export-pdf", "Export as PDF", None),
            Item("bundle-pdf", "Bundle Open Files to PDF…", None),
            Sep,
            Item("print", "Print…", Some("CmdOrCtrl+P")),
            Sep,
            Item("reveal", reveal_label, None),
            Sep,
            Item("close-tab", "Close Tab", Some("CmdOrCtrl+W")),
            Item("reopen-tab", "Reopen Closed Tab", Some("CmdOrCtrl+Shift+T")),
        ],
    )?;
    // Windows apps keep settings and Exit in the File menu; a Mac app has them in the app menu.
    #[cfg(not(target_os = "macos"))]
    let file_menu = append_entries(
        file_menu,
        app,
        keys,
        &[
            Sep,
            Item("settings", "Settings…", Some("CmdOrCtrl+,")),
            Sep,
            Item("quit", "Exit", Some("Alt+F4")),
        ],
    )?;
    let file_menu = file_menu.build()?;

    let replace_accel = if cfg!(target_os = "macos") {
        "Ctrl+H"
    } else {
        "CmdOrCtrl+H"
    };
    let edit_menu = append_entries(
        SubmenuBuilder::new(app, "Edit")
            .undo()
            .redo()
            .separator()
            .cut()
            .copy()
            .paste()
            .select_all()
            .separator(),
        app,
        keys,
        &[
            Item("find", "Find…", Some("CmdOrCtrl+F")),
            // Word's keys: Control-H on a Mac, where ⌘H hides the app.
            Item("replace", "Find and Replace…", Some(replace_accel)),
            Sep,
            Item("ask-agent", "Ask an Agent…", Some("CmdOrCtrl+J")),
        ],
    )?
    .build()?;

    let markdown_menu = append_entries(
        SubmenuBuilder::new(app, "Source and Preview"),
        app,
        keys,
        &[
            Item("view-read", "Preview Only", Some("CmdOrCtrl+Alt+1")),
            Item("view-split", "Source and Preview", Some("CmdOrCtrl+Alt+2")),
            Item("view-write", "Source Only", Some("CmdOrCtrl+Alt+3")),
            Sep,
            Item("view-cycle", "Next View", Some("CmdOrCtrl+E")),
        ],
    )?
    .build()?;

    let theme_accel = if cfg!(target_os = "macos") {
        "Ctrl+Cmd+T"
    } else {
        "Ctrl+Alt+A"
    };
    let view_menu = append_entries(
        SubmenuBuilder::new(app, "View")
            .item(&item(
                app,
                keys,
                "command-palette",
                "Command Palette…",
                Some("CmdOrCtrl+K"),
            )?)
            .separator()
            .item(&markdown_menu),
        app,
        keys,
        &[
            Sep,
            Item(
                "toggle-explorer",
                "Toggle Folder",
                Some("CmdOrCtrl+Shift+E"),
            ),
            Item("split-view", "Split View", Some("CmdOrCtrl+Shift+\\")),
            Item("toggle-left", "Toggle Sidebar", Some("CmdOrCtrl+\\")),
            Item("toggle-right", "Toggle Inspector", Some("CmdOrCtrl+Alt+\\")),
            Sep,
            Item("zoom-in", "Zoom In", Some("CmdOrCtrl+=")),
            Item("zoom-out", "Zoom Out", Some("CmdOrCtrl+-")),
            Item("zoom-reset", "Actual Size", Some("CmdOrCtrl+0")),
            Sep,
            Item("focus-mode", "Focus Mode", Some("CmdOrCtrl+.")),
            Item(
                "typewriter",
                "Typewriter Scrolling",
                Some("CmdOrCtrl+Alt+T"),
            ),
            Item("focus-dim", "Dim Other Paragraphs", None),
            Sep,
            Item(
                "toggle-theme",
                "Toggle Light/Dark",
                Some("CmdOrCtrl+Shift+L"),
            ),
            Item("change-theme", "Change Theme…", Some(theme_accel)),
            Sep,
        ],
    )?;
    // The way back from a changed interface, handled in lib.rs without the page.
    let view_menu = if crate::frontend::in_use() {
        view_menu
            .item(&item(
                app,
                keys,
                "default-frontend",
                "Use Writan's Own Interface",
                None,
            )?)
            .separator()
    } else {
        view_menu
    };
    #[cfg(target_os = "macos")]
    let view_menu = view_menu.fullscreen();
    #[cfg(not(target_os = "macos"))]
    let view_menu = view_menu.item(&item(
        app,
        keys,
        "toggle-fullscreen",
        "Full Screen",
        Some("F11"),
    )?);
    let view_menu = view_menu.build()?;

    let (next_tab, prev_tab) = if cfg!(target_os = "macos") {
        ("CmdOrCtrl+Shift+]", "CmdOrCtrl+Shift+[")
    } else {
        ("Ctrl+Tab", "Ctrl+Shift+Tab")
    };
    let window_menu = append_entries(
        SubmenuBuilder::new(app, "Window")
            .minimize()
            .maximize()
            .separator(),
        app,
        keys,
        &[
            Item("next-tab", "Show Next Tab", Some(next_tab)),
            Item("prev-tab", "Show Previous Tab", Some(prev_tab)),
        ],
    )?
    .build()?;

    let menus: Vec<Submenu<R>> = if cfg!(target_os = "macos") {
        let help_menu = append_entries(
            SubmenuBuilder::new(app, "Help"),
            app,
            keys,
            &[Item("join-shared", "Join a Shared Document…", None)],
        )?
        .build()?;
        let app_menu = append_entries(
            SubmenuBuilder::new(app, "Writan")
                .about_with_text("About Writan", Some(about))
                .separator(),
            app,
            keys,
            &[
                Item("settings", "Settings…", Some("CmdOrCtrl+,")),
                Item("check-updates", "Check for Updates…", None),
                Item("install-cli", "Install Command Line Tool…", None),
            ],
        )?
        .separator()
        .services()
        .separator()
        .hide_with_text("Hide Writan")
        .hide_others()
        .show_all()
        .separator()
        // Custom quit so unsaved tabs get a chance to prompt.
        .item(&item(
            app,
            keys,
            "quit",
            "Quit Writan",
            Some("CmdOrCtrl+Q"),
        )?)
        .build()?;
        vec![
            app_menu,
            file_menu,
            edit_menu,
            view_menu,
            window_menu,
            help_menu,
        ]
    } else {
        // No app menu: its Hide item would make the window vanish with no way back on Windows.
        let help_menu = append_entries(
            SubmenuBuilder::new(app, "Help"),
            app,
            keys,
            &[
                Item("check-updates", "Check for Updates…", None),
                Item("join-shared", "Join a Shared Document…", None),
            ],
        )?
        .separator()
        .about_with_text("About Writan", Some(about))
        .build()?;
        vec![file_menu, edit_menu, view_menu, window_menu, help_menu]
    };
    let refs: Vec<&dyn tauri::menu::IsMenuItem<R>> = menus
        .iter()
        .map(|m| m as &dyn tauri::menu::IsMenuItem<R>)
        .collect();
    Menu::with_items(app, &refs)
}
