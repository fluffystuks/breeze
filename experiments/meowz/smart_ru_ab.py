"""Prepare and compare full smart-ru profiles on macOS."""
import argparse
from contextlib import contextmanager
import getpass
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import socket
import struct
from statistics import median
import subprocess
import sys
import tempfile
import time
from urllib.parse import quote, urlsplit
from uuid import uuid4

from guest import PORT, Usage, api, snapshot
from compare import export, run
from switch import check_idle, interfaces
from routes import port, running


CORE_NAMES = ("mihomo", "meowz")
MIXED = 17890
NODE = "sample"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.sha256(stream.read()).hexdigest()


def write_json(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n")


@contextmanager
def report_directory(path):
    path.mkdir(mode=0o700)
    print(f"Отчёт прогона: {path}", flush=True)
    uid, gid = (os.environ.get(key, "") for key in ("SUDO_UID", "SUDO_GID"))
    if os.geteuid() != 0 or not uid.isdecimal() or not gid.isdecimal() or int(uid) == 0:
        yield
        return

    owner = (int(uid), int(gid))
    report_fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        yield
    finally:
        try:
            for _, _, files, folder_fd in os.fwalk(".", topdown=False, dir_fd=report_fd):
                for filename in files:
                    os.chown(filename, *owner, dir_fd=folder_fd, follow_symlinks=False)
                os.fchown(folder_fd, *owner)
        except OSError as error:
            print(f"Не удалось передать владельцу доступ к отчёту {path}: {error}", file=sys.stderr)
        else:
            print(f"Отчёт доступен без sudo: {path}", flush=True)
        finally:
            os.close(report_fd)


@contextmanager
def capture_dns(args):
    if not args.dns_capture:
        yield
        return
    log_path = args.output / "dns-capture.log"
    capture = args.output / "dns-capture.pcapng"
    packet_filter = f"port 53 and (host {args.dns_server} or host 198.18.0.2)"
    with log_path.open("wb") as log, subprocess.Popen(
        ["/usr/sbin/tcpdump", "-n", "-U", "-s", "0", "-i", "pktap,all", "-w", capture, packet_filter],
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=log, start_new_session=True,
    ) as process:
        try:
            deadline = time.monotonic() + 5
            while process.poll() is None and time.monotonic() < deadline:
                if b"listening on " in log_path.read_bytes():
                    break
                time.sleep(.05)
            else:
                raise RuntimeError(f"Захват DNS не запустился. См. {log_path}")
            print(f"Захват DNS: {capture}", flush=True)
            yield
            if process.poll() is not None:
                raise RuntimeError(f"Захват DNS остановился до окончания прогона. См. {log_path}")
        finally:
            if process.poll() is None:
                process.send_signal(signal.SIGINT)
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


def prepare(args):
    with tempfile.TemporaryDirectory(prefix="smart-ru-source-") as directory:
        tmp = Path(directory).resolve()
        configs = export(tmp, "export_full_smart_ru",
                         extra_env={"MEOW_AB_RULES": str(args.rules.resolve(strict=True))})
        profiles = {name: json.loads((configs / f"{name}.json").read_text()) for name in CORE_NAMES}
        providers = profiles["mihomo"]["rule-providers"]
        lists = tmp / "rule-sets"
        lists.mkdir()
        sources = {}
        for name, spec in providers.items():
            source = spec["url"]
            filename = f"{name}.{spec['format']}"
            path = lists / filename
            subprocess.run(["/usr/bin/curl", "-q", "--fail", "--silent", "--show-error",
                            "--location", "--proto", "=https", "--proto-redir", "=https",
                            "--retry", "2", "--max-time", "25", "--output", path, source],
                           check=True)
            data = path.read_bytes()
            if ((spec["format"] == "mrs" and not data.startswith(b"\x28\xb5\x2f\xfd"))
                    or (spec["format"] == "yaml" and not re.search(rb"(?m)^payload:", data))):
                raise ValueError(f"{name}: unexpected list format")
            sources[name] = {"url": source, "file": filename, "bytes": len(data),
                             "sha256": digest(path)}

        args.output.mkdir(mode=0o700)
        write_json(args.output / "lists.json", sources)
        for name, cfg in profiles.items():
            home = args.output / name
            shutil.copytree(lists, home / "rule-sets")
            for key, spec in cfg["rule-providers"].items():
                spec.pop("url")
                spec.pop("interval")
                spec.update(type="file", path=f"./rule-sets/{sources[key]['file']}")
            cfg.pop("external-ui")
            cfg.pop("external-ui-url")
            cfg.update({"external-controller": f"127.0.0.1:{PORT}", "mixed-port": MIXED,
                        "log-level": "info"})
            path = home / "config.yaml"
            write_json(path, cfg)
            validation(home, getattr(args, name), path, args.output / f"{name}.check.log")
            print(f"{name}: -t OK", flush=True)


def validation(home, binary, path, log):
    result = run(home, binary, "-t", "-d", home, "-f", path)
    log.write_text(result.stdout)
    if result.returncode:
        raise RuntimeError(f"Configuration check failed. See {log}")


def select_groups(cfg):
    choices = {}
    for group in cfg["proxy-groups"]:
        name = group["name"]
        if group["type"] == "select":
            target = NODE if name == cfg["proxy-groups"][0]["name"] else group["proxies"][0]
            api(PORT, "/proxies/" + quote(name, safe=""), {"name": target})
            choices[name] = target
    actual = api(PORT)
    for name, choice in choices.items():
        if actual[name]["now"] != choice:
            raise RuntimeError(f"Unexpected selection in {name}")
    return {name: actual[name]["now"] for name in choices}


def check_lists(profile, core_names=CORE_NAMES):
    sources = json.loads((profile / "lists.json").read_text())
    for name in core_names:
        home = profile / name
        cfg = json.loads((home / "config.yaml").read_text())
        if set(cfg["rule-providers"]) != set(sources):
            raise ValueError(f"{name}: provider set changed")
        for key, item in sources.items():
            spec = cfg["rule-providers"][key]
            if (spec["type"] != "file" or spec["path"] != f"./rule-sets/{item['file']}"
                    or digest(home / spec["path"]) != item["sha256"]):
                raise ValueError(f"{name}: list mismatch for {key}")
    if len(core_names) == 1:
        return sources
    reference, candidate = [json.loads((profile / n / "config.yaml").read_text()) for n in core_names]
    if any(reference[key] != candidate[key] for key in ("rules", "rule-providers", "tun", "dns", "ipv6")):
        raise ValueError("Profiles disagree on rules, providers, TUN or DNS")
    return sources


TRACE_URL = "https://www.cloudflare.com/cdn-cgi/trace"
EXCEPTION_URL = "https://api.ipify.org/"
SECOND_QUIC_URL = "https://icanhazip.com/"
IPV6_URL = "https://api6.ipify.org/"
IPV6_OBSERVERS = (IPV6_URL, "https://6.ident.me/", "https://ipv6.icanhazip.com/")
CASES = (
    ("ru", "https://ya.ru/", 4, "tcp", "DIRECT"),
    ("foreign-youtube", "https://www.youtube.com/generate_204", 4, "tcp", NODE),
    ("exception", EXCEPTION_URL, 4, "tcp", "DIRECT"),
    ("foreign-ipv4", TRACE_URL, 4, "tcp", NODE),
    ("foreign-ipv6", IPV6_URL, 6, "tcp", NODE),
    ("foreign-quic", TRACE_URL, 4, "quic", NODE),
)


def address(url, payload):
    if url == TRACE_URL:
        match = re.search(r"(?m)^ip=(\S+)$", payload)
        payload = match[1] if match else ""
    if url not in (TRACE_URL, EXCEPTION_URL, SECOND_QUIC_URL, *IPV6_OBSERVERS):
        return None
    try:
        return str(ipaddress.ip_address(payload.strip()))
    except ValueError:
        return None


def control(curl, url, family, *, socks_port=None, http3=False, diagnostics=None):
    route = ["--proxy", f"socks5h://127.0.0.1:{socks_port}", "--noproxy", ""] if socks_port else [
        "--proxy", "", "--noproxy", "*"]
    proto = ["--http3-only"] if http3 else []
    result = command(curl, "-q", f"-{4 if socks_port else family}", *route, *proto,
                     "--fail", "--silent", "--show-error", "--max-time", "8", "--max-filesize",
                     "4096", "--write-out", "\n%{http_version} %{http_code}", url)
    body, _, protocol = result.stdout.rpartition("\n")
    version, _, status = protocol.partition(" ")
    observed = address(url, body)
    if diagnostics is not None:
        diagnostics.update(curl_exit=result.returncode, http_version=version, http_status=status,
                           curl_error=result.stderr.strip(), observed_ip=observed)
    if (result.returncode == 0 and observed and ipaddress.ip_address(observed).version == family
            and (not http3 or version == "3")):
        return observed
    return None


def preflight(name, binary, home, cfg, node, curl, ipv6_url, report, *,
              second_quic=False, udp_controls=None, https_exits=None, postflight=False):
    controller = port()
    while controller in (PORT, MIXED):
        controller = port()
    mixed = port()
    while mixed in (controller, PORT, MIXED):
        mixed = port()
    profile = dict(cfg, proxies=[dict(node, name=NODE)])
    profile.update(tun={"enable": False}, dns={"enable": False}, rules=[f"MATCH,{NODE}"],
                   **{"proxy-groups": [], "ipv6": True, "mixed-port": mixed,
                      "external-controller": f"127.0.0.1:{controller}"})
    path = home / "preflight.yaml"
    write_json(path, profile)
    checks = {}
    try:
        with running(binary, home, path, controller, mixed):
            checks[TRACE_URL] = {}
            proxy4 = control(curl, TRACE_URL, 4, socks_port=mixed, diagnostics=checks[TRACE_URL])
            if https_exits is not None:
                if proxy4:
                    https_exits.add(proxy4)
                checks["additional_https"] = []
                for _ in range(5):
                    diagnostics = {}
                    ip = control(curl, TRACE_URL, 4, socks_port=mixed, diagnostics=diagnostics)
                    checks["additional_https"].append(diagnostics)
                    if ip:
                        https_exits.add(ip)
                        proxy4 = proxy4 or ip
            if not proxy4 and not postflight:
                attempts = [checks[TRACE_URL], *checks.get("additional_https", [])]
                last = attempts[-1]
                raise RuntimeError(f"{name}: HTTPS через тестовую ноду не прошёл за {len(attempts)} "
                                   f"попыток (последняя curl={last['curl_exit']}, HTTP={last['http_status']}). "
                                   f"TUN не запущен. Подробности в {report}")
            addresses = {TRACE_URL: proxy4}
            if second_quic:
                checks[SECOND_QUIC_URL] = {}
                addresses[SECOND_QUIC_URL] = control(
                    curl, SECOND_QUIC_URL, 4, socks_port=mixed, diagnostics=checks[SECOND_QUIC_URL]
                )
            if ipv6_url:
                # SOCKS connects locally over IPv4 and resolves the IPv6-only name remotely.
                checks[ipv6_url] = {}
                addresses[ipv6_url] = control(curl, ipv6_url, 6, socks_port=mixed,
                                              diagnostics=checks[ipv6_url])
            if udp_controls is not None:
                from transport_controls import socks_quic, socks_stun
                for url in (TRACE_URL, SECOND_QUIC_URL):
                    try:
                        udp_controls[url] = socks_quic(mixed, curl, url, address)
                    except (OSError, ValueError) as error:
                        udp_controls[url] = {"error": str(error)}
                try:
                    udp_controls["stun"] = {"exit": socks_stun(mixed, STUN_HOST, mapped_ip)}
                except (OSError, ValueError) as error:
                    udp_controls["stun"] = {"error": str(error)}
            return addresses
    finally:
        write_json(report, checks)


def command(*args, env=None):
    return subprocess.run(args, text=True, capture_output=True, timeout=10, env=env)


def routes(dns_server=None):
    destinations = [("-inet", "default"), ("-inet6", "default"),
                    ("-inet", "1.1.1.1"), ("-inet", "198.18.0.2"),
                    ("-inet6", "2606:4700:4700::1111")]
    if dns_server:
        family = "-inet" if dns_server.version == 4 else "-inet6"
        destinations.append((family, str(dns_server)))
    result = {}
    for family, target in destinations:
        response = command("route", "-n", "get", family, target)
        result[f"{family} {target}"] = (response.returncode, *(
            line.strip() for line in response.stdout.splitlines()
            if line.strip().startswith(("destination:", "gateway:", "interface:", "flags:"))))
    return result


def route_restored(before, after):
    if before == after:
        return True
    if before[0] != 0 or after[0] != 0:
        return False

    def fields(route):
        return {key: value.strip() for key, _, value in (line.partition(":") for line in route[1:])}

    a, b = fields(before), fields(after)
    flags_a, flags_b = [set(route.get("flags", "").strip("<>").split(",")) for route in (a, b)]
    if "WASCLONED" in flags_a:
        a, b = b, a
        flags_a, flags_b = flags_b, flags_a
    if "WASCLONED" not in flags_b or a.get("destination") != "default":
        return False
    # A lookup can leave a scoped host cache entry for the original default gateway.
    return (bool(a.get("interface") and a.get("gateway"))
            and a["interface"] == b.get("interface") and a["gateway"] == b.get("gateway")
            and flags_b - flags_a <= {"HOST", "WASCLONED", "IFSCOPE", "IFREF"}
            and flags_a - flags_b <= {"STATIC", "PRCLONING"})


def address_class(value, fake_range):
    ip = ipaddress.ip_address(value)
    if ip in fake_range:
        return "fake-ip"
    return "public" if ip.is_global else "non-public"


def dns_command(*args, env=None):
    try:
        return command(*args, env=env)
    except subprocess.TimeoutExpired as error:
        partial = (error.stdout or b"").decode(errors="replace")
        return subprocess.CompletedProcess(args, 124, partial, "\nDNS probe timed out\n")


def system_dns(host, output, fake_range):
    response = dns_command("dscacheutil", "-q", "host", "-a", "name", host)
    (output / "system-dns").write_text(response.stdout + response.stderr)
    records = re.findall(r"(?m)^(ip_address|ipv6_address):[ \t]*(\S+)", response.stdout)
    return {"exit_code": response.returncode, "answer": sorted(
        (kind, addr, address_class(addr, fake_range)) for kind, addr in records)}


def dns_probe(host, output, fake_range, resolver=None, fresh=False):
    try:
        ipaddress.ip_address(host)
    except ValueError:
        pass
    else:
        return {}
    result = {"dig": {}}
    if resolver is None:
        system_host = f"system-{uuid4().hex}.{host}" if fresh else host
        system = system_dns(system_host, output, fake_range)
        system["name"] = system_host
        result["system"] = system
    target = [f"@{resolver}"] if resolver else []
    env = dict(os.environ, HOME=str(output))
    for rr in ("A", "AAAA"):
        for transport, opts in (("udp", ("+notcp", "+ignore")), ("tcp", ("+tcp",))):
            key = f"{rr}-{transport}"
            name = f"{key.lower()}-{uuid4().hex}.{host}" if fresh else host
            response = dns_command("dig", "+time=2", "+tries=1", "+noall", "+comments",
                                   "+answer", "+stats", *opts, *target, name + ".", rr, env=env)
            (output / key).write_text(response.stdout + response.stderr)
            status = re.search(r"status: ([A-Z]+)", response.stdout)
            server = re.search(r"(?m)^;; SERVER: (\S+)", response.stdout)
            answer = [(parts[3], parts[4],
                       address_class(parts[4], fake_range) if parts[3] in ("A", "AAAA") else None)
                      for line in response.stdout.splitlines()
                      if (parts := line.split(maxsplit=4)) and len(parts) == 5
                      and not line.startswith(";") and parts[2] == "IN"]
            result["dig"][key] = {"name": name, "server": server[1] if server else None,
                                  "exit_code": response.returncode,
                                  "status": status[1] if status else None, "answer": sorted(answer)}
    return result


def dns_shape(record):
    # Keep addresses for inspection, but allocation of Fake-IP numbers can differ.
    entries = dict(record["dig"])
    if "system" in record:
        entries["system"] = record["system"]
    return {key: (entry["exit_code"], entry.get("status"),
                  sorted((kind, category or "", "" if category == "fake-ip" else value)
                         for kind, value, category in entry["answer"]))
            for key, entry in entries.items()}


def snapshot_resolv_conf(folder):
    resolv = Path("/etc/resolv.conf")
    if resolv.exists():
        (folder / "resolv.conf").write_bytes(resolv.read_bytes())


def snapshot_trial(folder):
    snapshot(folder)
    snapshot_resolv_conf(folder)


def dns_checks(args, folder, fake_range, warm_name=None):
    folder.mkdir()
    snapshot_resolv_conf(folder)
    host = args.dns_zone or urlsplit(TRACE_URL).hostname
    result = {}
    if warm_name:
        out = folder / "warm-system"
        out.mkdir()
        system = system_dns(warm_name, out, fake_range)
        system["name"] = warm_name
        result["warm_system"] = {"dig": {}, "system": system}
    for label, resolver in (("default", None), ("explicit", args.dns_server)):
        if label == "explicit" and not resolver:
            continue
        out = folder / label
        out.mkdir()
        result[label] = dns_probe(host, out, fake_range, resolver, fresh=bool(args.dns_zone))
    write_json(folder / "results.json", result)
    return result


def compare_dns_checks(folder):
    def healthy(record):
        if "system" in record and (record["system"]["exit_code"] != 0
                                   or not record["system"]["answer"]):
            return False
        return all(entry["exit_code"] == 0 and entry["status"] == "NOERROR"
                   and (key.startswith("AAAA-") or bool(entry["answer"]))
                   for key, entry in record["dig"].items())

    report = {}
    for phase in ("before", "during"):
        a, b = [json.loads((folder / name / f"dns-{phase}" / "results.json").read_text())
                for name in CORE_NAMES]
        report[phase] = {}
        for label in a:
            left, right = dns_shape(a[label]), dns_shape(b[label])
            has_system = "system" in left and "system" in right
            system_equal = left.pop("system") == right.pop("system") if has_system else None
            report[phase][label] = {
                "answers_equal": left == right and system_equal is not False,
                "dig_answers_equal": left == right,
                "system_equal": system_equal,
                "both_answered": healthy(a[label]) and healthy(b[label]),
                "dig_servers": {name: {key: entry["server"] for key, entry in result[label]["dig"].items()}
                                for name, result in zip(CORE_NAMES, (a, b))},
            }
    return report


def compare_warm_system(folder):
    report = {}
    for name in CORE_NAMES:
        checks = [json.loads((folder / name / f"dns-{phase}" / "results.json").read_text())
                  for phase in ("before", "during")]
        before, during = (item["warm_system"] for item in checks)
        cold = {"dig": {}, "system": checks[1]["default"]["system"]}
        report[name] = {"name": before["system"]["name"],
                        "same_name": before["system"]["name"] == during["system"]["name"],
                        "warm_before_matches_during": dns_shape(before) == dns_shape(during),
                        "warm_and_fresh_match_during": dns_shape(during) == dns_shape(cold)}
    return report


def measure_load(usage, curl, direct, proxy_exits, work):
    def sample():
        return (time.monotonic(), *usage.read())

    def phase(before, after):
        seconds = after[0] - before[0]
        return {"seconds": seconds, "footprint_MiB": after[1], "rss_MiB": after[2],
                "cpu_percent_of_one_core": (after[4] - before[4]) / (10 * seconds)}

    path = work / "load.json"
    report = {"complete": False, "proxy_control_ips": sorted(proxy_exits), "checks": []}
    write_json(path, report)
    print("  Простой: 60 с.", flush=True)
    start = sample()
    time.sleep(60)
    idle_end = sample()
    report["idle"] = phase(start, idle_end)
    write_json(path, report)
    print("  Нагрузка: 60 с, по одному запросу каждые 10 с.", flush=True)
    samples = [idle_end]
    for index, url in enumerate((EXCEPTION_URL, TRACE_URL) * 3):
        begin = time.monotonic()
        observed = control(curl, url, 4)
        expected = {direct[url]} if url == EXCEPTION_URL else proxy_exits - {direct[url]}
        verified = observed is not None and observed in expected
        report["checks"].append({"url": url, "observed_ip": observed,
                                 "seconds": time.monotonic() - begin, "exit_verified": verified,
                                 "unexpected_direct": bool(url == TRACE_URL and observed
                                                           and observed == direct[url])})
        write_json(path, report)
        outcome = "выход подтверждён" if verified else "выход не подтверждён"
        print(f"  Запрос {index + 1}/6: {outcome}.", flush=True)
        time.sleep(max(0, idle_end[0] + (index + 1) * 10 - time.monotonic()))
        samples.append(sample())

    report.update(complete=True, load=phase(idle_end, samples[-1]),
                  peak_footprint_MiB=max(item[3] for item in samples))
    write_json(path, report)


def summarize_load(output):
    summary = {}
    for name in CORE_NAMES:
        rows = [json.loads((output / f"run-{repeat}" / name / "load.json").read_text())
                for repeat in range(1, 4)]
        valid = all(check["exit_verified"] for row in rows for check in row["checks"])
        summary[name] = {"exits_verified": valid, "runs": len(rows),
                         "peak_footprint_MiB": max(row["peak_footprint_MiB"] for row in rows)}
        if valid:
            for phase in ("idle", "load"):
                summary[name][phase] = {key: median(row[phase][key] for row in rows)
                                        for key in rows[0][phase]}
    return summary


STUN_HOST = "stun.l.google.com"


def mapped_ip(data, token):
    if len(data) < 20 or data[:2] != b'\x01\x01' or data[4:20] != token:
        return None
    if int.from_bytes(data[2:4], 'big') != len(data) - 20:
        return None
    pos = 20
    while pos + 4 <= len(data):
        kind, size = struct.unpack_from("!HH", data, pos)
        pos += 4
        value = data[pos:pos + size]
        if kind == 32 and size == len(value) == 8 and value[1] == 1:
            return socket.inet_ntoa(bytes(a ^ b for a, b in zip(value[4:], token)))
        pos += (size + 3) & ~3


def stun(local_port=0):
    token = bytes.fromhex("2112a442") + os.urandom(12)
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            sock.bind(("", local_port))
            sock.settimeout(3)
            sock.connect((STUN_HOST, 19302))
            for _ in range(2):
                sock.send(b'\x00\x01\x00\x00' + token)
                try:
                    return mapped_ip(sock.recv(2048), token)
                except socket.timeout:
                    continue
    except OSError as error:
        print(f"STUN: {error}", flush=True)
    return None


def udp_probe(work, local_port, direct, proxy_ip, fake_range, journal):
    out = work / "foreign-udp"
    out.mkdir()
    dns = dns_probe(STUN_HOST, out, fake_range)
    offset = journal.stat().st_size
    observed = stun(local_port)
    traces = []
    for flow in api(PORT, "/connections")["connections"] or []:
        meta = flow["metadata"]
        if (str(meta["sourcePort"]) == str(local_port) and meta["network"].lower() == "udp"
                and str(meta["destinationPort"]) == "19302" and flow["chains"]):
            traces.append(decision(flow["rule"], flow["rulePayload"],
                                   flow["chains"][-1], flow["chains"][0]))
    with journal.open("rb") as stream:
        stream.seek(offset)
        logged = logged_decisions(stream.read().decode(errors="replace"), local_port)
    traces.extend(logged)
    trace = traces[0] if traces and all(t == traces[0] for t in traces) else None
    leak = bool(observed and observed == direct) or any(t["leaf"] == "DIRECT" for t in traces)
    verified = bool(direct and observed and observed == proxy_ip and not leak)
    return dict(case="foreign-udp", dns=dns, trace=trace, observed=observed,
                exit_verified=verified, unexpected_direct=leak,
                ok=bool(verified and trace and trace["leaf"] == NODE))


def decision(rule, payload, group, leaf):
    return {"rule": rule, "payload": "" if rule.lower() == "match" else payload,
            "group": group, "leaf": leaf}


def logged_decisions(journal, local_port):
    # Short requests may be gone by the next /connections poll.
    pattern = rf':{local_port}\s+-->\s+\S+\s+match\s+(\w+)(?:\((.*?)\))?\s+using\s+([^"\r\n]+)'
    matches = []
    for rule, payload, route in re.findall(pattern, journal):
        group, _, leaf = route.strip().partition("[")
        matches.append(decision(rule, payload, group, leaf.removesuffix("]") or group))
    return matches


def probe(case, output, curl, local_port, usage, resources, direct, proxy_ips, journal, fake_range,
          *, dns=True, proxy_exits=None):
    label, url, family, transport, expected = case
    output.mkdir()
    host = urlsplit(url).hostname
    answers = dns_probe(host, output, fake_range) if dns else {}
    response = output / "response.txt"
    cmd = [curl, "-q", f"-{family}", "--noproxy", "*", "--proxy", "",
           "--local-port", str(local_port), "--max-time", "15", "--fail", "--silent",
           "--show-error", "--max-filesize", "2097152", "--output", response,
           "--write-out", "%{http_version}\n%{remote_ip}",
           "--header", f"X-Smart-Ru-Case: {output.parent.name}/{label}"]
    if transport == "quic":
        cmd.append("--http3-only")
    offset = journal.stat().st_size
    entries = {}
    with subprocess.Popen([*cmd, url], text=True, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE) as request:
        try:
            while request.poll() is None:
                flows = api(PORT, "/connections")["connections"] or []
                network = "udp" if transport == "quic" else "tcp"
                for flow in flows:
                    metadata = flow["metadata"]
                    if (str(metadata["sourcePort"]) == str(local_port)
                            and metadata["network"].lower() == network):
                        chains = flow["chains"]
                        if chains:
                            entries[flow["id"]] = decision(flow["rule"], flow["rulePayload"],
                                                           chains[-1], chains[0])
                if usage is not None and time.monotonic() - resources[-1][0] >= 1:
                    resources.append((time.monotonic(), *usage.read()))
                time.sleep(.05)
        finally:
            if request.poll() is None:
                request.terminate()
            info, stderr = request.communicate(timeout=5)
    protocol, _, peer_ip = info.partition("\n")
    (output / "curl.log").write_text(stderr)
    observed = address(url, response.read_text(errors="replace")) if response.exists() else None
    with journal.open("rb") as stream:
        stream.seek(offset)
        logged = logged_decisions(stream.read().decode(errors="replace"), local_port)
    decisions = list(entries.values()) or logged
    trace = decisions[0] if decisions and all(item == decisions[0] for item in decisions) else None
    outside_ip = direct.get("quic" if transport == "quic" and url == TRACE_URL else url)
    unexpected_direct = expected == NODE and (
        (observed is not None and observed == outside_ip)
        or any(item["leaf"] == "DIRECT" for item in [*decisions, *logged])
    )
    routing_ok = trace is not None and trace["leaf"] == expected and not unexpected_direct
    if routing_ok and label == "exception":
        routing_ok = trace["rule"].lower() == "domain" and trace["payload"] == host
    verified = None
    if observed and ipaddress.ip_address(observed).version != family:
        verified = False
    elif observed and expected == "DIRECT" and outside_ip:
        verified = observed == outside_ip
    elif observed and proxy_exits is not None:
        verified = observed in proxy_exits and observed != outside_ip
    elif observed and (proxy_ip := proxy_ips.get(url)) and proxy_ip != outside_ip:
        verified = observed == proxy_ip
    return {"case": label, "url": url, "expected_exit": expected, "observed_ip": observed,
            "http_version": protocol, "peer_ip": peer_ip or None, "trace": trace,
            "peer_address_class": address_class(peer_ip, fake_range) if peer_ip else None,
            **({"dns": answers} if dns else {}),
            "connections": list(entries.values()), "logged_decisions": logged,
            "unexpected_direct": unexpected_direct,
            "exit_verified": verified, "curl": request.returncode,
            "ok": request.returncode == 0 and routing_ok and verified is not False
            and (transport != "quic" or (protocol == "3" and verified is True))
            and all(value["status"] == "NOERROR" for value in answers.get("dig", {}).values())}


def trial(name, binary, args, work, node, curl, port_base, sources, direct, proxy_ips,
          load_exits, quic_ready, ipv6_url):
    check_idle()
    work.mkdir()
    with tempfile.TemporaryDirectory(prefix=f"smart-ru-{name}-") as directory:
        home = Path(directory).resolve()
        shutil.copytree(args.profile / name / "rule-sets", home / "rule-sets")
        cfg = json.loads((args.profile / name / "config.yaml").read_text())
        write_json(work / "proxy-baseline.json", proxy_ips)
        check_idle()
        cfg["proxies"] = [dict(node, name=NODE)]
        if args.ipv6:
            cfg["ipv6"] = cfg["dns"]["ipv6"] = True
        fake_range = ipaddress.ip_network(cfg["dns"]["fake-ip-range"], strict=False)
        path = home / "config.yaml"
        write_json(path, cfg)
        validation(home, binary, path, work / "config-check.log")
        before_interfaces = interfaces()
        before_routes = routes(args.dns_server)
        if any("interface: utun" in field for route in before_routes.values() for field in route[1:]):
            raise RuntimeError("Остановите другой VPN перед началом прогона.")
        snapshot_trial(work / "before")
        warm_name = f"warm-{uuid4().hex}.{args.dns_zone}" if args.app_probes and args.dns_zone else None
        if (args.dns_only and not args.warm_ipv4) or args.dns_zone:
            print("  DNS до TUN.", flush=True)
            baseline_dns = dns_checks(args, work / "dns-before", fake_range, warm_name)
            if args.dns_only and args.dns_zone and any(
                record["exit_code"] != 0 or record["status"] != "NOERROR"
                or not any(rr == key.split("-")[0] for rr, _, _ in record["answer"])
                for key, record in baseline_dns["explicit"]["dig"].items()
            ):
                raise RuntimeError(f"Контрольный DNS не вернул A и AAAA по UDP/TCP до TUN. См. {work}")
        app_cases = [case for case in CASES if case[0] in ("exception", "foreign-ipv4")]
        warmed = {}
        if args.warm_ipv4:
            print("  Прогреваю оба HTTPS-имени через системный DNS до запуска TUN.", flush=True)
            for label, url, *_ in app_cases:
                host = urlsplit(url).hostname
                output = work / "warm-ipv4" / label
                output.mkdir(parents=True)
                record = system_dns(host, output, fake_range)
                warmed[label] = record
                if record["exit_code"] != 0 or not any(
                    kind == "ip_address" and address_type == "public"
                    for kind, _, address_type in record["answer"]
                ):
                    raise RuntimeError(f"До TUN нет публичного A-ответа для {host}. См. {output}")
            write_json(work / "warm-ipv4.json", warmed)
        env = dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin", MIHOMO_DIR=str(home),
                   HOME=str(home), GOGC="50", GOMEMLIMIT="64MiB")
        results = []
        resources = []
        during_routes = None
        journal = work / "core.log"
        with journal.open("w") as log:
            proc = subprocess.Popen([binary, "-d", home, "-f", path], cwd=home, env=env,
                                    stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
            try:
                for _ in range(150):
                    if proc.poll() is not None:
                        raise RuntimeError(f"{name} exited at startup")
                    if interfaces() - before_interfaces:
                        try:
                            selections = select_groups(cfg)
                            providers = api(PORT, "/providers/rules")["providers"]
                            if set(providers) == set(sources) and all(
                                    item["ruleCount"] > 0 for item in providers.values()):
                                break
                        except ConnectionRefusedError:
                            pass
                    time.sleep(.1)
                else:
                    raise RuntimeError(f"{name}: utun, selectors or full lists unavailable")
                write_json(work / "selections.json", selections)
                write_json(work / "provider-counts.json",
                           {key: item["ruleCount"] for key, item in providers.items()})
                snapshot_trial(work / "during")
                during_routes = routes(args.dns_server)
                usage = Usage(proc.pid) if not args.dns_only else None
                if args.measure:
                    measure_load(usage, curl, direct, load_exits, work)
                    print("  Замер завершён, проверяю маршруты и DNS.", flush=True)
                if (args.dns_only and not args.warm_ipv4) or args.dns_zone:
                    print("  DNS через TUN.", flush=True)
                    dns_checks(args, work / "dns-during", fake_range, warm_name)
                if args.app_probes:
                    print("  HTTPS: прямое исключение и Reality.", flush=True)
                    for index, case in enumerate(app_cases):
                        label = case[0]
                        result = probe(case, work / label, curl, port_base + index,
                                       None, resources, direct, proxy_ips, journal, fake_range,
                                       dns=False, proxy_exits=load_exits)
                        if args.warm_ipv4:
                            result["peer_matches_warm_ipv4"] = any(
                                kind == "ip_address" and address == result["peer_ip"]
                                for kind, address, _ in warmed[label]["answer"]
                            )
                        results.append(result)
                        write_json(work / "results.json", results)
                if args.simulate_readiness_failure:
                    print("Имитирую отказ проверки готовности. Останавливаю тестовый MeowZ.", flush=True)
                    write_json(work / "injected-failure.json", {"phase": "before_accepting_candidate",
                                                               "shutdown": "SIGTERM"})
                if usage is not None:
                    for _ in range(3):
                        resources.append((time.monotonic(), *usage.read()))
                        time.sleep(1)
                    cases = list(CASES)
                    if args.transports:
                        cases.append(("second-quic", SECOND_QUIC_URL, 4, "quic", NODE))
                    for index, case in enumerate(cases):
                        label, _, family, transport, expected = case
                        if family == 6 and not ipv6_url:
                            out = work / label
                            out.mkdir()
                            dns = dns_probe(urlsplit(IPV6_URL).hostname, out, fake_range)
                            results.append({"case": label, "skipped": "нет контроля IPv6" if args.transports else "IPv6 отключён в профиле",
                                            "dns": dns})
                        elif label == "second-quic" and not direct.get("second_quic_ready"):
                            results.append({"case": label, "skipped": "нет независимого контроля второго HTTP/3"})
                        elif label == "foreign-quic" and not quic_ready:
                            results.append({"case": label, "skipped": "нет прямого контроля HTTP/3"})
                        else:
                            if family == 6:
                                case = (label, ipv6_url, family, transport, expected)
                            results.append(probe(case, work / label, curl, port_base + index,
                                                 usage, resources, direct, proxy_ips, journal, fake_range))
                        write_json(work / "results.json", results)
                    if args.transports:
                        results.append(udp_probe(work, port_base + len(cases), direct["udp"],
                                                 proxy_ips[TRACE_URL], fake_range, journal))
                        write_json(work / "results.json", results)
            finally:
                stopped = proc.poll() is None
                if stopped:
                    proc.terminate()
                code = None
                try:
                    code = proc.wait(timeout=20)
                finally:
                    time.sleep(2)
                    snapshot_trial(work / "after")
                    after_routes = routes(args.dns_server)
                    write_json(work / "routes.json", {"before": before_routes, "during": during_routes,
                                                      "after": after_routes})
                    keys = ("services.json", "dns")
                    before_resolv, after_resolv = (work / phase / "resolv.conf"
                                                    for phase in ("before", "after"))
                    resolv_restored = (before_resolv.exists() == after_resolv.exists()
                                       and (not before_resolv.exists()
                                            or before_resolv.read_bytes() == after_resolv.read_bytes()))
                    routes_restored = all(route_restored(before, after_routes[key])
                                          for key, before in before_routes.items())
                    restored = (interfaces() == before_interfaces and routes_restored
                                and resolv_restored
                                and all((work / "before" / k).read_bytes() == (work / "after" / k).read_bytes()
                                        for k in keys))
                    write_json(work / "restore.json", {"restored": restored,
                                                       "process_exit_code": code,
                                                       "routes_restored": routes_restored,
                                                       "resolv_conf_restored": resolv_restored})
                    if not args.dns_only:
                        write_json(work / "resources.json", {
                            "fields": ["monotonic_s", "footprint_MiB", "rss_MiB", "peak_MiB", "cpu_ms"],
                            "samples": resources,
                        })
            if not restored or not stopped or code not in (0, -signal.SIGTERM):
                raise RuntimeError(f"{name}: shutdown or rollback failed. See {work}")
    return results, selections


def compare(args):
    if platform.system() != "Darwin" or (not args.preflight_only and os.geteuid() != 0):
        raise SystemExit("Запустите A/B через 3-Запустить.command --ab")
    # Use the same DNS backup and recovery as the existing laptop launcher.
    sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "MeowZ-Mac" / "VPN"))
    import mac
    if mac.state.exists():
        raise SystemExit("Выполните ./2-Восстановить.command --dns-only перед повторным запуском.")
    check_idle()
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    signal.signal(signal.SIGHUP, signal.default_int_handler)
    sources = check_lists(args.profile, ("meowz",) if args.meowz_only else CORE_NAMES)
    curl = args.curl.resolve(strict=True)
    http3 = "HTTP3" in subprocess.check_output([curl, "-V"], text=True).split()
    value = getpass.getpass("Тестовая HTTPS-подписка или vless:// (ввод скрыт): ").strip()
    try:
        node, _ = mac.read_node(value)
    except ValueError as error:
        if value.startswith("https://") and str(error).startswith(
                ("Подписка:", "Некорректная HTTPS", "Введите номер")):
            raise SystemExit(str(error)) from None
        raise SystemExit("Проверьте HTTPS-подписку или ссылку vless://.") from None
    if (node.get("type") != "vless" or node.get("network", "tcp") != "tcp"
            or not node.get("reality-opts", {}).get("public-key")
            or node.get("tls") is not True):
        raise SystemExit("Для A/B выберите из подписки VLESS Reality TCP.")
    if not args.warm_ipv4 and node.get("udp") is not True:
        raise SystemExit("Для этого режима включите UDP на тестовой ноде.")
    with report_directory(args.output), capture_dns(args):
        return run_comparison(args, mac, node, sources, curl, http3)


