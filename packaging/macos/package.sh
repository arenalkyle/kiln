#!/usr/bin/env bash
# Usage: package.sh <version> <bin-dir> <out-dir>. Builds Kiln.app (ad-hoc signed) and a .dmg.
set -euo pipefail
version=$1 bin=$2 out=$3
stage=$(mktemp -d)
mkdir -p "$out"
bash "$(dirname "$0")/bundle.sh" "$version" "$bin" "$stage/Kiln.app"
ln -s /Applications "$stage/Applications"
hdiutil create -volname Kiln -srcfolder "$stage" -format UDZO -ov "$out/kiln-$version-macos-$(uname -m).dmg"
