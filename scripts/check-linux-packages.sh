#!/usr/bin/env bash
# Checks the Arch package and the pacman repository the release workflow publishes, on a real
# pacman in Arch's own container image (ghcr.io/archlinux/archlinux; needs Docker), with two
# made-up releases of Writan:
#
# - installing the package adds the [writan] repository to pacman.conf and the signing key to
#   pacman's keyring (scripts/arch-package.sh's .INSTALL);
# - pacman reads the database scripts/pacman-repo.sh writes and upgrades Writan from it, checking
#   the signatures on the database and the package;
# - the package installs the Update button's root helper (desktop/services/linux/pacman-update) and its
#   polkit action. The helper installs a stable release or a nightly signed with Writan's key, and
#   refuses one with no signature, a signature of another file, or a signature from another key
#   pacman trusts, on a pacman.conf that lets pacman install unsigned files. It refuses a version
#   that isn't newer, and anything that isn't a version;
# - on Omarchy, the install adds the polkit rule that lets the active session update without a
#   password, and the helper works through Omarchy's guard against direct `pacman -Syu` and after
#   Omarchy writes pacman.conf anew without Writan's section, which the update puts back;
# - the aarch64 package carries the same helper, polkit action and Omarchy rule as the x86_64 one;
# - in a second container, a real polkitd lets the person at the machine run the helper without a
#   password with the rule in place, and asks everyone else, and everyone without it (plain Arch).
#   scripts/fake-logind.c stands in for logind's sessions, which a container hasn't got;
# - removing Writan takes its lines out of pacman.conf and leaves the rest as it was;
# - a nightly's package (arch-package.sh turns 0.11.0~nightly.<stamp> into 0.11.0nightly.<stamp>),
#   under the name the nightly workflow publishes it with, upgrades the stable release before it,
#   and the next minor release after it upgrades the nightly.
#
# The packages and the repository are signed with a throwaway key, which the container also trusts.
# The dependencies are skipped (-dd): they're the real Arch packages, not what's under test. The
# helper runs pacman as it's written, so a stand-in package provides them for it.
#
# Then it runs scripts/check-debian-repack.py.
#
# Usage: scripts/check-linux-packages.sh
set -euo pipefail

scripts="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

fake_deb() {
  local version="$1" arch="${2:-amd64}" root="$work/deb-$1-${2:-amd64}"
  mkdir -p "$root/DEBIAN" "$root/usr/bin" "$root/usr/share/applications" "$root/usr/share/keyrings"
  cat > "$root/DEBIAN/control" <<CONTROL
Package: writan
Version: $version
Architecture: $arch
Maintainer: Writan <writan@example.com>
Description: Writan test package
CONTROL
  printf '#!/bin/sh\necho %s\n' "$version" > "$root/usr/bin/writan"
  chmod 755 "$root/usr/bin/writan"
  printf '#!/bin/sh\nexec writan "$@"\n' > "$root/usr/bin/workspace"
  printf '[Desktop Entry]\nName=Writan\nExec=writan\nType=Application\n' > "$root/usr/share/applications/Writan.desktop"
  : > "$root/usr/share/keyrings/writan-archive-keyring.gpg"
  dpkg-deb --root-owner-group -b "$root" "$work/Writan_${version}_${arch}.deb" > /dev/null
}
fake_deb 0.10.11
fake_deb 0.10.12
# The nightly after 0.10.12, a pre-release of the next minor version, as scripts/debian-repack.sh
# leaves it, and that release.
fake_deb 0.11.0~nightly.202611280930
fake_deb 0.11.0

old="$("$scripts/arch-package.sh" "$work/Writan_0.10.11_amd64.deb" "$work/old")"
repo="$work/repo"
new="$("$scripts/arch-package.sh" "$work/Writan_0.10.12_amd64.deb" "$repo")"
for f in usr/share/pacman/keyrings/writan.gpg usr/lib/writan/pacman-update usr/share/polkit-1/actions/com.eliroizman.writan.update.policy; do
  tar --zstd -tf "$new" | grep -x "$f" > /dev/null
done
# The ARM package (Arch Linux ARM, Omarchy on Apple silicon) carries the same helper, policy and
# install script, with the Omarchy rule, as the x86_64 one.
fake_deb 0.10.12 arm64
arm="$("$scripts/arch-package.sh" "$work/Writan_0.10.12_arm64.deb" "$work/arm")"
if [ "$(basename "$arm")" != writan-0.10.12-1-aarch64.pkg.tar.zst ] || ! tar --zstd -xOf "$arm" .PKGINFO | grep -qx 'arch = aarch64'; then
  echo "the ARM package is $(basename "$arm"), not an aarch64 one" >&2
  exit 1
