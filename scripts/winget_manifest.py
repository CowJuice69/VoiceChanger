#!/usr/bin/env python3
"""Generates winget-pkgs manifests (v1.10.0) for VoiceChanger from the built
Inno Setup installer.

Usage:
    python scripts/winget_manifest.py --version 0.7.0-beta.4 \
        --setup dist/VoiceChanger-Setup-0.7.0-beta.4.exe \
        --out dist/winget-0.7.0-beta.4 \
        [--zip dist/VoiceChanger-winget-0.7.0-beta.4.zip] [--date YYYY-MM-DD]

The output folder contains the three files that go into
manifests/c/CowJuice69/VoiceChanger/<version>/ of microsoft/winget-pkgs:
    CowJuice69.VoiceChanger.yaml               (version)
    CowJuice69.VoiceChanger.installer.yaml     (installer, SHA-256)
    CowJuice69.VoiceChanger.locale.en-US.yaml  (default locale)

See packaging/winget/README.md for the submission steps.
"""
import argparse
import datetime
import hashlib
import os
import sys
import zipfile

PACKAGE_ID = "CowJuice69.VoiceChanger"
REPO = "https://github.com/CowJuice69/VoiceChanger"
MANIFEST_VERSION = "1.10.0"


def sha256_file(path: str) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate winget manifests for VoiceChanger")
    parser.add_argument("--version", required=True)
    parser.add_argument("--setup", required=True, help="VoiceChanger-Setup-<version>.exe")
    parser.add_argument("--out", required=True, help="output folder for the manifests")
    parser.add_argument("--zip", default="", help="optional zip to create with the manifests")
    parser.add_argument("--date", default="", help="ReleaseDate (YYYY-MM-DD, default: today UTC)")
    args = parser.parse_args()

    version = args.version.strip()
    setup = args.setup
    if not os.path.isfile(setup):
        sys.exit(f"installer not found: {setup}")
    sha = sha256_file(setup)
    size = os.path.getsize(setup)
    date = args.date or datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d")
    url = (
        f"{REPO}/releases/download/v{version}/"
        f"VoiceChanger-Setup-{version}.exe"
    )
    schema = f"https://aka.ms/winget-manifest.{{kind}}.{MANIFEST_VERSION}.schema.json"

    version_yaml = f"""# yaml-language-server: $schema={schema.format(kind='version')}
PackageIdentifier: {PACKAGE_ID}
PackageVersion: {version}
DefaultLocale: en-US
ManifestType: version
ManifestVersion: {MANIFEST_VERSION}
"""

    installer_yaml = f"""# yaml-language-server: $schema={schema.format(kind='installer')}
PackageIdentifier: {PACKAGE_ID}
PackageVersion: {version}
InstallerType: inno
Scope: user
InstallModes:
  - interactive
  - silent
  - silentWithProgress
UpgradeBehavior: install
ReleaseDate: {date}
Installers:
  - Architecture: x64
    InstallerUrl: {url}
    InstallerSha256: {sha.upper()}
ManifestType: installer
ManifestVersion: {MANIFEST_VERSION}
"""

    locale_yaml = f"""# yaml-language-server: $schema={schema.format(kind='defaultLocale')}
PackageIdentifier: {PACKAGE_ID}
PackageVersion: {version}
PackageLocale: en-US
Publisher: CowJuice69
PublisherUrl: https://github.com/CowJuice69
PublisherSupportUrl: {REPO}/issues
PackageName: VoiceChanger
PackageUrl: {REPO}
License: MIT
LicenseUrl: {REPO}/blob/main/LICENSE
ShortDescription: Real-time voice changer for Windows with DSP effects, RVC v2 AI voices and a virtual microphone (VB-Cable).
Description: |-
  VoiceChanger changes your voice in real time on Windows, fully local (no account, no cloud).
  It includes instant DSP voice effects (Natural, High, Deep, Chipmunk, Monster, Radio, Robot, Cave, Megaphone),
  RVC v2 AI voice conversion (ONNX Runtime + DirectML with CPU fallback), a Converter tab for .pth/.onnx voices
  and a virtual microphone via VB-Cable for Discord, OBS and games. Free and open source under the MIT license.
Tags:
  - voice-changer
  - voice-effects
  - rvc
  - ai
  - audio
  - microphone
  - virtual-microphone
  - discord
  - gaming
  - open-source
ReleaseNotesUrl: {REPO}/releases/tag/v{version}
ManifestType: defaultLocale
ManifestVersion: {MANIFEST_VERSION}
"""

    files = {
        f"{PACKAGE_ID}.yaml": version_yaml,
        f"{PACKAGE_ID}.installer.yaml": installer_yaml,
        f"{PACKAGE_ID}.locale.en-US.yaml": locale_yaml,
    }
    os.makedirs(args.out, exist_ok=True)
    for name, content in files.items():
        with open(os.path.join(args.out, name), "w", encoding="utf-8", newline="\n") as handle:
            handle.write(content)

    if args.zip:
        os.makedirs(os.path.dirname(os.path.abspath(args.zip)), exist_ok=True)
        with zipfile.ZipFile(args.zip, "w", zipfile.ZIP_DEFLATED) as zf:
            for name, content in files.items():
                zf.writestr(name, content)

    print(f"winget manifests written to {args.out}")
    print(f"  package: {PACKAGE_ID} {version}")
    print(f"  setup: {setup} ({size} bytes)")
    print(f"  sha256: {sha}")
    print(f"  url: {url}")
    if args.zip:
        print(f"  zip: {args.zip}")


if __name__ == "__main__":
    main()
