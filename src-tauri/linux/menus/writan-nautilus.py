# GNOME Files' right-click menu (src-tauri/src/services.rs): Open in Writan on folders and the file
# types Writan opens, and Open as Word document in Writan on PDFs. GNOME Files loads this when
# nautilus-python is installed (python3-nautilus on Debian and Ubuntu, nautilus-python on Fedora
# and Arch). Types match exactly, so source code, which is plain text too, gets no Open in Writan.
import subprocess

from gi.repository import GObject, Nautilus

OPENS = {
    "application/pdf",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.ms-word.document.macroEnabled.12",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.template",
    "application/vnd.ms-word.template.macroEnabled.12",
    "application/msword",
    "application/rtf",
    "application/vnd.oasis.opendocument.text",
    "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    "application/vnd.ms-powerpoint",
    "application/vnd.ms-powerpoint.presentation.macroEnabled.12",
    "application/vnd.openxmlformats-officedocument.presentationml.slideshow",
    "application/vnd.ms-powerpoint.slideshow.macroEnabled.12",
    "application/vnd.openxmlformats-officedocument.presentationml.template",
    "application/vnd.ms-powerpoint.template.macroEnabled.12",
    "application/vnd.oasis.opendocument.presentation",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "application/vnd.ms-excel.sheet.macroEnabled.12",
    "application/vnd.ms-excel.sheet.macroenabled.12",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.template",
    "application/vnd.ms-excel.template.macroEnabled.12",
    "application/vnd.ms-excel",
    "application/vnd.ms-excel.sheet.binary.macroEnabled.12",
    "application/vnd.oasis.opendocument.spreadsheet",
    "text/csv",
    "text/tab-separated-values",
    "text/markdown",
    "text/plain",
    "text/x-tex",
    "image/png",
    "image/jpeg",
    "image/heic",
    "image/heif",
    "image/webp",
    "image/avif",
    "image/gif",
    "image/bmp",
    "image/tiff",
    "image/vnd.microsoft.icon",
    "image/svg+xml",
    "image/emf",
    "image/wmf",
}


def run(args, paths):
    subprocess.Popen(
        ["writan", *args, "--", *paths],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )


def item(name, label, args, paths):
    menu_item = Nautilus.MenuItem(name=name, label=label, icon="writan")
    menu_item.connect("activate", lambda _item: run(args, paths))
    return menu_item


class WritanMenu(GObject.GObject, Nautilus.MenuProvider):
    # GNOME Files 43 and later pass only the files; older versions pass the window first.
    def get_file_items(self, *args):
        files = args[-1]
        paths = [f.get_location().get_path() for f in files]
        if not files or None in paths:
            return []
        items = []
        if all(f.is_directory() or f.get_mime_type() in OPENS for f in files):
            items.append(item("Writan::Open", "Open in Writan", [], paths))
        if all(f.get_mime_type() == "application/pdf" for f in files):
            items.append(item("Writan::OpenAsWord", "Open as Word document in Writan", ["--as", "docx"], paths))
        return items

    # Right-clicking the empty part of a folder's window opens that folder.
    def get_background_items(self, *args):
        path = args[-1].get_location().get_path()
        if not path:
            return []
        return [item("Writan::OpenFolder", "Open in Writan", [], [path])]
