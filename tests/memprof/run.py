"""Loopback-only MeowZ VLESS memory benchmark (macOS, OpenSSL 3)."""

import argparse
import collections
import concurrent.futures
import contextlib
import ctypes
import hashlib
import http.client
import json
import os
import platform
import secrets
import socket
import socketserver
import ssl
import subprocess
import tempfile
import threading
import time
from pathlib import Path

HOST = "127.0.0.1"
COUNTS = [99, 95, 11, 90, 11, 12]
UUID = "9b2e0d8a-0000-4000-8000-00000000b1e5"


def certificate(root):
    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=root, check=True, stderr=subprocess.PIPE)

    openssl(
        "req",
        "-x509",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:P-256",
        "-nodes",
        "-days",
        "1",
        "-subj",
        "/CN=Memprof CA",
        "-keyout",
        "ca.key",
        "-out",
        "ca.pem",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
    )
    openssl(
        "req",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:P-256",
        "-nodes",
        "-subj",
        "/CN=bench.test",
        "-keyout",
        "server.key",
        "-out",
        "req",
    )
    (root / "ext").write_text(
        "subjectAltName=DNS:bench.test\nextendedKeyUsage=serverAuth\n"
    )
    openssl(
        "x509",
        "-req",
        "-in",
        "req",
        "-CA",
        "ca.pem",
        "-CAkey",
        "ca.key",
        "-days",
        "1",
        "-extfile",
        "ext",
        "-out",
        "server.pem",
    )
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(root / "server.pem", root / "server.key")
    tls.set_alpn_protocols(["http/1.1"])
    return tls


class Server(socketserver.ThreadingTCPServer):
    request_queue_size = 128
    daemon_threads = True

    def __init__(self, tls):
        super().__init__((HOST, 0), Handler)
        self.tls = tls
        self.counts = collections.Counter()
        self.lock = threading.Lock()

    def record(self, name):
        with self.lock:
            self.counts[name] += 1


