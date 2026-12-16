// macOS keeps File, View and Help in the system menu bar.
use gpui::{Action, App, Menu, MenuItem, SystemMenuType};

#[derive(Clone, Debug, PartialEq, Action)]
#[action(no_json)]
pub struct Command(pub &'static str);

pub fn install(cx: &mut App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let item = |name| MenuItem::action(name, Command(name));
    cx.set_menus([
        Menu::new("Writan").items([
            MenuItem::action("About Writan", Command("About")),
            item("Settings"),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Quit Writan", Command("Quit")),
        ]),
        Menu::new("File").items([
            MenuItem::action("New Document", Command("Document")),
            item("Workbook"),
            item("Presentation"),
            item("Markdown"),
            item("Plain text"),
            item("Open"),
            MenuItem::separator(),
            item("Save"),
            item("Save As"),
            item("Export PDF"),
            item("Export text"),
            item("Version history"),
            MenuItem::separator(),
            item("Close"),
        ]),
        Menu::new("Edit").items([
            item("Undo"),
            item("Redo"),
            MenuItem::separator(),
            item("Cut"),
            item("Copy"),
            item("Paste"),
            item("Select All"),
            MenuItem::separator(),
            item("Check spelling"),
            item("Find"),
            item("Replace"),
        ]),
        Menu::new("View").items([
            item("Outline"),
            item("Inspector"),
            item("Fit"),
            item("Full screen"),
        ]),
        Menu::new("Help").items([item("About")]),
    ]);
}
