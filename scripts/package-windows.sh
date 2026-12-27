#!/usr/bin/env bash
# scripts/package-windows.sh FOLDER: makes the Windows installers and the portable .zip in dist/ from the .exe files in
# FOLDER. Runs on Linux; needs python3, makensis and 7z.
# Two installers: one with the player library and ffmpeg, one "small" without them.
#   PARTS=folder   where the two archives are kept (default .dev/tools/get); missing ones are fetched and checked.
source "$(dirname "$0")/package-common.sh"
from="${1:?the folder with quicktube-desktop.exe}"
need python3 makensis 7z curl sha256sum
[ -f "$from/quicktube-desktop.exe" ] || { echo "no $from/quicktube-desktop.exe" >&2; exit 1; }
work="$(mktemp -d "${TMPDIR:-/tmp}/qt-package.XXXXXX")"
trap 'rm -rf "$work"' EXIT
parts="${PARTS:-.dev/tools/get}"
mkdir -p "$parts" "$work/app/licences"

python3 - "$from/quicktube-desktop.exe" <<'P' || { [ -n "${ALLOW_BARE:-}" ] || exit 1; }
import struct, sys
d = open(sys.argv[1], "rb").read()
pe = struct.unpack_from("<I", d, 60)[0]
if d[:2] != b"MZ" or d[pe : pe + 4] != b"PE\0\0":
    sys.exit("quicktube-desktop.exe is not a Windows program")
count, extra = struct.unpack_from("<H12xH", d, pe + 6)
names = [d[pe + 24 + extra + 40 * i :][:8].rstrip(b"\0") for i in range(count)]
if b".rsrc" not in names:
    sys.exit("quicktube-desktop.exe has no icon and version details (set ALLOW_BARE=1 to pack it anyway)")
P

cp "$from/quicktube-desktop.exe" "$work/app/"
if [ -f "$from/quicktube-browser.exe" ]; then cp "$from/quicktube-browser.exe" "$work/app/"; else echo "note: without quicktube-browser" >&2; fi
licences_into "$work/app/licences" x86_64-pc-windows-msvc

# pack FOLDER OUT: the installer. Lists what to remove by name, so that nothing of the user's is ever deleted.
pack() {
  python3 - "$1" > "$work/remove.nsh" <<'P'
import pathlib, sys
root = pathlib.Path(sys.argv[1])
for p in sorted(root.rglob("*"), reverse=True):
    name = str(p.relative_to(root)).replace("/", "\\")
    print(f'{"RMDir" if p.is_dir() else "Delete"} "$INSTDIR\\{name}"')
P
  makensis -V2 -DVERSION="$version" -DFILES="$1" -DOUT="$2" -DICON="$PWD/assets/icons/quicktube.ico" \
    -DREMOVE="$work/remove.nsh" -DKBYTES="$(du -sk --apparent-size "$1" | cut -f1)" packaging/windows/installer.nsi
}
out="$(cd "$dist" && pwd)"
pack "$work/app" "$out/QuickTube-Desktop-$version-setup-small.exe"

cp packaging/windows/SOURCES.txt "$work/app/licences/"
while read -r name url sum; do
  [[ "$name" == "#"* || -z "$name" ]] && continue
  file="$parts/$name-${sum:0:8}-${url##*/}"
  [ -f "$file" ] || { curl -fsSL --retry 3 -o "$file.part" "$url"; mv "$file.part" "$file"; }
  echo "$sum  $file" | sha256sum -c --quiet || { echo "$file isn't the published file; delete it and try again" >&2; exit 1; }
  printf '%s\n  SHA-256 %s\n' "$url" "$sum" >> "$work/app/licences/SOURCES.txt"
  mkdir "$work/$name"
  7z x -y -bd -bso0 -o"$work/$name" "$file"
done < packaging/windows/parts.txt
# Beside the program: that is where the app looks first.
mkdir "$work/app/tools"
cp "$(find "$work/libmpv" -name libmpv-2.dll)" "$work/app/"
# Only some graphics drivers bring this one, and without it Windows refuses to load the player library.
cp "$(find "$work/vulkan" -path '*x64/vulkan-1.dll')" "$work/app/"
cp "$(find "$work/vulkan" -name '*License.txt')" "$work/app/licences/VULKAN-LICENSE.txt"
cp "$(find "$work/ffmpeg" -name ffmpeg.exe)" "$work/app/tools/"
cp "$(find "$work/ffmpeg" -maxdepth 2 -name README.txt)" "$work/app/licences/FFMPEG-README.txt"
pack "$work/app" "$out/QuickTube-Desktop-$version-setup.exe"

python3 - "$work/app" "$out/QuickTube-Desktop-$version-windows-x64.zip" "QuickTube Desktop" <<'P'
import os, pathlib, sys, time, zipfile
root, out, top = pathlib.Path(sys.argv[1]), sys.argv[2], sys.argv[3]
when = time.gmtime(int(os.environ["SOURCE_DATE_EPOCH"]))[:6]
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for p in sorted(p for p in root.rglob("*") if p.is_file()):
        i = zipfile.ZipInfo(f"{top}/{p.relative_to(root).as_posix()}", when)
        i.compress_type = zipfile.ZIP_DEFLATED
        z.writestr(i, p.read_bytes())
P
ls -l "$dist"
