#!/usr/bin/python3
# The first thing that a machine of the cloud runs. It leaves in its place what any other machine of a lab
# reads from its disc, and starts again to read it. What only the cloud knows is written here: the real
# addresses of its cards, and how to go out.
import base64, ipaddress, json, os, subprocess, time, urllib.request

SEED = "/var/lib/cloud/seed/nocloud"
CLOUD = "http://169.254.169.254/"
FILES = json.loads("""@files@""")
# Address of each card in its network, with the one that it has in those files.
CARDS = json.loads("""@addresses@""")
ACCESS = "@access@"
AGENT = "@agent@"
# If anything fails before the program of the application can turn the machine off, it does it itself.
MINUTES = "30"
# Seconds during which it asks the cloud again, which can take a while to give it all its cards.
PATIENCE = 900
WATCH = {
    "service": f"[Service]\nType=oneshot\nExecCondition=/bin/sh -c '! systemctl -q is-active {AGENT}'\nExecStart=/usr/bin/systemctl poweroff\n",
    "timer": f"[Timer]\nOnBootSec={MINUTES}min\nOnUnitActiveSec={MINUTES}min\nOnUnitInactiveSec={MINUTES}min\n\n[Install]\nWantedBy=timers.target\n",
}

for kind, content in WATCH.items():
    with open(f"/etc/systemd/system/lab-watch.{kind}", "w") as file:
        file.write(content)
subprocess.run(["systemctl", "enable", "--now", "--no-block", "lab-watch.timer"])


def ask(path, method="GET", **headers):
    request = urllib.request.Request(CLOUD + path, method=method, headers=headers)
    # It never goes through a proxy.
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    return opener.open(request, timeout=10).read().decode()


@cards@


def look():
    """What the cloud has given to this machine, in the place of what was written for it."""
    changes = {}
    for mac, address, network in cards():
        if address in CARDS:
            changes[CARDS[address]] = mac
            continue
        # The one that is not in the certification is the way in.
        network = ipaddress.ip_network(network)
        changes[ACCESS] = mac
        changes["192.0.2.1/32"] = f"{address}/{network.prefixlen}"
        changes["192.0.2.1"] = address
        changes["192.0.2.2"] = str(network[1])
    if missing := {ACCESS, *CARDS.values()} - changes.keys():
        raise LookupError(f"cards that are not there yet: {missing}")
    return changes


# This only runs once, and the network of the machine may not be ready yet.
limit = time.monotonic() + PATIENCE
while True:
    try:
        changes = look()
        break
    except (OSError, LookupError, ValueError) as error:
        if time.monotonic() > limit:
            raise
        print("lab: the cloud does not say what this machine has:", repr(error), flush=True)
        time.sleep(1)

os.makedirs(SEED, mode=0o700, exist_ok=True)
for name, content in FILES.items():
    content = base64.b64decode(content).decode()
    for before, after in changes.items():
        content = content.replace(before, after)
    with open(os.open(os.path.join(SEED, name), os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "w") as file:
        file.write(content)
# The last one is the one that counts, and some images have others.
with open("/etc/cloud/cloud.cfg.d/zz-lab.cfg", "w") as file:
    file.write("datasource_list: [NoCloud]\n")
# What it has written for the cloud would be in the way.
subprocess.run(["cloud-init", "clean", "--logs"])
os.sync()
subprocess.run(["systemctl", "--force", "--force", "reboot"])
