<p align="center">
  <img src="./assets/app-icon.svg" width="80" height="80" alt="Writan logo" />
</p>

<h1 align="center">Writan</h1>

<p align="center">One app for all your documents.</p>

<p align="center">
  <a href="https://github.com/elijahroizman/writan/releases/latest"><strong>Download</strong></a> ·
  <a href="./docs/user/README.md">Docs</a> ·
  <a href="./CHANGELOG.md">Changelog</a> ·
  <a href="https://github.com/elijahroizman/writan/issues">Issues</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./.github/readme/report-dark.webp" />
    <img src="./.github/readme/report-light.webp" width="100%" alt="A design report open in Writan, with a picture of a library at dusk. An AI agent is editing it too: its named caret is at the end of a sentence it has just added." />
  </picture>
</p>

Writan opens and edits Word, PowerPoint, Excel, PDF, Markdown, LaTeX, text and image files. Work on them by yourself, with other people, or with your AI agents.

It runs on macOS, Windows and Linux.

## What you get

- **One window.** Every file opens as a tab, whatever type it is.
- **Office compatible.** Documents, slides and workbooks save in their original format. Anything Writan can't edit stays in the file.
- **Agents in the document.** Claude Code, Codex, Antigravity, Grok Build, Hermes Agent, Pi and other MCP agents edit the file you have open. You can watch them work, and undo only their changes.
- **Live collaboration.** Share a six-digit code, and people can join from the app or a browser.
- **PDF editing.** Sign, fill in forms, rearrange pages, or convert to Word.
- **Local files.** Everything is saved on your computer. No account needed.
- **Small.** The installer is about 25 MB.
- **Open source.** MIT licensed.

## Install

### Desktop app

[Download Writan](https://github.com/elijahroizman/writan/releases/latest) for macOS, Windows or Linux.

| Platform | File |
| --- | --- |
| macOS 13.3+ | `aarch64.dmg` (Apple silicon) or `x64.dmg` (Intel) |
| Windows 10 and 11 | `x64-setup.exe` |
| Debian, Ubuntu | `.deb` |
| Fedora | `.rpm` |
| Arch Linux | `.pkg.tar.zst` |

You can also install it on Linux with one command:

```bash
curl -fsSL https://raw.githubusercontent.com/elijahroizman/writan/main/install.sh | sh
```

The Windows app isn't code signed yet. If you see a warning, click **More info**, then **Run anyway**.

### Command line

```bash
writan .              # open a folder
writan report.docx    # open a file
```

The `writan` command is included on Windows and Linux. On macOS, install it from **Settings › General › Command line**.

### Agents

1. Install an agent and sign in to it.
2. Open **Settings › AI agents** in Writan and click **Connect**.
3. Open a document and ask the agent to work on it.

For an agent that isn't listed, copy the MCP address from the same page.

## Why Writan?

Document editors have barely changed in the last ten years. Editing with other people usually means moving your files to a cloud service. Using AI usually means copying text in and out of a chat, or a crappy sidebar that nobody asked for.

Writan does both in the document itself, and the file stays on your computer.

## Documentation

- [Install](./docs/user/install.md)
- [AI agents](./docs/user/ai-agents.md)
- [Sharing](./docs/user/sharing.md)
- [Keyboard shortcuts](./docs/user/keyboard-shortcuts.md)
- [Limitations](./docs/user/limitations.md)
- [Privacy and usage data](./PRIVACY.md)
- [FAQ](./docs/user/faq.md)

[All docs](./docs/user/README.md) has the full list.

## Contributing

Small, focused fixes are the most likely to be merged. For anything large, open an issue first.

- [Report a bug or suggest an idea](https://github.com/elijahroizman/writan/issues/new/choose)
- [Report a security problem](./SECURITY.md)
- [Contributing guide](./CONTRIBUTING.md)
- [Build from source](./docs/internals/development.md)

## License

[MIT](./LICENSE)

The themes and theme editor are adapted from [T3 Code](https://github.com/pingdotgg/t3code) ([license](./assets/third-party/T3-Code-LICENSE.txt)). Other open source projects used in Writan are listed in **Settings › About › Open-source licenses**.
