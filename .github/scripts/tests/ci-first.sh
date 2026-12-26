#!/usr/bin/env bash
set -u

scripts=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Temp slot names, lock folder, home and settings: never the real ones.
export KILN_SLOT_PREFIX="kiln-ci-first-test-$$-$RANDOM" XDG_RUNTIME_DIR="$tmp" HOME="$tmp/home"
export KILN_CHECK_SETTINGS="$tmp/check.env" KILN_POLL=1
unset KILN_BUILD_HOST KILN_BUILD_SLOTS KILN_PC_SLOTS KILN_CARGO RUSTC_WRAPPER

# Made-up runners of the two machines.
build_runners="kiln-linux-1 kiln-linux-2"
pc_runners="kiln-win-1 kiln-win-2 kiln-win-3"
box="box-$$"
export KILN_BUILD_HOST="$box" KILN_BUILD_RUNNERS="$build_runners" KILN_PC_RUNNERS="$pc_runners"

mkdir "$HOME" "$tmp/bin" "$tmp/stand"
cp "$scripts"/*.sh "$scripts"/*.ps1 "$tmp/stand/"

# Stand-in remote.sh: each call takes the next code; the last one stays.
cat > "$tmp/stand/remote.sh" <<'EOF'
#!/usr/bin/env bash
echo "$*" >> "$REMOTE_LOG"
code=$(head -1 "$REMOTE_CODES")
[ "$(wc -l < "$REMOTE_CODES")" -le 1 ] || sed -i 1d "$REMOTE_CODES"
exit "$code"
EOF
cat > "$tmp/bin/cargo" <<'EOF'
#!/usr/bin/env bash
echo "$*" >> "$CARGO_LOG"
EOF
# Stand-in gh: each call takes the next line of busy names; the last one stays.
cat > "$tmp/bin/gh" <<'EOF'
#!/usr/bin/env bash
echo "$*" >> "$GH_LOG"
[ -z "${GH_FAIL:-}" ] || exit 1
names=$(head -1 "$GH_BUSY")
[ "$(wc -l < "$GH_BUSY")" -le 1 ] || sed -i 1d "$GH_BUSY"
[ -z "$names" ] || printf '%s\n' $names
EOF
chmod +x "$tmp/bin/cargo" "$tmp/bin/gh"
export PATH="$tmp/bin:$PATH" CARGO_LOG="$tmp/cargo.log" REMOTE_LOG="$tmp/remote.log" \
    REMOTE_CODES="$tmp/codes" GH_LOG="$tmp/gh.log" GH_BUSY="$tmp/busy"

result() {
    local case=$1 got=$2 want=$3
    if [ "$got" = "$want" ]; then
        echo "ok ci-first $case"
    else
        echo "FAIL ci-first $case: got [${got//$'\n'/; }], want [${want//$'\n'/; }]"
    fi
}

git init -q "$tmp/repo"
cd "$tmp/repo" || exit 1
git config user.name test
git config user.email test@example.invalid
git config core.autocrlf false
mkdir -p crates/core/src
printf '[package]\nname = "kiln-core"\n' > crates/core/Cargo.toml
echo '// core' > crates/core/src/lib.rs
echo '/target/' > .gitignore
git add .&& git commit -qm base
git update-ref refs/remotes/origin/main HEAD

# check: sets code; the logs start empty.
check() {
    : > "$CARGO_LOG"
    : > "$REMOTE_LOG"
    : > "$GH_LOG"
    code=0
    timeout 120 bash "$tmp/stand/check.sh" -p kiln-core --steps fmt > "$tmp/out" 2>&1 || code=$?
}

lines() {
    echo $(($(wc -l < "$1")))
}

said() {
    echo $(($(grep -c -- "$1" "$tmp/out")))
}

ran() {
    echo "$code, there $(lines "$REMOTE_LOG"), here $(lines "$CARGO_LOG")"
}

codes() {
    printf '%s\n' "$@" > "$REMOTE_CODES"
}

busy() {
    printf '%s\n' "$@" > "$GH_BUSY"
}

codes 0
busy kiln-linux-2
check
result 1 "$(ran)" "0, there 0, here 1"

# The build machine's slots are taken for the first two tries.
codes 75 75 0
busy kiln-win-3
check
result 2 "$(ran), said $(said 'CI runs on this PC')" "0, there 3, here 0, said 1"

# Both are busy for the first try, which asks once about each.
codes 0
busy "kiln-linux-1 kiln-win-1" "kiln-linux-1 kiln-win-1" ""
check
result 3 "$(ran), asked $(lines "$GH_LOG"), said $(said 'CI runs on the build machine and this PC')" \
    "0, there 1, here 0, asked 3, said 1"

codes 0
busy "kiln-linux-1 kiln-win-1"
GH_FAIL=1 check
result 4 "$(ran), asked $(lines "$GH_LOG"), said $(said waiting)" "0, there 1, here 0, asked 1, said 0"

codes 0
KILN_BUILD_RUNNERS= KILN_PC_RUNNERS= check
result 5 "$(ran), asked $(lines "$GH_LOG"), said $(said waiting)" "0, there 1, here 0, asked 0, said 0"

# Another machine's runner, one with a longer name than one of these among them.
codes 0
busy "other-box-1 kiln-linux-10"
check
result 6 "$(ran), asked $(lines "$GH_LOG"), said $(said waiting)" "0, there 1, here 0, asked 1, said 0"
