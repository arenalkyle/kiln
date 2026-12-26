#!/usr/bin/env bash
set -u

scripts=$(cd "$(dirname "$0")/.." && pwd)
root=$(cd "$scripts/../.." && pwd)
tmp=$(mktemp -d)
home=
holder=
run=
cleanup() {
    exec 7>&-
    rm -f "$tmp/release"
    wait 2>/dev/null
    rm -rf "$tmp" ${home:+"$home"}
}
trap cleanup EXIT

# Temp slot names, lock folder, home and settings: never the real ones.
export KILN_SLOT_PREFIX="kiln-overflow-test-$$-$RANDOM" XDG_RUNTIME_DIR="$tmp" HOME="$tmp/home"
export KILN_CHECK_SETTINGS="$tmp/check.env" KILN_POLL=1
unset KILN_BUILD_HOST KILN_BUILD_SLOTS KILN_PC_SLOTS KILN_CARGO RUSTC_WRAPPER

box="box-$$"
mkdir "$HOME" "$tmp/bin" "$tmp/stand" "$tmp/real"
cp "$scripts"/*.sh "$scripts"/*.ps1 "$tmp/stand/"
cp "$scripts"/*.sh "$scripts"/*.ps1 "$tmp/real/"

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
# Stand-ins for the two connection programs: the first line sent is the `set --` line.
cat > "$tmp/bin/ssh" <<'EOF'
#!/usr/bin/env bash
IFS= read -r line
eval "$line"
echo "${4:-}" >> "$SSH_LOG"
[ -z "${SSH_MARK:-}" ] || echo 'kiln: cargo-start'
exit "${SSH_CODE:-0}"
EOF
printf '#!/usr/bin/env bash\n' > "$tmp/bin/scp"
chmod +x "$tmp/bin/cargo" "$tmp/bin/ssh" "$tmp/bin/scp"
export PATH="$tmp/bin:$PATH" CARGO_LOG="$tmp/cargo.log" REMOTE_LOG="$tmp/remote.log" \
    REMOTE_CODES="$tmp/codes" SSH_LOG="$tmp/ssh.log"

result() {
    local case=$1 got=$2 want=$3
    if [ "$got" = "$want" ]; then
        echo "ok overflow $case"
    else
        echo "FAIL overflow $case: got [${got//$'\n'/; }], want [${want//$'\n'/; }]"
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
git add . && git commit -qm base
git update-ref refs/remotes/origin/main HEAD

# check <folder of scripts> [<arg>...]: sets code; the logs start empty.
check() {
    local folder=$1
    shift
    : > "$CARGO_LOG"
    : > "$REMOTE_LOG"
    : > "$SSH_LOG"
    code=0
    timeout 120 bash "$tmp/$folder/check.sh" -p kiln-core --steps fmt "$@" > "$tmp/out" 2>&1 || code=$?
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

export KILN_BUILD_HOST="$box"
codes 0
check stand
result 1 "$(ran)" "0, there 1, here 0"

codes 75
check stand
result 2 "$(ran)" "0, there 1, here 1"

export SSH_CODE=255
check real
result 3 "$code, sent $(lines "$SSH_LOG"), here $(lines "$CARGO_LOG"), said $(said 'build machine was not used')" \
    "0, sent 1, here 1, said 1"

export SSH_CODE=1
check real
result 4 "$code, sent $(lines "$SSH_LOG"), here $(lines "$CARGO_LOG"), said $(said 'build machine was not used')" \
    "0, sent 1, here 1, said 1"
unset SSH_CODE

codes 0
KILN_BUILD_HOST= check stand
result 5 "$(ran)" "0, there 0, here 1"

# The PC's only slot is held until the run has ended.
echo 'export KILN_PC_SLOTS=1' > "$KILN_CHECK_SETTINGS"
touch "$tmp/release"
bash "$scripts/slot.sh" 1 bash -c 'touch "$1"; while [ -e "$2" ]; do sleep 0.2; done' \
    _ "$tmp/held" "$tmp/release" > "$tmp/hold.log" 2>&1 &
holder=$!
while [ ! -e "$tmp/held" ] && kill -0 "$holder" 2>/dev/null; do sleep 0.1; done
codes 75 75 0
check stand
result 6 "$(ran), said $(said 'waiting for a slot on the build machine or this PC')" "0, there 3, here 0, said 1"
rm -f "$tmp/release"
wait "$holder"
rm "$KILN_CHECK_SETTINGS"

codes 1
check stand
result 7 "$(ran)" "1, there 1, here 0"

printf '#[cfg(windows)]\nfn only() {}\n' > crates/core/src/win.rs
git add . && git commit -qm windows
codes 0
check stand
got=$(ran)
git reset -q HEAD~1
check stand
result 8 "$got; $(ran)" "0, there 1, here 1; 0, there 0, here 1"
rm crates/core/src/win.rs

got=
for status in 255 137; do
    SSH_MARK=1 SSH_CODE=$status check real
    got="$got$code, here $(lines "$CARGO_LOG"), said $(said 'connection lost: not checked'); "
done
result 9 "$got" "1, here 0, said 1; 1, here 0, said 1; "

echo 'export KILN_BUILD_SLOTS=2' > "$KILN_CHECK_SETTINGS"
SSH_MARK=1 check real
result "slots setting" "$code, [$(cat "$SSH_LOG")], here $(lines "$CARGO_LOG")" "0, [2], here 0"
rm "$KILN_CHECK_SETTINGS"

KILN_BUILD_HOST= check stand --on build
result "on build without a host" "$(ran), said $(said 'no Linux machine')" "1, there 0, here 0, said 1"

# The build machine's side, on this machine: Linux only.
why=
if ! command -v flock > /dev/null; then
    why="no flock"
elif ! unshare --user --map-current-user --mount --keep-caps --pid --fork --kill-child --mount-proc true 2> /dev/null; then
    why="unshare fails"
fi
if [ -n "$why" ]; then
    for name in "in_slot busy" "in_slot stdin closed" "in_slot silence"; do
        if [ "${KILN_NO_SKIP:-}" = 1 ]; then
            echo "FAIL overflow $name: $why"
        else
            echo "ok overflow $name (skipped: $why)"
        fi
    done
    exit 0
fi

# Not under /tmp, which a run replaces with its own.
mkdir -p "$root/target"
home=$(mktemp -d "$root/target/overflow-home.XXXXXX")
D=$home/kiln-remote
mkdir -p "$D/bin"
printf 'D=$HOME/kiln-remote\nexport PATH=$D/bin:$PATH\n' > "$D/env.sh"
# Each sleeper holds a lock of its own for as long as it lives, one in a session of its own.
printf '#!/usr/bin/env bash\nsetsid flock "$1" sleep 300 &\nexec flock "$2" sleep 300\n' > "$D/bin/cargo"
chmod +x "$D/bin/cargo"
mkfifo "$home/stdin"

slot_run() {
    HOME=$home bash -c '. "$1/remote-slot.sh" || exit 1; shift; in_slot "$@"' _ "$tmp/real" "$@"
}

free() {
    [ ! -e "$1" ] || flock -n "$1" true
}

# Starts a run whose stdin stays open on descriptor 7; returns when both sleepers hold their locks.
start() {
    rm -f "$D/child" "$D/main"
    slot_run 1 a cargo "$D/child" "$D/main" < "$home/stdin" > "$tmp/run.log" 2>&1 &
    run=$!
    exec 7> "$home/stdin"
    local tries=100
    while { free "$D/child" || free "$D/main"; } && [ "$tries" -gt 0 ]; do
        tries=$((tries - 1))
        sleep 0.1
    done
    [ "$tries" -gt 0 ] || echo "FAIL overflow in_slot: the run never started: $(tail -3 "$tmp/run.log")"
}

# ended: waits for the slot, then says whether both sleepers were gone by then.
ended() {
    local from=$SECONDS gone=gone
    until flock -n "$D/locks/slot-1.lock" true; do
        [ $((SECONDS - from)) -lt 100 ] || break
        sleep 0.05
    done
    { free "$D/child" && free "$D/main"; } || gone=alive
    took=$((SECONDS - from))
    local code=0
    wait "$run" || code=$?
    state="$gone, $([ "$code" != 0 ] && echo failed || echo passed)"
}

start
got=$(slot_run 1 b true < /dev/null > /dev/null 2>&1; echo $?)
got="$got $(slot_run 2 a true < /dev/null > /dev/null 2>&1; echo $?)"
result "in_slot busy" "$got" "75 75"

exec 7>&-
ended
result "in_slot stdin closed" "$state, $([ "$took" -lt 30 ] && echo soon || echo "after $took s")" "gone, failed, soon"

start
ended
exec 7>&-
result "in_slot silence" "$state, $([ "$took" -ge 55 ] && [ "$took" -lt 90 ] && echo "after silence" || echo "after $took s")" \
    "gone, failed, after silence"
