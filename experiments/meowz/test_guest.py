"""Offline checks for the guest helper. All network and system calls are mocked."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import guest


class GuestTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)

    def test_guard(self):
        with patch.object(guest.sys, "platform", "darwin"), \
                patch.dict(guest.os.environ, {"P0_GUEST": "disposable"}), \
                patch.object(guest.subprocess, "check_output") as model:
            model.return_value = "MacBookPro18,1"
            with self.assertRaises(SystemExit):
                guest.guard()
            model.return_value = "VirtualMac2,1"
            guest.guard()
            guest.os.environ.pop("P0_GUEST")
            with self.assertRaises(SystemExit):
                guest.guard()

    def test_snapshot(self):
        out = self.home / "before"
        replies = [b"if", b"routes", b"dns", b"nwi", "Header\nEthernet\n*Wi-Fi\n",
                   "static", "dhcp"]
        with patch.object(guest.subprocess, "check_output", side_effect=replies):
            guest.snapshot(out)
        self.assertEqual(json.loads((out / "services.json").read_text()),
                         {"Ethernet": "static", "*Wi-Fi": "dhcp"})
        with self.assertRaises(FileExistsError):
            guest.snapshot(out)

    def test_configuration(self):
        cfg = {"secret": "", "external-controller": "127.0.0.1:19090",
               "proxies": [{"name": "sample"}, {"name": "second"}],
               "tun": {"enable": True}, "rules": ["MATCH,PROXY"]}
        (self.home / "config.yaml").write_text(json.dumps(cfg))
        node = {"type": "vless", "uuid": "fixture", "udp": True, "tls": True,
                "reality-opts": {"public-key": "fixture"}}
        with self.assertRaises(ValueError):
            guest.configure(self.home, dict(node, udp=False))
        guest.configure(self.home, node)
        trial = json.loads((self.home / "trial.yaml").read_text())
        self.assertEqual(trial["rules"], cfg["rules"])
        self.assertEqual(trial["tun"], cfg["tun"])
        self.assertEqual([p["name"] for p in trial["proxies"]], ["sample", "second"])
        with self.assertRaises(FileExistsError):
            guest.configure(self.home, node)

    def test_lost_selection(self):
        (self.home / "selector").write_text("PROXY")
        with patch.object(guest, "api", return_value={"PROXY": {"now": "DIRECT"}}):
            with self.assertRaises(RuntimeError):
                guest.select(self.home)


if __name__ == "__main__":
    unittest.main()
