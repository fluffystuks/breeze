"""Compare live TCP decisions, trace and loopback DNS before and after reload."""
import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import shutil
import socketserver
import struct
import tempfile
import threading
import time
from urllib.parse import quote

from compare import export, run
from routes import AUTO, api, connection, markers, port, running, write_config


ROTATING = {"changing.ru": 0, "short.ru": 1, "long.ru": 60}


class Resolver(socketserver.BaseRequestHandler):
    def handle(self):
        packet, sock = self.request
        pos = 12
        labels = []
        while packet[pos]:
            length = packet[pos]
            labels.append(packet[pos+1:pos+1+length].decode("ascii"))
            pos += length + 1
        kind = int.from_bytes(packet[pos+1:pos+3], "big")
        name = ".".join(labels)
        if name == "short.ru" and self.server.fail_short:
            self.server.queries.append((self.server.label, name, kind, 0, "SERVFAIL"))
            sock.sendto(packet[:2] + struct.pack("!5H", 0x8182, 1, 0, 0, 0)
                        + packet[12:pos+5], self.client_address)
            return
        answer = kind == 1
        header = packet[:2] + struct.pack("!5H", 0x8180, 1, int(answer), 0, 0)
        changed = name in ROTATING and self.server.changed
        if name == "short.ru":
            if self.server.reverse:
                changed = not changed
            if self.server.dns_failure:
                changed = True
        last = 2 if changed else 1
        ttl = ROTATING.get(name, self.server.static_ttl)
        self.server.queries.append((self.server.label, name, kind, ttl, f"127.0.0.{last}" if answer else None))
        record = struct.pack("!HHHIH4B", 0xc00c, 1, 1, ttl, 4, 127, 0, 0, last)
        sock.sendto(header + packet[12:pos+5] + (record if answer else b""), self.client_address)


def lists(home, providers, mihomo):
    home.mkdir()
    for i, (name, spec) in enumerate(providers.items()):
        kind = spec["behavior"]
        domain = name.replace("_", "-") + ".test"
        if kind == "classical":
            (home / (name + ".yaml")).write_text(f"payload:\n  - DOMAIN,{domain}\n")
            continue
        entry = "+." + domain if kind == "domain" else f"192.0.2.{i}/32"
        if name == "youtube":
            entry = "+.media.test"
        if name == "telegram-ips":
            entry = "127.0.0.2/32"
        (home / "input.yaml").write_text(f"payload:\n  - '{entry}'\n")
        result = run(home, mihomo, "convert-ruleset", kind, "yaml", "input.yaml", name + ".mrs")
        if result.returncode:
            raise RuntimeError(result.stdout)


def check_api(controller, target):
    if not isinstance(api(controller, "/version").get("version"), str):
        raise RuntimeError("missing version")
    url = quote(f"http://127.0.0.1:{target}/generate_204", safe="")
    query = f"/delay?url={url}&timeout=3000"
    node = api(controller, "/proxies/sample" + query)
    group = api(controller, "/group/" + quote(AUTO) + query)
    if any(v <= 0 for v in (node["delay"], group["sample"], group["second"])):
        raise RuntimeError(f"delay: {node}, {group}")


def close_connections(controller, entry):
    api(controller, "/connections", method="DELETE")
    for _ in range(25):
        if not any(c["id"] == entry["id"] for c in api(controller, "/connections")["connections"] or []):
            return
        time.sleep(.02)
    raise RuntimeError("connection still visible after DELETE")


