# Answers the application from inside the machine, without using its network. It gives facts and runs
# what it is told to: the application is the one that decides whether a result is right.
import ctypes, errno, grp, hmac, json, os, platform, pwd, re, shutil, signal, socket, stat, struct, subprocess, sys
import tempfile, threading, time

# The port in which it listens, or the file if it is another program that brings what is said.
PLACE = sys.argv[1]
# Seconds that a machine of another computer stays on without hearing from the application.
LEASE = int(sys.argv[2]) if len(sys.argv) > 2 else None
FOLDER = os.path.dirname(os.path.abspath(__file__))
OUTPUT_LIMIT = 1024 * 1024
FILE_LIMIT = 8 * 1024 * 1024
PATH = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
crypting = threading.Lock()


def text(content):
    return content.decode("utf-8", "replace")


def account(name, find, field):
    try:
        return getattr(find(name), field)
    except KeyError:
        return str(name)


def run(arguments, request):
    environment = {"PATH": PATH, "LANG": "C.UTF-8", "HOME": "/root", "USER": "root", "LOGNAME": "root"}
    identity = {}
    if request.get("user"):
        user = pwd.getpwnam(request["user"])
        environment.update(HOME=user.pw_dir, USER=user.pw_name, LOGNAME=user.pw_name)
        environment["XDG_RUNTIME_DIR"] = f"/run/user/{user.pw_uid}"
        groups = os.getgrouplist(user.pw_name, user.pw_gid)
        identity = {"user": user.pw_uid, "group": user.pw_gid, "extra_groups": groups}
    environment.update(request.get("environment", {}))
    folder = environment["HOME"] if os.path.isdir(environment["HOME"]) else "/"
    # Files instead of pipes: a program left in the background does not keep the answer waiting.
    with tempfile.TemporaryFile() as output, tempfile.TemporaryFile() as errors:
        process = subprocess.Popen(
            arguments, stdin=subprocess.DEVNULL, stdout=output, stderr=errors, cwd=folder,
            env=environment, start_new_session=True, **identity)
        try:
            code = process.wait(request["timeout"])
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()
            code = None
        output.seek(0)
        errors.seek(0)
        return {"code": code, "output": text(output.read(OUTPUT_LIMIT)), "errors": text(errors.read(OUTPUT_LIMIT))}


def do_run(request, _):
    return run(["/bin/sh", "-c", request["command"]], request)


def do_script(request, content):
    folder = tempfile.mkdtemp()
    try:
        os.chmod(folder, 0o755)
        path = os.path.join(folder, "script")
        with open(path, "wb") as file:
            file.write(content)
        os.chmod(path, 0o755)
        first = text(content.split(b"\n", 1)[0])
        # Its interpreter is called by hand because temporary folders may not allow programs.
        interpreter = first[2:].split(None, 1) if first.startswith("#!") else ["/bin/sh"]
        return run([*(part.strip() for part in interpreter), path], request)
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def do_write(request, content):
    path = request["path"]
    os.makedirs(os.path.dirname(path), exist_ok=True)
    # A large one comes in several parts.
    with open(path, "ab" if request.get("append") else "wb") as file:
        file.write(content)
    if request.get("mode"):
        os.chmod(path, int(request["mode"], 8))
    if request.get("owner"):
        user = pwd.getpwnam(request["owner"])
        os.chown(path, user.pw_uid, user.pw_gid)
    return {}


def do_file(request, _):
    path = request["path"]
    try:
        status = os.lstat(path)
    except (FileNotFoundError, NotADirectoryError):
        return {"exists": False}
    facts = {"exists": True, "type": "other"}
    if stat.S_ISLNK(status.st_mode):
        facts.update(type="link", target=os.readlink(path))
        try:
            status = os.stat(path)
        except OSError:
            pass
    elif stat.S_ISDIR(status.st_mode):
        facts["type"] = "directory"
    elif stat.S_ISREG(status.st_mode):
        facts["type"] = "file"
    facts["mode"] = format(stat.S_IMODE(status.st_mode), "o")
    facts["owner"] = account(status.st_uid, pwd.getpwuid, "pw_name")
    facts["group"] = account(status.st_gid, grp.getgrgid, "gr_name")
    # Only a regular file has an end: a device or a pipe could keep the reading waiting.
    if request.get("content") and stat.S_ISREG(status.st_mode):
        with open(path, "rb") as file:
            facts["content"] = text(file.read(FILE_LIMIT))
    return facts


