#!/usr/bin/env bash
# packaging/media/build.sh windows|macos OUT: builds the player library (libmpv) and ffmpeg into the folder OUT.
# Both use the same FFmpeg libraries, so the codecs are shipped once. FFmpeg reads everything it can read by itself, and
# writes only what the app writes: ready-made builds are five times as big because of encoders nobody here uses.
#   windows  on Debian 13: apt install build-essential mingw-w64 nasm cmake pkg-config python3-venv curl xz-utils bzip2
#   macos    on a Mac, for its own processor: brew install nasm cmake pkgconf
#   JOBS=n   compile jobs    GET=folder  where the sources are kept    WORK=folder  where it is built
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
target="${1:?windows or macos}"
mkdir -p "${2:?the folder for the finished files}"
out="$(cd "$2" && pwd)"
jobs="${JOBS:-4}"
get="${GET:-$here/../../.dev/tools/get}"
work="${WORK:-$(mktemp -d "${TMPDIR:-/tmp}/qt-media.XXXXXX")}"
[ -n "${WORK:-}" ] || trap 'rm -rf "$work"' EXIT
mkdir -p "$get" "$work/src" "$out/licences"
get="$(cd "$get" && pwd)" work="$(cd "$work" && pwd)" pre="$work/prefix"
mkdir -p "$pre/lib/pkgconfig" "$pre/include"
sha() { if command -v sha256sum > /dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }

# ---- Sources, each checked before it is opened
cp "$here/sources.txt" "$out/licences/MEDIA-SOURCES.txt"
while read -r name _ url sum; do
  [[ "$name" == "#"* || -z "$name" ]] && continue
  file="$get/$name-${sum:0:12}.tar"
  [ -f "$file" ] || { curl -fsSL --retry 5 --retry-all-errors -o "$file.part" "$url"; mv "$file.part" "$file"; }
  [ "$(sha "$file")" = "$sum" ] || { echo "$file isn't the pinned file; delete it and try again" >&2; exit 1; }
  rm -rf "$work/src/$name"; mkdir "$work/src/$name"
  tar --no-same-owner -xf "$file" -C "$work/src/$name" --strip-components=1
  for l in COPYING COPYING.LGPLv2.1 COPYING.GPLv2 COPYING.LIB LICENSE LICENSE.TXT LICENSE.md readme.txt LICENSE.GPL LICENSE.LGPL Copyright LICENSE-MIT docs/FTL.TXT; do
    [ ! -f "$work/src/$name/$l" ] || cp "$work/src/$name/$l" "$out/licences/$name-$(basename "${l%.TXT}").txt"
  done
done < "$here/sources.txt"

# ---- Tools
python3 -m venv "$work/venv"
"$work/venv/bin/pip" install --quiet --only-binary :all: --require-hashes -r "$here/tools.txt"
export PATH="$work/venv/bin:$PATH"
export PKG_CONFIG_LIBDIR="$pre/lib/pkgconfig" PKG_CONFIG_PATH=""
case "$target" in
  windows)
    host=x86_64-w64-mingw32 cross="x86_64-w64-mingw32-"
    export CC=${cross}gcc CXX=${cross}g++ AR=${cross}ar RANLIB=${cross}ranlib STRIP=${cross}strip
    cat > "$work/cross.ini" <<I
[binaries]
c = '$CC'
cpp = '$CXX'
ar = '$AR'
strip = '$STRIP'
windres = '${cross}windres'
dlltool = '${cross}dlltool'
pkg-config = 'pkg-config'
nasm = 'nasm'
[host_machine]
system = 'windows'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
I
    meson_for=(--cross-file "$work/cross.ini")
    auto_for=(--host=$host)
    cmake_for=(-DCMAKE_SYSTEM_NAME=Windows -DCMAKE_C_COMPILER=$CC -DCMAKE_CXX_COMPILER=$CXX)
    # The compiler's own libraries go into the files: nothing else has to be installed.
    mkdir -p "$work/static"
    for l in libstdc++.a libgcc_eh.a; do ln -sf "$($CXX -print-file-name=$l)" "$work/static/$l"; done
    link=(-static-libgcc "-L$work/static" -Wl,--dynamicbase,--nxcompat,--high-entropy-va)
    ;;
  macos)
    export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
    case "$(uname -m)" in arm64) host=aarch64-apple-darwin ;; *) host=x86_64-apple-darwin ;; esac
    meson_for=() auto_for=(--build=$host --host=$host) cmake_for=() link=(-Wl,-headerpad_max_install_names)
    ;;
  *) echo "windows or macos?" >&2; exit 1 ;;
