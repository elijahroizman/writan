<p align="center">
  <img src="./assets/app-icon.svg" width="80" height="80" alt="Writan logo" />
</p>

<h1 align="center">Writan</h1>

<p align="center">A fast, local app for Word, PowerPoint, Excel, PDF and Markdown, with live collaboration and AI agents built in.</p>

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

Writan opens Word, PowerPoint, Excel, CSV, PDF, Markdown, text and picture files, each as a tab in one window. It runs on macOS, Windows and Linux, the installer is about 25 MB, and there's no account to make. Your documents stay on your computer unless you share one, let an AI agent work in it, or send one to report a problem.

## What you get

- **Real Office editing.** Tracked changes, citations and forms in Word. Masters, animations and video in PowerPoint. PivotTables, slicers and nearly every Excel function. What Writan doesn't edit in a file is saved back unchanged.
- **AI agents in your documents.** Claude Code, Codex, Antigravity, Grok Build, Hermes Agent and Pi can [join a document you have open](./docs/user/ai-agents.md) and work beside you, with a caret and a name like anyone else.
- **Editing together, live.** Share a document and others [join with a six-digit code](./docs/user/sharing.md) or in their browser. The file stays on your computer, and what crosses the internet is encrypted.
- **PDFs you can work with.** [Turn one into a Word document](./docs/user/pdf-to-word.md) with real columns, tables and formulas. Sign it, fill it in, rearrange its pages, or search a scan.
- **Fast.** Writan uses the system's web view instead of shipping a browser, and loads each editor when you first need it. Changes to the app are measured against the version before.
- **Open.** The source is MIT licensed, and you can build every part of it yourself.

## Install

Download Writan from [Releases](https://github.com/elijahroizman/writan/releases/latest).

| System | File |
| --- | --- |
| macOS 13.3 or later | `.dmg`: `aarch64` for Apple silicon, `x64` for Intel |
| Windows 10 or 11 | `x64-setup.exe`, which runs on ARM too. A faster `arm64-setup.exe` is in nightly builds, and in stable from 1.2. |
| Debian, Ubuntu | `.deb`, with `sudo apt install ./Writan_…` |
| Fedora | `.rpm`, with `sudo dnf install ./Writan-…` |
| Arch Linux | `.pkg.tar.zst`, with `sudo pacman -U ./writan-…` |

Windows may warn you the first time, because Writan isn't code-signed there yet: click **More info**, then **Run anyway**. Writan updates itself. [Install Writan](./docs/user/install.md) has the details for each system.

To let an agent in, install one such as [Claude Code](https://claude.com/product/claude-code) or [Codex](https://developers.openai.com/codex/cli), then click **Connect** beside it in **Settings › AI agents**.

## Why another document app?

Word, PowerPoint and Preview take seconds to open and a lot of memory to keep running, and most of the time you only need to read a file, change a paragraph or sign a page. Writan was built for those moments, and it has grown to do much more of the rest.

Working with other people and with agents is part of the app rather than an add-on to a cloud service. You don't upload a file to edit it with someone, and an agent edits the document you're looking at instead of handing you a copy.

## Privacy

Writan never sends your documents anywhere by itself. Sharing one sends it to the people who join. AI agents, and any other program on your computer, can read and change the Office documents you have open, unless you turn off **Let agents into your documents** in **Settings › AI agents**.

Writan does send anonymous usage data, such as which file types are opened and how long they take. Turn it off with **Help make Writan better** in **Settings › General**. In Europe it starts off. [PRIVACY.md](./PRIVACY.md) lists exactly what's sent.

## Documentation

- [User guide](./docs/user/README.md): a short start, and a page for everything Writan does
- [FAQ](./docs/user/faq.md)
- [What Writan can't do yet](./docs/user/limitations.md)
- [Working on Writan](./docs/README.md#working-on-writan): how it's built, tested and released

## Contributing

Report bugs and suggest ideas in [issues](https://github.com/elijahroizman/writan/issues), and [security problems](./SECURITY.md) privately. Pull requests are welcome, but there's no guarantee one gets merged, so open an issue first for anything large. Read [CONTRIBUTING.md](./CONTRIBUTING.md) before you start, and if you work with an AI agent, it reads [AGENTS.md](./AGENTS.md).

## License

The source code is licensed under the [MIT License](./LICENSE).

Writan is built on open-source engines and fonts, including [PDFium](https://pdfium.googlesource.com/pdfium/) through [EmbedPDF](https://github.com/embedpdf/embed-pdf-viewer), [CodeMirror](https://codemirror.net), [markdown-it](https://github.com/markdown-it/markdown-it) and the Carlito, Caladea and Liberation fonts. **Settings › About › Open-source licenses** lists every one with its license.

Writan's themes follow [T3 Code](https://github.com/pingdotgg/t3code)'s, by T3 Tools Inc. That covers the theme picker, the theme editor and its color picker, custom CSS and how it's kept from loading files, the Open VSX theme search, and the tools that let an agent restyle the app. Parts of that code are adapted from T3 Code under its MIT license ([assets/third-party/T3-Code-LICENSE.txt](./assets/third-party/T3-Code-LICENSE.txt)).
