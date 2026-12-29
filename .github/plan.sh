#!/bin/bash
# Says what of ci.yml is pending, as its outputs: `plan.sh <folder of platform> <folder of mocks>`. What has
# passed with the same content does not run again, whatever the commit or the branch is. Each part that passes
# leaves a file in GitHub, with the content in its name.
#   ONLY   runs only this test, with what of it is for the night, and NAME only those of its functions that have
#          this in their name
#   NIGHT  `true` also runs what is only for the night
#   ALL    `true` also repeats what has passed, and what is only for the night
set -euo pipefail
platform=$1 mocks=$2

# The functions of `tests/common/battery.rs` that are in the same part. `rest` is all those that no other part of
# the same test and system has, so a new one is never forgotten.
declare -A groups=(
    [again]=a_forced_close_while_it_is_opened_again_or_kept_leaves_it_whole
    [stops]=a_forced_close_while_it_stops_or_is_deleted_leaves_it_whole_or_gone
    [back]='a_forced_close_while_it_goes_back_leaves_it_whole a_forced_close_leaves_nothing'
    [author]='what_an_author_writes_is_tried_and_seen the_exercises_of_several_machines_are_linked'
    [once]=what_takes_long_to_prepare_is_done_once
    [life]='the_life_of_a_lab an_exam_of_several_machines_is_graded_after_a_restart'
    [exams]='an_exam_from_beginning_to_end an_exam_on_the_same_machine a_start_is_repaired_from_its_console an_empty_machine_is_installed_by_the_network'
    # It waits for machines that never end their start.
    [start]=those_about_the_start_are_tried_too
    # Of `tests/cml.rs`.
    [devices]='the_routers_of_a_lab_are_configured_saved_and_graded a_switch_separates_two_computers what_the_license_does_not_admit_fits_when_another_lab_is_off'
)

# Test, system, part, how many of its functions run at the same time, and `night` if it is only for it: the same
# in an older system, or what is not worth its time in each change. In each system, those that take longest go
# first, because GitHub does not run all of them at once.
jobs='
lint ubuntu-26.04 all 1
lint windows-2025 all 1
quick ubuntu-26.04 1of1 8
quick windows-2025 1of2 8
quick windows-2025 2of2 8
hyper-v windows-2022 life 2
hyper-v windows-2022 rest 3
hyper-v windows-2022 stops 1
hyper-v windows-2022 back 2
hyper-v windows-2022 author 2
hyper-v windows-2022 again 1
hyper-v windows-2022 exams 3
cml ubuntu-24.04 devices 1
cloud ubuntu-26.04 life 2
proxmox ubuntu-26.04 rest 3
proxmox ubuntu-26.04 again_once 1
proxmox ubuntu-26.04 author 2
kvm ubuntu-26.04 rest 2
proxmox ubuntu-26.04 back 2
proxmox ubuntu-26.04 life 2
proxmox ubuntu-26.04 stops 1
cml ubuntu-24.04 rest 1
kvm ubuntu-26.04 again_stops_life 2
cloud ubuntu-26.04 author 2
cloud ubuntu-26.04 stops 1
cloud ubuntu-26.04 rest 2
proxmox ubuntu-26.04 exams 3
cloud ubuntu-26.04 back 2
cloud ubuntu-26.04 again 1
kvm ubuntu-26.04 back_author 2
cml-machine ubuntu-24.04 all 1
podman ubuntu-26.04 all 4
docker ubuntu-26.04 all 4
hyper-v windows-2022 start 1 night
proxmox ubuntu-26.04 start 1 night
kvm ubuntu-26.04 start 1 night
kvm ubuntu-24.04 all 2 night
podman ubuntu-24.04 all 4 night
docker ubuntu-24.04 all 4 night
kvm-windows ubuntu-26.04 all 1 night
solutions ubuntu-26.04 crossroads 1 night
solutions ubuntu-26.04 many-disks 1 night
solutions ubuntu-26.04 rigging 1 night
solutions ubuntu-26.04 bare-rack 1 night
solutions ubuntu-26.04 far-harbour 1 night
solutions ubuntu-26.04 night-shift 1 night
solutions ubuntu-26.04 rest 1 night
solutions-podman ubuntu-26.04 all 1 night
solutions-docker ubuntu-26.04 all 1 night
'

