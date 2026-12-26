#!/usr/bin/env bash
# Runs steps.sh for HEAD on the build machine. 75: all slots taken; 76: not reached, or failed before cargo.
set -u

usage() {
    echo "usage: remote.sh <workspace|crate,...> <step,...> [-- <nextest args>...]" >&2
    exit 2
}

[ $# -ge 2 ] || usage
here=$(cd "$(dirname "$0")" && pwd) || exit 76
. "$here/remote-lib.sh" || exit 76
[ -n "${KILN_BUILD_HOST:-}" ] || {
    echo "remote.sh: KILN_BUILD_HOST is not set" >&2
    exit 76
}

top=$(git rev-parse --show-toplevel) && sha=$(git -C "$top" rev-parse HEAD) || exit 76
lane=$(LC_ALL=C; name=${top##*/}; printf '%s' "${name//[!A-Za-z0-9_-]/-}")
[[ $lane == [A-Za-z0-9]* ]] || lane=x$lane

tmp=$(mktemp -d) || exit 76
trap 'rm -rf "$tmp"' EXIT
bundle="$lane-$$-$RANDOM.bundle"
git -C "$top" bundle create -q "$tmp/$bundle" HEAD || exit 76
# A relative path: a drive letter would read as a machine name.
(cd "$tmp" && scp -q "${remote_options[@]}" "./$bundle" "$KILN_BUILD_HOST:kiln-remote/incoming/$bundle") || exit 76

remote_session "$here/remote-run.sh" "$lane" "$sha" "$bundle" "${KILN_BUILD_SLOTS:-4}" "$@" | tee "$tmp/out"
code=${PIPESTATUS[0]}

if grep -qx 'kiln: cargo-start' "$tmp/out"; then
    case $code in
        0 | 1 | 2) exit "$code" ;;
    esac
    echo "remote.sh: connection lost: not checked (code $code)" >&2
    exit 1
fi
case $code in
    75 | 2) exit "$code" ;;
esac
echo "remote.sh: failed before cargo started (code $code)" >&2
exit 76
