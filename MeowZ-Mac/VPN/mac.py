from collections import Counter
import base64
import binascii
from urllib.parse import urlsplit
import os
import re
import sys
import json
import ipaddress
import getpass
import signal
import socket
import subprocess
import time
import tempfile
import shutil
from datetime import datetime
from pathlib import Path

base = Path(__file__).resolve().parent
sys.path[:0] = [str(base), str(base / "experiments/meowz")]
import switch
import report

state = Path("/private/var/db/meowz-mac-trial")
network = "/usr/sbin/networksetup"


def save_dns():
    services = subprocess.check_output([network, "-listallnetworkservices"], text=True)
    settings = {}
    for entry in services.splitlines()[1:]:
        name = entry.lstrip("*")
        raw = subprocess.check_output([network, "-getdnsservers", name], text=True).strip()
        if raw.startswith("There aren't any DNS Servers set on "):
            settings[name] = ["Empty"]
        else:
            if not raw:
                raise SystemExit("Не удалось прочитать DNS")
            settings[name] = [str(ipaddress.ip_address(ip)) for ip in raw.split()]
    if not settings:
        raise SystemExit("Нет сетевых служб")
    state.mkdir(mode=0o700)
    (state / "dns.tmp").write_text(json.dumps(settings))
    (state / "dns.tmp").rename(state / "dns.json")


def processes():
    rows = subprocess.check_output(["/bin/ps", "-axww", "-o", "pid=,command="], text=True)
    prefix = f"{base}/meowz -d {state}/"
    return [int(pid) for line in rows.splitlines() if len(parts := line.split(None, 1)) == 2
            for pid, cmd in [parts] if cmd.startswith(prefix)]


def restore():
    if not state.exists():
        print("Нет активного снимка. Проверяем остановку MeowZ.")
    for pid in processes():
        os.kill(pid, signal.SIGTERM)
    for _ in range(25):
        if not processes():
            break
        time.sleep(1)
    if processes() or subprocess.run(["pgrep", "-x", "meowz"]).returncode != 1:
        raise SystemExit("MeowZ ещё работает. Перезагрузите Mac и повторите восстановление.")
    if state.exists():
        settings = json.loads((state / "dns.json").read_text())
        failed = []
        for name, servers in settings.items():
            if subprocess.run([network, "-setdnsservers", name, *servers]).returncode:
                failed.append(name)
        if failed:
            raise SystemExit(f"Ошибка восстановления DNS: {failed}")
        shutil.rmtree(state)
        print("DNS восстановлен.")


CLASH_YAML_TO_JSON = r"""
document = YAML.safe_load(STDIN.read, aliases: true)
proxies = document.is_a?(Hash) ? document["proxies"] : nil
budget = 2_000_000

copy = lambda do |value, depth|
  raise ArgumentError, "YAML nesting limit" if depth > 20
  budget -= 1
  raise ArgumentError, "YAML expansion limit" if budget < 0

  case value
  when Hash
    value.each_with_object({}) do |(key, child), result|
      next unless key.is_a?(String)
      budget -= key.bytesize
      result[key] = copy.call(child, depth + 1)
    end
  when Array
    value.map { |child| copy.call(child, depth + 1) }
  when String
    budget -= value.bytesize
    raise ArgumentError, "YAML expansion limit" if budget < 0
    value
  else
    value
  end
end

puts JSON.generate("proxies" => copy.call(proxies, 0))
"""


