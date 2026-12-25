"""Exercise release gating without credentials, network access or a real submission."""
import os
from pathlib import Path
import plistlib
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import package


class PackagingTests(unittest.TestCase):
    def test_release_never_falls_back_to_local_signing(self):
        with patch.dict(os.environ, {}, clear=True), patch.object(package, "build") as build:
            with self.assertRaisesRegex(SystemExit, "DEVELOPER_ID_APPLICATION"):
                package.package(True)
            build.assert_not_called()

    def test_only_successful_acceptance_staples(self):
        app = Path("Ferrum.app")
        for code, output in [(0, '{"status":"Invalid"}'), (1, '{"status":"Accepted"}'),
                             (0, '{"status":"In Progress"}'), (1, "")]:
            with self.subTest(code=code, output=output), patch.object(package, "archive"), \
                    patch.object(package, "run") as run, patch("subprocess.run") as submit:
                submit.return_value = subprocess.CompletedProcess([], code, output)
                with self.assertRaises(SystemExit):
                    package.notarize(app, "test")
                run.assert_not_called()

    def test_acceptance_staples_the_submitted_application(self):
        app = Path("Ferrum.app")
        with patch.object(package, "archive") as archive, patch.object(package, "run") as run, \
                patch("subprocess.run") as submit:
            submit.return_value = subprocess.CompletedProcess([], 0, '{"status":"Accepted","id":"example"}')
            package.notarize(app, "test")
            archive.assert_called_once_with(app, Path("submission.zip"))
            run.assert_called_once_with("xcrun", "stapler", "staple", app)

    def test_access_prompts_explain_every_protected_location(self):
        info = package.info_plist("org.example.Ferrum", "1.0.0")
        for place in ["DesktopFolder", "DocumentsFolder", "DownloadsFolder", "RemovableVolumes", "NetworkVolumes"]:
            self.assertIn("Ferrum needs access", info[f"NS{place}UsageDescription"])
        self.assertEqual((info["CFBundleIdentifier"], info["CFBundleVersion"]), ("org.example.Ferrum", "1.0.0"))

    def test_icon_is_in_the_bundle_before_signing(self):
        with tempfile.TemporaryDirectory() as folder:
            binary = Path(folder) / "test"
            binary.write_bytes(b"fixture")
            signed = []
            def sign(tool, *args):
                if tool == "codesign":
                    contents = args[-1] / "Contents"
                    info = plistlib.loads((contents / "Info.plist").read_bytes())
                    signed.append((contents / "Resources" / info["CFBundleIconFile"]).read_bytes()[:4])
                    raise subprocess.CalledProcessError(1, [tool])
            with patch.object(package, "DIST", Path(folder) / "dist"), \
                    patch.object(package, "build", return_value=(binary, "1.0.0", "arm64")), \
                    patch.object(package, "run", side_effect=sign):
                with self.assertRaises(subprocess.CalledProcessError):
                    package.package(False)
            self.assertEqual(signed, [b"icns"])

    def test_failed_gatekeeper_check_leaves_no_release(self):
        with tempfile.TemporaryDirectory() as folder:
            base = Path(folder)
            binary = base / "test"
            binary.write_bytes(b"fixture")
            def check(tool, *args):
                if tool == "spctl":
                    raise subprocess.CalledProcessError(1, [tool, *args])
            with patch.object(package, "DIST", base / "dist"), \
                    patch.object(package, "release_settings", return_value=("id", "test", "org.example.Ferrum")), \
                    patch.object(package, "build", return_value=(binary, "1.0.0", "arm64")), \
                    patch.object(package, "notarize"), patch.object(package, "run", side_effect=check):
                with self.assertRaises(subprocess.CalledProcessError):
                    package.package(True)
                self.assertEqual(list(package.DIST.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
