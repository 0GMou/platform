
# From here on, by the application.
cmdline
# The disc, where the installer has it. With "cdrom" it asks its own service for the discs while that one is
# preparing the disk, and now and then both wait for each other forever.
url --url=file:///run/install/repo
eula --agreed
firstboot --disable
poweroff

%packages
cloud-init
cloud-utils-growpart
openssh-server
python3
%end

%post --erroronfail
set -e
systemctl enable sshd.service cloud-init-local.service cloud-init.target cloud-config.service cloud-final.service
# The system also writes in its serial port while it starts, and listens to it if it cannot.
grubby --update-kernel=ALL --args="console=tty0 console=ttyS0,115200"
# Each machine makes its own.
cloud-init clean --logs --machine-id
rm -f /etc/ssh/ssh_host_* /etc/NetworkManager/system-connections/*
# It also stays in the disk, where the application looks for it if it does not arrive. What is deleted is
# still there.
printf 'installation: said\r\ninstallation: done\r\n' > /root/said
sync
rm /root/said
sync
for time in 1 2 3; do echo "installation: done"; done > /dev/ttyS0 2> /dev/null &
sleep 2
%end

%onerror
sleep 5
for time in 1 2 3; do echo "installation: failed"; done > /dev/ttyS0 2> /dev/null &
sleep 2
poweroff -f
%end
