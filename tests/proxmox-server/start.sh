#!/bin/sh
# Starts a server of Proxmox VE in a container of Docker, prepares it as a learner would, and says the
# variables that the tests need. It needs KVM.
set -eu
here=$(dirname "$0")
docker build --quiet --tag proxmox-server "$here" >&2
docker rm --force proxmox-server > /dev/null 2>&1 || true
# Everything that talks to the server takes some shared memory, and Docker gives very little.
docker run --detach --name proxmox-server --hostname pve --privileged --cgroupns=host --shm-size 1g \
    --volume /sys/fs/cgroup:/sys/fs/cgroup:rw --volume /lib/modules:/lib/modules:ro \
    --tmpfs /run --tmpfs /run/lock --tmpfs /tmp:exec --env container=docker proxmox-server >&2

tries=0
until docker exec proxmox-server pvesh get /version > /dev/null 2>&1; do
    tries=$((tries + 1))
    [ "$tries" -lt 60 ] || { docker exec proxmox-server journalctl --no-pager >&2; exit 1; }
    sleep 2
done
# In another computer the application gives this text with the names already in place.
said=$(sed 's/@action@/prepare/; s/@name@/learning-platform/' "$here/../../guest/proxmox.sh" |
    docker exec --interactive proxmox-server bash)
echo "$said" | grep -v Secret >&2
value() {
    echo "$said" | sed -n "s/^$1: *//p"
}
echo "PROXMOX_ADDRESS=$(value Address)"
echo "PROXMOX_TOKEN=$(value Token)"
echo "PROXMOX_KEY=$(value Secret)"
