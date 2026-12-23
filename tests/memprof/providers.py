"""Paired macOS measurements for inline providers. Local API only, TUN and DNS off."""
import argparse
import csv
import ctypes
import http.client
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace

from run import COUNTS, HOST, port, profile


def memory_mib(pid):
    # Darwin rusage_info_v4 contains current and lifetime maximum physical footprint.
    usage = (ctypes.c_uint64 * 64)()
    if ctypes.CDLL(None, use_errno=True).proc_pid_rusage(pid, 4, ctypes.byref(usage)):
        raise OSError(ctypes.get_errno(), "proc_pid_rusage")
    return round(usage[9] / 2**20, 3), round(usage[30] / 2**20, 3)


def heap_mib(pid):
    text = subprocess.check_output(["vmmap", "-summary", str(pid)], text=True)
    fields = next(line for line in reversed(text.splitlines())
                  if line.startswith(("TOTAL ", "DefaultMallocZone_"))).split()
    if len(fields) != 10:
        raise ValueError("unexpected vmmap format")
    value = fields[6]
    mib = float(value.rstrip("BKMG")) * {"K": 1 / 1024, "M": 1, "G": 1024, "B": 2**-20}[value[-1]]
    return round(mib, 3)


def measure(binary, home, kind, sample, idle):
    api, secret = port(), secrets.token_hex(16)
    cfg = profile(SimpleNamespace(mode="skip", alpn=1), api, secret, 2)
    if kind != "simple":
        for node in cfg["proxies"]:
            node.update({
                "network": "ws", "udp": True, "packet-encoding": "xudp",
                "smux": {"enabled": True, "protocol": "smux", "padding": False},
                "ws-opts": {"path": "/", "headers": {"Host": "bench.test"}},
            })
    if kind == "distinct":
        for i, provider in enumerate(cfg["proxy-providers"].values()):
            provider["payload"] = [dict(node, port=i + 2) for node in provider["payload"]]
    file = home / "config.yaml"
    file.write_text(json.dumps(cfg))
    env = dict(PATH=os.environ["PATH"], HOME=str(home), MIHOMO_DIR=str(home))

    def request(path, data=None):
        client = http.client.HTTPConnection(HOST, api, timeout=10)
        try:
            client.request("GET" if data is None else "PUT", path,
                           None if data is None else json.dumps(data),
                           {"Authorization": "Bearer " + secret, "Content-Type": "application/json"})
            response = client.getresponse()
            body = response.read()
            if response.status not in (200, 204):
                raise ValueError((response.status, body[:200]))
            return json.loads(body) if body else None
        finally:
            client.close()

    def check(changed):
        for i, count in enumerate(COUNTS):
            nodes = request(f"/providers/proxies/p{i}")["proxies"]
            expected = [f"n{j:03}" for j in range(count)]
            if changed and i == 0:
                expected.pop(0)
            if [node["name"] for node in nodes] != expected:
                raise ValueError(f"provider p{i}: unexpected members or order")

    start = time.monotonic()
    with subprocess.Popen([binary, "-d", home, "-f", file], cwd=home, env=env,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as proc:
        try:
            while True:
                try:
                    request("/version")
                    break
                except ConnectionRefusedError:
                    if proc.poll() is not None or time.monotonic() - start > 20:
                        raise RuntimeError("local API unavailable")
                    time.sleep(.005)

            def record(stage, elapsed):
                sample(stage, round(elapsed * 1000, 1), *memory_mib(proc.pid), heap_mib(proc.pid))

            elapsed = time.monotonic() - start
            check(False)
            record("cold", elapsed)
            original = cfg["proxy-providers"]["p0"]["payload"]
            for stage in ("same", "change", "restore"):
                # Only p0 loses its first matching node. All others must stay intact.
                cfg["proxy-providers"]["p0"]["payload"] = original[1:] if stage == "change" else original
                file.write_text(json.dumps(cfg))
                start = time.monotonic()
                request("/configs", {"path": str(file)})
                elapsed = time.monotonic() - start
                check(stage == "change")
                record(stage, elapsed)
            if idle:
                time.sleep(idle)
                record(f"idle{idle}", idle)
        finally:
            proc.terminate()
            try:
                proc.wait(5)
            except subprocess.TimeoutExpired:
                proc.kill()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--idle", type=int, default=1)
    args = parser.parse_args()
    if sys.platform != "darwin" or args.runs < 1 or args.idle < 0:
        parser.error("requires macOS, positive runs and nonnegative idle")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["profile", "run", "variant", "stage", "elapsed_ms", "footprint_MiB",
                     "peak_MiB", "allocated_MiB"])
    for kind in ("simple", "nested", "distinct"):
        for i in range(args.runs):
            order = ("before", "after") if i % 2 == 0 else ("after", "before")
            for name in order:
                with tempfile.TemporaryDirectory() as tmp:
                    measure(getattr(args, name).resolve(strict=True), Path(tmp), kind,
                            lambda *row: writer.writerow([kind, i + 1, name, *row]), args.idle)
                    sys.stdout.flush()
