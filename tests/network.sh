#!/usr/bin/env bash
# Run only under unshare -n on the disposable Linux CI runner.
set -euo pipefail
[[ "$(readlink /proc/self/ns/net)" != "$(readlink /proc/1/ns/net)" ]]
work=$(mktemp -d)
trap 'if [[ -n ${pid:-} ]]; then kill "$pid" || true; fi; rm -rf "$work"' EXIT
ip link set lo up
ip link add wan type dummy
ip link set wan up
ip addr add 192.0.2.2/24 dev wan
ip -6 addr add 2001:db8:1::2/64 dev wan nodad
ip route add default via 192.0.2.1
ip -6 route add default via 2001:db8:1::1
ip neigh add 192.0.2.1 lladdr 02:00:00:00:00:01 dev wan
ip -6 neigh add 2001:db8:1::1 lladdr 02:00:00:00:00:01 dev wan
for mode in rule global direct; do
  cat > "$work/config.yaml" <<YAML
mode: $mode
ipv6: false
dns:
  enable: true
  ipv6: false
  enhanced-mode: fake-ip
  nameserver: [192.0.2.53]
tun:
  enable: true
  device: testtun
  auto-route: true
  auto-detect-interface: true
  strict-route: true
  dns-hijack: [any:53, tcp://any:53]
rules: ['MATCH,REJECT']
YAML
  mihomo -d "$work" >"$work/log" 2>&1 &
  pid=$!
  sleep 2
  ip link show testtun || { cat "$work/log"; exit 1; }
  echo "Testing $mode"
  python3 - <<'PY'
import socket, struct
# Only a locally intercepted question can receive a response on this dummy link.
q = bytes.fromhex("432101000001000000000000") + b"\x05probe\x07example\x00\x00\x01\x00\x01"
for kind in [socket.SOCK_DGRAM, socket.SOCK_STREAM]:
    with socket.socket(socket.AF_INET, kind) as s:
        s.settimeout(4)
        s.connect(("203.0.113.53", 53))
        if kind == socket.SOCK_STREAM:
            s.sendall(struct.pack("!H", len(q)) + q)
            length = struct.unpack("!H", s.recv(2, socket.MSG_WAITALL))[0]
            reply = s.recv(length, socket.MSG_WAITALL)
        else:
            s.send(q)
            reply = s.recv(2048)
        assert reply[:2] == q[:2] and reply[6:8] == b"\x00\x01" and reply[-4:-2] == b"\xc6\x12", reply
PY
  route=$(ip -6 route get 2001:db8:2::1 2>&1 || true)
  echo "$mode IPv6 route: $route"
  if [[ "$route" == *"dev wan"* ]]; then echo "::error::IPv6 bypass in $mode"; exit 1; fi
  kill -KILL "$pid"
  wait "$pid" || true
  pid=
  ip route get 203.0.113.53 | grep 'dev wan'
done
