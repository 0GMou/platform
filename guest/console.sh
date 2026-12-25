# Leaves the start of a machine in sight in its serial port: the menu, with time to stop it, and what
# the system says. A system that starts in another way stays as it is.
set -e
line='console=ttyS0,115200'
if command -v grubby > /dev/null; then
    grubby --update-kernel=ALL --remove-args='rhgb quiet' --args="$line"
fi
menu() {
    cat << 'END'
GRUB_TIMEOUT=10
GRUB_TIMEOUT_STYLE=menu
GRUB_RECORDFAIL_TIMEOUT=10
GRUB_TERMINAL=serial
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
