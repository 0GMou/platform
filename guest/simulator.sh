#!/bin/bash
# Installs Cisco Modeling Labs in a new Ubuntu 24.04, without asking anything. The application leaves next
# to it what the learner has downloaded, and how it has to be configured. The steps are those of Cisco for
# the clouds: https://github.com/CiscoDevNet/cloud-cml
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
folder=$(dirname "$(readlink -f "$0")")
packages=$folder/packages
library=/var/lib/libvirt/images
settings=/etc/virl2-base-config.yml
pending=/etc/.virl2_unconfigured
bridges=/usr/local/bin/virl2-bridge-setup.py
door=@name@-simulator
install="apt-get install --yes --quiet -o Dpkg::Options::=--force-confmiss -o Dpkg::Options::=--force-confnew"

# What a new system does on its own would have the packages taken.
systemctl disable --now unattended-upgrades.service apt-daily.timer apt-daily-upgrade.timer || true
echo 'DPkg::Lock::Timeout "600";' > /etc/apt/apt.conf.d/90-wait

echo "Images of the devices"
mkdir -p /mnt/images "$library"
mount -o loop,ro "$folder/images.iso" /mnt/images
for part in node-definitions virl-base-images; do
    cp --recursive --no-preserve=ownership "/mnt/images/$part" "$library/"
done
umount /mnt/images
rm "$folder/images.iso"

echo "Packages of Cisco"
mkdir -p "$packages"
tar --extract --no-same-owner --file "$folder/program.pkg" --directory "$packages"
rm "$folder/program.pkg"
architecture=$(dpkg --print-architecture)
own=()
version=
while IFS= read -r file; do
    case $(dpkg-deb --field "$file" Architecture) in
        "$architecture" | all) own+=("$file") ;;
        *) continue ;;
    esac
    if [ "$(dpkg-deb --field "$file" Package)" = cml2 ]; then
        version=$(dpkg-deb --field "$file" Version)
    fi
done < <(find "$packages" -name '*.deb' | sort)
[ -n "$version" ] || { echo "There is no Cisco Modeling Labs in the file."; exit 1; }
echo "Cisco Modeling Labs $version"

echo "Packages of the system"
apt-get update --quiet
# The one of the web server has to be there before the others change it.
$install ca-certificates curl network-manager nginx-common python3-yaml
install -d -m 0755 /etc/apt/keyrings
curl --fail --silent --show-error --location https://download.docker.com/linux/ubuntu/gpg -o /etc/apt/keyrings/docker.asc
chmod a+r /etc/apt/keyrings/docker.asc
. /etc/os-release
echo "deb [arch=$architecture signed-by=/etc/apt/keyrings/docker.asc] https://download.docker.com/linux/ubuntu $VERSION_CODENAME stable" > /etc/apt/sources.list.d/docker.list
apt-get update --quiet
# The program does not find its images in the other way that Docker has of keeping them.
mkdir -p /etc/docker
echo '{ "storage-driver": "overlay2" }' > /etc/docker/daemon.json
$install dnsmasq-base cockpit-networkmanager cockpit-packagekit cockpit-storaged fontconfig fonts-dejavu-core \
    fonts-dejavu-mono ovmf qemu-system-x86 qemu-utils seabios swtpm swtpm-tools xfonts-base xfonts-utils \
    docker-buildx-plugin docker-compose-plugin "${own[@]}"
rm -r "$packages"

