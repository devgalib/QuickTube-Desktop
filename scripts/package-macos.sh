#!/usr/bin/env bash
# scripts/package-macos.sh [FOLDER]: makes the .dmg in dist/ from the programs in FOLDER (default target/release).
# Runs on macOS with the command line tools and python3.
#   MEDIA=folder   the player library and ffmpeg, made by packaging/media/build.sh macos (default .dev/media/macos).
source "$(dirname "$0")/package-common.sh"
from="${1:-${CARGO_TARGET_DIR:-target}/release}"
need python3 cc codesign hdiutil iconutil sips
case "$(uname -m)" in arm64) arch=arm64 triple=aarch64-apple-darwin ;; *) arch=x64 triple=x86_64-apple-darwin ;; esac
media="${MEDIA:-.dev/media/macos}"
for f in libmpv.2.dylib ffmpeg licences/MEDIA-SOURCES.txt; do
  [ -f "$media/$f" ] || { echo "no $media/$f: run packaging/media/build.sh macos $media first" >&2; exit 1; }
done
work="$(mktemp -d "${TMPDIR:-/tmp}/qt-package.XXXXXX")"
trap 'rm -rf "$work"' EXIT
app="$work/disk/QuickTube Desktop.app"
inside="$app/Contents"
mkdir -p "$inside/MacOS" "$inside/Frameworks" "$inside/Resources/licences"
cp "$from/quicktube-desktop" "$from/quicktube-browser" "$inside/MacOS/"
cp "$media/ffmpeg" "$inside/MacOS/"
cp "$media"/*.dylib "$inside/Frameworks/"
cp "$media"/licences/* packaging/macos/SOURCES.txt "$inside/Resources/licences/"

icons="$work/icon.iconset"; mkdir "$icons"
for s in 16 32 128 256; do
  sips -z $s $s assets/icons/quicktube.png --out "$icons/icon_${s}x$s.png" > /dev/null
  sips -z $((s * 2)) $((s * 2)) assets/icons/quicktube.png --out "$icons/icon_${s}x$s@2x.png" > /dev/null
done
iconutil -c icns "$icons" -o "$inside/Resources/quicktube.icns"
licences_into "$inside/Resources/licences" "$triple"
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
cc -o "$work/load" "$work/load.c" && "$work/load" "$inside/Frameworks/libmpv.2.dylib"
ln -s /Applications "$work/disk/Applications"
hdiutil create -quiet -volname "QuickTube Desktop" -srcfolder "$work/disk" -format ULMO -ov "$dist/QuickTube-Desktop-$version-macos-$arch.dmg"
ls -l "$dist"
