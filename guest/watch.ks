# By the application, before the scripts of the certification, because one of them can fail.
#
# The serial port loses a letter now and then, so what the application waits for is said three times. And it
# is always written aside, because whoever writes in it would wait forever if it stopped.
%pre
for time in 1 2 3; do echo "installation: begun"; done > /dev/ttyS0 2> /dev/null &
# It says how it goes, and turns the machine off if the installer ends without doing it. With a mistake
# in the answers, it would wait forever for someone to look at its screen. How many packages are done and
# what has failed are only in that screen. When a script fails and that has to end the installation, it asks
# for a key there, even though it has been told that nobody is.
cat > /tmp/watch.sh << 'END'
screen() { tmux capture-pane -p -t anaconda:1 2> /dev/null | grep -v "^ *$"; }
tail -n +1 -F /tmp/anaconda.log > /dev/ttyS0 2> /dev/null &
while sleep 2; do screen | tail -n 1; done > /dev/ttyS0 &
while [ -d "/proc/$1" ]; do
  sleep 2
  ! grep -q "Input is required by" /tmp/anaconda.log || tmux send-keys -t anaconda:1 Enter
done
sleep 60
{ screen; for time in 1 2 3; do echo "installation: failed"; done; } > /dev/ttyS0 &
sleep 5
poweroff -f
END
systemd-run --no-block /bin/sh /tmp/watch.sh "$PPID"
%end

