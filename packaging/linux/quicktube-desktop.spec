# The programs are already built: this only packs the folder made by scripts/package-linux.sh.
%global debug_package %{nil}
%global _build_id_links none
%global __os_install_post %{nil}
%global __arch_install_post %{nil}
%global _binary_payload w9.xzdio
%global _source_payload w9.xzdio
Name:           quicktube-desktop
Version:        %{app_version}
Release:        1
Summary:        Watch, listen and download
License:        GPL-3.0-or-later
URL:            https://github.com/devgalib/QuickTube-Desktop
# Written out, because most libraries are opened while running and WebKitGTK is only for the browser helper: without it
# just the browser is missing.
AutoReqProv:    no
Requires:       glibc%{?_isa} >= %{app_libc}
Requires:       libgcc_s.so.1()(64bit)
Requires:       libfontconfig.so.1()(64bit)
Requires:       libGL.so.1()(64bit)
Requires:       libmpv.so.2()(64bit)
Requires:       /usr/bin/ffmpeg
Requires:       ca-certificates
Requires:       hicolor-icon-theme
Requires:       libEGL.so.1()(64bit)
Requires:       libxkbcommon.so.0()(64bit)
Requires:       libxkbcommon-x11.so.0()(64bit)
Requires:       libwayland-client.so.0()(64bit)
Requires:       libwayland-egl.so.1()(64bit)
Requires:       libX11.so.6()(64bit)
Requires:       libX11-xcb.so.1()(64bit)
Requires:       libxcb.so.1()(64bit)
Requires:       libXcursor.so.1()(64bit)
Requires:       libXi.so.6()(64bit)
# The name of the first test packages.
Obsoletes:      quicktube-rs < 0.2
Recommends:     webkit2gtk4.1
Recommends:     xdg-utils
Recommends:     xdg-desktop-portal

%description
Watch videos and listen to music from YouTube and many other sites, and keep
what you may keep. No account, no advertising.

%install
cp -a %{app_root}/. %{buildroot}/

%files
%license /usr/share/licenses/quicktube-desktop
%doc /usr/share/doc/quicktube-desktop
%dir /usr/lib/quicktube-desktop
/usr/lib/quicktube-desktop/*
/usr/bin/quicktube-desktop
/usr/share/applications/quicktube-desktop.desktop
/usr/share/applications/com.edureminder.quicktube.browser.desktop
/usr/share/metainfo/quicktube-desktop.metainfo.xml
/usr/share/icons/hicolor/*/apps/quicktube-desktop.png
