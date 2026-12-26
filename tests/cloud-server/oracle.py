"""Something that behaves like the cloud of Oracle for the tests. It answers as its documentation says, and
refuses whatever its own library for Python would not know how to ask. If it is given an image, each
machine that it says that exists is a real one of QEMU, with a processor of Arm. It is not the cloud: it
proves what the application and the machines do, and not that Oracle admits what is asked.

    oracle.py <image of the disk> <folder> [port]

With `-` instead of the image there are no machines, and only what is asked is looked at.

It needs the library (`start.sh` says which one) and, with machines, to be root, qemu-system-aarch64 with
its UEFI, dnsmasq, socat and ip.

What is only of the tests is in `/test/`: who can ask (`keys`), and what its policy lets it do if it is
given, what the web shows when it receives a key (`preview`), what the rest of an account has
(`others`), the quotas of a part of it (`quotas`), the parts of a region without room (`full`), and
whether anything has gone beyond what is free at any time (`charged`).
"""

import base64
import datetime
import email.utils
import hashlib
import http.server
import importlib
import inspect
import ipaddress
import json
import os
import pathlib
import re
import signal
import shutil
import sys
import threading
import time
import types
import urllib.parse
import uuid

import server

UEFI = "/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd"
GONE = ("TERMINATED", "DELETED", "DETACHED")
# What an account does not pay, and how long it takes to know what has changed.
FREE = {"processors": 2, "memory": 12, "disk": 200, "copies": 5}
LATE = 3
# Seconds that each change takes.
STEP = 0.4
# Things of a list that are given at once.
PAGE = 3
SHAPE = "VM.Standard.A1.Flex"
HOME = "eu-madrid-1"


def now():
    return datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")


class Refused(Exception):
    def __init__(self, status, code, message=""):
        super().__init__(message)
        self.status, self.code = status, code


def missing():
    return Refused(404, "NotAuthorizedOrNotFound", "Authorization failed or requested resource not found.")


def occupied(message):
    return Refused(409, "IncorrectState", message)


# What is asked, compared with what the library of Oracle knows how to ask.


class Library:
    CLIENTS = {
        "20160918": [
            ("core", "ComputeClient"), ("core", "BlockstorageClient"), ("core", "VirtualNetworkClient"),
            ("identity", "IdentityClient"),
        ],
        "20190729": [("limits", "LimitsClient")],
        "20181025": [("limits", "QuotasClient")],
    }  # fmt: skip

    def __init__(self):
        self.actions = []
        for version, clients in self.CLIENTS.items():
            for service, client in clients:
                models = importlib.import_module(f"oci.{service}.models")
                client = getattr(importlib.import_module(f"oci.{service}"), client)
                for _, action in inspect.getmembers(client, inspect.isfunction):
                    self.read(version, models, inspect.getsource(action))

    def read(self, version, models, source):
        path = re.search(r'resource_path = "(.*)"', source)
        if not path:
            return
        body = re.search(r":param oci\.\w+\.models\.(\w+) (\w+): \(required\)", source)
        query = re.search(r"query_params = \{\n(.*?)\n        \}", source, re.S)
        answer = re.search(r'response_type="(?:list\[)?(\w+)', source)
        needed = re.search(r"required_arguments = \[(.*?)\]", source)
        self.actions.append({
            "method": re.search(r'method = "(\w+)"', source)[1],
            "path": re.compile("/" + version + re.sub(r"\{\w+\}", "([^/]+)", path[1].removeprefix("/" + version))),
            "models": models,
            "body": body and body[1],
            "query": re.findall(r'"(\w+)":', query[1]) if query else [],
            "needed": re.findall(r"'(\w+)'", needed[1]) if needed else [],
            "answer": answer and answer[1],
        })  # fmt: skip

    def find(self, method, path, query, body):
        for action in self.actions:
            if action["method"] != method or not action["path"].fullmatch(path):
                continue
            if unknown := query.keys() - set(action["query"]):
                raise Refused(400, "InvalidParameter", f"{path} does not know {unknown}")
            for name in action["needed"]:
                if name in action["query"] and name not in query:
                    raise Refused(400, "MissingParameter", f"{path} needs {name}")
            if action["body"]:
                self.check(action["models"], action["body"], body, whole=True)
            elif body:
                raise Refused(400, "InvalidParameter", f"{path} has no content")
            return action
        raise Refused(404, "NotFound", f"{method} {path}")

    def check(self, models, kind, value, whole):
        """Whether a value is of a kind. `whole` asks for everything that it needs."""
        inside = re.fullmatch(r"(list|dict)(?:\[|\(str, )(.*)(?:\]|\))", kind)
        simple = {"str": str, "int": int, "float": (int, float), "bool": bool, "datetime": str, "object": object}
        if value is None and not whole:
            return
        if inside:
            right = isinstance(value, dict if inside[1] == "dict" else list)
            for one in (value.values() if inside[1] == "dict" else value) if right else []:
                self.check(models, inside[2], one, whole)
        elif kind in simple:
            right = isinstance(value, simple[kind]) and not (kind == "int" and isinstance(value, bool))
        elif right := isinstance(value, dict):
            model = getattr(models, kind)
            if hasattr(model, "get_subtype"):
                model = getattr(models, model.get_subtype(value))
            shape = model()
            names = {written: name for name, written in shape.attribute_map.items()}
            for name, one in value.items():
                if name not in names:
                    raise Refused(400, "InvalidParameter", f"{kind} does not know {name}")
                self.check(models, shape.swagger_types[names[name]], one, whole)
            for written, name in names.items():
                needed = "**[Required]**" in (getattr(model, name).__doc__ or "")
                if whole and needed and value.get(written) is None:
                    raise Refused(400, "MissingParameter", f"{kind} needs {written}")
        if not right:
            raise Refused(400, "InvalidParameter", f"{value!r} is not {kind}")


# What there is.


class Thing:
    """Something of the account, and how it changes with the time."""

    def __init__(self, kind, facts, *steps):
        self.kind, self.id = kind, f"ocid1.{kind.lower()}.oc1..{uuid.uuid4().hex}"
        self.facts = {"id": self.id, "timeCreated": now(), **facts}
        self.id = self.facts["id"]
        self.steps, self.ended, self.parent = [], None, None
        self.go(*steps)

    def go(self, *steps):
        self.steps = [(time.monotonic() + STEP * number, step) for number, step in enumerate(steps)]
        self.move()

    def move(self):
        while self.steps and self.steps[0][0] <= time.monotonic():
            self.facts["lifecycleState"] = self.steps.pop(0)[1]
            if self.state in GONE:
                self.ended = time.monotonic()

    @property
    def state(self):
        return self.facts["lifecycleState"]

    @property
    def is_gone(self):
        return self.state in GONE


