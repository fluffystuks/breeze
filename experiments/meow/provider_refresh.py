"""Refresh a synthetic base64 file without replacing the routing table."""
import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import shutil
import socketserver
import tempfile
import threading
from urllib.parse import quote

from compare import export, prepare
from failures import Witness
from routes import AUTO, ApiError, api, exit_marker, marked_stream, port, running, serve, write_config, write_subscription


def check(home, binary, cfg, ports, servers, custom):
    controller, mixed = port(), port()
    while mixed == controller:
        mixed = port()
    selector = cfg["proxy-groups"][0]["name"]
    if custom:
        cfg["rules"].insert(0, "IP-CIDR,127.0.0.1/32,PROXY,no-resolve")
    names = ["second", "sample"]
    path = write_config(home, cfg, ports, controller, mixed, names)
    original = path.read_bytes()
    target = ports["third"]
    result = []
    with running(binary, home, path, controller, mixed):
        api(controller, "/proxies/" + quote(selector), {"name": "sample"})
        for stage in ("replace-other", "corrupt", "move", "remove"):
            endpoints = dict(ports)
            if stage == "replace-other":
                names = ["third", "sample"]
            if stage == "move":
                endpoints["sample"] = ports["second"]
            if stage == "remove":
                names = ["third", "second"]
            # The old endpoint must remain reachable on the already open stream.
            before = "second" if stage == "remove" else "sample"
            server = servers[before]
            resume = threading.Event()
            server.hold = resume
            try:
                with marked_stream(mixed, target) as (old, _, stream):
                    if old != before:
                        raise RuntimeError(f"{stage}: old exit {old}, expected {before}")
                    if stage == "corrupt":
                        (home / "sub.txt").write_bytes(b"proxies: [")
                    else:
                        write_subscription(home, endpoints, names)
                    if path.read_bytes() != original:
                        raise RuntimeError("config changed")
                    try:
                        api(controller, "/providers/proxies/sub", {})
                    except ApiError as exc:
                        if stage != "corrupt" or exc.status != 503:
                            raise
                    else:
                        if stage == "corrupt":
                            raise RuntimeError("accepted corrupt subscription")
                    resume.set()
                    try:
                        held = stream.readline() == b"resumed\n"
                    except ConnectionError:
                        held = False
            finally:
                server.hold = None
                resume.set()
            groups = api(controller)
            chosen = groups[selector]["now"]
            label = exit_marker(mixed, target)
            members = groups[AUTO]["all"]
            print(home.name, home.parent.name, stage, held, chosen, label, members, flush=True)
            expected = ["second"] if stage == "move" else names if stage == "remove" else ["sample"]
            if label not in expected or members != names or chosen != (AUTO if stage == "remove" else "sample"):
                raise RuntimeError(f"{stage}: wrong exit, selection or members")
            result.append((held, label))
    return result


def main(tmp, cores, stack):
    configs = export(tmp)
    data = tmp / "data"
    prepare(data, cores["mihomo"])
    servers = {}
    for label in ("sample", "second", "third"):
        server = serve(stack, socketserver.ThreadingTCPServer, Witness, label)
        server.hits, server.drop, server.hold = [], False, None
        servers[label] = server
    ports = {label: server.server_address[1] for label, server in servers.items()}
    failed = False
    for preset in ("smart-ru", "smart-ru-lite", "custom", "provider"):
        results = {}
        for core, binary in cores.items():
            prefix = "" if core == "mihomo" else "adapted-"
            cfg = json.loads((configs / f"{prefix}base64-{preset}.json").read_text())
            home = tmp / preset / core
            shutil.copytree(data, home)
            try:
                results[core] = check(home, binary, cfg, ports, servers, preset == "custom")
            except (OSError, RuntimeError, KeyError) as exc:
                print(preset, core, "ERROR", exc)
                failed = True
        if len(results) == 2:
            for reference, candidate in zip(results["mihomo"], results["candidate"]):
                if reference != candidate or not candidate[0]:
                    print(preset, "ERROR (TCP preserved, exit)", reference, candidate)
                    failed = True
    return int(failed)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mihomo", type=Path)
    parser.add_argument("candidate", type=Path)
    cores = {key: path.resolve(strict=True) for key, path in vars(parser.parse_args()).items()}
    with tempfile.TemporaryDirectory(prefix="provider-") as directory, ExitStack() as stack:
        raise SystemExit(main(Path(directory).resolve(), cores, stack))
