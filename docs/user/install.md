# Install Writan

Writan runs on macOS, Windows and Linux. There's no account to make.

## Download it

Get the newest version from [Releases](https://github.com/elijahroizman/writan/releases/latest).

| System | File | How to install it |
| --- | --- | --- |
| Mac with Apple silicon | `Writan_…_aarch64.dmg` | Open it and drag Writan to Applications |
| Mac with Intel | `Writan_…_x64.dmg` | Open it and drag Writan to Applications |
| Windows | `Writan_…_x64-setup.exe` | Run it. It works on ARM too, and there's a faster `arm64-setup.exe` in [nightly builds](updating.md), and in stable from 1.2 |
| Debian, Ubuntu | `Writan_…_amd64.deb`, or `arm64` on ARM | `sudo apt install ./Writan_…_amd64.deb` |
| Fedora | `Writan-…x86_64.rpm`, or `aarch64` on ARM | `sudo dnf install ./Writan-…x86_64.rpm` |
| Arch Linux, Omarchy | `writan-…-x86_64.pkg.tar.zst`, or `aarch64` on ARM | `sudo pacman -U ./writan-…-x86_64.pkg.tar.zst` |

Writan needs macOS 13.3, Ubuntu 22.04 or Debian 12, or anything newer than those.

On Linux, one command picks the right package and installs it:

```sh
curl -fsSL https://raw.githubusercontent.com/elijahroizman/writan/main/install.sh | sh
```

To open files that are on a Linux server, don't install Writan there. See [Files on servers](files-on-servers.md).

## If Windows says it protected your PC

The Windows installer isn't code signed yet, so Windows may stop it the first time. Click **More info**, then **Run anyway**. The installer asks nothing else, and opens Writan when it's done.

## First launch

The welcome screen has up to four steps, and everything in them is in Settings too:

1. A welcome.
2. **Pick a look**: light or dark, and a theme.
3. **AI agents**: a **Connect** button for each agent Writan finds on your computer. With none installed, this step isn't there.
4. **Last details**: the default app, the terminal command, LaTeX, the update channel and anonymous usage data.

To see it again, choose **Settings › General › Show the tour again**. [Privacy](../../PRIVACY.md) lists what usage data contains.

## Open your files in Writan by default

**Settings › General › Default apps** lists each file type, with a **Make default** button. On a Mac and on Linux it takes effect at once. On Windows, a Windows Settings window opens, and you choose Writan there for each type.

## Open files from the file manager

Right-click a file or folder and pick **Open in Writan**. On a PDF there's also **Open as Word document in Writan**, which [converts it](pdf-to-word.md). Both start Writan if it's closed.

- **Finder**: look under **Quick Actions** or **Services**. If they aren't there, open Writan from Applications once.
- **File Explorer**: on Windows 11 they're under **Show more options**. **Open in Writan** also works on the empty part of a folder's window.
- **Dolphin and Nemo**: they're in the menu.
- **GNOME Files**: install `python3-nautilus` (Debian, Ubuntu) or `nautilus-python` (Fedora, Arch) first.
- **Other Linux file managers**: use **Open With**.

A few file types don't get **Open in Writan**: text files on a Mac, and in Dolphin and Nemo, and `.tex`, `.emf` and `.wmf` files on a Mac. Use **Open With** for those.

## Use it from a terminal

The `writan` command is on your PATH after installing on Windows and Linux. Open a new terminal to use it. On a Mac, click **Settings › General › Command line › Install command**. See [Command line](command-line.md).

## Uninstall

First turn off **Settings › AI agents › Run MCP in the background** if it's on, and click **Remove** beside each agent you connected. On a Mac, also click **Settings › General › Remove command**.

- **Mac**: quit Writan and drag it from Applications to the Trash.
- **Windows**: uninstall Writan in Windows Settings, under **Apps**.
- **Debian, Ubuntu**: `sudo apt remove writan`
- **Fedora**: `sudo dnf remove writan`
- **Arch Linux**: `sudo pacman -R writan`

On Linux this also removes Writan's update repository.

Your documents stay. So can Writan's own data, such as version history, in a folder named `com.eliroizman.workspace`:

- **Mac**: `~/Library/Application Support`
- **Windows**: `%APPDATA%`
- **Linux**: `~/.local/share`

Delete that folder only if you don't need earlier versions of your files.