# Whether the program answers, and whether it says that it can be used.
answer=
does_answer() {
    answer=$(curl --insecure --silent --show-error --max-time 20 https://127.0.0.1/api/v0/system_information 2>&1) &&
        grep --quiet '"ready"' <<< "$answer"
}
is_ready() {
    does_answer && grep --quiet '"ready": *true' <<< "$answer"
}
# Waits until something is so: the times it looks, and what.
wait_until() {
    for _ in $(seq "$1"); do
        if "$2"; then return 0; fi
        sleep 5
    done
    return 1
}

echo "Settings"
install -m 0600 "$folder/settings.json" "$settings"
python3 - "$settings" <<'END'
import glob, json, subprocess, sys, yaml

routes = json.loads(subprocess.check_output(["ip", "-json", "route", "show", "default"]))
card = min(routes, key=lambda route: route.get("metric", 0))["dev"]
with open(sys.argv[1]) as file:
    settings = json.load(file)
settings["primary_interface"] = card
with open(sys.argv[1], "w") as file:
    yaml.safe_dump(settings, file)
# The program manages the network with this one.
for name in glob.glob("/etc/netplan/*cloud-init.yaml"):
    with open(name) as file:
        plan = yaml.safe_load(file)
    plan["network"]["renderer"] = "NetworkManager"
    with open(name, "w") as file:
        yaml.safe_dump(plan, file)
END
systemctl restart NetworkManager
netplan apply
# Nobody is in front of its screen.
sed -i 's/^Standard/#&/' /lib/systemd/system/virl2-initial-setup.service
touch "$pending"
systemctl daemon-reload
systemctl stop getty@tty1.service || true
# What configures it leaves without doing it, and without saying so, if the program does not answer in time.
if systemctl cat virl2.target > /dev/null 2>&1; then
    systemctl start virl2.target
    wait_until 60 does_answer || echo "It does not answer yet: $answer"
fi
systemctl enable --now virl2-initial-setup.service
for _ in $(seq 60); do
    [ -e "$pending" ] || break
    sleep 5
done
[ ! -e "$pending" ] || { echo "It has not been configured."; exit 1; }
# Its card is the only way out, and it stays as it is, also the next time it starts.
if [ -e "$bridges" ]; then
    HOME=/var/local/virl2 "$bridges" --delete || true
    sed -i '2iexit()' "$bridges"
fi
find /etc/netplan -maxdepth 1 -name '*.yaml' ! -name '*cloud-init.yaml' -delete
netplan apply

echo "The way in for the application"
cat > "/etc/systemd/system/$door.socket" <<END
[Socket]
ListenStream=vsock::@port@
[Install]
WantedBy=sockets.target
END
cat > "/etc/systemd/system/$door.service" <<END
[Service]
ExecStart=/usr/lib/systemd/systemd-socket-proxyd 127.0.0.1:443
END
systemctl daemon-reload
systemctl enable --now "$door.socket"
if wait_until 60 is_ready; then
    echo "Done"
    exit 0
fi

# What is known of why it does not start, without its keys.
tell() {
    python3 - "$folder/settings.json" <<'END'
import json, ssl, subprocess, sys, urllib.request

with open(sys.argv[1]) as file:
    settings = json.load(file)
secrets = [settings["compute_secret"], *(user["password"] for user in settings["admins"].values())]


def show(text):
    for secret in secrets:
        text = text.replace(secret, "***")
    print(text.strip(), flush=True)


def run(command):
    done = subprocess.run(["sh", "-c", command], capture_output=True, text=True, errors="replace")
    show(f"$ {command}\n{done.stdout}{done.stderr}")


def ask(path, body=None, key=None):
    request = urllib.request.Request(f"https://127.0.0.1/api/v0/{path}", json.dumps(body).encode() if body else None)
    request.add_header("Content-Type", "application/json")
    if key:
        request.add_header("Authorization", f"Bearer {key}")
    # It is this same machine, and its certificate is its own.
    context = ssl._create_unverified_context()
    with urllib.request.urlopen(request, timeout=20, context=context) as answer:
        return json.load(answer)


try:
    show(json.dumps(ask("system_information")))
    key = ask("authenticate", settings["admins"]["controller"])
    show(json.dumps(ask("diagnostics/startup_scheduler", key=key)))
except Exception as error:
    show(f"{type(error).__name__}: {error}")
run("uname -r; ls -l /dev/kvm; getent hosts $(hostname); docker info 2>&1 | head -40")
run("systemctl --failed --plain --no-legend; systemctl list-jobs --no-legend")
run("systemctl list-units --all --plain --no-legend 'virl2*' 'libvirt*' 'docker*' 'nfs*' 'rpc*'")
run("tail -n 80 /var/log/virl2/setup/virl2-initial-setup.log")
run("journalctl --boot --no-pager --priority warning --output cat --lines 80")
for unit in ("configure", "core-driver", "lowlevel-driver", "licensing", "docker-shim", "fabric", "compute-setup", "controller"):
    run(f"journalctl --boot --no-pager --unit virl2-{unit} --lines 40")
END
}
echo "It does not start:"
tell || true
echo "Again"
systemctl restart virl2.target || true
if wait_until 120 is_ready; then
    echo "Done"
    exit 0
fi
tell || true
echo "It does not start."
exit 1
