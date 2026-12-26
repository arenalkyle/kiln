#!/usr/bin/env bash
set -u

scripts=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
pids=()
cleanup() {
    rm -f "$tmp"/release.*
    wait 2>/dev/null
    rm -rf "$tmp"
}
trap cleanup EXIT

# Temp slot names and lock folder: the real slots and settings are never touched.
export KILN_SLOT_PREFIX="kiln-slot-test-$$-$RANDOM" XDG_RUNTIME_DIR="$tmp" HOME="$tmp/home"
unset KILN_CHECK_SETTINGS KILN_PC_SLOTS KILN_POLL KILN_CARGO RUSTC_WRAPPER CARGO_BUILD_JOBS NEXTEST_TEST_THREADS
mkdir "$HOME" "$tmp/bin"

linux=
! command -v flock > /dev/null || linux=1

slot() {
    bash "$scripts/slot.sh" "$@"
}

result() {
    local case=$1 got=$2 want=$3
    if [ "$got" = "$want" ]; then
        echo "ok slots $case"
    else
        echo "FAIL slots $case: got [${got//$'\n'/; }], want [${want//$'\n'/; }]"
    fi
}

# Waits for a signal, never for a fixed time; gives up after about 60 s.
until_true() {
    local tries=600
    until "$@"; do
        tries=$((tries - 1))
        [ "$tries" -gt 0 ] || return 1
        sleep 0.1
    done
}

# hold <name> <count>: a holder that has signalled by the time this returns.
hold() {
    touch "$tmp/release.$1"
    rm -f "$tmp/held.$1"
    bash "$scripts/slot.sh" "$2" bash -c 'touch "$1"; while [ -e "$2" ]; do sleep 0.2; done' \
        _ "$tmp/held.$1" "$tmp/release.$1" > "$tmp/hold.$1.log" 2>&1 &
    pids[$1]=$!
    until_true signalled_or_dead "$tmp/held.$1" "${pids[$1]}"
    [ -e "$tmp/held.$1" ] || echo "FAIL slots: holder $1 never held: $(tail -3 "$tmp/hold.$1.log")"
}

signalled_or_dead() {
    [ -e "$1" ] || ! kill -0 "$2" 2>/dev/null
}

release() {
    local name
    for name in "$@"; do
        rm -f "$tmp/release.$name"
        wait "${pids[$name]}" 2>/dev/null
    done
}

code_of() {
    local code=0
    "$@" > "$tmp/out" 2>&1 || code=$?
    echo "$code"
}

hold 1 1
got=$(code_of slot 1 touch "$tmp/ran")
[ ! -e "$tmp/ran" ] || got="$got, command ran"
result 1 "$got" 75
release 1

hold 1 2
result 2 "$(code_of slot 2 true)" 0
release 1

got=$(code_of slot 1 bash -c 'exit 3')
result 3 "$got, then $(code_of slot 1 true)" "3, then 0"

native_alive() {
    tasklist //FI "PID eq $1" //NH 2>/dev/null | grep -qw "$1"
}

gone() {
    local pid
    for pid in "$@"; do
        if [ -n "$linux" ]; then
            ! kill -0 "$pid" 2>/dev/null || return 1
        else
            ! native_alive "$pid" || return 1
        fi
    done
}

command_pids=()
if [ -n "$linux" ]; then
    bash "$scripts/slot.sh" 1 bash -c 'echo $$ > "$1.tmp"; mv "$1.tmp" "$1"; exec sleep 100' \
        _ "$tmp/four" > "$tmp/four.log" 2>&1 &
    holder=$!
    until_true test -e "$tmp/four"
    read -r -a command_pids < "$tmp/four"
    kill -9 "$holder"
    wait "$holder" 2>/dev/null
else
    bash "$scripts/slot.sh" 1 bash -c \
        'sleep 100 & echo "$(cat /proc/$$/winpid) $(cat /proc/$!/winpid)" > "$1.tmp"; mv "$1.tmp" "$1"; wait' \
        _ "$tmp/four" > "$tmp/four.log" 2>&1 &
    holder=$!
    until_true test -e "$tmp/four"
    read -r -a command_pids < "$tmp/four"
    # A second handle keeps the mutex alive, so the next run finds it abandoned.
    touch "$tmp/release.keep"
    powershell.exe -NoProfile -Command "\$m = New-Object Threading.Mutex(\$false, 'Local\\$KILN_SLOT_PREFIX-0')
