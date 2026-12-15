"""Loopback TCP and SOCKS5 UDP comparison of the two Discord Voice rules."""
import argparse
from contextlib import contextmanager, ExitStack
from itertools import product
import json
from pathlib import Path
import shutil
import socket
import socketserver
import struct
import tempfile
import time
from urllib.parse import quote

from compare import export, run
from decisions import lists, Resolver
from routes import api, connection, Marker, port, running, serve, write_config

HOST = "127.0.0.1"
PORTS = (19199, 19200, 19500, 19501, 49999, 50000, 50100, 50101)
MAIN = "Зарубежные сайты"
UDP = b"\0\0\0\1"
IP = socket.inet_aton(HOST)


class Datagram(socketserver.BaseRequestHandler):
    def handle(self):
        data, sock = self.request
        if self.server.label == "DIRECT":
            if data == b"check":
                sock.sendto(b"DIRECT", self.client_address)
        elif data[:8] == UDP + IP and data[10:] == b"check":
            sock.sendto(data[:10] + self.server.label.encode(), self.client_address)


class Socks(socketserver.StreamRequestHandler):
    """Terminate requests here. No outbound socket is opened."""
    def handle(self):
        self.connection.settimeout(4)
        hello = self.rfile.read(2)
        if len(hello) != 2 or hello[0] != 5 or 0 not in self.rfile.read(hello[1]):
            return
        self.wfile.write(b"\5\0")
        request = self.rfile.read(10)
        if len(request) != 10 or request[3] != 1:
            return
        self.wfile.write(b"\5\0\0\1" + IP + struct.pack("!H", self.server.relay))
        if request[1] == 3:
            self.rfile.read(1)
        elif request[1] == 1 and request[4:8] == IP:
            if self.rfile.readline() == b"check\n":
                self.wfile.write(self.server.label.encode() + b"\n")
                self.rfile.read(1)


@contextmanager
def datagram(mixed, target, *, expose_socket=False):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client, \
            socket.create_connection((HOST, mixed), timeout=3) as control:
        client.bind((HOST, 0))
        client.settimeout(2)
        source = client.getsockname()[1]
        with control.makefile("rb") as stream:
            control.sendall(b"\5\1\0")
            if stream.read(2) != b"\5\0":
                raise RuntimeError("SOCKS negotiation failed")
            control.sendall(b"\5\3\0\1" + IP + struct.pack("!H", source))
            reply = stream.read(10)
            if reply[:4] != b"\5\0\0\1" or reply[4:8] not in (IP, bytes(4)):
                raise RuntimeError(f"UDP ASSOCIATE failed: {reply!r}")
            client.connect((HOST, int.from_bytes(reply[8:], "big")))
            header = UDP + IP + struct.pack("!H", target)
            client.send(header + b"check")
            packet = client.recv(256)
            if not packet.startswith(header):
                raise RuntimeError(f"unexpected UDP header {packet!r}")
            if expose_socket:
                yield client, source, header
            else:
                yield packet[10:].decode(), source


def observe(controller, mixed, network, target, dns, expected):
    dns.queries.clear()
    tunnel = datagram if network == "udp" else connection
    with tunnel(mixed, target) as (label, source):
        if label != expected:
            raise RuntimeError(f"wrong exit {label}, expected {expected}")
        entries = api(controller, "/connections")["connections"] or []
        matches = [c for c in entries
                  if str(c["metadata"]["sourcePort"]) == str(source)
                  and c["metadata"]["network"].lower() == network
                  and str(c["metadata"]["destinationPort"]) == str(target)]
        if len(matches) != 1:
            raise RuntimeError(f"exit={label} dns={dns.queries} trace matches={len(matches)} "
                               f"visible {network}={sum(c['metadata']['network'].lower() == network for c in entries)}")
        entry = matches[0]
        return label, entry["rule"], entry["rulePayload"], entry["chains"], list(dns.queries)


def udp_lifecycle(controller, mixed):
    def flows():
        return [c for c in api(controller, "/connections")["connections"] or []
                if c["metadata"]["network"].lower() == "udp"]

    def wait_empty():
        deadline = time.monotonic() + 2
        while flows():
            if time.monotonic() >= deadline:
                raise RuntimeError("UDP session retained after close")
            time.sleep(0.01)

    wait_empty()
    for i in range(16):
        with datagram(mixed, 19199, expose_socket=True) as (client, source, header):
            first, = flows()
            if int(first["metadata"]["sourcePort"]) != source:
                raise RuntimeError("wrong UDP source")
            client.send(header + b"check")
            if client.recv(256) != header + b"sample":
                raise RuntimeError("wrong UDP exit on reuse")
            again, = flows()
            if (first["id"] != again["id"] or again["upload"] != 10
                    or again["download"] != 12):
                raise RuntimeError("unexpected UDP reuse or byte counters")
            if i % 2:
                api(controller, "/connections/" + again["id"], method="DELETE")
                wait_empty()
        wait_empty()
    print("UDP lifecycle: 16 sessions released")


