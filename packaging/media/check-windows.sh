#!/usr/bin/env bash
# packaging/media/check-windows.sh MEDIA: check.py on Windows (Git Bash with gcc and 7z, as GitHub's computers have them).
# Puts the complete ffmpeg on the path of the following steps.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
media="$(cd "$1" && pwd)"
temp="$(cygpath -u "${RUNNER_TEMP:-$TEMP}")/media-check"
mkdir -p "$temp/play"
while read -r name url sum; do
  [[ "$name" == "#"* || -z "$name" ]] && continue
  curl -fsSL --retry 3 -o "$temp/$name.7z" "$url"
  echo "$sum  $temp/$name.7z" | sha256sum -c -
  7z x -y -bd -o"$(cygpath -w "$temp/$name")" "$(cygpath -w "$temp/$name.7z")" > /dev/null
done < <(tr -d '\r' < "$here/testing.txt")
bin="$(dirname "$(find "$temp/ffmpeg" -name ffmpeg.exe | head -1)")"
[ -z "${GITHUB_PATH:-}" ] || cygpath -w "$bin" >> "$GITHUB_PATH"
# These computers have no graphics card: Mesa draws with the processor.
cp "$temp"/mesa/x64/*.dll "$media"/*.dll "$temp/play/"
gcc -o "$temp/play/play.exe" "$here/play.c" -lopengl32 -lgdi32 -luser32
export GALLIUM_DRIVER=llvmpipe PYTHONUTF8=1
python "$here/check.py" "$media" "$bin" "$temp/play/play.exe" --need-gl
