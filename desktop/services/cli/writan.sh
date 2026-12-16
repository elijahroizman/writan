#!/bin/sh
# Installed by Writan (Settings › General › Command line).
#
# Runs Writan's own `writan` command (desktop/services/src/command.rs) from the app:
#   writan [file or folder]...   open files in tabs and a folder in the sidebar
#   writan mcp                   run the MCP server for AI agents
#   writan status                show what's running, and where
# `writan --help` lists the rest.

app='@APP@'
if [ ! -x "$app/Contents/MacOS/writan" ]; then
  # The app moved since this was installed: ask Launch Services where it is now.
  app=$(/usr/bin/osascript -e 'POSIX path of (path to application id "@BUNDLE_ID@")' 2>/dev/null)
  app=${app%/}
  if [ -z "$app" ] || [ ! -x "$app/Contents/MacOS/writan" ]; then
    echo "writan: can't find Writan. Open it once, then try again." >&2
    exit 1
  fi
fi
WRITAN_CLI=1 exec "$app/Contents/MacOS/writan" "$@"
