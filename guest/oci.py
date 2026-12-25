# What the cloud of Oracle tells to a machine. It goes inside the first thing that the machine runs.
def cards():
    """The hardware address of each card, its address and its network."""
    for card in json.loads(ask("opc/v2/vnics/", Authorization="Bearer Oracle")):
        yield card["macAddr"].lower(), card["privateIp"], card["subnetCidrBlock"]


# Its images only let SSH in, with rules that no other machine of a lab has. The networks of the lab
# already decide who reaches each machine.
subprocess.run(["systemctl", "disable", "--no-block", "netfilter-persistent.service"])
for rules in ("rules.v4", "rules.v6"):
    if os.path.exists(f"/etc/iptables/{rules}"):
        os.remove(f"/etc/iptables/{rules}")
# What the machine has read here has its keys, and Oracle does not let anyone delete it. Once it has
# started again, only its administrator could look at it, who also has them in the machine.
with open("/etc/systemd/system/lab-apart.service", "w") as file:
    file.write(
        "[Service]\nType=oneshot\nRemainAfterExit=yes\n"
        "ExecStart=/bin/sh -c 'ip route replace prohibit 169.254.169.254/32'\n\n"
        "[Install]\nWantedBy=multi-user.target\n"
    )
subprocess.run(["systemctl", "enable", "--no-block", "lab-apart.service"])