fi
for f in .INSTALL usr/lib/writan/pacman-update usr/share/polkit-1/actions/com.eliroizman.writan.update.policy usr/share/pacman/keyrings/writan.gpg; do
  if ! cmp -s <(tar --zstd -xOf "$arm" "$f") <(tar --zstd -xOf "$new" "$f"); then
    echo "the aarch64 package's $f differs from the x86_64 one's" >&2
    exit 1
  fi
done
[ "$(tar --zstd -tvf "$arm" usr/lib/writan/pacman-update | cut -c1-10)" = -rwxr-xr-x ]
tar --zstd -xOf "$arm" .INSTALL | grep -q 'action.id == "com.eliroizman.writan.update" && subject.local && subject.active'
echo "the aarch64 package has the update helper, its polkit action and the Omarchy rule"
nightly="$("$scripts/arch-package.sh" "$work/Writan_0.11.0~nightly.202611280930_amd64.deb" "$work/nightly")"
stable="$("$scripts/arch-package.sh" "$work/Writan_0.11.0_amd64.deb" "$work/stable")"
if [ "$(basename "$nightly")" != writan-0.11.0nightly.202611280930-1-x86_64.pkg.tar.zst ]; then
  echo "the nightly's Arch package is $(basename "$nightly")" >&2
  exit 1
fi
# The nightly workflow publishes it under the nightly's name, which the app downloads
# (nightly_package_url in desktop/services/src/update.rs).
mv "$nightly" "$work/nightly/Writan_0.11.0-nightly-2026-11-28-0930_x86_64.pkg.tar.zst"
nightly="$work/nightly/Writan_0.11.0-nightly-2026-11-28-0930_x86_64.pkg.tar.zst"
if tar --zstd -tf "$new" | grep -Eq '^usr/(bin/workspace|share/keyrings/)'; then
  echo "the Arch package kept the APT keyring or the workspace wrapper" >&2
  exit 1
fi

export GNUPGHOME="$work/gnupg"
mkdir -m 700 "$GNUPGHOME"
gpg --batch --quiet --passphrase '' --quick-gen-key 'Writan test <test@example.com>' rsa2048 sign never
gpg --batch --armor --export test@example.com > "$work/test-key.asc"
fingerprint="$(gpg --batch --with-colons --list-keys | awk -F: '$1 == "fpr" { print $10; exit }')"
sign() { gpg --batch --local-user test@example.com --detach-sign "$@"; }
sign -o "$new.sig" "$new"
# The older release, signed, for the helper to refuse to go back to.
mkdir "$work/oldrepo"
cp "$old" "$work/oldrepo/"
sign -o "$work/oldrepo/$(basename "$old").sig" "$old"
sign -o "$nightly.sig" "$nightly"
db="$("$scripts/pacman-repo.sh" "$repo")"
sign -o "$db.sig" "$db"
# Copies of the new package: with no signature, with a signature that belongs to another file,
# and signed by a key pacman trusts that isn't Writan's.
mkdir "$work/unsigned" "$work/bad" "$work/stranger"
cp "$new" "$work/unsigned/"
cp "$new" "$work/bad/"
sign -o "$work/bad/$(basename "$new").sig" "$old"
gpg --batch --quiet --passphrase '' --quick-gen-key 'Someone else <other@example.com>' rsa2048 sign never
gpg --batch --armor --export other@example.com > "$work/other-key.asc"
other_fingerprint="$(gpg --batch --with-colons --list-keys other@example.com | awk -F: '$1 == "fpr" { print $10; exit }')"
cp "$new" "$work/stranger/"
gpg --batch --local-user other@example.com --detach-sign -o "$work/stranger/$(basename "$new").sig" "$new"
gpgconf --kill gpg-agent 2> /dev/null || true

# Provides Writan's dependencies, so the helper's `pacman -U` needn't skip them.
deps="$work/deps-root"
mkdir -p "$deps" "$work/deps"
cat > "$deps/.PKGINFO" <<'PKGINFO'
pkgname = writan-test-deps
pkgbase = writan-test-deps
pkgver = 1-1
pkgdesc = Stands in for Writan's dependencies
builddate = 0
size = 0
arch = any
provides = libxkbcommon-x11
provides = libxcb
provides = fontconfig
provides = vulkan-icd-loader
provides = openssl
provides = xdotool
PKGINFO
(cd "$deps" && tar --owner=0 --group=0 --numeric-owner -cf - .PKGINFO | zstd -q -f -o "$work/deps/writan-test-deps-1-1-any.pkg.tar.zst")

