# Notes for AI agents

- One idea per pull request, such as splitting the Office engine into one WASM file per format, polishing the UI redesign, or caching CI builds. Keep unrelated changes out.
- Only Opus, Fable, Sonnet, Sol, Astra, Muse Wonder Full, SWE, and plain Neon may open pull requests (others hand off to the maintainer).
- **PR format:** Use a Conventional Commits title (`type(scope): summary`), fill every section of `.github/pull_request_template.md` with plain bullets (before/after 2x screenshots or `No visible change.`, commands run in backticks under Evidence, and real limitations or `None known.`), end the description with `Created with <model> in <harness>.` (full public model name), and end each commit with a `Co-Authored-By:` trailer.
- Before finishing, run `npm run test:repo` (and relevant build/test checks for what you changed).
- Nightlies are maintainer-requested only; never pass `-f notes` or edit nightly release notes.
- **Performance changes.** Measure normal use before and after: open, edit, scroll, save and export a normal-sized file, and record peak memory. A win on a huge file doesn't count if a normal file gets slower or heavier. Add a worker, thread, parallel pool, cache or second code path only when those numbers show it helps. Give every cache a size limit and free it when its document closes. Ship only code the app reaches, and take numbers from the app, not from a test that calls the code directly. For the Cloudflare Workers, count requests, alarms and storage per action. Ask before dropping support for an OS or browser version.
- CI's `Performance against main` job fails when a pull request makes the app slower or heavier than main. Only the maintainer adds the `perf-ok` label that accepts it.