esac
export CFLAGS="-O2" CXXFLAGS="-O2"

say() { printf '\n==== %s\n' "$*"; }
in_src() { say "$1"; cd "$work/src/$1"; }
use_meson() {
  meson setup build ${meson_for[@]+"${meson_for[@]}"} --prefix="$pre" --libdir=lib --buildtype=release -Ddefault_library=static --wrap-mode=nodownload "$@"
  meson compile -C build -j "$jobs"
  meson install -C build --quiet
}
use_configure() { ./configure --prefix="$pre" --disable-shared --enable-static "$@"; make -j "$jobs"; make install > /dev/null; }

# ---- What FFmpeg and mpv need, all built into them
in_src zlib
if [ "$target" = windows ]; then CHOST=$host ./configure --prefix="$pre" --static; else ./configure --prefix="$pre" --static; fi
make -j "$jobs" libz.a; make install > /dev/null || true
[ -f "$pre/lib/libz.a" ] && [ -f "$pre/include/zlib.h" ]

if [ "$target" = windows ]; then
  in_src win-iconv
  # Text to convert is "char **", as everywhere else.
  $CC $CFLAGS -DWINICONV_CONST= -c win_iconv.c -o win_iconv.o
  $AR rcs "$pre/lib/libiconv.a" win_iconv.o
  { echo "#define WINICONV_CONST"; cat iconv.h; } > "$pre/include/iconv.h"

  in_src nv-codec-headers
  make PREFIX="$pre" install > /dev/null
fi

in_src libxml2
use_configure "${auto_for[@]}" --with-minimum --with-output --with-threads --without-python

in_src dav1d
use_meson -Denable_tools=false -Denable_tests=false

in_src opus
use_configure "${auto_for[@]}" --disable-doc --disable-extra-programs --disable-stack-protector --disable-hardening

in_src lame
CFLAGS="$CFLAGS -Wno-error -std=gnu99" use_configure "${auto_for[@]}" --disable-frontend --disable-decoder --disable-gtktest

in_src x264
x264_for=()
[ "$target" = windows ] && x264_for=(--host=$host --cross-prefix=$cross)
[ "$target" = macos ] && [ "$(uname -m)" = arm64 ] && x264_for=(--host=$host)
./configure --prefix="$pre" ${x264_for[@]+"${x264_for[@]}"} --enable-static --enable-pic --disable-cli --disable-opencl --bit-depth=8 --chroma-format=420
make -j "$jobs"; make install > /dev/null

in_src freetype
use_meson -Dzlib=system -Dpng=disabled -Dbzip2=disabled -Dbrotli=disabled -Dharfbuzz=disabled

in_src fribidi
use_meson -Ddocs=false -Dbin=false -Dtests=false

in_src harfbuzz
use_meson -Dauto_features=disabled -Draster=disabled -Dvector=disabled -Dgpu=disabled -Dsubset=disabled -Dtests=disabled \
  -Dutilities=disabled -Ddocs=disabled -Dcpp_std=c++17

in_src uchardet
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$pre" -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_SHARED_LIBS=OFF \
  -DBUILD_BINARY=OFF -DCMAKE_POLICY_VERSION_MINIMUM=3.5 ${cmake_for[@]+"${cmake_for[@]}"}
cmake --build build -j "$jobs"; cmake --install build > /dev/null

# Static libraries name what they need themselves only for "--static"; FFmpeg and mpv should always take it along.
whole() {
  python3 - "$pre/lib/pkgconfig" "$work/static/libstdc++.a" <<'P'
import pathlib, re, sys
for f in pathlib.Path(sys.argv[1]).glob("*.pc"):
    if re.match(r"lib(av|sw|post)", f.name):
        continue
    lines, out = f.read_text().splitlines(), []
    more = {k: " ".join(l.split(":", 1)[1] for l in lines if l.startswith(k + ".private:")) for k in ("Libs", "Requires", "Cflags")}
    for k in more:
        if more[k].strip() and not any(l.startswith(k + ":") for l in lines):
            lines.append(k + ":")
    for l in lines:
        k = l.split(":")[0]
        if not k.endswith(".private"):
            out.append(l + (" " if k != "Requires" else ", ") + more[k].strip() if more.get(k, "").strip() and k in more else l)
    if pathlib.Path(sys.argv[2]).exists():
        out = [l.replace("-lstdc++", sys.argv[2]) for l in out]
    f.write_text("\n".join(out).replace("Requires:, ", "Requires: ") + "\n")
P
}
whole

