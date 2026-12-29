# Command line

The `writan` command opens files from a terminal, checks and draws Office files, and runs the server for AI agents.

## Install it

- **Windows and Linux**: it comes with Writan. Open a new terminal after installing.
- **Mac**: click **Settings › General › Command line › Install command**. It goes in `/usr/local/bin`, so macOS may ask for your password. If the button says **Update command**, click it to get the newer commands.

## Open files and folders

```sh
writan .                      # this folder, in the sidebar
writan notes.md               # a file
writan a.pdf b.docx           # several files, each in a tab
writan --as docx report.pdf   # a PDF, converted to a Word document
```

If Writan is already open, the files open in that window. A Markdown, text or LaTeX file that doesn't exist yet is created empty.

To open something named like a command, such as a folder called `check`, write `writan ./check`.

## Check and draw Office files

Both read Word, PowerPoint and Excel files, and CSV, without opening a window. They work while Writan is open.

```sh
writan check deck.pptx                               # layout problems, one a line
writan check deck.pptx --json                        # the same, for scripts
writan render deck.pptx                              # deck-1.png, deck-2.png… in this folder
writan render report.docx --out pages --width 1600   # pages 1600 pixels wide, in pages/
```

`check` finds the same problems as [Check layout](layout-check.md). It exits with 0 when there are none, 1 when there are some, and 2 when it can't read the file.

`render` makes one picture for each page, slide or visible sheet. `--width` takes 200 to 8000 pixels.

On Linux, both need a desktop session. On a machine without one, run them under `xvfb-run`.

## See what's running

`writan status` says whether Writan and its server for AI agents are running, and the server's address. Add `--json` for scripts.

`writan mcp` runs that server in the terminal until you stop it. It needs **Settings › AI agents › Let agents into your documents** on. See [AI agents](ai-agents.md).

## Other options

- `writan --default-frontend` starts Writan without a [changed interface](custom-interface.md).
- `writan --version` and `writan --help` do what they say.

## Limits

- A picture of a sheet shows at most the first 1,000 rows and 100 columns.
- A check or render that takes longer than five minutes stops.