def has_password(name, password):
    """Whether it is the password of a user. Only the library of the system knows all the ways to keep them."""
    with open("/etc/shadow") as file:
        kept = next((line.split(":")[1] for line in file if line.split(":")[0] == name), "")
    if kept[:1] not in ("$", "_"):
        return False
    for library in "libcrypt.so.2", "libcrypt.so.1":
        try:
            crypt = ctypes.CDLL(library).crypt
        except OSError:
            continue
        crypt.restype = ctypes.c_char_p
        # It always answers in the same place.
        with crypting:
            return crypt(password.encode(), kept.encode()) == kept.encode()
    raise OSError("there is no libcrypt")


def do_user(request, _):
    try:
        user = pwd.getpwnam(request["name"])
    except KeyError:
        return {"exists": False}
    groups = [account(number, grp.getgrgid, "gr_name") for number in os.getgrouplist(user.pw_name, user.pw_gid)]
    password = request.get("password")
    return {
        "password": bool(password) and has_password(user.pw_name, password), "exists": True, "uid": user.pw_uid, "group": account(user.pw_gid, grp.getgrgid, "gr_name"),
        "groups": groups, "home": user.pw_dir, "shell": user.pw_shell}


def do_group(request, _):
    try:
        return {"exists": True, "gid": grp.getgrnam(request["name"]).gr_gid}
    except KeyError:
        return {"exists": False}


def do_service(request, _):
    def ask(question):
        answer = subprocess.run(["systemctl", question, "--", request["name"]], capture_output=True, timeout=20)
        return text(answer.stdout).strip()
    return {"running": ask("is-active"), "enabled": ask("is-enabled")}


def do_port(request, _):
    # The state 0A is a socket that listens. In UDP there is no such thing, only sockets without a peer.
    wanted = "0A" if request["protocol"] == "tcp" else "07"
    for name in (request["protocol"], request["protocol"] + "6"):
        try:
            with open("/proc/net/" + name) as file:
                lines = file.readlines()[1:]
        except FileNotFoundError:
            continue
        for line in lines:
            parts = line.split()
            if parts[3] == wanted and int(parts[1].rsplit(":", 1)[1], 16) == request["port"]:
                return {"open": True}
    return {"open": False}


def do_reach(request, _):
    # Refused, without a way to it or without an answer: for whoever tries, it is closed.
    try:
        with socket.create_connection((request["address"], request["port"]), timeout=3):
            return {"open": True}
    except OSError:
        return {"open": False}


def do_hello(_, __):
    with open("/proc/sys/kernel/random/boot_id") as file:
        return {"boot": file.read().strip(), "records": True}


class Lease:
    """Turns the machine off when nobody uses it: the computer of the learner could have been turned off
    without time to do it."""

    def __init__(self, seconds):
        self.seconds = seconds
        self.busy = 0
        self.is_held = False
        self.lock = threading.Lock()
        self.renew()
        if seconds:
            threading.Thread(target=self.watch, daemon=True).start()

    def renew(self):
        # This clock does not count the time in which the machine is stopped or saved.
        self.end = time.monotonic() + (self.seconds or 0)

    def __enter__(self):
        with self.lock:
            self.busy += 1
            self.is_held = False

    def __exit__(self, *_):
        with self.lock:
            self.busy -= 1
            self.renew()

    def watch(self):
        while True:
            time.sleep(min(10, self.seconds))
            with self.lock:
                is_over = not (self.busy or self.is_held) and time.monotonic() > self.end
            if is_over:
                subprocess.run(["systemctl", "poweroff"])
                self.renew()


