#!/usr/bin/env python3
"""Behaves like a server of Cisco Modeling Labs, as far as the application needs it: `server.py <folder> <port>`.

Nothing of Cisco is here. A router is one of FRR, in a network of its own, behind a console that reads the
commands of IOS that the tests need. A switch is a bridge of Linux behind the same console, and a computer is
a shell. The cables are real, so what is configured works or not. It needs root, `frr` and `iproute2`.

It refuses what the documentation says that the real one refuses. What it cannot prove is that the real one
behaves like this."""

import base64
import hashlib
import http.server
import ipaddress
import json
import os
import pathlib
import pty
import queue
import re
import select
import shutil
import signal
import ssl
import struct
import subprocess
import sys
import threading
import time
import urllib.parse
import uuid

USER, PASSWORD, TOKEN = "admin", "a password", "pass-%d"
# The free edition only turns on these at once.
LICENSED = 5
DEVICES = {"iol-xe": "router", "ioll2-xe": "switch"}
KINDS = {**DEVICES, "alpine": "computer", "unmanaged_switch": "bridge", "external_connector": "outside"}
START_SECONDS = 1.0
FRR = "/usr/lib/frr"
# Where the cables are.
FABRIC = f"cml-fabric-{os.getpid()}"
turn = threading.RLock()


def run(*command, check=True, inside=None):
    if inside:
        command = ("ip", "netns", "exec", inside, *command)
    done = subprocess.run([str(part) for part in command], capture_output=True, text=True, stdin=subprocess.DEVNULL)
    if check and done.returncode:
        raise RuntimeError(f"{command}: {done.stdout}{done.stderr}")
    return done.stdout + done.stderr


class Problem(Exception):
    def __init__(self, status, description):
        super().__init__(description)
        self.status = status


# The console of a device, which reads what is typed in it and says something.


class Console:
    def __init__(self):
        self.listeners = []

    def say(self, text):
        content = text.encode() if isinstance(text, str) else text
        for listener in list(self.listeners):
            listener.put(content)


class Shell(Console):
    """The one of a computer: it asks who enters, and then it is a shell."""

    def __init__(self, node):
        super().__init__()
        tools = node.folder / "bin"
        tools.mkdir(exist_ok=True)
        (tools / "sudo").write_text('#!/bin/sh\nexec "$@"\n')
        (tools / "sudo").chmod(0o755)
        start = node.folder / "start.sh"
        start.write_text(
            f". {node.folder}/configuration > /dev/null 2>&1\n"
            "while :; do\n"
            "  printf '\\n%s login: ' \"$(hostname)\"; read -r user\n"
            "  stty -echo; printf 'Password: '; read -r word; stty echo; echo\n"
            '  [ "$user:$word" = cisco:cisco ] && break\n'
            "  echo 'Login incorrect'\n"
            "done\n"
            "export PS1=\"$(hostname):~\\$ \"\nexec sh -i\n"
        )
        # A new node has nothing but what its maker writes.
        (node.folder / "configuration").write_text(node.configuration or "hostname inserthostname-here\n")
        command = ("ip", "netns", "exec", node.space, "unshare", "--uts", "sh", str(start))
        self.process, self.side = pty.fork()
        if self.process == 0:
            os.environ["PATH"] = f"{tools}:{os.environ['PATH']}"
            os.environ["TERM"] = "vt100"
            os.chdir("/")
            os.execvp(command[0], command)
        threading.Thread(target=self.listen, daemon=True).start()

    def listen(self):
        while True:
            try:
                content = os.read(self.side, 4096)
            except OSError:
                return
            self.say(content)

    def type(self, content):
        os.write(self.side, content)

    def stop(self):
        os.kill(self.process, signal.SIGKILL)
        os.close(self.side)
        os.waitpid(self.process, 0)


def short(name):
    """What Linux calls a card of a device: `Ethernet0/1` is `eth1`."""
    found = re.fullmatch(r"(?i)e(?:t|th|thernet)?\s*0/(\d)", name.strip())
    return found and f"eth{found[1]}"


