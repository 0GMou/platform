"""Something that behaves like the cloud of Amazon for the tests: Moto answers, and each machine that it
says that exists is a real one of QEMU, with the network, the disks and the information about itself that
the cloud would give it. It is not the cloud: it proves what the machines do, and not that Amazon admits
what is asked.

    server.py <image of the disk> <folder> [port]

With `-` instead of the image there are no machines, and only what is asked is looked at.

It needs to be root, Moto (`start.sh` says which one), qemu-system-x86_64, dnsmasq, socat and ip.
"""

import base64
import html
import http.server
import io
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
import urllib.parse

OWNER, IMAGE = "136693071363", "debian-13-amd64-20261217-2695"
PLACE = "/dev/xvda"
METADATA = "169.254.169.254"
# Whoever enters does it from another network, so the machines need to know how to answer.
LEARNER = "198.51.100.1"
MEMORY = {"nano": 512, "micro": 1024, "small": 2048, "medium": 4096, "large": 8192, "xlarge": 16384}
# Seconds between two copies of the same disk.
COPY_PAUSE = 15
# Seconds that making a copy takes.
COPY_TIME = 5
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
    asked = set()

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

    def is_first_time(self):
        """Whether the program of a lab asks for the first time from this machine."""
        machine = self.client_address[0]
        if not self.headers.get("User-Agent", "").startswith("Python-urllib") or machine in self.asked:
            return False
        self.asked.add(machine)
        return True

    def do_GET(self):
        if self.is_first_time():
            # The cloud does not always answer, and the machine has to ask again.
            return self.answer(503)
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


# What is asked, compared with what Amazon says that can be asked: Moto ignores what it does not know.


class Model:
    def __init__(self):
        import botocore.session

        session = botocore.session.get_session()
        # Those with the same way of asking, by their versions.
        self.services = {
            model.api_version: model
            for model in map(session.get_service_model, ("ec2", "iam", "sts", "cloudformation"))
        }
        names = {"CloudApiService": "cloudcontrol", "AWSPriceListService": "pricing"}
        self.targets = {name: session.get_service_model(own) for name, own in names.items()}

    @staticmethod
    def field(shape, name, member, is_ec2):
        """How a field of a question is written."""
        written = member.serialization.get("queryName")
        written = written or member.serialization.get("name", name)
        return written[:1].upper() + written[1:] if is_ec2 else written

    def follow(self, shape, path, is_ec2):
        """Whether a path as `Filter.1.Name` leads somewhere."""
        if shape.type_name == "structure":
            if not path:
                return False
            for name, member in shape.members.items():
                if self.field(shape, name, member, is_ec2) == path[0]:
                    return self.follow(member, path[1:], is_ec2)
            return False
        if shape.type_name == "list":
            if not is_ec2 and path[:1] == ["member"]:
                path = path[1:]
            return bool(path) and path[0].isdigit() and self.follow(shape.member, path[1:], is_ec2)
        return not path

    def check(self, target, asked):
        """The same with what is asked in JSON."""
        from botocore.validate import ParamValidator

        service, action = target.split(".")
        shape = self.targets[service].operation_model(action).input_shape
        unknown = asked.keys() - shape.members.keys()
        report = ParamValidator().validate(asked, shape)
        return f"{action} does not know {unknown}" if unknown else report.generate_report()

    def problem(self, fields):
        model = self.services.get(fields.get("Version", [""])[0])
        action = fields.get("Action", [""])[0]
        if model is None or action not in model.operation_names:
            return f"{action} does not exist"
        shape = model.operation_model(action).input_shape
        is_ec2 = model.service_name == "ec2"
        for name in fields.keys() - {"Action", "Version"}:
            if shape is None or not self.follow(shape, name.split("."), is_ec2):
                return f"{action} does not know {name}"
        written = [name.split(".")[0] for name in fields]
        for name in shape.required_members if shape else []:
            if self.field(shape, name, shape.members[name], is_ec2) not in written:
                return f"{action} needs {name}"
        return None


