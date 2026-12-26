#!/usr/bin/env bash
set -u

scripts=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# Temp slot names, lock folder and settings: never the real ones.
export KILN_SLOT_PREFIX="kiln-narrowing-test-$$-$RANDOM" XDG_RUNTIME_DIR="$tmp" KILN_CHECK_SETTINGS="$tmp/check.env"

mkdir "$tmp/bin"
cat > "$tmp/bin/cargo" <<'EOF'
#!/usr/bin/env bash
echo "$*" >> "$CARGO_LOG"
[ "$1" != "${CARGO_FAIL:-}" ]
EOF
chmod +x "$tmp/bin/cargo"
export PATH="$tmp/bin:$PATH"

shape='nextest run --locked -p kiln-core --test deps --test shape'
workspace="fmt --all --check
clippy --workspace --all-targets --locked -- -D warnings
nextest run --workspace --locked"

narrowed() {
    local name list=
    for name in "$@"; do list="$list -p $name"; done
    printf '%s\n' "fmt$list --check" "clippy$list --all-targets --locked -- -D warnings" "nextest run$list --locked" "$shape"
}

save() {
    git add -A && git -c user.name=test -c user.email=test@example.invalid -c commit.gpgsign=false commit -qm "$1"
}

crate() {
    local dir=$1 dep
    shift
    mkdir -p "crates/$dir/src"
    {
        printf '[package]\nname = "kiln-%s"\n\n[dependencies]\n' "$dir"
        for dep in "$@"; do echo "kiln-$dep.workspace = true"; done
    } > "crates/$dir/Cargo.toml"
    echo "// $dir" > "crates/$dir/src/lib.rs"
}

repo() {
    cd "$tmp" || exit 1
    rm -rf repo
    git init -q repo
    cd repo || exit 1
    git config core.autocrlf false
    crate core
    crate app-model core
    crate app core app-model
    crate cli core
    crate hook core
    echo "// main" > crates/cli/src/main.rs
    mkdir docs vendor
    echo ui > docs/UI.md
    echo x > docs/x.md
    echo js > vendor/x.js
    echo lock > Cargo.lock
    echo target/ > .gitignore
    save base
    git update-ref refs/remotes/origin/main HEAD
}

change() {
    echo "// changed" >> "$1"
}

expect() {
    local case=$1 code=$2 want=$3 got_code=0 got
    export CARGO_LOG="$tmp/cargo.log"
    : > "$CARGO_LOG"
    bash "${check:-$scripts/check.sh}" > "$tmp/out" 2>&1 || got_code=$?
    got=$(cat "$CARGO_LOG")
    if [ "$got_code" = "$code" ] && [ "$got" = "$want" ]; then
        echo "ok narrowing $case"
    else
        echo "FAIL narrowing $case: exit $got_code, want $code; cargo got [${got//$'\n'/; }], want [${want//$'\n'/; }]; output: $(tail -3 "$tmp/out" | tr '\n' ' ')"
    fi
}

repo
change crates/cli/src/main.rs
save change
expect 1 0 "$(narrowed kiln-cli)"

repo
change crates/cli/src/main.rs
expect 2 0 "$(narrowed kiln-cli)"

repo
change crates/cli/src/new.rs
expect 3 0 "$(narrowed kiln-cli)"

repo
change crates/core/src/lib.rs
expect 4 0 "$workspace"

repo
change crates/app-model/src/lib.rs
expect 5 0 "$(narrowed kiln-app kiln-app-model)"

repo
change vendor/x.js
expect 6 0 "$workspace"

repo
change Cargo.lock
expect 7 0 "$workspace"

repo
change crates/cli/Cargo.toml
expect 8 0 "$workspace"

repo
git update-ref -d refs/remotes/origin/main
expect 9 0 "$workspace"

repo
change docs/UI.md
expect 10 0 "$shape"

repo
change crates/cli/src/main.rs
save change
export CARGO_FAIL=clippy
expect 11 1 "$(narrowed kiln-cli)"
unset CARGO_FAIL

repo
change docs/x.md
cp -r "$scripts" "$tmp/scripts"
sed "s|^READ_BY_CRATES='|&docs/x.md cli\\
|" "$scripts/documents.sh" > "$tmp/scripts/documents.sh"
check="$tmp/scripts/check.sh" expect 12 0 "$(narrowed kiln-cli)"

repo
change docs/x.md
sed "s|^READ_BY_CRATES='|&docs/x.md cli\\
docs/x.md hook\\
|" "$scripts/documents.sh" > "$tmp/scripts/documents.sh"
check="$tmp/scripts/check.sh" expect 13 0 "$(narrowed kiln-cli kiln-hook)"
