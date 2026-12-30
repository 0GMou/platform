#!/bin/bash
# Tries the exercises of some certifications of mocks with what their authors say that solves them, in the virtual
# machines and the containers of this computer: `solutions.sh night-shift rigging`.
#   CONTAINERS  `true` when there are no virtual machines on purpose, so that everything that can be in a container
#               is there
set -euo pipefail
said=$(mktemp)
failed=0 passed=0
# The only reasons to skip one. With any other, this computer has less than what it should. First, what only
# whoever uses the application has. Then, those that have no image for here, or that say on purpose that they need
# a whole computer.
outside='own-image|learner-data|cloud|permissions|connection|processor'
nowhere='far-harbour/name-processor|mixed-office/|other-environments/(share-archive|run-service)|own-system/use-installer'
# Why one cannot be in a container: it needs a whole computer, or internet, which Docker only gives together with
# the network of this one.
whole='no-kvm |no-container-internet docker$'
for one in "$@"; do
    echo "::group::$one"
    code=0
    target/debug/platform --folder "$RUNNER_TEMP/solutions" --test ../mocks --only "$one" | tee "$said" || code=$?
    echo '::endgroup::'
    count() { grep --count "^$1 " "$said" || true; }
    echo "$one: $(count passed) passed, $(count unsolved) without a solution, $(count skipped) skipped"
    passed=$((passed + $(count passed)))
    if [[ ${CONTAINERS:-} == true && $(tail -n 1 "$said") == *' tried, '* ]]; then
        without=$(grep --count --extended-regexp "^failed .*: ($whole)" "$said" || true)
        echo "$one: $without cannot be in a container here"
        [[ $(count failed) == "$without" && $(count broken) == 0 ]] && code=0
    fi
    missing=$(grep '^skipped' "$said" |
        grep --extended-regexp --invert-match ": ($outside)(, ($outside))*\$|^skipped +($nowhere)" || true)
    if [[ $missing ]]; then
        printf '%s\n' "::error::Something is missing here to try some of $one" "$missing"
        failed=1
    elif [[ $code != 0 ]]; then
        echo "::error::$one"
        failed=1
    fi
done
((passed > 0)) || { echo '::error::Nothing has been tried'; exit 1; }
exit $failed