# What Moto does not have. The kinds of things and the prices are those that Amazon publishes.

FOLDER = pathlib.Path(__file__).parent
TYPES = json.loads((FOLDER / "types.json").read_text())
PRICES = json.loads((FOLDER / "prices.json").read_text())


class Unknown(Exception):
    pass


class Others:
    def __init__(self):
        self.requests = {}

    @staticmethod
    def things(backend, kind):
        def tags(one):
            return [{"Key": tag["key"], "Value": tag["value"]} for tag in one.get_tags()]

        if kind == "AWS::EC2::VPC":
            return {
                one.id: {"VpcId": one.id, "CidrBlock": one.cidr_block, "Tags": tags(one)}
                for one in backend.vpcs.values()
            }
        if kind == "AWS::EC2::Instance":
            return {
                "i-plain": {"InstanceId": "i-plain"},
                "i-role": {"InstanceId": "i-role", "IamInstanceProfile": "administrator"},
            }
        return {
            one.id: {"SubnetId": one.id, "VpcId": one.vpc_id, "CidrBlock": one.cidr_block, "Tags": tags(one)}
            for one in backend.describe_subnets()
        }

    def make(self, backend, kind, wanted):
        """What fails also says it later, and not when it is asked for."""
        token = f"request-{len(self.requests)}"
        event = {"TypeName": kind, "RequestToken": token, "Operation": "CREATE"}
        try:
            if kind == "AWS::EC2::VPC":
                made = backend.create_vpc(wanted["CidrBlock"])
            else:
                made = backend.create_subnet(wanted["VpcId"], wanted["CidrBlock"])
            made.add_tags({tag["Key"]: tag["Value"] for tag in wanted.get("Tags", [])})
            self.requests[token] = event | {"OperationStatus": "SUCCESS", "Identifier": made.id}
        except Exception as error:
            failure = {"OperationStatus": "FAILED", "ErrorCode": "InvalidRequest"}
            self.requests[token] = event | failure | {"StatusMessage": str(error)}
        return event | {"OperationStatus": "IN_PROGRESS"}

    def answer(self, backend, action, asked):
        if action == "GetProducts":
            filters = {one["Field"]: one["Value"] for one in asked["Filters"]}
            filters["servicecode"] = asked["ServiceCode"]

            def is_wanted(product):
                product = product["product"]
                facts = {"productFamily": product["productFamily"], **product["attributes"]}
                return all(facts.get(name) == value for name, value in filters.items())

            return {"PriceList": [json.dumps(one) for one in PRICES if is_wanted(one)]}
        if action == "GetResourceRequestStatus":
            return {"ProgressEvent": self.requests[asked["RequestToken"]]}
        kind, name = asked["TypeName"], asked.get("Identifier")
        if action == "CreateResource":
            return {"ProgressEvent": self.make(backend, kind, json.loads(asked["DesiredState"]))}
        things = self.things(backend, kind)
        if action == "ListResources":
            # Only what identifies each one is always there.
            found = [{"Identifier": name, "Properties": "{}"} for name in things]
            return {"TypeName": kind, "ResourceDescriptions": found}
        if name not in things:
            raise Unknown
        if action == "GetResource":
            whole = {"Identifier": name, "Properties": json.dumps(things[name])}
            return {"TypeName": kind, "ResourceDescription": whole}
        token = f"request-{len(self.requests)}"
        event = {"TypeName": kind, "Identifier": name, "RequestToken": token, "Operation": "DELETE"}
        try:
            backend.delete_vpc(name) if kind == "AWS::EC2::VPC" else backend.delete_subnet(name)
            self.requests[token] = event | {"OperationStatus": "SUCCESS"}
        except Exception as error:
            failure = {"OperationStatus": "FAILED", "ErrorCode": "GeneralServiceException"}
            self.requests[token] = event | failure | {"StatusMessage": str(error)}
        return {"ProgressEvent": event | {"OperationStatus": "IN_PROGRESS"}}


