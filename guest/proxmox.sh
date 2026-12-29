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
unit="$name-network.service"

quietly() { "$@" > /dev/null 2>&1 || true; }

if [ "$action" = remove ]; then
    if [ -n "$(qm list 2> /dev/null | awk -v start="$name-" 'index($2, start) == 1')" ]; then
        echo "There are still labs. Delete them first in the application." >&2
        exit 1
    fi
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
    quietly pvesh delete "/nodes/$node/network/labs"
    quietly pvesh delete "/nodes/$node/network/labsout"
    pvesh set "/nodes/$node/network" > /dev/null
    echo "Nothing is left."
    exit
fi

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
quietly pvesh create "/nodes/$node/network" --iface labs --type bridge --autostart 1 --bridge_vlan_aware 1
quietly pvesh create "/nodes/$node/network" --iface labsout --type bridge --autostart 1 --cidr 172.29.0.1/16
pvesh set "/nodes/$node/network" > /dev/null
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
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/sbin/sysctl -q -w net.ipv4.ip_forward=1
ExecStart=/usr/sbin/nft -f $rules
ExecStop=/usr/sbin/nft delete table inet labs
ExecStop=/usr/sbin/nft delete table bridge labs
[Install]
WantedBy=multi-user.target
END
systemctl daemon-reload
systemctl enable --quiet "$unit"
systemctl restart "$unit"

quietly pveum user add "$user"
quietly pveum user token remove "$user" "$token"
secret=$(pveum user token add "$user" "$token" --privsep 0 --output-format json | sed 's/.*"value" *: *"\([^"]*\)".*/\1/')
for path in "/pool/$name" "/storage/$name" "/nodes/$node" /sdn/zones/localnetwork/labs /sdn/zones/localnetwork/labsout; do
    pveum acl modify "$path" --users "$user" --roles "$name"
done
certificate=/etc/pve/local/pveproxy-ssl.pem
[ -f "$certificate" ] || certificate=/etc/pve/local/pve-ssl.pem
echo
echo "Address:     https://$(hostname -I | awk '{ print $1 }'):8006"
echo "Token:       $user!$token"
echo "Secret:      $secret"
echo "Fingerprint: $(openssl x509 -in "$certificate" -noout -fingerprint -sha256 | cut -d= -f2)"
)