PLACES = {
    "vcns": ("Vcn", "TERMINAT"), "subnets": ("Subnet", "TERMINAT"), "networkSecurityGroups": ("NetworkSecurityGroup", "TERMINAT"),
    "internetGateways": ("InternetGateway", "TERMINAT"), "volumes": ("Volume", "TERMINAT"), "bootVolumes": ("BootVolume", "TERMINAT"),
    "volumeBackups": ("VolumeBackup", "TERMINAT"), "bootVolumeBackups": ("BootVolumeBackup", "TERMINAT"),
    "instances": ("Instance", "TERMINAT"), "vnicAttachments": ("VnicAttachment", "DETACH"),
    "volumeAttachments": ("VolumeAttachment", "DETACH"), "bootVolumeAttachments": ("BootVolumeAttachment", "DETACH"),
    "compartments": ("Compartment", "DELET"), "users": ("User", "DELET"), "groups": ("Group", "DELET"),
    "dynamicGroups": ("DynamicGroup", "DELET"),
    "policies": ("Policy", "DELET"), "userGroupMemberships": ("UserGroupMembership", "DELET"), "quotas": ("Quota", "DELET"),
}  # fmt: skip

# What a policy has to say for each question.
NEEDED = {
    "instance-family": ["instances", "images", "vnicAttachments", "volumeAttachments", "bootVolumeAttachments"],
    "volume-family": ["volumes", "bootVolumes", "volumeBackups", "bootVolumeBackups"],
    "virtual-network-family": [
        "vcns", "subnets", "networkSecurityGroups", "internetGateways", "vnics", "routeTables", "securityLists",
    ],
}  # fmt: skip
NEEDED = {name: f"manage {family} in compartment " for family, names in NEEDED.items() for name in names} | {
    "limitDefinitions": "read resource-availability in tenancy", "services": "read resource-availability in tenancy",
    "compartments": "inspect compartments in tenancy", "availabilityDomains": "inspect compartments in tenancy",
    "tenancies": "inspect tenancies in tenancy",
}  # fmt: skip


def fingerprint(public):
    content = "".join(line for line in public.splitlines() if not line.startswith("-"))
    mark = hashlib.md5(base64.b64decode(content)).hexdigest()
    return ":".join(mark[index : index + 2] for index in range(0, 32, 2))


