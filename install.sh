#!/bin/sh
# Installs Writan on a Linux computer with one command:
#
#   curl -fsSL https://raw.githubusercontent.com/elijahroizman/writan/main/install.sh | sh
#
# It installs the newest release's package with apt (Debian, Ubuntu), dnf (Fedora) or pacman
# (Arch Linux), which puts `writan` on the PATH and adds Writan's repository for updates.
#
# A server whose files you want to open doesn't need this: add it in Writan on your own computer,
# in Settings › Other computers › Add a server.
#
# --nightly installs the newest nightly build instead of the newest release.
set -eu

REPO=elijahroizman/writan

fail() {
  echo "writan install: $*" >&2
  exit 1
}

nightly=no
for arg in "$@"; do
  case "$arg" in
    --systemd) fail "servers don't need Writan installed any more. In Writan on your own computer, open Settings › Other computers › Add a server." ;;
    --nightly) nightly=yes ;;
    *) fail "unknown option $arg. The only option is --nightly." ;;
  esac
done

[ "$(uname -s)" = Linux ] || fail "this script is for Linux. Download Writan for your computer from https://github.com/$REPO/releases/latest"

if [ "$(id -u)" -eq 0 ]; then
  sudo=
else
  command -v sudo > /dev/null || fail "run it as root, or install sudo"
  sudo=sudo
fi

case "$(uname -m)" in
  x86_64 | amd64) deb=amd64 rpm=x86_64 ;;
  aarch64 | arm64) deb=arm64 rpm=aarch64 ;;
  *) fail "Writan has packages for x86_64 and ARM64 computers, and this one is $(uname -m)" ;;
esac

if command -v apt-get > /dev/null; then
  manager=apt
elif command -v dnf > /dev/null; then
  manager=dnf
elif command -v pacman > /dev/null; then
  manager=pacman
else
  fail "this script needs apt, dnf or pacman. Other Linux systems can't install Writan's packages."
fi

if [ "$nightly" = yes ]; then
  # The newest release tagged v<version>-nightly-<date> that has this computer's package, fully
  # uploaded. One that went public before its Linux packages were uploaded is skipped.
  releases=$(curl -fsSL "https://api.github.com/repos/$REPO/releases?per_page=20") ||
    fail "couldn't reach GitHub for the newest nightly"
  case "$manager" in
    apt) suffix="_$deb[.]deb" ;;
    dnf) suffix="_$rpm[.]rpm" ;;
    pacman) suffix="_$rpm[.]pkg[.]tar[.]zst" ;;
  esac
  # One JSON field a line. Each asset lists its state and size before its download URL.
  url=$(printf '%s\n' "$releases" | tr ',{}' '\n\n\n' | awk -v want="^https://github[.]com/$REPO/releases/download/v[^/]*-nightly-[^/]*/Writan_[^/]*$suffix\$" '
    /"state":/ { uploaded = ($0 ~ /"state": *"uploaded"/) }
    /"size":/ { size = $0; sub(/.*"size": */, "", size); size += 0 }
    /"browser_download_url":/ {
      u = $0; sub(/.*"browser_download_url": *"/, "", u); sub(/".*/, "", u)
      if (uploaded && size > 0 && u ~ want) { print u; exit }
      uploaded = 0; size = 0
    }')
  [ -n "$url" ] || fail "no recent nightly has a package for this computer. Leave out --nightly for the newest release."
  file=${url##*/}
  tag=${url%/*}
  tag=${tag##*/}
  version=${tag#v}
else
  # The newest release: /releases/latest redirects to its tag, v<version>.
  tag=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest")
  tag=v${tag##*/v}
  version=${tag#v}
  case "$manager" in
    apt) file="Writan_${version}_$deb.deb" ;;
    dnf) file="Writan-$version-1.$rpm.rpm" ;;
    pacman) file="writan-$version-1-$rpm.pkg.tar.zst" ;;
  esac
fi
case "$version" in
  [0-9]*.*.*) ;;
  *) fail "couldn't find Writan's newest build" ;;
esac

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# apt reads the package as its own user.
chmod 755 "$tmp"
echo "Downloading Writan $version"
curl -fL --progress-bar -o "$tmp/$file" "https://github.com/$REPO/releases/download/$tag/$file"
chmod 644 "$tmp/$file"

case "$manager" in
  apt)
    $sudo apt-get update -q
    $sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y "$tmp/$file"
    ;;
  dnf) $sudo dnf install -y "$tmp/$file" ;;
  pacman) $sudo pacman -U --noconfirm "$tmp/$file" ;;
esac

[ -x /usr/bin/writan ] || fail "the package installed, but there's no /usr/bin/writan"

echo
echo "Writan $version is installed."