# The machines.


class Cloud:
    # Who tells a machine what it has.
    program = __file__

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
            run("ip", "address", "add", f"{LEARNER}/32", "dev", "lo", inside=name)
            facts = self.folder / "facts" / name
            facts.mkdir(parents=True)
            program = launch(sys.executable, self.program, "--metadata", facts, inside=name)
            self.networks[network] = [program]
        return name

    def close_network(self, network):
        for program in self.networks.pop(network):
            program.kill()
            program.wait()
        run("ip", "netns", "del", "v" + network[-10:])

    def part(self, part, inside):
        """The part of a network in which some cards are."""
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

    def plug(self, card, inside):
        """The end of the cable of a card, which receives its address."""
        bridge = self.part(card.subnet, inside)
        tap = "t" + card.id[-10:]
        exists = subprocess.run(["ip", "-n", inside, "link", "show", tap], capture_output=True)
        if exists.returncode:
            run("ip", "tuntap", "add", tap, "mode", "tap", inside=inside)
            run("ip", "link", "set", tap, "master", bridge, "up", inside=inside)
        host = f"{card.mac_address},{card.private_ip_address}\n"
        (self.parts[card.subnet.id] / tap).write_text(host)
        return tap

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
            tap = self.plug(card, inside)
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
                asked = name if isinstance(name, dict) else {"execute": name}
                talk.write(json.dumps(asked) + "\n")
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
        target = f"ip netns exec {inside} socat STDIO TCP\\:{card.private_ip_address}\\:{port}\\,bind={LEARNER}\\,connect-timeout=5"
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
    has_machines = image != "-"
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
    from moto.core.utils import utcnow
    from moto.ec2.models.amis import Ami
    from moto.ec2.models.elastic_block_store import Snapshot
    from werkzeug.serving import run_simple

    disk = {"DeviceName": PLACE, "Ebs": {"SnapshotId": "snap-0", "VolumeSize": 8, "VolumeType": "gp3"}}
    Ami.block_device_mappings = property(lambda _: [disk])
    age = lambda copy: (utcnow() - copy.start_time).total_seconds()
    state = lambda copy: "pending" if age(copy) < COPY_TIME else "completed"
    Snapshot.status = property(state, lambda copy, _: None)

    cloud = Cloud(pathlib.Path(image).resolve(), folder)
    moto = DomainDispatcherApplication(create_backend_app)

    model, others = Model(), Others()

    def answer_others(environment, start, asked):
        """What is not for Moto."""
        from moto.ec2.models import ec2_backends

        target = environment.get("HTTP_X_AMZ_TARGET", "")
        if target.split(".")[0] in model.targets:
            asked = json.loads(asked)
            problem = model.check(target, asked)
            if problem:
                print("WRONG", problem, flush=True)
                status, said = "400 Bad Request", {"__type": "ValidationException", "message": problem}
            else:
                region = environment["HTTP_AUTHORIZATION"].split("/")[2]
                backend = ec2_backends["123456789012"][region]
                try:
                    status, said = "200 OK", others.answer(backend, target.split(".")[1], asked)
                except Unknown:
                    status, said = "400 Bad Request", {"__type": "ResourceNotFoundException"}
            start(status, [("Content-Type", "application/x-amz-json-1.0")])
            return [json.dumps(said).encode()]
        if b"Action=DescribeType&" in asked:
            kind = TYPES.get(urllib.parse.parse_qs(asked.decode())["TypeName"][0])
            schema = html.escape(json.dumps(kind))
            start("200 OK", [("Content-Type", "text/xml")])
            result = f"<DescribeTypeResult><Schema>{schema}</Schema></DescribeTypeResult>"
            return [f"<DescribeTypeResponse>{result}</DescribeTypeResponse>".encode()]
        return None

    # Regions in which a machine has just been asked to turn on, and nobody has been told no yet.
    turning_on = set()
    # Whether each of the next questions about the machines of a region is answered without them.
    hidden = {}

    def is_hidden(environment, action):
        """The cloud can stop showing for a moment what it has just made, even after having shown it."""
        region = environment.get("HTTP_AUTHORIZATION", "//").split("/")[2]
        if action == "RunInstances":
            hidden[region] = [True, False, True]
        return action == "DescribeInstances" and bool(hidden.get(region)) and hidden[region].pop(0)

    def is_unfinished(environment, fields):
        """Whether it deletes a copy that is being made, or the disk from which it is made."""
        from moto.ec2.models import ec2_backends

        names = {"DeleteSnapshot": "SnapshotId", "DeleteVolume": "VolumeId", "TerminateInstances": "InstanceId.1"}
        name = names.get(fields["Action"][0])
        if name is None:
            return False
        region = environment.get("HTTP_AUTHORIZATION", "//").split("/")[2]
        copies = list(ec2_backends["123456789012"][region].snapshots.values())
        pending = [copy for copy in copies if copy.status == "pending"]
        machine = lambda copy: copy.volume.attachment and copy.volume.attachment.instance.id
        return any(fields[name][0] in (copy.id, copy.volume.id, machine(copy)) for copy in pending)

    # When the disks of each machine were last copied.
    copied = {}

    def is_too_often(fields):
        """The cloud does not admit two copies of the same disk in a row."""
        if fields["Action"] != ["CreateSnapshots"]:
            return False
        machine, now = fields["InstanceSpecification.InstanceId"][0], time.monotonic()
        if now - copied.get(machine, -COPY_PAUSE) < COPY_PAUSE:
            return True
        copied[machine] = now
        return False

    def refuse(start, code, message):
        start("400 Bad Request", [("Content-Type", "text/xml")])
        error = f"<Error><Code>{code}</Code><Message>{message}</Message></Error>"
        return [f"<Response><Errors>{error}</Errors></Response>".encode()]

    def is_too_soon(environment, action):
        """What the cloud says about a machine that turns on can be old, but it does not admit an address yet."""
        region = environment.get("HTTP_AUTHORIZATION", "//").split("/")[2]
        if action == "StartInstances":
            turning_on.add(region)
        elif action == "AssociateAddress" and region in turning_on:
            turning_on.remove(region)
            return True
        return False

    def answer(environment, start):
        size = int(environment.get("CONTENT_LENGTH") or 0)
        asked = environment["wsgi.input"].read(size)
        environment["wsgi.input"] = io.BytesIO(asked)
        if environment.get("CONTENT_TYPE", "").startswith("application/x-www-form-urlencoded"):
            fields = urllib.parse.parse_qs(asked.decode(), keep_blank_values=True)
            problem = model.problem(fields)
            if problem:
                print("WRONG", problem, flush=True)
                return refuse(start, "UnknownParameter", problem)
            if is_too_soon(environment, fields["Action"][0]):
                return refuse(start, "IncorrectInstanceState", "The instance is pending.")
            if is_hidden(environment, fields["Action"][0]):
                start("200 OK", [("Content-Type", "text/xml")])
                return [b"<DescribeInstancesResponse><reservationSet/></DescribeInstancesResponse>"]
            if is_unfinished(environment, fields):
                # The cloud admits it, but then the disk stays in the account for hours.
                print("WRONG", fields, flush=True)
                return refuse(start, "UnfinishedCopy", "The copy has not ended.")
            if is_too_often(fields):
                return refuse(start, "SnapshotCreationPerVolumeRateExceeded", "Too many copies.")
        with cloud.lock:
            content = answer_others(environment, start, asked)
        if content:
            return content
        # What was asked for is done, or has begun, when the answer arrives.
        with cloud.lock:
            content = list(moto(environment, start))
            if has_machines:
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
    if has_machines:
        threading.Thread(target=watch, daemon=True).start()
    run_simple("127.0.0.1", int(port), answer, threaded=True)


if __name__ == "__main__":
    serve_metadata(sys.argv[2]) if sys.argv[1] == "--metadata" else main(*sys.argv[1:])
