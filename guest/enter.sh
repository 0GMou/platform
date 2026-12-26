# How the application enters a machine of the cloud, only to talk with its own program. That one does not
# fit in what a cloud admits for the first start, so until it is there all that can be done is to put it.
program=$1 service=$2 place=$3
[ -x "$program" ] && exec "$program" pipe "$place"
read -r asked
case $asked in
"install "*)
    size=${asked#install }
    mkdir -p "${program%/*}"
    new=$(mktemp "$program.XXXXXX")
    head -c "$size" > "$new"
    # What has been cut halfway is not a program.
    [ "$(wc -c < "$new")" -eq "$size" ] || { rm "$new"; exit 1; }
    chmod 755 "$new"
    mv "$new" "$program"
    ! command -v restorecon > /dev/null || restorecon -R "${program%/*}"
    systemctl restart "$service"
    echo '{}'
    ;;
*) echo '{"missing": true}' ;;
esac
