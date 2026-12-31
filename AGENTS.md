# Notes for AI agents

Writan is a fast, local app for Office files, PDFs and Markdown, with live sharing and AI agents built in. When two good things conflict, the earlier one here wins:

1. **Nobody loses work.** Saving, crash recovery, undo and sharing come before any feature.
2. **Files survive.** What Writan saves opens in Office without a repair, and what it doesn't understand stays in the file.
3. **It's fast and small,** on a normal file on a normal computer.
4. **It explains itself.** The fewest words and controls that do the job.

The goal is to open and edit any Office file, not to copy every Office feature. Old or rare ones, such as macros and SmartArt, only have to show and survive.

## How to work here

These are the things agents have got wrong most often.

- **Do all of what was asked, and only that.** Don't hand back leftovers from "fix it all". Don't add features, settings or rules nobody asked for, and don't remove something because it looks unused before checking who wants it.
- **Don't ask twice.** Once you've been told to do something, do it, merge included if that was part of it. Ask only about a choice the maintainer hasn't made. "Stop", "hold" and "no more agents" stay in force until they're lifted.
- **Answer the question first,** in a sentence or two of plain words. Then say what's done, what's left and what you need, if anything.
- **Say "done", "fixed" or "passed" only for what you checked,** and how. A wrong "done" costs more than "not checked yet". When a check fails, name it and say whether it fails on main too.
- **Kill only processes you started, and delete only files you made.** Other agents share the computer. Installing a browser for Playwright can remove the one another checkout uses.
- **Never rewrite `main` on GitHub.** Undo a merge with a pull request that reverts it.
- **Bugs you find along the way:** don't fix them in the same change. Put them on the issue you're working from, not only in chat.

## Before you change something

Read the page for the area. They hold what the code can't show, and most were written after something broke.

| Area | Read |
| --- | --- |
| Anything, the first time | [Architecture](docs/internals/architecture.md) |
| Reading or saving Office files | [Office compiler](docs/internals/office-compiler.md) |
| Layout, drawing, editing, code that loads on demand | [Office engine](docs/internals/office-engine.md), then [Word](docs/internals/word-engine.md), [PowerPoint](docs/internals/slides-engine.md) or [Excel](docs/internals/sheets-engine.md) |
| Any edit that can happen while sharing | [Collaboration](docs/internals/collaboration.md) |
| Codes, connections, guests, the browser version | [Connections](docs/internals/collaboration-connections.md), [handing over](docs/internals/handing-over.md), [going on without someone](docs/internals/going-on.md), [two versions of one session](docs/internals/two-histories.md), [web](docs/internals/web.md) |
| Files on servers and other computers | [Servers](docs/internals/servers.md), [remote files](docs/internals/remote-files.md) |
| PDFs, text recognition, PDF to Word | [PDF and OCR](docs/internals/pdf-and-ocr.md), [PDF to Word](docs/internals/pdf-to-word.md) |
| What to test, and how to measure speed | [Testing](docs/internals/testing.md) |
| Versions, installers, updates | [Releasing](docs/internals/releasing.md) |
| Anything Writan sends over the internet | [Analytics](docs/internals/analytics.md), and update [PRIVACY.md](PRIVACY.md) in the same change |

## Interface

- Before writing any UI, find the existing component for it, starting in `src/components/ui.tsx`, and use that. Never approximate one with new markup or CSS. See **Interface** in [CONTRIBUTING.md](CONTRIBUTING.md#pull-requests).
- If a control needs a sentence to explain it, change its name instead. Menus and the inspector show what most people need, and the rest starts hidden or in the command palette.
- Look at what you made in the running app before you show it, in light and dark and in a small window. Check for clipped text and uneven spacing.

## Performance

- Measure in the app, before and after, on a normal-sized file, and include peak memory. A win on a huge file doesn't count if a normal file gets slower or heavier.
- If no scenario in `tests/stress/perf/bench.mjs` measures what you changed, add one and list it in `scripts/perf-compare.mjs`. CI compares every ready pull request that changes the app with main, and only the maintainer merges past a failure.
- Give every cache a size limit, and free a document's entries when it closes.
- Ask before dropping support for an OS or browser version.

## Pull requests and review

- Follow [CONTRIBUTING.md](CONTRIBUTING.md). Open pull requests as drafts, and mark one ready yourself when the work and review are finished, or earlier if you suspect a slowdown. That starts the performance check, and every push after it is measured again.
- Always end the description with who wrote it and who reviewed it, for example: `Written by Claude Opus 5.6 in Claude Code. Reviewed by GPT-6.2 Sol in Codex.` Leave out the second sentence only if no model reviewed it.
- A review only counts if it comes from a separate thread or subagent that wrote none of the change. It can be the same model as yours, but reading over your own work isn't a review, so don't credit it as one.
- Get big changes and features reviewed before merging, but not small fixes. When you've been told to merge, do it once `ci` is green, even if the branch is behind main. Rebase only for a conflict, or when main changed the same source code.
- Judge each review finding yourself, and decline trivia with a reason. After three rounds, stop and say what's still open. If the reviewer you were told to use isn't available, say so once instead of waiting or swapping in another.
- Don't start a nightly unasked. When it's your job, follow [Cut a nightly](docs/internals/releasing.md#cut-a-nightly).
- Never name a skill you used, whether in a pull request, a commit, an issue, a comment or the docs. Skills are part of one person's setup, and other people and agents may not have them. Say what you did instead.
- Where these rules and a skill disagree, follow these rules.

## Testing

- **Never let your testing reach PostHog: it counts as real users.** Builds you make yourself send nothing, but released and nightly builds do.
  - On a VM or other throwaway machine, point `us.i.posthog.com` at `0.0.0.0` and at `::` in its hosts file before the first launch, one line each: with only the first, it's still reached over IPv6. The welcome screen's switch saves too late.
  - Do the same before the first launch of a released or nightly build that has never run on the computer: outside Europe it sends from the start.
  - Anywhere else, check that **Settings › General › Help make Writan better** is off before you test, and leave it off. Turning it back on makes a new ID, which counts as another user.
  - In the web build, turn the same switch off on the page that asks for your name, before you continue.
- Don't guess how long a job on another computer or in a VM takes with a long `sleep`. `node scripts/wait.mjs -- '<command that succeeds once it's done>'` returns within about a second of it finishing. Give `--while '<command that succeeds while it runs>'` too, so a job that crashed doesn't use up the whole wait.

## Documentation

- **A change people notice updates its page in `docs/user/` in the same pull request.** So does one that makes a page wrong. Check what you write against the code, not against the old text.
- **User pages** say what something does, how to start and what isn't obvious, for someone who wants to get something done. No history, no implementation, no list of every button. A limit goes under **Limits** on the page of its feature, and in [limitations.md](docs/user/limitations.md) only if it would change someone's mind about using Writan.
- **Internal pages** hold decisions with their reasons, constraints that span components, and traps. If reading the code answers it, leave it out. Most changes don't need one. A reason that belongs to one place goes in a comment there.
- **Rewrite or delete what's changed.** Don't add a paragraph about the new behavior under the old one, or a summary of your pull request. Plans and research notes don't go in the repo.
- One topic per page. `npm run test:repo` fails for a page that isn't in its index, a paragraph over 120 words, or a dead link.
- Something agents keep getting wrong should become a check. Add a rule here only when a check can't do it.
