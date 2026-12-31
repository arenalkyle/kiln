#!/usr/bin/env bash
# Usage: dev.sh [--no-open] [app arguments]. Use it on macOS in place of `cargo run -p kiln-app`:
# builds all three binaries, wraps them in target/debug/Kiln.app and opens that. A bare binary has
# no bundle, so macOS gives it no icon or notifications of its own and counts its permissions as
# the terminal's.
set -euo pipefail
cd "$(dirname "$0")/../.."
open=true
if [ "${1:-}" = --no-open ]; then open=false; shift; fi
cargo build -p kiln-app -p kiln-cli -p kiln-hook
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
bin="${CARGO_TARGET_DIR:-target}/debug"
KILN_DEV_BUNDLE=1 bash packaging/macos/bundle.sh "$version" "$bin" "$bin/Kiln.app"
echo "$bin/Kiln.app"
[ "$open" = true ] || exit 0
# `open` starts the app without this shell's environment, so pass Kiln's own variables on.
args=(-n "$bin/Kiln.app")
while IFS= read -r name; do args+=(--env "$name=${!name}"); done < <(compgen -e | grep '^KILN_' || true)
if [ $# -gt 0 ]; then args+=(--args "$@"); fi
open "${args[@]}"
