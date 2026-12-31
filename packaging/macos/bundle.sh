#!/usr/bin/env bash
# Usage: bundle.sh <version> <bin-dir> <Kiln.app>. Builds the signed app bundle; package.sh and
# dev.sh call it. KILN_SIGN_IDENTITY names a certificate to use in place of an ad-hoc signature.
set -euo pipefail
version=$1 bin=$2 bundle=$3
rm -rf "$bundle"
app="$bundle/Contents"
mkdir -p "$app/MacOS" "$app/Resources"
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
# Signed helpers first, then the bundle: without a sealed bundle macOS calls a downloaded app
# "damaged". Ad-hoc by default and not notarized, so Gatekeeper still asks once.
identity=${KILN_SIGN_IDENTITY:--}
sign=(codesign --force --sign "$identity")
"${sign[@]}" "$app/MacOS/kiln" "$app/MacOS/kiln-hook"
if [ "$identity" = - ] && [ -n "${KILN_DEV_BUNDLE:-}" ]; then
    # An ad-hoc signature is known by its hash, which each build changes, so macOS forgets the
    # permissions given to the last one. Known by its identifier, a dev build stays the same app.
    # Never for a release: any program could then claim Kiln's permissions.
    sign+=(--requirements '=designated => identifier "dev.kiln.app"')
fi
"${sign[@]}" "$bundle"
codesign --verify --deep --strict "$bundle"