def matrix(binary, home, cfg, ports, dns, inside, lifecycle=False):
    controller, mixed = port(), port()
    while mixed == controller:
        mixed = port()
    for name, spec in cfg["rule-providers"].items():
        spec["path"] = f"./{name}.{spec['format']}"
    if inside:
        shutil.copyfile(home / "inside.mrs", home / "discord_voiceips.mrs")
    path = write_config(home, cfg, ports, controller, mixed, ["second", "sample"])
    local = json.loads(path.read_text())
    for node in local["proxies"]:
        node.update(type="socks5", udp=True)
    local["dns"] = {"enable": True, "ipv6": False,
                    "nameserver": [f"{HOST}:{dns.server_address[1]}"]}
    path.write_text(json.dumps(local, ensure_ascii=False))
    rows = {}
    with running(binary, home, path, controller, mixed):
        api(controller, "/proxies/" + quote(MAIN), {"name": "sample"})
        if lifecycle:
            udp_lifecycle(controller, mixed)
        for choice in (MAIN, "DIRECT"):
            api(controller, "/proxies/Discord", {"name": choice})
            for stage in ("initial", "reload"):
                if stage == "reload":
                    api(controller, "/configs?force=true", {"path": str(path)})
                groups = api(controller)
                if groups[MAIN]["now"] != "sample" or groups["Discord"]["now"] != choice:
                    raise RuntimeError("lost selector")
                for net, target in product(("udp", "tcp"), PORTS):
                    key = (choice, stage, net, target)
                    voice = net == "udp" and (19200 <= target <= 19500 or
                                              (inside and 50000 <= target <= 50100))
                    chain = ["sample", MAIN]
                    if voice:
                        chain = (chain if choice == MAIN else ["DIRECT"]) + ["Discord"]
                    try:
                        row = observe(controller, mixed, net, target, dns, chain[0])
                        print(home.name, home.parent.name, key, row, flush=True)
                        if (row[0] != chain[0] or row[3] != chain or row[4] or
                                row[1].lower() != ("and" if voice else "match")):
                            print("WRONG", key, chain, row)
                            row = None
                    except (ValueError, KeyError, RuntimeError, OSError) as exc:
                        print("ERROR", home.name, key, exc, flush=True)
                        row = None
                    rows[key] = row
    return rows


def main(tmp, cores, stack, lifecycle=False):
    configs = export(tmp)
    data = tmp / "data"
    lists(data, json.loads((configs / "clash-smart-ru.json").read_text())["rule-providers"],
          cores["mihomo"])
    (data / "voice.yaml").write_text("payload:\n  - '127.0.0.1/32'\n")
    result = run(data, cores["mihomo"], "convert-ruleset", "ipcidr", "yaml",
                 "voice.yaml", "inside.mrs")
    if result.returncode:
        raise RuntimeError(result.stdout)
    for target in PORTS:
        serve(stack, socketserver.UDPServer, Datagram, "DIRECT", target)
        serve(stack, socketserver.ThreadingTCPServer, Marker, "DIRECT", target)
    dns = serve(stack, socketserver.UDPServer, Resolver, "dns")
    dns.changed = False
    dns.queries = []
    ports = {}
    for label in ("sample", "second"):
        udp = serve(stack, socketserver.UDPServer, Datagram, label)
        tcp = serve(stack, socketserver.ThreadingTCPServer, Socks, label)
        tcp.relay = udp.server_address[1]
        ports[label] = tcp.server_address[1]
    failures = 0
    for preset, inside in (("smart-ru", False), ("smart-ru", True), ("smart-ru-lite", False)):
        case = preset + ("-inside" if inside else "-outside")
        rows = {}
        for core, binary in cores.items():
            home = tmp / case / core
            shutil.copytree(data, home)
            prefix = "adapted-" if core == "meow" else ""
            cfg = json.loads((configs / f"{prefix}clash-{preset}.json").read_text())
            rows[core] = matrix(binary, home, cfg, ports, dns, inside,
                                lifecycle and core == "meow")
        errors = sum(not row or row != rows["meow"][key] for key, row in rows["mihomo"].items())
        print(case, len(rows["mihomo"]), "pairs, errors", errors)
        failures += errors
    return int(bool(failures))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mihomo", type=Path)
    parser.add_argument("meow", type=Path)
    parser.add_argument("--udp-lifecycle", action="store_true", help="check candidate UDP reuse, counters and cleanup")
    args = parser.parse_args()
    cores = {k: getattr(args, k).resolve(strict=True) for k in ("mihomo", "meow")}
    with tempfile.TemporaryDirectory(prefix="voice-") as directory, ExitStack() as stack:
        raise SystemExit(main(Path(directory).resolve(), cores, stack, args.udp_lifecycle))
