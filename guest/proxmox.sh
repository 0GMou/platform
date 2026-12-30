# Prepares this server of Proxmox VE for the labs, or takes everything away again. It is pasted as root
# in the shell of the server. What it makes is only for the labs, and the key that it gives cannot touch
# anything else: neither the other machines, nor their disks, nor their networks.
(
set -eu
umask 022
action=@action@
name=@name@
# Of the computer from which this is pasted. The others that use this server have their own.
token=@token@
node=$(hostname)
user="$name@pve"
folder="/var/lib/$name"
rules="/etc/$name.nft"
gate=172.29.0.1
# Of its network card. Without one of its own, a network takes that of one of its machines, and another one when
# that machine goes off: the others would go on looking for the internet where it was.
card=02:00:ac:1d:00:01
unit="$name-network.service"
comment="Labs of $name"

quietly() { "$@" > /dev/null 2>&1 || true; }
stop() { echo "$1" >&2; exit 1; }
network() { pvesh get "/nodes/$node/network/$1" --output-format json 2> /dev/null; }
exists() { [ -e "/sys/class/net/$1" ] || network "$1" > /dev/null; }
# Whether a network is one of those that this makes.
is_own() { network "$1" | grep -q "\"comments\" *: *\"$comment"; }

# The address with which this server goes out. The first one that it has can be that of the labs, or of
# another network that nobody outside knows. Without a way out, any other than that of the labs.
address() {
    way=$(ip -4 route get 1.1.1.1 2> /dev/null | sed -n 's/.* src \([^ ]*\).*/\1/p')
    echo "${way:-$(hostname -I | tr ' ' '\n' | grep -Fvx "$gate" | head -n 1)}"
}

apply_network() {
    pvesh set "/nodes/$node/network" > /dev/null
    trap - EXIT
}

# They would be applied with those of the labs, and could leave the server without its network.
[ ! -e /etc/network/interfaces.new ] ||
    stop "The network of this server has changes that are not applied yet. Apply or revert them first."
# Those that this leaves halfway if it fails would look the same the next time.
trap 'quietly pvesh delete "/nodes/$node/network"' EXIT

if [ "$action" = remove ]; then
    [ -z "$(qm list 2> /dev/null | awk -v start="$name-" 'index($2, start) == 1')" ] ||
        stop "There are still labs. Delete them first in the application."
    # The systems that were installed are kept in machines.
    for image in $(qm list 2> /dev/null | awk -v start="installed-$name-" 'index($2, start) == 1 { print $1 }'); do
        qm destroy "$image" --purge
    done
    quietly systemctl disable --now "$unit"
    rm -f "$rules" "/etc/systemd/system/$unit"
    quietly pveum user delete "$user"
    quietly pveum role delete "$name"
    quietly pvesh delete "/pools/$name"
    quietly pvesm remove "$name"
    rm -rf "$folder"
    left=
    for network in labs labsout; do
        if is_own "$network"; then
            pvesh delete "/nodes/$node/network/$network" > /dev/null
        elif exists "$network"; then
            left="$left $network"
        fi
    done
    apply_network
    [ -z "$left" ] || echo "Not made for the labs, so it stays:$left"
    echo "Nothing else is left."
    exit
fi

for network in labs labsout; do
    ! exists "$network" || is_own "$network" ||
        stop "This server already has a network called $network, which is not of the labs. Give it another name first."
done

# What the key can do, and only in the places of below.
privileges="Datastore.Allocate Datastore.AllocateSpace Datastore.AllocateTemplate Datastore.Audit Pool.Audit \
SDN.Use Sys.Audit VM.Allocate VM.Audit VM.Clone VM.Config.CDROM VM.Config.CPU VM.Config.Disk VM.Config.HWType \
VM.Config.Memory VM.Config.Network VM.Config.Options VM.Console VM.GuestAgent.Unrestricted VM.PowerMgmt \
VM.Snapshot VM.Snapshot.Rollback"
quietly pveum role add "$name"
pveum role modify "$name" --privs "$privileges"
quietly pvesh create /pools --poolid "$name"
mkdir -p "$folder"
quietly pvesm add dir "$name" --path "$folder" --content images,import,iso --nodes "$node"

[ -x /usr/sbin/nft ] || apt-get install -qq --yes nftables > /dev/null

# One network for all the labs, without any cable: each one has its own number in it. The other one only
# leads to the internet.
make_network() {
    exists "$1" || pvesh create "/nodes/$node/network" --iface "$@" --type bridge --autostart 1 \
        --comments "$comment" > /dev/null
}
make_network labs --bridge_vlan_aware 1
make_network labsout --cidr "$gate/16"
apply_network
cat > "$rules" <<END
table inet labs
delete table inet labs
table bridge labs
delete table bridge labs
table inet labs {
    chain input {
        type filter hook input priority -10; policy accept;
        iifname "labsout" drop
    }
    chain forward {
        type filter hook forward priority -10; policy accept;
        iifname "labsout" ip daddr { 0.0.0.0/8, 10.0.0.0/8, 100.64.0.0/10, 127.0.0.0/8, 169.254.0.0/16, 172.16.0.0/12, 192.168.0.0/16, 224.0.0.0/3 } drop
        iifname "labsout" meta nfproto ipv6 drop
        oifname "labsout" ct state established,related accept
        oifname "labsout" drop
    }
    chain postrouting {
        type nat hook postrouting priority 90; policy accept;
        ip saddr 172.29.0.0/16 oifname != "labsout" masquerade
    }
}
table bridge labs {
    chain forward {
        type filter hook forward priority -10; policy accept;
        meta ibrname "labsout" drop
    }
}
END
cat > "/etc/systemd/system/$unit" <<END
[Unit]
After=networking.service pve-firewall.service
PartOf=networking.service
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/sbin/sysctl -q -w net.ipv4.ip_forward=1
ExecStart=/usr/sbin/ip link set dev labsout address $card
ExecStart=/usr/sbin/nft -f $rules
ExecReload=/usr/sbin/ip link set dev labsout address $card
ExecReload=/usr/sbin/nft -f $rules
ExecStop=/usr/sbin/nft delete table inet labs
ExecStop=/usr/sbin/nft delete table bridge labs
[Install]
WantedBy=multi-user.target
END
systemctl daemon-reload
systemctl enable --quiet "$unit"
# The labs that there are go on: if the rules were taken away first, what goes out meanwhile would be lost.
systemctl reload-or-restart "$unit"

quietly pveum user add "$user"
quietly pveum user token remove "$user" "$token"
secret=$(pveum user token add "$user" "$token" --privsep 0 --output-format json | sed 's/.*"value" *: *"\([^"]*\)".*/\1/')
for path in "/pool/$name" "/storage/$name" "/nodes/$node" /sdn/zones/localnetwork/labs /sdn/zones/localnetwork/labsout; do
    pveum acl modify "$path" --users "$user" --roles "$name"
done
certificate=/etc/pve/local/pveproxy-ssl.pem
[ -f "$certificate" ] || certificate=/etc/pve/local/pve-ssl.pem
echo
echo "Address:     https://$(address):8006"
echo "Token:       $user!$token"
echo "Secret:      $secret"
echo "Fingerprint: $(openssl x509 -in "$certificate" -noout -fingerprint -sha256 | cut -d= -f2)"
)