# The certifications of a part of `solutions`, or `all` those that can be in a container. In `rough-sea` everything goes wrong on purpose, and the ones of
# `broken-start` are already tried by `start`.
solutions() {
    local folder id
    for folder in "$mocks"/certifications/*/exercises/; do
        id=$(basename "$(dirname "$folder")")
        case $id in
            "$1") echo "$id" ;;
            rough-sea | broken-start) ;;
            *) if [[ $1 == all ]]; then
                ! grep --quiet '^kind = "container"' "$folder"../images/*.toml || printf '%s ' "$id"
            else
                [[ $1 != rest || $jobs == *" $id "* ]] || printf '%s ' "$id"
            fi ;;
        esac
    done
}

# What the programs of a part receive to run only its functions.
filter() {
    local test=$1 os=$2 part=$3 other name
    if [[ $test == solutions* ]]; then
        solutions "$part"
        return
    fi
    case $part in
        all | *of*) ;;
        rest)
            while read -r other; do
                for name in $(filter "$test" "$os" "$other"); do
                    printf -- '--skip %s ' "$name"
                done
            done < <(awk -v test="$test" -v os="$os" '$1 == test && $2 == os && $3 != "rest" { print $3 }' <<< "$jobs")
            ;;
        *) for name in ${part//_/ }; do printf '%s ' "${groups[$name]}"; done ;;
    esac
}

# What begins like this only changes the quick tests and those that are named, or none at all with `-`. What is
# not here changes all of them.
owners='
.editorconfig -
.gitignore -
docs/ -
installer/ -
.github/ISSUE_TEMPLATE/ -
.github/pull_request_template.md -
.github/plan.sh -
.github/passed/ -
.github/workflows/ci.yml -
.github/workflows/advisories.yml -
.github/workflows/agreement.yml -
.github/workflows/description.yml -
.github/workflows/release.yml -
.github/quick.sh
.github/solutions.sh     solutions solutions-podman solutions-docker
.gitattributes
web/
brand/logo.
brand/theme.css
brand/typography
src/labs/hyperv/         hyper-v
src/labs/kvm/            kvm kvm-windows solutions cml cml-machine
src/labs/proxmox/        proxmox
src/labs/container/      podman docker solutions solutions-podman solutions-docker
src/labs/cml/            cml cml-machine
src/labs/aws/            cloud
src/labs/oci/            cloud
src/aws/                 cloud
src/oci/                 cloud
guest/proxmox.sh         proxmox
guest/simulator.         cml cml-machine
guest/aws.py             cloud
guest/oci.py             cloud
tests/
tests/common/            hyper-v kvm kvm-windows proxmox cloud podman docker cml cml-machine
tests/common/accounts.rs cloud
tests/common/battery.rs  hyper-v kvm kvm-windows proxmox cloud
tests/common/browser.
tests/common/computer.rs hyper-v kvm kvm-windows
tests/common/kvm.rs      kvm
tests/common/server.rs   proxmox
tests/common/cloud.rs    cloud
tests/common/oracle.rs   cloud
tests/common/machines.rs cml
tests/common/windows.rs  kvm-windows
tests/common/system.ks
tests/real.rs            hyper-v kvm kvm-windows
tests/proxmox.rs         proxmox
tests/containers.rs      podman docker
tests/cml.rs             cml cml-machine
tests/aws.rs             cloud
tests/cloud.rs           cloud
tests/oracle.rs          cloud
mocks/.github/           -
mocks/index.json
mocks/certifications/
mocks/servers/proxmox/   proxmox
mocks/servers/cloud/     cloud
mocks/servers/cml/       cml cml-machine
'
# A certification changes the tests that name it.
for folder in "$mocks"/certifications/*/; do
    id=$(basename "$folder")
    named=' solutions solutions-podman solutions-docker'
    while read -r file tests; do
        ! grep --quiet "\"${id}[\"/]" "$platform/tests/$file" || named+=" $tests"
    done << 'END'
common/battery.rs hyper-v kvm proxmox cloud
common/windows.rs kvm-windows
containers.rs podman docker
cml.rs cml cml-machine
cloud.rs cloud
oracle.rs cloud
END
    owners+="mocks/certifications/$id/$named"$'\n'
done

files=$(git -C "$platform" ls-tree -r HEAD; git -C "$mocks" ls-tree -r HEAD | sed 's|\t|\tmocks/|')

# Everything that can change the result of a test. The longest beginning is the one that counts.
content() {
    awk -F '\t' -v test="$1" '
        NR == FNR { if ($0) { split($0, word, " "); owners[word[1]] = $0 " " } next }
        # What the certifications have written is only for the quick ones.
        $2 ~ /(\.md|LICENSE)$/ && (test != "quick" || $2 !~ /^mocks\/certifications\//) { next }
        {
            best = ""
            for (start in owners)
                if (index($2, start) == 1 && length(start) > length(best)) best = start
            if (best == "" || index(owners[best], " " test " ") || (test == "quick" && index(owners[best], " - ") == 0)) print
        }' <(echo "$owners") <(echo "$files") | sha256sum | cut -c 1-16
}

fail() {
    echo "::error::$1" >&2
    exit 1
}
if [[ ${ONLY:-} ]]; then
    names=$(cut -d ' ' -f 1 <<< "$jobs" | sort -u)
    grep --quiet --line-regexp --fixed-strings -- "$ONLY" <<< "$names" || fail "There is no test $ONLY:$(tr '\n' ' ' <<< "$names")"
fi
if [[ ${NAME:-} ]]; then
    [[ ${ONLY:-} && $NAME =~ ^[a-z0-9_]+$ ]] || fail 'A name needs its test, and only has letters, digits and _'
    mapfile -t sources < <(awk -v test="$ONLY" '/^tests\/.*\.rs/ && index($0 " ", " " test " ") { print $1 }' <<< "$owners")
    ((${#sources[@]} > 0)) || fail "$ONLY has no names: it always runs whole"
    (cd "$platform" && grep --quiet --no-messages "^fn [a-z0-9_]*${NAME}[a-z0-9_]*()" "${sources[@]}") ||
        fail "No function of $ONLY has $NAME in its name"
fi

# shellcheck disable=SC2048
for name in ${groups[*]}; do
    grep --quiet "^fn $name()" "$platform/tests/common/battery.rs" "$platform/tests/cml.rs" || fail "There is no function $name"
done

declare -A contents
wanted=()
while read -r test os part threads when; do
    [[ $test && (! ${ONLY:-} || $test == "$ONLY") ]] || continue
    if [[ ${NAME:-} ]]; then
        # Only once, in the first system.
        wanted=("$test $os $NAME 1 - $NAME")
        break
    fi
    [[ ! $when || ${ONLY:-} || ${NIGHT:-} == true || ${ALL:-} == true ]] || continue
    of=${test/#lint/quick}
    [[ ${contents[$of]:-} ]] || contents[$of]=$(content "$of")
    functions=$(filter "$test" "$os" "$part")
    [[ $test != solutions* || $functions ]] || fail "There is no certification $part with exercises"
    mark=$(sha256sum <<< "${contents[$of]} $threads $functions" | cut -c 1-16)
    wanted+=("$test $os $part $threads passed-$test-$os-$part-$mark $functions")
done <<< "$jobs"

# Those that have passed. A fork can also leave files here, and they do not count. If GitHub does not answer about
# one of them, it runs again.
passed=
if [[ ${ALL:-} != true ]]; then
    passed=$(printf '%s\n' "${wanted[@]}" | cut -d ' ' -f 5 | { grep passed || true; } |
        xargs --no-run-if-empty --max-procs 8 -I {} gh api "repos/$GITHUB_REPOSITORY/actions/artifacts?name={}" --jq '.artifacts[]
            | select((.expired | not) and .workflow_run.head_repository_id == .workflow_run.repository_id).name') ||
        echo '::warning::GitHub has not said everything that has passed' >&2
fi

pending=$(for one in "${wanted[@]}"; do
    read -r test os part threads mark functions <<< "$one"
    if grep --quiet --line-regexp --fixed-strings -- "$mark" <<< "$passed"; then
        echo "$test, $os, $part: it has passed with the same content" >&2
        continue
    fi
    jq --null-input --compact-output '$ARGS.named' --arg test "$test" --arg os "$os" --arg part "$part" \
        --arg threads "$threads" --arg functions "$functions" --arg mark "${mark#-}"
done | jq --slurp --compact-output .)

# What system.yml does in each system. The programs are compiled in the oldest one that runs them.
jq --raw-output '
    def system($name; $compiler):
        map(select(.os | startswith($name))) | {
            lint: map(select(.test == "lint"))[0],
            quick: map(select(.test == "quick")),
            labs: map(select(.test | IN("lint", "quick") | not)),
            programs: (if any(.[]; .test != "lint") then $compiler else null end),
            server: any(.[]; .test == "proxmox")
        };
    "linux=\(system("ubuntu"; "ubuntu-24.04"))",
    "windows=\(system("windows"; "windows-2025"))"' <<< "$pending"
