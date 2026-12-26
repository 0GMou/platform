#!/bin/bash
# Says which tests with real machines are pending, as the matrix of a job of ci.yml:
# `plan.sh <folder of platform> <folder of mocks>`. A test that has passed with the same content does not run
# again, whatever the commit or the branch is. Each one that passes leaves a file in GitHub, with the content
# in its name.
#   ONLY  runs only this test, and NAME only those of its functions that have this in their name
#   ALL   `true` also repeats what has passed
set -euo pipefail
platform=$1 mocks=$2

# Test, system and part. They are not more than 20, which is what GitHub runs at once for free: with one
# more, the slowest could be the one that waits.
jobs() {
    printf 'hyper-v windows-2022 %s\n' killed long rest
    for system in ubuntu-24.04 ubuntu-26.04; do
        printf "proxmox $system %s\n" killed long rest
        printf "cloud $system %s\n" killed others
        printf "kvm $system %s\n" killed others
        echo "containers $system all"
    done
    # Once is enough.
    echo "cml ubuntu-24.04 all"
}

# The functions of `tests/common/battery.rs` that each part runs. `rest` and `others` are all
# those that the other parts do not have, so a new one is never forgotten.
killed=(a_complete_lab_survives_a_forced_close)
long=(what_an_author_writes_is_tried_and_seen the_life_of_a_lab the_exercises_of_several_machines_are_linked)
filter() {
    case $1 in
        killed) echo "${killed[*]}" ;;
        long) echo "${long[*]}" ;;
        rest) printf -- '--skip %s ' "${killed[@]}" "${long[@]}" ;;
        others) printf -- '--skip %s ' "${killed[@]}" ;;
    esac
}

# What begins like this only changes the tests that are named. What is not here changes all of them.
owners='
.editorconfig
.gitattributes
.gitignore
.github/ISSUE_TEMPLATE/
.github/pull_request_template.md
.github/workflows/release.yml
installer/
web/
src/labs/hyperv/       hyper-v
src/labs/kvm/          kvm cml
src/labs/proxmox/      proxmox
src/labs/container/    containers
src/labs/cml/          cml
src/labs/aws/          cloud
src/labs/oci/          cloud
src/aws/               cloud
src/oci/               cloud
guest/proxmox.sh       proxmox
guest/simulator.       cml
guest/aws.py           cloud
guest/oci.py           cloud
tests/
tests/common/          hyper-v kvm proxmox cloud containers cml
tests/common/server.rs proxmox
tests/common/cloud.rs  cloud
tests/common/oracle.rs cloud
tests/real.rs          hyper-v kvm
tests/proxmox.rs       proxmox
tests/containers.rs    containers
tests/cml.rs           cml
tests/aws.rs           cloud
tests/cloud.rs         cloud
tests/oracle.rs        cloud
mocks/servers/proxmox/ proxmox
mocks/servers/cloud/   cloud
mocks/servers/cml/     cml
'

files=$(git -C "$platform" ls-tree -r HEAD; git -C "$mocks" ls-tree -r HEAD | sed 's|\t|\tmocks/|')

# Everything that can change the result of a test. The longest beginning is the one that counts.
content() {
    awk -F '\t' -v test="$1" '
        NR == FNR { if ($0) { split($0, word, " "); owners[word[1]] = $0 " " } next }
        $2 ~ /(\.md|LICENSE)$/ { next }
        {
            best = ""
            for (start in owners)
                if (index($2, start) == 1 && length(start) > length(best)) best = start
            if (best == "" || index(owners[best], " " test " ")) print
        }' <(echo "$owners") <(echo "$files") | sha256sum | cut -c 1-16
}

# A fork can also leave files here, and they do not count.
has_passed() {
    [[ $(gh api "repos/$GITHUB_REPOSITORY/actions/artifacts?name=$1" --jq '.artifacts[]
        | select((.expired | not) and .workflow_run.head_repository_id == .workflow_run.repository_id).id') ]]
}

fail() {
    echo "::error::$1" >&2
    exit 1
}
if [[ ${ONLY:-} ]]; then
    jobs | grep "^$ONLY " > /dev/null || fail "There is no test $ONLY: $(jobs | cut -d ' ' -f 1 | sort -u | xargs)"
fi
if [[ ${NAME:-} ]]; then
    [[ ${ONLY:-} && $NAME =~ ^[a-z0-9_]+$ ]] || fail 'A name needs its test, and only has letters, digits and _'
fi

while read -r test os part; do
    [[ ! ${ONLY:-} || $test == "$ONLY" ]] || continue
    functions=$(filter "$part")
    mark="passed-$test-$os-$part-$(content "$test")"
    if [[ ${NAME:-} ]]; then
        [[ $part == killed || $part == all ]] || continue
        part=$NAME functions=$NAME mark=
    elif [[ ${ALL:-} != true ]] && has_passed "$mark"; then
        echo "$test, $os, $part: it has passed with the same content" >&2
        continue
    fi
    jq --null-input --compact-output '$ARGS.named' \
        --arg test "$test" --arg os "$os" --arg part "$part" --arg functions "$functions" --arg mark "$mark"
done < <(jobs) | jq --slurp --compact-output .
