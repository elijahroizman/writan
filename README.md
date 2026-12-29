<p align="center">
  <img src="./assets/app-icon.svg" width="80" height="80" alt="Writan logo" />
</p>

<h1 align="center">Writan</h1>

<p align="center">The open-source editor for Word, PowerPoint, Excel and PDF files.</p>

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

Writan opens and edits Word, PowerPoint, Excel, PDF and Markdown files on your computer. Other people and agents like Claude Code can edit the same document with you.

It runs on macOS, Windows and Linux. You don't need an account.

## What you get

- **Office files.** Edit `.docx`, `.pptx` and `.xlsx` files directly, and send them to people who use Office.
- **Your agents.** Claude Code, Codex, Antigravity, Grok Build, Hermes Agent and Pi can [edit the document you have open](./docs/user/ai-agents.md). They run on the subscriptions you already have.
- **Live editing.** [Share a document](./docs/user/sharing.md) with a six-digit code or a browser link. The file stays on your computer.
- **PDFs.** Sign them, fill in forms, move pages, or [convert them to Word](./docs/user/pdf-to-word.md).
- **Fast.** The installer is about 25 MB. CI checks changes to the app for slowdowns.
- **Private.** Your documents aren't uploaded to us, unless you send one with a bug report. Writan sends anonymous usage data, which you can turn off. [PRIVACY.md](./PRIVACY.md) lists all of it.
- **Open.** MIT licensed.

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

Windows may show a warning, because Writan isn't code signed there yet. Click **More info**, then **Run anyway**.

### Command line

`writan report.docx` opens a file and `writan .` opens a folder. The command comes with Writan on Windows and Linux. On a Mac, turn it on in **Settings › General › Command line**.

### Connect an agent

You need one agent that is installed and signed in, such as [Claude Code](https://claude.com/product/claude-code) or [Codex](https://developers.openai.com/codex/cli). Open **Settings › AI agents** in Writan and click **Connect** next to it.

[Install Writan](./docs/user/install.md) covers nightly builds, default apps and uninstalling.

## Why another document editor?

Document editors feel like they haven't changed in the last 10+ years. I wanted one that's fast, works on the files I already have, and lets agents and other people edit with me. So I built Writan.

It's open source. If you want it to work differently, you can change it.

## Documentation

- [Install and first launch](./docs/user/install.md)
- [AI agents](./docs/user/ai-agents.md)
- [Share a document](./docs/user/sharing.md)
- [Updates, stable and nightly](./docs/user/updating.md)
- [What Writan can't do yet](./docs/user/limitations.md)
- [FAQ](./docs/user/faq.md)

The [user guide](./docs/user/README.md) has a page for everything else.

## Contributing

Small, focused fixes are the most likely to be merged. Open an issue before you start on anything large.

- Report bugs and suggest ideas in [issues](https://github.com/elijahroizman/writan/issues/new/choose), and [security problems](./SECURITY.md) privately.
- Read [CONTRIBUTING.md](./CONTRIBUTING.md) before you open a pull request. AI agents follow [AGENTS.md](./AGENTS.md).
- Build from source with the [development guide](./docs/internals/development.md). The [architecture page](./docs/internals/architecture.md) explains how it works.

## License

The source code is licensed under the [MIT License](./LICENSE).

Writan uses [PDFium](https://pdfium.googlesource.com/pdfium/), [EmbedPDF](https://github.com/embedpdf/embed-pdf-viewer), [CodeMirror](https://codemirror.net), [markdown-it](https://github.com/markdown-it/markdown-it) and other open source projects. **Settings › About › Open-source licenses** lists all of them.

The themes and theme editor are adapted from [T3 Code](https://github.com/pingdotgg/t3code) by T3 Tools Inc., under its [MIT license](./assets/third-party/T3-Code-LICENSE.txt).
