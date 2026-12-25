#!/usr/bin/env bash
# Targeted checks for one package: fmt, clippy and nextest, with the time of each.
# Usage: check.sh <package> [nextest filter...]
# All three run even after a failure; the exit code is non-zero if any failed.
# KILN_CARGO names the command run in place of cargo, such as a wrapper.

if [ $# -lt 1 ]; then
    echo "usage: check.sh <package> [nextest filter...]" >&2
    exit 2
fi
package=$1
shift

read -r -a cargo <<< "${KILN_CARGO:-cargo}"
failed=0

step() {
    local name=$1 start=$SECONDS code=0
    shift
    "${cargo[@]}" "$@" || code=$?
    echo "check: $name exit $code in $((SECONDS - start)) s"
    [ "$code" -eq 0 ] || failed=1
}

step fmt fmt --all --check
step clippy clippy -p "$package" --all-targets -- -D warnings
step nextest nextest run -p "$package" "$@"
exit "$failed"