in_src libass
ass_for=(-Dcoretext=enabled); [ "$target" = windows ] && ass_for=(-Ddirectwrite=enabled)
use_meson -Dauto_features=disabled -Dasm=enabled "${ass_for[@]}"
whole

# ---- FFmpeg
in_src ffmpeg
list() { local kind="$1" x; shift; for x in "$@"; do ff+=("--enable-$kind=$x"); done; }
ff=(--prefix="$pre" --enable-gpl --enable-shared --disable-static --disable-doc --disable-debug --disable-autodetect
  --disable-ffplay --disable-ffprobe --enable-zlib --enable-libxml2 --enable-libdav1d --enable-libopus --enable-libmp3lame
  --enable-libx264 --disable-encoders --disable-muxers --disable-filters --disable-devices --enable-indev=lavfi
  --disable-decoder=libopus --enable-iconv --extra-libs=-liconv --pkg-config=pkg-config --extra-cflags="-I$pre/include" --extra-ldflags="-L$pre/lib")
# Sound the app offers, pictures, the slide show (x264), and what "-f null", captions and mpv's screenshots need.
list encoder aac libmp3lame libopus flac pcm_s16le pcm_s24le pcm_s32le pcm_f32le pcm_u8 libx264 mpeg4 mjpeg png bmp \
  rawvideo wrapped_avframe movtext subrip srt ass ssa webvtt text ac3
list muxer mp4 mov ipod m4v matroska matroska_audio webm mp3 adts ogg opus flac wav caf avi flv mpegts hls segment mjpeg image2 image2pipe \
  null rawvideo srt ass webvtt spdif ffmetadata pcm_s16le data
list filter aformat anull aresample asetpts asetrate asetnsamples asplit atempo atrim \
  afade amix amerge apad adelay channelmap channelsplit pan join volume equalizer bass treble highpass lowpass superequalizer \
  acompressor alimiter dynaudnorm loudnorm silenceremove firequalizer \
  null copy format noformat scale crop pad fps framerate setpts settb setsar setdar trim fade overlay concat split hflip vflip \
  transpose rotate select thumbnail tile loop yadif bwdif hwdownload hwupload hwmap \
  anullsrc sine color testsrc testsrc2 nullsrc
case "$target" in
  windows)
    ff+=(--arch=x86_64 --target-os=mingw32 --enable-cross-compile --cross-prefix=$cross --enable-w32threads
      --enable-schannel --enable-d3d11va --enable-dxva2 --enable-ffnvcodec --enable-nvdec --extra-ldflags="${link[*]}")
    ;;
  macos)
    ff+=(--cc=clang --enable-pthreads --enable-securetransport --enable-videotoolbox --install-name-dir=@rpath
      --extra-ldflags="${link[*]} -Wl,-rpath,@loader_path -Wl,-rpath,@loader_path/../Frameworks -Wl,-rpath,$pre/lib")
    ;;
esac
./configure "${ff[@]}" || { tail -40 ffbuild/config.log; exit 1; }
make -j "$jobs"; make install > /dev/null

# ---- mpv
mkdir -p "$work/src/libplacebo/3rdparty"
rm -rf "$work/src/libplacebo/3rdparty/fast_float"
cp -R "$work/src/fast_float" "$work/src/libplacebo/3rdparty/fast_float"
# Only their headers are asked for; nothing here draws with Vulkan.
cp -R "$work/src/vulkan-headers/include/"* "$pre/include/"
in_src libplacebo
CFLAGS="$CFLAGS -I$pre/include" CXXFLAGS="$CXXFLAGS -I$pre/include" use_meson -Dauto_features=disabled -Ddemos=false -Ddovi=enabled
whole

in_src mpv
# Its Direct3D filter needs this file, which it only takes along when it also draws with Direct3D.
sed -i.old "s/^if features\['d3d11'\] or features\['egl-angle-win32'\] or/if win32 or/" meson.build
grep -q "^if win32 or (features\['vulkan'\]" meson.build
# And its Mac window asks for the kind of layer that is only there with Vulkan.
sed -i.old 's/as? MetalLayer/as? CAMetalLayer/; s/^import Cocoa$/import Cocoa; import QuartzCore/' video/out/mac/view.swift
grep -q "as? CAMetalLayer" video/out/mac/view.swift
mpv_for=(-Dauto_features=disabled -Dcplayer=false -Dlibmpv=true -Dbuild-date=false -Diconv=enabled -Duchardet=enabled -Dzlib=enabled
  -Dvector=enabled -Dgl=enabled -Dplain-gl=enabled -Ddefault_library=shared)
