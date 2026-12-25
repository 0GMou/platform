"""Something that behaves like the cloud of Amazon for the tests: Moto answers, and each machine that it
says that exists is a real one of QEMU, with the network, the disks and the information about itself that
the cloud would give it. It is not the cloud: it proves what the machines do, and not that Amazon admits
what is asked.

    server.py <image of the disk> <folder> [port]

It needs to be root, Moto (`pip install 'moto[ec2,server]'`), qemu-system-x86_64, dnsmasq, socat and ip.
"""

import base64
import http.server
import ipaddress
import json
import os
import pathlib
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time

OWNER, IMAGE = "136693071363", "debian-13-amd64-20261217-2695"
PLACE = "/dev/xvda"
METADATA = "169.254.169.254"
MEMORY = {"nano": 512, "micro": 1024, "small": 2048, "medium": 4096, "large": 8192, "xlarge": 16384}
PORTS = (1000, 1022)
PATIENCE = 60


def run(*command, inside=None):
    if inside:
        command = ("ip", "netns", "exec", inside, *command)
    subprocess.run([str(part) for part in command], check=True, stdout=subprocess.DEVNULL)


def launch(*command, inside=None, **options):
    if inside:
        command = ("ip", "netns", "exec", inside, *command)
    return subprocess.Popen([str(part) for part in command], stdin=subprocess.DEVNULL, **options)


# What a machine asks about itself. It runs inside its network.


class Metadata(http.server.BaseHTTPRequestHandler):
    folder = None

    def log_message(self, *_):
        pass

    def facts(self):
        file = self.folder / f"{self.client_address[0]}.json"
        facts = json.loads(file.read_text()) if file.exists() else {}
        return facts if facts.get("on") else None

    def answer(self, status, content=b""):
        self.send_response(status)
        self.send_header("Content-Length", str(len(content)))
        self.end_headers()
        self.wfile.write(content)

    def do_PUT(self):
        self.answer(200 if self.facts() else 403, b"token")

    def do_GET(self):
        facts = self.facts()
        if facts is None:
            return self.answer(403)
        if self.headers.get("X-aws-ec2-metadata-token") != "token":
            return self.answer(401)
        # The first part is the version.
        path = [part for part in self.path.split("/") if part][1:]
        if path == ["user-data"]:
            return self.answer(200, base64.b64decode(facts["user-data"]))
        found = facts
        for part in path:
            found = found.get(part) if isinstance(found, dict) else None
        if found is None:
            return self.answer(404)
        if isinstance(found, dict):
            found = "\n".join(name + "/" * isinstance(value, dict) for name, value in found.items())
        self.answer(200, found.encode())


def serve_metadata(folder):
    Metadata.folder = pathlib.Path(folder)
    http.server.ThreadingHTTPServer((METADATA, 80), Metadata).serve_forever()


# The machines.