New-Item -ItemType File '$(cygpath -w "$tmp/kept")' | Out-Null
while (Test-Path '$(cygpath -w "$tmp/release.keep")') { Start-Sleep -Milliseconds 200 }" &
    keeper=$!
    until_true test -e "$tmp/kept"
    for pid in "${command_pids[@]}"; do
        native_alive "$pid" || echo "FAIL slots 4: process $pid of the command was not running before the kill"
    done
    taskkill //F //PID "$(cat "/proc/$holder/winpid")" > /dev/null
    wait "$holder" 2>/dev/null
fi
got="command left running"
limit=$((SECONDS + 15))
while [ "$SECONDS" -le "$limit" ]; do
    if [ "${#command_pids[@]}" -gt 0 ] && gone "${command_pids[@]}"; then
        got="command gone"
        break
    fi
    sleep 0.2
done
result 4 "$got, then $(code_of slot 1 true)" "command gone, then 0"
if [ -z "$linux" ]; then
    rm -f "$tmp/release.keep"
    wait "$keeper" 2>/dev/null
fi

# Slot 0 has the name the old wrapper uses.
touch "$tmp/release.name"
if [ -n "$linux" ]; then
    flock "$tmp/$KILN_SLOT_PREFIX-0" bash -c 'touch "$1"; while [ -e "$2" ]; do sleep 0.2; done' \
        _ "$tmp/named" "$tmp/release.name" &
else
    powershell.exe -NoProfile -Command "\$m = New-Object Threading.Mutex(\$false, 'Local\\$KILN_SLOT_PREFIX-0')
\$m.WaitOne() | Out-Null
New-Item -ItemType File '$(cygpath -w "$tmp/named")' | Out-Null
while (Test-Path '$(cygpath -w "$tmp/release.name")') { Start-Sleep -Milliseconds 200 }
\$m.ReleaseMutex()" &
fi
named=$!
until_true test -e "$tmp/named"
result "slot name" "$(code_of slot 1 true)" 75
rm -f "$tmp/release.name"
wait "$named" 2>/dev/null

# A child that outlives the command's parent keeps the slot (flock only).
if [ -n "$linux" ]; then
    bash "$scripts/slot.sh" 1 bash -c 'sleep 100 & echo $! > "$1.tmp"; mv "$1.tmp" "$1"; wait' \
        _ "$tmp/child" > "$tmp/child.log" 2>&1 &
    holder=$!
    until_true test -e "$tmp/child"
    child=$(cat "$tmp/child")
    kill -9 "$holder"
    wait "$holder" 2>/dev/null
    got=$(code_of slot 1 true)
    kill "$child"
    until_true gone "$child"
    result "child holds" "$got, then $(code_of slot 1 true)" "75, then 0"
fi

