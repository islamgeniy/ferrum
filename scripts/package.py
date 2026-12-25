"""Build a local Mac ZIP or explicitly submit a Developer ID build to Apple."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
DIST = ROOT / "target/dist"
ICON = ROOT / "assets/Ferrum.icns"  # Drawn by scripts/icon.swift.


def run(*args, capture=False):
    return subprocess.run(args, cwd=ROOT, check=True, text=True,
                          stdout=subprocess.PIPE if capture else None).stdout


def release_settings():
    identity = os.environ.get("DEVELOPER_ID_APPLICATION", "")
    profile = os.environ.get("NOTARY_PROFILE", "")
    bundle_id = os.environ.get("FERRUM_BUNDLE_ID", "")
    if not identity.startswith("Developer ID Application: ") or not profile:
        raise SystemExit("Set DEVELOPER_ID_APPLICATION and NOTARY_PROFILE for --release.")
    if not re.fullmatch(r"[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+", bundle_id):
        raise SystemExit("Set FERRUM_BUNDLE_ID to a stable reverse-DNS bundle identifier.")
    identities = run("security", "find-identity", "-v", "-p", "codesigning", capture=True)
    if f'"{identity}"' not in identities:
        raise SystemExit("Requested Developer ID Application identity is unavailable.")
    if run("git", "status", "--porcelain", capture=True).strip():
        raise SystemExit("Commit or set aside outstanding changes before notarization.")
    return identity, profile, bundle_id


def build():
    # Cargo reports the precise artifact even with a custom target directory.
    messages = run("cargo", "build", "--release", "--locked", "--features", "gui",
                   "--bin", "ferrum-gui", "--message-format=json-render-diagnostics", capture=True)
    binary = next(Path(m["executable"]) for m in map(json.loads, messages.splitlines())
                  if m.get("executable") and m["target"]["name"] == "ferrum-gui")
    metadata = json.loads(run("cargo", "metadata", "--locked", "--no-deps",
                              "--format-version", "1", capture=True))
    version = next(p["version"] for p in metadata["packages"] if p["name"] == "ferrum")
    arch = run("lipo", "-archs", binary, capture=True).strip()
    if arch != platform.machine():
        raise SystemExit(f"Expected a native build, got {arch}.")
    return binary, version, arch


def info_plist(bundle_id, version):
    info = dict(CFBundleIdentifier=bundle_id, CFBundleName="Ferrum",
                CFBundleExecutable="Ferrum", CFBundlePackageType="APPL",
                CFBundleInfoDictionaryVersion="6.0", CFBundleIconFile=ICON.name,
                CFBundleVersion=version, CFBundleShortVersionString=version,
                LSApplicationCategoryType="public.app-category.utilities",
                NSHighResolutionCapable=True)
    # macOS shows this text when it first asks for access to each location.
    for key, place in [("DesktopFolder", "your Desktop"), ("DocumentsFolder", "your Documents folder"),
                       ("DownloadsFolder", "your Downloads folder"),
                       ("RemovableVolumes", "removable volumes"), ("NetworkVolumes", "network volumes")]:
        info[f"NS{key}UsageDescription"] = (
            f"Ferrum needs access to show {place}. It changes only the items you choose.")
    return info


def archive(app, destination):
    run("ditto", "-c", "-k", "--keepParent", app, destination)


def notarize(app, profile):
    submission = app.parent / "submission.zip"
    archive(app, submission)
    process = subprocess.run(
        ["xcrun", "notarytool", "submit", submission, "--keychain-profile", profile,
         "--wait", "--timeout", "30m", "--output-format", "json"],
        stdout=subprocess.PIPE, text=True, check=False,
    )
    try:
        result = json.loads(process.stdout)
    except ValueError as error:
        raise SystemExit("No notarization result. Check notarytool history before retrying.") from error
    print("Notarization submission", result.get("id"), result.get("status"))
    if process.returncode or result.get("status") != "Accepted":
        raise SystemExit("Notarization did not succeed. No distribution ZIP created.")
    run("xcrun", "stapler", "staple", app)


def package(release):
    if platform.system() != "Darwin":
        raise SystemExit("Build Ferrum on macOS.")
    identity, profile, bundle_id = release_settings() if release else ("-", None, "dev.ferrum.macos-local")
    binary, version, arch = build()
    name = f"Ferrum-{version}-{arch}-{'notarized' if release else 'local'}"
    DIST.mkdir(parents=True, exist_ok=True)
    destination = DIST / name
    if destination.exists():
        raise SystemExit(f"Output already exists at {destination}. Move it before rebuilding.")
    # Desktop sync services can attach Finder metadata that breaks codesign.
    # Sign and verify in the system temp directory. Only copy the finished ZIP.
    with tempfile.TemporaryDirectory(prefix="ferrum-package-") as folder:
        staging = Path(folder)
        app = staging / "Ferrum.app"
        contents = app / "Contents"
        (contents / "MacOS").mkdir(parents=True)
        shutil.copyfile(binary, contents / "MacOS/Ferrum")
        (contents / "MacOS/Ferrum").chmod(0o755)
        (contents / "Resources").mkdir()
        shutil.copyfile(ICON, contents / "Resources" / ICON.name)
        (contents / "Info.plist").write_bytes(plistlib.dumps(info_plist(bundle_id, version)))
        run("plutil", "-lint", contents / "Info.plist")
        run("codesign", "--sign", identity, "--options", "runtime",
            "--timestamp" if release else "--timestamp=none", app)
        run("codesign", "--verify", "--strict", app)
        if release:
            notarize(app, profile)
        # Verify the actual archive after extraction, including the stapled ticket.
        output = staging / (name + ".zip")
        archive(app, output)
        extracted = staging / "unpacked"
        run("ditto", "-x", "-k", output, extracted)
        restored = extracted / "Ferrum.app"
        run("codesign", "--verify", "--strict", "--verbose=2", restored)
        if release:
            run("xcrun", "stapler", "validate", restored)
            run("spctl", "--assess", "--type", "execute", "--verbose=2", restored)
        digest = hashlib.sha256(output.read_bytes()).hexdigest()
        checksum = staging / (output.name + ".sha256")
        checksum.write_text(f"{digest}  {output.name}\n")
        with tempfile.TemporaryDirectory(dir=DIST) as output_dir:
            finished = Path(output_dir) / name
            finished.mkdir()
            for artifact in (output, checksum):
                shutil.copyfile(artifact, finished / artifact.name)
            finished.rename(destination)
        print(destination)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--local", action="store_true", help="ad hoc signing, no upload")
    mode.add_argument("--release", action="store_true", help="sign and submit to Apple for notarization")
    package(parser.parse_args().release)
