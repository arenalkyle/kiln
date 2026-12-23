#!/usr/bin/env bash
# Usage: package.sh <version> <bin-dir> <out-dir>. Builds a .deb and a .tar.gz.
set -euo pipefail
version=$1
bin=$(realpath "$2")
mkdir -p "$3"
out=$(realpath "$3")
arch=$(dpkg --print-architecture)
stage=$(mktemp -d)
root="$stage/root"
# All three binaries in one folder: the app finds `kiln-hook` and `kiln` next to itself.
# The /usr/bin symlinks resolve back to it (current_exe follows them on Linux).
mkdir -p "$root/usr/lib/kiln" "$root/usr/bin" "$root/usr/share/applications" "$root/DEBIAN" "$stage/debian"
install -m 755 -s "$bin/kiln-desktop" "$bin/kiln" "$bin/kiln-hook" "$root/usr/lib/kiln/"
assets="$(cd "$(dirname "$0")/../../assets" && pwd)"
mkdir -p "$root/usr/share/icons" "$root/usr/share/doc/kiln"
cp -r "$assets/icons/hicolor" "$root/usr/share/icons/"
# Licences of the fonts built into kiln-desktop.
cp "$assets"/fonts/*.txt "$root/usr/share/doc/kiln/"
# And of Mermaid, built in too.
mermaid="$assets/../vendor/mermaid"
cp "$mermaid/LICENSE" "$root/usr/share/doc/kiln/Mermaid-LICENSE.txt"
cp "$mermaid/THIRD_PARTY_NOTICES" "$root/usr/share/doc/kiln/Mermaid-THIRD-PARTY-NOTICES.txt"
ln -s ../lib/kiln/kiln-desktop "$root/usr/bin/kiln-desktop"
ln -s ../lib/kiln/kiln "$root/usr/bin/kiln"
cat > "$root/usr/share/applications/kiln.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Kiln
Comment=Desktop app for agentic work
Exec=/usr/bin/kiln-desktop
Icon=kiln
StartupWMClass=kiln
Terminal=false
Categories=Development;
DESKTOP

# Linked libraries come from dpkg-shlibdeps; the ones loaded at run time are listed by hand.
printf 'Source: kiln\n\nPackage: kiln\nArchitecture: any\n' > "$stage/debian/control"
deps=$(cd "$stage" && dpkg-shlibdeps -O root/usr/lib/kiln/* | sed -n 's/^shlibs:Depends=//p')
cat > "$root/DEBIAN/control" <<CONTROL
Package: kiln
Version: $version
Architecture: $arch
Maintainer: Kiln <noreply@github.com>
Section: devel
Priority: optional
Depends: $deps, libvulkan1, libwayland-client0, libxkbcommon0, libxkbcommon-x11-0, libx11-xcb1
Recommends: git, mesa-vulkan-drivers, xdg-desktop-portal-gtk
Description: Desktop app for agentic work
 Runs CLI agents in its terminals, one Session per Ticket.
CONTROL
dpkg-deb --root-owner-group --build "$root" "$out/kiln-$version-linux-$arch.deb"

# For other distributions: unpack anywhere and keep the three files together.
mkdir -p "$stage/kiln-$version/licenses"
cp "$root"/usr/lib/kiln/* "$stage/kiln-$version/"
cp "$root"/usr/share/doc/kiln/*.txt "$stage/kiln-$version/licenses/"
tar -C "$stage" -czf "$out/kiln-$version-linux-$arch.tar.gz" "kiln-$version"
