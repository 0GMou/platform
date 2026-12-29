#!/bin/bash
# Compiles the tests once, for all the computers that run them. They stay in target/tests with a name that does
# not change, such as `test-real`, and `folders` says in which folder Cargo would run each one.
set -euo pipefail
tests=target/tests
rm -rf "$tests"
mkdir -p "$tests"
cargo test --workspace --locked --no-run --message-format=json-render-diagnostics > target/compiled
root=$(cargo metadata --no-deps --locked --format-version 1 | jq --raw-output .workspace_root | tr -d '\r')
jq --raw-output --arg root "$root" '
    select(.executable and .profile.test)
    | [.target.kind[0] + "-" + .target.name, "." + (.manifest_path[$root | length:] | rtrimstr("Cargo.toml")), .executable]
    | join("\t") | gsub("\\\\"; "/")' target/compiled | tr -d '\r' |
    while IFS=$'\t' read -r name folder program; do
        [[ ! -e $tests/$name ]] || { echo "There are two programs with the name $name" >&2; exit 1; }
        cp "$program" "$tests/$name"
        printf '%s\t%s\n' "$name" "$folder" >> "$tests/folders"
    done
# Cargo says them in another order each time, and quick.sh shares them out by their place.
LC_ALL=C sort --output "$tests/folders" "$tests/folders"
