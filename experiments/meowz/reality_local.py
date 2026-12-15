"""Loopback-only Reality/Vision interoperability. No TUN or external targets."""
import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import socketserver
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "meow"))
from routes import Marker, api, connection, port, running, serve
from voice import Datagram, HOST, datagram

# Public test vector from MeowZ crates/meowz/tests/vless_reality_mimic_runtime.rs
UUID = "11111111-1111-4111-8111-111111111111"
SID = "0123abcd00000000"
FLOW = "xtls-rprx-vision"


def start(binary, home, **config):
    home.mkdir(parents=True)
    ctrl, mixed = port(), port()
    path = home / "config.yaml"
    config.update({"external-controller": f"{HOST}:{ctrl}", "mixed-port": mixed,
                   "mode": "rule", "ipv6": False, "allow-lan": False,
                   "dns": {"enable": False}, "tun": {"enable": False}})
    path.write_text(json.dumps(config))
    return running(binary, home, path, ctrl, mixed), ctrl, mixed


class Observed:
    def handle(self):
        self.server.hits += 1
        super().handle()


class TCP(Observed, Marker):
    pass


class UDP(Observed, Datagram):
    pass


def test(tmp, binary, server, tcp, udp, errors):
    inbound = port()
    node = {"name": "sample", "type": "vless", "server": HOST, "port": inbound,
            "uuid": UUID, "flow": FLOW, "tls": True, "udp": True,
            "servername": "localhost", "client-fingerprint": "chrome",
            "reality-opts": {"public-key": "EyxEK-AQ-9V-cmAzKKp25x_MwVA6riGTJ9FNnJmT9HI",
                             "short-id": SID}}
    listener = {"type": "vless", "name": "vision-in", "listen": HOST, "port": inbound,
                "users": [{"username": "fixture", "uuid": UUID, "flow": FLOW}],
                "reality-config": {"dest": f"{HOST}:{port()}", "server-names": ["localhost"],
                                   "short-id": [SID], "mimic": {"mode": "off"},
                                   "private-key": "QkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkI"}}
    client, ctrl, mixed = start(binary, tmp / "client", proxies=[node], rules=["MATCH,sample"])
    with client:
        for phase in ("first", "restart"):
            remote, _, _ = start(server, tmp / phase, listeners=[listener],
                                 rules=["IP-CIDR,127.0.0.1/32,DIRECT,no-resolve", "MATCH,REJECT"])
            with remote:
                for net, probe, target in (("tcp", connection, tcp), ("udp", datagram, udp)):
                    with probe(mixed, target.server_address[1]) as (label, source):
                        flows = api(ctrl, "/connections")["connections"] or []
                        matches = [f for f in flows if f["metadata"]["network"].lower() == net
                                   and int(f["metadata"]["sourcePort"]) == source]
                        print(tmp.name, phase, net, "echo", label == "DIRECT", [f["chains"] for f in matches])
                        if label != "DIRECT" or len(matches) != 1 or "sample" not in matches[0]["chains"]:
                            errors.append((tmp.name, phase, net, "missing echo or proxy chain"))
            for probe, target in ((connection, tcp), (datagram, udp)):
                before = target.hits
                try:
                    with probe(mixed, target.server_address[1]) as (reply, _):
                        if reply:
                            raise RuntimeError("unexpected reply with server stopped")
                except RuntimeError as exc:
                    if str(exc) != "local CONNECT failed":
                        raise
                except (OSError, EOFError):
                    pass
                if target.hits != before:
                    raise RuntimeError("target contacted with server stopped")
            api(ctrl)
            print(tmp.name, phase, "outage: no TCP or UDP delivery")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("mihomo", "official", "patched"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as root, ExitStack() as stack:
        tcp = serve(stack, socketserver.ThreadingTCPServer, TCP, "DIRECT")
        udp = serve(stack, socketserver.UDPServer, UDP, "DIRECT")
        tcp.hits = udp.hits = 0
        errors = []
        for name, binary in vars(args).items():
            try:
                test(Path(root) / name, binary.resolve(), args.patched.resolve(), tcp, udp, errors)
            except Exception as exc:
                errors.append((name, repr(exc)))
        if errors:
            raise SystemExit(str(errors))
