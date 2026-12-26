#!/usr/bin/env bash
# Runs <command> holding one of <count> slots on this machine; exit 75 when all are taken.
set -u

usage() {
    echo "usage: slot.sh <count> <command> [<arg>...]" >&2
    exit 2
}

[ $# -ge 2 ] && [[ $1 =~ ^[1-9][0-9]*$ ]] || usage
count=$1
shift

export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" NEXTEST_TEST_THREADS="${NEXTEST_TEST_THREADS:-4}"
export KILN_SLOT_PREFIX="${KILN_SLOT_PREFIX:-kiln-cargo-slot}"

if command -v flock > /dev/null; then
    # The server starts before the lock, so it never holds a slot.
    case ${RUSTC_WRAPPER:-} in
        sccache | */sccache)
            "$RUSTC_WRAPPER" --start-server > /dev/null 2>&1 < /dev/null ||
                "$RUSTC_WRAPPER" --show-stats > /dev/null 2>&1 || unset RUSTC_WRAPPER
            ;;
    esac
    for ((n = 0; n < count; n++)); do
        # Descriptor 9 stays open in the command and its children.
        exec 9> "${XDG_RUNTIME_DIR:-/tmp}/$KILN_SLOT_PREFIX-$n" || exit 1
        ! flock -n 9 || exec nice -n 10 "$@"
        exec 9>&-
    done
    exit 75
fi

# The program's file: `command -v` would name a builtin such as `true`.
command=$(type -P "$1") || {
    echo "slot.sh: $1: command not found" >&2
    exit 127
}
shift
export KILN_SLOT_BASH="$(cygpath -w "$BASH")"
exec powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$(dirname "$0")/slot.ps1")" \
    "$count" "$(cygpath -wa "$command")" "$@"
