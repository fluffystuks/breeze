"""Local Mac trial."""
import getpass
import os
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import tempfile
import time
from urllib.parse import parse_qs, urlsplit
from uuid import UUID

from guest import PORT, Usage, configure, guard, select, snapshot

ROOT = Path(__file__).resolve().parents[2]


def parse_node(link):
    url = urlsplit(link.strip())
    q = {k: v for k, [v] in parse_qs(url.query, strict_parsing=True).items()}
    if (url.scheme != "vless" or not url.hostname or not url.port or url.password
            or url.path not in ("", "/") or q.get("security") != "reality"
            or q.get("type", "tcp") not in ("tcp", "raw")
            or q.get("encryption", "none") != "none"
            or q.get("flow", "") not in ("", "xtls-rprx-vision")
            or not q.get("sni") or not q.get("pbk")
            or q.keys() - set("security type encryption flow sni pbk sid fp spx headerType".split())
            or q.get("headerType", "none") != "none" or q.get("spx", "/") != "/"):
        raise ValueError("Нужна тестовая ссылка VLESS Reality TCP")
    return {"type": "vless", "server": url.hostname, "port": url.port,
            "uuid": str(UUID(url.username or "")), "tls": True, "udp": True,
            "flow": q.get("flow", ""), "servername": q["sni"],
            "client-fingerprint": q.get("fp", "chrome"),
            "reality-opts": {"public-key": q["pbk"], "short-id": q.get("sid", "")}}


def interfaces():
    return {i for i in subprocess.check_output(["ifconfig", "-l"], text=True).split()
            if i.startswith("utun")}


def check_idle():
    for name in ("mihomo", "meowz"):
        if subprocess.run(["pgrep", "-x", name], stdout=subprocess.DEVNULL).returncode != 1:
            raise SystemExit("Сначала остановите другие ядра.")
    for number in (PORT, 17890):
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", number))


def prepare(work, node):
    home = work / "profile"
    shutil.copytree(ROOT / "lab" / "smart-ru" / "patched", home)
    configure(home, node)
    cmd = [ROOT / "meowz", "-d", home, "-f", home / "trial.yaml"]
    env = dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin", HOME=str(home), MIHOMO_DIR=str(home),
               GOGC="50", GOMEMLIMIT="64MiB")
    return cmd, dict(cwd=home, env=env)


def run(root, core, node):
    check_idle()
    work = Path(tempfile.mkdtemp(dir=root, prefix=core))
    cmd, opts = prepare(work, node)
    before = interfaces()
    snapshot(work / "before")
    print("Снимки и журнал:", work)
    with (work / "core.log").open("w") as log:
        opts.update(stdout=log, stderr=subprocess.STDOUT)
        subprocess.run(cmd + ["-t"], check=True, timeout=30, **opts)
        check_idle()
        proc = subprocess.Popen(cmd, start_new_session=True, **opts)
        try:
            for _ in range(150):
                if proc.poll() is not None:
                    raise SystemExit("Ядро завершилось. Проверьте журнал и DNS.")
                if interfaces() - before:
                    try:
                        select(opts["cwd"])
                        break
                    except ConnectionRefusedError:
                        pass
                time.sleep(.1)
            else:
                raise SystemExit("Не подтверждён запуск utun и API.")
            snapshot(work / "during")
            print("Запущено:", core, "Проверьте внешний IP и DNS.")
            usage = Usage(proc.pid)
            while proc.poll() is None:
                print(f"Память ядра: {usage.read()[0]:.2f} МиБ")
                if input("Enter — остановить, m — замер памяти: ") != "m":
                    break
            if proc.poll() is not None:
                raise SystemExit("Аварийное завершение. Проверьте сеть VM.")
        finally:
            if proc.poll() is None:
                proc.terminate()
            proc.wait(timeout=20)
            time.sleep(2)
            snapshot(work / "after")
            if interfaces() != before or any(
                    (work / "before" / key).read_bytes() != (work / "after" / key).read_bytes()
                    for key in ("services.json", "dns")):
                raise SystemExit("Состояние utun или DNS изменилось. Запустите восстановление.")
    print("Ядро остановлено.")


