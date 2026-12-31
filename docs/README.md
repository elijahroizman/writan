# Writan docs

## Using Writan

The [user guide](user/README.md) has a short start and a page for everything Writan does. New here? [Install it](user/install.md), or read the [FAQ](user/faq.md).

## Working on Writan

Start with [CONTRIBUTING.md](../CONTRIBUTING.md) and [development](internals/development.md). AI agents follow [AGENTS.md](../AGENTS.md), which says which of these to read before changing what.

These pages hold decisions, constraints and traps the code can't show. They don't describe features or retell the code, and most changes don't need one: see [the rules for docs](../AGENTS.md#documentation).

- [Architecture](internals/architecture.md): the parts, the rules that hold everywhere, and the words used in the code
- [Development](internals/development.md): setup, building, and trying a branch as an app
- [Testing](internals/testing.md): what to run for which change, and measuring performance
- [Releasing](internals/releasing.md): stable releases, nightlies and signing

### Office files

- [The office compiler](internals/office-compiler.md): reading and saving files without losing anything
- [The office engine](internals/office-engine.md): layout, drawing and editing that every format shares
- [Word](internals/word-engine.md), [PowerPoint](internals/slides-engine.md) and [Excel](internals/sheets-engine.md): what's particular to each

### PDF

- [PDFs and text recognition](internals/pdf-and-ocr.md)
- [PDF to Word](internals/pdf-to-word.md)

### Sharing, agents and other computers

- [How copies stay the same](internals/collaboration.md)
- [Codes and connections](internals/collaboration-connections.md)
- [Handing a shared document over](internals/handing-over.md)
- [Going on without whoever has it](internals/going-on.md)
- [Two versions of one session](internals/two-histories.md)
- [The browser version](internals/web.md)
- [Files on a server](internals/servers.md) and [on other computers](internals/remote-files.md)

### Services and system parts

- [Usage analytics](internals/analytics.md) and [rendering reports](internals/render-reports.md)
- [The layout check](internals/layout-check.md)
- [Right-click menus in file managers](internals/file-manager-menus.md)
