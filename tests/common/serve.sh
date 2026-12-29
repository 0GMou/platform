#!/bin/sh
# Leaves a server ready to install an empty machine by the network, only with what a cloud image has. What
# it installs is as small as possible: it starts from the disk and only answers in the port 22.
set -eu
mkdir -p /srv/net /own/lib
cd /srv/net

# A Python that does not depend on where its files are.
python=$(readlink -f /usr/bin/python3)
version=$(basename "$python")
cp "$python" /own/python
ldd "$python" | awk '/=> \// { print $3 }' | xargs -I{} cp -L {} /own/lib/
cp -L "$(ldd "$python" | awk '/ld-linux/ { print $1 }')" /own/loader
mkdir -p "/own/lib/$version"
cp -r "/usr/lib/$version/encodings" "/own/lib/$version/"

cat > /own/begin <<'END'
#!/bin/sh
# The first program of both systems. The word of the kernel says which one it is.
export PATH=/usr/sbin:/usr/bin:/sbin:/bin PYTHONHOME=/own
mkdir -p /dev /proc /sys
mount -t devtmpfs none /dev
mount -t proc none /proc
mount -t sysfs none /sys
exec > /dev/ttyS0 2>&1 < /dev/ttyS0
for module in virtio_pci virtio_net virtio_scsi hv_vmbus hv_netvsc hv_storvsc sd_mod; do
    modprobe "$module" || true
done
sleep 5
ipconfig -t 60 -c dhcp all
echo "begins $1"
/own/loader --library-path /own/lib /own/python -S /own/work "$1"
sync
echo b > /proc/sysrq-trigger
END
chmod +x /own/begin
sed "s/@server@/$MACHINE_SERVER_ADDRESS/" > /own/work <<'END'
import _socket, posix, sys
if sys.argv[1] == "install":
    source = _socket.socket(_socket.AF_INET, _socket.SOCK_STREAM)
    source.connect(("@server@", 8000))
    disk = posix.open("/dev/sda", posix.O_WRONLY)
    size = 0
    while part := source.recv(1 << 20):
        size += len(part)
        while part:
            part = part[posix.write(disk, part):]
    posix.fsync(disk)
    print("installed", size, flush=True)
else:
    door = _socket.socket(_socket.AF_INET, _socket.SOCK_STREAM)
    door.setsockopt(_socket.SOL_SOCKET, _socket.SO_REUSEADDR, 1)
    door.bind(("0.0.0.0", 22))
    door.listen(5)
    print("serves", flush=True)
    while True:
        posix.close(door._accept()[0])
END
cat > /serve <<'END'
#!/bin/sh
exec /own/begin serve
END
cat > /setup <<'END'
#!/bin/sh
exec /own/begin install
END
chmod +x /serve /setup
(cd / && find own serve setup | cpio --quiet -o -H newc | gzip -1) > own.cpio
cp "/boot/vmlinuz-$(uname -r)" kernel
cat "/boot/initrd.img-$(uname -r)" own.cpio > start

# What the disk has: only the partition from which it starts.
modules="part_gpt fat normal linux efinet tftp net test echo sleep"
words="console=ttyS0 panic=5"
echo "linux /kernel $words rdinit=/serve
initrd /start
boot" > disk.cfg
grub-mkimage -O x86_64-efi -p / -c disk.cfg -o disk.efi $modules
truncate -s "$(($(stat -c %s kernel start | paste -sd+) + 40000000))" partition
mkfs.vfat -F 32 partition > /dev/null
mkdir -p /mnt/new
mount -o loop partition /mnt/new
mkdir -p /mnt/new/EFI/BOOT
cp disk.efi /mnt/new/EFI/BOOT/BOOTX64.EFI
cp kernel start /mnt/new/
umount /mnt/new
sectors=$(($(stat -c %s partition) / 512))
truncate -s "$(((sectors + 4096) * 512))" disk
echo "2048,$sectors,U" | sfdisk --quiet --label gpt disk
dd if=partition of=disk bs=1M seek=1 conv=notrunc status=none
rm partition

# What the network gives.
echo "if [ -z \"\$net_default_server\" ]; then net_bootp; fi
echo network
linux (tftp,$MACHINE_SERVER_ADDRESS)/kernel $words rdinit=/setup
initrd (tftp,$MACHINE_SERVER_ADDRESS)/start
boot" > net.cfg
grub-mkimage -O x86_64-efi -p / -c net.cfg -o net.efi $modules

