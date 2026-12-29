#!/bin/sh
# Installs a package, changes it while it is open and uninstalls it, in a folder of its own:
#
#   test.sh <folder with the package>
set -eu

package=$1
HOME=$(mktemp -d)
export HOME
unset XDG_DATA_HOME
identifier=$(sed -n 's/.*"identifier": *"\([^"]*\)".*/\1/p' "$package/brand.json")
program=$HOME/.local/opt/$identifier/platform
data=$HOME/.local/share/$identifier

wait_for() {
    for _ in $(seq 100); do
        if [ -s "$1" ]; then return; fi
        sleep 0.1
    done
    echo "$1 does not appear" >&2
    exit 1
}

"$package/install.sh"
test "$("$HOME/.local/bin/$identifier" --version)" = "$("$package/platform" --version)"
if command -v desktop-file-validate > /dev/null; then
    desktop-file-validate "$HOME/.local/share/applications/$identifier.desktop"
fi

echo "== The next version closes the one that is open"
"$program" --no-browser > /dev/null &
open=$!
wait_for "$data/address"
"$package/install.sh"
wait "$open"

echo "== It is not taken out while there are labs"
mkdir "$data/labs/one"
if "$HOME/.local/opt/$identifier/install.sh" --uninstall; then exit 1; fi
test -x "$program"
rmdir "$data/labs/one"

echo "== One that cannot start is fixed by installing it again, and can be taken out"
echo damaged > "$program"
"$package/install.sh"
"$program" --version
for damage in "" damaged; do
    printf "%s" "$damage" > "$program"
    if "$HOME/.local/opt/$identifier/install.sh" --uninstall --erase; then exit 1; fi
done
"$HOME/.local/opt/$identifier/install.sh" --uninstall
test ! -e "$program"
"$package/install.sh"

echo "== The data stays, unless it is asked for"
"$HOME/.local/opt/$identifier/install.sh" --uninstall
test ! -e "$program"
test -d "$data/data"
"$package/install.sh"
"$HOME/.local/opt/$identifier/install.sh" --uninstall --erase
left=$(find "$HOME" ! -type d)
test -z "$left" || { echo "$left" >&2; exit 1; }
test ! -e "$data"
echo "== Well"
