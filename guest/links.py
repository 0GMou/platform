#!/usr/bin/python3
# Waits until the network cards of a machine that has just gone on stop losing their connection.
#
# Hyper-V tells each card several times, all at once, that it has been disconnected and connected again.
# Linux attends to one of those notices every two seconds, and each one ends in a message of the kernel,
# also when it changes nothing. So a longer silence means that there are none left.
import os, socket, struct, time

QUIET = 3
LIMIT = 40
LINKS = 1

kernel = socket.socket(socket.AF_NETLINK, socket.SOCK_RAW, 0)
kernel.bind((0, LINKS))
start = last = time.monotonic()
while time.monotonic() < min(start + LIMIT, last + QUIET):
    kernel.settimeout(0.1)
    try:
        message = kernel.recv(65536)
    except OSError:
        continue
    index = struct.unpack_from("=i", message, 20)[0]
    try:
        name = socket.if_indextoname(index)
    except OSError:
        continue
    # Those that the learner may have made inside do not count.
    if os.path.exists(f"/sys/class/net/{name}/device"):
        last = time.monotonic()
