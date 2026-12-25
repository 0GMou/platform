# What the cloud of Amazon tells to a machine. It goes inside the first thing that the machine runs.
def cards():
    """The hardware address of each card, its address and its network."""
    token = ask("latest/api/token", "PUT", **{"X-aws-ec2-metadata-token-ttl-seconds": "300"})
    key = {"X-aws-ec2-metadata-token": token}
    folder = "latest/meta-data/network/interfaces/macs/"
    for mac in ask(folder, **key).split():
        own = f"{folder}{mac.strip('/')}/"
        addresses = ask(own + "local-ipv4s", **key).split()
        yield mac.strip("/"), addresses[0], ask(own + "subnet-ipv4-cidr-block", **key)
