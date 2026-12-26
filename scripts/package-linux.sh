#!/usr/bin/env bash
# scripts/package-linux.sh [FOLDER]: makes the .deb, .rpm and .tar.gz in dist/ from the programs already built in
# FOLDER (default target/release). Needs python3, dpkg-deb, rpmbuild, objdump. FORMATS="deb rpm tar" picks some.
source "$(dirname "$0")/package-common.sh"
from="${1:-${CARGO_TARGET_DIR:-target}/release}"
formats=" ${FORMATS:-deb rpm tar} "
need python3 objdump install
[ -x "$from/quicktube-desktop" ] || { echo "no $from/quicktube-desktop: run 'cargo build --release' first" >&2; exit 1; }
case "$(uname -m)" in
  x86_64) arch=x86_64 deb_arch=amd64 ;;
  aarch64) arch=aarch64 deb_arch=arm64 ;;
  *) echo "unknown computer type" >&2; exit 1 ;;
esac
work="$(mktemp -d "${TMPDIR:-/tmp}/qt-package.XXXXXX")"
trap 'rm -rf "$work"' EXIT
programs=(quicktube-desktop)
if [ -x "$from/quicktube-browser" ]; then programs+=(quicktube-browser); else echo "note: without quicktube-browser" >&2; fi

# The newest C library function the app itself uses decides which systems it runs on.
libc="$(objdump -T "$from/quicktube-desktop" | grep -oE 'GLIBC_[0-9.]+' | sort -uV | tail -1)"

# What every format holds, under share/.
share="$work/share"
install -Dm644 packaging/linux/quicktube-desktop.desktop "$share/applications/quicktube-desktop.desktop"
# Only names the browser window's icon; menus don't show it.
browser_entry=com.edureminder.quicktube.browser.desktop
install -Dm644 "packaging/linux/$browser_entry" "$share/applications/$browser_entry"
mkdir -p "$share/metainfo"
sed "s/@VERSION@/$version/; s/@DATE@/$day/" packaging/linux/quicktube-desktop.metainfo.xml > "$share/metainfo/quicktube-desktop.metainfo.xml"
python3 packaging/icons.py assets/icons/quicktube.ico assets/icons/quicktube.png "$share/icons/hicolor"
licences_into "$work/licences" "$arch-unknown-linux-gnu"
gzip -9n "$work/licences/THIRD-PARTY.txt"

# The system layout. The helper and the app find each other because they are in one folder.
usr() {
  mkdir -p "$1/usr/bin" "$1/usr/lib/quicktube-desktop"
  for p in "${programs[@]}"; do install -m755 "$from/$p" "$1/usr/lib/quicktube-desktop/$p"; done
  ln -s ../lib/quicktube-desktop/quicktube-desktop "$1/usr/bin/quicktube-desktop"
  cp -r "$share" "$1/usr/share"
}
same_dates() { find "$1" -exec touch -hd "@$SOURCE_DATE_EPOCH" {} +; }

if [[ "$formats" == *" tar "* ]]; then
  name="quicktube-desktop-$version-linux-$arch"
  t="$work/$name"
  mkdir "$t"
  for p in "${programs[@]}"; do install -m755 "$from/$p" "$t/$p"; done
  install -m755 packaging/linux/install.sh "$t/install.sh"
  install -m644 packaging/linux/README.txt "$t/README.txt"
  cp -r "$share" "$t/share"
  mkdir -p "$t/share/doc"
  cp -r "$work/licences" "$t/share/doc/quicktube-desktop"
  same_dates "$t"
  tar -C "$work" --sort=name --owner=0 --group=0 --numeric-owner -cf - "$name" | gzip -9n > "$dist/$name.tar.gz"
fi

if [[ "$formats" == *" deb "* ]]; then
  need dpkg-deb
  d="$work/deb"
  usr "$d"
  doc="$d/usr/share/doc/quicktube-desktop"
  mkdir -p "$doc" "$d/DEBIAN"
  cp "$work"/licences/{OFL-1.1.txt,THIRD-PARTY.txt.gz} "$doc/"
  cat > "$doc/copyright" <<C
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: QuickTube Desktop
Source: https://github.com/devgalib/QuickTube-Desktop

Files: *
Copyright: edureminder.com
License: GPL-3+
Comment: The free software built into the programs is listed with its licences in THIRD-PARTY.txt.gz.

Files: assets/fonts/*
Copyright: 2020 The Plus Jakarta Sans Project Authors
License: OFL-1.1
Comment: See OFL-1.1.txt.

License: GPL-3+
 This program is free software: you can redistribute it and/or modify it under the terms of the GNU General Public
 License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later
 version. On Debian systems the whole text is in /usr/share/common-licenses/GPL-3.
C
  same_dates "$d/usr"
  cat > "$d/DEBIAN/control" <<C
Package: quicktube-desktop
Version: $version
Architecture: $deb_arch
Maintainer: ${MAINTAINER:-edureminder.com <noreply@localhost>}
Installed-Size: $(du -sk --apparent-size "$d/usr" | cut -f1)
Depends: libc6 (>= ${libc#GLIBC_}), libgcc-s1, libfontconfig1, libmpv2, ffmpeg, ca-certificates, libegl1, libgl1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libwayland-egl1, libx11-6, libx11-xcb1, libxcb1, libxcursor1, libxi6
Recommends: libwebkit2gtk-4.1-0, xdg-utils, xdg-desktop-portal
Replaces: quicktube-rs
Conflicts: quicktube-rs
Section: video
Priority: optional
Homepage: https://github.com/devgalib/QuickTube-Desktop
Description: Watch, listen and download
 Watch videos and listen to music from YouTube and many other sites, and keep
 what you may keep. No account, no advertising.
C
  (cd "$d" && find usr -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums)
  dpkg-deb --root-owner-group -Zxz -z9 --build "$d" "$dist/quicktube-desktop_${version}_$deb_arch.deb" > /dev/null
fi

if [[ "$formats" == *" rpm "* ]]; then
  need rpmbuild
  r="$work/rpm"
  usr "$r"
  mkdir -p "$r/usr/share/licenses/quicktube-desktop" "$r/usr/share/doc/quicktube-desktop"
  cp "$work"/licences/{LICENSE.txt,OFL-1.1.txt} "$r/usr/share/licenses/quicktube-desktop/"
  cp "$work/licences/THIRD-PARTY.txt.gz" "$r/usr/share/doc/quicktube-desktop/"
  same_dates "$r"
  rpmbuild -bb --quiet --define "_topdir $work/rpmbuild" --define "_rpmdir $work/out" --define "app_version $version" \
    --define "app_libc ${libc#GLIBC_}" \
    --define "app_root $r" --define "_buildhost localhost" --define "use_source_date_epoch_as_buildtime 1" \
    --define "_rpmfilename %%{NAME}-%%{VERSION}-%%{RELEASE}.%%{ARCH}.rpm" packaging/linux/quicktube-desktop.spec
  cp "$work"/out/*.rpm "$dist/"
fi
ls -l "$dist"