class Oracle:
    """What the cloud does with what is asked. Each thing is asked for in the part of the account that has
    it."""

    def __init__(self, library, machines=None):
        self.library, self.machines = library, machines
        self.lock = threading.RLock()
        self.things, self.keys, self.once = {}, {}, {}
        self.others, self.full, self.used, self.charged = {}, {}, {}, []
        self.accounts, self.quotas, self.asked, self.changed = {}, {}, 0, set()
        self.policies = {}

    def all(self, kind, **wanted):
        found = [one for one in self.things.values() if one.kind == kind and not one.is_gone]
        return [one for one in found if all(one.facts.get(name) == value for name, value in wanted.items())]

    def look(self, kind, name):
        found = self.things.get(name)
        # What does not exist anymore is still there for a while.
        if not found or found.kind != kind or (found.ended and time.monotonic() - found.ended > 5):
            raise missing()
        return found

    def alive(self, kind, name):
        found = self.look(kind, name)
        if found.is_gone or found.state.endswith("ING") and found.state[:4] in ("TERM", "DELE", "DETA"):
            raise missing()
        return found

    def add(self, kind, facts, *steps):
        thing = Thing(kind, facts, *steps)
        self.things[thing.id] = thing
        return thing

    def account(self, place):
        return self.accounts.get(place, place)

    def move(self):
        for thing in list(self.things.values()):
            before = thing.state
            thing.move()
            if thing.state != before:
                self.follow(thing)
        for account in {self.account(one.facts.get("compartmentId")) for one in self.things.values()}:
            self.count(account)

    def follow(self, thing):
        """What happens when something changes."""
        if self.machines:
            self.machines.change(thing)
        if thing.kind == "Instance" and thing.is_gone:
            for kind in ("VnicAttachment", "VolumeAttachment", "BootVolumeAttachment"):
                for link in self.all(kind, instanceId=thing.id):
                    link.go("DETACHED")
                    if kind == "VnicAttachment":
                        self.look("Card", link.facts["vnicId"]).go("TERMINATED")
                    if kind == "BootVolumeAttachment" and not thing.keeps:
                        self.look("BootVolume", link.facts["bootVolumeId"]).go("TERMINATING", "TERMINATED")
        if thing.kind == "Vcn" and thing.is_gone:
            self.things.pop(thing.facts["defaultRouteTableId"], None)

    # What is free.

    def amount(self, places):
        """What some parts of the account have, and what is left of it without the machines that are off."""
        used = dict.fromkeys(FREE, 0)
        on = dict(used)
        for thing in self.things.values():
            if thing.is_gone or thing.facts.get("compartmentId") not in places:
                continue
            if thing.kind == "Instance":
                shape = thing.facts["shapeConfig"]
                for total in (used,) if thing.state == "STOPPED" else (used, on):
                    total["processors"] += shape["ocpus"]
                    total["memory"] += shape["memoryInGBs"]
            elif thing.kind in ("Volume", "BootVolume"):
                used["disk"] += thing.facts["sizeInGBs"]
            elif thing.kind in ("VolumeBackup", "BootVolumeBackup"):
                used["copies"] += 1
        for name in ("disk", "copies"):
            on[name] = used[name]
        return used, on

    def count(self, account):
        used, on = self.amount({account} | {place for place, own in self.accounts.items() if own == account})
        for name, amount in self.others.get(account, {}).items():
            used[name] += amount
            on[name] += amount
        beyond = {name: amount for name, amount in on.items() if amount > FREE[name]}
        if beyond and self.others.get(account) != beyond and [account, beyond] not in self.charged:
            self.charged.append([account, beyond])
            print("CHARGED", account, beyond, flush=True)
        known = self.used.setdefault(account, [])
        if not known or known[-1][1] != used:
            known.append((time.monotonic(), used))

    def known_use(self, account):
        """As it was a while ago."""
        self.count(account)
        limit = time.monotonic() - LATE
        before = [used for when, used in self.used[account] if when <= limit]
        return before[-1] if before else dict.fromkeys(FREE, 0) | self.others.get(account, {})

    # The questions.

    def answer(self, who, method, path, query, body, once):
        action = self.library.find(method, path, query, body)
        parts = path.strip("/").split("/")[1:]
        name = parts[0]
        self.check_policy(re.search('keyId="([^"]*)"', who)[1], name)
        special = getattr(self, f"{method.lower()}_{'_'.join(re.sub('[^a-zA-Z]', '', part) for part in parts[::2])}", None)
        if once and once in self.once:
            return self.once[once]
        if special:
            found = special(who, query, body, *parts[1::2])
        elif name not in PLACES:
            raise Refused(404, "NotFound", path)
        elif method == "GET" and len(parts) == 1:
            found = self.list(PLACES[name][0], query)
        elif method == "GET":
            found = self.look(PLACES[name][0], parts[1]).facts
        elif method == "DELETE":
            found = self.delete(name, parts[1])
        else:
            raise Refused(404, "NotFound", f"{method} {path}")
        found = json.loads(json.dumps(found))
        if action["answer"] and found is not None:
            for one in found if isinstance(found, list) else [found]:
                self.library.check(action["models"], action["answer"], one, whole=False)
        if once:
            self.once[once] = found
        return found

    def check_policy(self, who, name):
        """Whether it can ask for something. Without a policy it is an administrator."""
        policy = self.policies.get(who)
        if policy is not None and not any(f" to {NEEDED.get(name)}" in statement for statement in policy):
            raise missing()

    def list(self, kind, query):
        wanted = {name: value for name, value in query.items() if name not in ("limit", "page", "sortBy", "sortOrder")}
        if not any(own == wanted["compartmentId"] or place == wanted["compartmentId"] for place, own in self.accounts.items()):
            raise missing()
        return [
            one.facts for one in self.things.values()
            if one.kind == kind and not (one.ended and time.monotonic() - one.ended > 60)
            and all(one.facts.get(name) == value for name, value in wanted.items())
        ]  # fmt: skip

    def delete(self, name, own):
        kind, ending = PLACES[name]
        thing = self.look(kind, own)
        if thing.is_gone:
            raise missing()
        if thing.steps or thing.state not in ("AVAILABLE", "ATTACHED", "ACTIVE", "RUNNING", "STOPPED", "FAULTY"):
            raise occupied(f"{own} is {thing.state}")
        users = {
            "Vcn": [("Subnet", "vcnId"), ("NetworkSecurityGroup", "vcnId"), ("InternetGateway", "vcnId")],
            "Volume": [("VolumeAttachment", "volumeId")],
            "BootVolume": [("BootVolumeAttachment", "bootVolumeId")],
            "Group": [("UserGroupMembership", "groupId")],
            "User": [("UserGroupMembership", "userId")],
            "Compartment": [("Instance", "compartmentId"), ("Vcn", "compartmentId")],
        }.get(kind, [])
        for other, field in users:
            if used := self.all(other, **{field: own}):
                raise Refused(409, "Conflict", f"{own} is used by {used[0].id}")
        copies = {"Volume": ("VolumeBackup", "volumeId"), "BootVolume": ("BootVolumeBackup", "bootVolumeId")}
        if kind in copies and any(one.steps for one in self.all(copies[kind][0], **{copies[kind][1]: own})):
            raise occupied(f"{own} is being copied")
        for card in self.all("Card"):
            if own == card.facts["subnetId"] or own in card.facts["nsgIds"]:
                raise Refused(409, "Conflict", f"{own} is used by {card.id}")
        if any(own == rule["networkEntityId"] for table in self.all("RouteTable") for rule in table.rules):
            raise Refused(409, "Conflict", f"{own} is used by a route")
        if kind == "BootVolumeAttachment" and self.look("Instance", thing.facts["instanceId"]).state != "STOPPED":
            raise occupied("the instance is on")
        thing.go(ending + "ING", ending + "ED")

    @staticmethod
    def common(body):
        return {name: body.get(name) for name in ("compartmentId", "displayName", "freeformTags")}

    def get_availabilityDomains(self, _, query, __):
        return [
            {"id": f"ocid1.ad.{number}", "name": f"XyZz:EU-MADRID-1-AD-{number}", "compartmentId": query["compartmentId"]}
            for number in (1, 2)
        ]  # fmt: skip

    def get_tenancies_regionSubscriptions(self, *_):
        return [
            {"regionKey": "FRA", "regionName": "eu-frankfurt-1", "status": "READY", "isHomeRegion": False},
            {"regionKey": "MAD", "regionName": HOME, "status": "READY", "isHomeRegion": True},
        ]

    def get_images(self, _, query, __, own=None):
        def image(name, system="Canonical Ubuntu", place=None, made="2026-11-30"):
            return {
                "id": "ocid1.image.oc1.." + hashlib.sha256(name.encode()).hexdigest(), "displayName": name, "operatingSystem": system,
                "operatingSystemVersion": "24.04", "compartmentId": place, "lifecycleState": "AVAILABLE", "createImageAllowed": True,
                "sizeInMBs": 47694, "timeCreated": f"{made}T10:20:30.000Z", "launchMode": "NATIVE",
            }  # fmt: skip

        found = [
            image("Canonical-Ubuntu-24.04-aarch64-2026.10.31-0", made="2026-11-02"),
            image("Canonical-Ubuntu-24.04-aarch64-2026.11.30-0"),
            image("Canonical-Ubuntu-24.04-aarch64-2026.12.31-0", place=query.get("compartmentId", "-"), made="2026-12-31"),
            image("Canonical-Ubuntu-24.04-Minimal-aarch64-2026.12.10-0", made="2026-12-11"),
            image("Windows-Server-2025-Standard-aarch64-2026.12.10-0", "Windows"),
        ]
        if not own:
            return found if query.get("shape") == SHAPE else []
        for one in found:
            if one["id"] == own:
                return one
        raise missing()

    LIMITS = {
        "standard-a1-core-count": ("compute", "AD", "processors"), "standard-a1-memory-count": ("compute", "AD", "memory"),
        "standard-a1-core-regional-count": ("compute", "REGION", "processors"),
        "standard-a1-memory-regional-count": ("compute", "REGION", "memory"),
        "total-storage-gb": ("block-storage", "AD", "disk"), "backup-count": ("block-storage", "REGION", "copies"),
    }  # fmt: skip
    # How a quota calls what each of them limits.
    FAMILIES = {"processors": "compute-core", "memory": "compute-memory", "disk": "block-storage", "copies": "block-storage"}

    def get_limitDefinitions(self, _, query, __):
        return [
            {"name": name, "serviceName": service, "scopeType": scope, "isResourceAvailabilitySupported": True}
            for name, (service, scope, _) in self.LIMITS.items()
            if service == query.get("serviceName", service) and name == query.get("name", name)
        ]

    def get_services_limits_resourceAvailability(self, _, query, __, service, name):
        known, scope, what = self.LIMITS[name]
        if service != known or (scope == "AD") != ("availabilityDomain" in query):
            raise Refused(400, "InvalidParameter", "availabilityDomain")
        if query["compartmentId"] in self.accounts:
            quota = self.quota(query["compartmentId"], name)
            return {"used": 0, "available": 1000} | ({} if quota is None else {"effectiveQuotaValue": float(quota)})
        if query["compartmentId"] not in self.accounts.values():
            raise missing()
        # Everything is in the first one.
        is_here = scope != "AD" or query["availabilityDomain"].endswith("-1")
        used = self.known_use(query["compartmentId"])[what] if is_here else 0
        return {"used": int(used), "available": 1000, "fractionalUsage": float(used)}

    def read_quota(self, statement):
        """The part of the account that it is for, and what it leaves of each thing."""
        if found := re.fullmatch(r"zero (\S+) quotas in compartment (\S+)", statement):
            names = [name for name, (_, _, what) in self.LIMITS.items() if self.FAMILIES[what] == found[1]]
            if names:
                return found[2], dict.fromkeys(names, 0)
        elif found := re.fullmatch(r"set (\S+) quota (\S+) to (\d+) in compartment (\S+)", statement):
            if found[2] in self.LIMITS and self.FAMILIES[self.LIMITS[found[2]][2]] == found[1]:
                return found[4], {found[2]: int(found[3])}
        raise Refused(400, "InvalidParameter", statement)

    def quota(self, place, name):
        """What the statements for a part of the account leave of something. The last one wins."""
        if place in self.quotas:
            return self.quotas[place].get(name)
        own, left = self.look("Compartment", place).facts["name"], {}
        for quota in self.all("Quota"):
            for part, limits in map(self.read_quota, quota.facts["statements"]):
                left.update(limits if part == own else {})
        return left.get(name)

    def check_quota(self, place, **asked):
        """Those that are off also count."""
        self.move()
        used, _ = self.amount({place})
        # The copies that have just been deleted are still counted.
        used["copies"] += sum(
            one.kind.endswith("Backup") and one.is_gone and time.monotonic() - one.ended < LATE
            for one in self.things.values() if one.facts.get("compartmentId") == place
        )  # fmt: skip
        beyond = []
        for name, (_, _, what) in self.LIMITS.items():
            quota = self.quota(place, name)
            more = used[what] + asked.get(what, 0) - (used[what] if quota is None else quota)
            if quota is not None and asked.get(what) and more > 0:
                beyond.append(f"{name} by {more:g}")
        if beyond:
            raise Refused(400, "QuotaExceeded", f"Your request exceeds the quota of this compartment: {', '.join(beyond)}.")

    # Networks.

    def post_vcns(self, _, __, body):
        rules = self.add("SecurityList", self.common(body), "AVAILABLE")
        table = self.add("RouteTable", self.common(body), "AVAILABLE")
        table.rules = []
        facts = {
            **self.common(body), "cidrBlocks": body["cidrBlocks"], "cidrBlock": body["cidrBlocks"][0],
            "defaultSecurityListId": rules.id, "defaultRouteTableId": table.id,
        }  # fmt: skip
        return self.add("Vcn", facts, "PROVISIONING", "AVAILABLE").facts

    def post_vcns_actions(self, _, __, body, own, ___):
        vcn = self.alive("Vcn", own)
        if vcn.steps:
            raise occupied(vcn.state)
        new = ipaddress.ip_network(body["cidrBlock"])
        for old in map(ipaddress.ip_network, vcn.facts["cidrBlocks"]):
            if old.overlaps(new):
                raise Refused(400, "InvalidParameter", f"{old} overlaps {new}")
        vcn.facts["cidrBlocks"].append(body["cidrBlock"])
        vcn.go("UPDATING", "AVAILABLE")

    def put_securityLists(self, _, __, body, own):
        rules = self.look("SecurityList", own)
        rules.facts.update(body)
        return rules.facts

    def put_routeTables(self, _, __, body, own):
        table = self.look("RouteTable", own)
        for rule in body["routeRules"]:
            self.alive("InternetGateway", rule["networkEntityId"])
        table.rules = body["routeRules"]
        return table.facts

    def post_internetGateways(self, _, __, body):
        self.alive("Vcn", body["vcnId"])
        facts = {**self.common(body), "vcnId": body["vcnId"], "isEnabled": body["isEnabled"]}
        return self.add("InternetGateway", facts, "PROVISIONING", "AVAILABLE").facts

    def post_networkSecurityGroups(self, _, __, body):
        self.alive("Vcn", body["vcnId"])
        group = self.add("NetworkSecurityGroup", {**self.common(body), "vcnId": body["vcnId"]}, "PROVISIONING", "AVAILABLE")
        group.rules = []
        return group.facts

    def get_networkSecurityGroups_securityRules(self, _, query, __, own):
        rules = self.alive("NetworkSecurityGroup", own).rules
        return [rule for rule in rules if rule["direction"] == query.get("direction", rule["direction"])]

    def post_networkSecurityGroups_actions(self, _, __, body, own, action):
        group = self.alive("NetworkSecurityGroup", own)
        if action == "addSecurityRules":
            for rule in body["securityRules"]:
                side = "source" if rule["direction"] == "INGRESS" else "destination"
                if side not in rule or f"{side}Type" not in rule:
                    raise Refused(400, "InvalidParameter", side)
                group.rules.append({**rule, "id": uuid.uuid4().hex[:6].upper(), "isValid": True})
            return {"securityRules": group.rules}
        known = {rule["id"] for rule in group.rules}
        if not known.issuperset(body["securityRuleIds"]):
            raise missing()
        group.rules = [rule for rule in group.rules if rule["id"] not in body["securityRuleIds"]]
        return None

    def post_subnets(self, _, __, body):
        vcn = self.alive("Vcn", body["vcnId"])
        if vcn.steps:
            raise occupied(vcn.state)
        part = ipaddress.ip_network(body["cidrBlock"])
        if not any(part.subnet_of(ipaddress.ip_network(own)) for own in vcn.facts["cidrBlocks"]):
            raise Refused(400, "InvalidParameter", f"{part} is outside")
        facts = {
            **self.common(body), "vcnId": vcn.id, "cidrBlock": body["cidrBlock"], "routeTableId": vcn.facts["defaultRouteTableId"],
            "securityListIds": [vcn.facts["defaultSecurityListId"]], "virtualRouterIp": str(part[1]),
            "virtualRouterMac": "00:00:17:00:00:01", "prohibitPublicIpOnVnic": body.get("prohibitPublicIpOnVnic", False),
        }  # fmt: skip
        return self.add("Subnet", facts, "PROVISIONING", "AVAILABLE").facts

    def add_card(self, machine, body, is_primary):
        part = self.alive("Subnet", body["subnetId"])
        for group in body.get("nsgIds", []):
            if self.alive("NetworkSecurityGroup", group).facts["vcnId"] != part.facts["vcnId"]:
                raise Refused(400, "InvalidParameter", "nsgIds")
        if body.get("assignPublicIp") and part.facts["prohibitPublicIpOnVnic"]:
            raise Refused(400, "InvalidParameter", "assignPublicIp")
        network = ipaddress.ip_network(part.facts["cidrBlock"])
        taken = {card.facts["privateIp"] for card in self.all("Card", subnetId=part.id)}
        free = (str(address) for address in list(network)[2:-1])
        address = body.get("privateIp") or next(address for address in free if address not in taken)
        if address in taken or ipaddress.ip_address(address) not in network:
            raise Refused(400, "InvalidParameter", address)
        facts = {
            "compartmentId": machine.facts["compartmentId"], "availabilityDomain": machine.facts["availabilityDomain"],
            "displayName": body.get("displayName"), "subnetId": part.id, "nsgIds": body.get("nsgIds", []), "privateIp": address,
            "isPrimary": is_primary, "macAddress": "02:00:17:%02x:%02x:%02x" % tuple(uuid.uuid4().bytes[:3]),
        }  # fmt: skip
        if body.get("assignPublicIp"):
            number = len([one for one in self.things.values() if one.kind == "Card"])
            facts["publicIp"] = f"127.{100 + number // 250}.0.{number % 250 + 1}"
        card = self.add("Card", facts, "AVAILABLE")
        link = {
            "availabilityDomain": facts["availabilityDomain"], "compartmentId": facts["compartmentId"], "instanceId": machine.id,
            "subnetId": part.id, "vnicId": card.id, "nicIndex": 0,
        }  # fmt: skip
        return self.add("VnicAttachment", link, "ATTACHING", "ATTACHED")

    def post_vnicAttachments(self, _, __, body):
        machine = self.alive("Instance", body["instanceId"])
        if machine.steps or machine.state not in ("RUNNING", "STOPPED"):
            raise occupied(machine.state)
        if len(self.all("VnicAttachment", instanceId=machine.id)) >= max(2, machine.facts["shapeConfig"]["ocpus"]):
            raise Refused(400, "LimitExceeded", "vnicAttachments")
        return self.add_card(machine, body["createVnicDetails"], False).facts

    def get_vnics(self, _, __, ___, own):
        return self.look("Card", own).facts

    # Machines.

    def post_instances(self, _, query, body, own=None):
        if own:
            return self.order(own, query["action"])
        shape, disk = body["shapeConfig"], body["sourceDetails"]
        image = self.get_images(None, {}, None, disk["imageId"])
        if body["shape"] != SHAPE or shape["ocpus"] < 1 or shape["memoryInGBs"] < shape["ocpus"]:
            raise Refused(400, "InvalidParameter", "shapeConfig")
        if disk["bootVolumeSizeInGBs"] < 50:
            raise Refused(400, "InvalidParameter", "bootVolumeSizeInGBs")
        if len(json.dumps(body.get("metadata", {}))) > 32000:
            raise Refused(400, "InvalidParameter", "metadata")
        self.check_quota(
            body["compartmentId"], processors=shape["ocpus"], memory=shape["memoryInGBs"], disk=disk["bootVolumeSizeInGBs"]
        )
        full = self.full.get(body["compartmentId"], {})
        how = full.get(body["availabilityDomain"][-1])
        if how == "refuses":
            raise Refused(500, "InternalError", "Out of host capacity.")
        facts = {
            **self.common(body), "availabilityDomain": body["availabilityDomain"], "shape": SHAPE, "region": "mad",
            "shapeConfig": shape, "sourceDetails": disk, "imageId": image["id"], "metadata": body["metadata"],
        }  # fmt: skip
        steps = ("PROVISIONING", "TERMINATING", "TERMINATED") if how == "ends" else ("PROVISIONING", "STARTING", "RUNNING")
        machine = self.add("Instance", facts, *steps)
        machine.keeps = False
        self.add_card(machine, body["createVnicDetails"], True)
        volume = {
            **self.common(body), "displayName": f"{body['displayName']} (Boot Volume)", "freeformTags": {}, "imageId": image["id"],
            "availabilityDomain": body["availabilityDomain"], "sizeInGBs": disk["bootVolumeSizeInGBs"], "vpusPerGB": 10,
        }  # fmt: skip
        volume = self.add("BootVolume", volume, "AVAILABLE")
        volume.parent = machine.id
        self.link_disk("BootVolume", machine, volume)
        return machine.facts

    def put_instances(self, _, __, body, own):
        """Only what the application changes: the first disk, for one that has not been of any machine."""
        machine, source = self.alive("Instance", own), body.get("sourceDetails") or {}
        if body.keys() != {"sourceDetails"} or source.get("sourceType") != "bootVolume":
            raise Refused(400, "InvalidParameter", "sourceDetails")
        links = self.all("BootVolumeAttachment", instanceId=own)
        if machine.steps or machine.state != "STOPPED" or any(link.steps for link in links):
            raise Refused(409, "Conflict", "The instance is currently being modified, try again later.")
        disk = self.alive("BootVolume", source["bootVolumeId"])
        self.link_disk("BootVolume", machine, disk)
        disk.parent = own
        for link in links:
            link.go("DETACHING", "DETACHED")
            if not source.get("isPreserveBootVolumeEnabled"):
                self.look("BootVolume", link.facts["bootVolumeId"]).go("AVAILABLE", "TERMINATING", "TERMINATED")
        return machine.facts

    def order(self, own, action):
        machine = self.alive("Instance", own)
        ways = {"START": "STOPPED", "STOP": "RUNNING", "SOFTSTOP": "RUNNING"}
        if machine.steps or machine.state != ways[action]:
            raise occupied(f"{own} is {machine.state}")
        if action == "START":
            if not self.all("BootVolumeAttachment", instanceId=own):
                raise occupied("without its disk")
            machine.go("STARTING", "RUNNING")
        elif self.machines:
            self.machines.stop(machine, action == "SOFTSTOP")
        else:
            machine.go("STOPPING", "STOPPED")
        return machine.facts

    def delete_instances(self, _, query, __, own):
        machine = self.look("Instance", own)
        if machine.is_gone:
            raise missing()
        machine.keeps = query.get("preserveBootVolume") == "true"
        machine.go("TERMINATING", "TERMINATED")

    # Disks.

    def make_disk(self, kind, body):
        source = body.get("sourceDetails")
        size = body.get("sizeInGBs")
        facts = {**self.common(body), "availabilityDomain": body["availabilityDomain"], "vpusPerGB": body.get("vpusPerGB")}
        if source:
            copy = self.alive(kind + "Backup", source["id"])
            if copy.state != "AVAILABLE":
                raise occupied(copy.state)
            size = size or copy.facts["sizeInGBs"]
            facts["sourceDetails"] = source
        if not size or size < 50:
            raise Refused(400, "InvalidParameter", "sizeInGBs")
        self.check_quota(body["compartmentId"], disk=size)
        return self.add(kind, {**facts, "sizeInGBs": size}, "PROVISIONING", "AVAILABLE").facts

    def post_volumes(self, _, __, body):
        return self.make_disk("Volume", body)

    def post_bootVolumes(self, _, __, body):
        return self.make_disk("BootVolume", body)

    def link_disk(self, kind, machine, disk):
        field = kind[0].lower() + kind[1:] + "Id"
        if self.all(kind + "Attachment", **{field: disk.id}):
            raise occupied(f"{disk.id} is attached")
        if disk.state != "AVAILABLE" or disk.facts["availabilityDomain"] != machine.facts["availabilityDomain"]:
            raise occupied(f"{disk.id} is {disk.state}")
        facts = {
            "availabilityDomain": disk.facts["availabilityDomain"], "compartmentId": machine.facts["compartmentId"],
            "instanceId": machine.id, field: disk.id,
        }  # fmt: skip
        if kind == "Volume":
            facts["attachmentType"] = "paravirtualized"
        return self.add(kind + "Attachment", facts, "ATTACHING", "ATTACHED").facts

    def post_volumeAttachments(self, _, __, body):
        machine = self.alive("Instance", body["instanceId"])
        if machine.steps or machine.state != "RUNNING":
            state = machine.state.capitalize()
            raise occupied(f"Instance {machine.id} is in {state} state, when it was expected to be in Running state")
        return self.link_disk("Volume", machine, self.alive("Volume", body["volumeId"]))

    def post_bootVolumeAttachments(self, _, __, body):
        machine = self.alive("Instance", body["instanceId"])
        if machine.state != "STOPPED" or self.all("BootVolumeAttachment", instanceId=machine.id):
            raise occupied(machine.state)
        disk = self.alive("BootVolume", body["bootVolumeId"])
        if disk.parent != machine.id:
            what = f"Boot volume {disk.id} cannot be attached to instance {machine.id}"
            raise Refused(409, "Conflict", f"{what} It can only be attached to its parent instance.")
        return self.link_disk("BootVolume", machine, disk)

    def copy_disk(self, kind, body):
        field = kind[0].lower() + kind[1:] + "Id"
        disk = self.alive(kind, body[field])
        if any(one.steps for one in self.all(kind + "Backup", **{field: disk.id})):
            raise Refused(409, "Conflict", f"There is currently a backup operation in progress for Volume {disk.id}")
        self.check_quota(disk.facts["compartmentId"], copies=1)
        facts = {
            **self.common(body), "compartmentId": disk.facts["compartmentId"], field: disk.id, "sizeInGBs": disk.facts["sizeInGBs"],
            "type": body.get("type", "INCREMENTAL"),
        }  # fmt: skip
        copy = self.add(kind + "Backup", facts, "REQUEST_RECEIVED", "CREATING", "CREATING", "AVAILABLE")
        return copy.facts

    def post_volumeBackups(self, _, __, body):
        return self.copy_disk("Volume", body)

    def post_bootVolumeBackups(self, _, __, body):
        return self.copy_disk("BootVolume", body)

    # Who can do what.

    def put_test(self, asked, what):
        if what == "keys":
            account, _, _ = asked["who"].split("/")
            self.keys[asked["who"]] = asked["public"]
            self.accounts[asked["place"]] = account
            self.policies[asked["who"]] = asked.get("policy")
            if (name := asked.get("name")) and asked["place"] not in self.things:
                facts = {"id": asked["place"], "compartmentId": account, "name": name, "description": name}
                self.add("Compartment", facts, "ACTIVE")
        elif what == "preview":
            # The region is the one that the web is showing.
            return (
                f"[DEFAULT]\nuser={asked['user']}\nfingerprint={fingerprint(asked['public'])}\ntenancy={asked['account']}\n"
                "region=eu-frankfurt-1\nkey_file=<path to your private keyfile> # TODO"
            )
        elif what == "others":
            self.others[asked["account"]] = asked["used"]
        elif what == "quotas":
            self.quotas[asked["place"]] = {}
            for _, limits in map(self.read_quota, asked["statements"]):
                self.quotas[asked["place"]].update(limits)
        elif what == "full":
            self.full[asked["place"]] = asked["domains"]

    def named(self, kind, body):
        if any(one.facts["name"] == body["name"] for one in self.all(kind)):
            raise Refused(409, f"{kind}AlreadyExists", body["name"])
        facts = {**body, "description": body["description"]}
        return self.add(kind, facts, "CREATING", "ACTIVE").facts

    def post_compartments(self, who, _, body):
        made = self.named("Compartment", body)
        self.accounts[made["id"]] = body["compartmentId"]
        return made

    def post_users(self, _, __, body):
        if not body.get("email"):
            raise Refused(400, "InvalidParameter", "The primary email is needed")
        return self.named("User", body)

    def put_users_capabilities(self, _, __, body, own):
        user = self.alive("User", own)
        user.facts["capabilities"] = body
        return user.facts

    def post_dynamicGroups(self, _, __, body):
        return self.named("DynamicGroup", body)

    def post_groups(self, _, __, body):
        return self.named("Group", body)

    def post_policies(self, _, __, body):
        return self.named("Policy", body)

    def post_quotas(self, _, __, body):
        for statement in body["statements"]:
            self.read_quota(statement)
        return self.named("Quota", body)

    def get_quotas(self, _, query, __, own=None):
        if own:
            return self.look("Quota", own).facts
        found = self.list("Quota", query)
        return [{name: value for name, value in one.items() if name != "statements"} for one in found]

    def post_userGroupMemberships(self, _, __, body):
        account = self.alive("User", body["userId"]).facts["compartmentId"]
        self.alive("Group", body["groupId"])
        if self.all("UserGroupMembership", **body):
            raise Refused(409, "Conflict", "already there")
        return self.add("UserGroupMembership", {**body, "compartmentId": account}, "ACTIVE").facts

    def get_users_apiKeys(self, _, __, ___, own):
        user = self.alive("User", own)
        start = f"{user.facts['compartmentId']}/{own}/"
        return [
            {"keyId": who, "keyValue": public, "fingerprint": who.removeprefix(start), "userId": own, "lifecycleState": "ACTIVE"}
            for who, public in self.keys.items() if who.startswith(start)
        ]  # fmt: skip

    def post_users_apiKeys(self, _, __, body, own):
        user = self.alive("User", own)
        mark = fingerprint(body["key"])
        who = f"{user.facts['compartmentId']}/{own}/{mark}"
        self.keys[who] = body["key"]
        return {"keyId": who, "keyValue": body["key"], "fingerprint": mark, "userId": own, "lifecycleState": "ACTIVE"}

    def delete_users_apiKeys(self, _, __, ___, own, mark):
        account = self.alive("User", own).facts["compartmentId"]
        if not self.keys.pop(f"{account}/{own}/{urllib.parse.unquote(mark)}", None):
            raise missing()


