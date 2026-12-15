"""Darwin loopback only. Measure retained footprint with 48 SOCKS associations."""
import argparse
from contextlib import ExitStack
import csv
import json
from pathlib import Path
import shutil
import socketserver
import sys
import tempfile
import time
from urllib.parse import quote

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "meow"))
from benchmark import GO, Usage, export, lists, profile
from routes import api, port, running, serve, write_config
from voice import Datagram, Socks, MAIN, datagram


def trial(home, configs, core, binary, ports, out, rep):
    cfg, names = profile(configs, "smart-ru", core, 100, 0)
    controller, mixed = port(), port()
    while mixed == controller:
        mixed = port()
    endpoints = dict.fromkeys(names, ports["second"])
    endpoints["sample"] = ports["sample"]
    path = write_config(home, cfg, endpoints, controller, mixed, names)
    local = json.loads(path.read_text())
    for node in local["proxies"]:
        node.update(type="socks5", udp=True)
    local["dns"] = {"enable": True, "nameserver": ["127.0.0.1:1"]}
    path.write_text(json.dumps(local, ensure_ascii=False))
    with running(binary, home, path, controller, mixed,
                 extra_env=GO if core == "mihomo" else {}) as proc:
        api(controller, "/proxies/" + quote(MAIN), {"name": "sample"})
        usage = Usage(proc.pid)

        def sample(cycle, phase):
            time.sleep(.5)
            mem = usage.read()
            flows = api(controller, "/connections")["connections"] or []
            count = sum(f["metadata"]["network"].lower() == "udp" for f in flows)
            out.writerow([rep, core, cycle, phase, count, *(round(x, 3) for x in mem)])
            if core == "patched" and count != (48 if phase == "open" else 0):
                raise RuntimeError(f"{phase}: {count} UDP records")

        sample(0, "idle")
        for cycle in range(1, 4):
            with ExitStack() as active:
                for _ in range(48):
                    label, _ = active.enter_context(datagram(mixed, 19199))
                    if label != "sample":
                        raise RuntimeError(f"unexpected exit {label}")
                sample(cycle, "open")
            sample(cycle, "closed")


def main(args, tmp, stack):
    configs = export(tmp)
    data = tmp / "data"
    lists(data, json.loads((configs / "clash-smart-ru.json").read_text())["rule-providers"],
          args.mihomo.resolve())
    ports = {}
    for label in ("sample", "second"):
        udp = serve(stack, socketserver.UDPServer, Datagram, label)
        tcp = serve(stack, socketserver.ThreadingTCPServer, Socks, label)
        tcp.relay = udp.server_address[1]
        ports[label] = tcp.server_address[1]
    with args.output.open("x", newline="") as file:
        out = csv.writer(file, lineterminator="\n")
        out.writerow("run core cycle phase records footprint rss peak cpu_ms".split())
        order = ["mihomo", "official", "patched"]
        for rep in range(1, 4):
            for core in order:
                home = tmp / f"{core}-{rep}"
                shutil.copytree(data, home)
                trial(home, configs, core, getattr(args, core).resolve(), ports, out, rep)
                file.flush()
            order.append(order.pop(0))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("mihomo", "official", "patched", "output"):
        parser.add_argument(arg, type=Path)
    with tempfile.TemporaryDirectory() as root, ExitStack() as stack:
        main(parser.parse_args(), Path(root), stack)
