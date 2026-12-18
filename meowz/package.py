"""Package the desktop kernel and pin the resulting hashes in this client build."""
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def package(target, client):
    windows = "windows" in target
    source = Path("kernel-src")
    binary = (source / "target" / target / "release" / ("meowz.exe" if windows else "meowz")).resolve()
    with tempfile.TemporaryDirectory() as home:
        subprocess.run([binary, "-v"], cwd=home, env=dict(os.environ, MIHOMO_DIR=home),
                       check=True, timeout=30)
    dist = Path("dist")
    dist.mkdir(exist_ok=True)
    asset = dist / (client + ".meowz.zip")
    with zipfile.ZipFile(asset, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.write(binary, binary.name)
        archive.write(source / "LICENSE", "LICENSE.meowz.txt")
        if windows:
            subprocess.run(["bash", "scripts/fetch-wintun.sh", "--target", target,
                            "--outdir", "wintun"], cwd=source, check=True)
            archive.write(source / "wintun/wintun.dll", "wintun.dll")
            archive.write(source / "wintun/LICENSE.txt", "LICENSE.wintun.txt")
    if os.environ["GITHUB_REF"] == "refs/heads/develop":
        tag = "develop-windows" if windows else "develop"
    else:
        tag = "v" + Path("VERSION").read_text().strip()
    with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as env:
        print("MEOWZ_RELEASE_TAG=" + tag, file=env)
        print("MEOWZ_ARCHIVE_SHA256=" + digest(asset), file=env)
        print("MEOWZ_BINARY_SHA256=" + digest(binary), file=env)


def verify(client):
    """Fail publication if the shipped client and kernel came from different builds."""
    client = Path("dist") / client
    asset = client.with_name(client.name + ".meowz.zip")
    windows = client.suffix == ".exe"
    with zipfile.ZipFile(asset) as archive:
        if archive.testzip() is not None:
            raise ValueError("Corrupt MeowZ package")
        binary = archive.read("meowz.exe" if windows else "meowz")
        if windows and not (archive.read("wintun.dll") and archive.read("LICENSE.wintun.txt")):
            raise ValueError("Incomplete Wintun package")
    data = client.read_bytes()
    for sha in (digest(asset), hashlib.sha256(binary).hexdigest()):
        if sha.encode("ascii") not in data:
            raise ValueError(f"{client} is missing the MeowZ digest {sha}")


if __name__ == "__main__":
    if sys.argv[1] == "--verify":
        verify(sys.argv[2])
    else:
        package(*sys.argv[1:])
