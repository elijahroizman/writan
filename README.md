<p align="center">
  <img src="./assets/app-icon.svg" width="80" height="80" alt="Writan logo" />
</p>

<h1 align="center">Writan</h1>

<p align="center">The open-source document editor for people and their agents.</p>

<p align="center">
  <a href="https://github.com/elijahroizman/writan/releases/latest"><strong>Download</strong></a> ·
  <a href="./docs/user/README.md">Docs</a> ·
  <a href="./CHANGELOG.md">Changelog</a> ·
  <a href="https://github.com/elijahroizman/writan/issues">Issues</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./.github/readme/report-dark.webp" />
    <img src="./.github/readme/report-light.webp" width="100%" alt="A design report open in Writan, with a picture of a library at dusk. Claude is editing it too: its named caret is at the end of a sentence it has just added." />
  </picture>
</p>

Writan opens and edits your Word, PowerPoint, Excel, PDF and Markdown files on your own computer. Write a report with a colleague, and let Claude tidy the tables while you both keep typing.

It runs on macOS, Windows and Linux. There's no account to make, and your files stay in the formats everyone else uses.

## What you get

- **Real Office files.** Tracked changes, citations and forms in Word. Masters, animations and video in PowerPoint. PivotTables, slicers and nearly every function in Excel. What Writan doesn't edit is saved back unchanged.
- **Agents beside you.** Claude Code, Codex, Antigravity, Grok Build, Hermes Agent and Pi [work in the document you have open](./docs/user/ai-agents.md), with a name and a caret like anyone else. Undo their edits without losing yours.
- **Live editing.** Others [join with a six-digit code](./docs/user/sharing.md), or in their browser with nothing to install.
- **PDFs you can change.** [Turn one into a Word document](./docs/user/pdf-to-word.md) with real columns, tables and formulas. Sign it, fill it in or search a scan.
- **Yours.** Documents stay on your computer until you share one or let an agent in. [Privacy](./PRIVACY.md) lists everything Writan sends, including anonymous usage data and how to turn it off.
- **Fast.** The installer is about 25 MB, and every change to the app is checked for slowdowns before it goes in.
- **Open.** The code is MIT licensed. If you don't like how the app looks, [have an agent rebuild it](./docs/user/custom-interface.md).

## Install

### Desktop app

[Download Writan](https://github.com/elijahroizman/writan/releases/latest) for your system:

| System | File |
| --- | --- |
| macOS 13.3 or later | `aarch64.dmg` for Apple silicon, `x64.dmg` for Intel |
| Windows 10 or 11 | `x64-setup.exe` |
| Debian, Ubuntu | `.deb` |
| Fedora | `.rpm` |
| Arch Linux, Omarchy | `.pkg.tar.zst` |

On Linux, this picks the right package and installs it:

```bash
curl -fsSL https://raw.githubusercontent.com/elijahroizman/writan/main/install.sh | sh
```

Windows may warn you the first time, because Writan isn't code signed there yet. Click **More info**, then **Run anyway**. Writan updates itself after that.

### Command line

`writan report.docx` opens a file and `writan .` opens a folder. The command comes with Writan on Windows and Linux. On a Mac, turn it on in **Settings › General › Command line**.

### Connect an agent

Install an agent, such as [Claude Code](https://claude.com/product/claude-code) or [Codex](https://developers.openai.com/codex/cli), and sign in to it. In Writan, open **Settings › AI agents** and click **Connect** beside it. Then ask it to work on the document you have open.

[Install Writan](./docs/user/install.md) covers nightly builds, default apps and uninstalling.

## Why build another document editor?

Because it feels like document editors haven't changed in the last ten years.

The way we work has. We write with other people, and now with agents too, but the editors still feel like they were made for one person at a keyboard. Everything since then has been added on around the page.

Writan starts from the document instead. You, the people you work with and your agents are all in the same file at the same time, and it's still a normal Word, PowerPoint or Excel file on your own computer. If it ever goes the wrong way, the code is there for you to take it somewhere better.

## Documentation

- [Install and first launch](./docs/user/install.md)
- [AI agents](./docs/user/ai-agents.md)
- [Share a document](./docs/user/sharing.md)
- [Updates, stable and nightly](./docs/user/updating.md)
- [What Writan can't do yet](./docs/user/limitations.md)
- [FAQ](./docs/user/faq.md)

The [user guide](./docs/user/README.md) has a page for everything else.

## Contributing

Bug reports and ideas are welcome. Pull requests are too, but there's no guarantee one gets merged, so open an issue first for anything large.

- Report bugs and suggest ideas in [issues](https://github.com/elijahroizman/writan/issues/new/choose), and [security problems](./SECURITY.md) privately.
- Read [CONTRIBUTING.md](./CONTRIBUTING.md) before you open a pull request. AI agents follow [AGENTS.md](./AGENTS.md).
- Build from source with the [development guide](./docs/internals/development.md). The [architecture page](./docs/internals/architecture.md) explains how it works.

## License

The source code is licensed under the [MIT License](./LICENSE).

Writan is built on open-source engines and fonts, including [PDFium](https://pdfium.googlesource.com/pdfium/) through [EmbedPDF](https://github.com/embedpdf/embed-pdf-viewer), [CodeMirror](https://codemirror.net), [markdown-it](https://github.com/markdown-it/markdown-it) and the Carlito, Caladea and Liberation fonts. **Settings › About › Open-source licenses** lists every one with its license.

Writan's themes follow [T3 Code](https://github.com/pingdotgg/t3code)'s, by T3 Tools Inc. That covers the theme picker, the theme editor and its color picker, custom CSS and how it's kept from loading files, the Open VSX theme search, and the tools that let an agent restyle the app. Parts of that code are adapted from T3 Code under its MIT license ([assets/third-party/T3-Code-LICENSE.txt](./assets/third-party/T3-Code-LICENSE.txt)).
