#!/usr/bin/env bash
# Merges a batch of branches into the current branch, then runs the full checks once.
# Usage: merge-batch.sh <branch[:title]>...
# Run it in a clean worktree of the run branch. Each branch gets its own --no-ff commit,
# "merge: <title>". A conflict aborts that merge and stops the batch. Never pushes.
# KILN_CARGO names the command run in place of cargo, such as a wrapper.
# KILN_MERGE_OUT names the folder for result.md, status.md and the logs (default: a new temp folder).

if [ $# -lt 1 ]; then
    echo "usage: merge-batch.sh <branch[:title]>..." >&2
    exit 2
fi

current=$(git symbolic-ref --short -q HEAD)
case $current in
    "" | main | master | development | develop)
        echo "merge-batch: refusing to merge on '${current:-a detached HEAD}'" >&2
        exit 2
        ;;
esac
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
    echo "merge-batch: the worktree has uncommitted changes" >&2
    exit 2
fi
for spec in "$@"; do
    if ! git rev-parse -q --verify "${spec%%:*}^{commit}" > /dev/null; then
        echo "merge-batch: no such branch: ${spec%%:*}" >&2
        exit 2
    fi
done

out=${KILN_MERGE_OUT:-$(mktemp -d)}
mkdir -p "$out" || exit 2
result=$out/result.md
read -r -a cargo <<< "${KILN_CARGO:-cargo}"
base=$(git rev-parse --short HEAD)
merged=()
pending=()
checks=()
blocked=""

for spec in "$@"; do
    branch=${spec%%:*}
    title=${spec#*:}
    if [ -z "$blocked" ] && git merge --no-ff -m "merge: $title" "$branch" > "$out/merge.log" 2>&1; then
        merged+=("$title ($(git rev-parse --short HEAD))")
    elif [ -z "$blocked" ]; then
        files=$(git diff --name-only --diff-filter=U | tr '\n' ' ')
        git merge --abort 2> /dev/null
        blocked="merge of $branch failed${files:+, conflicts in: $files}(log: $out/merge.log)"
        pending+=("$title")
    else
        pending+=("$title")
    fi
done

step() {
    local name=$1 start=$SECONDS code=0
    shift
    "${cargo[@]}" "$@" > "$out/$name.log" 2>&1 || code=$?
    checks+=("$name exit $code in $((SECONDS - start)) s")
    [ "$code" -eq 0 ] || blocked="${blocked:+$blocked; }$name failed (log: $out/$name.log)"
}

# Checks run only on a complete batch.
if [ -z "$blocked" ]; then
    step nextest nextest run --workspace
    step doctest test --workspace --doc
    step clippy clippy --workspace --all-targets -- -D warnings
    step fmt fmt --all --check
fi

list() {
    if [ $# -eq 0 ]; then
        echo "- none"
    else
        printf -- '- %s\n' "$@"
    fi
}

{
    echo "Result: $([ -z "$blocked" ] && echo green || echo FAILED)"
    echo "Branch: $current, $base..$(git rev-parse --short HEAD), not pushed"
    echo "Merged:"
    list "${merged[@]}"
    echo "Not merged:"
    list "${pending[@]}"
    echo "Checks:"
    if [ ${#checks[@]} -eq 0 ]; then
        echo "- not run"
    else
        list "${checks[@]}"
    fi
    echo "Blocked: ${blocked:-nothing}"
    for check in "${checks[@]}"; do
        case $check in
            *" exit 0 "*) ;;
            *)
                echo "Errors in ${check%% *}:"
                grep -E '^(error|warning: unused|Diff in)|FAIL|panicked|TIMEOUT|test result: FAILED' "$out/${check%% *}.log" | head -n 15
                ;;
        esac
    done
} > "$result"

{
    echo "# Status"
    echo
    echo "Last updated: $(date +%F)"
    echo
    if [ -z "$blocked" ]; then echo "## Done"; else echo "## Merged, checks not green"; fi
    list "${merged[@]}"
    echo
    echo "## Running"
    echo "- TODO"
    echo
    echo "## Next"
    list "${pending[@]}"
    echo
    echo "## Blocked"
    echo "- ${blocked:-nothing}"
} > "$out/status.md"

cat "$result"
echo "result: $result"
echo "status skeleton: $out/status.md"
[ -z "$blocked" ]
