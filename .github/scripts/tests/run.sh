#!/usr/bin/env bash
set -u

here=$(cd "$(dirname "$0")" && pwd)
export KILN_CHECK_SETTINGS="$here/missing/check.env"
unset KILN_CARGO KILN_BUILD_HOST

files=()
if [ $# -gt 0 ]; then
    for name in "$@"; do files+=("$here/$name.sh"); done
else
    for file in "$here"/*.sh; do
        [ "${file##*/}" = run.sh ] || files+=("$file")
    done
fi

out=$(mktemp)
trap 'rm -f "$out"' EXIT
failed=0
for file in ${files[@]+"${files[@]}"}; do
    bash "$file" 2>&1 | tee "$out"
    [ "${PIPESTATUS[0]}" -eq 0 ] || failed=1
    ! grep -q '^FAIL ' "$out" || failed=1
done
exit "$failed"
