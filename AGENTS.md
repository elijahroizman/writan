# Notes for AI agents

- Follow [CONTRIBUTING.md](CONTRIBUTING.md) for pull requests and the checks to run first.
- Before writing any UI, find the existing component for it, starting in `src/components/ui.tsx`, and use that. Never approximate one with new markup or CSS. See **Interface** in [CONTRIBUTING.md](CONTRIBUTING.md#pull-requests).
- Nightlies are maintainer-requested only.
- Measure performance work in the app, before and after, on a normal-sized file, and include peak memory. A win on a huge file doesn't count if a normal file gets slower or heavier.
- If no scenario in `tests/stress/perf/bench.mjs` measures what you changed, add one and list it in `scripts/perf-compare.mjs`. CI compares every ready pull request with main, and only the maintainer merges past a failure.
- Open pull requests as drafts. Mark one ready when the work and review are finished, or earlier if you suspect a slowdown: that starts the performance check, and every push after it is measured again.
- "Full send" here also means: have Sol review big changes and features with the `sol-loop` skill before merging, but not small fixes. Merge once `ci` is green, even if the branch is behind main. Rebase only for a conflict, or when main changed the same source code.
- Where these rules and a skill disagree, follow these rules.
- Don't guess how long a job on another computer or in a VM takes with a long `sleep`. `node scripts/wait.mjs -- '<command that succeeds once it's done>'` returns within about a second of it finishing. Give `--while '<command that succeeds while it runs>'` too, so a job that crashed doesn't use up the whole wait.
- Give every cache a size limit, and free a document's entries when it closes.
- Ask before dropping support for an OS or browser version.
- Never let your testing reach PostHog: it counts as real users. Builds you make yourself send nothing, but released and nightly builds do.
  - On a VM or other throwaway machine, point `us.i.posthog.com` at `0.0.0.0` and at `::` in its hosts file before the first launch, one line each: with only the first, it's still reached over IPv6. Don't rely on the welcome screen's switch: it's on the last page and saves only when you finish, and the first events go 30 seconds after launch, or sooner if the app is hidden or quits.
  - Anywhere else, check that **Settings › General › Help make Writan better** is off before you test, and leave it off. Turning it back on makes a new ID, which counts as another user.
  - In the web build, turn the same switch off on the page that asks for your name, before you continue.
