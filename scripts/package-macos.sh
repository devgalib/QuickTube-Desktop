#!/usr/bin/env bash
# scripts/package-macos.sh [FOLDER]: makes the .dmg in dist/ from the programs in FOLDER (default target/release).
# Runs on macOS; needs python3 and Homebrew's mpv, ffmpeg and dylibbundler, whose libraries go into the app.
source "$(dirname "$0")/package-common.sh"
from="${1:-${CARGO_TARGET_DIR:-target}/release}"
need python3 dylibbundler codesign hdiutil iconutil sips brew
case "$(uname -m)" in arm64) arch=arm64 triple=aarch64-apple-darwin ;; *) arch=x64 triple=x86_64-apple-darwin ;; esac
work="$(mktemp -d "${TMPDIR:-/tmp}/qt-package.XXXXXX")"
trap 'rm -rf "$work"' EXIT
app="$work/disk/QuickTube Desktop.app"
inside="$app/Contents"
mkdir -p "$inside/MacOS" "$inside/Frameworks" "$inside/Resources/licences"
cp "$from/quicktube-desktop" "$from/quicktube-browser" "$inside/MacOS/"
cp -L "$(brew --prefix ffmpeg)/bin/ffmpeg" "$inside/MacOS/ffmpeg"
cp -L "$(brew --prefix mpv)/lib/libmpv.2.dylib" "$inside/Frameworks/libmpv.2.dylib"
chmod -R u+w "$inside"
dylibbundler -of -cd -b -x "$inside/MacOS/ffmpeg" -x "$inside/Frameworks/libmpv.2.dylib" -d "$inside/Frameworks/" \
  -p @executable_path/../Frameworks/ > /dev/null
# Nothing may still point into this computer's Homebrew.
if find "$inside" -type f -perm -u+r \( -name '*.dylib' -o -path '*/MacOS/*' \) -exec otool -L {} + | grep -E '^\s+(/opt/homebrew|/usr/local)/'; then
  echo "a library is missing from the app" >&2; exit 1
fi

icons="$work/icon.iconset"; mkdir "$icons"
for s in 16 32 128 256; do
  sips -z $s $s assets/icons/quicktube.png --out "$icons/icon_${s}x$s.png" > /dev/null
  sips -z $((s * 2)) $((s * 2)) assets/icons/quicktube.png --out "$icons/icon_${s}x$s@2x.png" > /dev/null
done
iconutil -c icns "$icons" -o "$inside/Resources/quicktube.icns"
licences_into "$inside/Resources/licences" "$triple"
{ echo "The app holds mpv (GPL-2.0-or-later), FFmpeg (GPL-3.0-or-later) and the libraries they use, unchanged, from Homebrew."
  echo "Their source code: https://github.com/mpv-player/mpv, https://ffmpeg.org, https://formulae.brew.sh"; brew list --versions; } > "$inside/Resources/licences/SOURCES.txt"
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
  <key>LSMinimumSystemVersion</key><string>15.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
P
# Without a paid Apple certificate the app is only marked as unchanged ("ad hoc").
find "$inside/Frameworks" -name '*.dylib' -exec codesign --force -s - {} +
codesign --force -s - "$inside/MacOS/ffmpeg" "$inside/MacOS/quicktube-browser"
codesign --force -s - "$app"
codesign --verify --deep --strict "$app"
"$inside/MacOS/quicktube-desktop" --version
"$inside/MacOS/ffmpeg" -hide_banner -version | head -1
ln -s /Applications "$work/disk/Applications"
hdiutil create -quiet -volname "QuickTube Desktop" -srcfolder "$work/disk" -format ULFO -ov "$dist/QuickTube-Desktop-$version-macos-$arch.dmg"
ls -l "$dist"
