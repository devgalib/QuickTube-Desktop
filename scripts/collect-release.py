#!/usr/bin/env python3
"""collect-release.py PACKAGES OUT VERSION REPOSITORY: gives every package its lasting name and writes the checksums and
latest.json.

The names in OUT never change, so https://github.com/REPOSITORY/releases/latest/download/NAME always is the newest
version. A website may use them as they are. Fails when a package is missing: a release is complete or not made."""
import datetime, hashlib, json, pathlib, shutil, sys

# lasting name, what it looks like when built, system, processor, kind
FILES = [
    ("QuickTube-Desktop-Windows-x64-Setup.exe", "QuickTube-Desktop-*[0-9]-setup.exe", "windows", "x64", "installer"),
    ("QuickTube-Desktop-Windows-x64-Setup-Small.exe", "QuickTube-Desktop-*-setup-small.exe", "windows", "x64", "installer-small"),
    ("QuickTube-Desktop-Windows-x64-Portable.zip", "QuickTube-Desktop-*-windows-x64.zip", "windows", "x64", "portable"),
    ("QuickTube-Desktop-macOS-arm64.dmg", "QuickTube-Desktop-*-macos-arm64.dmg", "macos", "arm64", "dmg"),
    ("QuickTube-Desktop-macOS-x64.dmg", "QuickTube-Desktop-*-macos-x64.dmg", "macos", "x64", "dmg"),
    ("QuickTube-Desktop-Linux-x64.deb", "quicktube-desktop_*_amd64.deb", "linux", "x64", "deb"),
    ("QuickTube-Desktop-Linux-x64.rpm", "quicktube-desktop-*.x86_64.rpm", "linux", "x64", "rpm"),
    ("QuickTube-Desktop-Linux-x64.tar.gz", "quicktube-desktop-*-linux-x86_64.tar.gz", "linux", "x64", "portable"),
    ("QuickTube-Desktop-Linux-arm64.deb", "quicktube-desktop_*_arm64.deb", "linux", "arm64", "deb"),
    ("QuickTube-Desktop-Linux-arm64.rpm", "quicktube-desktop-*.aarch64.rpm", "linux", "arm64", "rpm"),
    ("QuickTube-Desktop-Linux-arm64.tar.gz", "quicktube-desktop-*-linux-aarch64.tar.gz", "linux", "arm64", "portable"),
]
packages, out, version, repo = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), sys.argv[3], sys.argv[4]
out.mkdir(parents=True, exist_ok=True)
files, sums = [], []
for name, pattern, system, cpu, kind in FILES:
    found = sorted(packages.rglob(pattern))
    if len(found) != 1:
        sys.exit(f"{name}: {len(found)} packages match {pattern}")
    if version not in found[0].name:
        sys.exit(f"{found[0].name} isn't version {version}")
    shutil.copyfile(found[0], out / name)
    data = (out / name).read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    sums.append(f"{digest}  {name}\n")
    files.append({
        "name": name, "os": system, "arch": cpu, "type": kind, "size": len(data), "sha256": digest,
        "url": f"https://github.com/{repo}/releases/latest/download/{name}",
        "version_url": f"https://github.com/{repo}/releases/download/v{version}/{name}",
    })
(out / "SHA256SUMS.txt").write_text("".join(sums))
latest = {
    "version": version, "date": datetime.datetime.now(datetime.timezone.utc).date().isoformat(),
    "notes": f"https://github.com/{repo}/releases/tag/v{version}", "files": files,
}
(out / "latest.json").write_text(json.dumps(latest, indent=2) + "\n")
print("".join(sums), end="")
