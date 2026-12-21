# Notes for AI agents

- Follow [CONTRIBUTING.md](CONTRIBUTING.md) for pull requests and the checks to run first.
- Nightlies are maintainer-requested only.
- Measure performance work in the app, before and after, on a normal-sized file, and include peak memory. A win on a huge file doesn't count if a normal file gets slower or heavier.
- If no scenario in `tests/stress/perf/bench.mjs` measures what you changed, add one and list it in `scripts/perf-compare.mjs`. CI compares every pull request with main, and only the maintainer merges past a failure.
- Give every cache a size limit, and free a document's entries when it closes.
- Ask before dropping support for an OS or browser version.
