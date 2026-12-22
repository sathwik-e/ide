#!/usr/bin/env bash
# Build QStar.app (release) into target/release/bundle/: a universal app that
# runs natively on Apple silicon and Intel Macs.
#   QSTAR_NATIVE=1 script/bundle-macos.sh   only this Mac's architecture (faster)
set -euo pipefail
cd "$(dirname "$0")/.."

APP="target/release/bundle/QStar.app"
rm -rf "$APP" target/release/bundle/IDE.app target/release/bundle/Eclipse.app target/release/bundle/Orion.app
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
if [ "${QSTAR_NATIVE:-}" = 1 ]; then
  cargo build --release
  cp target/release/qstar "$APP/Contents/MacOS/qstar"
else
  for target in aarch64-apple-darwin x86_64-apple-darwin; do
    rustup target list --installed | grep -qx "$target" || rustup target add "$target"
    cargo build --release --target "$target"
  done
  lipo -create -output "$APP/Contents/MacOS/qstar" \
    target/aarch64-apple-darwin/release/qstar target/x86_64-apple-darwin/release/qstar
  ARCHS=$(lipo -archs "$APP/Contents/MacOS/qstar")
  for arch in arm64 x86_64; do
    [[ " $ARCHS " == *" $arch "* ]] || { echo "universal binary is missing $arch ($ARCHS)"; exit 1; }
  done
fi
[ -f assets/AppIcon.icns ] && cp assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
# The `qstar` terminal command, as shipped (Homebrew links it into PATH).
LAUNCHER="$(mktemp)"
"$APP/Contents/MacOS/qstar" --print-bundled-launcher > "$LAUNCHER" </dev/null
grep -q "QStar command line launcher" "$LAUNCHER"
mv "$LAUNCHER" "$APP/Contents/Resources/qstar"
chmod 755 "$APP/Contents/Resources/qstar"

VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>QStar</string>
  <key>CFBundleDisplayName</key><string>QStar</string>
  <key>CFBundleIdentifier</key><string>dev.qstar.app</string>
  <key>CFBundleExecutable</key><string>qstar</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSDocumentsFolderUsageDescription</key><string>QStar opens and edits the projects you keep in Documents.</string>
  <key>NSDesktopFolderUsageDescription</key><string>QStar opens and edits the projects you keep on the Desktop.</string>
  <key>NSDownloadsFolderUsageDescription</key><string>QStar opens and edits files you have downloaded.</string>
  <key>NSRemovableVolumesUsageDescription</key><string>QStar opens projects stored on external drives.</string>
  <key>NSNetworkVolumesUsageDescription</key><string>QStar opens projects stored on network drives.</string>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSAppTransportSecurity</key>
  <dict><key>NSAllowsArbitraryLoads</key><true/><key>NSAllowsLocalNetworking</key><true/></dict>
  <key>CFBundleURLTypes</key>
  <array>
    <dict>
      <key>CFBundleURLName</key><string>dev.qstar.app</string>
      <key>CFBundleURLSchemes</key><array><string>qstar</string></array>
    </dict>
  </array>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Source Code and Text</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key>
      <array><string>public.text</string><string>public.source-code</string><string>public.script</string><string>public.data</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key><string>Any File</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key>
      <array><string>public.item</string><string>public.content</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key><string>Folder</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key>
      <array><string>public.folder</string><string>public.directory</string></array>
    </dict>
  </array>
</dict>
</plist>
PLIST

codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true
# Tell Launch Services about the bundle so Finder offers it in "Open With".
LSREG=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
[ -x "$LSREG" ] && "$LSREG" -f "$APP" >/dev/null 2>&1 || true
echo "Built $APP"
echo "Install:  cp -R \"$APP\" /Applications/"