def clash_nodes(body):
    parsed = subprocess.run(
        ["/usr/bin/ruby", "-ryaml", "-rjson", "-e", CLASH_YAML_TO_JSON],
        input=body, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=5,
    )
    if parsed.returncode:
        raise ValueError("Clash YAML содержит неподдерживаемую структуру, синтаксис или слишком много данных")
    document = json.loads(parsed.stdout)
    proxies = document.get("proxies") if isinstance(document, dict) else None
    if not isinstance(proxies, list):
        return []
    nodes = []
    rejected = Counter()
    for proxy in proxies:
        if not isinstance(proxy, dict) or proxy.get("type") != "vless":
            rejected["другой протокол"] += 1
            continue
        source = proxy
        proxy = dict(proxy)
        proxy["servername"] = proxy.get("servername") or proxy.get("sni") or proxy.get("server")
        port = proxy.get("port")
        if isinstance(port, str) and len(port) <= 5 and port.isascii() and port.isdecimal():
            proxy["port"] = int(port)
        reality = proxy.get("reality-opts")
        transport = proxy.get("network") or "tcp"
        if transport == "raw":
            transport = "tcp"
        if "reality-opts" in proxy and (not isinstance(reality, dict) or not reality.get("public-key")):
            rejected["без Reality public-key"] += 1
        elif (reality or proxy.get("flow") == "xtls-rprx-vision") and proxy.get("tls") is not True:
            rejected["Reality или Vision требует TLS"] += 1
        elif proxy.get("skip-cert-verify"):
            rejected["отключена проверка сертификата"] += 1
        elif transport not in ("tcp", "ws", "grpc", "h2", "httpupgrade", "xhttp"):
            rejected["неподдерживаемый транспорт VLESS"] += 1
        elif proxy.get("flow") and transport != "tcp":
            rejected["flow требует TCP"] += 1
        elif proxy.get("flow", "") not in ("", "xtls-rprx-vision"):
            rejected["неподдерживаемый flow"] += 1
        elif not all(isinstance(proxy.get(k), str) and proxy[k]
                     for k in ("server", "uuid", "servername")):
            rejected["нет server, UUID или SNI"] += 1
        elif type(proxy.get("port")) is not int or not 1 <= proxy["port"] <= 65535:
            rejected["некорректный порт"] += 1
        else:
            node = {key: proxy[key] for key in ("type", "server", "port", "uuid", "tls",
                                                "servername", "flow", "client-fingerprint",
                                                "alpn", "encryption", "packet-encoding",
                                                "ws-opts", "grpc-opts", "h2-opts", "http-upgrade-opts", "xhttp-opts")
                    if key in proxy}
            node["network"] = transport
            node["udp"] = proxy.get("udp", True)
            node.setdefault("flow", "")
            if reality:
                node.setdefault("client-fingerprint", "chrome")
                node["reality-opts"] = {key: reality[key] for key in ("public-key", "short-id")
                                        if key in reality}
            nodes.append((node, source))
    if not nodes and rejected:
        reasons = ", ".join(f"{reason} ({count})" for reason, count in rejected.items())
        raise ValueError("Clash YAML, причины пропуска нод: " + reasons)
    return nodes


def subscription_nodes(body):
    content = body.decode("utf-8-sig").strip()
    if any(line.startswith("proxies:") for line in content.splitlines()):
        return clash_nodes(body)
    if "://" not in content:
        encoded = "".join(content.split())
        try:
            content = base64.b64decode(encoded + "=" * (-len(encoded) % 4),
                                       altchars=b"-_", validate=True).decode("utf-8-sig")
        except (binascii.Error, UnicodeError, ValueError):
            return []
    nodes = []
    for line in content.splitlines():
        if line.strip().startswith("vless://"):
            try:
                node = switch.parse_node(line)
            except ValueError:
                continue
            candidate = (node, None)
            if candidate not in nodes:
                nodes.append(candidate)
    return nodes


