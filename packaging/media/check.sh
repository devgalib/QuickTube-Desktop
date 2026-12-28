#!/usr/bin/env bash
# packaging/media/check.sh MEDIA: check.py on Windows (Git Bash with gcc and 7z, as GitHub's computers have them) or macOS,
# with a complete ffmpeg fetched for it. That one is also put on the path of the workflow's following steps.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
media="$(cd "$1" && pwd)"
case "$(uname -s)" in Darwin) system="$(uname -m)" temp="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/media-check" ;; *) system=windows temp="$(cygpath -u "${RUNNER_TEMP:-$TEMP}")/media-check" ;; esac
sha() { if command -v sha256sum > /dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
mkdir -p "$temp/play" "$temp/full"
while read -r for name url sum; do
  [ "$for" = "$system" ] || continue
  curl -fsSL --retry 5 -o "$temp/$name.packed" "$url"
  [ "$(sha "$temp/$name.packed")" = "$sum" ] || { echo "$url isn't the pinned file" >&2; exit 1; }
  if [ "$system" = windows ]; then
    7z x -y -bd -o"$(cygpath -w "$temp/$name")" "$(cygpath -w "$temp/$name.packed")" > /dev/null
  else
    gunzip -c < "$temp/$name.packed" > "$temp/full/$name"
    chmod 755 "$temp/full/$name"
  fi
done < <(tr -d '\r' < "$here/testing.txt")
if [ "$system" = windows ]; then
  full="$(dirname "$(find "$temp/ffmpeg" -name ffmpeg.exe | head -1)")"
  [ -z "${GITHUB_PATH:-}" ] || cygpath -w "$full" >> "$GITHUB_PATH"
  # These computers have no graphics card: Mesa draws with the processor.
  cp "$temp"/mesa/x64/*.dll "$media"/*.dll "$temp/play/"
  gcc -o "$temp/play/play.exe" "$here/play.c" -lopengl32 -lgdi32 -luser32
  export GALLIUM_DRIVER=llvmpipe PYTHONUTF8=1
  python "$here/check.py" "$media" "$full" "$temp/play/play.exe" --need-gl
else
  [ -z "${GITHUB_PATH:-}" ] || echo "$temp/full" >> "$GITHUB_PATH"
  cc -o "$temp/play/play" "$here/play.c" -framework OpenGL
  python3 "$here/check.py" "$media" "$temp/full" "$temp/play/play" --need-gl
fi
