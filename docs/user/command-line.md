# Command line

The `writan` command opens files and folders from a terminal.

## Install it

- **Windows and Linux**: it comes with Writan. Open a new terminal after installing.
- **Mac**: click **Settings › General › Command line › Install command**. It goes in `/usr/local/bin`, so macOS may ask for your password.

## Open files and folders

```sh
writan .                      # this folder, in the sidebar
writan notes.md               # a file
writan a.pdf b.docx           # several files, each in a tab
writan --as docx report.pdf   # a PDF, converted to a Word document
```

If Writan is already open, the files open in that window. A Markdown, text or LaTeX file that doesn't exist yet is created empty.

## Other options

- `writan --default-frontend` starts Writan without a [changed interface](custom-interface.md).
- `writan --version` and `writan --help` do what they say.