def run_comparison(args, mac, node, sources, curl, http3):
    core_names = ("meowz",) if args.meowz_only else CORE_NAMES
    ipv6_url = args.ipv6_observer if args.ipv6 and not args.dns_only else None
    direct = {}
    if not args.dns_only or args.app_probes:
        direct = {TRACE_URL: control(curl, TRACE_URL, 4),
                  EXCEPTION_URL: control(curl, EXCEPTION_URL, 4)}
    if args.transports:
        direct["udp"] = stun()
        direct[SECOND_QUIC_URL] = control(curl, SECOND_QUIC_URL, 4, http3=True) if http3 else None
    if ipv6_url:
        direct[ipv6_url] = control(curl, ipv6_url, 6)
    if http3 and not args.dns_only:
        direct["quic"] = control(curl, TRACE_URL, 4, http3=True)
    baseline = {"direct": direct, "ipv6_enabled": args.ipv6,
                "http3_supported": http3, "macOS": platform.mac_ver()[0],
                "arch": platform.machine(), "proxy": {}}
    write_json(args.output / "baseline.json", baseline)
    summary = {}
    proxy_ips = {}
    warm_exits = {}
    controls = {}
    if args.closing_checks:
        controls["direct"] = {
            "ipv6": {url: control(curl, url, 6) for url in IPV6_OBSERVERS},
            "stun": stun(),
            **{url: control(curl, url, 4, http3=True) for url in (TRACE_URL, SECOND_QUIC_URL)},
        }
        usable = next((url for url, ip in controls["direct"]["ipv6"].items() if ip), None)
        ipv6_url = usable
        if usable:
            direct[usable] = controls["direct"]["ipv6"][usable]
        write_json(args.output / "transport-controls.json", controls)
    for name in core_names:
        binary = getattr(args, name)
        summary[name] = {"version": subprocess.check_output([binary, "-v"], text=True).strip(),
                         "sha256": digest(binary)}
        write_json(args.output / "cores.json", summary)
        with tempfile.TemporaryDirectory(prefix=f"smart-ru-preflight-{name}-") as directory:
            home = Path(directory).resolve()
            cfg = json.loads((args.profile / name / "config.yaml").read_text())
            cfg.pop("rule-providers")
            print(f"Проверяю HTTPS через тестовую ноду ({name}, без TUN).", flush=True)
            report = args.output / f"preflight-{name}.json"
            proxy_ips[name] = preflight(name, binary, home, cfg, node, curl, ipv6_url, report,
                                        second_quic=args.transports,
                                        udp_controls=controls.setdefault(name, {}) if args.closing_checks else None,
                                        https_exits=warm_exits.setdefault(name, set()) if args.warm_ipv4 else None)
        if args.closing_checks:
            write_json(args.output / "transport-controls.json", controls)
        baseline["proxy"] = proxy_ips
        write_json(args.output / "baseline.json", baseline)
    ipv6_ready = bool(ipv6_url and direct[ipv6_url] and all(
        ips[ipv6_url] and ips[ipv6_url] != direct[ipv6_url] for ips in proxy_ips.values()))
    quic_ready = bool(direct.get("quic") and all(
        ips[TRACE_URL] != direct["quic"] for ips in proxy_ips.values()))
    if args.transports:
        direct["second_quic_ready"] = bool(direct[SECOND_QUIC_URL] and all(
            ips[SECOND_QUIC_URL] and ips[SECOND_QUIC_URL] != direct[SECOND_QUIC_URL]
            for ips in proxy_ips.values()))
    baseline.update(ipv6_ready=ipv6_ready, quic_ready=quic_ready)
    write_json(args.output / "baseline.json", baseline)
    if (not args.dns_only or args.app_probes) and (
        not direct[TRACE_URL] or not direct[EXCEPTION_URL]
        or any(ips[TRACE_URL] == direct[TRACE_URL] for ips in proxy_ips.values())
    ):
        raise RuntimeError("IPv4: нужны подтверждённые прямые наблюдения и отдельный выход ноды.")
    controls_ok = True
    if args.closing_checks:
        controls_ok = ipv6_ready and all(
            item.get("exit") and controls["direct"].get(key)
            and item["exit"] != controls["direct"][key]
            and (key == "stun" or item.get("http_version") == "3")
            for name in core_names for key, item in controls[name].items()
        )
        print(json.dumps({"transport_controls_ok": controls_ok, "controls": controls},
                         ensure_ascii=False, indent=2), flush=True)
        # The IPv6 check above is outside TUN. Continue with the DNS comparison
        # even when this network has no direct IPv6 connectivity.
        ipv6_url = None
    if args.transports and not ipv6_ready:
        ipv6_url = None
    if ipv6_url and not ipv6_ready:
        raise RuntimeError("IPv6: нужен прямой контроль и отдельный выход той же ноды у обоих ядер.")
    if args.preflight_only:
        return 0 if not http3 or quic_ready else 1
    mac.save_dns()
    load_exits = {ips[TRACE_URL] for ips in proxy_ips.values()}
    comparisons = []
    try:
        for repeat in range(3 if args.measure else 1):
            folder = args.output
            order = core_names
            if args.measure:
                folder = args.output / f"run-{repeat + 1}"
                folder.mkdir()
                if repeat % 2:
                    order = tuple(reversed(order))
            results = {}
            for index, name in enumerate(order):
                step = f"Повтор {repeat + 1}/3. " if args.measure else ""
                print(f"{step}Проверяю {name}, затем остановлю его и сверю сеть.", flush=True)
                results[name] = trial(name, getattr(args, name), args, folder / name, node,
                                      curl, 38000 + 500 * (2 * repeat + index), sources,
                                      direct, proxy_ips[name], load_exits, quic_ready, ipv6_url)
                if args.warm_ipv4:
                    check_idle()
                    print(f"Проверяю выход {name} ещё раз без TUN.", flush=True)
                    direct_after = control(curl, TRACE_URL, 4)
                    socks_after = set()
                    with tempfile.TemporaryDirectory(prefix=f"smart-ru-postflight-{name}-") as directory:
                        home = Path(directory).resolve()
                        cfg = json.loads((args.profile / name / "config.yaml").read_text())
                        cfg.pop("rule-providers")
                        preflight(name, getattr(args, name), home, cfg, node, curl, None,
                                  folder / f"postflight-{name}.json", https_exits=socks_after, postflight=True)
                    rows, _ = results[name]
                    foreign = next(row for row in rows if row["case"] == "foreign-ipv4")
                    confirm_warm_ipv4_exit(foreign, direct[TRACE_URL], direct_after,
                                           warm_exits[name], socks_after)
                    write_json(folder / name / "results.json", rows)
            if args.meowz_only:
                rows, _ = results["meowz"]
                checks = [{key: row.get(key) for key in
                           ("case", "ok", "exit_verified", "unexpected_direct", "skipped")}
                          for row in rows]
                summary = {"core": "meowz", "checks": checks,
                           "restore": json.loads((folder / "meowz" / "restore.json").read_text())}
                if args.simulate_readiness_failure:
                    summary["injected_failure"] = json.loads(
                        (folder / "meowz" / "injected-failure.json").read_text())
                write_json(folder / "meowz-summary.json", summary)
                print(json.dumps(summary, ensure_ascii=False, indent=2))
                comparisons.append(all(row.get("ok") and row.get("exit_verified")
                                       for row in rows if not row.get("skipped")))
            else:
                comparisons.append(compare_trials(folder, results, args))
    except BaseException:
        try:
            check_idle(ports=())
            mac.restore()
        except (Exception, SystemExit) as error:
            print(f"Автовосстановление DNS не завершилось: {error}", file=sys.stderr)
            print("После остановки ядер выполните ./2-Восстановить.command --dns-only.",
                  file=sys.stderr)
        raise
    else:
        shutil.rmtree(mac.state)
    if args.measure:
        loads = summarize_load(args.output)
        write_json(args.output / "load-summary.json", loads)
        comparisons.append(all(row["exits_verified"] for row in loads.values()))
    return 0 if controls_ok and all(comparisons) else 1


