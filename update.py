#!/usr/bin/env python3
import os
import platform
import re
import shutil
import subprocess
import sys

SYSTEM = platform.system()


def get_paths() -> tuple[str, str]:
    env_dir = os.environ.get("MIHOMO_DIR")
    if SYSTEM == "Darwin":
        base = env_dir or ("/opt/homebrew/etc/mihomo" if os.path.isdir("/opt/homebrew") else "/usr/local/etc/mihomo")
        bin_path = shutil.which("mihomo") or (
            "/opt/homebrew/bin/mihomo" if os.path.exists("/opt/homebrew/bin/mihomo") else "/usr/local/bin/mihomo"
        )
    elif SYSTEM == "Linux":
        base = env_dir or "/etc/mihomo"
        bin_path = shutil.which("mihomo") or "/usr/local/bin/mihomo"
    elif SYSTEM == "Windows":
        default_dir = os.path.join(os.environ.get("LOCALAPPDATA", os.path.expanduser("~")), "mihomo")
        base = env_dir or default_dir
        bin_path = shutil.which("mihomo") or os.path.join(base, "mihomo.exe")
    else:
        base = env_dir or os.path.expanduser("~/.config/mihomo")
        bin_path = shutil.which("mihomo") or "mihomo"
    return base, bin_path


BASE, MIHOMO = get_paths()
URL_FILE = os.path.join(BASE, "subscription.url")
CFG = os.path.join(BASE, "config.yaml")
NEW_CFG = os.path.join(BASE, "config.yaml.new")
BAK_CFG = os.path.join(BASE, "config.yaml.bak")


def patch_config(text: str) -> str:
    text = re.sub(r"^unified-delay:\s*\S+", "unified-delay: false", text, flags=re.M)
    text = re.sub(r"^log-level:\s*\S+", "log-level: error", text, flags=re.M)
    text = re.sub(r"^tcp-concurrent:\s*\S+", "tcp-concurrent: false", text, flags=re.M)

    # Remove single-line keys if already present to avoid duplicate YAML keys
    for key in ("external-ui", "external-ui-url", "find-process-mode", "geodata-loader"):
        text = re.sub(rf"^{key}:.*\n?", "", text, flags=re.M)

    extra_lines = [
        "external-ui: ui",
        'external-ui-url: "https://github.com/Zephyruso/zashboard/releases/latest/download/dist.zip"',
        "find-process-mode: off",
        "geodata-loader: memconservative",
    ]
    if "external-controller-cors:" not in text:
        extra_lines = [
            "external-controller-cors:",
            "  allow-origins:",
            '    - "*"',
            "  allow-private-network: true",
        ] + extra_lines
    extra = "\n".join(extra_lines)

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


def get_device_headers() -> tuple[str, str, str, str]:
    hwid = ""
    if SYSTEM == "Darwin":
        try:
            out = subprocess.check_output(["ioreg", "-rd1", "-c", "IOPlatformExpertDevice"], text=True)
            m = re.search(r'"IOPlatformUUID"\s*=\s*"([^"]+)"', out)
            hwid = m.group(1) if m else ""
        except Exception:
            pass
        return hwid, "macOS", platform.mac_ver()[0] or "15.0", "MacBook"
    if SYSTEM == "Linux":
        for p in ("/etc/machine-id", "/var/lib/dbus/machine-id"):
            if os.path.exists(p):
                with open(p, "r") as f:
                    hwid = f.read().strip()
                break
        return hwid, "Linux", platform.release(), platform.machine()
    if SYSTEM == "Windows":
        try:
            import winreg
            with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Cryptography") as k:
                hwid, _ = winreg.QueryValueEx(k, "MachineGuid")
        except Exception:
            pass
        return str(hwid), "Windows", platform.version(), "PC"
    return hwid, SYSTEM, platform.release(), platform.machine()


def save_url(url: str) -> None:
    os.makedirs(BASE, exist_ok=True)
    with open(URL_FILE, "w", encoding="utf-8") as f:
        f.write(url.strip() + "\n")
    if SYSTEM != "Windows":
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

    with open(URL_FILE, "r", encoding="utf-8") as f:
        url = f.read().strip()

    hwid, dev_os, ver_os, model = get_device_headers()
    curl_bin = "curl.exe" if SYSTEM == "Windows" else "curl"
    print("Скачиваю свежую подписку...")
    dl = subprocess.run(
        [
            curl_bin, "-fsSL",
            "-A", "FlClashX/v0.5.0-pre.8 core/v1.19.34 Platform/macos",
            "-H", f"x-hwid: {hwid}",
            "-H", f"x-device-os: {dev_os}",
            "-H", f"x-ver-os: {ver_os}",
            "-H", f"x-device-model: {model}",
            "--max-time", "20",
            url,
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if dl.returncode != 0:
        print("Ошибка скачивания:", dl.stderr.strip())
        return 1

    raw = dl.stdout
    if "proxies:" not in raw and "proxy-providers:" not in raw:
        print("Ошибка: ответ не похож на Clash/mihomo конфиг.")
        return 1

    patched = patch_config(raw)
    with open(NEW_CFG, "w", encoding="utf-8") as f:
        f.write(patched)

    print("Проверяю конфиг через mihomo -t...")
    res = subprocess.run(
        [MIHOMO, "-t", "-f", NEW_CFG, "-d", BASE],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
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