def mask(address, written):
    """An address as Linux writes it, from one with its mask."""
    return ipaddress.ip_interface(f"{address}/{written}").with_prefixlen


class Device(Console):
    """The console of a device of Cisco: what the tests need of it."""

    def __init__(self, node):
        super().__init__()
        self.node = node
        self.typed = queue.Queue()
        self.line = ""
        self.host = "Router" if node.kind == "router" else "Switch"
        self.mode, self.place = ">", None
        # What is asked, and what is done with the answer.
        self.asks = None
        self.secret = None
        self.is_awake = False
        self.vlans = {1: ["default", set(node.cards())]}
        self.others = []
        self.startup = node.folder / "startup"
        if not self.startup.exists() and node.configuration:
            self.startup.write_text(node.configuration)
        if self.startup.exists():
            self.read_startup()
        else:
            # Only the cards of a router begin turned off.
            for card in node.cards() if node.kind == "router" else []:
                run("ip", "link", "set", card, "down", inside=node.space)
            self.asks = ("Would you like to enter the initial configuration dialog? [yes/no]: ", self.answer_dialog)
        threading.Thread(target=self.listen, daemon=True).start()

    def answer_dialog(self, answer):
        if answer != "no":
            self.say("% Please answer 'yes' or 'no'.\r\n")
            return
        self.asks = None

    def read_startup(self):
        self.is_quiet = True
        for line in self.startup.read_text().splitlines():
            if line.strip() and not line.startswith("!"):
                self.configure(line.strip())
        self.mode, self.place = ">", None
        self.is_awake = False

    def stop(self):
        self.typed.put(None)

    def type(self, content):
        self.typed.put(content)

    def prompt(self):
        if self.asks:
            return self.asks[0]
        return f"{self.host}{self.mode}" if self.is_awake else ""

    def listen(self):
        while (content := self.typed.get()) is not None:
            for byte in content.decode(errors="replace"):
                self.key(byte)

    def key(self, key):
        if key == "\x03":
            self.line = ""
            if self.mode.startswith("("):
                self.mode, self.place = "#", None
            self.say("\r\n" + self.prompt())
        elif key == "\r":
            line, self.line = self.line.strip(), ""
            self.say("\r\n")
            if self.asks:
                self.asks[1](line)
            elif not self.is_awake:
                self.is_awake = True
            elif line:
                self.obey(line)
            self.say(self.prompt())
        elif key in "\x08\x7f":
            self.line = self.line[:-1]
        elif key != "\n":
            self.line += key
            if not self.asks or "Password" not in self.asks[0]:
                self.say(key)

    def wrong(self):
        self.say("                ^\r\n% Invalid input detected at '^' marker.\r\n\r\n")

    def obey(self, line):
        if self.mode.startswith("("):
            if line == "end":
                self.mode, self.place = "#", None
                # The notice comes when the prompt is already there.
                self.say(self.prompt() + "\r\n*Dec 25 16:00:00.000: %SYS-5-CONFIG_I: Configured from console by console\r\n")
            elif not self.configure(line):
                self.wrong()
            return
        words = line.split()
        if words == ["enable"]:
            if self.mode == ">" and self.secret:
                self.asks = ("Password: ", lambda word, left=[3]: self.try_secret(word, left))
            else:
                self.mode = "#"
        elif words == ["disable"]:
            self.mode = ">"
        elif words == ["exit"]:
            self.mode, self.is_awake = ">", False
        elif words[:2] == ["terminal", "length"]:
            pass
        elif words[0] == "ping" and len(words) == 2:
            self.ping(words[1])
        elif self.mode != "#":
            self.wrong()
        elif words == ["configure", "terminal"]:
            self.say("Enter configuration commands, one per line.  End with CNTL/Z.\r\n")
            self.mode = "(config)#"
        elif words == ["write", "memory"]:
            self.startup.write_text(self.written())
            self.say("Building configuration...\r\n[OK]\r\n")
        elif words == ["show", "running-config"]:
            text = self.written()
            self.say(f"Building configuration...\r\n\r\nCurrent configuration : {len(text)} bytes\r\n")
            self.say(text.replace("\n", "\r\n"))
        elif words == ["show", "vlan", "brief"] and self.node.kind == "switch":
            self.show_vlans()
        elif words[0] == "show" and self.node.kind == "router":
            said = self.node.frr("-c", line)
            self.wrong() if "Unknown command" in said else self.say(said.replace("\n", "\r\n"))
        else:
            self.wrong()

    def try_secret(self, word, left):
        left[0] -= 1
        if self.hash(word) == self.secret:
            self.asks, self.mode = None, "#"
        elif not left[0]:
            self.asks = None
            self.say("% Bad secrets\r\n\r\n")

    @staticmethod
    def hash(word):
        return "9 $9$" + hashlib.sha256(word.encode()).hexdigest()[:40]

    def ping(self, address):
        self.say("Type escape sequence to abort.\r\n")
        said = run("ping", "-c", 5, "-i", 0.2, "-W", 1, address, check=False, inside=self.node.space)
        came = re.search(r"(\d+) received", said)
        came = int(came[1]) if came else 0
        self.say("!" * came + "." * (5 - came) + f"\r\nSuccess rate is {came * 20} percent ({came}/5)\r\n")

    def show_vlans(self):
        self.say("\r\nVLAN Name                             Status    Ports\r\n")
        self.say("---- -------------------------------- --------- -------------------------------\r\n")
        for number, (name, cards) in sorted(self.vlans.items()):
            ports = ", ".join(f"Et0/{card[3:]}" for card in sorted(cards))
            self.say(f"{number:<4} {name:<32} active    {ports}\r\n")

    def configure(self, line):
        """Does one order of the configuration. Says whether it is one."""
        words = line.split()
        card = short(" ".join(words[1:])) if words[0] == "interface" else None
        if words[0] == "hostname" and len(words) == 2:
            self.host = words[1]
        elif words[:2] == ["enable", "secret"]:
            self.secret = " ".join(words[2:]) if words[2] == "9" else self.hash(words[2])
            # As the real one does with any that is easy to guess.
            self.say("% Use 'show aaa common-criteria policy name aaa_default_policy' to view the default policy criteria\r\n")
        elif words[0] == "exit":
            self.mode, self.place = ("(config)#", None) if self.place else ("#", None)
        elif card:
            if card not in self.node.cards():
                return False
            self.mode, self.place = "(config-if)#", ("interface", card)
        elif self.node.kind == "switch":
            return self.configure_switch(words)
        elif words[:2] == ["router", "ospf"]:
            self.mode, self.place = "(config-router)#", ("router", "ospf")
            self.node.frr("-c", "configure terminal", "-c", "router ospf")
        elif self.place and self.place[0] == "interface":
            if words[-1] == "shutdown":
                state = "up" if words[0] == "no" else "down"
                run("ip", "link", "set", self.place[1], state, inside=self.node.space)
            elif words[:2] == ["ip", "address"] and len(words) == 4:
                return self.in_place(f"ip address {mask(words[2], words[3])}")
            else:
                return False
        elif self.place and words[0] == "network" and len(words) == 5:
            # The mask is written the other way round.
            other = ipaddress.ip_address(int(ipaddress.ip_address(words[2])) ^ 0xFFFFFFFF)
            return self.in_place(f"network {mask(words[1], other)} area {words[4]}")
        else:
            return False
        return True

    def in_place(self, order):
        said = self.node.frr("-c", "configure terminal", "-c", " ".join(self.place), "-c", order)
        return "%" not in said

    def configure_switch(self, words):
        if words[:2] == ["vtp", "mode"]:
            self.others = [" ".join(words)]
        elif words[0] == "vlan" and len(words) == 2:
            number = int(words[1])
            self.vlans.setdefault(number, [f"VLAN{number:04}", set()])
            self.mode, self.place = "(config-vlan)#", ("vlan", number)
        elif words[0] == "name" and self.place and self.place[0] == "vlan":
            self.vlans[self.place[1]][0] = words[1]
        elif words == ["switchport", "mode", "access"]:
            pass
        elif words[:3] == ["switchport", "access", "vlan"] and self.place:
            self.move(self.place[1], int(words[3]))
        elif words[-1] == "shutdown" and self.place:
            state = "up" if words[0] == "no" else "down"
            run("ip", "link", "set", self.place[1], state, inside=self.node.space)
        else:
            return False
        return True

    def move(self, card, number):
        for _, cards in self.vlans.values():
            cards.discard(card)
        self.vlans.setdefault(number, [f"VLAN{number:04}", set()])[1].add(card)
        self.node.join(card, number)

    def written(self):
        """All its configuration, as it writes it."""
        lines = ["!", "version 17.18", "!", f"hostname {self.host}", "!"]
        if self.secret:
            lines += [f"enable secret {self.secret}", "!"]
        lines += self.others
        for number, (name, _) in sorted(self.vlans.items()):
            if number > 1:
                lines += [f"vlan {number}", f" name {name}", "!"]
        states = {link["ifname"]: link for link in json.loads(run("ip", "-json", "address", inside=self.node.space))}
        for card in self.node.cards():
            lines.append(f"interface Ethernet0/{card[3:]}")
            own = [one for one in states[card]["addr_info"] if one["family"] == "inet"]
            if self.node.kind == "router":
                lines += [f" ip address {ipaddress.ip_interface(f'''{one['local']}/{one['prefixlen']}''').with_netmask.replace('/', ' ')}" for one in own] or [" no ip address"]
            for number, (_, cards) in self.vlans.items():
                if card in cards and number > 1:
                    lines += [f" switchport access vlan {number}", " switchport mode access"]
            lines += [" shutdown"] * ("UP" not in states[card]["flags"]) + ["!"]
        if self.node.kind == "router":
            own = re.search(r"router ospf\n((?: .*\n)*)", self.node.frr("-c", "show running-config"))
            if own:
                lines.append("router ospf 1")
                for address, area in re.findall(r"network (\S+) area (\S+)", own[1]):
                    network = ipaddress.ip_network(address)
                    lines.append(f" network {network.network_address} {network.hostmask} area {area.split('.')[-1]}")
                lines.append("!")
        return "\n".join([*lines, "end", ""])