cat > /usr/local/sbin/net-server <<'END'
#!/usr/bin/python3
"""Gives an address to one machine, and the files with which it is installed."""
import os, socket, struct, threading, time
own, address, hardware = (os.environ[name] for name in ("OWN", "ADDRESS", "HARDWARE"))


def find_card():
    names = os.listdir("/sys/class/net")
    return next((name for name in names if own + "/" in os.popen(f"ip -br address show {name}").read()), None)


# When the machine starts, its address may not be there yet.
while not (card := find_card()):
    print("without its address", flush=True)
    time.sleep(1)


def give_addresses():
    door = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    door.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    door.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
    door.setsockopt(socket.SOL_SOCKET, socket.SO_BINDTODEVICE, card.encode())
    door.bind(("", 67))
    while True:
        asked = door.recv(2048)
        options, rest = {}, asked[240:]
        while rest and rest[0] != 255:
            if rest[0] == 0:
                rest = rest[1:]
                continue
            options[rest[0]], rest = rest[2:2 + rest[1]], rest[2 + rest[1]:]
        kind = options.get(53, b"\0")[0]
        if asked[0] != 1 or asked[28:34].hex(":") != hardware or kind not in (1, 3):
            continue
        who = options.get(60, b"").decode(errors="replace")
        print("address", {1: "offered", 3: "given"}[kind], "to", who or "someone", flush=True)
        given, server = socket.inet_aton(address), socket.inet_aton(own)
        answer = struct.pack("!4B4s4s4s4s4s", 2, 1, 6, 0, asked[4:8], bytes(2) + b"\x80\0", bytes(4), given, server)
        answer += bytes(4) + asked[28:44] + own.encode().ljust(64, b"\0") + b"net.efi".ljust(128, b"\0") + asked[236:240]
        for number, value in ((53, bytes([2 if kind == 1 else 5])), (54, server), (51, struct.pack("!I", 86400)),
                              (1, bytes([255, 255, 255, 0])), (66, own.encode()), (67, b"net.efi\0")):
            answer += bytes([number, len(value)]) + value
        door.sendto(answer + b"\xff", ("255.255.255.255", 68))


def give_file(asked, client):
    name, _, *options = asked[2:].split(b"\0")[:-1]
    options = {key.lower(): value for key, value in zip(options[::2], options[1::2])}
    way = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    way.settimeout(1)

    def send(message, number):
        for _ in range(20):
            way.sendto(message, client)
            try:
                while True:
                    answer = way.recv(2048)
                    if answer[:2] == b"\0\5":
                        return False
                    if answer[:4] == struct.pack("!HH", 4, number):
                        return True
            except TimeoutError:
                pass
        return False

    path = "/srv/net/" + os.path.basename(name.decode())
    if not os.path.exists(path):
        way.sendto(b"\0\5\0\1no\0", client)
        return
    size = int(options.get(b"blksize", 512))
    print("file", name.decode(), size, flush=True)
    accepted = b""
    if b"blksize" in options:
        accepted += b"blksize\0%d\0" % size
    if b"tsize" in options:
        accepted += b"tsize\0%d\0" % os.path.getsize(path)
    if accepted and not send(b"\0\6" + accepted, 0):
        return
    with open(path, "rb") as file:
        number = 1
        while True:
            part = file.read(size)
            if not send(struct.pack("!HH", 3, number & 0xFFFF) + part, number & 0xFFFF) or len(part) < size:
                return
            number += 1


def give_files():
    door = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    door.bind((own, 69))
    while True:
        asked, client = door.recvfrom(2048)
        if asked[:2] == b"\0\1":
            threading.Thread(target=give_file, args=(asked, client)).start()


def give_disk():
    door = socket.create_server((own, 8000))
    while True:
        way, _ = door.accept()
        with way, open("/srv/net/disk", "rb") as disk:
            print("disk", flush=True)
            way.sendfile(disk)


for work in (give_addresses, give_files, give_disk):
    threading.Thread(target=work).start()
END
chmod +x /usr/local/sbin/net-server
echo "[Service]
Environment=OWN=$MACHINE_SERVER_ADDRESS ADDRESS=$MACHINE_BLANK_ADDRESS HARDWARE=$MACHINE_BLANK_MAC
ExecStart=/usr/local/sbin/net-server
[Install]
WantedBy=multi-user.target" > /etc/systemd/system/net-server.service
systemctl enable --now net-server
