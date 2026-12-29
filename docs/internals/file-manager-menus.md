# Right-click menus in file managers

Writan adds **Open in Writan** to folders and the file types it opens, and **Open as Word document in Writan** to PDFs. Each system has its own way to add them, but all of them end in the same queue as a double-click (`PendingOpens` in `src-tauri/src/lib.rs`).

When you add a file type, add it to every list below that names types. `tests/repo/check-kinds.test.mjs` fails for a list that misses one.

## The command behind them

`writan --as docx <file.pdf>` converts a PDF. The Windows and Linux menus run it, with `--` before the paths so that a file name can't be read as an option.

On a Mac, a command can hand the app only paths. For `--as`, it writes a small request file into the temporary folder and opens that instead. `read_request` in `src-tauri/src/cli.rs` reads and deletes it.

## macOS

`src-tauri/Info.plist` declares two Services, and `src-tauri/src/services.rs` answers them.

- `services::install` has to run in the app's setup. When a service starts Writan, AppKit sends the message right after launch.
- The file types leave out `public.plain-text`, because source code conforms to it and would get the menu too.
- `.tex`, `.emf` and `.wmf` are left out too: macOS has no type of its own for them to name.
- The empty `NSRequiredContext` shows the services without the person turning them on.
- macOS reads the list after the app's first launch from Applications, so a build run from elsewhere may not show them.

## Windows

The installer writes verbs under `HKCU\Software\Classes` (`src-tauri/windows/hooks.nsh`), and the uninstaller has to delete the same keys. They're under `SystemFileAssociations`, so they stay whichever app is a type's default.

Windows 11 shows them under **Show more options**. Its first menu takes only apps with package identity, which Writan doesn't have.

## Linux

The .deb, .rpm and Arch packages install the files in `src-tauri/linux/menus`: service menus for Dolphin, actions for Nemo, and an extension for GNOME Files. GNOME Files has no other way to show an action for some file types only.

Dolphin and Nemo match a type's subtypes, so their lists leave out `text/plain`, as on a Mac. The GNOME Files extension compares types exactly and keeps it.