chmod -R a+rX "$work"
docker run --rm \
  -v "$work:/work:ro" \
  -e OLD="/work/old/$(basename "$old")" \
  -e NEW="$(basename "$new")" \
  -e FINGERPRINT="$fingerprint" \
  -e OTHER_FINGERPRINT="$other_fingerprint" \
  -e NIGHTLY="/work/nightly/$(basename "$nightly")" \
  -e STABLE="/work/stable/$(basename "$stable")" \
  ghcr.io/archlinux/archlinux:latest bash -euo pipefail -c '
    pacman-key --init > /dev/null 2>&1
    # The container has no sync databases for core and extra; their warnings are noise here.
    pacman() { command pacman "$@" 2> >(grep -v "^warning: database file for" >&2); }
    # Containers have no Landlock, which pacman 7 sandboxes downloads with.
    grep -q "^DisableSandbox" /etc/pacman.conf || sed -i "/^\[options\]/a DisableSandbox" /etc/pacman.conf
    # pacman alone would install an unsigned file at these levels; the update command must not.
    sed -i "/^[#[:space:]]*\(Local\|Remote\)FileSigLevel/d" /etc/pacman.conf
    sed -i "/^\[options\]/a LocalFileSigLevel = Optional\nRemoteFileSigLevel = Optional" /etc/pacman.conf
    cp /etc/pacman.conf /tmp/pacman.conf.before

    pacman -U --noconfirm -dd "$OLD" > /dev/null
    grep -qx "\[writan\]" /etc/pacman.conf
    grep -qx "SigLevel = Required" /etc/pacman.conf
    grep -qx "Server = https://github.com/elijahroizman/writan/releases/download/arch/\$arch" /etc/pacman.conf
    [ "$(grep -c "^\[writan\]" /etc/pacman.conf)" = 1 ]
    pacman-key --list-keys B7CEFA4542D27FD8F333C19631DA0E6C8EFB89F5 > /dev/null
    pacman -Qqo /usr/bin/writan | grep -qx writan
    echo "install adds the repository and the key"

    pacman-key --add /work/test-key.asc > /dev/null 2>&1
    pacman-key --lsign-key "$FINGERPRINT" > /dev/null 2>&1
    pacman-key --add /work/other-key.asc > /dev/null 2>&1
    pacman-key --lsign-key "$OTHER_FINGERPRINT" > /dev/null 2>&1

    # The package'\''s update helper, as pkexec runs it, with its repository, release downloads
    # and key pointed at this test'\''s.
    [ "$(stat -c %U:%a /usr/lib/writan/pacman-update)" = root:755 ]
    grep -q "<annotate key=\"org.freedesktop.policykit.exec.path\">/usr/lib/writan/pacman-update</annotate>" /usr/share/polkit-1/actions/com.eliroizman.writan.update.policy
    [ ! -e /etc/polkit-1/rules.d/49-writan-update.rules ]
    pacman -U --noconfirm /work/deps/writan-test-deps-1-1-any.pkg.tar.zst > /dev/null
    # $1 is the repository: a directory with an x86_64 directory of packages in it.
    helper() {
      sed -e "s|^REPO=.*|REPO=file://$1|" -e "s|^DOWNLOADS=.*|DOWNLOADS=file:///tmp/downloads|" \
        -e "s|^KEYRING=.*|KEYRING=/work/test-key.asc|" /usr/lib/writan/pacman-update > /tmp/pacman-update
      chmod 755 /tmp/pacman-update
    }
    repo_of() { mkdir -p "/tmp/repos/$1"; ln -sfn "$2" "/tmp/repos/$1/x86_64"; helper "/tmp/repos/$1"; }
    for case in unsigned bad stranger; do
      repo_of "$case" "/work/$case"
      if /tmp/pacman-update stable 0.10.12 > "/tmp/$case.log" 2>&1; then
        cat "/tmp/$case.log" >&2
        echo "the update helper installed a package with the $case signature" >&2
        exit 1
      fi
      [ "$(writan)" = 0.10.11 ]
    done
    grep -q "Couldn.t download the update or its signature" /tmp/unsigned.log
    grep -q "doesn.t match Writan.s key" /tmp/bad.log
    grep -q "doesn.t match Writan.s key" /tmp/stranger.log
    repo_of good /work/repo
    for arg in "stable 0.10.12; touch /tmp/owned" "stable file:///work/repo" "stable ../0.10.12" "stable" "nightly 0.10.12" "upgrade 0.10.12"; do
      # shellcheck disable=SC2086
      if /tmp/pacman-update $arg > /dev/null 2>&1 || /tmp/pacman-update "${arg%% *}" "${arg#* }" > /dev/null 2>&1; then
        echo "the update helper took: $arg" >&2
        exit 1
      fi
    done
    [ ! -e /tmp/owned ]
    [ "$(writan)" = 0.10.11 ]
    /tmp/pacman-update stable 0.10.12 > /dev/null
    [ "$(writan)" = 0.10.12 ]
    [ "$(grep -c "^\[writan\]" /etc/pacman.conf)" = 1 ]
    if /tmp/pacman-update stable 0.10.12 > /tmp/same.log 2>&1; then
      echo "the update helper installed the same version again" >&2
      exit 1
    fi
    grep -q "already as new" /tmp/same.log
    repo_of old /work/oldrepo
    if /tmp/pacman-update stable 0.10.11 > /tmp/older.log 2>&1; then
      echo "the update helper went back to an older signed release" >&2
      exit 1
    fi
    grep -q "already as new" /tmp/older.log
    [ "$(writan)" = 0.10.12 ]
    echo "the update helper installs a newer signed package and refuses no signature, a bad one, another key'\''s, an older version and anything that isn'\''t a version"

    # pacman has no tilde rule: the nightly has to sort before the release it leads up to.
    # A hotfix of the release before (0.10.13) comes before the nightly too.
    [ "$(vercmp 0.11.0nightly.202611280930-1 0.11.0-1)" = -1 ]
    [ "$(vercmp 0.11.0nightly.202611280930-1 0.10.12-1)" = 1 ]
    [ "$(vercmp 0.11.0nightly.202611280930-1 0.10.13-1)" = 1 ]
    [ "$(vercmp 0.11.0nightly.202611280930-1 0.11.0nightly.202611281200-1)" = -1 ]
    # The nightly through the helper, from its pre-release.
    mkdir -p /tmp/downloads/v0.11.0-nightly-2026-11-28-0930
    ln -sf "$NIGHTLY" "$NIGHTLY.sig" /tmp/downloads/v0.11.0-nightly-2026-11-28-0930/
    /tmp/pacman-update nightly 0.11.0-nightly-2026-11-28-0930 > /tmp/nightly.log 2>&1
    pacman -Q writan | grep -qx "writan 0.11.0nightly.202611280930-1"
    pacman -U --noconfirm -dd "$STABLE" > /tmp/stable.log 2>&1
    if grep -qi downgrad /tmp/nightly.log /tmp/stable.log; then
      cat /tmp/nightly.log /tmp/stable.log >&2
      echo "pacman took a nightly or the release after it as a downgrade" >&2
      exit 1
    fi
    [ "$(writan)" = 0.11.0 ]
    echo "a nightly upgrades the release before it, and the next release upgrades the nightly"

    pacman -U --noconfirm -dd "$OLD" > /dev/null
    sed -i "s|^Server = https://github.com/elijahroizman/writan/releases/download/arch/\$arch\$|Server = file:///work/repo|" /etc/pacman.conf
    pacman -Sy --noconfirm -dd writan > /dev/null
    [ "$(writan)" = 0.10.12 ]
    pacman -Si writan | grep -q "^Version *: 0.10.12-1"
    echo "pacman upgrades Writan from the signed repository database"

    sed -i "s|^Server = file:///work/repo\$|Server = https://github.com/elijahroizman/writan/releases/download/arch/\$arch|" /etc/pacman.conf
    # What the comment above the section says to do: a # before its three lines.
    sed -i "/^\[writan\]\$/,/^Server = /s|^|#|" /etc/pacman.conf
    pacman -U --noconfirm -dd "$OLD" > /dev/null
    [ "$(grep -c "\[writan\]" /etc/pacman.conf)" = 1 ]
    grep -qx "#\[writan\]" /etc/pacman.conf
    echo "a commented-out repository stays off"

    # A mirror of its own in place of the GitHub one goes too.
    sed -i "s|^#Server = https://github.com/elijahroizman/writan/releases/download/arch/\$arch\$|#Server = https://mirror.example.com/writan/\$arch|" /etc/pacman.conf
    grep -qx "#Server = https://mirror.example.com/writan/\$arch" /etc/pacman.conf
    pacman -R --noconfirm writan > /dev/null
    if [ "$(sha256sum < /tmp/pacman.conf.before)" != "$(sha256sum < /etc/pacman.conf)" ]; then
      tail -n 8 /etc/pacman.conf >&2
      echo "removing Writan left pacman.conf changed" >&2
      exit 1
    fi
    echo "removal restores pacman.conf"

    # Omarchy: its repository in pacman.conf, and its guard, which stops a pacman -Syu that
    # doesn'\''t come from `omarchy update` (copies of Omarchy'\''s 00-omarchy-update-guard.hook and
    # omarchy-update-pacman-guard, cut to the part that decides).
    printf "\n[omarchy]\nServer = file:///nonexistent/\$arch\n" >> /etc/pacman.conf
    cp /etc/pacman.conf /tmp/pacman.conf.omarchy
    mkdir -p /usr/share/libalpm/hooks
    printf "[Trigger]\nOperation = Upgrade\nType = Package\nTarget = *\n\n[Action]\nDescription = Checking Omarchy update entrypoint...\nWhen = PreTransaction\nExec = /usr/bin/omarchy-update-pacman-guard\nAbortOnFail\n" > /usr/share/libalpm/hooks/00-omarchy-update-guard.hook
    cat > /usr/bin/omarchy-update-pacman-guard <<'\''GUARD'\''
