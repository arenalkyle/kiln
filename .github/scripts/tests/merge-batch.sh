#!/usr/bin/env bash
set -u

scripts=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Temp home, lock folder and settings: never the real ones.
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp" KILN_CHECK_SETTINGS="$tmp/check.env"
unset KILN_BUILD_HOST KILN_BUILD_SLOTS KILN_BUILD_RUNNERS KILN_PC_RUNNERS KILN_PC_SLOTS KILN_CARGO RUSTC_WRAPPER

mkdir "$HOME" "$tmp/bin" "$tmp/stand" "$tmp/real"
: > "$KILN_CHECK_SETTINGS"
cp "$scripts/merge-batch.sh" "$tmp/stand/"
cp "$scripts"/*.sh "$tmp/real/"

# Stand-in check.sh: records its arguments, prints STAND_LINE, exits STAND_CODE.
cat > "$tmp/stand/check.sh" <<'EOF'
#!/usr/bin/env bash
echo "$*" >> "$STAND_LOG"
[ -z "${STAND_LINE:-}" ] || echo "$STAND_LINE"
exit "${STAND_CODE:-0}"
EOF
for name in cargo ssh gh; do
    cat > "$tmp/bin/$name" <<EOF
#!/usr/bin/env bash
echo "\$*" >> "$tmp/$name.log"
EOF
    chmod +x "$tmp/bin/$name"
done
export PATH="$tmp/bin:$PATH" STAND_LOG="$tmp/stand.log"

result() {
    local case=$1 got=$2 want=$3
    if [ "$got" = "$want" ]; then
        echo "ok merge-batch $case"
    else
        echo "FAIL merge-batch $case: got [${got//$'\n'/; }], want [${want//$'\n'/; }]"
    fi
}

commit() {
    echo "$2" > "$1"
    git add "$1" && git commit -qm "$2"
}

# repo <case>: a repository on run/test with a branch feature; the logs start empty.
repo() {
    git init -q "$tmp/repo$1"
    cd "$tmp/repo$1" || exit 1
    git config user.name test
    git config user.email test@example.invalid
    git config core.autocrlf false
    git checkout -q -b run/test
    commit file base
    git checkout -q -b feature
    commit feature feature
    git checkout -q run/test
    out=$tmp/out$1
    : > "$STAND_LOG"
    : > "$tmp/cargo.log"
}

# batch <folder of merge-batch.sh>: sets code.
batch() {
    code=0
    KILN_MERGE_OUT="$out" timeout 120 bash "$1/merge-batch.sh" feature > "$tmp/output" 2>&1 || code=$?
}

first() {
    sed -n 1p "$out/result.md" 2>/dev/null
}

has() {
    grep -qF -- "$1" "$out/result.md" 2>/dev/null && echo yes || echo no
}

lines() {
    echo $(($(wc -l < "$1")))
}

repo 1
batch "$tmp/stand"
result 1 "$(first), exit $code, args $(cat "$STAND_LOG")" \
    "Result: green, exit 0, args --on build --workspace --steps fmt,clippy,test,doctest,smoke"

repo 2
STAND_LINE="FAIL doctest" STAND_CODE=1 batch "$tmp/stand"
result 2 "$(first), line $(has 'FAIL doctest')" "Result: FAILED, line yes"

repo 3
STAND_LINE="FAIL smoke" STAND_CODE=1 batch "$tmp/stand"
result 3 "$(first), line $(has 'FAIL smoke')" "Result: FAILED, line yes"

repo 4
batch "$tmp/real"
result 4 "$(first), said $(has 'no Linux machine'), cargo $(lines "$tmp/cargo.log")" \
    "Result: FAILED, said yes, cargo 0"

repo 5
commit feature conflict
batch "$tmp/stand"
result 5 "$(first), not run $(has '- not run'), calls $(lines "$STAND_LOG")" \
    "Result: FAILED, not run yes, calls 0"

repo 6
head=$(git rev-parse HEAD)
echo new > untracked
batch "$tmp/stand"
moved=no
[ "$(git rev-parse HEAD)" = "$head" ] || moved=yes
result 6 "exit $code, moved $moved, calls $(lines "$STAND_LOG")" "exit 2, moved no, calls 0"
