"""Install the built artifact on a disposable GitHub-hosted runner."""
import hashlib
import http.server
import os
from pathlib import Path
import shutil
import subprocess
import sys
import threading
import time
import urllib.request

if os.getenv("RUNNER_ENVIRONMENT") != "github-hosted":
    sys.exit("Requires a disposable GitHub-hosted runner")

windows = sys.platform == "win32"
mac = sys.platform == "darwin"
# The Windows backend checks readiness on the client's standard API port.
controller_port = 9090 if windows else 19090
if windows:
    cfg = Path(os.environ["LOCALAPPDATA"]) / "mihomo"
    vpn = cfg / "bin/vpn.exe"
elif mac:
    cfg = Path("/opt/homebrew" if Path("/opt/homebrew").exists() else "/usr/local") / "etc/mihomo"
    vpn = Path.home() / ".local/bin/vpn"
else:
    cfg = Path("/etc/mihomo")
    vpn = Path("/usr/local/bin/vpn")
    os.environ.setdefault("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")
    subprocess.run(["sudo", "loginctl", "enable-linger", os.environ["USER"]], check=True)
assert not cfg.exists() and not vpn.exists()
asset = Path("dist") / sys.argv[1]
digest = hashlib.sha256(asset.read_bytes()).hexdigest()
(asset.parent / "SHA256SUMS.txt").write_text(f"{digest}  {asset.name}\n")


def run(*args, **kwargs):
    return subprocess.run(args, check=True, timeout=100, **kwargs)


def wait_for(predicate):
    for _ in range(60):
        if predicate():
            return
        time.sleep(0.5)
    raise RuntimeError(f"Timeout waiting for {predicate}")


def online():
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{controller_port}/version", timeout=1) as r:
            return b"version" in r.read()
    except OSError:
        return False


# Only the client download URL changes. The installer fetches the real core.
with http.server.ThreadingHTTPServer(("127.0.0.1", 0), http.server.SimpleHTTPRequestHandler) as server:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_port}/dist"
    develop = os.environ.get("GITHUB_REF") == "refs/heads/develop"
    if windows:
        source = Path("windows/install.ps1").read_text(encoding="utf-8-sig")
        source = source.replace("https://github.com/fluffystuks/mihomo-lite/releases/latest/download", url)
        source = source.replace("https://github.com/fluffystuks/mihomo-lite/releases/download/develop", url)
        script = Path(os.environ["RUNNER_TEMP"]) / "setup.ps1"
        script.write_text(source, encoding="utf-8-sig")
        install = ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script]
    else:
        source = Path("install.sh").read_text()
        source = source.replace("https://github.com/$GITHUB_REPO/releases/latest/download", url)
        source = source.replace("https://github.com/$GITHUB_REPO/releases/download/develop", url)
        install = ["bash", "-c", source, "install.sh"]
    if develop:
        install.append("-Develop" if windows else "--develop")
    run(*install)
    assert hashlib.sha256(vpn.read_bytes()).hexdigest() == digest
    run(vpn, "version")
    (cfg / "subscription.url").write_text("https://127.0.0.1:1/")
    assert subprocess.run([vpn, "on"], timeout=20).returncode == 1
    # Limit TUN routes to a documentation subnet so the Actions agent stays connected.
    config = f"external-controller: 127.0.0.1:{controller_port}\nrules: ['MATCH,DIRECT']\n"
    if not windows:
        config += "tun:\n  enable: true\n  auto-route: true\n  route-address: [192.0.2.0/24]\n"
    (cfg / "config.yaml").write_text(config)
    if os.environ.get("GITHUB_REF_TYPE") == "tag" or os.environ.get("GITHUB_REF") == "refs/heads/main":
        # Exercise the actual upgrade path against the published stable channel.
        # Build a lower version without touching release metadata or artifacts.
        old = Path(os.environ["RUNNER_TEMP"]) / "upgrade-client"
        old.mkdir()
        for folder in ["src", "windows"]:
            shutil.copytree(folder, old / folder)
        if mac:
            (old / "experiments/meowz").mkdir(parents=True)
            shutil.copy("experiments/meowz/install-macos.sh", old / "experiments/meowz")
        for file in ["Cargo.lock", "build.rs"]:
            shutil.copy(file, old)
        version = Path("VERSION").read_text().strip()
        manifest = Path("Cargo.toml").read_text().replace(f'version = "{version}"', 'version = "0.0.0"', 1)
        (old / "Cargo.toml").write_text(manifest)
        target = Path("target").resolve()
        run("cargo", "build", "--offline", "--target-dir", target, cwd=old)
        previous = target / "debug" / vpn.name
        if not mac and not windows:
            run("sudo", "install", "-m", "755", previous, vpn)
        else:
            shutil.copy2(previous, vpn)
        assert b"v0.0.0" in run(vpn, "version", stdout=subprocess.PIPE).stdout
        run(vpn, "upgrade", "client")
        assert b"v0.0.0" not in run(vpn, "version", stdout=subprocess.PIPE).stdout
    run(*install)
    assert hashlib.sha256(vpn.read_bytes()).hexdigest() == digest
    assert (cfg / "config.yaml").read_text() == config
    server.shutdown()
(asset.parent / "SHA256SUMS.txt").unlink()
run(vpn, "on")
wait_for(online)
run(vpn, "off")
wait_for(lambda: not online())
run(vpn, "on", "--no-update")
wait_for(online)
if windows:
    run("taskkill", "/F", "/IM", "mihomo.exe")
else:
    run("sudo", "pkill", "-KILL", "-x", "mihomo")
wait_for(lambda: not online())
run("curl.exe" if windows else "curl", "-fsSI", "--max-time", "15", "https://github.com/")
if windows or mac:
    run(vpn, "on", "--no-update")
wait_for(online)
run(vpn, "off")
wait_for(lambda: not online())
for feature in ["autostart", "autoupdate"]:
    run(vpn, feature, "on")
    run(vpn, feature, "status")
    if feature == "autoupdate":
        for hours in (24, 25, 168):
            run(vpn, feature, "on", str(hours))
            assert (cfg / "autoupdate.hours").read_text().strip() == str(hours)
            if windows:
                run("powershell.exe", "-NoProfile", "-Command",
                    "$ErrorActionPreference = 'Stop'; "
                    "$job = Get-ScheduledTask -TaskName mihomo-lite-autoupdate; "
                    "$repeat = $job.Triggers[0].Repetition; "
                    f"if ([Xml.XmlConvert]::ToTimeSpan($repeat.Interval).TotalHours -ne {hours} "
                    "-or $repeat.Duration) { throw 'Incorrect repetition' }")
    run(vpn, feature, "off")
run(vpn, "uninstall", input=b"y\n")
wait_for(lambda: not cfg.exists() and not vpn.exists())
