"""One-node smart-ru-lite prototype. No installation or writes to MIHOMO_DIR."""
import argparse
import contextlib
import ipaddress
import json
import os
from pathlib import Path
import re
import select
import shutil
import socket
import struct
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
CFG = Path(os.getenv("MIHOMO_DIR", "/opt/homebrew/etc/mihomo")).resolve()
LOCAL = ROOT / "target/sb-lab/sing-box/1.14.9/bin/sing-box"
SB = os.getenv("SING_BOX") or shutil.which("sing-box") or str(LOCAL)
LO = "127.0.0.1"
NL = "nl"
NODE_NAME = os.getenv("PROBE_NODE", "🇳🇱 ⚡ Нидерланды")
MAIN = "Зарубежные сайты"
AUTO = "⚡ Авто (лучший пинг)"


def run(args, cwd=None):
    result = subprocess.run(args, cwd=cwd, capture_output=True, timeout=30)
    if result.returncode:
        # Never echo subscription fields or raw tool output containing addresses.
        raise RuntimeError(f"{Path(args[0]).name} {args[1]} failed ({result.returncode})")
    return result.stdout


def yaml(path):
    code = "print JSON.generate(YAML.safe_load(File.read(ARGV[0]), [], [], true))"
    return json.loads(run(["/usr/bin/ruby", "-ryaml", "-rjson", "-e", code, str(path)]))


def node(cfg):
    matches = [p for p in cfg["proxies"] if p["name"] == NODE_NAME]
    if len(matches) != 1:
        raise ValueError("Укажите точное уникальное имя узла через PROBE_NODE")
    n = matches[0]
    if (n["type"], n["network"], n["tls"]) != ("vless", "tcp", True) or n.get("dialer-proxy"):
        raise ValueError("Поддержан только одиночный VLESS TCP Reality")
    reality = n["reality-opts"]
    mux = n.get("smux", {})
    out = dict(type="vless", tag=NL, server=n["server"], server_port=n["port"],
               uuid=n["uuid"], domain_resolver="bootstrap", packet_encoding=n.get("packet-encoding", "xudp"),
               tls=dict(enabled=True, server_name=n["servername"],
                        utls=dict(enabled=True, fingerprint=n["client-fingerprint"]),
                        reality=dict(enabled=True, public_key=reality["public-key"],
                                     short_id=reality["short-id"])))
    if n.get("flow"):
        out["flow"] = n["flow"]
    if mux.get("enabled"):
        out["multiplex"] = dict(enabled=True, protocol=mux["protocol"],
                                padding=mux.get("padding", False),
                                max_connections=mux["max-connections"])
    return out


def rule_sets(cfg, work):
    sets = []
    for tag, provider in cfg["rule-providers"].items():
        src = (CFG / provider["path"]).resolve()
        if src.parent != CFG / "rule-sets" or not re.fullmatch(r"[a-zA-Z0-9_-]+", tag):
            raise ValueError("Неожиданный путь набора правил")
        behavior = provider["behavior"]
        if behavior == "classical":
            lines = yaml(src)["payload"]
            if not all(s.startswith("PROCESS-NAME,") for s in lines):
                raise ValueError("Неизвестный тип classical")
            rules = [{"process_name": [s.split(",", 1)[1] for s in lines]}]
        else:
            txt = work / (tag + ".txt")
            run(["mihomo", "convert-ruleset", behavior, "mrs", str(src), str(txt)], work)
            lines = txt.read_text().splitlines()
            if behavior == "ipcidr":
                rules = [{"ip_cidr": lines}]
            elif behavior == "domain":
                if any("*" in n or n.startswith(".") for n in lines):
                    raise ValueError("Неизвестный шаблон MRS")
                # Separate rules: exact domains OR suffix matches.
                rules = [{"domain": [n for n in lines if not n.startswith("+.")]},
                         {"domain_suffix": [n[2:] for n in lines if n.startswith("+.")]}]
                rules = [r for r in rules if any(r.values())]
            else:
                raise ValueError("Неизвестный тип MRS")
        source = work / (tag + ".json")
        source.write_text(json.dumps(dict(version=3, rules=rules)))
        binary = work / (tag + ".srs")
        run([SB, "rule-set", "compile", str(source), "-o", str(binary)], work)
        sets.append(dict(type="local", tag=tag, format="binary", path=str(binary)))
    return sets


