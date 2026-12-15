"""Offline config validation only. Never starts a proxy or installs routes."""
import argparse
import base64
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]


def run(home, *args):
    env = dict(os.environ, HOME=str(home), MIHOMO_DIR=str(home),
               XDG_CONFIG_HOME=str(home), XDG_CACHE_HOME=str(home), NO_COLOR="1")
    return subprocess.run(args, cwd=home, env=env, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True, timeout=20)


def prepare(home, mihomo):
    home.mkdir()
    (home / "classical.yaml").write_text("payload:\n  - DOMAIN,list.test\n")
    for kind, entry in [("domain", "+.list.test"), ("ipcidr", "192.0.2.0/24")]:
        (home / "input.yaml").write_text(f"payload:\n  - '{entry}'\n")
        result = run(home, mihomo, "convert-ruleset", kind, "yaml",
                     "input.yaml", kind + ".mrs")
        if result.returncode or not (home / (kind + ".mrs")).is_file():
            raise RuntimeError(result.stdout)
    (home / "input.yaml").unlink()
    (home / "sub.txt").write_bytes(base64.b64encode(
        b"trojan://sample@192.0.2.1:443#sample"))


def export(tmp, test="export_configs", *, extra_env=None):
    configs = tmp / "configs"
    env = dict(os.environ, MEOW_FIXTURES=str(configs), MIHOMO_DIR=str(tmp))
    env.update(extra_env or {})
    subprocess.run(["cargo", "test", "--offline", "--bin", "vpn",
                    f"config::meow_fixtures::{test}", "--", "--ignored", "--exact"],
                   cwd=ROOT, env=env, check=True)
    return configs


def compare(tmp, cores, raw=False):
    configs = export(tmp)
    data = tmp / "data"
    prepare(data, cores["mihomo"])
    files = sorted(configs.glob("*.yaml"))
    if len(files) != 16:
        raise RuntimeError("expected eight presets, seven adapted configs and one invalid config")
    failed = False
    print("case                     core     exit  result  diagnostics")
    for cfg in files:
        if cfg.stem.startswith("adapted-"):
            continue
        for name, binary in cores.items():
            adapt = not raw and name == "meow" and cfg.stem not in ("clash-provider", "invalid")
            selected = configs / ("adapted-" + cfg.name) if adapt else cfg
            home = tmp / name / cfg.stem
            shutil.copytree(data, home)
            shutil.copyfile(selected, home / "config.yaml")
            try:
                result = run(home, binary, "-t", "-d", home, "-f", home / "config.yaml")
            except subprocess.TimeoutExpired:
                print(cfg.stem, name, "TIMEOUT")
                failed = True
                continue
            code = result.returncode
            output = re.sub(r"\x1b\[[0-9;]*m", "", result.stdout).replace(str(home), ".")
            invalid = cfg.stem == "invalid"
            ok = (code > 0 and "invalid-rule" in output.lower()) if invalid else code == 0
            lost = not invalid and re.search(r"Failed to parse proxy group|not found for group", output, re.I)
            failed |= not ok or bool(lost)
            notes = [line for line in output.splitlines() if not ok or invalid or
                     re.search("warn|error|ignor|skip|unsupported|unknown", line, re.I)]
            status = "FAIL" if not ok else "LOST" if lost else "WARN" if notes and not invalid else "OK"
            print(f"{cfg.stem:24} {name:8} {code:4}  {status:6}  "
                  + " | ".join(notes))
    return int(failed)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mihomo", type=Path)
    parser.add_argument("meow", type=Path)
    parser.add_argument("--raw", action="store_true",
                        help="Use original groups and only the standard config reload")
    args = parser.parse_args()
    cores = {key: getattr(args, key).resolve(strict=True) for key in ("mihomo", "meow")}
    with tempfile.TemporaryDirectory(prefix="core-check-") as directory:
        raise SystemExit(compare(Path(directory).resolve(), cores, args.raw))
