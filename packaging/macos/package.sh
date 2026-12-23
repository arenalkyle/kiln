#!/usr/bin/env bash
# Usage: package.sh <version> <bin-dir> <out-dir>. Builds Kiln.app and a .dmg (unsigned).
set -euo pipefail
version=$1 bin=$2 out=$3
stage=$(mktemp -d)
app="$stage/Kiln.app/Contents"
mkdir -p "$app/MacOS" "$app/Resources" "$out"
assets="$(cd "$(dirname "$0")/../../assets" && pwd)"
cp "$assets/icons/kiln.icns" "$app/Resources/"
# Licences of the fonts built into kiln-desktop.
cp "$assets"/fonts/*.txt "$app/Resources/"
# And of Mermaid, built in too.
mermaid="$assets/../vendor/mermaid"
cp "$mermaid/LICENSE" "$app/Resources/Mermaid-LICENSE.txt"
cp "$mermaid/THIRD_PARTY_NOTICES" "$app/Resources/Mermaid-THIRD-PARTY-NOTICES.txt"
# All three binaries in one folder: the app finds `kiln-hook` and `kiln` next to itself.
install -m 755 "$bin/kiln-desktop" "$bin/kiln" "$bin/kiln-hook" "$app/MacOS/"
cat > "$app/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Kiln</string>
  <key>CFBundleDisplayName</key><string>Kiln</string>
  <key>CFBundleIdentifier</key><string>dev.kiln.app</string>
  <key>CFBundleExecutable</key><string>kiln-desktop</string>
  <key>CFBundleIconFile</key><string>kiln</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$app/Info.plist"
ln -s /Applications "$stage/Applications"
hdiutil create -volname Kiln -srcfolder "$stage" -format UDZO -ov "$out/kiln-$version-macos-$(uname -m).dmg"
