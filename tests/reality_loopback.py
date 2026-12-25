"""Opt-in loopback interop. Set TEST_MIHOMO and TEST_MEOWZ to absolute binaries."""
import argparse
import base64
import contextlib
import http.client
import ipaddress
import json
import os
from pathlib import Path
import socket
import socketserver
import threading
import select
import ssl
import subprocess
import tempfile
import time
import uuid

IP = "127.0.0.1"
MEOWZ = Path(os.environ["TEST_MEOWZ"]).resolve()
MIHOMO = Path(os.environ["TEST_MIHOMO"]).resolve()


def port():
    with socket.socket() as sock:
        sock.bind((IP, 0))
        return sock.getsockname()[1]


@contextlib.contextmanager
def core(binary, home, config, ready):
    home.mkdir(exist_ok=True)
    if isinstance(config, dict):
        path = home / "config.json"
        path.write_text(json.dumps(config))
        command = [binary, "run", "-c", path]
    else:
        path = home / "config.yaml"
        path.write_text("tun: {enable: false}\nallow-lan: false\n" + config)
        command = [binary, "-d", home, "-f", path]
    env = dict(os.environ, MIHOMO_DIR=str(home), HOME=str(home), XDG_CACHE_HOME=str(home))
    with subprocess.Popen(command, cwd=home, env=env,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as proc:
        try:
            for _ in range(100):
                if proc.poll() is not None:
                    raise RuntimeError(f"{home.name} exited {proc.returncode}")
                try:
                    socket.create_connection((IP, ready), timeout=.2).close()
                    break
                except OSError:
                    time.sleep(.05)
            else:
                raise TimeoutError(home.name)
            yield
        finally:
            proc.terminate()
            try:
                proc.wait(3)
            except subprocess.TimeoutExpired:
                proc.kill()


def fake_dns(address):
    # A query for probe.invalid. No public resolver is configured.
    query = bytes.fromhex("123401000001000000000000") + b"\x05probe\x07invalid\0\0\1\0\1"
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.settimeout(2)
        sock.sendto(query, (IP, address))
        reply = sock.recv(2048)
        assert reply[:2] == query[:2] and reply[6:8] == b"\0\1"
        assert ipaddress.ip_address(reply[-4:]) in ipaddress.ip_network("198.18.0.0/16")


    with socket.create_connection((IP, address), timeout=2) as tcp:
        tcp.sendall(len(query).to_bytes(2, "big") + query)
        size = int.from_bytes(exact(tcp, 2), "big")
        response = exact(tcp, size)
        assert response[:2] == query[:2] and response[6:8] == b"\0\1"
        assert response[-4:] == reply[-4:]


def exact(sock, size):
    data = b""
    while len(data) < size:
        part = sock.recv(size - len(data))
        if not part:
            raise EOFError("short loopback response")
        data += part
    return data


def dns_recovery(address, upstream):
    # This name bypasses Fake-IP, so a response requires the local upstream.
    query = bytes.fromhex("432101000001000000000000") + b"\x06outage\x07invalid\0\0\1\0\1"
    expected = socket.inet_aton("192.0.2.7")
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
        client.settimeout(.45)
        client.connect((IP, address))
        client.send(query)
        upstream.settimeout(2)
        data, _ = upstream.recvfrom(4096)
        assert data[12:28] == query[12:28]
        with contextlib.suppress(socket.timeout):
            assert client.recv(4096)[6:8] == bytes(2)
        # Answer retries as well as fresh queries. Do not rely on a fixed retry interval.
        limit = time.monotonic() + 10
        while time.monotonic() < limit:
            client.send(query)
            readable, _, _ = select.select([client, upstream], [], [], .4)
            if upstream in readable:
                data, peer = upstream.recvfrom(4096)
                assert data[12:28] == query[12:28]
                upstream.sendto(data[:2] + bytes.fromhex("81800001000100000000") + query[12:]
                                + bytes.fromhex("c00c00010001000000010004") + expected, peer)
            if client in readable and expected in client.recv(4096):
                print("DNS upstream loss and recovery OK")
                return
            time.sleep(.05)
    raise TimeoutError("DNS recovery")


def udp_echo(mixed, block=False, same_socket=False):
    with socket.create_connection((IP, mixed), timeout=4) as control, \
            socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client, \
            socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as origin:
        origin.bind((IP, 0))
        origin.settimeout(4)
        client.settimeout(4)
        control.sendall(b"\x05\x01\x00")
        assert exact(control, 2) == b"\x05\x00"
        control.sendall(b"\x05\x03\x00\x01" + bytes(6))
        assert exact(control, 4) == b"\x05\x00\x00\x01"
        bind = exact(control, 6)
        target = socket.inet_aton(IP) + origin.getsockname()[1].to_bytes(2, "big")
        header = b"\0\0\0\1" + target
        if block:
            # Xray blocks UDP/443 before freedom, never touch a host service.
            client.sendto(header[:-2] + (443).to_bytes(2, "big") + os.urandom(1200),
                          (IP, int.from_bytes(bind[-2:], "big")))
            assert not select.select([client], [], [], .5)[0]
            if not same_socket:
                return
        for size in (1200, 1400, 1200):
            payload = os.urandom(size)
            client.sendto(header + payload, (IP, int.from_bytes(bind[-2:], "big")))
            data, peer = origin.recvfrom(2048)
            assert data == payload
            if size > 1200:  # model an application-level size black hole
                assert not select.select([client], [], [], .2)[0]
                continue
            origin.sendto(data, peer)
            assert client.recv(2048) == header + payload
        print("SOCKS5 UDP echo OK")


def invalid_transports(original):
    node = next(line for line in original.splitlines() if "type: vless" in line)
    bad_trojan = (r'  - {name: node, type: trojan, server: 127.0.0.1, port: 1443, '
                  r'password: sample, sni: "bad\0name"}')
    cases = [(original.replace(node, bad_trojan), b"sni")]
    for protocol in ("smux", "yamux", "h2mux", "muxcool"):
        extra = ", only-tcp: true" if protocol == "muxcool" else ""
        mux = f"smux: {{enabled: true, protocol: {protocol}{extra}}}"
        cases.append((original.replace("type: vless", f"type: vless, {mux}"),
                      b"only-tcp" if extra else b"sing-mux"))
    return cases


def reject_invalid_reload(home, api):
    """Keep the live Vision route while testing both PUT modes."""
    path = home / "config.yaml"
    original = path.read_text()
    for candidate, expected in invalid_transports(original):
        payload = base64.b64encode(candidate.encode()).decode()
        for query in ("", "?force=true"):
            with contextlib.closing(http.client.HTTPConnection(IP, api, timeout=3)) as control:
                control.request("PUT", "/configs" + query, json.dumps({"payload": payload}),
                                {"Content-Type": "application/json"})
                response = control.getresponse()
                assert response.status == 400 and expected in response.read().lower()
                assert path.read_text() == original
    print("Invalid Trojan and Vision reloads rejected")


def reject_invalid_provider(home, api, node):
    path = home / "sub.txt"
    original = path.read_text()
    try:
        for candidate, _ in invalid_transports("proxies:\n" + node + "\n"):
            path.write_text(candidate)
            with contextlib.closing(http.client.HTTPConnection(IP, api, timeout=3)) as control:
                control.request("PUT", "/providers/proxies/sub")
                response = control.getresponse()
                assert response.status == 503, (response.status, response.read())
    finally:
        path.write_text(original)
    print("Invalid Trojan and Vision provider updates rejected")


def validate_mux(root, cfg):
    for protocol, padding, only_tcp, expected in [
        ("smux", "false", False, "incompatible with sing-mux"),
        ("muxcool", "true", False, "padding' is sing-mux only"),
        ("muxcool", "false", False, None),
        ("muxcool", "false", True, "Vision Mux.Cool only supports UDP"),
    ]:
        home = root / f"validation-{protocol}-{padding}-{only_tcp}"
        home.mkdir()
        path = home / "config.yaml"
        opts = (", packet-encoding: xudp, smux: {enabled: true, "
                f"protocol: {protocol}, only-tcp: {str(only_tcp).lower()}, padding: {padding}}}")
        path.write_text("tun: {enable: false}\n" + cfg.replace("type: vless", "type: vless" + opts))
        result = subprocess.run([MEOWZ, "-t", "-d", home, "-f", path], cwd=home,
                                env=dict(os.environ, HOME=str(home), MIHOMO_DIR=str(home)),
                                capture_output=True, timeout=10)
        if expected:
            assert result.returncode != 0 and expected.encode() in result.stdout + result.stderr
        else:
            assert result.returncode == 0
    print("Vision mux validation OK")


def compare_fragment(root, binary, relay, origin, uid, sid, public, cert, fp):
    # Observe TLS record boundaries before forwarding the bytes unchanged.
    samples = []

    class Meter(socketserver.BaseRequestHandler):
        def handle(self):
            client = self.request
            client.settimeout(8)
            with socket.create_connection((IP, relay), timeout=8) as upstream, contextlib.suppress(OSError, EOFError):
                sizes = []
                hello = bytearray()
                while len(hello) < 4 or len(hello) < 4 + int.from_bytes(hello[1:4], "big"):
                    header = exact(client, 5)
                    assert header[0] == 22
                    data = exact(client, int.from_bytes(header[3:], "big"))
                    sizes.append(len(data))
                    hello.extend(data)
                    upstream.sendall(header + data)
                samples.append(sizes)
                while True:
                    readable, _, _ = select.select([client, upstream], [], [], 8)
                    if not readable:
                        return
                    for source in readable:
                        data = source.recv(65536)
                        if not data:
                            return
                        (upstream if source == client else client).sendall(data)

    with socketserver.ThreadingTCPServer((IP, 0), Meter) as meter:
        meter.daemon_threads = True
        threading.Thread(target=meter.serve_forever, daemon=True).start()
        try:
            failures = []
            for enabled in (False, True):
                mixed = port()
                stream = {"network": "tcp", "security": "reality",
                          "realitySettings": {"fingerprint": fp, "serverName": "cover.invalid",
                                              "password": public, "shortId": sid}}
                if enabled:
                    stream["finalmask"] = {"tcp": [{"type": "fragment", "settings": {
                        "packets": "tlshello", "lengths": ["10-20"], "delays": ["0"]}}]}
                cfg = {"inbounds": [{"listen": IP, "port": mixed, "protocol": "http"}],
                       "outbounds": [{"protocol": "vless", "settings": {
                           "address": IP, "port": meter.server_address[1], "id": str(uid),
                           "encryption": "none", "flow": "xtls-rprx-vision"}, "streamSettings": stream}]}
                with core(binary, root / f"fragment-{enabled}", cfg, mixed):
                    for _ in range(3):
                        before = len(samples)
                        conn = http.client.HTTPSConnection(IP, mixed, timeout=8,
                            context=ssl.create_default_context(cafile=str(cert)))
                        conn.set_tunnel(IP, origin)
                        try:
                            conn.request("GET", "/")
                            result = conn.getresponse()
                            assert result.status == 200 and b"s_server" in result.read()
                        except (OSError, http.client.HTTPException) as exc:
                            failures.append((enabled, type(exc).__name__))
                            break
                        finally:
                            conn.close()
                            for sizes in samples[before:]:
                                print(f"fragment={enabled} records={len(sizes)} payload={sum(sizes)} max={max(sizes)}", flush=True)
                        assert len(samples) > before
                        assert all((len(row) > 1 and max(row) <= 20) if enabled else len(row) == 1
                                   for row in samples[before:])
            if failures:
                raise RuntimeError(f"FinalMask HTTPS failures: {failures}")
        finally:
            meter.shutdown()


def run(root, options):
    cert, key = root / "cert.pem", root / "key.pem"
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                    "-days", "1", "-subj", "/CN=localhost", "-addext",
                    "subjectAltName=IP:127.0.0.1,DNS:cover.invalid",
                    "-keyout", key, "-out", cert], check=True, stderr=subprocess.DEVNULL)
    secret = subprocess.check_output(["openssl", "genpkey", "-algorithm", "X25519"])
    def raw(*args):
        der = subprocess.check_output(["openssl", "pkey", "-outform", "DER", *args], input=secret)
        return base64.urlsafe_b64encode(der[-32:]).decode().rstrip("=")

    uid, sid = uuid.uuid4(), os.urandom(8).hex()
    relay, origin, cover = port(), port(), port()
    server = f"""
listeners:
  - name: inbound
    type: vless
    udp: true
    listen: {IP}
    port: {relay}
    reality-config:
      dest: "{IP}:{cover}"
      private-key: "{raw()}"
      short-id: ["{sid}"]
      server-names: ["cover.invalid"]
    users:
      - {{username: local, uuid: "{uid}", flow: xtls-rprx-vision}}
rules: ["IP-CIDR,127.0.0.1/32,DIRECT,no-resolve", "MATCH,REJECT"]
"""
    server_binary = MEOWZ
    if options.xray:
        server_binary = Path(os.environ["TEST_XRAY"]).resolve()
        server = {
            "inbounds": [{"listen": IP, "port": relay, "protocol": "vless",
                          "settings": {"decryption": "none", "clients": [
                              {"id": str(uid), "flow": "xtls-rprx-vision"}]},
                          "streamSettings": {"network": "tcp", "security": "reality",
                                             "realitySettings": {
                                                 "target": f"{IP}:{cover}", "serverNames": ["cover.invalid"],
                                                 "privateKey": raw(), "shortIds": [sid]}}}],
            "outbounds": [{"protocol": "blackhole", "tag": "deny"},
                          {"protocol": "freedom", "tag": "local", "settings": {
                              "finalRules": [{"action": "allow", "ip": [IP + "/32"]}]}}],
            "routing": {"rules": [{"type": "field", "ip": [IP + "/32"], "outboundTag": "local"}]},
        }
        if options.faults:
            access = root / "server" / "access.log"
            server["log"] = {"access": str(access)}
            server["routing"]["rules"].insert(0, {"type": "field", "network": "udp",
                                                  "port": "443", "outboundTag": "deny"})
    # Serve concurrent REALITY cover connections independently from inner HTTPS.
    def endpoint(address):
        return subprocess.Popen(["openssl", "s_server", "-accept", f"{IP}:{address}", "-www",
                                 "-cert", cert, "-key", key, "-quiet"],
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(cert, key)
    tls.set_alpn_protocols(["h2", "http/1.1"])

    class Cover(socketserver.BaseRequestHandler):
        def handle(self):
            self.request.settimeout(4)
            with contextlib.suppress(OSError), tls.wrap_socket(self.request, server_side=True) as conn:
                conn.recv(4096)

    with endpoint(origin) as https, socketserver.ThreadingTCPServer((IP, cover), Cover) as camouflage:
        camouflage.daemon_threads = True
        threading.Thread(target=camouflage.serve_forever, daemon=True).start()
        try:
            with contextlib.ExitStack() as stack:
                def start_server():
                    stack.enter_context(core(server_binary, root / "server", server, relay))
                start_server()
                if options.fragment:
                    return compare_fragment(root, Path(os.getenv("TEST_XRAY_CLIENT", server_binary)).resolve(), relay, origin, uid, sid, raw("-pubout"), cert, options.fp)
                for binary in {"mihomo": MIHOMO, "meowz": MEOWZ}.values():
                    if options.client and binary != (MIHOMO if options.client == "mihomo" else MEOWZ):
                        continue
                    for uri in ((False,) if options.mux else (False, True)):
                        mixed, api, dns = port(), port(), port()
                        home = root / f"{binary.name}-{'base64' if uri else 'yaml'}"
                        extra = ""
                        if options.mux:
                            extra = (", packet-encoding: xudp, smux: {enabled: true, "
                                     f"protocol: {options.mux}, padding: false}}")
                        cfg = f"""
mixed-port: {mixed}
mode: rule
dns:
  enable: true
  listen: {IP}:{dns}
  ipv6: false
  enhanced-mode: fake-ip
  fake-ip-range: 198.18.0.1/16
  default-nameserver: [{IP}]
  nameserver: ["{IP}:{origin}"]
external-controller: {IP}:{api}
proxies:
  - {{name: node, type: vless, udp: true{extra}, server: {IP}, port: {relay}, uuid: "{uid}", network: tcp, tls: true, client-fingerprint: edge, servername: cover.invalid, flow: xtls-rprx-vision, reality-opts: {{public-key: "{raw("-pubout")}", short-id: "{sid}"}}}}
proxy-groups:
  - {{name: group, type: select, proxies: [node]}}
rules: ["IP-CIDR,127.0.0.1/32,group,no-resolve", "MATCH,REJECT"]
"""
                        if options.hybrid:
                            cfg = cfg.replace("reality-opts: {", "reality-opts: {support-x25519mlkem768: true, ")
                        cfg = cfg.replace("fingerprint: edge", "fingerprint: " + options.fp)
                        if binary == MEOWZ and not uri and not options.mux:
                            validate_mux(root, cfg)
                        if uri:
                            provider_node = next(line for line in cfg.splitlines() if "type: vless" in line)
                            link = (f"vless://{uid}@{IP}:{relay}?security=reality&type=tcp&"
                                    f"fp=edge&flow=xtls-rprx-vision&sni=cover.invalid&pbk={raw('-pubout')}&sid={sid}#node")
                            link = link.replace("fp=edge", "fp=" + options.fp)
                            if options.hybrid:
                                link = link.replace("&sid=", "&support-x25519mlkem768=true&sid=")
                            data = base64.b64encode(link.encode()).decode()
                            cfg = cfg.split("\nproxies:")[0] + f"""
proxy-providers:
  sub: {{type: file, path: ./sub.txt}}
proxy-groups:
  - {{name: group, type: select, use: [sub]}}
rules: ["IP-CIDR,127.0.0.1/32,group,no-resolve", "MATCH,REJECT"]
"""
                        print(home.name, flush=True)
                        if uri:
                            home.mkdir()
                            (home / "sub.txt").write_text(data)
                        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as upstream, contextlib.ExitStack() as clients:
                            upstream.bind((IP, 0))
                            if options.faults:
                                cfg = cfg.replace(f'nameserver: ["{IP}:{origin}"]',
                                    f'nameserver: ["{IP}:{upstream.getsockname()[1]}"]\n  fake-ip-filter: ["outage.invalid"]')
                            clients.enter_context(core(binary, home, cfg, mixed))
                            # mihomo opens its listener before tunnel.OnRunning().
                            time.sleep(0.25)
                            fake_dns(dns)
                            if options.faults:
                                dns_recovery(dns, upstream)
                            if options.udp or options.faults:
                                if options.faults:
                                    offset = access.stat().st_size if access.exists() else 0
                                    udp_echo(mixed, True, options.same_socket)
                                    assert b"udp:127.0.0.1:443 [deny]" in access.read_bytes()[offset:]
                                    print("Xray UDP/443 deny confirmed", flush=True)
                                if not options.same_socket:
                                    udp_echo(mixed)
                            for attempt in range(2):
                                ctx = ssl.create_default_context(cafile=str(cert))
                                tries = 3 if options.faults and attempt else 1
                                for retry in range(tries):
                                    conn = http.client.HTTPSConnection(IP, mixed, timeout=6, context=ctx)
                                    conn.set_tunnel(IP, origin)
                                    try:
                                        conn.connect()
                                        break
                                    except (OSError, http.client.HTTPException) as exc:
                                        conn.close()
                                        if retry + 1 == tries:
                                            raise
                                        print(f"post-restart attempt {retry + 1}: {type(exc).__name__}", flush=True)
                                        time.sleep(.25)
                                if not attempt:
                                    if binary == MEOWZ and not (options.mux or options.faults):
                                        if uri:
                                            reject_invalid_provider(home, api, provider_node)
                                        else:
                                            reject_invalid_reload(home, api)
                                        conn.request("GET", "/")
                                        response = conn.getresponse()
                                        assert response.status == 200 and b"s_server" in response.read()
                                    if options.faults:
                                        stack.close()
                                        try:
                                            conn.request("GET", "/")
                                            conn.getresponse()
                                        except (OSError, http.client.HTTPException):
                                            pass
                                        else:
                                            raise AssertionError("stream survived relay shutdown")
                                        start_server()
                                        print("relay restarted with client still running")
                                    conn.close()
                                    continue
                                control = http.client.HTTPConnection(IP, api, timeout=2)
                                control.request("GET", "/connections")
                                rows = json.load(control.getresponse())["connections"]
                                control.close()
                                assert any("node" in r["chains"] and "group" in r["chains"]
                                           and r["rule"].lower().replace("-", "") == "ipcidr"
                                           for r in rows), [(r["chains"], r["rule"]) for r in rows]
                                conn.request("GET", "/")
                                response = conn.getresponse()
                                assert response.status == 200 and b"s_server" in response.read()
                                conn.close()
                                print("Fake-IP, TLS, reconnect, IP-CIDR, group, node, HTTPS OK")
        finally:
            camouflage.shutdown()
            https.terminate()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--same-socket", action="store_true", help="reuse UDP source port after denied UDP/443")
    parser.add_argument("--faults", action="store_true", help="Xray restart, DNS loss, UDP/443 block and size cutoff")
    parser.add_argument("--fragment", action="store_true", help="compare Xray client with and without FinalMask")
    parser.add_argument("--hybrid", action="store_true")
    parser.add_argument("--fp", choices=["edge", "chrome"], default="edge")
    parser.add_argument("--xray", action="store_true", help="use TEST_XRAY as server")
    parser.add_argument("--udp", action="store_true")
    parser.add_argument("--client", choices=["mihomo", "meowz"])
    parser.add_argument("--mux", choices=["smux", "muxcool"], help="experimental YAML probe")
    with tempfile.TemporaryDirectory() as directory:
        options = parser.parse_args()
        if options.same_socket:
            options.faults = True
        if options.fragment or options.faults:
            options.xray = True
        run(Path(directory), options)