# The machines.


def simple(**facts):
    return types.SimpleNamespace(**facts)


class Machines(server.Cloud):
    """The same as those of the other cloud, but Oracle gives them their cards and disks when they are
    already on, and tells them about themselves in another way."""

    program = __file__

    def __init__(self, image, folder):
        super().__init__(image, folder)
        self.oracle = None

    def card(self, link):
        card = self.oracle.things[link.facts["vnicId"]].facts
        part = self.oracle.things[card["subnetId"]]
        return simple(
            id=card["id"], mac_address=card["macAddress"], private_ip_address=card["privateIp"], public=card.get("publicIp"),
            is_primary=card["isPrimary"], router=part.facts["virtualRouterIp"],
            subnet=simple(id=part.id, cidr_block=part.facts["cidrBlock"], vpc_id=part.facts["vcnId"]),
        )  # fmt: skip

    def cards(self, machine):
        cards = [self.card(link) for link in self.oracle.all("VnicAttachment", instanceId=machine.id)]
        return sorted(cards, key=lambda card: not card.is_primary)

    def change(self, thing):
        """What the cloud has just said is done."""
        if thing.kind == "Instance":
            if thing.state == "RUNNING":
                self.turn_on(thing)
            elif thing.is_gone:
                self.turn_off(thing)
        elif thing.kind == "VnicAttachment" and thing.state == "ATTACHED":
            machine = self.oracle.things[thing.facts["instanceId"]]
            if machine.id in self.machines:
                self.write_facts(machine)
                self.add_card(machine, self.card(thing))
        elif thing.kind == "VolumeAttachment" and thing.state == "ATTACHED":
            machine = self.oracle.things[thing.facts["instanceId"]]
            if machine.id in self.machines:
                self.add_disk(machine, self.oracle.things[thing.facts["volumeId"]])
        elif thing.kind.endswith("Backup") and thing.state == "CREATING":
            field = "bootVolumeId" if thing.kind.startswith("Boot") else "volumeId"
            volume = self.oracle.things[thing.facts[field]]
            links = self.oracle.all(volume.kind + "Attachment", **{field: volume.id})
            machine = links and self.oracle.things[links[0].facts["instanceId"]]
            attachment = simple(instance=machine) if machine else None
            self.keep_copy(simple(id=thing.id, volume=simple(id=volume.id, attachment=attachment)))
        elif thing.kind == "Vcn" and thing.is_gone and thing.id in self.networks:
            self.close_network(thing.id)

    def write_facts(self, machine):
        cards = self.cards(machine)
        about = {
            "id": machine.id, "displayName": machine.facts["displayName"], "hostname": machine.facts["displayName"],
            "availabilityDomain": machine.facts["availabilityDomain"], "compartmentId": machine.facts["compartmentId"],
            "ociAdName": machine.facts["availabilityDomain"], "faultDomain": "FAULT-DOMAIN-1", "timeCreated": 1798200000000,
            "region": "mad", "canonicalRegionName": HOME, "shape": SHAPE, "metadata": machine.facts["metadata"],
        }  # fmt: skip
        vnics = [
            {
                "vnicId": card.id, "privateIp": card.private_ip_address, "vlanTag": 0, "macAddr": card.mac_address,
                "virtualRouterIp": card.router, "subnetCidrBlock": card.subnet.cidr_block,
            }
            for card in cards
        ]  # fmt: skip
        folder = self.folder / "facts" / self.network(cards[0].subnet.vpc_id)
        file = folder / f"{cards[0].private_ip_address}.json"
        file.with_suffix(".new").write_text(json.dumps({"on": True, "instance": about, "vnics": vnics}))
        file.with_suffix(".new").replace(file)

    def file(self, disk):
        source = disk.facts.get("sourceDetails") or {}
        volume = simple(id=disk.id, snapshot_id=source.get("id"), size=disk.facts["sizeInGBs"])
        return self.volume(volume, disk.kind == "BootVolume")

    def turn_on(self, machine):
        known = self.machines.get(machine.id)
        if known and known["program"].poll() is None:
            return
        cards = self.cards(machine)
        inside = self.network(cards[0].subnet.vpc_id)
        self.write_facts(machine)
        boot = self.oracle.all("BootVolumeAttachment", instanceId=machine.id)[0]
        shape = machine.facts["shapeConfig"]
        command = [
            "qemu-system-aarch64", "-machine", "virt,gic-version=3", "-accel", "tcg,thread=multi", "-cpu", "neoverse-n1",
            "-m", f"{int(shape['memoryInGBs'] * 1024)}", "-smp", f"{int(shape['ocpus'] * 2)}", "-display", "none",
            "-bios", UEFI, "-smbios", "type=3,asset=OracleCloud.com",
            "-smbios", f"type=1,manufacturer=QEMU,product=KVM Virtual Machine,uuid={uuid.uuid5(uuid.NAMESPACE_OID, machine.id)}",
            "-qmp", f"unix:{self.folder}/{machine.id}.qmp,server=on,wait=off",
            "-chardev", f"file,id=console,path={self.folder}/logs/{machine.id}.console,append=on",
            "-serial", "chardev:console", "-device", "virtio-rng-pci", "-device", "virtio-scsi-pci,id=scsi",
        ]  # fmt: skip
        for port in range(4):
            command += ["-device", f"pcie-root-port,id=port{port},chassis={port + 1}"]
        file = self.file(self.oracle.things[boot.facts["bootVolumeId"]])
        command += ["-drive", f"if=none,id=boot,file={file},format=qcow2,cache=unsafe"]
        command += ["-device", "scsi-hd,drive=boot,bus=scsi.0,bootindex=0"]
        log = open(self.folder / "logs" / f"{machine.id}.qemu", "a")
        # The first card is already there, and the others arrive as the first time.
        first = cards[0]
        command += ["-netdev", f"tap,id=net0,ifname={self.plug(first, inside)},script=no,downscript=no"]
        command += ["-device", f"virtio-net-pci,netdev=net0,mac={first.mac_address},bus=port0"]
        program = server.launch(*command, inside=inside, stderr=log)
        self.machines[machine.id] = {"program": program, "ports": 1}
        for card in cards[1:]:
            self.add_card(machine, card)
        for link in self.oracle.all("VolumeAttachment", instanceId=machine.id):
            self.add_disk(machine, self.oracle.things[link.facts["volumeId"]])
        if first.public and first.public not in self.doors:
            self.doors[first.public] = [self.open_door(first.public, port, first) for port in server.PORTS]

    def ask(self, machine, name, **asked):
        self.command(machine, {"execute": name, "arguments": asked})

    def add_card(self, machine, card):
        known = self.machines[machine.id]
        if card.id in known:
            return
        known[card.id], port = True, known["ports"]
        known["ports"] += 1
        tap = self.plug(card, self.network(card.subnet.vpc_id))
        self.ask(machine, "netdev_add", type="tap", id=f"net{port}", ifname=tap, script="no", downscript="no")
        self.ask(
            machine, "device_add", driver="virtio-net-pci", id=f"card{port}", netdev=f"net{port}",
            mac=card.mac_address, bus=f"port{port}",
        )  # fmt: skip

    def add_disk(self, machine, disk):
        known = self.machines[machine.id]
        if disk.id in known:
            return
        known[disk.id], name = True, "disk" + disk.id[-10:]
        file = {"driver": "file", "filename": str(self.file(disk))}
        self.ask(machine, "blockdev-add", **{"driver": "qcow2", "node-name": name, "file": file})
        self.ask(machine, "device_add", driver="scsi-hd", drive=name, bus="scsi.0", id=name)

    def stop(self, machine, is_soft):
        known = self.machines[machine.id]
        machine.go("STOPPING")

        def wait():
            if is_soft and known["program"].poll() is None:
                self.command(machine, "system_powerdown")
                limit = time.monotonic() + 240
                while known["program"].poll() is None and time.monotonic() < limit:
                    time.sleep(0.5)
            with self.oracle.lock:
                self.turn_off(machine)
                if machine.state == "STOPPING":
                    machine.go("STOPPED")

        threading.Thread(target=wait, daemon=True).start()

    def turn_off(self, machine):
        known = self.machines.pop(machine.id, None)
        if known:
            known["program"].kill()
            known["program"].wait()
        if machine.is_gone:
            for link in self.oracle.all("VnicAttachment", instanceId=machine.id):
                for door in self.doors.pop(self.card(link).public, []):
                    os.killpg(door.pid, signal.SIGKILL)