def device_headers(value):
    # Only the configured provider can receive the same headers as mihomo-lite.
    url = urlsplit(value)
    if (url.hostname != "account.geodema.org" or url.port not in (443, None)
            or url.username is not None or not value.startswith("https://account.geodema.org/")):
        return ""
    consent = base.parent / ".allow-geodema-hwid"
    if not consent.exists():
        answer = input("Передавать account.geodema.org идентификатор Mac (HWID), "
                       "модель и версию macOS как в mihomo-lite? [да/Нет] ").strip().lower()
        if answer not in ("да", "y", "yes"):
            return ""
        consent.touch(mode=0o600)
    _, info = report.run("/usr/sbin/ioreg", "-rd1", "-c", "IOPlatformExpertDevice")
    uuid = re.search(r'"IOPlatformUUID"\s*=\s*"([0-9A-Fa-f-]{36})"', info)
    _, version = report.run("/usr/bin/sw_vers", "-productVersion")
    if not uuid or not re.fullmatch(r"[0-9.]+", version):
        raise SystemExit("Не удалось получить параметры Mac для запроса подписки.")
    headers = {"x-hwid": uuid[1], "x-device-os": "macOS", "x-ver-os": version,
               "x-device-model": "MacBook"}
    return "".join("header = " + json.dumps(f"{key}: {val}") + "\n"
                   for key, val in headers.items())


def read_node(value):
    if not value.startswith("https://"):
        return switch.parse_node(value), None
    if not urlsplit(value).hostname or any(char.isspace() or ord(char) < 32 for char in value):
        raise ValueError("Некорректная HTTPS-ссылка.")
    curl_config = "url = " + json.dumps(value, ensure_ascii=False) + "\n"
    results = set()
    device = device_headers(value)
    agents = ("FlClashX/v0.5.0-pre.8 core/v1.19.34 Platform/macos", "clash-verge/v2.0.0",
              "mihomo/1.19.35", "Happ/2.0", "v2rayN/6.60", "HiddifyNext/2.0.5")
    for index, agent in enumerate(agents):
        headers = device if index == 0 else ""
        redirects = [] if headers else ["--location", "--max-redirs", "4"]
        response = subprocess.run(
            ["/usr/bin/curl", "-q", "--config", "-", "--silent", "--fail", "--globoff", *redirects,
             "--proto", "=https", "--proto-redir", "=https",
             "--connect-timeout", "5", "--max-time", "8", "--max-filesize", "2097152",
             "--user-agent", agent],
            input=(curl_config + headers).encode(), stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        )
        if response.returncode:
            results.add({
                6: "DNS не разрешил имя сервера",
                7: "сервер недоступен",
                22: "сервер вернул ошибку HTTP",
                28: "истекло время загрузки",
                60: "сертификат сервера не прошёл проверку",
                63: "ответ больше 2 МиБ",
            }.get(response.returncode, f"ошибка curl {response.returncode}"))
            continue
        try:
            nodes = subscription_nodes(response.stdout)
        except (UnicodeError, subprocess.TimeoutExpired):
            nodes = []
        except ValueError as error:
            if str(error).startswith("Clash YAML"):
                results.add(str(error))
            continue
        if nodes:
            mode = "с HWID" if headers else "без HWID"
            print(f"Подписка {mode}. Подходящих нод: {len(nodes)}.")
            break
        if b"proxy-providers:" in response.stdout and b"proxies:" not in response.stdout:
            results.add("Clash YAML с внешними proxy-providers")
        elif b"proxies:" in response.stdout:
            results.add("Clash YAML без подходящих нод VLESS Reality TCP")
        else:
            results.add("ответ без подходящих URI или Clash YAML")
    else:
        raise ValueError("Подписка: " + "; ".join(sorted(results)))
    if len(nodes) == 1:
        return nodes[0]
    for index, (node, _) in enumerate(nodes, 1):
        print(f"{index}. {ascii(node['server'])}:{node['port']}")
    choice = input("Номер сервера: ").strip()
    if not choice.isdecimal() or len(choice) > len(str(len(nodes))) or not 1 <= int(choice) <= len(nodes):
        raise ValueError("Введите номер сервера из списка.")
    return nodes[int(choice) - 1]


