"""Loopback-only selector and reload comparison, without TUN."""
import argparse
import base64
from contextlib import ExitStack, contextmanager
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import shutil
import socket
import socketserver
import subprocess
import tempfile
import threading
import time
from urllib.parse import quote

from compare import prepare, export

AUTO = "⚡ Авто (лучший пинг)"
UUID = "12345678-1234-4234-8234-123456789abc"


class Marker(socketserver.StreamRequestHandler):
    """Terminate synthetic HTTP CONNECT or plain VLESS locally. Never forward."""
    def handle(self):
        self.connection.settimeout(3)
        first = self.rfile.read(1)
        if not first:
            return
        if first == b"\0":
            # Accept only test TCP frames. Never resolve or dial the destination.
            header = self.rfile.read(21)
            if (len(header) != 21 or header[:16] != bytes.fromhex(UUID.replace("-", ""))
                    or header[16:18] != b"\0\1"):
                return
            if header[20] == 1:
                if self.rfile.read(4) != socket.inet_aton("127.0.0.1"):
                    return
            elif header[20] == 2:
                size = int.from_bytes(self.rfile.read(1), "big")
                if not self.rfile.read(size).endswith(b".test"):
                    return
            else:
                return
            self.wfile.write(b"\0\0")
        else:
            line = first + self.rfile.readline()
            if line == b"check\n":
                self.reply("DIRECT")
                return
            self.headers()
            if line.startswith((b"GET ", b"HEAD ")):
                self.no_content()
                return
            self.wfile.write(b"HTTP/1.1 200 OK\r\n\r\n")
        line = self.rfile.readline()
        if line == b"check\n":
            self.reply(self.server.label)
        elif line.startswith((b"GET ", b"HEAD ")):
            self.headers()
            self.no_content()

    def reply(self, label):
        self.wfile.write(label.encode() + b"\n")
        self.rfile.read(1)

    def headers(self):
        while self.rfile.readline() not in (b"", b"\r\n"):
            pass

    def no_content(self):
        time.sleep(.015)  # Client treats sub-millisecond delay as a timeout.
        self.wfile.write(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")



def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class ApiError(RuntimeError):
    def __init__(self, path, status, data):
        super().__init__(f"{path}: {status} {data[:150]}")
        self.status = status


def api(number, path="/proxies", body=None, *, method=None):
    conn = HTTPConnection("127.0.0.1", number, timeout=4)
    try:
        method = method or ("GET" if body is None else "PUT")
        if body is None:
            conn.request(method, path)
        else:
            conn.request(method, path, json.dumps(body), {"Content-Type": "application/json"})
        response = conn.getresponse()
        data = response.read()
        if response.status // 100 != 2:
            raise ApiError(path, response.status, data)
        if method == "GET":
            result = json.loads(data)
            return result["proxies"] if path == "/proxies" else result
    finally:
        conn.close()


@contextmanager
def connection(mixed, target, host="127.0.0.1"):
    with marked_stream(mixed, target, host) as (label, source, _):
        yield label, source


@contextmanager
def marked_stream(mixed, target, host="127.0.0.1", *, timeout=3):
    with socket.create_connection(("127.0.0.1", mixed), timeout=timeout) as sock:
        dest = f"{host}:{target}"
        sock.sendall(f"CONNECT {dest} HTTP/1.1\r\nHost: {dest}\r\n\r\n".encode())
        with sock.makefile("rb") as stream:
            if b" 200 " not in stream.readline():
                raise RuntimeError("local CONNECT failed")
            while stream.readline() not in (b"", b"\r\n"):
                pass
            sock.sendall(b"check\n")
            yield stream.readline().decode().strip(), sock.getsockname()[1], stream


def exit_marker(mixed, target):
    with connection(mixed, target) as (label, _):
        return label


def write_subscription(home, ports, names):
    links = [f"vless://{UUID}@127.0.0.1:{ports[n]}?encryption=none&security=none#{n}"
             for n in names]
    (home / "sub.txt").write_bytes(base64.b64encode("\n".join(links).encode()))


def write_config(home, cfg, ports, controller, mixed, names):
    local = {key: cfg[key] for key in ("rules", "rule-providers", "proxy-groups", "ipv6") if key in cfg}
    local.update({"mode": "rule", "mixed-port": mixed, "allow-lan": False,
                  "external-controller": f"127.0.0.1:{controller}",
                  "find-process-mode": "off"})
    if "proxy-providers" in cfg:
        write_subscription(home, ports, names)
        local["proxy-providers"] = {"sub": {"type": "file", "path": "./sub.txt"}}
    else:
        local["proxies"] = [{"name": n, "type": "http", "server": "127.0.0.1",
                             "port": ports[n]} for n in names]
    for group in local["proxy-groups"]:
        if "url" in group:
            group["url"] = f"http://127.0.0.1:{ports['sample']}/"
    path = home / "config.yaml"
    path.write_text(json.dumps(local, ensure_ascii=False))
    return path


@contextmanager
def running(binary, home, path, controller, mixed, *, extra_env=None, poll=.05):
    env = dict(os.environ, HOME=str(home), MIHOMO_DIR=str(home),
               XDG_CONFIG_HOME=str(home), XDG_CACHE_HOME=str(home))
    env.update(extra_env or {})
    with (home / "log").open("w") as log:
        proc = subprocess.Popen([binary, "-d", home, "-f", path], cwd=home, env=env,
                                stdout=log, stderr=subprocess.STDOUT)
        try:
            for _ in range(int(5 / poll)):
                if proc.poll() is not None:
                    raise RuntimeError((home / "log").read_text()[-500:])
                try:
                    api(controller)
                    with socket.create_connection(("127.0.0.1", mixed), timeout=1):
                        break
                except ConnectionRefusedError:
                    time.sleep(poll)
            else:
                raise TimeoutError("local API")
            yield proc
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(4)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()


def probe(binary, home, cfg, updated, ports, direct, meow):
    controller, mixed = port(), port()
    while controller == mixed:
        mixed = port()
    names = ["second", "sample"]
    path = write_config(home, cfg, ports, controller, mixed, names)
    selector = cfg["proxy-groups"][0]["name"]
    with running(binary, home, path, controller, mixed):
        stages = []
        auto = any(g["name"] == AUTO for g in cfg["proxy-groups"])
        checks = [selector] + ([AUTO] if auto else [])
        if any(g["name"] == "AI" for g in cfg["proxy-groups"]):
            checks.append("AI")
        fallback = AUTO if auto else ("sample" if home.name == "inclusive-provider" else "second")
        choices = {"default": fallback, "manual": "sample", "reload": "sample",
                   "new": "third", "failed": "third", "removed": fallback}
        for stage, expected in choices.items():
            if stage == "manual":
                api(controller, "/proxies/" + quote(selector), {"name": "sample"})
            if stage == "failed":
                file = home / "sub.txt" if "proxy-providers" in cfg else path
                backup = file.read_bytes()
                file.write_bytes(b"proxies: [")
                try:
                    if file == path:
                        api(controller, "/configs?force=true", {"path": str(path)})
                    else:
                        api(controller, "/providers/proxies/sub", {})
                except ApiError as err:
                    if err.status != (400 if file == path else 503):
                        raise
                    stages.append(f"rejected={err.status}")
                else:
                    raise RuntimeError("accepted corrupt update")
                finally:
                    file.write_bytes(backup)
            if stage in ("reload", "removed"):
                names = ["third", "sample"] if stage == "reload" else ["second", "sample"]
                write_config(home, updated if stage == "reload" else cfg, ports, controller, mixed, names)
                api(controller, "/configs?force=true", {"path": str(path)})
                # v0.31.2 reuses the provider slot even after a forced config reload.
                if meow and "proxy-providers" in cfg:
                    api(controller, "/providers/proxies/sub", {})
            if stage == "new":
                api(controller, "/proxies/" + quote(selector), {"name": "third"})
            groups = api(controller)
            actual = exit_marker(mixed, ports["sample"])
            chosen = groups.get(selector, {}).get("now")
            stages.append(f"{stage}={chosen}/{actual}")
            for group in checks:
                members = groups.get(group, {}).get("all", [])
                ordered = names if "proxy-providers" in cfg or home.name == "clash-provider" else sorted(names)
                if [node for node in members if node in ports] != ordered:
                    raise RuntimeError(f"{stages} {group}: {members}")
            exits = names if expected == AUTO else [expected]
            if direct:
                exits = ["DIRECT"]
            if chosen != expected or actual not in exits:
                raise RuntimeError(str(stages))
        return " ".join(stages)


def main(tmp, cores, ports, raw=False):
    configs = export(tmp)
    data = tmp / "data"
    prepare(data, cores["mihomo"])
    failed = False
    for preset in ("smart-ru", "smart-ru-lite", "custom", "provider"):
        variants = ("clash", "base64", "inclusive") if preset == "provider" else ("clash", "base64", "priority", "reordered")
        for variant in variants:
            case = f"{variant}-{preset}"
            kind = variant if variant in ("base64", "inclusive") else "clash"
            for name, binary in cores.items():
                source = ("adapted-" if not raw and name == "meow" and case != "clash-provider" else "") + kind
                after = "updated" if source == "adapted-clash" else source
                if source == "adapted-inclusive":
                    after = "updated-inclusive"
                pair = [json.loads((configs / f"{s}-{preset}.json").read_text())
                        for s in (source, after)]
                if case == "clash-provider":
                    pair[1]["proxy-groups"][0]["proxies"][0] = "third"
                for cfg in pair:
                    if preset == "custom":
                        cfg["rules"].insert(0, "IP-CIDR,127.0.0.1/32,PROXY,no-resolve")
                    if variant in ("priority", "reordered"):
                        rules = [f"IP-CIDR,127.0.0.1/32,{action},no-resolve"
                                 for action in (cfg["proxy-groups"][0]["name"], "DIRECT")]
                        cfg["rules"][:0] = rules[::-1] if variant == "reordered" else rules
                home = tmp / name / case
                shutil.copytree(data, home)
                try:
                    print(case, name, probe(binary, home, *pair, ports, variant == "reordered", not raw and name == "meow"), flush=True)
                except (OSError, RuntimeError, KeyError) as error:
                    failed = True
                    print(case, name, "ERROR", error, flush=True)
    return int(failed)


def serve(stack, server_type, handler, label, number=0):
    server = stack.enter_context(server_type(("127.0.0.1", number), handler))
    server.label = label
    threading.Thread(target=server.serve_forever, args=(.03,), daemon=True).start()
    stack.callback(server.shutdown)
    return server


def markers(stack, handler=Marker):
    ports = {}
    for label in ("sample", "second", "third"):
        server = serve(stack, socketserver.ThreadingTCPServer, handler, label)
        ports[label] = server.server_address[1]
    return ports


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mihomo", type=Path)
    parser.add_argument("meow", type=Path)
    parser.add_argument("--raw", action="store_true",
                        help="Use original groups and only the standard config reload")
    args = parser.parse_args()
    cores = {key: getattr(args, key).resolve(strict=True) for key in ("mihomo", "meow")}
    with tempfile.TemporaryDirectory(prefix="local-route-") as directory, ExitStack() as stack:
        ports = markers(stack)
        raise SystemExit(main(Path(directory).resolve(), cores, ports, args.raw))
