#!/usr/bin/env bash
# Sent after remote-slot.sh: <lane> <sha> <bundle name> <slots> then the arguments of steps.sh.

# Runs inside the slot: checks the shipped commit out, then runs its own steps.sh.
inside() {
    local src=$1 sha=$2 bundle=$3
    shift 3
    [ -d "$src/.git" ] || git init -q "$src" || exit 1
    cd "$src" || exit 1
    git fetch -q "$bundle" HEAD && git checkout -q -f --detach FETCH_HEAD && git clean -qfd || exit 1
    [ "$(git rev-parse HEAD)" = "$sha" ] || {
        echo "remote-run.sh: the checkout is not $sha" >&2
        exit 1
    }
    rm -f "$bundle"
    find "${bundle%/*}" -maxdepth 1 -name '*.bundle' -mmin +1440 -delete
    echo "kiln: cargo-start"
    exec bash .github/scripts/steps.sh "$@"
}

main() {
    local lane=$1 sha=$2 bundle=$D/incoming/$3 slots=$4 code=0
    shift 4
    in_slot "$slots" "$lane" bash -c "$(declare -f inside); inside \"\$@\"" inside \
        "$D/lanes/$lane/src" "$sha" "$bundle" "$@" || code=$?
    [ "$code" != 75 ] || rm -f "$bundle"
    return "$code"
}

main "$@"; exit $?
