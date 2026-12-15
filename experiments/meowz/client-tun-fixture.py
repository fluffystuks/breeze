#!/usr/bin/env python3
"""Serve a synthetic subscription and answer fixed CONNECT probes locally."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys
import time
import threading


class Fixture(BaseHTTPRequestHandler):
    def setup(self):
        super().setup()
        self.connection.settimeout(4)

    def log_message(self, *_):
        pass

    def do_GET(self):
        if self.path != "/subscription":
            self.send_error(404)
            return
        version = (trial / "subscription-version").read_text().strip()
        rules = ["DOMAIN-SUFFIX,ru,REJECT", "MATCH,REJECT"]
        if version == "2":
            rules.insert(0, "DOMAIN,updated.smoke.invalid,REJECT")
        port = self.server.server_port
        body = (
            f"proxies:\n"
            f"  - {{name: smoke-a, type: http, server: 127.0.0.1, port: {port}}}\n"
            f"  - {{name: smoke-b, type: http, server: 127.0.0.1, port: {port}}}\n"
            "proxy-groups:\n"
            "  - {name: Smoke, type: select, proxies: [smoke-a, smoke-b]}\n"
            "dns: {enable: false}\n"
            "rules:\n"
            + "".join(f"  - '{rule}'\n" for rule in rules)
        ).encode()
        if version.startswith("nodes-"):
            names = {"nodes-1": "ab", "nodes-2": "abc", "nodes-3": "ac"}[version]
            entries = [
                f"  - {{name: smoke-{name}, type: http, server: 127.0.0.1, port: {selected_port if name == 'b' else port}}}"
                for name in names
            ]
            body = ("proxies:\n" + "\n".join(entries) + "\n").encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
        print(f"subscription {version}", flush=True)

    def do_CONNECT(self):
        if self.path == "192.0.2.1:443" and self.server.server_port == selected_port:
            self.connection.settimeout(45)
            self.wfile.write(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            while self.rfile.readline(64) == b"check\n":
                self.wfile.write(b"smoke-b\n")
            return
        if self.path != "127.0.0.1:1":
            self.send_error(403)
            return
        self.wfile.write(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        request = self.rfile.readline(4096).split()
        if len(request) != 3 or request[0] not in (b"GET", b"HEAD") or request[1] != b"/generate_204":
            return
        for _ in range(32):
            line = self.rfile.readline(4096)
            if not line:
                return
            if line == b"\r\n":
                time.sleep(0.025)
                self.wfile.write(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                print("probe 204", flush=True)
                return


if __name__ == "__main__":
    trial = Path(sys.argv[1])
    with (ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server,
          ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as selected):
        selected_port = selected.server_port
        threading.Thread(target=selected.serve_forever, daemon=True).start()
        (trial / "fixture-port").write_text(f"{server.server_port}\n")
        server.serve_forever()
