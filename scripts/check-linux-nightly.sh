#!/usr/bin/env bash
# Checks that system updates leave a nightly alone, on a real apt, dnf and pacman in Debian's,
# Fedora's and Arch's own container images (needs Docker, dpkg-deb and zstd), with made-up packages:
#
# - with the nightly installed and the stable release after it in the repository, the system's
#   upgrade keeps the nightly;
# - a newer nightly installs over it and is kept too;
# - the Update button's command (package_upgrade in src-tauri/src/update.rs) moves it to stable;
# - after that, the system's upgrade brings the next stable release, as before;
# - going back by hand to a stable release from before this (0.9.0 here) doesn't leave apt or dnf
#   holding Writan back.
#
# The three run side by side, and each prints its output when it's done.
#
# Usage: scripts/check-linux-nightly.sh
set -euo pipefail

scripts="$(cd "$(dirname "$0")" && pwd)"
linux="$scripts/../src-tauri/linux"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir "$work/deb" "$work/arch" "$work/linux"
export GNUPGHOME="$work/gnupg"
mkdir -m 700 "$GNUPGHOME"
cp "$linux/rpm-postinst" "$linux/rpm-postrm" "$linux/rpm-nightly" "$linux/RPM-GPG-KEY-writan" "$work/linux/"