class Metadata(server.Metadata):
    """What a machine asks about itself."""

    def do_PUT(self):
        self.answer(405)

    def do_GET(self):
        if self.is_first_time():
            return self.answer(503)
        facts = self.facts()
        if facts is None:
            return self.answer(404)
        if self.headers.get("Authorization") != "Bearer Oracle":
            return self.answer(403)
        path = [part for part in self.path.split("/") if part]
        if path[:2] != ["opc", "v2"] or path[2:] not in (["instance"], ["vnics"]):
            return self.answer(404)
        self.answer(200, json.dumps(facts[path[2]]).encode())


# The door.


def find_problem(keys, method, path, headers, body):
    """Whether a request has the signature of someone who can ask."""
    from cryptography.exceptions import InvalidSignature
    from cryptography.hazmat.primitives import hashes, serialization
    from cryptography.hazmat.primitives.asymmetric import padding

    proof = dict(re.findall(r'(\w+)="([^"]*)"', headers.get("authorization", "")))
    public = keys.get(proof.get("keyId"))
    if not public:
        return "unknown key"
    names = proof["headers"].split()
    needed = {"date", "(request-target)", "host"}
    if method in ("POST", "PUT"):
        needed |= {"content-length", "content-type", "x-content-sha256"}
        if headers.get("x-content-sha256") != base64.b64encode(hashlib.sha256(body).digest()).decode():
            return "wrong content"
    if missing := needed - {name.lower() for name in names}:
        return f"without {missing}"
    when = email.utils.parsedate_to_datetime(headers["date"]).timestamp()
    if abs(when - time.time()) > 300:
        return "too old"
    values = {**{name: headers.get(name) for name in names}, "(request-target)": f"{method.lower()} {path}"}
    text = "\n".join(f"{name}: {values[name]}" for name in names)
    try:
        key = serialization.load_pem_public_key(public.encode())
        key.verify(base64.b64decode(proof["signature"]), text.encode(), padding.PKCS1v15(), hashes.SHA256())
    except InvalidSignature:
        return "wrong signature"
    return None


