"""Read-only network probes for the manual macOS TUN trial."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime
import hashlib
import hmac
import ipaddress
import os
from pathlib import Path
import platform
import re
import secrets
import subprocess
from time import monotonic

ROOT = Path(__file__).resolve().parents[1]
REPORT = ROOT / "MeowZ-отчёт.txt"
KEY = ROOT / ".meowz-report-key"
PHASES = ("mihomo", "direct", "meowz", "restored")
CURL = ("/usr/bin/curl", "-q", "--silent", "--fail", "--max-time", "7",
        "--connect-timeout", "4", "--noproxy", "*", "--proto", "=https")


def run(*args):
    try:
        result = subprocess.run(args, capture_output=True, timeout=9, check=False,
                                env={"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C"})
        return result.returncode, result.stdout.decode(errors="replace").strip()
    except subprocess.TimeoutExpired:
        return 124, ""
    except OSError:
        return 127, ""


def exit_ip(version, key):
    start = monotonic()
    family, endpoint = {
        4: ("-4", "https://api.ipify.org"),
        6: ("-6", "https://api6.ipify.org"),
    }[version]
    code, body = run(*CURL, family, "--max-filesize", "256", endpoint)
    elapsed = round((monotonic() - start) * 1000)
    if code:
        return f"внешний IPv{version}: curl={code}, {elapsed} мс"
    try:
        addr = ipaddress.ip_address(body)
    except ValueError:
        return f"внешний IPv{version}: неожиданный ответ, {elapsed} мс"
    if addr.version != version:
        return f"внешний IPv{version}: другое семейство адреса, {elapsed} мс"
    label = hmac.new(key, addr.packed, hashlib.sha256).hexdigest()[:12]
    return f"внешний IPv{version}: метка={label}, {elapsed} мс"


def interface(family, addr):
    code, body = run("/sbin/route", "-n", "get", family, addr)
    match = re.search(r"^\s*interface:\s*(\w+)$", body, re.MULTILINE)
    return match[1] if code == 0 and match else f"недоступен (код {code})"


def dns(transport):
    args = ("+tcp",) if transport == "TCP" else ("+notcp", "+ignore")
    code, body = run("/usr/bin/dig", "+time=2", "+tries=1", "+noall", "+comments",
                     *args, "example.com", "A")
    match = re.search(r"status: ([A-Z]+).*?ANSWER: (\d+)", body, re.DOTALL)
    return (f"DNS {transport}: {match[1]}, ответов={match[2]}" if code == 0 and match
            else f"DNS {transport}: ответа нет, dig={code}")


def connectivity(url, mode, proxy=None):
    curl = (*CURL[:-1], "=http,https")
    if proxy is not None:
        curl += ("--noproxy", "", "--proxy", proxy)
    code, body = run(
        *curl, "--output", "/dev/null", "--write-out",
        "%{http_code} %{time_namelookup} %{time_connect} %{time_appconnect} %{time_total}", url,
    )
    match = re.fullmatch(r"([0-9]{3}) ([0-9.]+) ([0-9.]+) ([0-9.]+) ([0-9.]+)", body)
    status = match[1] if match else "—"
    protocol = url.split(":", 1)[0].upper()
    result = f"{protocol} ({mode}): HTTP={status}, curl={code}"
    if match:
        dns_ms, connect_ms, tls_ms, total_ms = (round(float(v) * 1000) for v in match.groups()[1:])
        result += f", DNS={dns_ms} мс, TCP={connect_ms} мс, TLS={tls_ms} мс, всего={total_ms} мс"
    return result


def main():
    parser = argparse.ArgumentParser(description="Собрать результаты проверки TUN в MeowZ-отчёт.txt")
    parser.add_argument("phase", choices=PHASES, nargs="?")
    phase = parser.parse_args().phase
    if phase is None:
        phase = input("Этап (mihomo / direct / meowz / restored): ").strip()
        if phase not in PHASES:
            parser.error("укажи этап из списка")
    os.umask(0o077)
    try:
        with KEY.open("xb") as file:
            file.write(secrets.token_bytes(32))
    except FileExistsError:
        pass
    key = KEY.read_bytes()

    print("Собираю замеры. Это займёт до 10 секунд.", flush=True)
    with ThreadPoolExecutor(max_workers=12) as pool:
        probes = [
            pool.submit(interface, "-inet", "1.1.1.1"),
            pool.submit(interface, "-inet6", "2606:4700:4700::1111"),
            pool.submit(exit_ip, 4, key),
            pool.submit(exit_ip, 6, key),
            pool.submit(dns, "UDP"),
            pool.submit(dns, "TCP"),
            pool.submit(connectivity, "https://example.com/", "системный маршрут"),
            pool.submit(connectivity, "http://example.com/", "системный маршрут"),
        ]
        if phase == "meowz":
            probes.extend(
                pool.submit(connectivity, f"{scheme}://example.com/", "локальный SOCKS5",
                            "socks5h://127.0.0.1:17890")
                for scheme in ("http", "https")
            )
        route4, route6, *results = [probe.result() for probe in probes]

    _, interfaces = run("/sbin/ifconfig", "-l")
    tun = ", ".join(name for name in interfaces.split() if re.fullmatch(r"utun\d+", name))
    timestamp = datetime.now().astimezone().isoformat(timespec="seconds")
    lines = [
        f"=== {phase} | {timestamp} ===",
        f"macOS {platform.mac_ver()[0]} {platform.machine()}",
        f"utun: {tun or '—'}",
        f"Интерфейс маршрута IPv4: {route4}",
        f"Интерфейс маршрута IPv6: {route6}",
        *results,
    ]
    with REPORT.open("a", encoding="utf-8") as file:
        file.write("\n".join(lines) + "\n\n")
    print(f"Готово. Для отправки: {REPORT}")


if __name__ == "__main__":
    main()