class Cloud:
    def __init__(self, image, folder):
        self.image, self.folder = image, folder
        self.lock = threading.RLock()
        self.networks, self.parts, self.machines, self.doors = {}, {}, {}, {}
        self.copies = set()
        for name in ("volumes", "copies", "logs"):
            (folder / name).mkdir(parents=True, exist_ok=True)

    def sync(self):
        """Makes what there is be as Moto says."""
        from moto.ec2.models import ec2_backends

        with self.lock:
            networks, addresses = set(), {}
            for account in list(ec2_backends.values()):
                for backend in list(account.values()):
                    networks |= backend.vpcs.keys()
                    for copy in list(backend.snapshots.values()):
                        self.keep_copy(copy)
                    for group in list(backend.reservations.values()):
                        for machine in group.instances:
                            self.sync_machine(machine)
                    for address in list(backend.addresses):
                        if address.eni:
                            addresses[address.public_ip] = address.eni
            for address in self.doors.keys() - addresses.keys():
                for door in self.doors.pop(address):
                    os.killpg(door.pid, signal.SIGKILL)
            for address, card in addresses.items():
                if address not in self.doors:
                    self.doors[address] = [self.open_door(address, port, card) for port in PORTS]
            for network in self.networks.keys() - networks:
                self.close_network(network)

    def sync_machine(self, machine):
        known = self.machines.get(machine.id)
        is_alive = known is not None and known["program"].poll() is None
        name = machine._state.name
        if name == "running":
            self.write_facts(machine)
            if known is None:
                self.start(machine)
            elif not is_alive:
                # It has turned itself off.
                del self.machines[machine.id]
                self.say(machine, "stopped", 80)
        elif known is None:
            return
        elif name == "terminated" or not is_alive:
            known["program"].kill()
            known["program"].wait()
            del self.machines[machine.id]
            if name != "terminated":
                self.say(machine, "stopped", 80)
        elif "asked" not in known:
            known["asked"] = time.monotonic()
            self.say(machine, "stopping", 64)
            self.command(machine, "system_powerdown")
        elif time.monotonic() - known["asked"] > PATIENCE:
            known["program"].kill()

    @staticmethod
    def say(machine, name, code):
        machine._state.name, machine._state.code = name, code

    def network(self, network):
        name = "v" + network[-10:]
        if network not in self.networks:
            run("ip", "netns", "add", name)
            run("ip", "link", "set", "lo", "up", inside=name)
            run("ip", "address", "add", f"{METADATA}/32", "dev", "lo", inside=name)
            facts = self.folder / "facts" / name
            facts.mkdir(parents=True)
            program = launch(sys.executable, __file__, "--metadata", facts, inside=name)
            self.networks[network] = [program]
        return name

    def close_network(self, network):
        for program in self.networks.pop(network):
            program.kill()
            program.wait()
        run("ip", "netns", "del", "v" + network[-10:])

    def part(self, part, inside):
        name = "b" + part.id[-10:]
        if part.id not in self.parts:
            hosts = self.folder / "hosts" / name
            hosts.mkdir(parents=True)
            network = ipaddress.ip_network(part.cidr_block)
            run("ip", "link", "add", name, "type", "bridge", inside=inside)
            run("ip", "address", "add", f"{network[1]}/{network.prefixlen}", "dev", name, inside=inside)
            run("ip", "link", "set", name, "up", inside=inside)
            program = launch(
                "dnsmasq", "--keep-in-foreground", "--conf-file=/dev/null", "--port=0", "--user=root",
                "--log-facility=-", "--pid-file", "--bind-interfaces", f"--interface={name}",
                f"--dhcp-leasefile={hosts}.leases", f"--dhcp-hostsdir={hosts}",
                f"--dhcp-range={network[0]},static,{network.netmask}", f"--dhcp-option=3,{network[1]}",
                inside=inside, stderr=open(self.folder / "logs" / f"{name}.dhcp", "w"),
            )  # fmt: skip
            self.networks[part.vpc_id].append(program)
            self.parts[part.id] = hosts
        return name

    def write_facts(self, machine):
        macs = {}
        for card in machine.nics.values():
            macs[card.mac_address] = {
                "device-number": str(card.device_index),
                "interface-id": card.id,
                "local-ipv4s": card.private_ip_address,
                "mac": card.mac_address,
                "subnet-ipv4-cidr-block": card.subnet.cidr_block,
            }
        facts = {
            "on": machine.metadata_options.http_endpoint != "disabled",
            "user-data": str(machine.user_data or ""),
            "meta-data": {
                "ami-id": machine.image_id,
                "instance-id": machine.id,
                "instance-type": machine.instance_type,
                "local-hostname": machine.private_dns_name,
                "local-ipv4": machine.private_ip_address,
                "mac": machine.nics[0].mac_address,
                "network": {"interfaces": {"macs": macs}},
                "placement": {"availability-zone": machine.placement.zone},
            },
            "dynamic": {"instance-identity": {"document": json.dumps({"instanceId": machine.id})}},
        }
        folder = self.folder / "facts" / self.network(machine.nics[0].subnet.vpc_id)
        # The machine only asks by the first one of its cards.
        file = folder / f"{machine.private_ip_address}.json"
        content = json.dumps(facts)
        if not file.exists() or file.read_text() != content:
            file.with_suffix(".new").write_text(content)
            file.with_suffix(".new").replace(file)

    def volume(self, volume, is_first):
        file = self.folder / "volumes" / f"{volume.id}.qcow2"
        if not file.exists():
            origin = []
            copy = self.folder / "copies" / f"{volume.snapshot_id}.qcow2"
            if copy.exists():
                origin = ["-b", copy, "-F", "qcow2"]
            elif is_first:
                origin = ["-b", self.image, "-F", "raw"]
            run("qemu-img", "create", "-q", "-f", "qcow2", *origin, file, f"{volume.size}G")
        return file

    def start(self, machine):
        inside = self.network(machine.nics[0].subnet.vpc_id)
        number = machine.id[2:]
        kind = machine.instance_type.split(".")[1]
        command = [
            "qemu-system-x86_64", "-machine", "q35", "-accel", "kvm", "-accel", "tcg", "-cpu", "max",
            "-m", MEMORY[kind], "-smp", "2", "-display", "none",
            "-smbios", "type=0,vendor=Amazon EC2",
            "-smbios", f"type=1,manufacturer=Amazon EC2,product={machine.instance_type},"
            f"serial=ec2{number[3:15]},uuid=ec2{number[:5]}-{number[5:9]}-4{number[9:12]}-8{number[12:15]}-{number[:12]}",
            "-qmp", f"unix:{self.folder}/{machine.id}.qmp,server=on,wait=off",
            "-serial", f"file:{self.folder}/logs/{machine.id}.console",
            "-device", "virtio-rng-pci",
        ]  # fmt: skip
        disks = machine.block_device_mapping.items()
        for index, (place, disk) in enumerate(sorted(disks, key=lambda disk: disk[0] != PLACE)):
            volume = machine.ec2_backend.volumes[disk.volume_id]
            file = self.volume(volume, place == PLACE)
            command += ["-drive", f"if=none,id=disk{index},file={file},format=qcow2"]
            serial = volume.id.replace("-", "")[:20]
            command += ["-device", f"nvme,drive=disk{index},serial={serial},bootindex={index}"]
        for index, card in sorted(machine.nics.items()):
            bridge = self.part(card.subnet, inside)
            tap = "t" + card.id[-10:]
            exists = subprocess.run(["ip", "-n", inside, "link", "show", tap], capture_output=True)
            if exists.returncode:
                run("ip", "tuntap", "add", tap, "mode", "tap", inside=inside)
                run("ip", "link", "set", tap, "master", bridge, "up", inside=inside)
            host = f"{card.mac_address},{card.private_ip_address}\n"
            (self.parts[card.subnet.id] / tap).write_text(host)
            command += ["-netdev", f"tap,id=net{index},ifname={tap},script=no,downscript=no"]
            command += ["-device", f"virtio-net-pci,netdev=net{index},mac={card.mac_address}"]
        log = open(self.folder / "logs" / f"{machine.id}.qemu", "a")
        self.machines[machine.id] = {"program": launch(*command, inside=inside, stderr=log)}

    def command(self, machine, *names):
        """Says something to QEMU, which answers each thing."""
        deadline = time.monotonic() + 10
        while True:
            try:
                line = socket.socket(socket.AF_UNIX)
                line.connect(f"{self.folder}/{machine.id}.qmp")
                break
            except OSError:
                if time.monotonic() > deadline:
                    return
                time.sleep(0.1)
        with line, line.makefile("rw") as talk:
            talk.readline()
            for name in ("qmp_capabilities", *names):
                talk.write(json.dumps({"execute": name}) + "\n")
                talk.flush()
                while "return" not in (answer := json.loads(talk.readline() or '{"return": 0}')):
                    if "error" in answer:
                        raise RuntimeError(answer)

    def keep_copy(self, copy):
        if copy.id in self.copies:
            return
        self.copies.add(copy.id)
        file = self.folder / "volumes" / f"{copy.volume.id}.qcow2"
        if not file.exists():
            return
        attachment = copy.volume.attachment
        machine = attachment and attachment.instance
        is_on = machine and machine.id in self.machines
        # All of what the machine had written is in the copy, as if it had lost its power.
        if is_on:
            self.command(machine, "stop")
        run("cp", "--sparse=always", file, self.folder / "copies" / f"{copy.id}.qcow2")
        if is_on:
            self.command(machine, "cont")

    def open_door(self, address, port, card):
        inside = "v" + card.subnet.vpc_id[-10:]
        target = f"ip netns exec {inside} socat STDIO TCP\\:{card.private_ip_address}\\:{port},connect-timeout=5"
        listen = f"TCP-LISTEN:{port},bind={address},fork,reuseaddr"
        return launch("socat", "-T", "3600", listen, f"EXEC:{target}", start_new_session=True,
                      stderr=subprocess.DEVNULL)  # fmt: skip

    def close(self):
        with self.lock:
            for machine in self.machines.values():
                machine["program"].kill()
            for door in sum(self.doors.values(), []):
                os.killpg(door.pid, signal.SIGKILL)
            for network in list(self.networks):
                self.close_network(network)


