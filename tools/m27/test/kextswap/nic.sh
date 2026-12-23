#!/bin/bash
# nic.sh KEXT: after a swap (WARM_PORT, WARM_KEY as swap.sh sets them): does this network driver of standing.txt get an address and carry traffic? Exit 0 = yes
n=$(grep -v '^#' "$(dirname "$0")/standing.txt" | grep -n "^$1 " | cut -d: -f1); mac=$(printf '52:54:00:12:35:%02x' "$n") net=10.0.$((20 + n))
r=$(ssh -q -i "$WARM_KEY" -p "$WARM_PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null ada@127.0.0.1 "bash -s $1 $mac $net" <<'G'
i=$(for i in $(ifconfig -l); do ifconfig $i | grep -q "ether $2" && echo $i; done | tail -1); [ -n "$i" ] || { echo "$1: NO INTERFACE"; exit; }
sudo ipconfig set $i DHCP; for q in $(seq 60); do a=$(ipconfig getifaddr $i) && break; sleep 0.25; done
echo "$1: $i, address ${a:-NONE} after $((q / 4)) s"; [ -z "$a" ] || ping -c 300 -i 0.01 -s 1400 -S $a $3.2 | tail -2
sudo dmesg | grep -a -o "$1: .*" | tail -4
G
); echo "$r"; grep -q ' 0.0% packet loss' <<< "$r" && echo "$1: TRAFFIC OK" || { echo "$1: NO TRAFFIC"; exit 1; }
