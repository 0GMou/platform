lang en_US.UTF-8
keyboard us
timezone UTC --utc
rootpw --lock
# The exercises are written for a system that lets everything in.
firewall --disabled
zerombr
clearpart --all --initlabel
autopart --type=lvm
# The application turns it off instead.
reboot

%packages
@^minimal-environment
%end

%post --nochroot
# What the exercises could install without a network nor a subscription.
ls /run/install/repo > /mnt/sysroot/root/disc.txt
%end