def condition(kind, value):
    if kind == "DST-PORT":
        if "-" in value:
            return dict(port_range=value.replace("-", ":"))
        return dict(port=int(value))
    if kind == "PROCESS-NAME-REGEX":
        # Restrict the regular expression to the basename, not its parent folders.
        pat = value.removeprefix("(?i)").replace(".*", "[^/]*")
        return dict(process_path_regex="(?i)/[^/]*" + pat + "[^/]*$")
    key = {"RULE-SET": "rule_set", "IP-CIDR": "ip_cidr", "NETWORK": "network",
           "DOMAIN-SUFFIX": "domain_suffix", "DOMAIN-KEYWORD": "domain_keyword",
           "DOMAIN": "domain"}[kind]
    return {key: value}


def routing(lines):
    rules = [dict(port=53, action="hijack-dns"),
             dict(network="tcp", port=[443, 8443], action="sniff", sniffer=["tls"]),
             dict(network="tcp", port=[80], port_range=["8080:8880"], action="sniff", sniffer=["http"])]
    for line in lines:
        expr, target = line.removesuffix(",no-resolve").rsplit(",", 1)
        if expr == "MATCH":
            if line != lines[-1]:
                raise ValueError("MATCH должен завершать список")
            return dict(rules=rules, final=target, auto_detect_interface=True,
                        default_domain_resolver="real")
        kind, val = expr.split(",", 1)
        if kind in ("AND", "OR"):
            parts = val[2:-2].split("),(")
            match = dict(type="logical", mode=kind.lower(),
                         rules=[condition(*p.split(",", 1)) for p in parts])
        else:
            match = condition(kind, val)
        rules.append(dict(**match, action="route", outbound=target))
    raise ValueError("Нет MATCH")


def dns(cfg):
    filters = []
    for pattern in cfg["dns"]["fake-ip-filter"]:
        prefix = r"(^|\.)" if pattern.startswith("+.") else "^"
        filters.append(prefix + re.escape(pattern.removeprefix("+.")).replace(r"\*", "[^.]+") + "$")
    servers = [dict(type="udp", tag="bootstrap", server="1.1.1.1"),
               dict(type="udp", tag="ru", server="77.88.8.8"),
               dict(type="https", tag="real", server="cloudflare-dns.com", domain_resolver="bootstrap"),
               dict(type="fakeip", tag="fake", inet4_range="198.18.0.0/16")]
    rules = []
    if cfg.get("hosts"):
        servers.append(dict(type="hosts", tag="local", predefined=cfg["hosts"]))
        rules.append(dict(domain=list(cfg["hosts"]), action="route", server="local"))
    rules.extend([dict(domain_regex=filters, action="route", server="real"),
                  dict(inbound="tun-in", query_type="A", action="route", server="fake"),
                  dict(domain_suffix=["ru", "su", "xn--p1ai"], action="route", server="ru")])
    return dict(servers=servers, rules=rules, final="real", strategy="ipv4_only")


def build(cfg, work):
    route = routing(cfg["rules"])
    route["rule_set"] = rule_sets(cfg, work)
    out = [dict(type="direct", tag="DIRECT"), node(cfg)]
    for group in cfg["proxy-groups"]:
        options = [NL] if group["name"] == AUTO else list(group["proxies"])
        if group.get("include-all") and NL not in options:
            options.append(NL)
        default = NL if group["name"] == MAIN else options[0]
        out.append(dict(type="selector", tag=group["name"], outbounds=options, default=default))
    tun = dict(type="tun", tag="tun-in", address=["172.30.254.1/30"], stack="mixed",
               auto_route=True, strict_route=True)
    return dict(log=dict(level="error"), dns=dns(cfg), route=route, outbounds=out, inbounds=[tun])


def write_config(work, config):
    (work / "config.json").write_text(json.dumps(config, ensure_ascii=False))
    result = subprocess.run([SB, "check", "-c", "config.json"], cwd=work, capture_output=True)
    if result.returncode:
        raise RuntimeError("sing-box check не прошёл")


def listener():
    sock = socket.socket()
    sock.bind((LO, 0))
    sock.listen()
    return sock