def check_node(node):
    transport = node.get("network", "tcp")
    security = "Reality" if node.get("reality-opts") else ("TLS" if node.get("tls") else "без TLS")
    udp = "включён" if node.get("udp") else "выключен"
    print(f"Импорт прошёл. VLESS, {transport}, {security}, UDP {udp}.", flush=True)
    with tempfile.TemporaryDirectory(prefix="meowz-check-") as work:
        cmd, opts = switch.prepare(Path(work), node)
        try:
            subprocess.run(cmd + ["-t"], check=True, timeout=30, **opts)
        except subprocess.CalledProcessError:
            raise SystemExit("MeowZ отклонил конфиг. Причина в выводе ядра выше.") from None
        except subprocess.TimeoutExpired:
            raise SystemExit("MeowZ не завершил проверку за 30 секунд.") from None
    print("Конфиг принят. Проверка завершена без запуска TUN.")


DIAL_ERRORS = {
    "connection refused": "порт отклонил TCP-подключение",
    "connection reset": "соединение сброшено",
    "timeout": "истекло время ожидания",
    "timed out": "истекло время ожидания",
    "deadline exceeded": "истекло время ожидания",
    "network is unreachable": "сеть недоступна",
    "no route to host": "маршрут до сервера недоступен",
    "no such host": "имя сервера не разрешилось",
    "name or service not known": "имя сервера не разрешилось",
    "nodename nor servname provided": "имя сервера не разрешилось",
    "unexpected eof": "сервер закрыл соединение",
    "certificate": "ошибка сертификата",
}


def dial_summary(log):
    result = {label for token, label in DIAL_ERRORS.items() if token in log.lower()}
    return ", ".join(sorted(result)) or "причина не классифицирована"


def probe_core(work, node, binary, label, isolate_route):
    cmd, opts = switch.prepare(work, node)
    cmd[0] = binary
    profile = opts["cwd"] / "trial.yaml"
    config = json.loads(profile.read_text())
    config["tun"]["enable"] = False
    if isolate_route:
        config = {
            "mixed-port": 17890, "bind-address": "127.0.0.1",
            "allow-lan": False, "mode": "rule", "tun": {"enable": False},
            "proxies": [dict(node, name="sample")], "rules": ["MATCH,sample"],
        }
    profile.write_text(json.dumps(config))
    if isolate_route:
        env = dict(opts["env"], LC_ALL="C")
        try:
            validation = subprocess.run(cmd + ["-t"], cwd=opts["cwd"], env=env,
                                        capture_output=True, timeout=15)
        except subprocess.TimeoutExpired:
            return f"{label}: проверка профиля (-t) превысила 15 секунд"
        if validation.returncode:
            return f"{label}: проверка профиля (-t) завершилась с кодом {validation.returncode}"
    with tempfile.TemporaryFile() as log:
        result = probe_socks(cmd, opts, label, isolate_route, log)
        log.seek(0)
        lines = log.read().decode(errors="replace").splitlines()
        errors = "\n".join(line for line in lines if "dial" in line.lower() and "error" in line.lower())
        if errors:
            result += f"\n{label}: журнал подключения — {dial_summary(errors)}"
        return result


def probe_socks(cmd, opts, label, isolate_route, log):
    with subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT,
                          **opts) as process:
        try:
            for _ in range(60):
                if process.poll() is not None:
                    return f"{label}: ядро завершилось до запуска SOCKS5, код {process.returncode}"
                try:
                    with socket.create_connection(("127.0.0.1", 17890), timeout=0.2):
                        break
                except OSError:
                    time.sleep(0.2)
            else:
                return f"{label}: SOCKS5 не открылся за 12 секунд"
            targets = ["https://example.com/"]
            if isolate_route:
                targets.append("https://www.iana.org/")
            probes = [f"{label}: проверка профиля (-t) пройдена"] if isolate_route else []
            probes.extend(
                report.connectivity(url, f"{label}, {urlsplit(url).hostname}, SOCKS5 без TUN",
                                    "socks5h://127.0.0.1:17890")
                for url in targets
            )
            return "\n".join(probes)
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


