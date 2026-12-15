"""Generate offline P0 fixtures. Never start a listener or change networking."""
import argparse
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "meow"))
from benchmark import export, lists
from compare import run


def prepare(tmp, mihomo, output):
    configs = export(tmp)
    data = tmp / "data"
    lists(data, json.loads((configs / "clash-smart-ru.json").read_text())["rule-providers"],
          mihomo)
    (data / "input.yaml").unlink()
    output.mkdir(mode=0o700)
    for preset in ("smart-ru", "smart-ru-lite", "custom", "provider"):
        baseline = None
        for core in ("mihomo", "official", "patched"):
            prefix = "" if core == "mihomo" or preset == "provider" else "adapted-"
            cfg = json.loads((configs / f"{prefix}clash-{preset}.json").read_text())
            if baseline is None:
                baseline = cfg["rules"]
            if cfg["rules"] != baseline or not cfg["tun"]["enable"]:
                raise ValueError(f"{preset}: rules or TUN mismatch")
            home = output / preset / core
            shutil.copytree(data, home)
            for name, spec in cfg.get("rule-providers", {}).items():
                spec["path"] = f"./{name}.{spec['format']}"
                if spec["type"] != "file" or not (home / spec["path"]).is_file():
                    raise ValueError(name)
            cfg["log-level"] = "info"
            cfg["external-controller"] = "127.0.0.1:19090"
            cfg["mixed-port"] = 17890
            cfg["secret"] = ""
            for group in cfg["proxy-groups"]:
                if "url" in group:
                    group["url"] = "http://127.0.0.1:1/"
            (home / "config.yaml").write_text(json.dumps(cfg, ensure_ascii=False))
            (home / "selector").write_text(cfg["proxy-groups"][0]["name"])


def check(root, args):
    for path in sorted(root.glob("*/*/config.yaml")):
        home = path.parent
        binary = getattr(args, home.name).resolve(strict=True)
        result = run(home, binary, "-t", "-d", home, "-f", path)
        print(home.relative_to(root), result.returncode)
        if result.returncode:
            raise RuntimeError(result.stdout[-1000:])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("mihomo", "official", "patched", "output"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    with tempfile.TemporaryDirectory() as tmp:
        root = args.output.resolve()
        prepare(Path(tmp), args.mihomo.resolve(strict=True), root)
        check(root, args)
