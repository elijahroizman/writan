# Right-click menus in file managers

Writan adds two actions to the menu people get when they right-click outside the app: **Open in Writan** on folders and the file types Writan opens, and **Open as Word document in Writan** on a PDF. Every platform's entry ends in the same queue as a double-click: `PendingOpens` in `desktop/services/src/lib.rs`. Each entry there is a `cli::OpenRequest`, a path and an optional `as` format. The page drains the queue (`take_pending_opens`) and opens plain paths with `openPaths`. It hands `as: 'docx'` paths to `usePdfToWord.openFiles` (`src/state/pdfToWord.ts`). That opens the PDF, runs the inspector's Edit as Word document on it, and closes the PDF's tab once the Word copy is open, unless the tab was open before.

## The `writan` command

`writan --as docx <file.pdf>` is the action for scripts, and the Windows and Linux menus run it. `command.rs` refuses other formats, and files that aren't PDFs, before the app starts. On Windows and Linux the process is the app, or the single-instance plugin hands its arguments to the running copy. Either way `cli::opens_from_args` turns the arguments into `OpenRequest`s.

A Mac's command hands files to the app through Launch Services (`open -a`), which passes only paths. For `--as`, the command writes a request file, `writan-<pid>-<time>.writan-open`, into the temporary folder, with the format and the paths in it, and opens that. `RunEvent::Opened` passes each path through `cli::read_request`, which reads and deletes a request file and leaves any other path as it is.

## macOS: Services

`desktop/services/Info.plist` declares two `NSServices`, and the packager merges them into the bundle's Info.plist. Finder lists a service under Quick Actions or Services for the files its `NSSendFileTypes` names, and for every type that conforms to one, so the list leaves out `public.plain-text`: source code conforms to it. An empty `NSRequiredContext` shows them without the person turning them on in System Settings. Launch Services reads the list when it registers the app, after the app's first launch from Applications.

`services::install` runs in the app's setup, during `applicationDidFinishLaunching`, and sets an Objective-C object as `NSApp.servicesProvider`. When a service starts Writan, AppKit sends the message after that, so the provider is in place. The object answers `openInWritan:userData:error:` and `openAsWord:userData:error:`: it reads the file URLs off the pasteboard and queues them.

## Windows: shell verbs

The installer's `NSIS_HOOK_POSTINSTALL` (`desktop/services/windows/hooks.nsh`) writes verbs under `HKCU\Software\Classes`:

- `SystemFileAssociations\<ext>\shell\Writan.Open` for each file type Writan opens, which runs `writan.exe -- "%1"`.
- `SystemFileAssociations\.pdf\shell\Writan.OpenAsWord`, which runs `writan.exe --as docx -- "%1"`.
- `Directory\shell\Writan.Open` and `Directory\Background\shell\Writan.Open`, for a folder and for the folder whose window was right-clicked (`%V`).

`SystemFileAssociations` keeps the verbs whichever app is a type's default. The uninstaller deletes the same keys. These are classic verbs, so Windows 11 shows them under Show more options. Its first menu takes only an `IExplorerCommand` handler from an app with package identity, which Writan doesn't have.

## Linux: Dolphin, Nemo and GNOME Files

The .deb and .rpm (`bundle.linux.*.files` in `desktop.json`), and the Arch package repacked from the .deb, install the files in `desktop/services/linux/menus`:

- Dolphin service menus in `/usr/share/kio/servicemenus`.
- Nemo actions in `/usr/share/nemo/actions`.
- A nautilus-python extension in `/usr/share/nautilus-python/extensions`. GNOME Files has no other way to add an action for some file types only: its scripts show on every file and live in each person's home folder.

Each one runs `writan` or `writan --as docx` with `--` before the paths. Dolphin and Nemo match a MIME type's subtypes too, so their list leaves out `text/plain`, as on a Mac. The GNOME Files extension compares types exactly and keeps it.
