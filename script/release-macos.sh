#!/usr/bin/env bash
# Build the release zip for GitHub and point the Homebrew cask at it.
#   script/release-macos.sh  → dist/QStar-<version>-macos-universal.zip (+ .sha256)
# The same zip is also written as QStar-<version>-macos-arm64.zip: copies of
# QStar before 0.7.3 look for that name when they check for updates.
# The cask (Casks/qstar.rb) is updated with the version and checksum.
set -euo pipefail
cd "$(dirname "$0")/.."

script/bundle-macos.sh
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
NAME="QStar-${VERSION}-macos-universal.zip"
OLD_NAME="QStar-${VERSION}-macos-arm64.zip"
mkdir -p dist
rm -f dist/QStar-*.zip dist/QStar-*.zip.sha256
# ditto keeps the bundle's symlinks, permissions and signature intact.
ditto -c -k --sequesterRsrc --keepParent target/release/bundle/QStar.app "dist/$NAME"
SHA=$(shasum -a 256 "dist/$NAME" | cut -d' ' -f1)
echo "$SHA  $NAME" > "dist/$NAME.sha256"
cp "dist/$NAME" "dist/$OLD_NAME"
echo "$SHA  $OLD_NAME" > "dist/$OLD_NAME.sha256"

# The cask installs the universal zip, so it no longer needs an arm64 Mac.
sed -i '' -E \
  -e "s/^  version \".*\"/  version \"${VERSION}\"/" \
  -e "s/^  sha256 \".*\"/  sha256 \"${SHA}\"/" \
  -e "s/-macos-arm64\.zip\"$/-macos-universal.zip\"/" \
  -e "/^  depends_on arch: /d" \
  Casks/qstar.rb
echo "Built dist/$NAME"
echo "sha256 $SHA"
