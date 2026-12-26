#!/usr/bin/env bash
# Copies the Linux screenshot baselines that the last test run of this worktree's lane on the build machine
# found differing into crates/app/e2e/linux, and commits nothing.
# Exit: 0 copied or nothing differs; 2 usage; 3 refused; 4 no Linux machine or transfer failed;
# 5 a named image was not rewritten; else the bless run's code.

bless_usage() {
    echo "usage: bless.sh (no arguments); run it in the worktree, after a check.sh --on build --steps test" >&2
}

# bless_list <log file>: "T <test>", "I <image>" and "O <other failure>" lines; 3 when the log cannot be used.
bless_list() {
    local log=$1 first="run check.sh --on build --steps test first"
    grep -qE '^ +Summary \[' "$log" || {
        echo "refused: test.log has no Summary line (the build failed or the run was cut off); $first" >&2
        return 3
    }
    grep -qE '^ +[A-Z][A-Z0-9 +-]* +\[ *[<>]? *[0-9.]+s\] +(\([^)]*\) +)?kiln-app(::[^ ]+)? +[^ ]+$' "$log" || {
        echo "refused: test.log has no kiln-app test line; $first" >&2
        return 3
    }
    awk '
        /^ +Summary \[/ { cur = ""; next }
        /^ +[A-Z][A-Z0-9 +-]* +\[ *[<>]? *[0-9.]+s\]/ {
            cur = ""
            if ($1 ~ /^(FAIL|TIMEOUT|LEAK-FAIL|ABORT|SIG[A-Z]+)$/) { cur = $(NF - 1) " " $NF; if (!(cur in failed)) { failed[cur] = $1; order[++n] = cur } }
            next
        }
        cur == "" { next }
        /^ +[A-Za-z0-9_-]+: ([0-9]+ pixels differ|size differs) from e2e\/linux\/[A-Za-z0-9_-]+\.png/ {
            match($0, /e2e\/linux\/[A-Za-z0-9_-]+\.png/)
            print "I " substr($0, RSTART + 10, RLENGTH - 10)
            named[cur] = 1
            next
        }
        /^ +(no baseline e2e\/|[A-Za-z0-9_-]+: two captures)/ { sub(/^ +/, ""); extra[cur] = extra[cur] "O     " $0 "\n"; next }
        panic[cur] { sub(/^ +/, ""); why[cur] = $0; panic[cur] = 0; next }
        / panicked at / && !(cur in why) { panic[cur] = 1 }
        END {
            for (i = 1; i <= n; i++) {
                t = order[i]; split(t, p, " ")
                if (t in named) print "T " p[2]
                else { print "O " failed[t] " " t; if (why[t] != "" && !(t in extra)) print "O     " why[t] }
                if (t in extra) { if (t in named) print "O " failed[t] " " t " (also)"; printf "%s", extra[t] }
            }
        }
    ' "$log" || return 4
}

# Runs inside the slot on the build machine: <lane folder> <sha> <stage name>.
bless_inside() {
    local L=$1 sha=$2 stage=$3 first="run check.sh --on build --steps test first"
    local src=$L/src log=$L/src/target/check/test.log run=$L/src/target/check/bless.log
    local head since list others filter image rc=0
    local -a tests images

    [ -d "$src/.git" ] || { echo "refused: the lane has no source on the build machine; $first" >&2; return 3; }
    cd "$src" || return 4
    head=$(git rev-parse HEAD)
    [ "$head" = "$sha" ] || { echo "refused: the lane's head is $head, not this worktree's HEAD ($sha); $first" >&2; return 3; }
    [ -f "$log" ] || { echo "refused: there is no test.log; $first" >&2; return 3; }
    # The oldest reflog entry of the run of entries at HEAD is when this commit was checked out.
    since=$(git reflog --date=unix --format='%H %gd' HEAD | awk -v h="$head" '$1 != h {exit} {t = $2} END {gsub(/[^0-9]/, "", t); print t}')
    [ -n "$since" ] && [ "$(stat -c %Y "$log")" -ge "$since" ] ||
        { echo "refused: test.log is older than the checkout of $sha, so it is from another commit; $first" >&2; return 3; }

    list=$(bless_list "$log") || return
    mapfile -t tests < <(sed -n 's/^T //p' <<< "$list" | sort -u)
    mapfile -t images < <(sed -n 's/^I //p' <<< "$list" | sort -u)
    others=$(sed -n 's/^O //p' <<< "$list")
    if [ -n "$others" ]; then
        echo "NOT BLESSED, other failures in test.log (fix these yourself):"
        printf '%s\n' "$others"
    fi
    if [ ${#images[@]} = 0 ]; then
        echo "no screenshot differs in test.log: nothing to bless"
        return 0
    fi
    printf 'blessing: %s\n' "${tests[@]}"

    trap 'git checkout -q -f HEAD -- . && git clean -qfd || echo "WARNING: could not clean $PWD" >&2' EXIT
    git checkout -q -f HEAD -- . && git clean -qfd || return 4
    filter=$(printf '|test(=%s)' "${tests[@]}")
    KILN_E2E_BLESS=1 cargo nextest run --workspace --locked -E "package(kiln-app) & (${filter:1})" > "$run" 2>&1 || rc=$?
    grep -E '^ +Summary ' "$run" || true
    if [ "$rc" != 0 ]; then
        echo "bless run failed exit=$rc, nothing copied; log on the build machine: $run" >&2
        grep -E -A8 '^ +(FAIL|TIMEOUT|ABORT|SIG[A-Z]+) +\[|^error' "$run" | head -30 >&2
        return "$rc"
    fi

    mkdir -p "$L/$stage" || return 4
    for image in "${images[@]}"; do
        if [ -n "$(git status --porcelain -- "crates/app/e2e/linux/$image")" ]; then
            cp "crates/app/e2e/linux/$image" "$L/$stage/" || return 4
        else
            echo "not rewritten by the bless run: $image" >&2
            rc=5
        fi
    done
    return "$rc"
}

# Sent after remote-slot.sh: <lane> <sha> <stage name> <slots>.
bless_remote() {
    local lane=$1 sha=$2 stage=$3 slots=$4
    in_slot "$slots" "$lane" bash -c "$(declare -f bless_list bless_inside); bless_inside \"\$@\"" bless_inside \
        "$D/lanes/$lane" "$sha" "$stage"
}

bless_main() {
    local here settings top sha lane stage dir image code=0 said= count=0
    [ $# -eq 0 ] || {
        bless_usage
        return 2
    }
    here=$(cd "$(dirname "$0")" && pwd) || return 4

    # The machine's own settings, as check.sh reads them.
    settings=${KILN_CHECK_SETTINGS:-$HOME/.config/kiln-dev/check.env}
    [ ! -f "$settings" ] || . "$settings"
    [ -n "${KILN_BUILD_HOST:-}" ] || {
        echo "bless.sh: no Linux machine: KILN_BUILD_HOST is not set" >&2
        return 4
    }
    export KILN_BUILD_HOST
    . "$here/remote-lib.sh" || return 4

    top=$(git rev-parse --show-toplevel) && sha=$(git rev-parse HEAD) || {
        echo "refused: not in a worktree with a commit" >&2
        return 3
    }
    lane=$(lane_name "$top")
    stage="bless-$$-$RANDOM"
    echo "lane=$lane sha=$sha"

    bless_tmp=$(mktemp -d) || return 4
    trap 'rm -rf "$bless_tmp"' EXIT
    {
        declare -f bless_list bless_inside bless_remote
        echo 'bless_remote "$@"; exit $?'
    } > "$bless_tmp/remote.sh" || return 4

    while :; do
        code=0
        remote_session "$bless_tmp/remote.sh" "$lane" "$sha" "$stage" "${KILN_BUILD_SLOTS:-4}" || code=$?
        [ "$code" = 75 ] || break
        [ -n "$said" ] || {
            echo "waiting: all slots are busy"
            said=1
        }
        sleep "${KILN_POLL:-10}"
    done
    case $code in
        0 | 5) ;;
        76)
            echo "bless.sh: no Linux machine: the connection failed" >&2
            return 4
            ;;
        *) return "$code" ;;
    esac

    dir=kiln-remote/lanes/$lane/$stage
    ssh "${remote_options[@]}" "$KILN_BUILD_HOST" \
        "if [ -d $dir ]; then tar -C $dir -cf - . && rm -rf $dir; else tar -cf - -T /dev/null; fi" \
        < /dev/null > "$bless_tmp/images.tar" || return 4
    mkdir "$bless_tmp/images" && tar -C "$bless_tmp/images" -xf "$bless_tmp/images.tar" || return 4
    for image in "$bless_tmp/images"/*.png; do
        [ -e "$image" ] || continue
        mkdir -p "$top/crates/app/e2e/linux" && cp "$image" "$top/crates/app/e2e/linux/" || return 4
        echo "copied: $top/crates/app/e2e/linux/${image##*/}"
        count=$((count + 1))
    done
    echo "done exit=$code images=$count (nothing committed)"
    return "$code"
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
    set -uo pipefail
    bless_main "$@"
    exit
fi