def baseline(cfg, work, port):
    # Only import named sections, no TUN, API, UI, scheduled checks or live cache.
    base = {key: cfg[key] for key in ("dns", "sniffer", "rules", "hosts", "proxy-groups")}
    base["dns"].pop("listen", None)
    base["find-process-mode"] = "off"
    base["mixed-port"] = port
    base["allow-lan"] = False
    base["log-level"] = "error"
    base["proxies"] = [next(p for p in cfg["proxies"] if p["name"] == NODE_NAME)]
    for group in base["proxy-groups"]:
        if group["name"] == MAIN:
            group["proxies"] = [base["proxies"][0]["name"], AUTO, "DIRECT"]
            group.pop("include-all", None)
        if group["name"] == AUTO:
            group.clear()
            group.update(type="select", name=AUTO, proxies=[base["proxies"][0]["name"]])
    base["rule-providers"] = {}
    for name, provider in cfg["rule-providers"].items():
        src = (CFG / provider["path"]).resolve()
        dest = work / src.name
        shutil.copyfile(src, dest)
        base["rule-providers"][name] = dict(type="file", path="./"+dest.name,
                                             behavior=provider["behavior"], format=provider["format"])
    (work / "config.yaml").write_text(json.dumps(base, ensure_ascii=False))
    run(["mihomo", "-t", "-d", str(work)], work)
    return ["mihomo", "-d", str(work)]


@contextlib.contextmanager
def isolated(work, config, reference=None, dns_port=None):
    with listener() as temp:
        port = temp.getsockname()[1]
    if reference is None:
        config["inbounds"] = [dict(type="mixed", tag="lab", listen=LO, listen_port=port)]
        if dns_port is not None:
            config["inbounds"].append(dict(type="direct", tag="tun-in", listen=LO,
                                           listen_port=dns_port, network="udp", override_port=53))
        config["route"]["auto_detect_interface"] = False
        write_config(work, config)
        command = [SB, "run", "-c", "config.json"]
    else:
        command = baseline(reference, work, port)
    env = dict(os.environ, GOGC="50", GOMEMLIMIT="64MiB", HOME=str(work))
    with (work / "runtime.log").open("wb") as log:
        proc = subprocess.Popen(command, cwd=work, env=env,
                                stdout=log, stderr=subprocess.STDOUT)
    try:
        for _ in range(100):
            if proc.poll() is not None:
                raise RuntimeError("Ядро не запустилось")
            try:
                with socket.create_connection((LO, port), timeout=.2):
                    break
            except OSError:
                time.sleep(.05)
        else:
            raise RuntimeError("Локальный порт недоступен")
        yield proc, port
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=4)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def fake_ip(port, host):
    # A query to the test DNS inbound. Validate the response before reusing its IP.
    question = b"".join(bytes([len(label)]) + label.encode() for label in host.split("."))
    packet = struct.pack("!6H", 42, 256, 1, 0, 0, 0) + question + b"\0\0\1\0\1"
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.settimeout(3)
        sock.connect((LO, port))
        sock.send(packet)
        response = sock.recv(2048)
    ident, flags, _, answers, _, _ = struct.unpack("!6H", response[:12])
    address = ipaddress.ip_address(response[-4:])
    if ident != 42 or flags & 15 or answers != 1 or address not in ipaddress.ip_network("198.18.0.0/16"):
        raise RuntimeError("DNS не вернул ожидаемый Fake-IP")
    return str(address)