class Handler(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.settimeout(5)
        try:
            with self.server.tls.wrap_socket(self.request, server_side=True) as conn:
                self.server.record("tls")
                if conn.selected_alpn_protocol() != "http/1.1":
                    raise ValueError("unexpected ALPN")
                # VLESS TCP request for 127.0.0.1:80 without addons.
                header = (
                    b"\0"
                    + bytes.fromhex(UUID.replace("-", ""))
                    + bytes.fromhex("00010050")
                )
                with conn.makefile("rb") as stream:
                    prefix = stream.read(len(header))
                    # mihomo encodes IPv4 directly, MeowZ uses a domain string.
                    address = {
                        b"\x01": socket.inet_aton(HOST),
                        b"\x02": b"\x09" + HOST.encode(),
                    }.get(stream.read(1))
                    if (
                        prefix != header
                        or not address
                        or stream.read(len(address)) != address
                    ):
                        self.server.record("invalid")
                        return
                    if not stream.readline(4096).startswith((b"HEAD ", b"GET ")):
                        self.server.record("invalid")
                        return
                    while stream.readline(4096) not in (b"\r\n", b""):
                        pass
                    conn.sendall(
                        b"\0\0HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
                    )
                    self.server.record("http")
        except ssl.SSLError as exc:
            self.server.record(exc.reason or "ssl_error")
        except OSError:
            self.server.record("errors")


def port():
    with socket.socket() as sock:
        sock.bind((HOST, 0))
        return sock.getsockname()[1]


def tcp_cycles(proxy, sample):
    payload = b"x" * (272 * 1024)
    with socket.socket() as listener:
        listener.bind((HOST, 0))
        listener.listen(128)
        listener.settimeout(5)
        target = listener.getsockname()[1].to_bytes(2, "big")
        for cycle in range(1, 6):
            with contextlib.ExitStack() as stack:
                pairs = []
                for _ in range(100):
                    conn = stack.enter_context(
                        socket.create_connection((HOST, proxy), 5)
                    )
                    stream = stack.enter_context(conn.makefile("rb"))
                    conn.sendall(bytes.fromhex("050100"))
                    if stream.read(2) != bytes.fromhex("0500"):
                        raise ValueError("SOCKS negotiation failed")
                    conn.sendall(bytes.fromhex("050100017f000001") + target)
                    reply = stream.read(4)
                    if reply[:3] != bytes.fromhex("050000"):
                        raise ValueError("SOCKS connect failed")
                    stream.read({1: 6, 4: 18}[reply[3]])
                    peer = stack.enter_context(listener.accept()[0])
                    peer.settimeout(5)
                    remote = stack.enter_context(peer.makefile("rb"))
                    pairs.append((conn, stream, peer, remote))
                sample(f"connected{cycle}")
                # Bracket the 128 KiB per-direction upgrade in MeowZ relay.rs.
                offset = 0
                for kib in (120, 136, 272) if cycle == 1 else (272,):
                    chunk = payload[offset : kib * 1024]
                    offset += len(chunk)
                    for conn, stream, peer, remote in pairs:
                        conn.sendall(chunk)
                        if remote.read(len(chunk)) != chunk:
                            raise ValueError("upload mismatch")
                        peer.sendall(chunk)
                        if stream.read(len(chunk)) != chunk:
                            raise ValueError("download mismatch")
                    if kib != 272:
                        sample(f"transfer{kib}")
                sample(f"open{cycle}")
            sample(f"closed{cycle}")
            time.sleep(1)


def profile(args, api, secret, server):
    nodes = [
        dict(
            name=f"n{i:03}",
            type="vless",
            server=HOST,
            port=server,
            uuid=UUID,
            tls=True,
            servername="wrong.test" if args.mode == "wrong" else "bench.test",
            alpn=["http/1.1", f"bench-{i % args.alpn}"],
            **{"skip-cert-verify": args.mode == "skip", "client-fingerprint": "chrome"},
        )
        for i in range(127)
    ]
    providers = {}
    for i, count in enumerate(COUNTS):
        providers[f"p{i}"] = {
            "type": "inline",
            "payload": nodes,
            "filter": "^(" + "|".join(n["name"] for n in nodes[:count]) + ")$",
            "health-check": {
                "enable": False,
                "url": "http://127.0.0.1:80/",
                "timeout": 5000,
            },
        }
    return {
        "mixed-port": port(),
        "external-controller": f"{HOST}:{api}",
        "secret": secret,
        "bind-address": HOST,
        "allow-lan": False,
        "tun": {"enable": False},
        "dns": {"enable": False},
        "log-level": "error",
        "unified-delay": False,
        "proxies": nodes,
        "proxy-providers": providers,
        "rules": ["IP-CIDR,127.0.0.1/32,DIRECT,no-resolve", "MATCH,REJECT"],
    }


def snapshot(pid):
    # Darwin rusage_info_v2 starts with a 16-byte UUID and 18 uint64 fields.
    usage = (ctypes.c_uint64 * 20)()
    if ctypes.CDLL(None, use_errno=True).proc_pid_rusage(pid, 2, ctypes.byref(usage)):
        raise OSError(ctypes.get_errno(), "proc_pid_rusage")
    return {"rss_kib": usage[8] // 1024, "footprint_kib": usage[9] // 1024}


def run(args, root, server):
    api, secret = port(), secrets.token_hex(24)
    config = root / "config.yaml"
    settings = profile(args, api, secret, server.server_address[1])
    config.write_text(json.dumps(settings))
    env = dict(os.environ, MIHOMO_DIR=str(root), HOME=str(root))
    env.pop("MEMPROF_CA", None)
    if args.mode in ("verify", "wrong"):
        env["MEMPROF_CA"] = str(root / "ca.pem")

    def request(path, payload=None):
        with contextlib.closing(
            http.client.HTTPConnection(HOST, api, timeout=60)
        ) as client:
            client.request(
                "PUT" if payload else "GET",
                path,
                json.dumps(payload) if payload else None,
                {
                    "Authorization": "Bearer " + secret,
                    "Content-Type": "application/json",
                },
            )
            response = client.getresponse()
            body = response.read()
            if response.status not in (200, 204):
                raise RuntimeError((response.status, body[:200]))
            return json.loads(body) if body else None

    def provider(i):
        return f"/providers/proxies/p{i}"

    log = root / "log"
    with (
        log.open("wb") as out,
        subprocess.Popen(
            [args.binary, "-d", root, "-f", config],
            cwd=root,
            env=env,
            stdout=out,
            stderr=out,
        ) as proc,
    ):
        try:
            for _ in range(200):
                if proc.poll() is not None:
                    raise RuntimeError(log.read_text()[-1200:])
                try:
                    version = request("/version")
                    break
                except ConnectionRefusedError:
                    time.sleep(0.05)
            else:
                raise TimeoutError("API")
            counts = [len(request(provider(i))["proxies"]) for i in range(6)]
            if counts != COUNTS:
                raise ValueError(counts)

            def sample(stage):
                counters = collections.Counter(
                    line.removeprefix("MEMPROF ")
                    for line in log.read_text().splitlines()
                    if line.startswith("MEMPROF ")
                )
                if counters:
                    counters["live"] = counters["created"] - counters["dropped"]
                print(
                    json.dumps(
                        dict(
                            stage=stage,
                            mode=args.mode,
                            alpn=args.alpn,
                            workers=args.workers,
                            server=server.counts,
                            counters=counters,
                            **snapshot(proc.pid),
                        )
                    ),
                    flush=True,
                )

            print(
                json.dumps(
                    {
                        "os": platform.platform(),
                        "version": version["version"],
                        "counts": counts,
                        "sha256": hashlib.sha256(args.binary.read_bytes()).hexdigest(),
                    }
                )
            )
            sample("cold")
            if server.counts:
                raise ValueError("unexpected automatic probes")
            for wave in () if args.no_probes else (1, 2):
                if wave == 2:
                    time.sleep(1.2)  # Allow mihomo to expire its recent health check.
                with concurrent.futures.ThreadPoolExecutor(args.workers) as pool:
                    list(
                        pool.map(
                            lambda i: request(provider(i) + "/healthcheck"), range(6)
                        )
                    )
                members = [p for i in range(6) for p in request(provider(i))["proxies"]]
                sample(f"wave{wave}")
                ok = sum(
                    bool(p["history"] and p["history"][-1]["delay"]) for p in members
                )
                expected = 0 if args.mode in ("wrong", "untrusted") else sum(COUNTS)
                alert = {
                    "wrong": "SSLV3_ALERT_BAD_CERTIFICATE",
                    "untrusted": "TLSV1_ALERT_UNKNOWN_CA",
                }.get(args.mode)
                if (
                    ok != expected
                    or (alert and server.counts[alert] != wave * sum(COUNTS))
                    or server.counts["http"] != wave * expected
                    or server.counts["tls"] != wave * expected
                    or sum(server.counts.values()) != wave * (sum(COUNTS) + expected)
                ):
                    raise ValueError((ok, server.counts, log.read_text()[-400:]))
            if args.tcp:
                tcp_cycles(settings["mixed-port"], sample)
            if args.reload:
                original = config.read_text()
                for i in range(1, 21):
                    alternate = args.reload == "alternate" and i % 2
                    config.write_text(
                        original.replace("n000", "alt000") if alternate else original
                    )
                    request("/configs", {"path": str(config)})
                    time.sleep(1)
                    names = {p["name"] for p in request(provider(0))["proxies"]}
                    if (
                        len(names) != COUNTS[0]
                        or ("alt000" if alternate else "n000") not in names
                    ):
                        raise ValueError("provider reload failed")
                    if i in (1, 5, 10, 20):
                        sample(f"{args.reload}{i}")
            start = time.monotonic()
            for delay in sorted({60, 300, args.idle}):
                if 0 < delay <= args.idle:
                    time.sleep(max(0, start + delay - time.monotonic()))
                    sample(f"idle{delay}")
        finally:
            proc.terminate()
            try:
                proc.wait(5)
            except subprocess.TimeoutExpired:
                proc.kill()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--alpn", type=int, choices=[1, 10], default=1)
    parser.add_argument(
        "--mode", choices=["skip", "verify", "wrong", "untrusted"], default="skip"
    )
    parser.add_argument("--idle", type=int, default=300)
    parser.add_argument("--no-probes", action="store_true", help="Skip TLS warm-up")
    parser.add_argument("--workers", type=int, choices=[1, 6], default=6)
    load = parser.add_mutually_exclusive_group()
    load.add_argument("--reload", choices=["same", "alternate"])
    load.add_argument("--tcp", action="store_true")
    args = parser.parse_args()
    args.binary = args.binary.resolve(strict=True)
    with tempfile.TemporaryDirectory() as tmp, Server(certificate(Path(tmp))) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        run(args, Path(tmp), server)