def measure(home, binary, cfg, ports, dns, policy):
    controller, mixed = port(), port()
    while mixed == controller:
        mixed = port()
    for name, spec in cfg["rule-providers"].items():
        spec["path"] = f"./{name}.{spec['format']}"
    cfg["rules"].insert(0, "DOMAIN,override.media.test,DIRECT")
    path = write_config(home, cfg, ports, controller, mixed, ["second", "sample"])
    local = json.loads(path.read_text())
    local["dns"] = cfg["dns"]
    local["dns"].pop("listen", None)
    local["dns"]["default-nameserver"] = ["127.0.0.1"]
    local["dns"]["nameserver"] = [f"127.0.0.1:{dns.server_address[1]}"]
    local["dns"]["nameserver-policy"] = {
        key: f"127.0.0.1:{policy.server_address[1]}" for key in cfg["dns"]["nameserver-policy"]
    }
    path.write_text(json.dumps(local, ensure_ascii=False))
    cases = {"override.media.test": "DIRECT", "video.media.test": "sample",
             "site.ru": "DIRECT", "site.su": "DIRECT", "xn--e1afmkfd.xn--p1ai": "DIRECT",
             "category-ru.test": "DIRECT", "private-domains.test": "DIRECT",
             "discord-domains.test": "sample", "telegram-domains.test": "sample",
             "127.0.0.2": "sample", "ai.test": "second", "torrent-trackers.test": "DIRECT",
             "unknown.test": "sample"}
    if "games-intl" in cfg["rule-providers"]:
        cases["games-intl.test"] = "DIRECT"
    cases.update(dict.fromkeys(ROTATING, "DIRECT"))
    if policy.reverse or policy.dns_failure:
        cases["short.ru"] = "sample"
    policy.changed = False
    policy.fail_short = dns.fail_short = False
    results = {}
    errors = 0
    with running(binary, home, path, controller, mixed):
        for group, node in [(cfg["proxy-groups"][0]["name"], "sample"), ("AI", "second")]:
            api(controller, "/proxies/" + quote(group), {"name": node})
        for stage in ("initial", "expired", "repeat", "reload", "flush"):
            if stage == "expired":
                time.sleep(1.2)  # Let the one-second answer expire.
                policy.changed = True
                cases["changing.ru"] = "sample"
                cases["short.ru"] = "DIRECT" if policy.reverse else "sample"
                policy.fail_short = dns.fail_short = policy.dns_failure
            if stage == "repeat":
                policy.fail_short = dns.fail_short = False
                time.sleep(.15)  # Observe the next request after a background refresh.
            if stage in ("reload", "flush"):
                cases["long.ru"] = "sample"
                api(controller, "/configs?force=true", {"path": str(path)})
            if stage == "flush" and home.name == "meow":
                api(controller, "/cache/dns/flush", method="POST")
            check_api(controller, ports["sample"])
            for host, expected in cases.items():
                dns.queries.clear()
                try:
                    with connection(mixed, ports["sample"], host) as (label, source):
                        entries = api(controller, "/connections")["connections"]
                        entry, = [c for c in entries if str(c["metadata"]["sourcePort"]) == str(source)]
                        trace = [entry[k] for k in ("rule", "rulePayload", "chains")]
                        row = (label, trace, list(dns.queries))
                        if host == "unknown.test":
                            close_connections(controller, entry)
                        if label != expected:
                            print("WRONG EXIT", home.parent.name, home.name, stage, host, expected, row)
                            errors += 1
                except (KeyError, ValueError, OSError, RuntimeError) as err:
                    print("ERROR", home.parent.name, home.name, stage, host, err)
                    row = None
                results[stage, host] = row
                print(home.parent.name, home.name, stage, host, row, flush=True)
    return results, errors


def main(tmp, cores, ports, dns, policy):
    configs = export(tmp)
    data = tmp / "data"
    lists(data, json.loads((configs / "clash-smart-ru.json").read_text())["rule-providers"],
          cores["mihomo"])
    failed = 0
    for preset in ("smart-ru", "smart-ru-lite"):
        rows = {}
        for name, binary in cores.items():
            home = tmp / preset / name
            shutil.copytree(data, home)
            prefix = "adapted-" if name == "meow" else ""
            cfg = json.loads((configs / f"{prefix}clash-{preset}.json").read_text())
            rows[name], errors = measure(home, binary, cfg, ports, dns, policy)
            failed += errors
        counts = {}
        for key, reference in rows["mihomo"].items():
            stage = key[0]
            count = counts.setdefault(stage, [0, 0, 0, 0])
            count[0] += 1
            candidate = rows["meow"][key]
            if not reference or not candidate or reference[:2] != candidate[:2]:
                count[1] += 1
            if reference and candidate and sorted(reference[2]) != sorted(candidate[2]):
                # Keep the strict comparison while isolating repeated identical answers.
                duplicate_only = set(reference[2]) == set(candidate[2])
                count[3 if duplicate_only else 2] += 1
                kind = "multiplicity" if duplicate_only else "content"
                if not reference[2] or not candidate[2]:
                    kind = "query-presence"
                print("DNS", kind,
                      preset, *key, reference[2], candidate[2])
        for stage, (pairs, routes, queries, duplicates) in counts.items():
            print(preset, stage, pairs, "pairs, route errors", routes, "DNS differences", queries + duplicates, "multiplicity only", duplicates)
            failed += routes + queries + duplicates
    return int(bool(failed))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mihomo", type=Path)
    parser.add_argument("meow", type=Path)
    parser.add_argument("--ttl-control", action="store_true",
                        help="Use TTL 0 for short.ru and 60 for fixed names to isolate cache effects")
    scenarios = parser.add_mutually_exclusive_group()
    scenarios.add_argument("--reverse", action="store_true")
    scenarios.add_argument("--dns-failure", action="store_true")
    args = parser.parse_args()
    if args.ttl_control:
        ROTATING["short.ru"] = 0
    cores = {k: getattr(args, k).resolve(strict=True) for k in ("mihomo", "meow")}
    with tempfile.TemporaryDirectory(prefix="decisions-") as directory, ExitStack() as stack:
        resolvers = []
        queries = []
        for label in ("default", "policy"):
            server = stack.enter_context(socketserver.UDPServer(("127.0.0.1", 0), Resolver))
            server.static_ttl = 60 if args.ttl_control else 0
            server.reverse = args.reverse
            server.dns_failure = args.dns_failure
            server.fail_short = False
            server.changed = False
            server.label = label
            server.queries = queries
            threading.Thread(target=server.serve_forever, daemon=True).start()
            stack.callback(server.shutdown)
            resolvers.append(server)
        raise SystemExit(main(Path(directory).resolve(), cores, markers(stack), *resolvers))
