"""Measure macOS client updates with local HTTP, real validators and simulated service/API."""
import argparse
import csv
import http.server
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from types import SimpleNamespace

from run import profile, snapshot


def build(repo, work, name):
    # Instrument a private copy only. Reuse the service double from the rollback tests.
    source = work / name
    source.mkdir()
    for file in ("Cargo.toml", "Cargo.lock", "build.rs", "VERSION"):
        shutil.copy(repo / file, source)
    src = source / "src"
    shutil.copytree(repo / "src", src)
    main = src / "main.rs"
    declarations, entry, _ = main.read_text().partition("fn main() {")
    if not entry:
        raise RuntimeError("Missing client entry point")
    main.write_text("#![allow(unused)]\n" + declarations
                    + Path(__file__).with_name("update_main.rs").read_text())

    def edit(path, old, new, count=1):
        file = src / path
        text = file.read_text()
        if text.count(old) != count:
            raise RuntimeError(f"Unexpected source in {path}: {old}")
        file.write_text(text.replace(old, new))

    edit("config.rs", "crate::system::core_switch::smoke_profile(paths)", "true")
    edit("config.rs", " && core_switch::observed(paths)?.is_none()", "")
    edit("core.rs", "crate::system::core_switch::smoke_binary(paths)",
         'std::env::var_os("TEST_MEOWZ").map(PathBuf::from)')
    reload = "system/core_switch/reload.rs"
    tests = (src / "system/core_switch/tests.rs").read_text()
    fake = tests[tests.index("#[derive(Default)]\nstruct Fake"):tests.index("fn stage(")]
    edit(reload, "use crate::api::api_request;", """
use super::{Groups, Startup};
use Core::{MeowZ, Mihomo};
fn api_request(_: &Paths, _: &str, path: &str, _: Option<&serde_json::Value>, _: u64) -> Result<()> {
    println!("PUT {path}");
    Ok(())
}
""" + fake)
    edit(reload, "runtime_service(paths)?;", "", 2)
    edit(reload, "let mut service = PlatformService(paths);", """
    let mut service = Fake {
        active: (std::env::args().nth(1).unwrap() != "on").then_some(MeowZ),
        fault: if std::env::var_os("FAIL_START").is_some() { "once" } else { "" },
        ..Default::default()
    };""")
    edit(reload, "if action == Update::Restart {",
         'println!("ACTION {action:?}"); if action == Update::Restart {')
    target = work / "target"
    subprocess.run(["cargo", "build", "--release", "--offline", "--locked"],
                   cwd=source, env=dict(os.environ, CARGO_TARGET_DIR=str(target)), check=True)
    return shutil.copy(target / "release/vpn", work / (name + "-vpn"))


def subscription(simple=False):
    doc = profile(SimpleNamespace(mode="skip", alpn=1), 0, "", 2)
    if not simple:
        for node in doc["proxies"]:
            node.update({
                "network": "ws", "udp": True, "packet-encoding": "xudp",
                "smux": {"enabled": True, "protocol": "smux", "padding": False},
                "ws-opts": {"path": "/", "headers": {"Host": "bench.test"}},
            })
    return json.dumps({
        "proxies": doc["proxies"], "proxy-providers": doc["proxy-providers"],
        "proxy-groups": [{"name": "Test", "type": "select", "use": ["p0"]}],
        "rules": ["MATCH,Test"],
    }).encode() + b"\n"


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        assert self.path == "/subscription"
        self.send_response(200)
        self.send_header("Content-Length", str(len(self.server.body)))
        self.end_headers()
        self.wfile.write(self.server.body)

    def log_message(self, *args):
        pass


def invoke(binary, home, mode, loops=1, fail=False, idle=0):
    env = dict(HOME=str(home), MIHOMO_DIR=str(home), TMPDIR=str(home),
               PATH=os.environ["PATH"], TEST_MEOWZ=os.environ["TEST_MEOWZ"],
               TEST_MIHOMO=os.environ["TEST_MIHOMO"])
    if fail:
        env["FAIL_START"] = "1"
    with subprocess.Popen([binary, mode, str(loops), str(idle + 2 if idle else 0)],
                          cwd=home, env=env, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True) as proc:
        output = ""
        rows = []
        for line in proc.stdout:
            output += line
            if line.startswith("SAMPLE "):
                cycle, ms, *sizes = map(int, line.split()[1:])
                rows.append([cycle, ms, *(round(x / 2**20, 2) for x in sizes)])
                if cycle == loops and idle:
                    end = time.monotonic()
                    for sec in sorted({60, 300, idle}):
                        if sec <= idle:
                            time.sleep(max(0, end + sec - time.monotonic()))
                            print(binary.name, sec, snapshot(proc.pid), file=sys.stderr)
        if proc.wait() or len(rows) != loops:
            raise RuntimeError(output)
        return output, rows


