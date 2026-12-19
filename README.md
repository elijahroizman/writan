<p align="center">
  <img src="./assets/app-icon.svg" width="80" height="80" alt="Writan logo" />
</p>

<h1 align="center">Writan</h1>

<p align="center">A fast, local app for Word, PowerPoint, Excel, PDF and Markdown, with live collaboration and AI agents built in.</p>

<p align="center">
  <a href="https://github.com/elijahroizman/writan/releases/latest"><strong>Download</strong></a> ·
  <a href="./docs/README.md">Docs</a> ·
  <a href="./CHANGELOG.md">Changelog</a> ·
  <a href="https://github.com/elijahroizman/writan/issues">Issues</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./.github/readme/hero-dark.webp" />
    <img src="./.github/readme/hero-light.webp" width="100%" alt="Writan with a Word document and a signed PDF lease side by side in split view" />
  </picture>
</p>

Writan opens the documents most people actually use: Word, PowerPoint, Excel, CSV, PDF, Markdown, plain text and images. Each one is a tab in a single window, and an optional plugin adds LaTeX.

It runs on macOS, Windows and Linux. The installer is about 25 MB and there's no account to make. Your documents stay on your computer unless you share one with other people or let an AI agent work in it.

## What you get

- **Fast.** Writan is built on [Tauri](https://tauri.app), so it uses the system's web view instead of shipping a browser. Each document engine loads when you first open that kind of file. Writan also loads the Office engine in the background after it starts, but only on a new install or when Office files are open or in your recent files. If your open and recent files are all Markdown, the Office engine never loads.
- **Edit together, live.** Share a Word document, presentation or workbook, and other people join with a six-digit code. Everyone sees each other's changes, carets and selections as they type. The file stays on the sharer's computer, and what crosses the internet is encrypted.
- **AI agents inside your documents.** Claude Code, Codex, Antigravity, Grok Build, Hermes Agent and Pi can join a document you have open and work in it beside you. An agent writes and formats text, builds slides and fills in cells and charts, then looks at the pages as pictures to check its work. Its caret and name show up like a person's. In **Settings › AI agents**, **Connect** sets up an agent on this computer and teaches it how to work with people.
- **Its own Office engine.** Word, PowerPoint and Excel files open in an engine written in Rust in this repository and compiled to WebAssembly. Parts of a file that Writan doesn't edit are saved back unchanged. A part you do edit, such as an Excel chart, is rebuilt, and whatever Writan doesn't model in it gets Writan's defaults. The engine calculates about 140 Excel functions itself.
- **PDFs you can work with.** Edit a PDF as a Word document. Sign it with a signature you draw, type or photograph, fill in its forms, and move, rotate, insert or extract pages. Scanned pages are read with offline OCR, so Find works on them too.
- **LaTeX when you want it.** The plugin compiles `.tex` files with the TeX on your computer and shows the PDF beside the source. If TeX isn't installed, Writan offers to install it.
- **Open.** The source code is MIT licensed, and you can build every part of it yourself.

## Install

### Desktop app

Download the latest build from [Releases](https://github.com/elijahroizman/writan/releases/latest).

| Platform | What to do |
| --- | --- |
| macOS | Open `Writan_…_aarch64.dmg` on Apple silicon, or `Writan_…_x64.dmg` on Intel, and drag Writan to Applications. The app is signed and notarized by Apple, so it opens without a warning. |
| Windows | Run `Writan_…_x64-setup.exe` on Intel or AMD, or `Writan_…_arm64-setup.exe` on ARM. It installs and opens Writan without asking anything. An existing x64 install on Windows ARM keeps getting x64 updates until you run the ARM64 installer once. Windows code signing is coming soon. Until then, Windows may say it protected your PC the first time: click **More info**, then **Run anyway**. Updates are signed and checked either way. |
| Debian, Ubuntu | `sudo apt install ./Writan_…_amd64.deb`, or `Writan_…_arm64.deb` on ARM. Needs Ubuntu 22.04 or Debian 12 or newer. |
| Fedora | `sudo dnf install ./Writan-…x86_64.rpm`, or `Writan-…aarch64.rpm` on ARM. |
| Arch Linux | `sudo pacman -U ./writan-…-x86_64.pkg.tar.zst`, or `writan-…-aarch64.pkg.tar.zst` on ARM. |

Writan updates itself. On a Mac or Windows PC, a new version downloads in the background and installs when you quit. On Linux, the package adds Writan's APT, dnf or pacman repository, so new versions arrive with your other system updates. You can choose between the stable channel and nightly builds of the newest code. [Updating](./docs/user/updating.md) explains both.

### Command line

The `writan` command opens files and folders from a terminal: `writan .` opens the folder you're in, and `writan notes.md` opens a file. `writan mcp` runs the MCP server for AI agents and `writan status` says what's running. `writan serve` lets your other computers open your home folder, or `writan serve ~/reports` only that folder, even on a server without the desktop app ([files on your other computers](./docs/user/features.md#files-on-your-other-computers)). On a server, `curl -fsSL https://raw.githubusercontent.com/elijahroizman/writan/main/install.sh | sh -s -- --nightly --systemd` installs Writan and runs `writan serve` from boot. Drop `--nightly` once Writan 1.2 is released. The Linux packages and the Windows installer put it on your PATH. On a Mac, turn it on in **Settings › General › Command line**.

### Connect an agent

Install an agent such as [Claude Code](https://claude.com/product/claude-code) or [Codex](https://developers.openai.com/codex/cli) and sign in to it. The first time Writan opens, its welcome screen lists the agents installed on your computer, with a **Connect** button for each. With none installed, it skips that step. Later, open **Settings › AI agents**, click **Connect** next to the agent, and start a new session in it. Any other agent that takes a remote MCP server can use the address shown there, usually `http://127.0.0.1:47815/mcp`.

## Why another document app?

Word, PowerPoint and Preview take seconds to open and a lot of memory to keep running, and most of the time you only need them to read a file, change a paragraph or sign a page. Writan was built for those moments. It opens fast, keeps every document in one window and works offline.

Collaboration and AI agents are part of the app rather than an add-on to a cloud service. You don't upload a file to a website to edit it with someone, and an agent edits the same document you're looking at instead of handing you a copy.

## Privacy

Sharing a document sends it to the people who join. An AI agent you connect can read the Word documents, presentations and workbooks you have open, and what it sends to its own provider is up to the agent.

Writan also sends anonymous usage data to PostHog, such as which file types are opened and how long they take, so we know what to fix. It's on by default, and you can turn it off on the welcome screen or at any time with **Help make Writan better** in **Settings › General**. In the European Union, the EEA, the UK and Switzerland it starts off, and nothing is sent unless you turn it on. Writan judges where you are from the computer's time zone, without looking anything up. Usage data never includes your documents, file names or anything you type. [PRIVACY.md](./PRIVACY.md) lists exactly what is sent.

## Documentation

- [What each editor can do](./docs/user/features.md)
- [Keyboard shortcuts](./docs/user/keyboard-shortcuts.md)
- [Plugins: LaTeX](./docs/user/plugins.md)
- [Updating and release channels](./docs/user/updating.md)
- [What it doesn't do yet](./docs/user/limitations.md)

[All docs](./docs/README.md) has the full list.

## Contributing

Bug reports and ideas are welcome in [issues](https://github.com/elijahroizman/writan/issues). Pull requests are welcome too, but there's no guarantee one gets merged, so open an issue first for anything large.

- Read [CONTRIBUTING.md](./CONTRIBUTING.md) before you open a pull request.
- Build from source with the [development guide](./docs/internals/development.md).
- AI agents must follow [AGENTS.md](./AGENTS.md), which lists the models allowed to open a pull request.

## License

The source code is licensed under the [MIT License](./LICENSE).

Writan is built on open-source engines and fonts, including [PDFium](https://pdfium.googlesource.com/pdfium/) through [EmbedPDF](https://github.com/embedpdf/embed-pdf-viewer), [CodeMirror](https://codemirror.net), [markdown-it](https://github.com/markdown-it/markdown-it) and the Carlito, Caladea and Liberation fonts. **Settings › About › Open-source licenses** lists every one with its license.

Writan's themes follow [T3 Code](https://github.com/pingdotgg/t3code)'s, by T3 Tools Inc. That covers the theme picker, the theme editor and its color picker, custom CSS and how it's kept from loading files, the Open VSX theme search, and the tools that let an agent restyle the app. Parts of that code are adapted from T3 Code under its MIT license ([assets/third-party/T3-Code-LICENSE.txt](./assets/third-party/T3-Code-LICENSE.txt)).
