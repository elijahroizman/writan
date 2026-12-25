# Releases and signing

## Channels

Writan has two update channels. Each copy follows one, chosen in Settings › Updates and kept in localStorage as `workspace.updateChannel` (`stable` or `nightly`). A nightly build follows nightly until someone picks a channel; every other build follows stable.

- **Stable** is the tested releases, from 1.0 on. Tags are `vX.Y.Z`, each with a CHANGELOG.md section. The Mac and Windows feed is `releases/latest/download/latest.json`. Linux copies update from the APT, dnf and pacman repositories.
- **Nightly** is a build of `main`, made whenever something new lands. Each one is a GitHub pre-release tagged like `v1.1.0-nightly-2026-11-28-0930` (below). The Mac and Windows feed is `releases/download/nightly/latest.json`, an asset of the pre-release tagged `nightly`. Linux copies install the packages attached to the nightly's pre-release. Nightlies never go into the stable feed or the APT, dnf and pacman repositories.

Both channels build with the same workflow (`.github/workflows/build.yml`), app ID and signing keys, so a copy switches channel in place. The updater only installs a version newer than the running one. Moving from stable to nightly installs the newest nightly at the next check, which the switch starts. Moving from nightly to stable leaves the nightly in place until a stable release newer than it comes out.

## Version scheme

A stable release is `X.Y.Z`. A nightly is `<major>.<minor + 1>.0-nightly.<YYYYMMDDHHMM>` (UTC) after the latest published, non-draft stable release—so it sorts after that stable release and any hotfix (`1.0.1`), and before the next minor (`1.1.0`). The timestamp is one number because SemVer forbids leading zeros in numeric identifiers; drafts don't count so a failing release build doesn't jump nightlies past it. See `scripts/nightly.mjs` (`node scripts/nightly.mjs version` does a dry run from git tags).

That SemVer version goes into `tauri.conf.json`, `latest.json`, and the packages. Human-facing names (`scripts/nightly.mjs names`) use one UTC date/time format:

| Where | Nightly 1.1.0-nightly.202611280930 |
| --- | --- |
| Tag | `v1.1.0-nightly-2026-11-28-0930` |
| Release title | `Writan Nightly v1.1.0 2026-11-28 09:30 UTC` |
| In the app | `Nightly v1.1.0 2026-11-28 09:30 UTC`, after "Writan " in the update panel's heading (`displayVersion` in `src/lib/versions.ts`) |
| Files | `Writan_1.1.0-nightly-2026-11-28-0930_x64.dmg`, `…_aarch64.dmg`, and signed `…_x64-setup.exe`, `…_arm64-setup.exe`, `…_amd64.deb`, `…_arm64.deb`, `…_x86_64.rpm`, `…_aarch64.rpm`, `…_x86_64.pkg.tar.zst`, `…_aarch64.pkg.tar.zst`, each with its `.sig`. Mac update bundles keep `Writan_aarch64.app.tar.gz` and `Writan_x64.app.tar.gz`, each with its `.sig`. |

Tags spell the time `0930` because git tags forbid spaces and colons; `scripts/nightly.mjs`, `src/lib/versions.ts`, and `src-tauri/src/update.rs` map both this and the older `v1.0.1-nightly.<stamp>` format back to SemVer.

Linux packages can't all hold that version, and dpkg, rpm and pacman each sort pre-releases their own way. Each nightly package gets a version its package manager sorts between the two stable releases:

