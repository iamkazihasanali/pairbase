#!/usr/bin/env bash
# Builds Pairbase.app for this Mac and opens it.
# Usage: scripts/app.sh [--no-open]
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release -p pairbase-app
app=target/Pairbase.app/Contents
mkdir -p "$app/MacOS" "$app/Resources"
# macOS stops a program whose file was overwritten in place, so it is a new file.
rm -f "$app/MacOS/Pairbase"
cp target/release/pairbase-app "$app/MacOS/Pairbase"
sips -s format icns crates/pairbase-app/icons/icon.png --out "$app/Resources/icon.icns" >/dev/null
version=$(sed -n '/^\[workspace.package\]/,/^edition/s/^version = "\(.*\)"/\1/p' Cargo.toml)
cat >"$app/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Pairbase</string>
  <key>CFBundleDisplayName</key><string>Pairbase</string>
  <key>CFBundleIdentifier</key><string>app.pairbase.desktop</string>
  <key>CFBundleExecutable</key><string>Pairbase</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
# Signed as you, if .env names your certificate (see release.sh). Without that, macOS
# takes every build for a new app, and "Always Allow" for the keychain is forgotten.
# shellcheck disable=SC1091
identity="$(if [ -f .env ]; then . ./.env; fi; echo "${APPLE_SIGNING_IDENTITY:--}")"
codesign --force --timestamp=none --sign "$identity" target/Pairbase.app
[ "${1:-}" = --no-open ] || open target/Pairbase.app
