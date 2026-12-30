# Updating

Writan updates itself on a Mac and on Windows. On Linux, new versions come with your system's other updates.

The update button (↑) at the top right checks for a new version, shows what changed in every version you've missed, and installs it. Your unsaved edits, tabs and split view come back after the restart.

## Choose stable or nightly

Pick a channel in **Settings › Updates**. Settings and files are the same on both.

- **Stable** gets tested releases. Every copy starts here, unless you installed a nightly.
- **Nightly** gets new features as soon as they land, and may break things. It only gets nightlies, not stable releases.

Switching to nightly checks for one right away. Switching back to stable never installs an older version: you keep your nightly until a newer stable release comes out. A nightly of 1.2.0 waits for 1.2.0, and a 1.1.1 fix release is older than it.

[Releases](https://github.com/elijahroizman/writan/releases) keeps the newest 10 nightlies, marked as pre-releases.

## Mac and Windows

A new version downloads in the background and installs when you quit. To have it now, click the update button and then **Install and restart**.

If a check or download fails, click **Try again** in the same place. Writan refuses an update that isn't signed with its own key.

On Windows ARM, a copy installed with the x64 installer keeps getting x64 updates. Run the ARM64 installer once to switch.

## Linux

Installing the package adds Writan's repository and its signing key. After that, update as you do everything else:

| System | Command |
| --- | --- |
| Debian, Ubuntu | `sudo apt update && sudo apt upgrade` |
| Fedora | `sudo dnf upgrade` |
| Arch Linux | `sudo pacman -Syu` |
| Omarchy | `omarchy update` |

The update button does it too: it asks for your password, updates only Writan and reopens it. On Omarchy it doesn't ask for a password while you're at the computer.

The repositories have stable releases only. Nightlies install through the update button. Your system's own updates leave a nightly alone. To move to stable, pick **Stable** in **Settings › Updates** and press the update button once a newer stable release is out.

### Stop updates

Edit the repository's entry. Upgrading Writan leaves your change alone.

| System | File | Change |
| --- | --- | --- |
| Debian, Ubuntu | `/etc/apt/sources.list.d/writan.list` | Put `#` before the `deb` line |
| Fedora | `/etc/yum.repos.d/writan.repo` | Set `enabled=0` |
| Arch Linux, Omarchy | `/etc/pacman.conf` | Put `#` before every line of the `[writan]` section |

The update button then only shows what's new in stable releases. On the nightly channel it still installs nightlies.

### If updates don't arrive

- **A very old copy** may not have the repository. Install the newest package from [Releases](https://github.com/elijahroizman/writan/releases/latest) once by hand.
- **Omarchy** can drop the `[writan]` section when you switch its channel or run `omarchy-refresh-pacman`. The update button still works, and the next update puts the section back.

## Builds you make yourself

A copy you build from source isn't signed. Pull the new code and build again to update it.