# What the server has.


class Node:
    def __init__(self, lab, facts):
        self.lab, self.id = lab, str(uuid.uuid4())
        self.label, self.definition = facts["label"], facts["node_definition"]
        self.kind = KINDS[self.definition]
        self.configuration = facts.get("configuration")
        self.state, self.console, self.key = "DEFINED_ON_CORE", None, str(uuid.uuid4())
        self.space = f"cml-{self.id[:8]}"
        self.folder = lab.server.folder / self.id
        self.interfaces, self.daemons = [], []
        self.add_interfaces({"router": 4, "switch": 4, "computer": 1, "outside": 1}.get(self.kind, 8))

    def add_interfaces(self, amount):
        limit = {"router": 16, "switch": 16, "outside": 1}.get(self.kind, 32)
        if amount > limit:
            raise Problem(400, f"Node {self.label} has only {limit} interfaces")
        made = []
        while len(self.interfaces) < amount:
            slot = len(self.interfaces)
            made.append({"id": str(uuid.uuid4()), "node": self.id, "label": f"port{slot}", "slot": slot, "type": "physical"})
            self.interfaces.append(made[-1])
        return made

    def cards(self):
        return [f"eth{interface['slot']}" for interface in self.interfaces]

    def join(self, card, number):
        """Leaves a card with those of its VLAN, each of which is a bridge."""
        if f"vlan{number} " not in run("ip", "-brief", "link", inside=self.space):
            run("ip", "link", "add", f"vlan{number}", "type", "bridge", inside=self.space)
            run("ip", "link", "set", f"vlan{number}", "up", inside=self.space)
        run("ip", "link", "set", card, "master", f"vlan{number}", inside=self.space)

    def far(self, card):
        """The other end of a card, where the cables are."""
        return f"{self.id[:8]}-{card[3:]}"

    def frr(self, *orders):
        return run("vtysh", "-N", self.space, *orders, check=False)

    def start(self):
        if self.state in ("STARTED", "BOOTED", "QUEUED"):
            return
        on = [node for lab in self.lab.server.labs.values() for node in lab.nodes.values() if node.definition in DEVICES and node.state in ("STARTED", "BOOTED")]
        if self.definition in DEVICES and len(on) >= LICENSED:
            raise Problem(403, f"Your license allows only {LICENSED} running nodes")
        self.folder.mkdir(parents=True, exist_ok=True)
        run("ip", "netns", "add", self.space)
        run("ip", "link", "set", "lo", "up", inside=self.space)
        for card in self.cards():
            near = self.far(card)
            run("ip", "link", "add", near, "type", "veth", "peer", "name", card, "netns", self.space, inside=FABRIC)
            run("ip", "link", "set", near, "up", inside=FABRIC)
            if self.kind != "computer":
                run("ip", "link", "set", card, "up", inside=self.space)
        self.state = "STARTED"
        for link in self.lab.links.values():
            link.plug()
        threading.Thread(target=self.boot, daemon=True).start()

    def boot(self):
        time.sleep(START_SECONDS)
        with turn:
            if self.state != "STARTED":
                return
            if self.kind in ("switch", "bridge"):
                for card in self.cards():
                    self.join(card, 1)
            if self.kind == "router":
                self.start_frr()
            if self.kind in ("router", "switch"):
                self.console = Device(self)
            if self.kind == "computer":
                self.console = Shell(self)
            self.state = "BOOTED"

    def start_frr(self):
        run("sysctl", "-qw", "net.ipv4.ip_forward=1", inside=self.space)
        settings = pathlib.Path("/etc/frr") / self.space
        settings.mkdir(parents=True, exist_ok=True)
        for name in ("zebra", "ospfd"):
            (settings / f"{name}.conf").write_text("")
            shutil.chown(settings / f"{name}.conf", "frr", "frr")
            command = ("ip", "netns", "exec", self.space, f"{FRR}/{name}", "-N", self.space)
            self.daemons.append(subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
        (settings / "vtysh.conf").write_text("no service integrated-vtysh-config\n")
        for _ in range(100):
            if "ospfd" in self.frr("-c", "show daemons"):
                break
            time.sleep(0.1)
        # Two neighbours take much longer to know each other with the times of everyone.
        orders = [part for card in self.cards() for part in ("-c", f"interface {card}", "-c", "ip ospf dead-interval minimal hello-multiplier 4")]
        self.frr("-c", "configure terminal", *orders)

    def stop(self):
        if self.state in ("STOPPED", "DEFINED_ON_CORE"):
            return
        if self.console:
            self.console.stop()
            for listener in self.console.listeners:
                listener.put(None)
        self.console = None
        for daemon in self.daemons:
            daemon.kill()
            daemon.wait()
        self.daemons = []
        run("ip", "netns", "del", self.space)
        shutil.rmtree(pathlib.Path("/etc/frr") / self.space, ignore_errors=True)
        shutil.rmtree(pathlib.Path("/var/run/frr") / self.space, ignore_errors=True)
        self.state = "STOPPED"

    def wipe(self):
        if self.state not in ("STOPPED", "DEFINED_ON_CORE"):
            raise Problem(400, f"Node {self.label} is running")
        shutil.rmtree(self.folder, ignore_errors=True)
        self.state = "DEFINED_ON_CORE"

    def view(self, with_configuration=True):
        view = {"id": self.id, "label": self.label, "node_definition": self.definition, "ram": None, "interfaces": self.interfaces}
        if with_configuration:
            view["configuration"] = self.configuration
        return view


class Link:
    """A cable: a bridge that only has the other ends of two cards."""

    def __init__(self, lab, one, other):
        self.lab, self.id, self.ends = lab, str(uuid.uuid4()), (one, other)
        self.name = f"l-{self.id[:8]}"
        run("ip", "link", "add", self.name, "type", "bridge", inside=FABRIC)
        run("ip", "link", "set", self.name, "up", inside=FABRIC)
        self.plug()

    def plug(self):
        for end in self.ends:
            node = self.lab.nodes[end["node"]]
            if node.state in ("STARTED", "BOOTED"):
                run("ip", "link", "set", node.far(f"eth{end['slot']}"), "master", self.name, inside=FABRIC)

    def remove(self):
        run("ip", "link", "del", self.name, inside=FABRIC)

    def view(self):
        return {"id": self.id, "interface_a": self.ends[0]["id"], "interface_b": self.ends[1]["id"]}


class Lab:
    def __init__(self, server, title):
        self.server, self.id, self.title = server, str(uuid.uuid4()), title
        self.nodes, self.links = {}, {}

    def interface(self, id):
        for node in self.nodes.values():
            for interface in node.interfaces:
                if interface["id"] == id:
                    return interface
        raise Problem(404, f"Interface not found: {id}")


class Server:
    def __init__(self, folder):
        self.folder, self.labs, self.passes = folder, {}, 0
        self.user = {"username": USER, "password": PASSWORD}
        # Who says it when it is installed as the real one.
        if (folder / "user.json").exists():
            self.user = json.loads((folder / "user.json").read_text())
        if (folder / "labs.json").exists():
            for facts in json.loads((folder / "labs.json").read_text()):
                self.recover(facts)

    def recover(self, facts):
        lab = Lab(self, facts["title"])
        lab.id = facts["id"]
        self.labs[lab.id] = lab
        for known in facts["nodes"]:
            node = Node(lab, known)
            node.__dict__.update(known["kept"], folder=self.folder / known["kept"]["id"])
            lab.nodes[node.id] = node
        for id, ends in facts["links"].items():
            link = Link(lab, *(lab.interface(end["id"]) for end in ends))
            link.id = id
            lab.links[id] = link

    def leave(self):
        """Turns everything off and keeps it for the next start."""
        labs = []
        for lab in self.labs.values():
            nodes = []
            for node in lab.nodes.values():
                node.stop()
                kept = {name: getattr(node, name) for name in ("id", "key", "state", "space", "interfaces")}
                nodes.append({"label": node.label, "node_definition": node.definition, "configuration": node.configuration, "kept": kept})
            labs.append({"id": lab.id, "title": lab.title, "nodes": nodes, "links": {link.id: link.ends for link in lab.links.values()}})
        (self.folder / "labs.json").write_text(json.dumps(labs))

    def answer(self, method, path, fields, body):
        """What the interface answers to whoever has entered."""
        match [method, *path]:
            case ["GET", "image_definitions"]:
                return [{"id": "iol-xe-17-16-01a", "node_definition_id": "iol-xe"}]
            case ["GET", "system_stats"]:
                free = {"total": 16 << 30, "free": 12 << 30, "used": 4 << 30}
                return {"computes": {}, "all": {"cpu": {"count": 4}, "memory": free, "disk": {**free, "free": 40 << 30}}}
            case ["GET", "node_definitions", kind, "image_definitions"]:
                if kind not in KINDS:
                    raise Problem(404, f"Node Definition not found: {kind}")
                return [{"id": f"{kind}-1", "node_definition_id": kind}]
            case ["GET", "labs"]:
                return list(self.labs)
            case ["POST", "labs"]:
                lab = Lab(self, body["title"])
                self.labs[lab.id] = lab
                return {"id": lab.id, "lab_title": lab.title}
            case [_, "labs", id, *rest]:
                if id not in self.labs:
                    raise Problem(404, f"Lab not found: {id}")
                return self.answer_lab(self.labs[id], method, rest, fields, body)
        raise Problem(404, "Not found")

    def answer_lab(self, lab, method, path, fields, body):
        match [method, *path]:
            case ["GET"]:
                return {"id": lab.id, "lab_title": lab.title, "state": "STARTED"}
            case ["DELETE"]:
                if any(node.state != "DEFINED_ON_CORE" for node in lab.nodes.values()):
                    raise Problem(400, "Lab is not wiped")
                for link in lab.links.values():
                    link.remove()
                del self.labs[lab.id]
            case ["PUT", "stop"]:
                for node in lab.nodes.values():
                    node.stop()
            case ["PUT", "wipe"]:
                for node in lab.nodes.values():
                    node.wipe()
            case ["GET", "topology"]:
                hides = fields.get("exclude_configurations") == "true"
                nodes = [node.view(not hides) for node in lab.nodes.values()]
                return {"lab": {"title": lab.title}, "nodes": nodes, "links": [link.view() for link in lab.links.values()]}
            case ["GET", "lab_element_state"]:
                return {"nodes": {node.id: node.state for node in lab.nodes.values()}, "links": {}, "interfaces": {}}
            case ["POST", "interfaces"]:
                node = self.node(lab, body["node"])
                return node.add_interfaces(body["slot"] + 1 if "slot" in body else len(node.interfaces) + 1)
            case ["POST", "links"]:
                ends = [lab.interface(body[name]) for name in ("src_int", "dst_int")]
                used = [end["id"] for link in lab.links.values() for end in link.ends]
                if any(end["id"] in used for end in ends):
                    raise Problem(400, "Interface already connected")
                link = Link(lab, *ends)
                lab.links[link.id] = link
                return {"id": link.id}
            case ["POST", "nodes"]:
                if body["node_definition"] not in KINDS or fields.get("populate_interfaces") != "true":
                    raise Problem(400, "Invalid node")
                node = Node(lab, body)
                lab.nodes[node.id] = node
                return {"id": node.id}
            case [_, "nodes", id, *rest]:
                return self.answer_node(lab, self.node(lab, id), method, rest, body)
            case _:
                raise Problem(404, "Not found")

    @staticmethod
    def node(lab, id):
        if id not in lab.nodes:
            raise Problem(404, f"Node not found: {id}")
        return lab.nodes[id]

    def answer_node(self, lab, node, method, path, body):
        match [method, *path]:
            case ["GET", "interfaces"]:
                return node.interfaces
            case ["PUT", "state", "start"]:
                node.start()
            case ["PUT", "state", "stop"]:
                node.stop()
            case ["PUT", "wipe_disks"]:
                node.wipe()
            case ["PATCH"]:
                if node.state != "DEFINED_ON_CORE":
                    raise Problem(400, "Only unstarted and wiped nodes may change their configuration")
                node.configuration = body["configuration"]
                return node.id
            case ["DELETE"]:
                if node.state != "DEFINED_ON_CORE":
                    raise Problem(400, "Node is not wiped")
                gone = [link.id for link in lab.links.values() if any(end["node"] == node.id for end in link.ends)]
                for link in gone:
                    lab.links.pop(link).remove()
                del lab.nodes[node.id]
            case ["GET", "keys", "console"]:
                if node.console is None:
                    raise Problem(404, "Console not found")
                return node.key
            case _:
                raise Problem(404, "Not found")

    def console(self, key):
        for lab in self.labs.values():
            for node in lab.nodes.values():
                if node.key == key and node.console:
                    return node.console


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_state = None

    def log_message(self, *_):
        pass

    def reply(self, status, content):
        content = b"" if content is None else json.dumps(content).encode()
        self.send_response(status if content else 204)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(content)))
        self.end_headers()
        self.wfile.write(content)

    def handle_any(self):
        address = urllib.parse.urlsplit(self.path)
        fields = dict(urllib.parse.parse_qsl(address.query))
        if address.path == "/ws/dispatch/frontend/console":
            return self.open_console(fields.get("uuid", ""))
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        body = json.loads(body) if body else None
        parts = [part for part in address.path.split("/") if part]
        if parts[:2] != ["api", "v0"]:
            return self.reply(200, "a page")
        path, state = parts[2:], self.server_state
        if path == ["system_information"]:
            return self.reply(200, {"version": "2.11.0+build.4", "ready": True})
        if path == ["authenticate"]:
            # The first one is still that of the other tests when it is installed again.
            if body not in (state.user, {"username": USER, "password": PASSWORD}):
                return self.reply(403, {"code": 403, "description": "Authentication failed!"})
            state.passes += 1
            return self.reply(200, TOKEN % state.passes)
        if path == ["test", "user"]:
            # As when it is installed again.
            state.user = body
            return self.reply(200, "done")
        # A pass ends, as after a day, so that it has to be asked for again.
        if self.headers.get("Authorization") != "Bearer " + TOKEN % state.passes:
            return self.reply(401, {"code": 401, "description": "Unauthorized"})
        if path == ["test", "expire"]:
            state.passes += 1
            return self.reply(200, "done")
        try:
            with turn:
                self.reply(200, state.answer(self.command, path, fields, body))
        except Problem as problem:
            self.reply(problem.status, {"code": problem.status, "description": str(problem)})
        except Exception as error:
            print(self.command, self.path, repr(error), file=sys.stderr, flush=True)
            self.reply(500, {"code": 500, "description": repr(error)})

    do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = handle_any

    def open_console(self, key):
        with turn:
            console = self.server_state.console(key)
        if console is None:
            return self.reply(404, {"code": 404, "description": "Console not found"})
        accept = self.headers["Sec-WebSocket-Key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
        self.send_response(101)
        self.send_header("Upgrade", "websocket")
        self.send_header("Connection", "Upgrade")
        self.send_header("Sec-WebSocket-Accept", base64.b64encode(hashlib.sha1(accept.encode()).digest()).decode())
        self.end_headers()
        # Who opens it goes in the first message.
        try:
            who = json.loads(self.read_message() or b"{}")
        except (OSError, ValueError, struct.error):
            who = {}
        if who.get("token") != TOKEN % self.server_state.passes:
            self.connection.sendall(b"\x88\x02\x0b\xb8")
            self.close_connection = True
            return
        said = queue.Queue()
        console.listeners.append(said)
        threading.Thread(target=self.send_all, args=(said,), daemon=True).start()
        try:
            while (message := self.read_message()) is not None:
                console.type(message)
        except (OSError, struct.error):
            pass
        console.listeners.remove(said)
        said.put(None)
        self.close_connection = True

    def send_all(self, said):
        try:
            # The application has to answer that it is still there.
            self.connection.sendall(b"\x89\x02hi")
            while (content := said.get()) is not None:
                size = bytes([len(content)]) if len(content) < 126 else b"\x7e" + struct.pack(">H", len(content))
                self.connection.sendall(b"\x82" + size + content)
            self.connection.sendall(b"\x88\x00")
        except OSError:
            pass

    def read_message(self):
        while True:
            start = self.rfile.read(2)
            if len(start) < 2:
                return None
            size = start[1] & 0x7F
            if size == 126:
                size = struct.unpack(">H", self.rfile.read(2))[0]
            mask = self.rfile.read(4)
            content = bytes(byte ^ mask[index % 4] for index, byte in enumerate(self.rfile.read(size)))
            if start[0] & 0x0F == 8:
                return None
            if start[0] & 0x0F == 1:
                return content


def main():
    folder, port = pathlib.Path(sys.argv[1]), int(sys.argv[2])
    folder.mkdir(parents=True, exist_ok=True)
    key, certificate = folder / "key.pem", folder / "certificate.pem"
    if not certificate.exists():
        run("openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", 30, "-subj", "/CN=cml", "-keyout", key, "-out", certificate)
    run("ip", "netns", "add", FABRIC)
    Handler.server_state = Server(folder)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    settings = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    settings.load_cert_chain(certificate, key)
    server.socket = settings.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)

    def leave(*_):
        Handler.server_state.leave()
        run("ip", "netns", "del", FABRIC)
        os._exit(0)

    signal.signal(signal.SIGTERM, leave)
    signal.signal(signal.SIGINT, leave)
    server.serve_forever()


main()