def probe_node(node, compare=False, source=None):
    mihomo = Path("/Library/PrivilegedHelperTools/mihomo-lite/mihomo")
    if not mihomo.is_file():
        mihomo = Path("/opt/homebrew/bin/mihomo")
    cores = [("MeowZ", base / "meowz")]
    if compare:
        if not mihomo.is_file():
            raise SystemExit("Не найден установленный mihomo.")
        cores.insert(0, ("mihomo", mihomo))

    results = []
    variants = [("", node)]
    if compare:
        for label, binary in cores:
            code, version = report.run(str(binary), "-v")
            match = re.search(r"\bv?[0-9]+\.[0-9]+\.[0-9]+\b", version)
            if code == 0 and match:
                results.append(f"{label}: версия {match[0]}")
        try:
            port = subprocess.run(
                ["/usr/bin/nc", "-G", "4", "-vz", "--", node["server"], str(node["port"])],
                stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=6, text=True,
            )
            detail = "доступен" if port.returncode == 0 else dial_summary(port.stderr)
            results.append(f"Прямое TCP-соединение с портом ноды: {detail}, nc={port.returncode}")
        except subprocess.TimeoutExpired:
            results.append("Прямое TCP-соединение с портом ноды: истекло время ожидания")
        for host in ("example.com", "www.iana.org"):
            results.append(report.connectivity(f"https://{host}/", f"{host}, без VPN"))
        variants = [("после импорта", node)]
        if source is not None:
            known_keys = {
                "alpn", "client-fingerprint", "dialer-proxy", "encryption", "flow",
                "grpc-opts", "h2-opts", "http-upgrade-opts", "ip-version", "mptcp",
                "mux", "network", "packet-addr", "packet-encoding", "port", "reality-opts",
                "servername", "smux", "sni", "tfo", "tls", "udp", "ws-opts", "xhttp-opts", "xudp",
            }
            differing = {key for key in source.keys() | node.keys()
                         if key != "name" and (key not in source or key not in node
                                               or source[key] != node[key])}
            names = ", ".join(sorted(differing & known_keys)) or "—"
            results.append(f"Изменённые поля: {names}. Других полей: {len(differing - known_keys)}.")
            if source.get("dialer-proxy"):
                results.append("Исходная нода ссылается на dialer-proxy из профиля поставщика.")
            variants.insert(0, ("исходный Clash YAML", source))
        else:
            results.append("Исходная запись Clash YAML отсутствует. Проверяется импортированный URI.")

    for variant, proxy in variants:
        for label, binary in cores:
            trial_label = f"{label}, {variant}" if variant else label
            print(f"Проверяю {trial_label}…", flush=True)
            with tempfile.TemporaryDirectory(prefix="meowz-probe-") as work:
                try:
                    result = probe_core(Path(work), proxy, binary, trial_label, isolate_route=compare)
                except (OSError, ValueError, KeyError) as error:
                    result = f"{trial_label}: не удалось подготовить или запустить профиль ({type(error).__name__})"
            print(result)
            results.append(result)
    timestamp = datetime.now().astimezone().isoformat(timespec="seconds")
    section = "compare-no-tun" if compare else "meowz-no-tun"
    with report.REPORT.open("a", encoding="utf-8") as file:
        file.write(f"=== {section} | {timestamp} ===\n" + "\n".join(results) + "\n\n")
    print(f"Результат записан в {report.REPORT}")


def route_summary(trace, host, expected_name):
    prefix = f"{host}:443  ["
    for line in reversed(trace.splitlines()):
        if not line.startswith(prefix):
            continue
        rule, sep, chain = line[len(prefix):].partition("]  ->  ")
        if not sep or not chain:
            continue
        kind = rule.split("(", 1)[0]
        if not re.fullmatch(r"[a-zA-Z0-9_-]{1,32}", kind):
            kind = "другое"
        selected = chain.rsplit(" -> ", 1)[-1].strip()
        if selected == "DIRECT":
            route = "DIRECT"
        elif not expected_name:
            route = "имя выбранной ноды недоступно для сравнения"
        elif selected == expected_name:
            route = "имя ноды совпадает"
        else:
            route = "имя ноды отличается"
        return f"{host}: правило {kind}, {route}"
    return None


