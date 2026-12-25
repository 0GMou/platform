# Whoever has entered by a card receives its answers by the same one, also when the machine has no way to
# the internet. The system can forget it when the learner changes its networks. The addresses are written as
# they are, without marks between their numbers, because the cloud changes them for the real ones.
while :; do
    card=$(ip -4 -o address show | awk 'index($4, "192.0.2.1/") == 1 { print $2 }')
    if [ -n "$card" ]; then
        ip rule show | grep -q 'from 192.0.2.1 lookup 1000' || ip rule add from 192.0.2.1 table 1000 priority 1000
        ip route replace default via 192.0.2.2 dev "$card" table 1000
    fi
    sleep 2
done
