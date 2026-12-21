"""Exercise the macOS update script in a temporary directory without launchd or TUN."""
import hashlib
from pathlib import Path
import subprocess
import tempfile
import unittest


class ReplaceMeowZ(unittest.TestCase):
    def test_live_update(self):
        source = Path(__file__).resolve().parents[1] / "src/system/core_switch/replace-macos.sh"
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            script = (source.read_text()
                      .replace("cd /Library/PrivilegedHelperTools/mihomo-lite", 'cd "$MOCK_HOME"')
                      .replace("/bin/launchctl", "jobctl")
                      .replace("/usr/bin/pgrep -x meowz", "test -f running")
                      .replace("-o root -g wheel", ""))
            self.assertNotIn("/bin/launchctl", script)
            self.assertNotIn("/Library/", script)
            script = """
                MOCK_HOME=$PWD
                jobctl() {
                    case "$1" in
                        print) test -f running ;;
                        bootout) touch stopped; rm running ;;
                        bootstrap) if grep -q broken meowz; then return 1; fi; touch running ;;
                        *) exit 2 ;;
                    esac
                }
            """ + script
            (home / "running").touch()
            binary = home / "meowz"
            binary.write_text("old")

            def attempt(name, content, expected, success, next_start=False):
                if name != "rollback":
                    (home / name).write_text(content)
                digest = hashlib.sha256(expected.encode()).hexdigest()
                result = subprocess.run(
                    ["/bin/bash", "-c", ("next_start=1\n" if next_start else "") + script, "test", "--verified", name, digest],
                    cwd=home, timeout=15,
                )
                self.assertEqual(result.returncode == 0, success)
                self.assertTrue((home / "running").exists())

            with binary.open() as running:
                attempt("candidate", "next", "bad", False, next_start=True)
                self.assertEqual(binary.read_text(), "old")
                attempt("candidate", "next", "next", True, next_start=True)
                self.assertEqual(running.read(), "old")
                self.assertEqual(binary.read_text(), "next")
                self.assertEqual((home / "meowz.previous").read_text(), "old")
                self.assertFalse((home / "stopped").exists())
            binary.write_text("old")
            attempt("candidate", "new", "bad", False)
            self.assertFalse((home / "stopped").exists())
            self.assertEqual(binary.read_text(), "old")
            attempt("candidate", "new", "new", True)
            self.assertEqual(binary.read_text(), "new")
            attempt("rollback", "", "old", True)
            self.assertEqual(binary.read_text(), "old")
            attempt("candidate", "broken", "broken", False)
            self.assertEqual(binary.read_text(), "old")


if __name__ == "__main__":
    unittest.main()