| Package | Field | Nightly 1.1.0-nightly.202611280930 | Why |
| --- | --- | --- | --- |
| .deb | Version | `1.1.0~nightly.202611280930` | dpkg reads the last hyphen as the start of the Debian revision, so `1.1.0-nightly.…` would sort after 1.1.0. A tilde sorts before anything, so `1.1.0~…` is older than 1.1.0. `scripts/debian-repack.sh` makes the change. |
| .rpm | Version, Release | `1.1.0`, `0.nightly.202611280930` | rpm forbids a hyphen in Version and would sort `1.1.0.nightly` after 1.1.0. Release `0.nightly.…` sorts before the stable release's `1`. The Linux jobs build the binary and .deb with `tauri build --bundles deb`, then package the same binary with `tauri bundle --bundles rpm` and a config that sets the version and `bundle.linux.rpm.release`. |
| Arch | pkgver | `1.1.0nightly.202611280930` | pacman forbids a hyphen and, unlike dpkg and rpm, sorts `1.1.0~x` after 1.1.0. A letter straight after the last number sorts before the release (`1.0rc < 1.0`). `scripts/arch-package.sh` drops the separator. |

Each of them sorts after 1.0.0 and a 1.0.1 hotfix, since the minor version is higher, and before 1.1.0. These orderings were checked against dpkg, the rpmvercmp and pacman vercmp sources, and `scripts/check-linux-packages.sh` checks the deb and pacman ones on every packaging change. So a Linux nightly upgrades the stable release before it, and the next minor release from the repository upgrades the nightly. A hotfix of the release before doesn't: a copy on a 1.1.0 nightly stays on it until 1.1.0. The app on a nightly still reports the SemVer version.

## Cutting a stable release

1. Open a release PR titled `chore(release): 1.0.0` that adds the version's section to the top of [CHANGELOG.md](../../CHANGELOG.md), headed `## 1.0.0 — 2026-12-01`, and bumps the version in `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json` (and `package-lock.json`, `src-tauri/Cargo.lock`). The release workflow copies that section into the GitHub release, and the app's update panel shows it. A version without a section isn't released. The section follows T3 Code's release notes: a line counting the changes since the previous stable release, a bold-labelled one-line bullet for each of the five to seven changes people will notice most, then `### Plus N more improvements.` with no list under it, and a link comparing the two tags. Write it for someone on Stable, who never saw the nightlies in between.
2. If a downloaded plugin's version in `plugins/<id>/plugin.json` changed, check that its `plugin-<id>-<version>` pre-release exists. The Plugins workflow makes it when the change reaches `main`; if it didn't run, push the tag.
3. Merge the PR, then push a tag like `v1.0.0` on the merge commit.

The **Release** workflow (`.github/workflows/release.yml`) builds all platforms into a draft release, publishes `latest.json` (`scripts/update-feed.sh`), promotes it to the nightly feed if newer (`scripts/promote-feed.sh`), and refreshes the APT/dnf/pacman repos. If a build or feed upload fails, rerun the failed jobs; **do not publish the draft by hand.** Build jobs don't write `latest.json` themselves because the Mac and Windows jobs finish together and `tauri-action` could overwrite one; listing `darwin-aarch64` and `darwin-x86_64` separately also lets the universal 0.11–0.15 app update to its native architecture.

## Cutting a nightly

Run the **Nightly** workflow (`.github/workflows/nightly.yml`) on `main`:

```
gh workflow run nightly.yml --ref main
```

The maintainer can add `-f notes='…'` to put a paragraph above the highlights. Agents never pass it or edit a nightly's title or notes. Add `-f publish=false` to build without publishing (a build-only run can use another branch).

See `.github/workflows/nightly.yml` and `scripts/nightly.mjs` (`scripts/check-nightly.mjs` tests note generation) for the pipeline. Key invariants:

- A draft pre-release holds no git tag, so a failed run leaves the next nightly counting PRs from the same base. A stable hotfix doesn't reset the count.
- A nightly goes public only once every platform's files are on it, with its `latest.json` uploaded last. A nightly that went public before that, from outside the workflow, goes back to a draft, without its tag, when the publish job runs or when the run fails (`scripts/hide-unfinished-nightly.sh`).
- Linux `.deb`/`.rpm` files are renamed to the nightly label before signing with the updater key because the app checks the signed filename; Arch packages are signed with `APT_SIGNING_KEY`.
- On Linux, nightly upgrades verify `.deb`/`.rpm` against the updater key (with a root-side SHA-256 check in `package_upgrade` in `src-tauri/src/update.rs`) and Arch packages with `gpgv` against Writan's keyring (`src-tauri/linux/pacman-update`, the root helper the Arch package installs) rather than `pacman -U <URL>`, so `RemoteFileSigLevel=Optional` or unrelated trusted keys can't weaken verification. Nightly upgrades work even when Writan's repo is disabled.

