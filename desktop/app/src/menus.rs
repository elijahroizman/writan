// macOS keeps File, View and Help in the system menu bar.
use gpui::{Action, App, Menu, MenuItem, SystemMenuType};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Action)]
#[action(no_json)]
pub struct Command(pub &'static str);

enum Entry {
    Item(&'static str, &'static str, Option<&'static str>),
    Sep,
}
use Entry::*;

fn action(id: &'static str, label: &'static str) -> Command {
    Command(match id {
        "new-tab" => "Home",
        "command-palette" => "Command palette",
        "new" => "New",
        "open" => "Open",
        "save-as" => "Save As",
        "open-folder" => "Open folder",
        "close-folder" => "Close folder",
        "duplicate-tab" => "Duplicate tab",
        "revert" => "Reload",
        "reopen-tab" => "Reopen",
        "version-history" => "Version history",
        "ocr-document" => "Recognize text",
        "export-markdown" => "Export Markdown",
        "copy-markdown" => "Copy as Markdown",
        "bundle-pdf" => "Bundle open files to PDF",
        "edit-as-word" => "Word (.docx)",
        "check-updates" => "Check for updates",
        "export-pdf" => "Export PDF",
        "close-tab" => "Close",
        "find" => "Find",
        "replace" => "Replace",
        "view-cycle" => "Cycle view",
        "view-read" => "Read",
        "view-split" => "Edit with preview",
        "view-write" => "Edit source",
        "toggle-left" => "Outline",
        "toggle-right" => "Inspector",
        "zoom-in" => "Plus",
        "zoom-out" => "Minus",
        "zoom-reset" => "Actual size",
        "focus-mode" => "Focus mode",
        "typewriter" => "Typewriter",
        "focus-dim" => "Focus dim",
        "next-tab" => "Next tab",
        "prev-tab" => "Previous tab",
        "settings" => "Settings",
        "quit" => "Quit",
        "reveal" => "Reveal",
        "install-cli" => "Install CLI",
        _ => label,
    })
}

fn entries(cx: &mut App, custom: &BTreeMap<String, String>, list: &[Entry]) -> Vec<MenuItem> {
    list.iter()
        .map(|entry| match entry {
            Sep => MenuItem::separator(),
            Item(id, label, keys) => {
                let cmd = action(id, label);
                let changed = custom.get(cmd.0).map(|s| s.replace("Ctrl+", "Cmd+"));
                if let Some(keys) = changed.as_deref().or(*keys).filter(|s| !s.is_empty()) {
                    let key = keys
                        .replace("CmdOrCtrl+", "cmd-")
                        .replace("Ctrl+", "ctrl-")
                        .replace("Shift+", "shift-")
                        .replace("Alt+", "alt-")
                        .replace("Cmd+", "cmd-")
                        .to_lowercase();
                    if let Ok(binding) =
                        gpui::KeyBinding::load(&key, Box::new(cmd.clone()), None, false, None, cx)
                    {
                        cx.bind_keys([binding]);
                    }
                }
                MenuItem::action(*label, cmd)
            }
        })
        .collect()
}

pub fn install(cx: &mut App, custom: &BTreeMap<String, String>) {
    if !cfg!(target_os = "macos") {
        return;
    }
    // Remove our old accelerators only. Reinstalling the app menu must
    // preserve every GPUI component's editing and navigation bindings.
    let keys = cx.key_bindings();
    if keys
        .borrow()
        .bindings()
        .any(|b| b.action().as_any().is::<Command>())
    {
        let keep = keys
            .borrow()
            .bindings()
            .filter(|b| !b.action().as_any().is::<Command>())
            .cloned()
            .collect::<Vec<_>>();
        cx.clear_key_bindings();
        cx.bind_keys(keep);
    }
    let entries = |cx: &mut App, items: &[Entry]| entries(cx, custom, items);
    let item = |name| MenuItem::action(name, Command(name));
    let app = Menu::new("Writan")
        .items([
            MenuItem::action("About Writan", Command("About")),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
        ])
        .items(entries(
            cx,
            &[
                Item("settings", "Settings…", Some("CmdOrCtrl+,")),
                Item("check-updates", "Check for Updates…", None),
                Item("install-cli", "Install Command Line Tool…", None),
                Sep,
                Item("quit", "Quit Writan", Some("CmdOrCtrl+Q")),
            ],
        ));
    let file = Menu::new("File").items(entries(
        cx,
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
            Item("reveal", "Show in Finder", None),
            Sep,
            Item("close-tab", "Close Tab", Some("CmdOrCtrl+W")),
            Item("reopen-tab", "Reopen Closed Tab", Some("CmdOrCtrl+Shift+T")),
        ],
    ));
    let edit = Menu::new("Edit")
        .items([
            item("Undo"),
            item("Redo"),
            MenuItem::separator(),
            item("Cut"),
            item("Copy"),
            item("Paste"),
            item("Select All"),
            MenuItem::separator(),
        ])
        .items(entries(
            cx,
            &[
                Item("find", "Find…", Some("CmdOrCtrl+F")),
                // Word's keys: Control-H on a Mac, where ⌘H hides the app.
                Item("replace", "Find and Replace…", Some("Ctrl+H")),
                Sep,
                Item("ask-agent", "Ask an Agent…", Some("CmdOrCtrl+J")),
            ],
        ));
    let markdown = Menu::new("Source and Preview").items(entries(
        cx,
        &[
            Item("view-read", "Preview Only", Some("CmdOrCtrl+Alt+1")),
            Item("view-split", "Source and Preview", Some("CmdOrCtrl+Alt+2")),
            Item("view-write", "Source Only", Some("CmdOrCtrl+Alt+3")),
            Sep,
            Item("view-cycle", "Next View", Some("CmdOrCtrl+E")),
        ],
    ));
    let view = Menu::new("View")
        .items([MenuItem::submenu(markdown), MenuItem::separator()])
        .items(entries(
            cx,
            &[
                Item("command-palette", "Command Palette…", Some("CmdOrCtrl+K")),
                Sep,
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
        ))
        .items([item("Full screen")]);
    let window = Menu::new("Window")
        .items([item("Minimize"), item("Maximize"), MenuItem::separator()])
        .items(entries(
            cx,
            &[
                Item("next-tab", "Show Next Tab", Some("CmdOrCtrl+Shift+]")),
                Item("prev-tab", "Show Previous Tab", Some("CmdOrCtrl+Shift+[")),
            ],
        ));
    let help = Menu::new("Help").items(entries(
        cx,
        &[Item("join-shared", "Join a Shared Document…", None)],
    ));
    cx.set_menus([app, file, edit, view, window, help]);
}
