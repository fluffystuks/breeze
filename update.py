#!/usr/bin/env python3
import os
import re
import subprocess
import sys

BASE = "/opt/homebrew/etc/mihomo"
URL_FILE = os.path.join(BASE, "subscription.url")
CFG = os.path.join(BASE, "config.yaml")
NEW_CFG = os.path.join(BASE, "config.yaml.new")
BAK_CFG = os.path.join(BASE, "config.yaml.bak")
MIHOMO = "/opt/homebrew/bin/mihomo"


def patch_config(text: str) -> str:
    text = re.sub(r"^unified-delay:\s*\S+", "unified-delay: false", text, flags=re.M)
    text = re.sub(r"^log-level:\s*\S+", "log-level: error", text, flags=re.M)
    text = re.sub(r"^tcp-concurrent:\s*\S+", "tcp-concurrent: false", text, flags=re.M)

    extra = (
        "external-controller-cors:\n"
        "  allow-origins:\n"
        '    - "*"\n'
        "  allow-private-network: true\n"
        "external-ui: ui\n"
        "find-process-mode: off\n"
        "geodata-loader: memconservative"
    )
    if "external-controller:" in text:
        text = re.sub(
            r"^(external-controller:\s*.*)$",
            rf"\1\n{extra}",
            text,
            count=1,
            flags=re.M,
        )
    else:
        text = f"external-controller: 127.0.0.1:9090\n{extra}\n" + text

    text = re.sub(r"(^tun:\n\s+enable:\s*)\S+", r"\1true", text, count=1, flags=re.M)
    text = re.sub(r"(^sniffer:\n\s+enable:\s*)\S+", r"\1false", text, count=1, flags=re.M)
    return text


def get_hwid() -> str:
    try:
        out = subprocess.check_output(
            ["ioreg", "-rd1", "-c", "IOPlatformExpertDevice"], text=True
        )
        m = re.search(r'"IOPlatformUUID"\s*=\s*"([^"]+)"', out)
        return m.group(1) if m else ""
    except Exception:
        return ""


def save_url(url: str) -> None:
    os.makedirs(BASE, exist_ok=True)
    with open(URL_FILE, "w") as f:
        f.write(url.strip() + "\n")
    os.chmod(URL_FILE, 0o600)
    print(f"Ссылка подписки сохранена в {URL_FILE}")


def main() -> int:
    if len(sys.argv) >= 3 and sys.argv[1] in ("add", "--add"):
        new_url = sys.argv[2].strip()
        if not new_url.startswith(("http://", "https://")):
            print("Ошибка: укажите корректную ссылку http:// или https://")
            return 1
        save_url(new_url)
    elif len(sys.argv) > 1:
        print("Использование: update.py [add <URL>]")
        return 1

    if not os.path.exists(URL_FILE):
        print(f"Не найден файл со ссылкой: {URL_FILE}")
        print("Добавьте подписку командой: vpn add <URL>")
        return 1

    with open(URL_FILE, "r") as f:
        url = f.read().strip()

    hwid = get_hwid()
    print("Скачиваю свежую подписку...")
    dl = subprocess.run(
        [
            "curl", "-fsSL",
            "-A", "FlClashX/v0.5.0-pre.8 core/v1.19.34 Platform/macos",
            "-H", f"x-hwid: {hwid}",
            "-H", "x-device-os: macOS",
            "-H", "x-ver-os: 15.0",
            "-H", "x-device-model: MacBook",
            "--max-time", "20",
            url,
        ],
        capture_output=True,
        text=True,
    )
    if dl.returncode != 0:
        print("Ошибка скачивания:", dl.stderr.strip())
        return 1

    raw = dl.stdout
    if "proxies:" not in raw and "proxy-providers:" not in raw:
        print("Ошибка: ответ не похож на Clash/mihomo конфиг.")
        return 1

    patched = patch_config(raw)
    with open(NEW_CFG, "w") as f:
        f.write(patched)

    print("Проверяю конфиг через mihomo -t...")
    res = subprocess.run(
        [MIHOMO, "-t", "-f", NEW_CFG, "-d", BASE],
        capture_output=True,
        text=True,
    )
    if res.returncode != 0:
        print("Проверка не прошла! Старый конфиг сохранён.")
        print(res.stdout, res.stderr)
        os.remove(NEW_CFG)
        return 1

    if os.path.exists(CFG):
        os.replace(CFG, BAK_CFG)
    os.replace(NEW_CFG, CFG)
    print("Конфиг обновлён успешно!")
    return 0


if __name__ == "__main__":
    sys.exit(main())