want='<a b>
<say "hi">
<-->
<>
<back\slash>
<end\>
<q\"x y>
<*>
<{a,b}>
<-p>
<-x:y>
<two
lines>'
args=('a b' 'say "hi"' -- '' 'back\slash' 'end\' 'q\"x y' '*' '{a,b}' -p -x:y $'two\nlines')
result "args to a program" "$(slot 1 printf '<%s>\n' "${args[@]}" 2>&1)" "$want"
printf '#!/usr/bin/env bash\nprintf "<%%s>\\n" "$@"\nexit 5\n' > "$tmp/bin/show args"
chmod +x "$tmp/bin/show args"
got=$(slot 1 "$tmp/bin/show args" "${args[@]}" 2>&1)
result "args to a script" "$?: $got" "5: $want"

# A relative command is the one in this folder, also when a bare name would not be looked for there.
mkdir "$tmp/own"
if [ -n "$linux" ]; then
    printf '#!/usr/bin/env bash\necho ran\n' > "$tmp/own/argv.exe"
    chmod +x "$tmp/own/argv.exe"
else
    cp /usr/bin/printf.exe "$tmp/own/argv.exe"
fi
got=$(cd "$tmp/own" && NoDefaultCurrentDirectoryInExePath=1 slot 1 ./argv.exe 'ran\n' 2>&1)
result "relative command" "$?: $(head -c 200 <<< "$got")" "0: ran"

jobs='echo "$CARGO_BUILD_JOBS $NEXTEST_TEST_THREADS"'
got=$(slot 1 bash -c "$jobs" 2>&1)
result "jobs" "$got, $(CARGO_BUILD_JOBS=2 slot 1 bash -c "$jobs" 2>&1)" "4 4, 2 4"

if [ -n "$linux" ]; then
    want=$(($(nice) + 10))
    got=$(slot 1 nice 2>&1)
else
    want=BelowNormal
    got=$(slot 1 bash -c 'powershell.exe -NoProfile -Command "(Get-Process -Id $(cat /proc/$$/winpid)).PriorityClass"' 2>&1 | tr -d '\r')
fi
result "priority" "$got" "$want"

result "bad count" "$(code_of slot 0 true) $(code_of slot x true) $(code_of slot 1)" "2 2 2"

# sccache: its server starts before the slot is taken; a broken one is unset.
if [ -n "$linux" ]; then
    wrapper="$tmp/bin/sccache"
    printf '#!/usr/bin/env bash\necho "$1" >> "%s"\nexit "${SCCACHE_STAND_IN:-0}"\n' "$tmp/sccache.log" > "$wrapper"
    chmod +x "$wrapper"
else
    wrapper="$tmp/bin/sccache.cmd"
    printf '@echo off\r\necho %%1>>"%%~dp0..\\sccache.log"\r\nexit /b %%SCCACHE_STAND_IN%%\r\n' > "$wrapper"
fi
used='echo "${RUSTC_WRAPPER:+kept}"'
hold 1 1
got=$(SCCACHE_STAND_IN=0 RUSTC_WRAPPER="$wrapper" code_of slot 1 true)
got="$got $(tr -d '\r ' < "$tmp/sccache.log" | head -1)"
release 1
got="$got $(SCCACHE_STAND_IN=0 RUSTC_WRAPPER="$wrapper" slot 1 bash -c "$used" 2>&1)"
got="$got [$(SCCACHE_STAND_IN=1 RUSTC_WRAPPER="$wrapper" slot 1 bash -c "$used" 2>&1)]"
result "sccache" "$got" "75 --start-server kept []"

# Case 5 and the settings, through check.sh with a stand-in cargo.
cat > "$tmp/bin/cargo" <<'EOF'
#!/usr/bin/env bash
echo "$*" >> "$CARGO_LOG"
EOF
cat > "$tmp/bin/sleep" <<'EOF'
#!/usr/bin/env bash
[ "$1" != 0.7 ] || echo >> "$POLL_LOG"
exec /usr/bin/sleep "$@"
EOF
chmod +x "$tmp/bin/cargo" "$tmp/bin/sleep"
export PATH="$tmp/bin:$PATH" CARGO_LOG="$tmp/cargo.log" POLL_LOG="$tmp/poll.log" KILN_POLL=0.7
git init -q "$tmp/repo"
cd "$tmp/repo" || exit 1

check() {
    bash "$scripts/check.sh" --workspace --steps fmt
}

polled_twice() {
    [ "$(wc -l < "$POLL_LOG")" -ge 2 ]
}

# ran <exit code>: exit code, times it said it waits, what cargo got.
ran() {
    echo "$1, waited $(grep -c 'waiting for a slot on this PC' "$tmp/check.log"), cargo [$(head -1 "$CARGO_LOG")]"
}

# full <held>: with every slot held, check.sh waits and runs nothing until one is freed.
full() {
    local n check_pid code=0 idle
    for ((n = 1; n <= $1; n++)); do hold "$n" "$1"; done
    : > "$CARGO_LOG"
    : > "$POLL_LOG"
    check > "$tmp/check.log" 2>&1 &
    check_pid=$!
    until_true polled_twice
    idle=$(cat "$CARGO_LOG")
    release 1
    wait "$check_pid" || code=$?
    for ((n = 2; n <= $1; n++)); do release "$n"; done
    echo "while full cargo [$idle]; then $(ran "$code")"
}

fmt='cargo [fmt --all --check]'
result "5 (4 held)" "$(full 4)" "while full cargo []; then 0, waited 1, $fmt"

for n in 1 2 3; do hold "$n" 4; done
: > "$CARGO_LOG"
code=0
check > "$tmp/check.log" 2>&1 || code=$?
result "5 (3 held)" "$(ran "$code")" "0, waited 0, $fmt"
release 1 2 3

mkdir -p "$HOME/.config/kiln-dev"
echo 'export KILN_PC_SLOTS=1' > "$HOME/.config/kiln-dev/check.env"
result "setting, default path" "$(full 1)" "while full cargo []; then 0, waited 1, $fmt"
rm "$HOME/.config/kiln-dev/check.env"
echo 'export KILN_PC_SLOTS=2' > "$tmp/other.env"
result "setting, KILN_CHECK_SETTINGS" "$(KILN_CHECK_SETTINGS="$tmp/other.env" full 2)" \
    "while full cargo []; then 0, waited 1, $fmt"

: > "$CARGO_LOG"
code=0
KILN_CARGO="$tmp/bin/cargo-slot" check > "$tmp/check.log" 2>&1 || code=$?
got=$(ran "$code")
result "cargo-slot unset" "$got, said $(grep -c 'KILN_CARGO' "$tmp/check.log")" "0, waited 0, $fmt, said 1"
