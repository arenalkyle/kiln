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
on=auto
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
            on=$2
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

args=("$crates" "$steps" ${rest[@]+"${rest[@]}"})
export KILN_BUILD_HOST KILN_BUILD_SLOTS

no_linux() {
    echo "check.sh: no Linux machine" >&2
    exit 1
}

# busy_runners <runner name>...: prints those of them that run a CI job now.
# Nothing when GitHub gives no answer: the run then starts.
busy_runners() {
    [ $# -gt 0 ] || return 0
    local busy name
    busy=$(timeout 15 gh api "repos/{owner}/{repo}/actions/runners" --paginate \
        --jq '.runners[] | select(.busy) | .name' 2>/dev/null 3>&-) || return 0
    for name in "$@"; do
        ! grep -qxF -- "$name" <<< "$busy" || echo "$name"
    done
}

# run_on <here|build|any>: waits until a machine takes the run and returns its code.
# A machine where CI runs is not tried.
# 76: the build machine dropped out and no other was asked for.
run_on() {
    local build= pc= said= code names ci message
    [ "$1" = here ] || build=1
    [ "$1" = build ] || pc=1
    while :; do
        ci=
        if [ -n "$build" ] && [ -n "$(busy_runners ${KILN_BUILD_RUNNERS:-})" ]; then
            ci="the build machine"
        elif [ -n "$build" ]; then
            code=0
            bash "$here/remote.sh" "${args[@]}" 3>&- || code=$?
            case $code in
                75) ;;
                76)
                    echo "check.sh: the build machine was not used: not reached, or it failed before cargo" >&3
                    [ -n "$pc" ] || return 76
                    build=
                    ;;
                *) return "$code" ;;
            esac
        fi
        if [ -n "$pc" ] && [ -n "$(busy_runners ${KILN_PC_RUNNERS:-})" ]; then
            ci="${ci:+$ci and }this PC"
        elif [ -n "$pc" ]; then
            code=0
            bash "$here/slot.sh" "${KILN_PC_SLOTS:-4}" bash "$here/steps.sh" "${args[@]}" 3>&- || code=$?
            [ "$code" = 75 ] || return "$code"
        fi
        names="this PC"
        [ -z "$build" ] || names="the build machine${pc:+ or this PC}"
        message="check.sh: waiting for a slot on $names${ci:+: CI runs on $ci}"
        if [ "$message" != "$said" ]; then
            echo "$message" >&3
            said=$message
        fi
        sleep "${KILN_POLL:-10}"
    done
}

# Committed changes that Linux alone cannot vouch for. With no base to compare with, yes.
windows_change() {
    local base files path pattern='cfg.*windows|target_os *= *"windows"'
    base=$(git merge-base HEAD origin/main 2>/dev/null) || return 0
    files=$(git -c core.quotepath=off diff --name-only --no-renames "$base" HEAD) || return 0
    ! grep -qE '^crates/app/src/(phone/|e2e/phone\.rs$)|(^|/)(Cargo\.toml|Cargo\.lock|rust-toolchain\.toml)$' <<< "$files" || return 0
    while IFS= read -r path; do
        [[ $path != *.rs ]] || ! git show "HEAD:$path" 2>/dev/null | grep -qE "$pattern" || return 0
    done <<< "$files"
    git diff -U0 --no-renames "$base" HEAD -- '*.rs' | grep -E '^[-+]' | grep -vE '^(\+\+\+|---) ' | grep -qE "$pattern"
}

# Both machines at once; red if either is. A build machine that drops out leaves the PC's result.
both() {
    local log pid code=0 pc_code=0
    log=$(mktemp) || return 1
    echo "check.sh: the change matters on Windows: checking on the build machine and this PC"
    run_on here > "$log" 2>&1 &
    pid=$!
    run_on build || code=$?
    wait "$pid" || pc_code=$?
    echo "== this PC"
    cat "$log"
    rm -f "$log"
    [ "$code" = 0 ] || [ "$code" = 76 ] || return "$code"
    return "$pc_code"
}

# Only a commit is sent to the build machine.
dirty=
[ -z "$(git status --porcelain)" ] || dirty=1
exec 3>&1
code=0
case $on in
    here) run_on here || code=$? ;;
    build)
        [ -n "${KILN_BUILD_HOST:-}" ] || no_linux
        [ -z "$dirty" ] || {
            echo "check.sh: uncommitted changes: commit first" >&2
            exit 1
        }
        run_on build || code=$?
        [ "$code" != 76 ] || no_linux
        ;;
    auto)
        if [ -z "${KILN_BUILD_HOST:-}" ] || [ -n "$dirty" ]; then
            run_on here || code=$?
        elif windows_change; then
            both || code=$?
        else
            run_on any || code=$?
        fi
        ;;
esac
exit "$code"
