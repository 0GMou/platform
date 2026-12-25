
# From here on, by the application.
cmdline --non-interactive
cdrom
eula --agreed
firstboot --disable
poweroff

%packages
cloud-init
cloud-utils-growpart
openssh-server
python3
%end

%pre
echo "installation: begun" > /dev/ttyS0
%end

%post --erroronfail
set -e
systemctl enable sshd.service cloud-init-local.service cloud-init.target cloud-config.service cloud-final.service
# The system also writes in its serial port while it starts, and listens to it if it cannot.
grubby --update-kernel=ALL --args="console=tty0 console=ttyS0,115200"
# Each machine makes its own.
cloud-init clean --logs --machine-id
rm -f /etc/ssh/ssh_host_* /etc/NetworkManager/system-connections/*
sync
echo "installation: done" > /dev/ttyS0
%end

%onerror
{
    tail -n 30 /tmp/anaconda.log
    echo "installation: failed"
} > /dev/ttyS0
poweroff -f
%end
