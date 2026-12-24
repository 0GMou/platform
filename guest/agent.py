# Answers the application from inside the machine, without using its network. It gives facts and runs
# what it is told to: the application is the one that decides whether a result is right.
import grp, json, os, pwd, shutil, signal, socket, stat, subprocess, sys, tempfile, threading

PORT = int(sys.argv[1])
OUTPUT_LIMIT = 1024 * 1024
FILE_LIMIT = 8 * 1024 * 1024
PATH = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"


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
    with open(path, "wb") as file:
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


def do_user(request, _):
    try:
        user = pwd.getpwnam(request["name"])
    except KeyError:
        return {"exists": False}
    groups = [account(number, grp.getgrgid, "gr_name") for number in os.getgrouplist(user.pw_name, user.pw_gid)]
    return {
        "exists": True, "uid": user.pw_uid, "group": account(user.pw_gid, grp.getgrgid, "gr_name"),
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
        return {"boot": file.read().strip()}


ACTIONS = {name[3:]: action for name, action in list(globals().items()) if name.startswith("do_")}


def attend(connection):
    with connection, connection.makefile("rwb") as stream:
        request = json.loads(stream.readline())
        try:
            answer = ACTIONS[request["do"]](request, stream.read(request.get("size", 0)))
        except Exception as error:
            answer = {"error": f"{type(error).__name__}: {error}"}
        stream.write(json.dumps(answer).encode() + b"\n")


listener = socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM)
listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
listener.bind((socket.VMADDR_CID_ANY, PORT))
listener.listen(16)
while True:
    connection, (peer, _) = listener.accept()
    # Only the computer that runs the machine can give orders, never someone inside it.
    if peer != socket.VMADDR_CID_HOST:
        connection.close()
        continue
    threading.Thread(target=attend, args=(connection,), daemon=True).start()
