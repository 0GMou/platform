# A server of Proxmox VE with its own packages, for the tests. It is not a way to have one for real use.
FROM debian:trixie
ENV DEBIAN_FRONTEND=noninteractive
ADD https://enterprise.proxmox.com/debian/proxmox-archive-keyring-trixie.gpg /usr/share/keyrings/proxmox.gpg
RUN chmod 644 /usr/share/keyrings/proxmox.gpg \
 && printf 'Types: deb\nURIs: http://download.proxmox.com/debian/pve\nSuites: trixie\nComponents: pve-no-subscription\nSigned-By: /usr/share/keyrings/proxmox.gpg\n' \
    > /etc/apt/sources.list.d/proxmox.sources \
 && apt-get update \
 && apt-get install --yes --no-install-recommends ca-certificates \
 && apt-get install --yes --no-install-recommends systemd systemd-sysv dbus iproute2 \
 # Some of its parts want to talk with a system that is not on yet. It configures them when it starts.
 && (apt-get install --yes --no-install-recommends pve-manager qemu-server ifupdown2 nftables pve-edk2-firmware-ovmf || true) \
 && dpkg --configure -a \
 && dpkg -s pve-manager | grep -q '^Status: install ok installed'
STOPSIGNAL SIGRTMIN+3
CMD ["/sbin/init"]
