#!/usr/bin/env bash
# Releases a version, on a Mac with the Developer ID certificate.
# Usage: scripts/release.sh       everything, for the version tag that is checked out
#        scripts/release.sh mac   only builds and notarizes the Mac app
#
# Windows and Ubuntu are built by GitHub (.github/workflows/build.yml). All
# signing happens here, so no key is ever on GitHub. ~/.tauri/pairbase.key signs
# the updates: without it, installed apps can't be updated, so keep a backup.
#
# `.env`, which is never committed, says who signs the Mac app:
#   APPLE_SIGNING_IDENTITY="Developer ID Application: Name (TEAM)"
#   PAIRBASE_NOTARY_PROFILE="the profile saved with xcrun notarytool store-credentials"
set -euo pipefail
cd "$(dirname "$0")/.."

repo=iamkazihasanali/pairbase
key="${PAIRBASE_UPDATE_KEY:-$HOME/.tauri/pairbase.key}"
# shellcheck disable=SC1091
if [ -f .env ]; then . ./.env; fi
profile="${PAIRBASE_NOTARY_PROFILE:?is missing in .env}"
export APPLE_SIGNING_IDENTITY="${APPLE_SIGNING_IDENTITY:?is missing in .env}"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
tag="v$version"
out="$PWD/target/release-files/$version"

stop() { echo "$*" >&2; exit 1; }
tauri() { npx --yes @tauri-apps/cli@2.13.1 "$@"; }

# Apple's answer is only in the text: a refusal doesn't always fail the command.
notarize() {
  local answer
  answer="$(xcrun notarytool submit "$1" --keychain-profile "$profile" --wait 2>&1)" || true
  grep -q 'status: Accepted' <<<"$answer" || stop "Apple did not accept $1: $answer"
}

# One app for Apple silicon and Intel.
build_mac() {
  # Error messages hold the paths of source files, and with them your user name.
  export RUSTFLAGS="--remap-path-prefix=$HOME=/build" CFLAGS="-ffile-prefix-map=$HOME=/build"
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
  (cd crates/pairbase-app && tauri build --ci --target universal-apple-darwin --bundles app -- --locked)
  local app=target/universal-apple-darwin/release/bundle/macos/Pairbase.app
  codesign --verify --deep --strict "$app"
  ditto -c -k --keepParent "$app" "$work/app.zip"
  notarize "$work/app.zip"
  xcrun stapler staple "$app"

  mkdir "$work/disk"
  ditto "$app" "$work/disk/Pairbase.app"
  ln -s /Applications "$work/disk/Applications"
  # No version in the name, so that the link in the README always gets the newest.
  hdiutil create -quiet -volname Pairbase -srcfolder "$work/disk" -format UDZO "$out/Pairbase.dmg"
  codesign --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$out/Pairbase.dmg"
  notarize "$out/Pairbase.dmg"
  xcrun stapler staple "$out/Pairbase.dmg"

  # Without this, tar adds files that break the app's signature.
  COPYFILE_DISABLE=1 tar -czf "$out/Pairbase_${version}_universal.app.tar.gz" -C "$(dirname "$app")" Pairbase.app
}

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Every version says what is new in it, in its release notes. The website shows them.
notes="$(awk -v v="## $version" '$0 == v {show = 1; next} /^## / {show = 0} show' CHANGELOG.md)"

case "${1:-all}" in
  mac) ;;
  all)
    [ -n "$notes" ] || stop "CHANGELOG.md has no '## $version' section"
    [ -f "$key" ] || stop "The update key is missing: $key"
    command -v gh >/dev/null || stop "GitHub's command line tool is missing: brew install gh, then gh auth login"
    [ -z "$(git status --porcelain)" ] || stop "There are changes that aren't committed"
    commit="$(git rev-parse HEAD)"
    [ "$(git ls-remote origin "refs/tags/$tag" "refs/tags/$tag^{}" | tail -1 | cut -f1)" = "$commit" ] ||
      stop "$tag on GitHub is not the commit that is checked out"
    ! gh release view "$tag" -R "$repo" >/dev/null 2>&1 || stop "$tag is already released"
    run="$(gh run list -R "$repo" --workflow build.yml --event push --branch "$tag" --commit "$commit" --limit 1 --json databaseId --jq '.[0].databaseId')"
    [ -n "$run" ] || stop "GitHub hasn't started building $tag yet, so try again in a minute"
    ;;
  *) stop "Usage: scripts/release.sh [mac]" ;;
esac

rm -rf "$out"
mkdir -p "$out"
build_mac
echo "The Mac app is in $out"
[ "${1:-all}" = all ] || exit 0

gh run watch "$run" -R "$repo" --exit-status
gh run download "$run" -R "$repo" -D "$work/built"
find "$work/built" -type f -exec mv {} "$out/" \;

# What the updater looks for, and the file it gets.
manifest="$work/platforms"
add() {
  local file="$1"; shift
  [ -f "$out/$file" ] || stop "$file wasn't built"
  tauri signer sign --private-key-path "$key" --password "" --app-version "$version" "$out/$file" >/dev/null
  for platform in "$@"; do printf '%s\t%s\n' "$platform" "$file" >>"$manifest"; done
}
add "Pairbase_${version}_universal.app.tar.gz" darwin-aarch64 darwin-x86_64
add "Pairbase_${version}_x64-setup.exe" windows-x86_64
add "Pairbase_${version}_amd64.AppImage" linux-x86_64
add "Pairbase_${version}_amd64.deb" linux-x86_64-deb
python3 - "$version" "https://github.com/$repo/releases/download/$tag" "$out" "$manifest" <<'PY'
import datetime, json, pathlib, sys
version, url, out, manifest = sys.argv[1:]
out = pathlib.Path(out)
platforms = {}
for line in pathlib.Path(manifest).read_text().splitlines():
    platform, file = line.split("\t")
    platforms[platform] = {"signature": (out / f"{file}.sig").read_text().strip(), "url": f"{url}/{file}"}
now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
(out / "latest.json").write_text(json.dumps({"version": version, "pub_date": now, "platforms": platforms}, indent=2))
PY
rm "$out"/*.sig
# Installed apps see the release as soon as it is public, so all files go in first.
gh release create "$tag" "$out"/* -R "$repo" --verify-tag --title "Pairbase $version" --notes "$notes"
