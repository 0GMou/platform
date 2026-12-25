# Takes to a program of the machine what the application says through Proxmox, which can only talk with
# what it believes to be the agent of QEMU. It does not use the network of the machine.
import base64, json, os, socket, subprocess, sys, threading, time

FOLDER = sys.argv[1]
PORT = "/dev/virtio-ports/org.qemu.guest_agent.0"
# What is given at once, before Proxmox writes it as text.
CHUNK = 512 * 1024
# A conversation that nobody listens to anymore. Whoever has one open asks much more often.
SILENCE = 60
# After something is heard, more is expected.
SOON, LATER, WHILE = 0.002, 0.05, 2


class Line:
    """A conversation with a program, whose answer waits until it is asked for."""

    def __init__(self, port):
        self.program = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.program.connect(os.path.join(FOLDER, str(int(port))))
        self.waiting = bytearray()
        self.is_over = False
        self.heard = time.monotonic()
        self.change = threading.Condition()
        threading.Thread(target=self.listen, daemon=True).start()

    def listen(self):
        while True:
            try:
                content = self.program.recv(65536)
            except OSError:
                content = b""
            with self.change:
                self.waiting += content
                self.is_over = not content
                self.change.notify_all()
                if self.is_over:
                    return
                # Without this, a program that says a lot would fill the memory.
                self.change.wait_for(lambda: len(self.waiting) < 4 * CHUNK)

    def read(self):
        with self.change:
            self.heard = time.monotonic()
            content = bytes(self.waiting[:CHUNK])
            del self.waiting[:CHUNK]
            self.change.notify_all()
            return content, self.is_over and not self.waiting

    def close(self):
        try:
            self.program.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        self.program.close()
        with self.change:
            self.waiting.clear()
            self.change.notify_all()


lines = {}


def execute(request):
    action, *rest = [request.get("path", ""), *request.get("arg", [])]
    content = base64.b64decode(request.get("input-data", ""))
    if action == "open":
        number, port = rest
        lines[int(number)] = Line(port)
        return {"pid": int(number)}
    line = lines[int(rest[0])]
    if action == "write":
        line.heard = time.monotonic()
        line.program.sendall(base64.b64decode(content))
    elif action == "end":
        line.program.shutdown(socket.SHUT_WR)
    elif action == "close":
        lines.pop(int(rest[0])).close()
    else:
        raise ValueError(action)
    return {"pid": int(rest[0])}


def status(request):
    content, is_over = lines[request["pid"]].read()
    # Proxmox takes out one of the two, and what is left has to be text.
    content = base64.b64encode(base64.b64encode(content)).decode()
    answer = {"exited": is_over, "out-data": content}
    if is_over:
        answer["exitcode"] = 0
        lines.pop(request["pid"]).close()
    return answer


def shut_down(request):
    order = {"reboot": "reboot", "halt": "halt"}.get(request.get("mode"), "poweroff")
    subprocess.Popen(["systemctl", order])
    return None


ACTIONS = {
    "guest-ping": lambda _: {},
    "guest-sync": lambda request: request["id"],
    "guest-sync-delimited": lambda request: request["id"],
    "guest-info": lambda _: {"version": "0", "supported_commands": [
        {"name": name, "enabled": True, "success-response": True} for name in ACTIONS]},
    "guest-fsfreeze-status": lambda _: "thawed",
    "guest-exec": execute,
    "guest-exec-status": status,
    "guest-shutdown": shut_down,
}


def answer(message):
    try:
        order = json.loads(message)
        name = order["execute"]
        if name not in ACTIONS:
            return {"error": {"class": "CommandNotFound", "desc": f"{name} is not supported"}}
        result = ACTIONS[name](order.get("arguments", {}))
        return None if result is None else {"return": result}
    except Exception as error:
        return {"error": {"class": "GenericError", "desc": f"{type(error).__name__}: {error}"}}


def attend(port):
    heard, message = 0, bytearray()
    while True:
        # Without anyone at the other side, there is always nothing.
        content = os.read(port, 65536)
        now = time.monotonic()
        for number, line in list(lines.items()):
            if now - line.heard > SILENCE:
                lines.pop(number).close()
        if not content:
            time.sleep(SOON if now - heard < WHILE else LATER)
            continue
        heard = now
        message += content
        while b"\n" in message:
            order, _, rest = bytes(message).partition(b"\n")
            message = bytearray(rest)
            # This byte begins a conversation, whatever was left of the previous one.
            order = order.rpartition(b"\xff")[2].strip()
            if not order:
                continue
            said = answer(order)
            if said is None:
                continue
            said = json.dumps(said).encode() + b"\n"
            if b"guest-sync-delimited" in order:
                said = b"\xff" + said
            while said:
                said = said[os.write(port, said):]


while True:
    try:
        attend(os.open(PORT, os.O_RDWR))
    except OSError as error:
        print(error, file=sys.stderr)
        time.sleep(1)
