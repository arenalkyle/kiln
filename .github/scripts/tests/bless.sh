#!/usr/bin/env bash
set -u

scripts=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Temp settings and stand-ins: never the real ones.
export KILN_CHECK_SETTINGS="$tmp/check.env" SSH_LOG="$tmp/ssh.log"
unset KILN_BUILD_HOST KILN_BUILD_SLOTS
: > "$KILN_CHECK_SETTINGS"
mkdir "$tmp/bin"
printf '#!/usr/bin/env bash\necho "$*" >> "$SSH_LOG"\n' > "$tmp/bin/ssh"
chmod +x "$tmp/bin/ssh"
export PATH="$tmp/bin:$PATH"

check() {
    if [ -z "$2" ]; then echo "ok bless $1"; else echo "FAIL bless $1: $2"; fi
}

why=
out=$(bash "$scripts/bless.sh" x 2>&1)
code=$?
[ "$code" = 2 ] || why="exit $code, $out"
[[ $out == *usage:* ]] || why="${why:-no usage line: $out}"
check usage "$why"

why=
out=$(bash "$scripts/bless.sh" 2>&1)
code=$?
[ "$code" = 4 ] || why="exit $code, $out"
[[ $out == *"no Linux machine"* ]] || why="${why:-output: $out}"
[ ! -e "$SSH_LOG" ] || why="${why:-a connection was started: $(cat "$SSH_LOG")}"
check no_machine "$why"

. "$scripts/bless.sh"

cat > "$tmp/pixels.log" <<'EOF'
        FAIL [   1.234s] kiln-app e2e::cards::shows_a_card
    cards: 42 pixels differ from e2e/linux/cards.png
     Summary [  10.000s] 1 test run: 0 passed, 1 failed, 0 skipped
EOF
why=
out=$(bless_list "$tmp/pixels.log" 2>&1)
code=$?
[ "$code" = 0 ] || why="exit $code, $out"
grep -qx 'I cards.png' <<< "$out" || why="${why:-no I line: $out}"
grep -qx 'T e2e::cards::shows_a_card' <<< "$out" || why="${why:-no T line: $out}"
! grep -q '^O ' <<< "$out" || why="${why:-an O line: $out}"
check differing_image "$why"

cat > "$tmp/other.log" <<'EOF'
        PASS [   0.100s] kiln-app e2e::cards::other
        FAIL [   0.100s] kiln-core store::tests::x
     Summary [  10.000s] 2 tests run: 1 passed, 1 failed, 0 skipped
EOF
why=
out=$(bless_list "$tmp/other.log" 2>&1)
code=$?
[ "$code" = 0 ] || why="exit $code, $out"
grep -qx 'O FAIL kiln-core store::tests::x' <<< "$out" || why="${why:-no O line: $out}"
! grep -q '^I ' <<< "$out" || why="${why:-an I line: $out}"
check other_failure "$why"

cat > "$tmp/core.log" <<'EOF'
        PASS [   0.100s] kiln-core store::tests::x
     Summary [  10.000s] 1 test run: 1 passed, 0 skipped
EOF
why=
out=$(bless_list "$tmp/core.log" 2>&1)
code=$?
[ "$code" = 3 ] || why="exit $code, $out"
check no_app_test "$why"

grep -v Summary "$tmp/pixels.log" > "$tmp/cut.log"
why=
out=$(bless_list "$tmp/cut.log" 2>&1)
code=$?
[ "$code" = 3 ] || why="exit $code, $out"
check no_summary "$why"
