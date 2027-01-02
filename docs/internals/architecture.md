# Architecture

Writan is a [Tauri](https://tauri.app) app: a Rust process that owns files and connections, and one web page that owns the documents. The page runs in the system's web view (WebKit on macOS and Linux, WebView2 on Windows), so anything it does has to work in all of them.

```
 page (src/)                                       app (src-tauri/)
 ┌──────────────────────────────────────┐          ┌───────────────────────────┐
 │ components, state      React, Zustand│          │ files, version history    │
 │ editors                one per kind  │ commands │ relay, sharing, MCP server│
 │ engine                 host glue     │◀────────▶│ other computers, SSH      │
 │   └ WebAssembly        crates/       │          │ updates, menus, system OCR│
 └──────────────────────────────────────┘          └───────────────────────────┘
```

## Who owns what

- **The app (`src-tauri/`)** reads and writes files, keeps versions, and holds every connection. The page's content security policy blocks sockets to other machines, so sharing goes through Rust. `src-tauri/server` is what the app shares with the helper it puts on a server.
- **The page (`src/`)** has the interface and the open documents. `src/lib/platform.ts` is its only way to the system, with a browser fallback for each call so `npm run dev` works without Tauri.
- **Editors (`src/editors/`)** load the first time a document of their kind opens. What a startup downloads and what memory a document keeps are measured on every pull request.
- **The Office engine (`crates/`)** reads, lays out, edits and saves Word, PowerPoint and Excel files, compiled to one WebAssembly module per format. It has no platform code and doesn't know about the page. PDFs use PDFium instead, in a worker.
- **Workers (`worker/`)** are the two Cloudflare services: the directory of join codes, and rendering reports.

## Rules that hold everywhere

- **A document has one owner, the engine.** The interface sends it commands and draws what it returns. Don't keep a second copy of document state in React.
- **Every edit is a step.** Undo, sharing, crash recovery and agents' edits all replay the same steps. A change made any other way works on your screen and is lost in the other three.
- **Markup Writan doesn't understand stays in the file.** What's read keeps its original markup, and only what changed is written again. See [the office compiler](office-compiler.md).
- **Other people's files come first.** A file Writan saves has to open in Office without a repair, and in Writan versions people still have.
- **A shared document works between copies that edit the same way.** Changing what a step does can shut out people on another version. See [one engine for everyone](collaboration.md#one-engine-for-everyone).
- **The same change reaches the app, the web build and agents.** `src/web/` is the browser version for guests, and `src/collab/agents/` is what agents can do.

## Words used in the code

| Word | Meaning |
| --- | --- |
| Kind | What a tab holds: `docx`, `pptx`, `xlsx`, `pdf`, `markdown` and so on (`src/lib/kinds.ts`). |
| Engine | The Rust crates for Office files, or the module built from them for one format. |
| View | The engine's open document: its model, selection, layout and undo history. |
| Layer | What one format adds to the shared engine: `office-word`, `office-slides`, `office-sheets`. |
| Origin | The markup something was read from, kept so it can be written back. |
| Step | One change to a document that can be undone, sent and replayed. |
| Copy, replica | One person's or agent's version of a shared document. All of them apply the same steps in the same order. |
| Relay | What puts everyone's changes in order. It runs in the host's app and never reads them. |
| Host, guest | Who shares a document, and who joins it. |
| Helper | `writan-server`, which Writan puts on a server to open files there over SSH. |
| Base | The saved version that crash recovery's logged steps go on top of. |

## Where to look

- **Controls:** `src/components/ui.tsx` is the design system. `src/state/settings.ts` says which inspector blocks each editor has, and which start hidden. With the tabs from **Settings › Labs**, the Office editors have the blocks in `TABBED_BLOCKS`, drawn by each one's `TabbedInspector.tsx`.
- **Menus and questions:** `PopoverMenu` in `src/components/ui.tsx` and `showDialog` in `src/lib/dialogs.ts` show the system's own (`src-tauri/src/popup.rs`, `message_box.rs`), and draw them only where there's none: in a browser, in the browser tests, and for questions on Windows, whose own box stays white in dark mode. A dialog with something to fill in uses `src/components/Dialog.tsx`.
- **Commands and keys:** `src/state/shortcuts.ts` lists every one. On a Mac, an app-wide shortcut also needs its item in the native menu (`src-tauri/src/menu.rs`), or it does nothing.
- **Anything that asks an AI provider:** `askModel` in `src/state/provider.ts` for an answer, and `src/collab/agents/ask.ts` for an agent in the document. Both end in `src-tauri/src/agent_launch.rs`, the only code that runs a provider's command. It has each provider's model, to update when a new one comes out, and says how that stays within their terms. A job Writan has trained a model for uses that one instead.
- **What agents can do:** the tools are in `src/collab/agents/`, and the instructions they get are `INSTRUCTIONS` in `src-tauri/server/src/mcp.rs`.
- **Anything that gives a document, or a picture of the window, to an agent or a provider** has to leave out the ones in `src/state/keptOut.ts`, also when one is added there while it runs. Agents' tools get that from `documents()` and `runTool`, and pictures from `withoutKeptOut`.
- **Names the system knows Writan by**, for the app and for Writan Dev: `src-tauri/src/identity.rs`.
