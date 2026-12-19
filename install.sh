#!/bin/sh
# Installs Writan on a Linux server, or any Linux computer, with one command:
#
#   curl -fsSL https://raw.githubusercontent.com/elijahroizman/writan/main/install.sh | sh
#
# It installs the newest release's package with apt (Debian, Ubuntu), dnf (Fedora) or pacman
# (Arch Linux), which puts `writan` on the PATH and adds Writan's repository for updates. With
# --systemd it also adds writan.service, which runs `writan serve` as the person who ran this
# script, from boot. Then paired computers can open this computer's files (docs/user/features.md,
# "Files on your other computers"), and agents here can reach Writan's MCP server.
#
#   curl -fsSL https://raw.githubusercontent.com/elijahroizman/writan/main/install.sh | sh -s -- --systemd
#
# --nightly installs the newest nightly build instead of the newest release.
set -eu

REPO=elijahroizman/writan

fail() {
  echo "writan install: $*" >&2
  exit 1
}

systemd=no
nightly=no
for arg in "$@"; do
  case "$arg" in
    --systemd) systemd=yes ;;
    --nightly) nightly=yes ;;
    *) fail "unknown option $arg. The options are --systemd and --nightly." ;;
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
# `writan serve` and `writan pair` came in 1.2.
if [ "$(printf '%s\n' 1.2.0 "$version" | sort -V | head -n 1)" = 1.2.0 ]; then
  serves=yes
else
  serves=no
fi
if [ "$systemd" = yes ] && [ "$serves" = no ]; then
  fail "Writan $version has no \`writan serve\` for --systemd. Add --nightly to install a newer build."
fi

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
user=${SUDO_USER:-$(id -un)}

unit=/etc/systemd/system/writan.service
mark="# Added by Writan's install.sh"
if [ "$systemd" = yes ]; then
  command -v systemctl > /dev/null || fail "Writan is installed, but this computer has no systemd for --systemd"
  uid=$(id -u "$user") || fail "Writan is installed, but there's no user $user for the service"
  # A writan.service someone wrote themselves, here or in another systemd folder, stays as it is.
  existing=$($sudo systemctl show -p FragmentPath --value writan.service) ||
    fail "Writan is installed, but systemd didn't answer, so writan.service wasn't added"
  if [ -n "$existing" ] || [ -e "$unit" ] || [ -L "$unit" ]; then
    first=
    if [ "${existing:-$unit}" = "$unit" ] && [ -f "$unit" ] && [ ! -L "$unit" ]; then
      first=$($sudo head -n 1 "$unit") || first=
    fi
    case "$first" in
      "$mark"*) ;;
      *) fail "Writan is installed. writan.service already exists (${existing:-$unit}) and wasn't written by this script, so it's left as it is." ;;
    esac
  fi
  $sudo tee "$unit" > /dev/null << EOF
$mark: shares files with paired computers and runs the MCP server
# for agents (writan serve). Remove it with: systemctl disable --now writan && rm this file
[Unit]
Description=Writan: files for paired computers and the MCP server for agents
Wants=network-online.target
After=network-online.target

[Service]
User=$uid
ExecStart=/usr/bin/writan serve
Restart=on-failure
RestartSec=10

[Install]
WantedBy=multi-user.target
EOF
  $sudo systemctl daemon-reload
  $sudo systemctl enable writan.service
  # Restart, so a service from an earlier install runs as the user written now.
  $sudo systemctl restart writan.service
fi

echo
echo "Writan $version is installed."
if [ "$serves" = no ]; then
  echo "\`writan serve\` and \`writan pair\` need Writan 1.2 or later. Add --nightly to install a newer build."
  exit 0
fi
if [ "$systemd" = yes ]; then
  echo "writan.service runs \`writan serve\` as $user. \`journalctl -u writan\` shows its log."
else
  echo "Run \`writan serve\` to share your folders with paired computers, or install again with --systemd to run it from boot."
fi
echo "To pair a computer, open Writan there, choose Settings › Other computers › Add a computer, and run \`writan pair <code>\` here as $user."