for version in 0.9.0 1.1.0-nightly.202611280930 1.1.0-nightly.202611290930 1.1.0 1.2.0; do
  root="$work/root-$version"
  mkdir -p "$root/DEBIAN" "$root/usr/bin" "$root/usr/share/keyrings"
  printf 'Package: writan\nVersion: %s\nArchitecture: amd64\nMaintainer: Writan <writan@example.com>\nReplaces: workspace\nDescription: Writan test package\n' "$version" > "$root/DEBIAN/control"
  printf '#!/bin/sh\necho %s\n' "$version" > "$root/usr/bin/writan"
  chmod 755 "$root/usr/bin/writan"
  : > "$root/usr/share/keyrings/writan-archive-keyring.gpg"
  # 0.9.0 stands for a stable release whose scripts know nothing of nightlies.
  if [ "$version" != 0.9.0 ]; then
    install -m 755 "$linux/postinst" "$root/DEBIAN/postinst"
    install -m 755 "$linux/postrm" "$root/DEBIAN/postrm"
  fi
  dpkg-deb --root-owner-group -b "$root" "$work/deb/$version.deb" > /dev/null
  "$scripts/debian-repack.sh" "$work/deb/$version.deb"
  "$scripts/arch-package.sh" "$work/deb/$version.deb" "$work/arch/$version" > /dev/null
  mv "$work/arch/$version"/*.pkg.tar.zst "$work/arch/$version/writan.pkg.tar.zst"
done
for version in 1.1.0 1.2.0; do
  mkdir "$work/arch/repo-$version"
  cp "$work/arch/$version/writan.pkg.tar.zst" "$work/arch/repo-$version/writan-$version-1-x86_64.pkg.tar.zst"
  "$scripts/pacman-repo.sh" "$work/arch/repo-$version" > /dev/null
done
chmod -R a+rX "$work"

common='
  is() { [ "$(writan)" = "$1" ] || { echo "$2: expected $1, got $(writan)" >&2; exit 1; }; }
  lacks() { if grep -q "$1" "$2"; then echo "$2 still has $1" >&2; exit 1; fi; }
  first=1.1.0-nightly.202611280930 second=1.1.0-nightly.202611290930
'
run() { docker run --rm -v "$work:/work:ro" "$1" bash -euo pipefail -c "$common$2"; }

debian() {
  run docker.io/library/debian:stable-slim '
    # What the release workflow publishes, unsigned: a flat repository with this Origin.
    repo() {
      rm -rf /repo && mkdir /repo && cp "/work/deb/$1.deb" /repo/writan.deb && cd /repo
      { dpkg-deb -f writan.deb; echo "Filename: ./writan.deb"; echo "Size: $(stat -c %s writan.deb)"; echo "SHA256: $(sha256sum writan.deb | cut -d" " -f1)"; } > Packages
      printf "Origin: Workspace\nLabel: Workspace\nSuite: stable\nCodename: stable\nDate: %s\nSHA256:\n %s %s Packages\n" "$(date -Ru)" "$(sha256sum Packages | cut -d" " -f1)" "$(stat -c %s Packages)" > Release
      apt-get update -qq
    }
    rm -f /etc/apt/sources.list /etc/apt/sources.list.d/*
    echo "deb [trusted=yes] file:/repo ./" > /etc/apt/sources.list.d/writan.list
    export DEBIAN_FRONTEND=noninteractive
    install() { cp "/work/deb/$1.deb" /tmp/writan.deb; apt-get install -y --allow-downgrades /tmp/writan.deb > /dev/null; }
    button() { rm -f /etc/apt/preferences.d/writan-nightly; apt-get install -y writan > /dev/null; }
    repo 1.1.0
    install "$first"; apt-get dist-upgrade -y > /dev/null; is "$first" "apt upgrade on a nightly"
    install "$second"; apt-get upgrade -y > /dev/null; is "$second" "apt upgrade on a newer nightly"
    button; is 1.1.0 "the Update button"
    repo 1.2.0; apt-get upgrade -y > /dev/null; is 1.2.0 "apt upgrade on stable"
    install "$second"; install 0.9.0
    [ ! -e /etc/apt/preferences.d/writan-nightly ]
    apt-get upgrade -y > /dev/null; is 1.2.0 "apt upgrade after going back to an old stable"
    echo "apt leaves a nightly alone until the Update button moves it to stable"
  '
}

fedora() {
  run docker.io/library/fedora:latest '
    dnf -y -q install rpm-build createrepo_c > /dev/null 2>&1
    # $1 version, $2 rpm version, $3 release, $4 empty for a release from before this
    build() {
      {
        printf "Name: writan\nVersion: %s\nRelease: %s\nSummary: Test\nLicense: None\nBuildArch: noarch\n%%description\nTest\n%%install\n" "$2" "$3"
        printf "mkdir -p %%{buildroot}/usr/bin %%{buildroot}/etc/pki/rpm-gpg %%{buildroot}/usr/share/writan\nprintf \"#!/bin/sh\\\\necho %s\\\\n\" > %%{buildroot}/usr/bin/writan\nchmod 755 %%{buildroot}/usr/bin/writan\ncp /work/linux/RPM-GPG-KEY-writan %%{buildroot}/etc/pki/rpm-gpg/\n" "$1"
        case "$1" in *nightly*) echo "cp /work/linux/rpm-nightly %{buildroot}/usr/share/writan/nightly" ;; esac
        if [ -n "$4" ]; then echo "%post"; cat /work/linux/rpm-postinst; echo "%postun"; cat /work/linux/rpm-postrm; fi
        printf "%%files\n/usr/bin/writan\n/etc/pki/rpm-gpg/RPM-GPG-KEY-writan\n"
        case "$1" in *nightly*) echo "/usr/share/writan/nightly" ;; esac
      } > "/tmp/$1.spec"
      rpmbuild -bb --quiet --define "_rpmdir /tmp/rpms/$1" "/tmp/$1.spec" > /tmp/build.log 2>&1 || { cat /tmp/build.log >&2; exit 1; }
    }
    build 0.9.0 0.9.0 1 ""
    build "$first" 1.1.0 0.nightly.202611280930 yes
    build "$second" 1.1.0 0.nightly.202611290930 yes
    build 1.1.0 1.1.0 1 yes
    build 1.2.0 1.2.0 1 yes
    repo() { rm -rf /repo && mkdir /repo && cp "/tmp/rpms/$1/noarch/"*.rpm /repo/ && createrepo_c -q /repo; }
    # Only Writan'\''s repository is on, so the rest of Fedora has nothing to upgrade.
    rm -f /etc/yum.repos.d/*
    file=/etc/yum.repos.d/writan.repo
    printf "[writan]\nname=Writan\nbaseurl=file:///repo\nenabled=1\ngpgcheck=0\n" > "$file"
    quiet() { "$@" > /tmp/dnf.log 2>&1 || { cat /tmp/dnf.log >&2; echo "failed: $*" >&2; exit 1; }; }
    install() { quiet dnf -y install "/tmp/rpms/$1/noarch/"*.rpm; }
    back() { quiet dnf -y downgrade "/tmp/rpms/$1/noarch/"*.rpm; }
    upgrade() { quiet dnf -y --refresh upgrade; }
    button() { sed -i "/^excludepkgs=writan\$/d" "$file" && quiet dnf -y --refresh --repo=writan upgrade writan; }
    repo 1.1.0
    install "$first"; upgrade; is "$first" "dnf upgrade on a nightly"
    install "$second"; upgrade; is "$second" "dnf upgrade on a newer nightly"
    [ "$(grep -cx excludepkgs=writan "$file")" = 1 ]
    button; is 1.1.0 "the Update button"
    lacks excludepkgs "$file"
    repo 1.2.0; upgrade; is 1.2.0 "dnf upgrade on stable"
    back "$second"; is "$second" "going back to a nightly"; grep -qx excludepkgs=writan "$file"
    back 0.9.0; is 0.9.0 "going back to an old stable"
    upgrade; is 1.2.0 "dnf upgrade after going back to an old stable"
    echo "dnf leaves a nightly alone until the Update button moves it to stable"
  '
}

arch() {
  run ghcr.io/archlinux/archlinux:latest '
    pacman-key --init > /dev/null 2>&1
    conf=/etc/pacman.conf
    quiet() { "$@" > /tmp/pacman.log 2>&1 || { cat /tmp/pacman.log >&2; echo "failed: $*" >&2; exit 1; }; }
    install() { quiet pacman -U --noconfirm -dd "/work/arch/$1/writan.pkg.tar.zst"; }
    repo() { sed -i "s|^SigLevel = Required|SigLevel = Never|; s|^Server = .*|Server = file:///work/arch/repo-$1|" "$conf"; }
    upgrade() { quiet pacman -Syyu --noconfirm -dd; }
    # Only Writan'\''s repository is on, and it takes this test'\''s unsigned packages. The section and
    # its comment are what packages from before this wrote.
    printf "[options]\nArchitecture = auto\nDisableSandbox\nSigLevel = Never\nLocalFileSigLevel = Never\n" > "$conf"
    printf "\n# Writan updates (https://github.com/elijahroizman/writan). Put a # before the next three lines to stop them.\n[writan]\nSigLevel = Never\nServer = file:///x\n\n[other]\nServer = file:///nonexistent\n" >> "$conf"
    install "$first"
    [ "$(grep -A1 -x "\[writan\]" "$conf" | tail -n 1)" = "Usage = Sync Search Install" ]
    [ "$(grep -c ^Usage "$conf")" = 1 ]
    grep -q "before every line of this section" "$conf"
    sed -i "/^\[other\]/,\$d" "$conf"
    repo 1.1.0
    upgrade; is "$first" "pacman -Syu on a nightly"
    install "$second"; upgrade; is "$second" "pacman -Syu on a newer nightly"
    [ "$(grep -c ^Usage "$conf")" = 1 ]
    # The Update button'\''s helper runs pacman -U, which check-linux-packages.sh covers.
    install 1.1.0; is 1.1.0 "the Update button"
    lacks ^Usage "$conf"
    repo 1.2.0; upgrade; is 1.2.0 "pacman -Syu on stable"
    # A section someone commented out stays as it is.
    sed -i "/^\[writan\]\$/,/^Server = /s|^|#|" "$conf"
    off="$(cat "$conf")"
    install "$second"; is "$second" "installing with the section off"
    [ "$(cat "$conf")" = "$off" ] || { echo "a nightly changed a commented-out section" >&2; exit 1; }
    echo "pacman leaves a nightly alone until the Update button moves it to stable"
  '
}

pids=()
for system in debian fedora arch; do
  "$system" > "$work/$system.log" 2>&1 &
  pids+=("$!")
done
failed=0
for pid in "${pids[@]}"; do wait "$pid" || failed=1; done
cat "$work"/{debian,fedora,arch}.log
exit "$failed"
