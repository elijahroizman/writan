# Notes for AI agents

- Follow [CONTRIBUTING.md](CONTRIBUTING.md) for pull requests and the checks to run first.
- Nightlies are maintainer-requested only.
- Measure performance work in the app, before and after, on a normal-sized file, and include peak memory. A win on a huge file doesn't count if a normal file gets slower or heavier.
- If no scenario in `tests/stress/perf/bench.mjs` measures what you changed, add one and list it in `scripts/perf-compare.mjs`. CI compares every ready pull request with main, and only the maintainer merges past a failure.
- Open pull requests as drafts. Mark one ready when the work and review are finished, or earlier if you suspect a slowdown: that starts the performance check, and every push after it is measured again.
- "Full send" here also means: have Sol review big changes and features with the `sol-loop` skill before merging, but not small fixes. Merge once `ci` is green, even if the branch is behind main. Rebase only for a conflict, or when main changed the same source code.
- Where these rules and a skill disagree, follow these rules.
- Give every cache a size limit, and free a document's entries when it closes.
- Ask before dropping support for an OS or browser version.
- When you test a released or nightly build, turn off **Help make Writan better** on the welcome screen within 30 seconds of the first launch, so your testing doesn't show up in PostHog. If there's no welcome screen, it's in **Settings › General**. Builds you make yourself send nothing.
