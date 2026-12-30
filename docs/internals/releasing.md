# Releases and signing

## Two channels

| | Stable | Nightly |
| --- | --- | --- |
| What it is | A tested release, tagged `vX.Y.Z` | A build of `main`, made at night if the app changed, or when the maintainer asks |
| Workflow | `.github/workflows/release.yml` | `.github/workflows/nightly.yml` |
| Mac and Windows feed | `latest.json` on GitHub's latest release | `latest.json` on the pre-release tagged `nightly` |
| Linux | Writan's APT, dnf and pacman repositories | Packages on the nightly's own pre-release |

Both use `.github/workflows/build.yml`, the same app ID and the same signing keys, so a copy switches channel in place. The updater only installs a version newer than the running one. Someone who goes from nightly to stable stays on their nightly until a newer stable release is out. The nightly channel only offers nightlies: after 1.2.0 it waits for the first 1.3.0 nightly.

## Cut a stable release

**Before you start**

1. Check that `ci` has finished on `main`. The release takes the built engine from its cache, and otherwise builds it again.
2. If `src-tauri`'s dependencies changed since the **Release cache** workflow last ran, run that workflow and let it finish.
3. Open files that Writan saved in Word, PowerPoint and Excel. The [validator](testing.md#microsofts-validator) misses some things that make Office offer a repair.

**The release pull request**

4. Title it `chore(release): 1.2.0`.
5. Set the version in `package.json`, `package-lock.json` (two places), `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and `src-tauri/Cargo.lock`. `node scripts/check-pins.mjs` fails if they differ.
6. Add a section to the top of [CHANGELOG.md](../../CHANGELOG.md), headed `## 1.2.0 — 2027-01-15`. The workflow looks for `## `, the version and a space, and stops without them. See [release notes](#release-notes).
7. Merge it.

**Tag and publish**

8. Check that `ci` is green on the merge commit itself. The workflow doesn't check. Then tag that commit and push the tag:

   ```sh
   git fetch origin
   git tag v1.2.0 <merge commit>
   git push origin v1.2.0
   ```

   The tag has to match the version in `src-tauri/tauri.conf.json`. The workflow releases that version, whatever the tag says.
9. Follow the run with `gh run list --workflow release.yml` and `gh run watch <id>`. It makes a draft release, builds every platform and the web build, uploads `latest.json`, makes the release public, and then updates the Linux repositories.
10. Check that the feed has the new version:

    ```sh
    curl -sL https://github.com/elijahroizman/writan/releases/latest/download/latest.json | jq .version
    ```

### If a release fails

- **Rerun the failed jobs**, within 7 days. After that, the Linux packages and shared files they need are gone.
- **Never publish the draft by hand.** Installed Mac and Windows copies read `latest.json` from the latest release. A release without that file stops updates for all of them, and the workflow refuses to touch a release that's already public.
- **If the code has to change**, find out whether anyone can already have this version. The desktop release and the Linux repositories publish separately, and the **Linux repositories** job can fail after APT is out but before dnf and pacman. Look at the release itself, and at the packages on the `apt`, `rpm/packages` and `arch/…` pre-releases. If any of them has this version, release the fix as the next patch version. Only if none does, delete the draft and the tag, and tag the fixed commit.
- **The web build** publishes to `writan.pages.dev` before the desktop builds are done. The release waits for it, because links to shared documents open there.

## Cut a nightly

A scheduled agent makes one each night if the app changed. Otherwise, only make one when the maintainer asks.

1. If a nightly is already being made (`gh run list --workflow nightly.yml --limit 3`), wait until it's done, or its changes end up in your notes too.
2. In a worktree nobody else is using, go to `main` as it is on GitHub, with its tags:

   ```sh
   git fetch origin main --tags
   git switch --detach origin/main
   ```

3. See what changed since the last nightly:

   ```sh
   export STABLE_RELEASES="$(gh api --paginate 'repos/elijahroizman/writan/releases?per_page=100' \
     --jq '.[] | select((.draft | not) and (.prerelease | not)) | .tag_name')"
   node scripts/nightly.mjs changes
   ```

   If it says nothing in the app has changed, stop. There's no nightly to make.
4. Check that `ci` passed on that commit. If it's still running, wait for it. If it failed, stop and say what failed.
5. Write [the highlights](#nightly-highlights) in a file outside the repository, and read the whole text once with `node scripts/nightly.mjs notes <file>`. It refuses highlights that are too many or too long.
6. Start it for the commit you read and checked, and find its run. It can take a few seconds to be listed. When none for your commit shows within a minute, `main` had moved on already:

   ```sh
   commit="$(git rev-parse HEAD)"
   gh workflow run nightly.yml --ref main -F notes=@<file> -f commit="$commit"
   gh run list --workflow nightly.yml --commit "$commit" --limit 1
   ```

   The run stops before it builds if `main` has moved on, or if another nightly already has these changes. If `main` moved on, start again from step 1, at most three times.
7. Follow that run to its end by its id. If a build job fails, rerun the failed jobs once: `gh run rerun <id> --failed`. If it fails again, stop and say which job and why. The nightly stays a draft until every platform's files are on it, so nobody gets half of one. Don't publish or edit the draft by hand.

`-f publish=false` only builds, and also works on another branch.

### Nightly highlights

Write for someone who uses Writan and wants to know in ten seconds what's worth trying:

```md
- **PDF tables that stay tables.** Converting a PDF to Word now keeps each table's rows, columns, lines and shading.
- **Slide animations.** Add, reorder and play them, including motion paths.
```

- **One to six,** the most useful first. Fewer is fine: a night with one good change gets one line.
- **One feature each.** Ten commits about shapes are one highlight about shapes. Protecting sheets and number formats are two features, even though both are in Excel. A name like "More control in Excel" is a sign that you joined several.
- **More than six features?** Pick the six most useful and leave the rest out, even good ones. Never join features to fit them in: the link has every change.
- **Leave out** small fixes, refactors, tests, docs, and anything only agents or developers would notice. The script counts the fixes and links to every change.
- **Say what people can do,** in plain words, at most 35 for each. No pull request numbers, and no "various improvements".
- **Check that it's still true.** A later commit may have taken a feature out again, or put it behind a switch in Settings. Look in the code when a title isn't clear.
- **No highlights at all** is right when there were only small fixes. Leave out `-F notes`, and the notes have just the count and the link.

The newest 10 nightlies are kept. Publishing one deletes the older ones and any drafts left by failed runs.

What the workflow relies on:

- A draft has no git tag, so a failed nightly's changes show up in the next one's notes.
- `latest.json` is uploaded last and marks a nightly as finished. `scripts/hide-unfinished-nightly.sh` makes one that went public without it a draft again.
- Linux packages are renamed before they're signed, because the app checks the file name in the signature.

## Release notes

For a stable release, write for someone on Stable who never saw the nightlies:

1. A line that counts the changes since the last stable release.
2. A bullet with a bold label for each change people will notice most.
3. `### Plus N more improvements.`, with no list under it.
4. A link that compares the two tags.

The section becomes the GitHub release's text and shows in the app's update panel.

## Nightly versions

After stable 1.0.0 or a 1.0.1 hotfix, a nightly is `1.1.0-nightly.202611280930`: the next minor version, with the UTC time. It sorts after the release before it and before 1.1.0. The time is one number because SemVer forbids leading zeros. Only published releases count, so a failing 1.1.0 build doesn't push nightlies on to 1.2.0.

Each Linux package manager sorts pre-releases its own way:

| Package | Version of that nightly | Why |
| --- | --- | --- |
| .deb | `1.1.0~nightly.202611280930` | dpkg reads what follows a hyphen as a revision, which sorts after 1.1.0. A tilde sorts before. |
| .rpm | Version `1.1.0`, release `0.nightly.202611280930` | rpm forbids the hyphen. Release `0.…` sorts before the stable release's `1`. |
| Arch | `1.1.0nightly.202611280930` | pacman sorts a tilde after 1.1.0, but a letter right after the number before it. |

People see `v1.1.0-nightly-2026-11-28-0930` in tags and file names. `scripts/nightly.mjs`, `src/lib/versions.ts` and `src-tauri/src/update.rs` each turn that back into the version, and still read the older `v1.0.1-nightly.<time>` tags. Change all three together. `node scripts/nightly.mjs names` shows the names without building.

## Feeds

- `scripts/update-feed.sh` writes `latest.json` once, after all builds. The build jobs don't, because two that finish together would overwrite each other's entries.
- It lists Apple silicon and Intel Macs separately. The universal app of 0.11 to 0.15 finds its own build that way.
- `scripts/promote-feed.sh` points the nightly feed at a nightly only when it's newer, so rerunning an old run can't take it back. It refuses stable releases.
- The updater plugin's own `check()` reads only the stable feed. The app uses `check_update` in `src-tauri/src/update.rs`.

## Build caches

A run for a tag can only read caches saved on `main`. `.github/workflows/release-cache.yml` builds the Rust dependencies there. Its matrix, toolchain and cache steps have to match `build.yml`, or every release builds from nothing.

## Signing keys and secrets

All are GitHub Actions secrets. None is in the repository. Keep offline copies of the updater key and the APT key.

| Secret | What it's for | If it's lost |
| --- | --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Mac and Windows updates, and nightly .deb and .rpm files | Installed copies refuse new versions. Everyone reinstalls by hand once. |
| `APT_SIGNING_KEY` | The APT, dnf and pacman repositories, and Arch packages | Linux copies refuse updates. Ship a new key in packages that people install by hand. |
| `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD` | Signing the Mac app | Make a new Developer ID certificate. |
| `APPLE_API_KEY`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER` | Notarizing the Mac app | Make a new App Store Connect key. |
| `CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID` | Publishing the web build | Make a new token. Without it, neither channel can release. |

The updater's public key is `plugins.updater.pubkey` in `src-tauri/tauri.conf.json`. The Linux key is in `src-tauri/linux/`, as `writan-archive-keyring.gpg` and `RPM-GPG-KEY-writan`. Windows builds aren't code-signed, so SmartScreen warns on first run.

## Linux repositories

The repositories are assets of pre-releases tagged `apt`, `rpm/packages`, `rpm/repodata`, `arch/x86_64` and `arch/aarch64`. They're pre-releases so that GitHub never treats one as the latest release. Don't delete or rename them: every installed Linux copy points there.

- Packages go up first, then the index, then its signature. The version before stays, for people whose index is a step behind.
- Installing a package adds the repository. A repository someone commented out or turned off has to stay off after an upgrade.
- A nightly sorts before its stable release, so system updates would replace it. Its package holds those back: an APT preferences file, `excludepkgs` in the dnf repository file, or a `Usage` without `Upgrade` in `pacman.conf`. A stable package lifts it.
- Tauri makes no Arch package, so `scripts/arch-package.sh` repacks the .deb.
- The Update button on Arch runs `src-tauri/linux/pacman-update` as root, without a password on Omarchy. It has to stay safe for any arguments: it takes a version, never a URL, and checks the file against Writan's key alone.
- It installs with `pacman -U`, because `pacman -Sy` without `-u` causes partial upgrades.

`scripts/check-linux-packages.sh` tests installing and upgrading in an Arch container, and `scripts/check-linux-nightly.sh` that system updates leave a nightly alone on Debian, Fedora and Arch.

## Names that can't change

Writan was called Workspace until 0.10.0. Changing any of these cuts off existing copies or their data:

- **App ID `com.eliroizman.workspace`, the updater key and the `workspace.*` storage keys.** They tie an installed copy to its settings, its files and its updates.
- **APT `Origin` and `Label`, which stay `Workspace`.** With a new value, `apt-get update` stops until the person accepts it, and the Update button can't.
- **The empty `workspace` .deb**, published beside each release, and the package fields that replace `workspace`. Copies from before 0.10.0 upgrade through them.
- **`/usr/bin/workspace`**, which the updater from 0.9 uses to restart the app.
- **The Windows file classes (ProgIDs).** Windows ties a person's choice of default app to them.
- **The upgrade from `Workspace.exe`** in `src-tauri/windows/hooks.nsh`. It installs into the old folder and removes the old entries, never the data.

On a Mac, an update replaces the app where it is, so an old copy keeps the file name `Workspace.app`. Code that needs the app's path has to ask for it.