def verify_working(source):
    vpn = Path.home() / ".local/bin/vpn"
    expected_name = source.get("name") if source else None
    results = []
    for host in ("example.com", "www.iana.org"):
        url = f"https://{host}/"
        results.append(report.connectivity(url, f"{host}, рабочий профиль"))
        # Keep a sample connection open long enough for vpn trace to observe it.
        cmd = (*report.CURL, "--limit-rate", "32", "--output", "/dev/null", url)
        with subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as request:
            try:
                for _ in range(12):
                    code, trace = report.run(str(vpn), "trace", "500")
                    if code:
                        results.append(f"{host}: vpn trace недоступен, код {code}")
                        break
                    summary = route_summary(trace, host, expected_name)
                    if summary:
                        results.append(summary)
                        break
                    if request.poll() is not None:
                        results.append(f"{host}: соединение завершилось до записи в trace")
                        break
                    time.sleep(0.35)
                else:
                    results.append(f"{host}: маршрут не найден в trace")
            finally:
                if request.poll() is None:
                    request.terminate()
                    request.wait(timeout=3)
    timestamp = datetime.now().astimezone().isoformat(timespec="seconds")
    with report.REPORT.open("a", encoding="utf-8") as file:
        file.write(f"=== mihomo-working-route | {timestamp} ===\n" + "\n".join(results) + "\n\n")
    print("\n".join(results))
    print(f"Результат записан в {report.REPORT}")


def main():
    os.umask(0o077)
    if sys.argv[1] == "restore":
        restore()
        return
    checking = sys.argv[1] == "check"
    comparing = sys.argv[1] == "compare"
    probing = sys.argv[1] == "probe" or comparing
    working = sys.argv[1] == "working"
    if not (checking or working):
        if state.exists():
            raise SystemExit("Сначала выполните восстановление предыдущего запуска.")
        switch.check_idle()
    value = ""
    try:
        if not (comparing and sys.argv[2:] == ["--input"]):
            try:
                value = (base / "subscription.url").read_text().strip()
            except FileNotFoundError:
                pass
        if not value:
            value = getpass.getpass("HTTPS-подписка или vless:// (ввод скрыт): ").strip()
        node, source = read_node(value)
    except ValueError as error:
        if value.startswith("https://") and str(error).startswith(
                ("Подписка:", "Некорректная HTTPS", "Введите номер")):
            raise SystemExit(str(error)) from None
        raise SystemExit("Проверь формат ссылки. Нужен VLESS Reality TCP.") from None
    if working:
        verify_working(source)
        return
    if checking:
        check_node(node)
        return
    switch.check_idle()
    if probing:
        probe_node(node, compare=comparing, source=source)
        return
    print("Проверяю HTTPS через выбранную ноду MeowZ до включения TUN…", flush=True)
    with tempfile.TemporaryDirectory(prefix="meowz-preflight-") as work:
        result = probe_core(Path(work), node, base / "meowz", "MeowZ", isolate_route=True)
    print(result)
    if not re.search(r"HTTP=[23]\d{2}, curl=0,", result):
        raise SystemExit("Нода не прошла проверку HTTPS. TUN не запущен. "
                         "Выбери другую ноду или верни mihomo: vpn on --no-update")
    switch.check_idle()
    save_dns()
    signal.signal(signal.SIGHUP, signal.default_int_handler)
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    try:
        switch.run(state, "meowz", node)
    finally:
        if not processes():
            for profile in state.glob("meowz*/profile"):
                shutil.rmtree(profile, ignore_errors=True)
        print("Для возврата запустите 2-Восстановить.command")


if __name__ == "__main__":
    main()
