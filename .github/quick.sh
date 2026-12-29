#!/bin/bash
# Runs the quick tests that programs.sh has compiled, several programs at the same time: `quick.sh 1of2` runs the
# first half of them, and `quick.sh 1of1` all. What each one says is shown when it ends.
set -euo pipefail
[[ ${1:-} =~ ^[1-9][0-9]*of[1-9][0-9]*$ ]] || { echo "::error::There is no part ${1:-}"; exit 1; }
part=${1%of*} parts=${1#*of}
tests=$PWD/target/tests
said=$(mktemp -d)
# The ones that take longest go first, so that none of them is left alone at the end.
first=(test-labs test-damage test-breaking test-exams test-exam_tricks test-draws test-reading test-author test-application test-page)
# Many of the tests are only waiting.
export RUST_TEST_THREADS=8
together=4

run() {
    local name=$1 folder start=$SECONDS state=ok
    folder=$(awk -F '\t' -v name="$name" '$1 == name { print $2 }' "$tests/folders")
    (cd "$folder" && "$tests/$name") > "$said/$name" 2>&1 || state=FAILED
    # Each one in a single writing, so that they are not mixed.
    printf '%s\n' "::group::$state: $name, $((SECONDS - start)) s
$(< "$said/$name")
::endgroup::"
    [[ $state != ok ]] || touch "$said/passed-$name"
}

all() {
    printf '%s\n' "${first[@]}"
    cut -f 1 "$tests/folders" | grep --invert-match --line-regexp --fixed-strings "$(printf '%s\n' "${first[@]}")"
}
mapfile -t names < <(all | awk -v part="$part" -v parts="$parts" 'NR % parts == part % parts')
((${#names[@]} > 0))
for name in "${names[@]}"; do
    while (($(jobs -pr | wc -l) >= together)); do
        wait -n || true
    done
    run "$name" &
done
wait
failed=$(for name in "${names[@]}"; do [[ -e $said/passed-$name ]] || echo "$name"; done | sort | xargs)
if [[ $failed ]]; then
    echo "::error::Failed: $failed"
    exit 1
fi
echo "${#names[@]} programs have passed"