case "$target" in
  windows)
    mpv_for+=(-Dwasapi=enabled -Dgl-win32=enabled -Dwin32-threads=enabled -Dd3d-hwaccel=enabled -Dd3d9-hwaccel=enabled
      -Dgl-dxinterop=enabled -Dgl-dxinterop-d3d9=enabled -Dcuda-hwaccel=enabled -Dcuda-interop=enabled) ;;
  macos)
    mpv_for+=(-Dcoreaudio=enabled -Dcocoa=enabled -Dgl-cocoa=enabled -Dvideotoolbox-gl=enabled -Dswift-build=enabled
      -Dmacos-10-15-4-features=enabled -Dmacos-11-features=enabled -Dmacos-11-3-features=enabled -Dmacos-12-features=enabled) ;;
esac
CFLAGS="$CFLAGS -I$pre/include" CXXFLAGS="$CXXFLAGS -I$pre/include" LDFLAGS="-L$pre/lib ${link[*]}" use_meson "${mpv_for[@]}"

# ---- The finished files
say "finished"
cd "$pre"
if [ "$target" = windows ]; then
  cp bin/libmpv-2.dll bin/av*-*.dll bin/sw*-*.dll bin/ffmpeg.exe "$out/"
  $STRIP -s "$out"/*.dll "$out/ffmpeg.exe"
  # Only what every Windows 10 has, or lies beside. A library too many (vulkan-1.dll, once) and the player doesn't load on
  # the computers that lack it; so a new name here fails until somebody has looked.
  windows_has="advapi32.dll api-ms-win-core-path-l1-1-0.dll avrt.dll bcrypt.dll crypt32.dll dwmapi.dll gdi32.dll imm32.dll
    kernel32.dll msvcrt.dll ncrypt.dll ntdll.dll ole32.dll opengl32.dll secur32.dll shcore.dll shell32.dll shlwapi.dll
    user32.dll uxtheme.dll ws2_32.dll"
  windows_has="$(echo $windows_has)"
  for f in "$out"/*.dll "$out/ffmpeg.exe"; do
    ${cross}objdump -p "$f" | sed -n 's/.*DLL Name: //p' | while read -r d; do
      [ -f "$out/$d" ] && continue
      case " $windows_has " in *" ${d,,} "*) ;; *) echo "$(basename "$f") needs $d, which Windows doesn't bring" >&2; exit 1 ;; esac
    done
  done
else
  for l in av sw; do find lib -maxdepth 1 -name "lib$l*.dylib" -type l | grep -E '\.[0-9]+\.dylib$' | grep -vE '\.[0-9]+\.[0-9]+\.' | while read -r f; do cp -L "$f" "$out/"; done; done
  cp -L lib/libmpv.2.dylib "$out/"
  cp bin/ffmpeg "$out/"
  for f in "$out"/*.dylib "$out/ffmpeg"; do
    chmod 755 "$f"; strip -x "$f"
    otool -l "$f" | awk '/LC_RPATH/{r=1} r&&$1=="path"{print $2; r=0}' | sort -u | while read -r old; do install_name_tool -delete_rpath "$old" "$f"; done
    install_name_tool -add_rpath @loader_path -add_rpath @loader_path/../Frameworks "$f"
    otool -L "$f" | tail -n +2 | awk '{print $1}' | while read -r d; do
      case "$d" in
        "$pre"/*) install_name_tool -change "$d" "@rpath/$(basename "$d")" "$f" ;;
        @rpath/* | /usr/lib/* | /System/*) ;;
        *) echo "$(basename "$f") needs $d" >&2; exit 1 ;;
      esac
    done
    case "$f" in *.dylib) install_name_tool -id "@rpath/$(basename "$f")" "$f" ;; esac
    codesign --force -s - "$f"
  done
fi
{
  echo "Built by packaging/media/build.sh of https://github.com/devgalib/QuickTube-Desktop from the sources in MEDIA-SOURCES.txt,"
  echo "unchanged but for a line each of mpv's meson.build and view.swift, see the recipe."
  echo "FFmpeg was configured with:"
  printf '  %s\n' "${ff[@]}" | sed "s|$work|.|g"
} > "$out/licences/MEDIA-BUILD.txt"
ls -l "$out"