def confirm_warm_ipv4_exit(row, direct_before, direct_after, socks_before, socks_after):
    observed = row["observed_ip"]
    direct_ips = {direct_before, direct_after} - {None}
    controls = {
        "socks_before": sorted(socks_before),
        "socks_after": sorted(socks_after),
        "direct": sorted(direct_ips),
        "matched_socks_before": bool(observed and observed in socks_before),
        "matched_socks_after": bool(observed and observed in socks_after),
    }
    row["exit_controls"] = controls
    row["unexpected_direct"] |= bool(observed and observed in direct_ips)
    row["exit_verified"] = bool(
        observed and direct_after and observed in (socks_before | socks_after)
        and not row["unexpected_direct"]
    )
    row["ok"] = (row["curl"] == 0 and row["exit_verified"]
                 and (row["trace"] or {}).get("leaf") == NODE)


def compare_trials(folder, results, args):
    (baseline, baseline_choices), (candidate, candidate_choices) = (results[n] for n in CORE_NAMES)
    pairs = []
    for a, b in zip(baseline, candidate):
        row = {"case": a["case"]}
        if "dns" in a and "dns" in b:
            row.update(dns_equal=dns_shape(a["dns"]) == dns_shape(b["dns"]),
                       dig_servers_equal=all(a["dns"]["dig"][key]["server"] == value["server"]
                                             for key, value in b["dns"]["dig"].items()))
        if a.get("skipped") or b.get("skipped"):
            row["skipped"] = a.get("skipped") or b["skipped"]
        else:
            row.update(both_ok=a["ok"] and b["ok"],
                       trace_equal=a["trace"] is not None and a["trace"] == b["trace"],
                       exits_verified=a["exit_verified"] is True and b["exit_verified"] is True,
                       unexpected_direct=a["unexpected_direct"] or b["unexpected_direct"])
        if args.warm_ipv4:
            row["destination"] = {
                name: {"class": result["peer_address_class"],
                       "matches_public_a_before_tun": result["peer_matches_warm_ipv4"]}
                for name, result in zip(CORE_NAMES, (a, b))
            }
            if row["case"] == "foreign-ipv4":
                row["exit_controls"] = {name: result["exit_controls"]
                                        for name, result in zip(CORE_NAMES, (a, b))}
        pairs.append(row)
    selections_equal = baseline_choices == candidate_choices
    mode = "warm-ipv4" if args.warm_ipv4 else "dns-only" if args.dns_only else "full"
    report = {"mode": mode,
              "selections_equal": selections_equal, "pairs": pairs}
    dns_results = {}
    if (args.dns_only and not args.warm_ipv4) or args.dns_zone:
        dns_results = compare_dns_checks(folder)
        report["fresh_dns" if args.dns_zone else "fixed_name_dns"] = dns_results
    if args.app_probes and args.dns_zone:
        report["warm_system"] = compare_warm_system(folder)
    write_json(folder / "comparison.json", report)
    print(json.dumps(report if args.dns_only else pairs, ensure_ascii=False, indent=2))
    dns_equal = all(row["both_answered"] and row["answers_equal"]
                    for phase in dns_results.values() for row in phase.values())
    return selections_equal and dns_equal and all(row.get("both_ok") and row["trace_equal"]
                                    and row.get("dns_equal", True) and row["exits_verified"]
                                    for row in pairs)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    prep = commands.add_parser("prepare")
    prep.add_argument("--rules", type=Path, required=True)
    live = commands.add_parser("compare")
    live.add_argument("profile", type=Path)
    live.add_argument("--curl", type=Path, default=Path("/usr/bin/curl"))
    live.add_argument("--simulate-readiness-failure", action="store_true")
    live.add_argument("--meowz-only", action="store_true", help="run MeowZ without starting mihomo")
    live.add_argument("--ipv6", action="store_true")
    live.add_argument("--ipv6-observer", choices=IPV6_OBSERVERS, default=IPV6_URL)
    modes = live.add_mutually_exclusive_group()
    modes.add_argument("--transports", action="store_true")
    modes.add_argument("--preflight-only", action="store_true")
    modes.add_argument("--dns-only", action="store_true", help="one paired DNS run without resource measurement")
    live.add_argument("--closing-checks", action="store_true")
    live.add_argument("--warm-ipv4", action="store_true")
    live.add_argument("--app-probes", action="store_true", help="add two HTTPS exit checks to --dns-only")
    live.add_argument("--dns-zone", help="test zone with wildcard DNS for unique query names")
    live.add_argument("--dns-server", type=ipaddress.ip_address, help="controlled DNS destination")
    live.add_argument("--dns-capture", action="store_true", help="capture port 53 for the selected DNS servers")
    modes.add_argument("--measure", action="store_true", help="three paired idle/load measurements")
    for cmd in (prep, live):
        for arg in ("mihomo", "meowz", "output"):
            cmd.add_argument(arg, type=Path)
    args = parser.parse_args()
    if args.action == "compare":
        if args.warm_ipv4 and (not args.dns_only or not args.app_probes or args.meowz_only
                               or args.dns_zone or args.ipv6 or args.closing_checks):
            live.error("--warm-ipv4 requires paired --dns-only --app-probes without transport or DNS options")
        if args.closing_checks and not (args.dns_only and args.app_probes and not args.meowz_only):
            live.error("--closing-checks requires paired --dns-only --app-probes")
        if args.simulate_readiness_failure and not (args.meowz_only and args.dns_only and args.app_probes):
            live.error("--simulate-readiness-failure requires --meowz-only --dns-only --app-probes")
        if args.meowz_only and args.measure:
            live.error("--measure requires both cores")
        if args.transports:
            args.ipv6 = True
        if (args.app_probes or args.dns_capture) and not args.dns_only:
            live.error("--app-probes and --dns-capture require --dns-only")
        if args.dns_only and args.dns_zone and not args.dns_server:
            live.error("specify --dns-server for the controlled --dns-zone")
        if args.dns_only and not args.dns_server:
            args.dns_server = ipaddress.ip_address("1.1.1.1")
        if args.dns_server and not (args.dns_only or args.dns_zone):
            live.error("--dns-server requires --dns-zone")
        if args.dns_zone:
            args.dns_zone = args.dns_zone.rstrip(".")
            label = r"[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?"
            if len(args.dns_zone) > 200 or not re.fullmatch(rf"{label}(?:\.{label})+", args.dns_zone):
                live.error("--dns-zone must be a DNS suffix with at least two labels")
    if args.action == "prepare" or not args.meowz_only:
        args.mihomo = args.mihomo.resolve(strict=True)
    args.meowz = args.meowz.resolve(strict=True)
    args.output = args.output.resolve()
    os.umask(0o077)
    if args.action == "prepare":
        prepare(args)
        return 0
    return compare(args)


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, RuntimeError) as error:
        raise SystemExit(str(error)) from None