def setup(home, server):
    home.mkdir()
    (home / "meowz").mkdir()
    (home / "managed-core.txt").write_text("meowz")
    (home / "api.secret").write_text("synthetic")
    (home / "subscription.url").write_text(f"http://127.0.0.1:{server.server_port}/subscription")


def profiles(home):
    return [(home / folder / "config.yaml").read_bytes() for folder in ("", "meowz")]


def scenarios(binary, home, server):
    original = profiles(home)
    body = server.body
    for bad, expected in [
        (b"proxies: [", "Локальная подписка должна вернуть Clash YAML"),
        (body.replace(b"MATCH,Test", b"MATCH,MissingGroup"), "Проверка не прошла"),
    ]:
        server.body = bad
        out, _ = invoke(binary, home, "error")
        assert "EXPECTED " + expected in out and profiles(home) == original, out
        out, _ = invoke(binary, home, "on")
        assert "Запускаю текущий профиль" in out and profiles(home) == original, out
    server.body = body.replace(b'"port": 2', b'"port": 3')
    out, _ = invoke(binary, home, "error", fail=True)
    assert "Прежний профиль восстановлен" in out and profiles(home) == original, out
    server.body = body.replace(b"MATCH,Test", b"MATCH,REJECT")
    out, _ = invoke(binary, home, "update")
    assert "ACTION Rules" in out and "PUT /configs" in out, out
    assert all(b"MATCH,REJECT" in p for p in profiles(home))
    server.body = body.replace(b'"port": 2', b'"port": 3')
    out, _ = invoke(binary, home, "tray")
    assert "ACTION Restart" in out and all(b"port: 3\n" in p for p in profiles(home)), out
    server.body = b"proxies:\n  - {name: demo, type: http, server: 127.0.0.1, port: 1}\n"
    invoke(binary, home, "update")
    saved = profiles(home)
    server.body = server.body.replace(b"demo", b"new")
    out, _ = invoke(binary, home, "update")
    assert "PUT /providers/proxies/sub" in out and profiles(home) == saved, out
    for folder in ("", "meowz"):
        assert (home / folder / "sub.txt").read_bytes() == server.body
    server.body = body


def measure(binaries, root, runs, loops, idle, simple=False):
    with http.server.HTTPServer(("127.0.0.1", 0), Handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        server.body = subscription(simple)
        writer = csv.writer(sys.stdout, lineterminator="\n")
        writer.writerow(["run", "variant", "mode", "cycle", "elapsed_ms", "footprint_MiB",
                         "peak_MiB", "children_maxrss_MiB"])
        reference = None
        for i in range(runs):
            order = binaries[i % len(binaries):] + binaries[:i % len(binaries)]
            for name, binary in order:
                home = root / f"{name}-{i}"
                setup(home, server)
                for mode in ("on", "update", "tray"):
                    count = loops if mode == "tray" else 1
                    out, rows = invoke(binary, home, mode, count, idle=idle if mode == "tray" else 0)
                    assert out.count("Профиль MeowZ обновлён") == count, out
                    if mode != "on":
                        assert out.count("ACTION Unchanged") == count, out
                    if reference is None:
                        reference = profiles(home)
                    assert reference == profiles(home)
                    for row in rows:
                        writer.writerow([i + 1, name, mode, *row])
                    sys.stdout.flush()
                if not i:
                    scenarios(binary, home, server)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sources", nargs="+", type=Path, help="client source trees, baseline first")
    parser.add_argument("--loops", type=int, default=6)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--idle", type=int, default=0, help="seconds after each tray series")
    parser.add_argument("--simple", action="store_true", help="omit WebSocket, UDP, xudp and smux fields")
    args = parser.parse_args()
    if sys.platform != "darwin" or min(args.runs, args.loops) < 1 or args.idle < 0:
        parser.error("requires macOS, positive runs/loops and nonnegative idle")
    for key in ("TEST_MIHOMO", "TEST_MEOWZ"):
        os.environ[key] = str(Path(os.environ[key]).resolve(strict=True))
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        binaries = [(f"v{i}", build(repo, root, f"v{i}")) for i, repo in enumerate(args.sources)]
        measure(binaries, root, args.runs, args.loops, args.idle, args.simple)
