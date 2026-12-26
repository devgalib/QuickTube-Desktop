#!/usr/bin/env bash
# scripts/package-macos.sh [FOLDER]: makes the .dmg in dist/ from the programs in FOLDER (default target/release).
# Runs on macOS with the command line tools and python3. The player library and ffmpeg are fetched once and checked against
# packaging/macos/parts.txt.   PARTS=folder   where they are kept (default .dev/tools/get).
source "$(dirname "$0")/package-common.sh"
from="${1:-${CARGO_TARGET_DIR:-target}/release}"
need python3 cc codesign curl hdiutil iconutil install_name_tool otool shasum sips
case "$(uname -m)" in arm64) arch=arm64 triple=aarch64-apple-darwin ;; *) arch=x64 triple=x86_64-apple-darwin ;; esac
work="$(mktemp -d "${TMPDIR:-/tmp}/qt-package.XXXXXX")"
trap 'rm -rf "$work"' EXIT
app="$work/disk/QuickTube Desktop.app"
inside="$app/Contents"
mkdir -p "$inside/MacOS" "$inside/Frameworks" "$inside/Resources/licences"
cp "$from/quicktube-desktop" "$from/quicktube-browser" "$inside/MacOS/"
parts="${PARTS:-.dev/tools/get}"
mkdir -p "$parts"
while read -r cpu name url sum; do
  [ "$cpu" = "$arch" ] || continue
  file="$parts/${url##*/}"
  [ -f "$file" ] || { curl -fsSL --retry 3 -o "$file.part" "$url"; mv "$file.part" "$file"; }
  echo "$sum  $file" | shasum -a 256 -c - > /dev/null || { echo "$file isn't the published file; delete it and try again" >&2; exit 1; }
  printf '%s\n  SHA-256 %s\n' "$url" "$sum" >> "$inside/Resources/licences/SOURCES.txt"
  case "$name" in
    libmpv) mkdir "$work/libmpv"; tar -xzf "$file" -C "$work/libmpv" ;;
    ffmpeg) gunzip -c "$file" > "$inside/MacOS/ffmpeg"; chmod 755 "$inside/MacOS/ffmpeg" ;;
  esac
done < packaging/macos/parts.txt
find "$work/libmpv" -name '*.dylib' -exec cp {} "$inside/Frameworks/" \;
chmod u+w "$inside/Frameworks"/*
# The libraries look for each other beside themselves instead of in the folders of the computer they were built on.
for f in "$inside/Frameworks"/*.dylib; do
  otool -l "$f" | awk '/LC_RPATH/{r=1} r&&$1=="path"{print $2; r=0}' | sort -u | while read -r old; do install_name_tool -delete_rpath "$old" "$f" 2> /dev/null; done
  install_name_tool -add_rpath @loader_path "$f" 2> /dev/null
done

icons="$work/icon.iconset"; mkdir "$icons"
for s in 16 32 128 256; do
  sips -z $s $s assets/icons/quicktube.png --out "$icons/icon_${s}x$s.png" > /dev/null
  sips -z $((s * 2)) $((s * 2)) assets/icons/quicktube.png --out "$icons/icon_${s}x$s@2x.png" > /dev/null
done
iconutil -c icns "$icons" -o "$inside/Resources/quicktube.icns"
licences_into "$inside/Resources/licences" "$triple"
cat >> "$inside/Resources/licences/SOURCES.txt" <<'P'

mpv (libmpv) and its libraries, LGPL-2.1-or-later and compatible, unchanged but for where they look for each other:
  https://github.com/media-kit/libmpv-darwin-build, https://github.com/mpv-player/mpv
FFmpeg, GPL-3.0-or-later, unchanged:
  https://github.com/eugeneware/ffmpeg-static, https://ffmpeg.org/download.html
P
cat > "$inside/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>QuickTube Desktop</string>
  <key>CFBundleDisplayName</key><string>QuickTube Desktop</string>
  <key>CFBundleIdentifier</key><string>com.edureminder.quicktube.desktop</string>
  <key>CFBundleExecutable</key><string>quicktube-desktop</string>
  <key>CFBundleIconFile</key><string>quicktube</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
P
# Without a paid Apple certificate the app is only marked as unchanged ("ad hoc").
find "$inside/Frameworks" -name '*.dylib' -exec codesign --force -s - {} +
codesign --force -s - "$inside/MacOS/ffmpeg" "$inside/MacOS/quicktube-browser"
codesign --force -s - "$app"
codesign --verify --deep --strict "$app"
"$inside/MacOS/quicktube-desktop" --version
"$inside/MacOS/ffmpeg" -hide_banner -version > "$work/ffmpeg-version" && head -1 "$work/ffmpeg-version"
# The player must load from inside the app, with everything it needs.
cat > "$work/load.c" <<'P'
#include <dlfcn.h>
#include <stdio.h>
int main(int n, char **a) {
  void *l = dlopen(a[1], RTLD_NOW);
  if (!l) { fprintf(stderr, "%s\n", dlerror()); return 1; }
  void *(*create)(void) = (void *(*)(void))dlsym(l, "mpv_create");
  int (*start)(void *) = (int (*)(void *))dlsym(l, "mpv_initialize");
  void *h = create ? create() : 0;
  if (!h || !start || start(h) < 0) { fprintf(stderr, "the player doesn't start\n"); return 1; }
  puts("the player starts");
  return 0;
}
P
cc -o "$work/load" "$work/load.c" && "$work/load" "$inside/Frameworks/libmpv.dylib"
ln -s /Applications "$work/disk/Applications"
hdiutil create -quiet -volname "QuickTube Desktop" -srcfolder "$work/disk" -format ULFO -ov "$dist/QuickTube-Desktop-$version-macos-$arch.dmg"
ls -l "$dist"
