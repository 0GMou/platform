# Leaves the start of a machine in sight in its serial port: the menu, with time to stop it, and what
# the system says. A system that starts in another way stays as it is.
set -e
line='console=ttyS0,115200'
if command -v grubby > /dev/null; then
    grubby --update-kernel=ALL --remove-args='rhgb quiet' --args="$line"
fi
# A firmware that also reads this port takes some of the keys away from the menu, so the menu asks it for
# all of them. It is known by the port in the list of what the firmware reads.
keys=serial
if LC_ALL=C grep -qaP '\x03\x0e\x13\x00' /sys/firmware/efi/efivars/ConIn-* 2> /dev/null; then
    keys=console
fi
menu() {
    cat << END
GRUB_TIMEOUT=10
GRUB_TIMEOUT_STYLE=menu
GRUB_RECORDFAIL_TIMEOUT=10
GRUB_TERMINAL=
GRUB_TERMINAL_INPUT=$keys
GRUB_TERMINAL_OUTPUT=serial
GRUB_SERIAL_COMMAND='serial --unit=0 --speed=115200'
END
}
if command -v update-grub > /dev/null; then
    mkdir -p /etc/default/grub.d
    {
        menu
        echo "GRUB_CMDLINE_LINUX=\"\$GRUB_CMDLINE_LINUX $line\""
    } > /etc/default/grub.d/zz-console.cfg
    update-grub
elif command -v grub2-mkconfig > /dev/null; then
    menu >> /etc/default/grub
    # Without this, a start that ends well hides the menu of the next one.
    grub2-editenv - unset menu_auto_hide || true
    grub2-mkconfig -o /boot/grub2/grub.cfg
fi
sync
