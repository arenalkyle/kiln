#!/usr/bin/env bash
set -u

usage() {
    echo "usage: check.sh [-p <crate>]... [--workspace] [--steps <step,...>] [--on auto|here|build] [-- <nextest args>...]" >&2
    exit 2
}

here=$(cd "$(dirname "$0")" && pwd) || exit 1
. "$here/documents.sh"

# The machine's own settings: slots, compile cache, resource compiler.
settings=${KILN_CHECK_SETTINGS:-$HOME/.config/kiln-dev/check.env}
[ ! -f "$settings" ] || . "$settings"
case ${KILN_CARGO:-} in
    *cargo-slot*)
        echo "check.sh: unsetting KILN_CARGO: cargo-slot would take a second slot inside this one" >&2
        unset KILN_CARGO
        ;;
esac

packages=()
workspace=
steps=fmt,clippy,test
rest=()
while [ $# -gt 0 ]; do
    case $1 in
        -p)
            [ $# -ge 2 ] || usage
            packages+=("$2")
            shift 2
            ;;
        --workspace)
            workspace=1
            shift
            ;;
        --steps)
            [ $# -ge 2 ] || usage
            steps=$2
            shift 2
            ;;
        --on)
            [ $# -ge 2 ] || usage
            case $2 in auto | here | build) ;; *) usage ;; esac
            shift 2
            ;;
        --)
            rest=("$@")
            break
            ;;
        *) usage ;;
    esac
done

top=$(git rev-parse --show-toplevel) || exit 2
cd "$top" || exit 1

narrow() {
    local base changed path kind folders folder toml name dep set=" " grown=1 all=1
    base=$(git merge-base HEAD origin/main 2>/dev/null) || return 1
    changed=$(git -c core.quotepath=off diff --name-only --no-renames "$base" &&
        git -c core.quotepath=off ls-files --others --exclude-standard) || return 1

    while IFS= read -r path; do
        [ -n "$path" ] || continue
        kind=$(document_kind "$path")
        case $kind in
            document) continue ;;
            "crate "*) folders=${kind//crate /} ;;
            *)
                case $path in
                    crates/*/*)
                        folders=${path#crates/}
                        folders=${folders%%/*}
                        [ "$path" != "crates/$folders/Cargo.toml" ] || return 1
                        ;;
                    *) return 1 ;;
                esac
                ;;
        esac
        for folder in $folders; do
            [ -f "crates/$folder/Cargo.toml" ] || return 1
            [[ $set == *" kiln-$folder "* ]] || set="${set}kiln-$folder "
        done
    done <<< "$changed"

    if [ "$set" = " " ]; then
        crates=none
        return 0
    fi

    while [ "$grown" = 1 ]; do
        grown=0
        for toml in crates/*/Cargo.toml; do
            name=${toml#crates/}
            name=kiln-${name%/Cargo.toml}
            [[ $set != *" $name "* ]] || continue
            for dep in $(sed -nE \
                -e 's/^[[:space:]]*(kiln-[a-z0-9_-]+)[[:space:]]*[.=].*/\1/p' \
                -e 's/^\[.*dependencies\.(kiln-[a-z0-9_-]+)\].*/\1/p' "$toml"); do
                if [[ $set == *" $dep "* ]]; then
                    set="$set$name "
                    grown=1
                    break
                fi
            done
        done
    done

    for toml in crates/*/Cargo.toml; do
        name=${toml#crates/}
        [[ $set == *" kiln-${name%/Cargo.toml} "* ]] || all=0
    done
    [ "$all" = 0 ] || return 1
    crates=$(printf '%s\n' $set | LC_ALL=C sort | paste -sd, -)
}

if [ -n "$workspace" ]; then
    crates=workspace
elif [ ${#packages[@]} -gt 0 ]; then
    crates=$(IFS=,; echo "${packages[*]}")
else
    narrow || crates=workspace
fi

waiting=
while :; do
    code=0
    bash "$here/slot.sh" "${KILN_PC_SLOTS:-4}" bash "$here/steps.sh" "$crates" "$steps" ${rest[@]+"${rest[@]}"} || code=$?
    [ "$code" = 75 ] || exit "$code"
    [ -n "$waiting" ] || echo "check.sh: waiting for a slot on this PC"
    waiting=1
    sleep "${KILN_POLL:-10}"
done