def main(image, folder, port="5000"):
    folder = pathlib.Path(folder).resolve()
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    images = [
        {
            "ami_id": "ami-0123456789abcdef0", "name": IMAGE, "owner_id": OWNER, "state": "available",
            "public": True, "virtualization_type": "hvm", "architecture": "x86_64", "platform": None,
            "image_type": "machine", "hypervisor": "xen", "description": "", "image_location": "",
            "root_device_type": "ebs", "root_device_name": PLACE, "sriov": "simple",
        }
    ]  # fmt: skip
    (folder / "images.json").write_text(json.dumps(images))
    os.environ["MOTO_AMIS_PATH"] = str(folder / "images.json")
    from moto.moto_server.werkzeug_app import DomainDispatcherApplication, create_backend_app
    from moto.ec2.models.amis import Ami
    from werkzeug.serving import run_simple

    disk = {"DeviceName": PLACE, "Ebs": {"SnapshotId": "snap-0", "VolumeSize": 8, "VolumeType": "gp3"}}
    Ami.block_device_mappings = property(lambda _: [disk])

    cloud = Cloud(pathlib.Path(image).resolve(), folder)
    moto = DomainDispatcherApplication(create_backend_app)

    def answer(environment, start):
        # What was asked for is done, or has begun, when the answer arrives.
        with cloud.lock:
            content = list(moto(environment, start))
            cloud.sync()
            return content

    def watch():
        while True:
            time.sleep(0.5)
            cloud.sync()

    def leave(*_):
        cloud.close()
        os._exit(0)

    signal.signal(signal.SIGTERM, leave)
    signal.signal(signal.SIGINT, leave)
    threading.Thread(target=watch, daemon=True).start()
    run_simple("127.0.0.1", int(port), answer, threaded=True)


if __name__ == "__main__":
    serve_metadata(sys.argv[2]) if sys.argv[1] == "--metadata" else main(*sys.argv[1:])
