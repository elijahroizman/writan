# Stress tests

Tests that try to lose data first, then malformed files, then how documents look. [Testing](../../docs/internals/testing.md) says how to run them and which changes need which.

| Folder | What's in it |
| --- | --- |
| `ui/`, `native/` | Browser tests, run by `npm run test:browser`. `native/` also has [checks to do by hand](native/README.md). |
| `samples/` | [Small files](samples/README.md), most made for one bug |
| `gen/` | Scripts that make larger sets. `hostile.py` makes the malformed files. |
| `corpus/` | [Real published documents](corpus/README.md), downloaded and checked by hash |
| `harness/` | A Rust program that opens, edits and saves many files outside the app |
| `perf/` | The files and scenarios of the performance comparison |
| `convert/` | `score.py` compares converted files with the originals, both drawn by LibreOffice |

Commit only small files, under `samples/`. Make large ones when needed, or list their address and hash in `corpus/manifest.tsv`.

## The Rust harness

Build it with `cargo build --release --manifest-path tests/stress/harness/Cargo.toml`. `run-drive.sh` runs it over a list of files, one process each, and `fuzz-loop.sh` runs the fuzzer and keeps the inputs that hang or crash it. Both limit memory to 8 GB a process.

## What the browser tests don't cover

- The Dock and logging out on a Mac, locked files and file associations on Windows, and more than one screen.
- Installers, upgrades, and the real update feeds and repositories.
- Real cloud sync.
- A disk that's really full. A unit test covers a write that stops halfway. The tests on a real full disk are ignored by default because they mount a file system.

A document that opens without an error can still look wrong. Compare it with the original before you call it a pass.

If you copy the sources from a computer whose clock is behind, build with `npm run engine`. The other builds compare file times, and would keep an old engine.
