#!/bin/sh
# Leaves what behaves like the cloud of Amazon on in two ports: 5001, with real machines, and 5002, only
# with answers. In 5003 is what behaves like the cloud of Oracle, also only with answers. The folder that is given has everything that it needs. It has to be root.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
folder=$1
image=https://cloud.debian.org/images/cloud/trixie/latest/debian-13-ec2-amd64.tar.xz
mkdir -p "$folder/work" "$folder/answers"
# The same image that Debian publishes in the cloud.
[ -f "$folder/disk.raw" ] || curl --fail --silent --show-error --location "$image" | tar --extract --xz --directory "$folder" disk.raw
python3 -m venv "$folder/moto"
"$folder/moto/bin/pip" install --quiet 'moto[ec2,iam,server,sts]==5.2.7' 'botocore==1.45.8' 'oci==2.195.1'
# Apart, because it asks for another version of what they share. The script for the account uses it.
python3 -m venv "$folder/command"
"$folder/command/bin/pip" install --quiet 'awscli==1.46.3'
serve() {
    setsid "$folder/moto/bin/python" "$here/$1.py" "$2" "$folder/$3" "$4" > "$folder/$3.log" 2>&1 < /dev/null &
    tries=0
    until curl --silent --fail --output /dev/null "http://127.0.0.1:$4/$5"; do
        tries=$((tries + 1))
        [ "$tries" -lt 60 ] || { cat "$folder/$3.log" >&2; exit 1; }
        sleep 1
    done
}
serve server "$folder/disk.raw" work 5001 moto-api/
serve server - answers 5002 moto-api/
serve oracle - oracle 5003 test/charged
