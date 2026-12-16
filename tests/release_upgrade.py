"""Upgrade an installed client to the exact artifact awaiting publication."""
from functools import partial
from hashlib import sha256
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading

if os.getenv("RUNNER_ENVIRONMENT") != "github-hosted":
    sys.exit("Requires a disposable GitHub-hosted runner")

asset = Path("dist", sys.argv[1]).resolve()
version = Path("VERSION").read_text().strip()
target = Path("target").resolve()
triple = os.getenv("TARGET_TRIPLE")
target_args = ["--target", triple] if triple else []
build_output = target / triple if triple else target
exe_name = "vpn.exe" if sys.platform == "win32" else "vpn"
baselines = ("1.0.7", "1.0.10")


def run(*args, **kwargs):
    return subprocess.run(args, timeout=300, check=True, **kwargs)


def replace(path, before, after):
    source = path.read_text(encoding="utf-8")
    assert before in source, (path, before)
    path.write_text(source.replace(before, after, 1), encoding="utf-8")


with tempfile.TemporaryDirectory(prefix="vpn upgrade ") as name:
    root = Path(name)
    cfg = root / "config"
    cfg.mkdir()
    config = cfg / "config.yaml"
    config.write_text("rules: ['MATCH,DIRECT']\n")
    env = dict(os.environ, MIHOMO_DIR=str(cfg))
    system_install = sys.platform.startswith("linux") and asset.name.endswith("-tray")
    vpn = Path("/usr/local/bin/vpn") if system_install else root / exe_name
    assert not vpn.exists()

    release = root / "releases/download" / f"v{version}"
    release.mkdir(parents=True)
    latest = root / "releases/latest/download"
    latest.mkdir(parents=True)
    (latest / "VERSION").write_text(version + "\n")
    binary = release / asset.name
    sums = release / "SHA256SUMS.txt"
    expected = sha256(asset.read_bytes()).hexdigest()
    handler = partial(SimpleHTTPRequestHandler, directory=root)
    with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        base = f"http://127.0.0.1:{server.server_port}/releases/"
        # The published release predates Linux desktop builds.
        baselines_for_asset = () if asset.name.endswith("-tray") else baselines
        try:
            for old_version in (*baselines_for_asset, "0.0.0"):
                old = root / old_version
                if old_version in baselines:
                    archive = root / f"{old_version}.zip"
                    run("git", "archive", "--format=zip", "-o", archive, f"v{old_version}")
                    shutil.unpack_archive(archive, old)
                else:
                    for folder in ["src", "windows"]:
                        shutil.copytree(folder, old / folder)
                    for file in ["Cargo.toml", "Cargo.lock", "build.rs", "experiments/meowz/install-macos.sh"]:
                        (old / file).parent.mkdir(parents=True, exist_ok=True)
                        shutil.copy2(file, old / file)
                    replace(old / "src/paths.rs", 'env!("CARGO_PKG_VERSION")', '"0.0.0"')

                # Route only the test builds to the fixture. The artifact stays byte-for-byte intact.
                version_file = old / "src/system/update_check.rs"
                upgrade_file = old / "src/system/upgrade.rs"
                if old_version == "1.0.7":
                    version_file = upgrade_file = old / "src/system.rs"
                endpoint = "https://github.com/{GITHUB_REPO}/releases/"
                replace(version_file, endpoint + "{RELEASE_CHANNEL}", base + "{RELEASE_CHANNEL}")
                replace(upgrade_file, endpoint + "download/{tag}", base + "download/{tag}")
                replace(upgrade_file, ".https_only(true)", ".https_only(false)")
                if old_version == "0.0.0":
                    replace(version_file, ".https_only(true)", ".https_only(false)")
                features = ["--features", "linux-tray"] if asset.name.endswith("-tray") else []
                run("cargo", "build", "--locked", "--target-dir", target, *target_args, *features, cwd=old)
                previous = build_output / "debug" / exe_name
                if system_install:
                    run("sudo", "install", "-m", "755", previous, vpn)
                else:
                    shutil.copy2(previous, vpn)
                original = sha256(vpn.read_bytes()).hexdigest()
                assert run(vpn, "version", env=env, capture_output=True).stdout.strip() == f"mihomo-lite v{old_version}".encode()

                sums.write_text(f"{expected}  {asset.name}\n")
                binary.write_bytes(b"corrupted")
                failed = subprocess.run([vpn, "upgrade", "client"], env=env, timeout=90)
                assert failed.returncode == 1 and sha256(vpn.read_bytes()).hexdigest() == original

                if old_version == "0.0.0":
                    shutil.copy2(previous, binary)
                    sums.write_text(f"{original}  {asset.name}\n")
                    failed = subprocess.run([vpn, "upgrade", "client"], env=env, timeout=90)
                    assert failed.returncode == 1 and sha256(vpn.read_bytes()).hexdigest() == original

                sums.write_text(f"{expected}  {asset.name}\n")
                shutil.copy2(asset, binary)
                run(vpn, "upgrade", "client", env=env)
                assert run(vpn, "version", env=env, capture_output=True).stdout.strip() == f"mihomo-lite v{version}".encode()
                assert sha256(vpn.read_bytes()).hexdigest() == expected
                assert config.read_text() == "rules: ['MATCH,DIRECT']\n"
                if sys.platform == "win32":
                    assert (cfg / "launcher.version").read_text().strip() == version
        finally:
            server.shutdown()
            if system_install:
                run("sudo", "rm", "-f", vpn)
