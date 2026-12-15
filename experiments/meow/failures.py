"""Loopback private rules, no-resolve, blocked requests and failed updates."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import json
from pathlib import Path
import shutil
import socketserver
import tempfile
import threading
import time
from urllib.parse import quote

from compare import export, run
from decisions import lists, Resolver
from routes import ApiError, Marker, api, connection, marked_stream, port, running, write_config
from routes import serve

HOST = "127.0.0.1"


class Refuse(Marker):
    def handle(self):
        self.request.settimeout(2)
        first = self.rfile.read(1)
        if first:
            self.server.attempts += 1
            if first == b"C":
                self.headers()
                self.wfile.write(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n")


class Witness(Marker):
    def handle(self):
        try:
            super().handle()
        except ConnectionError:
            # Expected during full reload. Client-side EOF/reset is a test failure.
            pass

    def reply(self, label):
        self.server.hits.append(label)
        if self.server.hold is not None:
            resume = self.server.hold
            self.server.hold = None
            self.wfile.write(label.encode() + b"\n")
            if resume.wait(8):
                try:
                    self.wfile.write(b"resumed\n")
                except ConnectionError:
                    pass
            return
        if self.server.drop:
            self.wfile.write(label.encode() + b"\n")
            return
        super().reply(label)


def trace(controller, mixed, target, host, expected, dns):
    dns.queries.clear()
    with connection(mixed, target, host) as (label, source):
        entries = api(controller, "/connections")["connections"] or []
        entry, = [c for c in entries if str(c["metadata"]["sourcePort"]) == str(source)]
        row = (label, entry["rule"], entry["rulePayload"], entry["chains"], list(dns.queries))
        if label != expected or entry["chains"][0] != expected:
            raise RuntimeError(f"expected {expected}, got {row}")
        return row


def closed(mixed, target, host, hits, dns):
    hits.clear()
    dns.queries.clear()
    try:
        with marked_stream(mixed, target, host, timeout=12) as (label, _, _):
            if label:
                raise RuntimeError(f"unexpected exit {label}")
    except (ConnectionResetError, BrokenPipeError):
        pass
    except RuntimeError as err:
        if str(err) != "local CONNECT failed":
            raise
    if dns.queries:
        raise RuntimeError(f"unexpected DNS: {dns.queries}")
    if hits:
        raise RuntimeError(f"marker reached: {hits}")
    return "closed", list(dns.queries)


def concurrent_reload(controller, mixed, target, host, path):
    # Compare request intervals with the API call, including connection setup.
    barrier = threading.Barrier(9, timeout=5)

    def transfer():
        barrier.wait()
        start = time.monotonic_ns()
        try:
            with connection(mixed, target, host) as (label, _):
                return start, time.monotonic_ns(), label or "EOF"
        except (OSError, RuntimeError) as err:
            return start, time.monotonic_ns(), str(err)

    with ThreadPoolExecutor(8) as pool:
        futures = [pool.submit(transfer) for _ in range(8)]
        barrier.wait()
        begin = time.monotonic_ns()
        api(controller, "/configs?force=true", {"path": str(path)})
        end = time.monotonic_ns()
        results = [f.result() for f in futures]
    overlap = sum(start < end and finish > begin for start, finish, _ in results)
    return overlap, [label for _, _, label in results]


def continuity(controller, mixed, target, host, path, sample):
    resume = threading.Event()
    sample.hold = resume
    try:
        with marked_stream(mixed, target, host, timeout=10) as (label, _, stream):
            if label != "sample":
                raise RuntimeError(f"wrong initial exit {label}")
            if path is None:
                time.sleep(.1)
                overlap, labels = 0, []
            else:
                overlap, labels = concurrent_reload(controller, mixed, target, host, path)
            resume.set()
            try:
                held = stream.readline() == b"resumed\n"
            except ConnectionError:
                held = False
    finally:
        resume.set()
        sample.hold = None
    return held, overlap, labels


def measure(home, binary, cfg, ports, sample, dns, down):
    controller, mixed = port(), port()
    while mixed == controller:
        mixed = port()
    selector = cfg["proxy-groups"][0]["name"]
    providers = cfg.get("rule-providers", {})
    for name, spec in providers.items():
        spec["path"] = f"./{name}.{spec['format']}"
    if selector == "upstream":
        cfg["proxy-groups"].append({"name": "nested", "type": "select",
                                    "proxies": ["upstream", "DIRECT"]})
        cfg["rules"].insert(1, "DOMAIN,branch.test,nested")
        cfg["rules"].insert(2, "DOMAIN,local.test,DIRECT")
    path = write_config(home, cfg, dict(ports, second=down.server_address[1]), controller, mixed, ["second", "sample"])
    local = json.loads(path.read_text())
    local["dns"] = dict(cfg["dns"], nameserver=[f"{HOST}:{dns.server_address[1]}"])
    local["dns"].update({"default-nameserver": [HOST], "nameserver-policy": {}})
    local["dns"].pop("listen", None)
    path.write_text(json.dumps(local, ensure_ascii=False))
    target = ports["third"]
    select = "/proxies/" + quote(selector)
    rows = {}
    dns_errors = 0

    def record(case, value):
        rows[stage, case] = value
        print(home.name, home.parent.name, stage, case, value, flush=True)

    with running(binary, home, path, controller, mixed):
        api(controller, select, {"name": "sample"})
        if providers:
            proxy = "video.media.test"
            cases = [(HOST, "DIRECT"), ("private-domains.test", "DIRECT"), (proxy, "sample")]
        elif selector == "upstream":
            proxy = "branch.test"
            cases = [(proxy, "sample"), (HOST, "sample"), ("local.test", "DIRECT")]
        else:
            proxy = "unknown.test"
            cases = [(HOST, "DIRECT"), (proxy, "sample")]
        for stage in ("initial", "reload"):
            if stage == "reload":
                control, _, _ = continuity(controller, mixed, target, proxy, None, sample)
                if not control:
                    raise RuntimeError("control stream closed without reload")
                held, overlap, labels = continuity(controller, mixed, target, proxy, path, sample)
                print("continuity", home.parent.name, home.name, held, overlap, labels)
                intact = held and overlap > 0 and all(label == "sample" for label in labels)
            if api(controller)[selector]["now"] != "sample":
                raise RuntimeError("selection lost")
            for host, expected in cases:
                row = trace(controller, mixed, target, host, expected, dns)
                record(host, row)
                queries = [("dns", host, 1)] if host in ("local.test", "private-domains.test") else []
                if row[-1] != queries:
                    print(home.parent.name, home.name, stage, "FAIL DNS", host, row[-1])
                    dns_errors += 1
                if host == "branch.test" and row[3] != ["sample", "upstream", "nested"]:
                    raise RuntimeError(f"lost nested group: {row}")
            blocked = ["override.test"]
            if selector == "upstream":
                blocked.append("provider.test")
            for host in blocked:
                record(host, closed(mixed, target, host, sample.hits, dns))
            if providers:
                file = home / "youtube.mrs"
                backup = file.read_bytes()
                file.write_bytes(b"bad mrs")
                try:
                    api(controller, "/providers/rules/youtube", {})
                except ApiError as exc:
                    if exc.status != 503:
                        raise
                    print("rejected update", home.name, exc.status)
                else:
                    raise RuntimeError("accepted corrupt MRS")
                finally:
                    file.write_bytes(backup)
                row = trace(controller, mixed, target, proxy, "sample", dns)
                if row[1:3] != ("RuleSet", "youtube"):
                    raise RuntimeError(f"lost MRS: {row}")
                record("retained", row)
            sample.drop = True
            try:
                with marked_stream(mixed, target, proxy) as (label, _, stream):
                    if label != "sample" or stream.read(1):
                        raise RuntimeError("drop test failed")
            finally:
                sample.drop = False
            record("drop", "closed")
            api(controller, select, {"name": "second"})
            if api(controller)[selector]["now"] != "second":
                raise RuntimeError("unavailable node not selected")
            before = down.attempts
            result = closed(mixed, target, proxy, sample.hits, dns)
            if down.attempts == before:
                raise RuntimeError("no attempt on unavailable node")
            record("unavailable", result)
            api(controller, select, {"name": "sample"})
            record("recovery", trace(controller, mixed, target, proxy, "sample", dns))
    return rows, intact, dns_errors


def main(tmp, cores, stack):
    configs = export(tmp)
    data = tmp / "data"
    lists(data, json.loads((configs / "clash-smart-ru.json").read_text())["rule-providers"],
          cores["mihomo"])
    (data / "local.yaml").write_text("payload:\n  - '127.0.0.0/8'\n")
    result = run(data, cores["mihomo"], "convert-ruleset", "ipcidr", "yaml",
                 "local.yaml", "private-ips.mrs")
    if result.returncode:
        raise RuntimeError(result.stdout)
    dns = serve(stack, socketserver.UDPServer, Resolver, "dns")
    dns.queries = []
    dns.changed = False
    down = serve(stack, socketserver.ThreadingTCPServer, Refuse, "second")
    down.attempts = 0
    hits = []
    servers = {}
    for label in ("sample", "third"):
        server = serve(stack, socketserver.ThreadingTCPServer, Witness, label)
        server.hits = hits
        server.drop = False
        server.hold = None
        servers[label] = server
    ports = {label: server.server_address[1] for label, server in servers.items()}
    failed = 0
    for preset in ("smart-ru", "smart-ru-lite", "custom", "provider"):
        for kind in ("clash", "base64"):
            case = f"{kind}-{preset}"
            rows = {}
            for name, binary in cores.items():
                prefix = "adapted-" if name == "meow" and case != "clash-provider" else ""
                cfg = json.loads((configs / f"{prefix}{case}.json").read_text())
                home = tmp / case / name
                shutil.copytree(data, home)
                try:
                    rows[name], intact, dns_errors = measure(home, binary, cfg, ports, servers["sample"],
                                                 dns, down)
                    failed += dns_errors
                    if not intact:
                        failed += 1
                        print(case, name, "FAIL continuity")
                except (ValueError, KeyError, RuntimeError, OSError) as exc:
                    print(case, name, "ERROR", exc, flush=True)
                    failed += 1
            if len(rows) == 2:
                errors = sum(value != rows["meow"].get(key) for key, value in rows["mihomo"].items())
                print(case, len(rows["mihomo"]), "pairs, errors", errors)
                failed += errors
    return int(bool(failed))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mihomo", type=Path)
    parser.add_argument("meow", type=Path)
    cores = {k: v.resolve(strict=True) for k, v in vars(parser.parse_args()).items()}
    with tempfile.TemporaryDirectory(prefix="failures-") as directory, ExitStack() as stack:
        raise SystemExit(main(Path(directory).resolve(), cores, stack))
