//! The macOS menu bar. Every custom item emits a `menu` event carrying its id;
//! the frontend routes it to the active tab. Standard Edit items (undo, copy,
//! paste…) are predefined so they go straight to the focused text field.
//!
//! Windows and Linux have no native menu: File, View and Help are buttons in the
//! tab strip (src/components/TitleBar.tsx), and the frontend handles every shortcut.
//!
//! Shortcuts changed in Settings arrive through `set_menu_shortcuts`, which
//! rebuilds the menu with them.

use std::collections::HashMap;

use tauri::menu::{AboutMetadataBuilder, Menu, MenuItem, MenuItemBuilder, Submenu, SubmenuBuilder};
use tauri::{AppHandle, Runtime};

use crate::identity::{APP, DEV_COPY};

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
    crate::frontend::remember_shortcuts(&shortcuts);
    let menu = build_with(&app, &shortcuts).map_err(|e| e.to_string())?;
    app.set_menu(menu).map_err(|e| e.to_string())?;
    Ok(())
}

fn build_with<R: Runtime>(app: &AppHandle<R>, keys: &Shortcuts) -> tauri::Result<Menu<R>> {
    use Entry::{Item, Sep};

    let about = AboutMetadataBuilder::new()
        .name(Some(APP))
        .version(Some(env!("CARGO_PKG_VERSION")))
        .comments(Some(
            "Word, PowerPoint, PDF, Markdown and text files in one tabbed window.",
        ))
        .build();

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
            Item("open-from-computer", "Open from Another Computer…", None),
            Item("close-folder", "Close Folder", None),
            Sep,
            Item("save", "Save", Some("CmdOrCtrl+S")),
            Item("save-as", "Save As…", Some("CmdOrCtrl+Shift+S")),
            Item("revert", "Reload from Disk", Some("CmdOrCtrl+R")),
            Item("version-history", "Version History…", None),
            Item("password", "Password…", None),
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
            Item("export-pdf", "Export as PDF", None),
            Item("bundle-pdf", "Bundle Open Files to PDF…", None),
            Sep,
            Item("print", "Print…", Some("CmdOrCtrl+P")),
            Sep,
            Item("reveal", "Show in Finder", None),
            Sep,
            Item("close-tab", "Close Tab", Some("CmdOrCtrl+W")),
            Item("reopen-tab", "Reopen Closed Tab", Some("CmdOrCtrl+Shift+T")),
        ],
    )?;
    let file_menu = file_menu.build()?;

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
            Item("replace", "Find and Replace…", Some("Ctrl+H")),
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
            Item("change-theme", "Change Theme…", Some("Ctrl+Cmd+T")),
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
    let view_menu = view_menu.fullscreen().build()?;

    let window_menu = append_entries(
        SubmenuBuilder::new(app, "Window")
            .minimize()
            .maximize()
            .separator(),
        app,
        keys,
        &[
            Item("next-tab", "Show Next Tab", Some("CmdOrCtrl+Shift+]")),
            Item("prev-tab", "Show Previous Tab", Some("CmdOrCtrl+Shift+[")),
        ],
    )?
    .build()?;

    let help_menu = append_entries(
        SubmenuBuilder::new(app, "Help"),
        app,
        keys,
        &[Item("join-shared", "Join a Shared Document…", None)],
    )?
    .build()?;
    let quit = format!("Quit {APP}");
    let quit = quit.as_str();
    let mut app_items = vec![Item("settings", "Settings…", Some("CmdOrCtrl+,"))];
    // Writan Dev never updates.
    if !DEV_COPY {
        app_items.push(Item("check-updates", "Check for Updates…", None));
    }
    app_items.push(Item("install-cli", "Install Command Line Tool…", None));
    let app_menu = append_entries(
        SubmenuBuilder::new(app, APP)
            .about_with_text(format!("About {APP}"), Some(about))
            .separator(),
        app,
        keys,
        &app_items,
    )?
    .separator()
    .services()
    .separator()
    .hide_with_text(format!("Hide {APP}"))
    .hide_others()
    .show_all()
    .separator()
    // Custom quit so unsaved tabs get a chance to prompt.
    .item(&item(app, keys, "quit", quit, Some("CmdOrCtrl+Q"))?)
    .build()?;
    let menus: Vec<Submenu<R>> = vec![
        app_menu,
        file_menu,
        edit_menu,
        view_menu,
        window_menu,
        help_menu,
    ];
    let refs: Vec<&dyn tauri::menu::IsMenuItem<R>> = menus
        .iter()
        .map(|m| m as &dyn tauri::menu::IsMenuItem<R>)
        .collect();
    Menu::with_items(app, &refs)
}
