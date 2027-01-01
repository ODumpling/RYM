#!/bin/bash
# Takes the network away from a virtual machine with macOS, and writes down which process still tries.
# Run it inside that machine. ssh and its own address stay. It needs sudo, and ends with a restart too.
#
#   scripts/no-network.sh on
#   scripts/no-network.sh off    gives it back, and prints what RYM tried
set -euo pipefail
logs=/tmp/no-network
case "${1:-}" in
on | off) sysctl -n kern.hv_vmm_present | grep -q 1 || { echo "only for a virtual machine" >&2; exit 1; } ;;
esac

case "${1:-}" in
on)
    mkdir -p "$logs"
    sudo ifconfig pflog0 create 2>/dev/null || true
    # What the filter stops, and what goes from one process of this machine to another.
    sudo sh -c "cd '$logs' && { nohup tcpdump -l -n -tttt -k NP -i pflog0 >blocked 2>blocked.errors & echo \$! >blocked.pid
        nohup tcpdump -l -n -tttt -k NP -i pktap,lo0 >loopback 2>loopback.errors & echo \$! >loopback.pid; }"
    sleep 1
    sudo pfctl -q -E -f - 2>/dev/null <<'RULES'
set skip on lo0
pass quick proto tcp from any to any port 22 no state
pass quick proto tcp from any port 22 to any no state
pass quick proto udp from any port { 67, 68 } to any no state
block drop log (all, user) all
RULES
    if curl --silent --max-time 2 http://1.1.1.1 >/dev/null; then
        echo "the network is still there" >&2
        exit 1
    fi
    # Proves that an attempt is seen.
    sleep 1
    grep -q '(proc curl:' "$logs/blocked" || { echo "an attempt was not seen" >&2; exit 1; }
    echo "no network since $(date +%T)"
    ;;
off)
    sleep 1
    missing=
    for kind in blocked loopback; do
        pid=$(cat "$logs/$kind.pid" 2>/dev/null || true)
        rm -f "$logs/$kind.pid"  # so that a later "off" does not end another process
        if [ -n "$pid" ] && ps -o comm= -p "$pid" | grep -qE '(^|/)tcpdump$'; then
            sudo kill "$pid" 2>/dev/null || true
        else
            missing+=" $kind"
        fi
    done
    sudo pfctl -q -d 2>/dev/null || true
    sudo pfctl -q -f /etc/pf.conf 2>/dev/null || true
    if ! rules=$(sudo pfctl -s rules 2>/dev/null) || grep -q 'block drop log' <<<"$rules"; then
        echo "the network may still be blocked" >&2
        exit 1
    fi
    [ -z "$missing" ] || { echo "nobody watched to the end:$missing" >&2; exit 1; }
    for kind in blocked loopback; do
        echo "$kind: $(wc -l <"$logs/$kind") packets, of these from or to RYM and its pages:" \
            "$(grep -ciE 'proc [^)]*(rym|webkit)' "$logs/$kind" || true)"
    done
    # A name is looked up by macOS, not by RYM.
    echo "looked up, by anybody: $(grep -ohE '(A|AAAA|Type65)\? [^ ]+' "$logs/blocked" | awk '{print $2}' |
        sort -u | tr '\n' ' ')"
    ;;
*)
    sed -n '2,8p' "$0" >&2
    exit 2
    ;;
esac
