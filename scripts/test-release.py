"""Local tests for the release gate. No live credentials or downloads."""
import os
from pathlib import Path
import tempfile
import shutil
import unittest
from unittest.mock import patch

import release


class ReleaseTests(unittest.TestCase):
    def test_gate(self):
        with patch.object(release, "current", return_value=True) as current:
            for tags, answer in [("", True), ("v0.8.9", True), ("v0.8.11", False), ("v1.0.0", False)]:
                with patch.object(release, "gh", side_effect=[tags, ""]):
                    self.assertEqual(release.eligible("0.8.11"), answer)
            with patch.object(release, "gh", side_effect=["", "v0.8.11"]):
                with self.assertRaises(SystemExit):
                    release.eligible("0.8.11")
            current.return_value = False
            with patch.object(release, "gh", side_effect=["", ""]):
                self.assertFalse(release.eligible("0.8.11"))

    def test_assembling(self):
        with tempfile.TemporaryDirectory() as tmp:
            prev = Path.cwd()
            try:
                os.chdir(tmp)
                for arch, filename in [
                    ("macOS-universal", "Sparky-macOS.dmg"),
                    ("Windows-x64", "Sparky_1.0.0_x64-setup.exe"),
                    ("Windows-arm64", "Sparky_1.0.0_arm64-setup.exe"),
                ]:
                    root = Path("incoming/desktop-" + arch) / "release"
                    root.mkdir(parents=True)
                    file = root / filename
                    file.write_bytes(b"x" * 1000001)
                    (root / "other.zip").write_text("excluded")
                    (root / "SHA256SUMS").write_text(release.digest(file) + "  ./" + filename + "\r\n")
                release.prepare("1.0.0", False, False)
                self.assertEqual(set(p.name for p in Path("publish").iterdir()), {*release.NAMES, "SHA256SUMS"})
                # The publisher must not substitute the unsigned DMG when signing is required.
                shutil.rmtree("publish")
                with self.assertRaises(FileNotFoundError):
                    release.prepare("1.0.0", True, False)
                shutil.rmtree("publish")
                signed = Path("incoming/signed-mac/release")
                signed.mkdir(parents=True)
                dmg = signed / release.NAMES[0]
                dmg.write_bytes(b"s" * 1000001)
                (signed / "SHA256SUMS").write_text(release.digest(dmg) + "  " + dmg.name + "\n")
                release.prepare("1.0.0", True, False)
                self.assertEqual(release.digest(dmg), release.digest(Path("publish") / dmg.name))
                self.assertIn("notarized by Apple", Path("release-notes.md").read_text())
                file.write_bytes(b"y" * 1000001)
                with self.assertRaises(SystemExit):
                    release.verified("desktop-Windows-arm64", filename)
                with self.assertRaises(FileNotFoundError):
                    release.verified("signed-arm64", filename)
            finally:
                os.chdir(prev)


if __name__ == "__main__":
    unittest.main()
