
# From here on, by the application.
cmdline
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
# It says how it goes, and turns the machine off if the installer ends without doing it. With a mistake
# in the answers, it would wait forever for someone to look at its screen. How many packages are done and
# what has failed are only in that screen.
cat > /tmp/watch.sh << 'END'
tail -n +1 -F /tmp/anaconda.log > /dev/ttyS0 2> /dev/null &
screen() { tmux capture-pane -p -t anaconda:1 2> /dev/null | grep -v "^ *$"; }
while [ -d "/proc/$1" ]; do
    sleep 2
    screen | grep "^Installing " | tail -n 1 > /dev/ttyS0
done
sleep 60
screen > /dev/ttyS0
echo "installation: failed" > /dev/ttyS0
poweroff -f
END
systemd-run --no-block /bin/sh /tmp/watch.sh "$PPID"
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
sleep 5
echo "installation: failed" > /dev/ttyS0
poweroff -f
%end