def do_hold(_, __):
    # The learner wants it on whatever happens. It lasts until the application uses it again.
    LEASE.is_held = True
    return {}


class Record:
    """The programs that people start in their sessions, also with sudo, as the kernel tells them.

    What the system or the application starts is not there, because it belongs to no session. The list
    is in the disk of the machine, so it goes back with it and is deleted with it."""

    PATH = os.path.join(FOLDER, "procedure")
    LIMIT = 100_000
    # The audit of the kernel and its messages, from linux/audit.h.
    AUDIT = 9
    SET, ADD_RULE, MARK = 1001, 1011, 1121
    SYSCALLS = {"x86_64": (59, 322), "aarch64": (221, 281)}

    def __init__(self):
        self.lock = threading.Lock()
        self.seen = threading.Condition()
        self.marks = set()
        self.listener = None
        self.count = 0
        if os.path.exists(self.PATH):
            try:
                self.listen()
            except OSError as error:
                # Whoever asks for the record will know. Everything else still works.
                print(error, file=sys.stderr)

    def start(self):
        self.listen()
        self.settle()
        with self.lock, open(self.PATH, "w"):
            os.chmod(self.PATH, 0o600)
            self.count = 0

    def stop(self):
        with self.lock:
            if os.path.exists(self.PATH):
                os.remove(self.PATH)

    def read(self, programs):
        self.settle()
        with self.lock, open(self.PATH) as file:
            used = [json.loads(line) for line in file]
        return [use for use in used if use["program"] in programs]

    def tell(self, kind, content):
        with socket.socket(socket.AF_NETLINK, socket.SOCK_RAW, self.AUDIT) as kernel:
            kernel.settimeout(10)
            # 5 is a request that wants an answer.
            kernel.send(struct.pack("=IHHII", 16 + len(content), kind, 5, 1, 0) + content)
            answer = kernel.recv(8192)
        code = -struct.unpack_from("=i", answer, 16)[0]
        if code not in (0, errno.EEXIST):
            raise OSError(code, os.strerror(code))

    def listen(self):
        # Turned on, with room for many programs at once and without making them wait.
        self.tell(self.SET, struct.pack("=10I", 0x31, 1, 0, 0, 0, 8192, 0, 0, 0, 0))
        mask = [0] * 64
        for number in self.SYSCALLS[platform.machine()]:
            mask[number // 32] |= 1 << number % 32
        # Always, at the end of the call: only inside a session, and only if it has worked.
        fields = ((24, 1), (104, 1))
        rest = [0] * (64 - len(fields))
        names, values = ([field[part] for field in fields] + rest for part in (0, 1))
        equal = [0x40000000] * len(fields) + rest
        rule = struct.pack("=260I", 4, 2, len(fields), *mask, *names, *values, *equal, 0)
        self.tell(self.ADD_RULE, rule)
        if self.listener is None:
            kernel = socket.socket(socket.AF_NETLINK, socket.SOCK_RAW, self.AUDIT)
            kernel.setsockopt(socket.SOL_SOCKET, 33, 16 * 1024 * 1024)  # SO_RCVBUFFORCE
            kernel.bind((0, 1))
            self.listener = threading.Thread(target=self.follow, args=(kernel,), daemon=True)
            self.listener.start()

    def settle(self):
        """Waits until everything that has already happened is written."""
        mark = os.urandom(8).hex()
        self.tell(self.MARK, mark.encode() + b"\0")
        with self.seen:
            if not self.seen.wait_for(lambda: mark in self.marks, 10):
                raise TimeoutError("the record does not advance")
            self.marks.discard(mark)

    def follow(self, kernel):
        events = {}
        while True:
            try:
                message = kernel.recv(65536)
            except OSError as error:
                if error.errno == errno.ENOBUFS:
                    continue
                raise
            kind = struct.unpack_from("=H", message, 4)[0]
            content = text(message[16:]).rstrip("\0\n")
            if kind == self.MARK:
                with self.seen:
                    self.marks.update(re.findall(r"[0-9a-f]{16}", content))
                    self.seen.notify_all()
                continue
            found = re.match(r"audit\([\d.]+:(\d+)\): ?(.*)", content, re.DOTALL)
            if not found:
                continue
            number, content = found.groups()
            if kind == 1309:  # The arguments.
                events.setdefault(number, {}).setdefault("arguments", []).append(content)
            elif kind == 1302 and content.startswith("item=0 "):  # The file that was started.
                events.setdefault(number, {})["path"] = value(content, "name")
            elif kind == 1320:  # The end.
                event = events.pop(number, {})
                if "arguments" in event and event.get("path"):
                    self.write(event["path"], arguments(event["arguments"]))

    def write(self, path, words):
        program = os.path.basename(path)
        # A script appears after the interpreter that reads it.
        own = path in words[1:] and os.path.basename(words[0]) != program
        words = words[words.index(path, 1) + 1:] if own else words[1:]
        with self.lock:
            if self.count < self.LIMIT and os.path.exists(self.PATH):
                self.count += 1
                with open(self.PATH, "a") as file:
                    file.write(json.dumps({"program": program, "arguments": " ".join(words)}) + "\n")


def value(content, name):
    """A value of the kernel: between quotes, or in hexadecimal if it has something strange."""
    found = re.search(rf'(?:^|\s){re.escape(name)}=(?:"([^"]*)"|([0-9A-F]+)(?=\s|$))', content)
    if not found:
        return ""
    return found[1] if found[1] is not None else text(bytes.fromhex(found[2]))


def arguments(parts):
    """The arguments of a program. A long one comes in several pieces: a1[0], a1[1]..."""
    content = " ".join(parts)
    names = re.findall(r"(?:^|\s)(a(\d+)(?:\[\d+\])?)=", content)
    words = {}
    for name, position in names:
        words[int(position)] = words.get(int(position), "") + value(content, name)
    return [words[position] for position in sorted(words)] or [""]


def do_record(request, _):
    RECORD.start() if request["on"] else RECORD.stop()
    return {}


def do_procedure(request, _):
    return {"used": RECORD.read(request["programs"])}


RECORD = Record()
LEASE = Lease(LEASE)
ACTIONS = {name[3:]: action for name, action in list(globals().items()) if name.startswith("do_")}


def secret():
    """What only the application knows. In Linux, any user of the computer can use the internal channel."""
    try:
        with open(os.path.join(FOLDER, "secret")) as file:
            return file.read()
    except FileNotFoundError:
        return ""


SECRET = secret()


def attend(connection):
    with connection, connection.makefile("rwb") as stream:
        request = json.loads(stream.readline())
        if not hmac.compare_digest(SECRET, str(request.get("secret") or "") if SECRET else ""):
            return
        try:
            content = stream.read(request.get("size", 0))
            with LEASE:
                answer = ACTIONS[request["do"]](request, content)
        except Exception as error:
            answer = {"error": f"{type(error).__name__}: {error}"}
        stream.write(json.dumps(answer).encode() + b"\n")


def listen():
    if PLACE.isdigit():
        listener = socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM)
        listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        listener.bind((socket.VMADDR_CID_ANY, int(PLACE)))
    else:
        os.makedirs(os.path.dirname(PLACE), exist_ok=True)
        if os.path.exists(PLACE):
            os.remove(PLACE)
        listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        # Only the administrator of the machine can use it.
        os.umask(0o177)
        listener.bind(PLACE)
        os.umask(0o022)
    listener.listen(16)
    return listener


listener = listen()
while True:
    connection, peer = listener.accept()
    # Only the computer that runs the machine can give orders, never someone inside it.
    if peer and peer[0] != socket.VMADDR_CID_HOST:
        connection.close()
        continue
    threading.Thread(target=attend, args=(connection,), daemon=True).start()
