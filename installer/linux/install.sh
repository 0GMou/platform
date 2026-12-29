#!/bin/sh
# Installs the application for the user who runs it, without being administrator:
#
#   ./install.sh                       Install it, or change it for this version.
#   ./install.sh --uninstall           Take it out. Progress and backups stay.
#   ./install.sh --uninstall --erase   Take it out with everything that it has made.
set -eu

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
brand() { sed -n "s/.*\"$1\": *\"\([^\"]*\)\".*/\1/p" "$here/brand.json"; }
name=$(brand name)
identifier=$(brand identifier)
# What is deleted depends on it.
: "${identifier:?}"

data=${XDG_DATA_HOME:-$HOME/.local/share}
folder=$HOME/.local/opt/$identifier
command=$HOME/.local/bin/$identifier
entry=$data/applications/$identifier.desktop
icon=$data/icons/hicolor/scalable/apps/$identifier.svg

if [ "$(id -u)" = 0 ]; then
    echo "Run it as your own user, without sudo." >&2
    exit 1
fi

# Changing one that is damaged is how to fix it, and one that cannot start is not open. An empty one, as a power
# cut leaves it, is run as a script that does nothing and ends well.
can_start() { [ -n "$("$folder/platform" --version 2> /dev/null)" ]; }

close() {
    if can_start; then
        echo "Closing $name if it is open..."
        "$folder/platform" --close
    fi
}

install_it() {
    close
    mkdir -p "$folder" "${command%/*}" "${entry%/*}" "${icon%/*}"
    # The previous one can still be turning off labs of other computers: it goes on with its own file.
    for file in "$here"/*; do
        cp -- "$file" "$folder/.new"
        mv -f -- "$folder/.new" "$folder/${file##*/}"
    done
    ln -sf "$folder/platform" "$command"
    cp "$here/logo.svg" "$icon"
    cat > "$entry" <<END
[Desktop Entry]
Type=Application
Name=$name
Exec="$folder/platform"
Icon=$identifier
Categories=Education;
Terminal=false
StartupNotify=false
END
    echo "$name is installed. Open it from the menu of your desktop, or with: $command"
    echo "To uninstall it: $folder/install.sh --uninstall"
}

uninstall() {
    if [ "${1-}" = --erase ]; then
        if ! can_start; then
            echo "$name cannot start, so it cannot delete anything. Install it again first." >&2
            exit 1
        fi
        echo "Deleting the labs and the data..."
        "$folder/platform" --erase
    else
        close
        if [ -n "$(ls -A "$data/$identifier/labs" 2>/dev/null)" ]; then
            echo "There are labs that have not been deleted, and those of the cloud can cost money." >&2
            echo "Delete them in $name, or add --erase to delete everything, also your progress." >&2
            exit 1
        fi
    fi
    rm -f -- "$command" "$entry" "$icon"
    rm -rf -- "$folder"
    echo "$name is uninstalled."
    if [ -d "$data/$identifier" ]; then
        echo "Your progress and your backups are still in $data/$identifier"
    fi
}

case "${1-}" in
    '') install_it ;;
    --uninstall) uninstall "${2-}" ;;
    *) sed -n '2,6s/^# \{0,1\}//p' "$0"; exit 2 ;;
esac