class Door(http.server.BaseHTTPRequestHandler):
    oracle = None
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def reply(self, status, content, **headers):
        content = b"" if content is None else json.dumps(content).encode()
        self.send_response(status)
        for name, value in headers.items():
            self.send_header(name.replace("_", "-"), value)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(content)))
        self.end_headers()
        self.wfile.write(content)

    def handle_one(self):
        oracle, method = self.oracle, self.command
        size = int(self.headers.get("content-length") or 0)
        body = self.rfile.read(size)
        path, _, query = self.path.partition("?")
        if path.startswith("/test/"):
            what = path.split("/")[2]
            with oracle.lock:
                if method == "GET":
                    return self.reply(200, oracle.charged)
                return self.reply(200, oracle.put_test(json.loads(body), what))
        headers = {name.lower(): value for name, value in self.headers.items()}
        with oracle.lock:
            try:
                problem = find_problem(oracle.keys, method, self.path, headers, body)
                if problem:
                    raise Refused(401, "NotAuthenticated", problem)
                oracle.move()
                oracle.asked += 1
                if oracle.asked % 23 == 0:
                    raise Refused(429, "TooManyRequests", "Too many requests")
                query = dict(urllib.parse.parse_qsl(query))
                asked = json.loads(body) if body else None
                found = oracle.answer(headers["authorization"], method, path, query, asked, headers.get("opc-retry-token"))
                oracle.move()
                # It is done, and nobody knows it. Without a token it can be asked for again.
                is_first_change = method == "PUT" and "/instances/" in path and path not in oracle.changed
                if is_first_change:
                    oracle.changed.add(path)
                if is_first_change or oracle.asked % 37 == 0:
                    raise Refused(500, "InternalServerError", "Internal server error")
            except Refused as refused:
                if refused.status == 400:
                    print("WRONG", method, self.path, refused, flush=True)
                return self.reply(refused.status, {"code": refused.code, "message": str(refused)}, opc_request_id="test")
        more = {}
        if isinstance(found, list) and "limit" in query:
            start = int(query.get("page", 0))
            end = start + min(PAGE, int(query["limit"]))
            if end < len(found):
                more["opc_next_page"] = str(end)
            found = found[start:end]
        self.reply(204 if found is None else 200, found, opc_request_id="test", **more)

    do_GET = do_POST = do_PUT = do_DELETE = handle_one


def main(image, folder, port="5003"):
    folder = pathlib.Path(folder).resolve()
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    machines = Machines(pathlib.Path(image).resolve(), folder) if image != "-" else None
    oracle = Oracle(Library(), machines)
    if machines:
        machines.oracle = oracle

    def watch():
        while True:
            time.sleep(0.5)
            with oracle.lock:
                oracle.move()

    def leave(*_):
        if machines:
            machines.close()
        os._exit(0)

    signal.signal(signal.SIGTERM, leave)
    signal.signal(signal.SIGINT, leave)
    threading.Thread(target=watch, daemon=True).start()
    Door.oracle = oracle
    http.server.ThreadingHTTPServer(("127.0.0.1", int(port)), Door).serve_forever()


if __name__ == "__main__":
    if sys.argv[1] == "--metadata":
        server.Metadata = Metadata
        server.serve_metadata(sys.argv[2])
    else:
        main(*sys.argv[1:])
