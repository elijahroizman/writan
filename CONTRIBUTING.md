# Contributing

Pull requests from outside the project are welcome. Opening one doesn't mean it will be merged, so for a large change, open an issue first and ask whether it fits.

## Bugs and ideas

Report bugs and suggest features in [GitHub issues](https://github.com/elijahroizman/writan/issues). For a bug, say which version of Writan and which system you're on, and attach the file that shows it if you can share it.

## One goal per pull request

Each pull request has one goal: a fix, a feature or a cleanup. Several changes that serve that goal can go in together. Supporting more image types, for example, can draw EMF and WMF in documents, convert HEIC when it's inserted and let the viewer open more formats, all in one pull request. If you find an unrelated bug on the way, open a separate pull request or an issue for it. A pull request that mixes unrelated changes is hard to review and hard to revert, and it gets sent back to be split. If one title can't name the goal, it should be two.

## Pull request titles

Titles follow [Conventional Commits](https://www.conventionalcommits.org), as T3 Code's do: `type(scope): summary`. The type is one of `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `build`, `ci`, `chore`, `revert` or `style`. The scope is optional. It has only lowercase letters, digits and hyphens, and starts with a letter or digit, such as `excel` or `pdf-export`. A `!` before the colon marks a breaking change. One space follows the colon, then the summary, which can't be blank. For example:

- `fix(excel): keep column widths when a sheet is renamed`
- `perf(collaboration): send each picture once`
- `docs: explain release channels`

The **PR title** check in CI fails until the title matches.

## Pull request descriptions

A reviewer should understand a pull request in a minute or two, so keep each description simple. The [template](.github/pull_request_template.md) has these four sections:

- **What changed.** A few plain bullets on what someone using Writan or working on it will notice, and why if it isn't obvious. Skip the implementation detail the diff already shows.
- **Screenshots.** Before and after pictures of anything you can see, cropped to the part that changed and taken at 2x. The easiest way is to drag them into the description box on GitHub, which uploads them. If you can push to this repository, `scripts/pr-screenshots.sh before.png after.png` uploads them to its `pr-screenshots` branch instead and prints the Markdown to paste. It needs git and push access, and its links point at the commit that added the pictures, so they never change. From a fork, set `PR_SCREENSHOTS_REMOTE` to your fork's remote to upload there. If nothing visible changed, write "No visible change."
- **Evidence.** How you know it works: the commands you ran and what they printed, the tests you added, the files you opened and what you clicked.
- **Known limitations.** What the change doesn't do yet, what you couldn't test, such as Windows or a real update, and anything a reviewer should look at closely. Write "None known." only after you've looked.

If a model made the change, end the description with its public name and the harness it ran in, such as `Created with Claude Opus 5.5 in Claude Code.` Name every model that wrote part of it. If you wrote the change yourself, leave the line out.

## Before you open a pull request

- `npm run typecheck` passes after building the engine with `npm run engine` or `npm run build`. It runs [tsc-rs](https://github.com/pingdotgg/ts-rust), not Microsoft's `tsc`.
- `npm run build` passes.
- If you changed Rust code, `cargo check` passes in `src-tauri`.
- Keyboard shortcuts and labels work on both macOS and Windows. Use `shortcut()` from `src/lib/platform.ts` for any shortcut you show in the UI, and don't hard-code ⌘ or ⌥.

[Development](docs/internals/development.md) explains how to set up, run the app and run the browser tests that CI runs.

## Who opens pull requests

A model on [AGENTS.md](AGENTS.md#which-models-may-open-a-pull-request)'s list opens a pull request and waits until a different model has reviewed it. A model can't review its own pull request. Don't merge until the review is done and its comments have been addressed.

A model that isn't on that list doesn't open a pull request. It hands its work to the maintainer, who decides what happens to it.

## Releases

Stable releases are built from version tags. A nightly build of `main` starts with `gh workflow run nightly.yml --ref main`. [Releases and signing](docs/internals/releasing.md) has the steps.
