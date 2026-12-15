"""Check the real client update transaction with a live TCP stream."""
import http.client
import json
from pathlib import Path
import socket
import subprocess
import sys


def check_stream(stream):
    stream.sendall(b"check\n")
    with stream.makefile("rb") as reader:
        if reader.readline(64) != b"smoke-b\n":
            raise RuntimeError("Поток не получил ответ от smoke-b")


def connect():
    stream = socket.create_connection(("127.0.0.1", 7890), timeout=5)
    stream.sendall(b"CONNECT 192.0.2.1:443 HTTP/1.1\r\nHost: 192.0.2.1:443\r\n\r\n")
    response = http.client.HTTPResponse(stream)
    response.begin()
    if response.status != 200:
        raise RuntimeError(f"CONNECT HTTP {response.status}")
    return stream


def check_group(members):
    api = http.client.HTTPConnection("127.0.0.1", 9090, timeout=3)
    api.request("GET", "/proxies", headers={"Authorization": f"Bearer {secret}"})
    group = json.load(api.getresponse())["proxies"]["Smoke"]
    api.close()
    if group["now"] != "smoke-b" or set(group["all"]) != set(members):
        raise RuntimeError(f"Выбор или состав группы изменился: {group['now']} {group['all']}")
    print("Smoke:", group["all"], "→", group["now"], flush=True)


def update(version, expect_rollback=False):
    (trial / "subscription-version").write_text(f"nodes-{version}\n")
    result = subprocess.run([client, "update"], stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True, timeout=35)
    print(result.stdout, flush=True)
    if expect_rollback:
        if result.returncode != 1 or "Прежняя подписка восстановлена" not in result.stdout:
            raise RuntimeError("Откат не подтверждён")
    else:
        result.check_returncode()


if __name__ == "__main__":
    client, profile_path, trial_path = sys.argv[1:]
    profile = Path(profile_path)
    trial = Path(trial_path)
    secret = (profile / "api.secret").read_text().strip()
    files = [profile / name for name in ("sub.txt", "meowz/sub.txt")]
    check_group(["smoke-a", "smoke-b"])
    with connect() as held:
        check_stream(held)
        update(2)
        members = ["smoke-a", "smoke-b", "smoke-c"]
        check_group(members)
        saved = files[0].read_bytes()
        if b"smoke-c" not in saved or files[1].read_bytes() != saved:
            raise RuntimeError("Обновление файлов sub.txt не подтверждено")
        check_stream(held)
        update(3, expect_rollback=True)
        check_group(members)
        if any(path.read_bytes() != saved for path in files):
            raise RuntimeError("После отката изменился sub.txt")
        check_stream(held)
        with connect() as fresh:
            check_stream(fresh)
    print("Провайдер, откат, прежний и новый потоки через smoke-b: PASS")