#!/bin/bash
[[ ${OMARCHY_UPDATE_PACMAN:-} == 1 || ${OMARCHY_ALLOW_DIRECT_PACMAN:-} == 1 ]] && exit 0
if [[ -n ${OMARCHY_PACMAN_CMDLINE:-} ]]; then read -r -a args <<<"$OMARCHY_PACMAN_CMDLINE"; else mapfile -d "" -t args <"/proc/$PPID/cmdline"; fi
sync=0 up=0
for a in "${args[@]}"; do
  case "$a" in --sync) sync=1 ;; --sysupgrade) up=1 ;; --*) ;; -*) [[ $a == *S* ]] && sync=1; [[ $a == *u* ]] && up=1 ;; esac
done
(( sync && up )) || exit 0
echo "Woah partner... run omarchy update" >&2
exit 1
GUARD
    chmod 755 /usr/bin/omarchy-update-pacman-guard
    pacman -U --noconfirm -dd "$OLD" > /dev/null
    grep -q "action.id == \"com.eliroizman.writan.update\" && subject.local && subject.active" /etc/polkit-1/rules.d/49-writan-update.rules
    [ "$(stat -c %U:%a /etc/polkit-1/rules.d/49-writan-update.rules)" = root:644 ]
    echo "on Omarchy, installing lets the active session update without a password"

    # The guard is on: a transaction it takes for a direct system upgrade stops.
    if env OMARCHY_PACMAN_CMDLINE="pacman -Syu" pacman -U --noconfirm -dd "/work/repo/$NEW" > /tmp/guard.log 2>&1; then
      echo "the stand-in for Omarchy'\''s guard let a direct system upgrade through" >&2
      exit 1
    fi
    grep -q "Woah partner" /tmp/guard.log
    [ "$(writan)" = 0.10.11 ]
    # omarchy-refresh-pacman and a channel switch write pacman.conf anew from Omarchy'\''s
    # template, which hasn'\''t got Writan'\''s section.
    sed -i "/^# Writan updates/,/^Server = https:\/\/github.com\/elijahroizman\/writan/d" /etc/pacman.conf
    if grep -q writan /etc/pacman.conf; then
      echo "the test couldn'\''t take Writan'\''s section out" >&2
      exit 1
    fi
    repo_of good /work/repo
    /tmp/pacman-update stable 0.10.12 > /tmp/omarchy.log 2>&1 || { cat /tmp/omarchy.log >&2; exit 1; }
    [ "$(writan)" = 0.10.12 ]
    [ "$(grep -c "^\[writan\]" /etc/pacman.conf)" = 1 ]
    echo "on Omarchy, the helper updates through the guard and puts back the section Omarchy dropped"

    sed -i "/^\[omarchy\]\$/,/^Server = file:\/\/\/nonexistent/d" /etc/pacman.conf
    pacman -U --noconfirm -dd "$OLD" > /dev/null
    [ ! -e /etc/polkit-1/rules.d/49-writan-update.rules ]
    printf "\n[omarchy]\nServer = file:///nonexistent/\$arch\n" >> /etc/pacman.conf
    pacman -U --noconfirm -dd "$OLD" > /dev/null
    [ -e /etc/polkit-1/rules.d/49-writan-update.rules ]
    pacman -R --noconfirm writan > /dev/null
    [ ! -e /etc/polkit-1/rules.d/49-writan-update.rules ]
    echo "the rule goes when the system isn'\''t Omarchy any more, and when Writan goes"
  '

