#!/bin/bash
# Tries the exercises of some certifications of mocks with what their authors say that solves them, in the virtual
# machines and the containers of this computer: `solutions.sh night-shift rigging`.
set -euo pipefail
said=$(mktemp)
failed=0
# The only reasons to skip one. With any other, this computer has less than what it should, and nothing would fail
# if all of them were skipped. First, what only whoever uses the application has. Then, those that have no image
# for here, or that say on purpose that they need a whole computer.
outside='own-image|learner-data|cloud|permissions|connection|processor'
nowhere='far-harbour/name-processor|mixed-office/|other-environments/(share-archive|run-service)|own-system/use-installer'
for one in "$@"; do
    echo "::group::$one"
    target/debug/platform --folder "$RUNNER_TEMP/solutions" --test ../mocks --only "$one" | tee "$said" || failed=1
    echo '::endgroup::'
    echo "$one: $(tail -n 1 "$said"), $(grep --count '^skipped' "$said" || true) skipped"
    missing=$(grep '^skipped' "$said" |
        grep --extended-regexp --invert-match ": ($outside)(, ($outside))*\$|^skipped +($nowhere)" || true)
    if [[ $missing ]]; then
        printf '%s\n' "::error::Something is missing here to try some of $one" "$missing"
        failed=1
    fi
done
exit $failed