def test_routes(config, work):
    # Each outbound becomes a separate loopback HTTP proxy. Never forward the CONNECT.
    with contextlib.ExitStack() as stack:
        sockets = {}
        for out in config["outbounds"]:
            tag = out["tag"]
            sock = stack.enter_context(listener())
            sockets[sock] = tag
            out.clear()
            out.update(type="http", tag=tag, server=LO, server_port=sock.getsockname()[1])
        cases = [
            ("192.168.1.1", 9443, "DIRECT"),
            ("17.10.0.1", 9443, "DIRECT"),
            ("www.gstatic.com", 5223, "DIRECT"),
            ("www.gstatic.com", 5229, "DIRECT"),
            ("www.youtube.com", 443, "📺 YouTube"),
            ("media.googlevideo.com", 9443, "📺 YouTube"),
            ("discord.com", 9443, "Discord"),
            ("telegram.org", 9443, "Telegram"),
            ("91.108.4.1", 9443, "Telegram"),
            ("gemini.google.com", 9443, "AI"),
            ("openai.com", 9443, "AI"),
            ("example.ru", 9443, "Российские сайты"),
            ("example.su", 9443, "Российские сайты"),
            ("example.xn--p1ai", 9443, "Российские сайты"),
            ("example.invalid", 9443, "DIRECT"),
            ("tracker.opentrackr.org", 9443, "🧲 Торрент"),
            ("ads.vk.com", 9443, "Российские сайты"),
            ("www.gstatic.com", 443, MAIN),
        ]
        failed = 0
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as udp:
            udp.bind((LO, 0))
            dns_port = udp.getsockname()[1]
        with isolated(work, config, dns_port=dns_port) as (_, port):
            for domain, target in [("example.ru", "Российские сайты"), ("www.youtube.com", "📺 YouTube")]:
                cases.append((fake_ip(dns_port, domain), 9443, target))
            for host, dst, expected in cases:
                with socket.create_connection((LO, port), timeout=3) as client:
                    client.sendall(f"CONNECT {host}:{dst} HTTP/1.1\r\nHost: {host}:{dst}\r\n\r\n".encode())
                    ready, _, _ = select.select(list(sockets), [], [], 3)
                    actual = "timeout"
                    if ready:
                        sock = ready[0]
                        actual = sockets[sock]
                        with sock.accept()[0] as peer:
                            peer.settimeout(2)
                            peer.recv(4096)
                            peer.sendall(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                    if actual != expected:
                        print(f"{host}:{dst} expected {expected}, got {actual}")
                        failed += 1
        print(f"Маршруты: {len(cases)-failed}/{len(cases)}")
        if failed:
            raise RuntimeError("Расхождение маршрутов")


def probe(config, work, reference=None):
    print("sing-box" if reference is None else "mihomo", flush=True)
    with isolated(work, config, reference) as (proc, port):
        time.sleep(2)
        def memory():
            result = run(["/usr/bin/vmmap", "-summary", str(proc.pid)])
            m = re.search(rb"Physical footprint:\s+([0-9.]+[KMG])", result)
            print("Footprint:", m[1].decode() if m else "нет данных")
        memory()
        for _ in range(3):
            result = subprocess.run(["/usr/bin/curl", "-q", "--proxy", f"http://{LO}:{port}",
                                     "--noproxy", "", "-s", "--max-time", "12", "-o", "/dev/null",
                                     "-w", "%{http_code} %{time_total}", "https://www.gstatic.com/generate_204"],
                                    capture_output=True, text=True)
            print("Google 204:", result.stdout, "curl", result.returncode, flush=True)
            if result.returncode or not result.stdout.startswith("204 "):
                details = (work / "runtime.log").read_text(errors="replace").lower()
                keys = ["dns", "lookup", "exchange", "timeout", "deadline", "tls", "handshake",
                        "vless", "reality", "multiplex", "dial tcp", "refused", "reset", "eof",
                        "certificate", "unexpected", "unsupported", "invalid", "no such host"]
                print("Диагностика:", [key for key in keys if key in details])
                raise RuntimeError("Проверка соединения не прошла")
        memory()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["check", "test", "probe", "compare"], nargs="?", default="check")
    args = parser.parse_args()
    os.umask(0o077)
    if (CFG / "preset.txt").read_text().strip() != "smart-ru-lite":
        raise ValueError("Нужен smart-ru-lite")
    with tempfile.TemporaryDirectory(prefix="sb-probe-") as tmp:
        work = Path(tmp)
        cfg = yaml(CFG / "config.yaml")
        config = build(cfg, work)
        write_config(work, config)
        print(f"TUN check OK, правил {len(cfg['rules'])}, наборов {len(config['route']['rule_set'])}")

        if args.action == "test":
            test_routes(config, work)
        elif args.action in ("probe", "compare"):
            probe(config, work)
            if args.action == "compare":
                probe(config, work, cfg)


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError, ValueError, KeyError, subprocess.TimeoutExpired) as exc:
        raise SystemExit(str(exc) if isinstance(exc, RuntimeError) or type(exc) is ValueError
                         else f"Не удалось выполнить проверку ({type(exc).__name__})")
