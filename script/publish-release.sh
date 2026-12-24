#!/bin/bash
# Publish a release from your own GitHub account once its Release run has
# passed:   script/publish-release.sh v0.7.9
# Downloads the zips that run built, checks every checksum, creates the
# release (or adds what's missing to it), and commits the Homebrew cask.
# Needs `gh` signed in as the repository's owner.
set -euo pipefail
cd "$(dirname "$0")/.."

TAG=${1:?usage: script/publish-release.sh vX.Y.Z}
VERSION=${TAG#v}
REPO=$(gh repo view --json nameWithOwner --jq .nameWithOwner)

RUN=$(gh run list --workflow release.yml --branch "$TAG" --status success --limit 1 --json databaseId --jq '.[0].databaseId // empty')
[ -n "$RUN" ] || { echo "No successful Release run for $TAG yet."; exit 1; }

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
gh run download "$RUN" --name QStar-macos --dir "$WORK"
gh run download "$RUN" --name QStar-windows-x64 --dir "$WORK"
gh run download "$RUN" --name QStar-linux-x64 --dir "$WORK"

shopt -s nullglob
FILES=()
for zip in "$WORK"/QStar-"$VERSION"-*.zip "$WORK"/QStar-"$VERSION"-*.tar.gz "$WORK"/QStar-"$VERSION"-*.exe; do
  sum="$zip.sha256"
  [ -f "$sum" ] || { echo "Missing $(basename "$sum")"; exit 1; }
  want=$(cut -d' ' -f1 "$sum")
  have=$(shasum -a 256 "$zip" | cut -d' ' -f1)
  [ "$want" = "$have" ] || { echo "Checksum mismatch: $(basename "$zip")"; exit 1; }
  FILES+=("$zip" "$sum")
done
for need in macos-universal.zip windows-x64.zip windows-x64-setup.exe linux-x64.tar.gz; do
  [ -f "$WORK/QStar-$VERSION-$need" ] || { echo "The run has no QStar-$VERSION-$need"; exit 1; }
done

if ! gh release view "$TAG" >/dev/null 2>&1; then
  # What's new in this version (docs/releases/<tag>.md, if there is one) comes first.
  cat $(ls "docs/releases/$TAG.md" 2>/dev/null) .github/release-notice.md > "$WORK/notes.md"
  gh release create "$TAG" --verify-tag --title "QStar $TAG" --generate-notes --notes-file "$WORK/notes.md"
fi
# Builds aren't reproducible: a file that's already on the release stays
# (people may have it, and the cask may pin it).
ON_RELEASE=$(gh release view "$TAG" --json assets --jq '.assets[].name')
for f in "${FILES[@]}"; do
  if grep -qx "$(basename "$f")" <<<"$ON_RELEASE"; then
    echo "$(basename "$f") is already on the release; keeping it."
  else
    gh release upload "$TAG" "$f"
  fi
done

# Point the cask at the universal zip that's on the release now.
NAME="QStar-$VERSION-macos-universal.zip"
rm -f "$WORK/$NAME.sha256"
gh release download "$TAG" --pattern "$NAME.sha256" --dir "$WORK"
SHA=$(cut -d' ' -f1 "$WORK/$NAME.sha256")
echo "$SHA" | grep -Eqx '[0-9a-f]{64}' || { echo "Bad checksum file on the release"; exit 1; }
git fetch -q origin main
git switch -q main
git merge -q --ff-only origin/main
sed -i '' -e "s/^  version \".*\"/  version \"${VERSION}\"/" -e "s/^  sha256 \".*\"/  sha256 \"${SHA}\"/" Casks/qstar.rb
if git diff --quiet Casks/qstar.rb; then
  echo "The cask already points at $TAG."
else
  git add Casks/qstar.rb
  git commit -q -m "Cask: QStar $TAG"
  git push -q origin main
  echo "Cask updated to $TAG."
fi
echo "Published https://github.com/$REPO/releases/tag/$TAG"