# polkit, for real: polkitd in a fresh container, with the package installed on an Omarchy-like
# pacman.conf. polkitd, its policy and rules, users and pkcheck are all real; only logind's
# answers about sessions come from scripts/fake-logind.c, since a container has no logind.
cc -shared -fPIC -O2 -o "$work/fake-logind.so" "$scripts/fake-logind.c"
cp "$new" "$work/polkit-test.pkg.tar.zst"
chmod -R a+rX "$work"
docker run --rm -v "$work:/work:ro" ghcr.io/archlinux/archlinux:latest bash -euo pipefail -c '
  pacman-key --init > /dev/null 2>&1
  pacman-key --populate archlinux > /dev/null 2>&1
  grep -q "^DisableSandbox" /etc/pacman.conf || sed -i "/^\[options\]/a DisableSandbox" /etc/pacman.conf
  pacman -Sy --noconfirm --needed polkit dbus > /dev/null 2>&1
  printf "\n[omarchy]\nServer = file:///nonexistent/\$arch\n" >> /etc/pacman.conf
  pacman -U --noconfirm -dd /work/polkit-test.pkg.tar.zst > /dev/null 2>&1
  [ -e /etc/polkit-1/rules.d/49-writan-update.rules ]
  useradd -m -u 1000 person
  useradd -m -u 1001 away
  mkdir -p /run/dbus
  dbus-daemon --system --fork
  G_MESSAGES_DEBUG=all LD_PRELOAD=/work/fake-logind.so /usr/lib/polkit-1/polkitd > /tmp/polkitd.log 2>&1 &
  # Wait for this polkitd to hold its name. Asking polkit first would have D-Bus start another,
  # without the stand-in.
  for _ in $(seq 100); do
    dbus-send --system --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.NameHasOwner string:org.freedesktop.PolicyKit1 2> /dev/null | grep -q "boolean true" && break
    sleep 0.2
  done
  pkaction --action-id com.eliroizman.writan.update --verbose | grep -q "org.freedesktop.policykit.exec.path -> /usr/lib/writan/pacman-update"
  # A process of user $1, named after the session it stands for.
  as_user() {
    cp /usr/bin/sleep "/tmp/$2"
    su "$1" -s /bin/bash -c "\"/tmp/$2\" 300 > /dev/null 2>&1 & echo \$!"
  }
  check() { set +e; pkcheck --action-id "$1" --process "$2" > /dev/null 2>&1; echo $?; set -e; }
  at_machine="$(as_user person s-local-active)"
  switched_away="$(as_user away s-local-idle)"
  over_ssh="$(as_user person s-remote)"
  no_session="$(as_user person s-none)"
  # pkcheck: 0 is allowed, 2 needs a password.
  results="$(check com.eliroizman.writan.update "$at_machine") $(check com.eliroizman.writan.update "$switched_away") $(check com.eliroizman.writan.update "$over_ssh") $(check com.eliroizman.writan.update "$no_session") $(check org.freedesktop.policykit.exec "$at_machine")"
  echo "polkit: at the machine, switched away, over SSH, no session, other pkexec: $results"
  if [ "$results" != "0 2 2 2 2" ]; then
    tail -n 80 /tmp/polkitd.log >&2
    ps -o pid,user,comm -p "$at_machine,$switched_away,$over_ssh,$no_session" >&2 || true
    echo "polkit didn'\''t apply the Omarchy rule as it should" >&2
    exit 1
  fi
  echo "polkit lets the person at the machine run the update helper without a password, and asks everyone else"

  # Plain Arch: no rule, so the action'\''s own default, a password, applies at the machine too.
  rm /etc/polkit-1/rules.d/49-writan-update.rules
  sleep 2
  without="$(check com.eliroizman.writan.update "$at_machine")"
  if [ "$without" != 2 ]; then
    echo "without the rule, polkit gave $without for the person at the machine" >&2
    exit 1
  fi
  echo "without the rule, as on plain Arch, polkit asks for a password"
'

python3 "$scripts/check-debian-repack.py"
