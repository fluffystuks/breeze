"""P0 assistant for an isolated Apple Virtualization macOS guest only."""
import argparse
import csv
import json
import os
from pathlib import Path
import subprocess
import sys
import time
from urllib.parse import quote

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "meow"))
from benchmark import Usage
from routes import api

PORT = 19090


def guard():
    if (sys.platform != "darwin" or os.getenv("P0_GUEST") != "disposable"
            or not subprocess.check_output(["sysctl", "-n", "hw.model"],
                                           text=True).strip().startswith("VirtualMac")):
        raise SystemExit("Requires a disposable VirtualMac guest and P0_GUEST=disposable")


def snapshot(folder):
    folder.mkdir(mode=0o700)
    for name, command in (("if", "ifconfig -a"), ("routes", "netstat -rn"),
                          ("dns", "scutil --dns"), ("network", "scutil --nwi")):
        (folder / name).write_bytes(subprocess.check_output(command.split(), timeout=10))
    services = subprocess.check_output(["networksetup", "-listallnetworkservices"],
                                       text=True, timeout=10).splitlines()[1:]
    settings = {}
    for service in services:
        settings[service] = subprocess.check_output(
            ["networksetup", "-getdnsservers", service.lstrip("*")], text=True, timeout=10)
    (folder / "services.json").write_text(json.dumps(settings, indent=2, sort_keys=True))


def configure(home, node):
    cfg = json.loads((home / "config.yaml").read_text())
    if cfg["secret"] or cfg["external-controller"] != f"127.0.0.1:{PORT}":
        raise ValueError("use only lab.py fixtures")
    if (node["type"] != "vless"
            or ("reality-opts" in node and (node.get("tls") is not True
                or not node["reality-opts"].get("public-key")))
            or node.get("skip-cert-verify") or not node.get("uuid")):
        raise ValueError("expected an authorized VLESS test node with valid Reality settings")
    cfg["proxies"] = [dict(node, name=p["name"]) for p in cfg["proxies"]]
    with (home / "trial.yaml").open("x") as file:
        json.dump(cfg, file, ensure_ascii=False)


def select(home):
    selector = (home / "selector").read_text()
    api(PORT, "/proxies/" + quote(selector, safe=""), {"name": "sample"})
    if api(PORT)[selector]["now"] != "sample":
        raise RuntimeError("selector mismatch")


def measure(pid, output, seconds):
    usage = Usage(pid)
    with output.open("x", newline="") as file:
        rows = csv.writer(file)
        rows.writerow("epoch footprint_MiB rss_MiB peak_MiB cpu_ms".split())
        for _ in range(seconds):
            rows.writerow([time.time(), *usage.read()])
            file.flush()
            time.sleep(1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    commands.add_parser("snapshot").add_argument("folder", type=Path)
    commands.add_parser("configure", help="read test node JSON from stdin")
    commands.add_parser("select")
    commands.add_parser("reload")
    commands.add_parser("connections")
    measure_args = commands.add_parser("measure")
    measure_args.add_argument("pid", type=int)
    measure_args.add_argument("output", type=Path)
    measure_args.add_argument("seconds", type=int)
    args = parser.parse_args()
    guard()
    os.umask(0o077)
    home = Path.cwd()
    if args.action == "snapshot":
        snapshot(args.folder)
    elif args.action == "configure":
        configure(home, json.load(sys.stdin))
    elif args.action == "measure":
        measure(args.pid, args.output, args.seconds)
    elif args.action == "connections":
        print(json.dumps(api(PORT, "/connections"), ensure_ascii=False))
    elif args.action == "select":
        select(home)
    elif args.action == "reload":
        api(PORT, "/configs?force=true", {"path": str(home / "trial.yaml")})
        if api(PORT)[(home / "selector").read_text()]["now"] != "sample":
            raise RuntimeError("selection lost on reload")