## PR titles

PR titles are checked by `.github/workflows/pr-checks.yml`. PRs are squash-merged with the PR title as the commit title, and a `feat` summary becomes a nightly highlight—write it for someone using Writan.

## Feeds

| Feed | URL | Written by |
| --- | --- | --- |
| Stable | `https://github.com/elijahroizman/writan/releases/latest/download/latest.json` | Release |
| Nightly | `https://github.com/elijahroizman/writan/releases/download/nightly/latest.json` | Nightly, and Release when the stable release is newer |

Both workflows update the nightly feed via `scripts/promote-feed.sh` inside the shared `writan-update-feed` concurrency group (`cancel-in-progress: false`), preventing a slower nightly from overwriting a newer stable release.

Because the updater plugin's JS `check()` only reads `plugins.updater.endpoints` in `tauri.conf.json`, the app checks via `check_update` in `src-tauri/src/update.rs`. The feed and GitHub's releases list can briefly name different versions while a release is publishing; `remember` in `src/lib/updater.ts` pairs notes and links to the feed's version.

## Build caches

Because tag runs only read caches saved on `main`, `.github/workflows/release-cache.yml` warms `build.yml`'s caches on `main` (keep its matrix, toolchain, and cache steps in sync with `build.yml`). The document engine and the license list come from `ci.yml`'s run on `main` instead: `build.yml` gets both once, on Linux, for every platform. Before tagging, let `ci.yml` finish on `main`, or the release builds the engine itself, which takes a few minutes longer. Run the Release cache workflow by hand if `main` changed `src-tauri`'s dependencies since its last run.

## The Arch package

