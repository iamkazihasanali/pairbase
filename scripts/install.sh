#!/bin/sh
# Installs the newest Pairbase on a Mac, or updates the one that is there:
#   curl -fsSL https://raw.githubusercontent.com/iamkazihasanali/pairbase/main/scripts/install.sh | sh
set -eu

url=https://github.com/iamkazihasanali/pairbase/releases/latest/download/Pairbase.dmg
# Only an app that this Apple developer team signed is installed.
team=TBMB93BP8P
work=""
new=""

stop() { echo "$*" >&2; exit 1; }

cleanup() {
  [ -z "$new" ] || rm -rf "$new"
  [ -n "$work" ] || return 0
  hdiutil detach -quiet "$work/disk" 2>/dev/null || true
  # Not -r, which would reach into the disk if it is still attached.
  rm -f "$work/Pairbase.dmg"
  rmdir "$work/disk" "$work" 2>/dev/null || true
}

# In a function, so that a download of this script that breaks off runs nothing.
main() {
  [ "$(uname -s)" = Darwin ] ||
    stop "This installs the Mac app. For Windows and Ubuntu: https://github.com/iamkazihasanali/pairbase/releases/latest"
  sw_vers -productVersion | awk -F. '{ exit !($1 > 14 || ($1 == 14 && $2 >= 5)) }' ||
    stop "Pairbase needs macOS 14.5 or newer"

  apps=/Applications
  if [ ! -w "$apps" ]; then
    apps="$HOME/Applications"
    mkdir -p "$apps"
  fi
  app="$apps/Pairbase.app"
  # The window only: AI tools run the same program with "mcp" after it.
  ! pgrep -fx "$app/Contents/MacOS/Pairbase" >/dev/null || stop "Pairbase is open. Quit it, then run this again"

  trap cleanup EXIT
  trap 'exit 1' HUP INT TERM
  work="$(mktemp -d)"
  mkdir "$work/disk"
  echo "Downloading Pairbase"
  curl -fL --proto '=https' --progress-bar -o "$work/Pairbase.dmg" "$url" || stop "The download didn't work: $url"
  hdiutil attach -quiet -nobrowse -readonly -mountpoint "$work/disk" "$work/Pairbase.dmg" || stop "The download can't be opened"

  # Copied next to the old one and checked there, so a failure leaves the old one alone.
  new="$apps/.Pairbase-new-$$"
  mkdir "$new"
  ditto "$work/disk/Pairbase.app" "$new/Pairbase.app"
  codesign --verify --deep --strict \
    -R="anchor apple generic and certificate leaf[subject.OU] = \"$team\" and identifier \"app.pairbase.desktop\"" \
    "$new/Pairbase.app" || stop "The download isn't signed by Pairbase, so it wasn't installed"
  [ ! -e "$app" ] || mv "$app" "$new/old.app"
  if ! mv "$new/Pairbase.app" "$app"; then
    [ ! -e "$new/old.app" ] || mv "$new/old.app" "$app"
    stop "Pairbase couldn't be put in $apps"
  fi
  echo "Installed $app"
  open "$app"
}

main
