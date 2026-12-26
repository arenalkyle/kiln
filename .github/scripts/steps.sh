#!/usr/bin/env bash
set -u

usage() {
    echo "usage: steps.sh <workspace|crate,...> <step,...> [-- <nextest args>...]" >&2
    echo "steps: fmt, clippy, test, doctest, smoke, list" >&2
    exit 2
}

[ $# -ge 2 ] && [ -n "$1" ] && [ -n "$2" ] || usage
crates=$1
steps=$2
shift 2
nextest=()
if [ $# -gt 0 ]; then
    [ "$1" = -- ] || usage
    shift
    nextest=("$@")
fi

IFS=, read -r -a wanted <<< "$steps"
for step in "${wanted[@]}"; do
    case $step in
        fmt | clippy | test | doctest | smoke | list) ;;
        *) usage ;;
    esac
done

scope=()
names=()
case $crates in
    workspace) scope=(--workspace) ;;
    none) ;;
    *)
        IFS=, read -r -a names <<< "$crates"
        for name in "${names[@]}"; do scope+=(-p "$name"); done
        ;;
esac

# KILN_CARGO names the command run in place of cargo, such as a wrapper.
read -r -a cargo <<< "${KILN_CARGO:-cargo}"
failed=0
mkdir -p target/check || exit 1

has() {
    [ "$crates" = workspace ] || [[ ,$crates, == *,$1,* ]]
}

report() {
    case $1 in
        test | shape)
            grep -E '^ +Summary ' "$log"
            grep -E '^ +(FAIL|TIMEOUT|LEAK-FAIL|ABORT|SIG[A-Z]+) +\[' "$log" | sed -E 's/^ +//; s/\[[^]]*\] +(\([^)]*\) +)?//' | sort -u | head -40
            ;;
        smoke)
            grep -E '^=== smoke scenario|^SMOKE|^scenario\(s\)' "$log" | { [ "$2" = 0 ] && grep -E '^SMOKE' || cat; } | head -30
            [ "$2" = 0 ] || grep -E 'SMOKE FAIL|panicked at' "$log" | head -20
            ;;
    esac
    [ "$2" = 0 ] && return
    case $1 in
        build | clippy) grep -E -A8 '^(error|warning: unused)' "$log" | head -40 ;;
        fmt) head -30 "$log" ;;
    esac
    grep -qE '^error|FAIL|^Diff in' "$log" || tail -15 "$log"
}

run() {
    local name=$1 start=$SECONDS code=0 verdict=PASS
    shift
    log=target/check/$name.log
    "$@" > "$log" 2>&1 || code=$?
    if [ "$code" -ne 0 ]; then
        verdict=FAIL
        failed=1
    fi
    echo "== $name $verdict exit=$code secs=$((SECONDS - start)) log=$log"
    if [ "$name" = list ]; then cat "$log"; else report "$name" "$code"; fi
}

smoke() {
    if [ "$(uname -s)" != Linux ]; then
        echo "smoke: this step runs on Linux only"
        return 1
    fi
    "${cargo[@]}" build --workspace --locked || return
    rm -rf target/smoke
    mkdir -p target/smoke/config target/smoke/data || return
    local display=(-a)
    [ -z "${KILN_DISPLAY:-}" ] || display=(-n "$KILN_DISPLAY")
    KILN_CONFIG_DIR="$PWD/target/smoke/config" KILN_DATA_DIR="$PWD/target/smoke/data" RUST_LOG=info \
        xvfb-run "${display[@]}" -s "-screen 0 1280x1024x24" "${cargo[@]}" run -p kiln-app --locked -- --smoke
}

for step in "${wanted[@]}"; do
    case $step in
        fmt)
            case $crates in
                workspace) run fmt "${cargo[@]}" fmt --all --check ;;
                none) ;;
                *) run fmt "${cargo[@]}" fmt "${scope[@]}" --check ;;
            esac
            ;;
        clippy)
            [ "$crates" = none ] || run clippy "${cargo[@]}" clippy "${scope[@]}" --all-targets --locked -- -D warnings
            ;;
        test)
            rm -rf target/e2e
            [ "$crates" = none ] || run test "${cargo[@]}" nextest run "${scope[@]}" --locked ${nextest[@]+"${nextest[@]}"}
            has kiln-core || run shape "${cargo[@]}" nextest run --locked -p kiln-core --test deps --test shape
            ;;
        doctest)
            libraries=()
            for name in ${names[@]+"${names[@]}"}; do
                [ ! -f "crates/${name#kiln-}/src/lib.rs" ] || libraries+=(-p "$name")
            done
            [ "$crates" != workspace ] || libraries=(--workspace)
            [ ${#libraries[@]} -eq 0 ] || run doctest "${cargo[@]}" test "${libraries[@]}" --doc --locked
            ;;
        smoke)
            ! has kiln-app || run smoke smoke
            ;;
        list)
            [ "$crates" = none ] || run list "${cargo[@]}" nextest list "${scope[@]}" --locked
            ;;
    esac
done
exit "$failed"