Tauri has no pacman bundle, so both Linux jobs repack the `.deb` with `scripts/arch-package.sh` (dropping the APT keyring and `/usr/bin/workspace`, adding Writan's pacman keyring, and managing `[writan]` in `/etc/pacman.conf` while respecting commented-out sections).

## The pacman repository

Per-architecture repos live on the `arch/x86_64` and `arch/aarch64` pre-releases; `scripts/pacman-repo.sh` builds `writan.db` on Ubuntu without pacman. The Update button installs via `pacman -U` (`src-tauri/linux/pacman-update`, run through pkexec with its own polkit action, which on Omarchy needs no password) rather than `pacman -Sy writan` because `-Sy` without `-u` causes partial upgrades. Binaries are built on Ubuntu 22.04 and tested in an Arch container (`scripts/check-linux-packages.sh`), not on a real Arch install.

## Signing keys

All of these are Actions secrets. None is in the repository.

| Secret | Signs | Public half | If it's lost |
| --- | --- | --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Mac and Windows update bundles, plugin archives, and the nightly .deb and .rpm packages | `plugins.updater.pubkey` in `src-tauri/tauri.conf.json` | Installed copies can't verify new versions or plugins. Everyone reinstalls by hand once. |
| `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD` | The Mac app (Developer ID Application) | Apple | Make a new certificate in the Apple Developer account. |
| `APPLE_API_KEY`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER` | Notarizing the app and the `.dmg` | Apple | Make a new App Store Connect API key. |
| `APT_SIGNING_KEY` | The APT repository's `InRelease` and `Release.gpg`, the dnf repository's `repomd.xml.asc`, and the Arch packages in the pacman repository and on each nightly (GPG, RSA 4096) | `src-tauri/linux/writan-archive-keyring.gpg` (installed by the .deb) and its armored copy `src-tauri/linux/RPM-GPG-KEY-writan` (installed by the .rpm) | apt and dnf refuse updates. Ship a new key in a .deb and .rpm that people install by hand. |

Keep an offline copy of the updater and APT private keys. Windows builds aren't code-signed, so SmartScreen warns on first run.

## The APT repository

It's a flat repository in the assets of the release tagged `apt` (a pre-release, so the updater and the app's "latest release" never pick it): the newest Writan `.deb` for amd64 and for arm64, an empty transitional `workspace` `.deb` at the same version, the previous copy of each, `Packages`, `Packages.gz`, `Release`, `Release.gpg` and `InRelease`. The .deb's `postinst` (`src-tauri/linux/postinst`) writes `/etc/apt/sources.list.d/writan.list` pointing at `https://github.com/elijahroizman/writan/releases/download/apt/`, signed-by the keyring the package installs. On upgrade it moves an existing `workspace.list` to that path. `postrm` removes both names when the package is removed.

To rebuild the repository by hand, run the "Publish the APT repository" step's commands with the key imported into a temporary `GNUPGHOME`.

## Rename to Writan (0.10.0)

The display name is Writan and the repo is `elijahroizman/writan`. **Keep `com.eliroizman.workspace`, the updater signing key, `workspace.*` storage keys, and plugin tags/protocol**—they identify existing installations and data (the macOS bundle ID and signing stay until there is a separate Apple Developer account).

In CLI 2.12.3, `productName` names the macOS `.app`, NSIS install directory and registry keys, installer artifacts, Linux package and `.desktop` file. `mainBinaryName` overrides the Cargo executable name when the CLI builds/bundles. The Cargo package is `writan`, and `mainBinaryName` is `writan` as well, producing `writan.exe`, `Contents/MacOS/writan` and `/usr/bin/writan`. See the [configuration definitions](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.3/crates/tauri-utils/src/config.rs), [CLI settings](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.3/crates/tauri-cli/src/interface/rust.rs) and [NSIS template](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.3/crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi).

Mac releases build `Writan.app`, `Writan_aarch64.app.tar.gz` and `Writan_<version>_aarch64.dmg` for Apple silicon, and `Writan_x64.app.tar.gz` and `Writan_<version>_x64.dmg` for Intel (0.11 to 0.15 built one universal app, `Writan_<version>_universal.dmg`; 0.10.10 and earlier were Apple silicon only). The [updater](https://github.com/tauri-apps/plugins-workspace/blob/updater-v2.14.0/plugins/updater/src/updater.rs) derives the destination from the running executable's enclosing `.app`, strips the archive's first path component, and replaces that destination. It does not compare the bundle filename with `productName`. An installed `/Applications/Workspace.app` therefore receives the new Writan contents at its existing path, preserving app data and defaults through the unchanged bundle ID. Its disk filename stays `Workspace.app`; a fresh installation is `Writan.app`. Relaunch uses the installed bundle path, not a hard-coded name.

Windows releases build `Writan_<version>_x64-setup.exe` and `Writan_<version>_arm64-setup.exe`. A fresh current-user install goes into `%LOCALAPPDATA%\Writan`. Before installing over 0.9.x, `hooks.nsh` reads `HKCU\Software\eliroizman\Workspace`, reuses its saved directory, including custom locations, and resets NSIS's output directory. The passive `/UPDATE` path waits for both `Workspace.exe` and `writan.exe` in that directory, then terminates either by full path if needed. After copying the new binary and uninstaller, it deletes the old executable, shortcuts and uninstall record. Only Writan's uninstall entry and shortcuts remain. No old uninstaller runs and no app-data directory is deleted. Subsequent updates find Writan's normal registry record. Default Apps uses `Software\Writan\Capabilities`, RegisteredApplications value `Writan`, and `registeredAppUser=Writan`; the existing extension ProgIDs stay unchanged so Windows' hashed UserChoice entries still work. Compile-check the hooks as described in [development.md](development.md#windows-installer-hooks). A real Windows 0.9.x-to-0.10.0 update still needs release QA.

Linux packages are named `writan`. Tauri has no separate package-name field, so `tauri.linux.conf.json` no longer overrides `productName`. Linux uses the app name Writan. The deb `Package` and rpm `Name` are the kebab-case of that name, so both are `writan`. Artifact filenames keep `productName`'s capitalization, the same way the Mac disk image does: `Writan_<version>_amd64.deb` and `Writan-<version>-1.x86_64.rpm`. The desktop file is `Writan.desktop`. Its `Exec` and `Icon`, and the hicolor icons (`writan.png`), come from `mainBinaryName`. The real executable is `/usr/bin/writan`. `/usr/bin/workspace` is a wrapper script that executes it. [Tauri caches the original executable path](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.3/crates/tauri/src/process.rs), so the 0.9.x updater needs that wrapper when it relaunches after installing the new package. The [deb](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.3/crates/tauri-bundler/src/bundle/linux/debian.rs), [rpm](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.3/crates/tauri-bundler/src/bundle/linux/rpm.rs) and [desktop](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.3/crates/tauri-bundler/src/bundle/linux/freedesktop/mod.rs) implementations derive the package, artifact and desktop-file names from `productName`.

The deb declares `Provides: workspace` and `Replaces: workspace`. Tauri's deb config has no Breaks field. The release workflow (`scripts/debian-repack.sh`) inserts `Breaks: workspace (<< <version>)` into the built deb and uploads that file over the release asset. It also builds an empty transitional deb named `workspace`, `Architecture: all`, `Depends: writan`, `Section: oldlibs`, at the same version, and publishes it in the APT repository beside the real deb. `apt upgrade` upgrades the installed `workspace` package to that empty package, and the dependency installs `writan`. The break matches only older versions, so the transitional package at this version still installs beside `writan`. `Conflicts` is left unset, because a conflict with every package named `workspace` would reject that empty package. `apt upgrade` and Software Updater install the new dependency. The Update button shipped before the rename runs `apt-get install --only-upgrade workspace`, which installs dependencies of the package it upgrades. A later Update button runs `apt-get install writan`.

The rpm declares `Obsoletes: workspace` and `Provides: workspace`. `dnf upgrade` replaces the installed `workspace` package with `writan`. The Update button shipped before the rename runs `dnf --repo=workspace upgrade workspace`. dnf includes obsoletes in an upgrade by default. There is no transitional rpm, because `Obsoletes` would remove an empty package of the same name in the same transaction. A later Update button runs `dnf --repo=writan upgrade writan` after `postinst` has moved the repo file.

APT `Origin` and `Label` stay `Workspace`. The Update button shipped before the rename runs `apt-get update` without `--allow-releaseinfo-change`, and a new Origin or Label makes that update stop until the change is accepted. The files on disk do change. `postinst` writes `/etc/apt/sources.list.d/writan.list`, and the package installs `/usr/share/keyrings/writan-archive-keyring.gpg`. `rpm-postinst` writes `/etc/yum.repos.d/writan.repo` with the section id `writan` and the key `/etc/pki/rpm-gpg/RPM-GPG-KEY-writan`. The key material is the existing `APT_SIGNING_KEY`. Upgrade moves `workspace.list` and `workspace.repo` to those names and rewrites the key path, the dnf section id, and a GitHub address that still says `elijahroizman/workspace`. A commented-out deb line, or `enabled=0`, stays as it was. Removing Writan deletes the new files and the old names. The release workflow keeps the previous real package and the previous transitional deb, including a `Workspace_*` artifact from before the rename, and deletes older copies.

On macOS, Settings installs `/usr/local/bin/writan` and removes an old `/usr/local/bin/workspace` only if it is our marked script or a link into this app's bundle. An unrelated command is left alone. Existing shell integrations should switch to `writan` after installing the new command.
