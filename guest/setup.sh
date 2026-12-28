# Leaves in a Linux what it needs to talk with the application. What it has is written after this, and it
# is run once, as administrator, in its first start.
put() {
    mkdir -p "$(dirname "$1")"
    (umask 077 && base64 -d | ${3:-cat} > "$1")
    chmod "$2" "$1"
    ! command -v restorecon > /dev/null || restorecon "$1"
}
name() {
    hostnamectl set-hostname "$1"
    grep -qw "$1" /etc/hosts || echo "127.0.1.1 $1" >> /etc/hosts
}
# Whether the networks are of NetworkManager. If not, the system itself takes care of them.
is_managed() {
    systemctl --quiet is-active NetworkManager
}
join() {
    if is_managed; then
        nmcli connection reload
        for card in "$@"; do nmcli --wait 10 connection up "$card"; done
    else
        systemctl enable systemd-networkd
        systemctl restart systemd-networkd
    fi
}
