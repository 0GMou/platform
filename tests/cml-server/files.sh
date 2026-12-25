#!/bin/bash
# Makes the two files that a learner downloads from Cisco, with nothing of Cisco inside: `files.sh <folder>`.
# What they install is the server of the tests, in the same way as the real one: with its settings in
# /etc/virl2-base-config.yml and without anyone in front. It needs `dpkg-deb` and `xorriso`.
set -euo pipefail
target=$(mkdir -p "$1" && cd "$1" && pwd)
here=$(dirname "$(readlink -f "$0")")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

package=$work/package
mkdir -p "$package/DEBIAN" "$package/opt/cml" "$package/usr/local/bin" "$package/usr/lib/systemd/system" "$work/program"
cp "$here/server.py" "$package/opt/cml/"
cat > "$package/DEBIAN/control" <<'END'
Package: cml2
Version: 2.11.0+build.4
Architecture: amd64
Maintainer: The tests <tests@example.com>
Depends: frr, iproute2, iputils-ping, openssl, python3, python3-yaml
Description: Behaves like Cisco Modeling Labs in the tests
END
cat > "$package/DEBIAN/postinst" <<'END'
#!/bin/sh
systemctl disable --now frr
END
cat > "$package/usr/lib/systemd/system/virl2-initial-setup.service" <<'END'
[Unit]
ConditionPathExists=/etc/.virl2_unconfigured
[Service]
Type=oneshot
StandardInput=tty-force
StandardOutput=tty
TTYPath=/dev/tty1
ExecStart=/opt/cml/setup.py
[Install]
WantedBy=multi-user.target
END
cat > "$package/usr/lib/systemd/system/cml.service" <<'END'
[Service]
ExecStart=/usr/bin/python3 /opt/cml/server.py /var/lib/cml 443
KillMode=mixed
[Install]
WantedBy=multi-user.target
END
cat > "$package/opt/cml/setup.py" <<'END'
#!/usr/bin/python3
"""Configures it as the settings say, if nobody has to answer anything."""
import json, os, pathlib, subprocess, yaml

settings = yaml.safe_load(pathlib.Path("/etc/virl2-base-config.yml").read_text())
assert not settings["interactive"] and not settings["is_configured"] and settings["is_controller"]
assert os.path.exists(f"/sys/class/net/{settings['primary_interface']}")
images = pathlib.Path("/var/lib/libvirt/images")
assert any((images / "node-definitions").iterdir()) and any((images / "virl-base-images").iterdir())
os.makedirs("/var/lib/cml", exist_ok=True)
pathlib.Path("/var/lib/cml/user.json").write_text(json.dumps(settings["admins"]["controller"]))
subprocess.run(["systemctl", "enable", "--now", "cml.service"], check=True)
os.remove("/etc/.virl2_unconfigured")
END
cat > "$package/usr/local/bin/virl2-bridge-setup.py" <<'END'
#!/usr/bin/python3
raise SystemExit("it should not be used")
END
chmod 755 "$package/DEBIAN/postinst" "$package/opt/cml/setup.py" "$package/usr/local/bin/virl2-bridge-setup.py"
dpkg-deb --build --root-owner-group "$package" "$work/program/cml2_2.11.0+build.4_amd64.deb"
tar --create --file "$work/cml2_f_2.11.0-4_amd64-4.pkg" --directory "$work/program" .

mkdir -p "$work/images/node-definitions" "$work/images/virl-base-images/iol-xe-17-16-01a"
echo "id: iol-xe" > "$work/images/node-definitions/iol-xe.yaml"
echo "id: iol-xe-17-16-01a" > "$work/images/virl-base-images/iol-xe-17-16-01a/iol-xe-17-16-01a.yaml"
xorriso -as mkisofs -quiet -J -R -o "$work/refplat-20261113-free.iso" "$work/images"

# As they are downloaded, each one with its signature.
echo "a signature" > "$work/signature"
python3 - "$work" "$target" <<'END'
import pathlib, sys, zipfile

work, target = map(pathlib.Path, sys.argv[1:])
for name, ending in (("cml2_f_2.11.0-4_amd64-4", "pkg"), ("refplat-20261113-free", "iso")):
    with zipfile.ZipFile(target / f"{name}-{ending}.zip", "w", zipfile.ZIP_DEFLATED) as archive:
        archive.write(work / "signature", f"{name}.{ending}.signature")
        archive.write(work / f"{name}.{ending}", f"{name}.{ending}")
END
