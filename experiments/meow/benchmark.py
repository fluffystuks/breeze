"""macOS loopback benchmark. No TUN, production profiles or remote servers."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import csv
import ctypes as c
import json
from pathlib import Path
import shutil
import tempfile
import time
import threading
from urllib.parse import quote

from compare import export, run
from routes import AUTO, Marker, api, marked_stream, markers, port, running, write_config

MIB = 1024 ** 2
BLOCK = b"x" * MIB
PARALLEL = 16
PRESETS = ("custom", "smart-ru-lite", "smart-ru")
GO = {"GOGC": "50", "GOMEMLIMIT": "64MiB"}


class Source(Marker):
    ready = threading.Event()

    def handle(self):
        try:
            super().handle()
        except (ConnectionError, TimeoutError):
            # Reload can cancel a health check. Measured transfers are
            # independently verified byte for byte by the receiving client.
            pass

    def reply(self, label):
        self.wfile.write(label.encode() + b"\n")
        if label == "sample" and self.ready.wait(3):
            self.wfile.write(BLOCK)
        self.rfile.read(1)


class Usage:
    """Darwin sys/resource.h, rusage_info_v4. CPU is in Mach ticks."""
    def __init__(self, pid):
        self.pid = pid
        self.peak = 0
        self.lib = c.CDLL(None, use_errno=True)
        ratio = (c.c_uint32 * 2)()
        if self.lib.mach_timebase_info(c.byref(ratio)):
            raise RuntimeError("mach_timebase_info failed")
        self.ms = ratio[0] / ratio[1] / 1e6

    def read(self):
        # 16-byte UUID, then 35 uint64_t fields.
        info = (c.c_uint64 * 37)()
        if self.lib.proc_pid_rusage(self.pid, 4, c.byref(info)):
            raise OSError(c.get_errno(), "proc_pid_rusage")
        if not info[9] or not info[30]:
            raise RuntimeError("invalid physical footprint")
        self.peak = max(self.peak, info[9], info[30])
        return (info[9] / MIB, info[8] / MIB, self.peak / MIB,
                (info[2] + info[3]) * self.ms)


def lists(home, providers, mihomo):
    home.mkdir()
    for i, (name, spec) in enumerate(providers.items()):
        kind = spec["behavior"]
        if kind == "classical":
            (home / f"{name}.yaml").write_text(f"payload:\n  - DOMAIN,{name}.test\n")
            continue
        if kind == "domain":
            entries = (f"+.d{j * 2654435761 % 2**32:08x}.p{i}.test" for j in range(10000))
        else:
            entries = (f"10.{i}.{j // 128}.{2 * (j % 128)}/32" for j in range(2000))
        (home / "input.yaml").write_text("payload:\n" + "".join(f"  - '{v}'\n" for v in entries))
        result = run(home, mihomo, "convert-ruleset", kind, "yaml", "input.yaml", name + ".mrs")
        if result.returncode or not (home / (name + ".mrs")).stat().st_size:
            raise RuntimeError(result.stdout)


def profile(configs, preset, core, size, revision):
    prefix = "" if core == "mihomo" else "adapted-"
    cfg = json.loads((configs / f"{prefix}clash-{preset}.json").read_text())
    for name, spec in cfg.get("rule-providers", {}).items():
        spec["path"] = f"./{name}.{spec['format']}"
    if preset == "custom":
        cfg["rules"].insert(0, "IP-CIDR,127.0.0.1/32,PROXY,no-resolve")
    names = [f"node-{revision}-{i:04d}" for i in range(size - 1)] + ["sample"]
    if prefix:
        for group in cfg["proxy-groups"]:
            members = group.get("proxies", [])
            if members[-2:] == ["sample", "second"]:
                members[-2:] = names
    return cfg, names


def traffic(mixed, target, count, usage):
    # Keep every stream open until all transfers have completed.
    with ExitStack() as stack:
        Source.ready.clear()
        streams = []
        for _ in range(count):
            label, _, stream = stack.enter_context(marked_stream(mixed, target))
            if label != "sample":
                raise RuntimeError(f"unexpected exit {label}")
            streams.append(stream)
        with ThreadPoolExecutor(count) as pool:
            transfers = [pool.submit(s.read, MIB) for s in streams]
            Source.ready.set()
            if not all(f.result() == BLOCK for f in transfers):
                raise RuntimeError("incomplete transfer")
        return usage.read()[0]


def trial(home, configs, preset, core, binary, size, ports, pause):
    controller, mixed = port(), port()
    while mixed == controller:
        mixed = port()

    def generate(revision):
        cfg, names = profile(configs, preset, core, size, revision)
        endpoints = dict.fromkeys(names, ports["second"])
        endpoints["sample"] = ports["sample"]
        path = write_config(home, cfg, endpoints, controller, mixed, names)
        local = json.loads(path.read_text())
        local["dns"] = dict(cfg["dns"], nameserver=["127.0.0.1:1"])
        local["dns"].update({"default-nameserver": ["127.0.0.1"], "nameserver-policy": {}})
        local["dns"].pop("listen", None)
        path.write_text(json.dumps(local, ensure_ascii=False))
        return path, cfg["proxy-groups"][0]["name"], names

    path, selector, names = generate(0)

    providers = json.loads(path.read_text()).get("rule-providers", {})

    def verify(names):
        groups = api(controller)
        if groups[selector]["now"] != "sample" or sorted(groups[AUTO]["all"]) != names:
            raise RuntimeError("selection or node list mismatch")
        if providers:
            loaded = api(controller, "/providers/rules")["providers"]
            # meow counts both apex and suffix entries for each +.domain.
            counts = {"classical": 1, "domain": 10000 if core == "mihomo" else 20000,
                      "ipcidr": 2000}
            for name, spec in providers.items():
                if loaded[name]["ruleCount"] != counts[spec["behavior"]]:
                    raise RuntimeError(f"{core}: bad rule count for {name}: {loaded[name]}")

    start = time.monotonic()
    with running(binary, home, path, controller, mixed,
                 extra_env=GO if core == "mihomo" else {}, poll=.005) as proc:
        row = {"start_ms": (time.monotonic() - start) * 1000}
        usage = Usage(proc.pid)
        api(controller, "/proxies/" + quote(selector), {"name": "sample"})
        verify(names)
        time.sleep(pause)
        idle, rss, _, cpu = usage.read()
        row.update(idle=idle, rss=rss)
        time.sleep(pause)
        row["idle_cpu_ms"] = usage.read()[3] - cpu
        row["single"] = traffic(mixed, ports["second"], 1, usage)
        cpu = usage.read()[3]
        then = time.monotonic()
        row["parallel"] = traffic(mixed, ports["second"], PARALLEL, usage)
        row["load_ms"] = 1000 * (time.monotonic() - then)
        row["load_cpu_ms"] = usage.read()[3] - cpu
        for revision in range(4):
            if revision:
                path, _, names = generate(revision)
            then = time.monotonic()
            api(controller, "/configs?force=true", {"path": str(path)})
            if not revision:
                row["reload_ms"] = 1000 * (time.monotonic() - then)
                row["reload"] = usage.read()[0]
            verify(names)
            traffic(mixed, ports["second"], 1, usage)
        row["updated"] = usage.read()[0]
        time.sleep(pause)
        row["after"], row["after_rss"], row["peak"], row["cpu_ms"] = usage.read()
        return {key: round(value, 3) for key, value in row.items()}


def main(tmp, args, stack):
    names = ("mihomo", "meowz") if args.meowz else ("mihomo", "official", "patched")
    cores = {name: getattr(args, name).resolve(strict=True) for name in names}
    configs = export(tmp)
    data = tmp / "data"
    lists(data, json.loads((configs / "clash-smart-ru.json").read_text())["rule-providers"],
          cores["mihomo"])
    ports = markers(stack, Source)
    writer = None
    with args.output.open("x", newline="") as output:
        for rep in range(args.runs):
            order = list(cores)
            shift = rep % len(order)
            order = order[shift:] + order[:shift]
            for preset in args.presets:
                for size in args.nodes:
                    for core in order:
                        home = tmp / f"{preset}-{size}-{core}-{rep}"
                        shutil.copytree(data, home)
                        row = dict(preset=preset, nodes=size, core=core, run=rep + 1)
                        row.update(trial(home, configs, preset, core, cores[core], size,
                                         ports, args.pause))
                        if writer is None:
                            writer = csv.DictWriter(output, fieldnames=row, lineterminator="\n")
                            writer.writeheader()
                        writer.writerow(row)
                        output.flush()
                        print(home.name, row["idle"], row["peak"], flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mihomo", type=Path)
    parser.add_argument("official", type=Path, nargs="?")
    parser.add_argument("patched", type=Path, nargs="?")
    parser.add_argument("output", type=Path)
    parser.add_argument("--meowz", type=Path, help="Compare mihomo against MeowZ alone")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--nodes", type=int, nargs="+", default=[10, 100, 500])
    parser.add_argument("--presets", choices=PRESETS, nargs="+", default=PRESETS)
    parser.add_argument("--pause", type=float, default=1)
    args = parser.parse_args()
    if args.meowz and (args.official or args.patched):
        parser.error("--meowz replaces the official and patched arguments")
    if not args.meowz and not (args.official and args.patched):
        parser.error("provide both meow builds or --meowz")
    with tempfile.TemporaryDirectory(prefix="core-bench-") as directory, ExitStack() as stack:
        main(Path(directory).resolve(), args, stack)
