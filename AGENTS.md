# Notes for AI agents

- One goal per pull request. Keep unrelated changes out.
- Only Opus, Fable, Sonnet, Sol, Astra, Muse Wonder Full, SWE, and plain Neon may open pull requests (others hand off to the maintainer).
- **PR format:** Use a Conventional Commits title (`type(scope): summary`), fill every section of `.github/pull_request_template.md` with plain bullets (before/after 2x screenshots or `No visible change.`, commands run in backticks under Evidence, and real limitations or `None known.`), end the description with `Created with <model> in <harness>.` (full public model name), and end each commit with a `Co-Authored-By:` trailer.
- Before finishing, run `npm run test:repo` (and relevant build/test checks for what you changed).
- Nightlies are maintainer-requested only; never pass `-f notes` or edit nightly release notes.
