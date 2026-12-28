<div align="center">

<img src="assets/icons/quicktube.png" alt="" width="96"/>

# QuickTube Desktop

**Watch, listen and download from YouTube and many other sites, on Windows, macOS and Linux. Open source, no ads, no account.**

[![Build and release](https://github.com/devgalib/QuickTube-Desktop/actions/workflows/build.yml/badge.svg)](https://github.com/devgalib/QuickTube-Desktop/actions/workflows/build.yml)
[![Release](https://img.shields.io/github/v/release/devgalib/QuickTube-Desktop?label=download&color=1DD8B8)](https://github.com/devgalib/QuickTube-Desktop/releases/latest)
[![License: GPL v3](https://img.shields.io/badge/license-GPL--3.0-6C8CFF)](LICENSE)

[**Download**](#download) · [**QuickTube for Android**](https://github.com/devgalib/QuickTube) · [Report a bug](https://github.com/devgalib/QuickTube-Desktop/issues/new/choose) · [Contribute](CONTRIBUTING.md)

</div>

> [!IMPORTANT]
> Download only what you may keep: your own videos, free works, or with the permission of whoever made them. Protected (DRM)
> videos are not supported. QuickTube isn't affiliated with YouTube, Google or any other site.

![A channel page](docs/pictures/channel.png)

| Choosing a format | Settings, light theme |
|---|---|
| ![The download window](docs/pictures/download.png) | ![The settings](docs/pictures/settings.png) |

## Download

These links always give the newest version.

| System | Download |
|---|---|
| **Windows 10 / 11** | [**Installer**](https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Windows-x64-Setup.exe) · [Portable .zip](https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Windows-x64-Portable.zip) · [Small installer, without player and ffmpeg](https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Windows-x64-Setup-Small.exe) |
| **macOS 11 or newer** | [**Apple silicon**](https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-macOS-arm64.dmg) · [Intel](https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-macOS-x64.dmg) |
| **Debian, Ubuntu, Mint** | [**.deb**](https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Linux-x64.deb) · [.deb for ARM](https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Linux-arm64.deb) |
| **Fedora, openSUSE** | [**.rpm**](https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Linux-x64.rpm) · [.rpm for ARM](https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Linux-arm64.rpm) |
| **Other Linux** | [**.tar.gz**](https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Linux-x64.tar.gz) · [.tar.gz for ARM](https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Linux-arm64.tar.gz) |
| **Android phone** | [QuickTube for Android](https://github.com/devgalib/QuickTube/releases/latest) |

[All versions](https://github.com/devgalib/QuickTube-Desktop/releases) · [SHA256SUMS.txt](https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/SHA256SUMS.txt) · for websites and scripts: [latest.json](https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/latest.json) and [docs/RELEASING.md](docs/RELEASING.md#download-links)

## Install

- **Windows:** run the installer; it needs no administrator rights. It isn't signed with a paid certificate, so Windows
  may show "Windows protected your PC": choose *More info → Run anyway*.
- **macOS:** open the `.dmg` and drag the app into *Applications*. It isn't notarised by Apple, so the first start is
  refused: open *System Settings → Privacy & Security*, scroll down and choose *Open Anyway*.
- **Debian, Ubuntu, Mint** (Debian 12, Ubuntu 24.04 or newer):

```bash
sudo apt install ./QuickTube-Desktop-Linux-x64.deb
```

- **Fedora:**

```bash
sudo dnf install ./QuickTube-Desktop-Linux-x64.rpm
```

- **Other Linux:** unpack the `.tar.gz` and start `quicktube-desktop`; `./install.sh` adds a menu entry. Install libmpv 2 and
  ffmpeg from your system.

Every file is built by GitHub from this source. To check one yourself:

```bash
gh attestation verify QuickTube-Desktop-Linux-x64.deb -R devgalib/QuickTube-Desktop
```

The app says when a new version is out. The Windows and macOS packages bring the player (libmpv) and ffmpeg; the `.deb` and
`.rpm` ask your system for them. The browser window uses the system's own web view. yt-dlp, used for some sites, is fetched
by the app itself and checked against its published checksum.

## What it does

- **Find and watch:** search, channels, playlists, comments, chapters, captions, quality and speed, SponsorBlock,
  subscriptions and a "For you" page made on your computer, not from an account.
- **Music:** moods, songs, artists, a queue with shuffle and repeat, media keys.
- **Download:** video up to 2160p or sound as M4A, Opus, MP3, AAC, FLAC or WAV; only a part of a video; later at a
  chosen time; many links at once; all videos of a profile. Downloads go on after a pause, a lost connection or a restart.
- **Your files:** a player for what you downloaded, recycle bin, playlists, watch history, a vault behind a PIN (files
  are hidden, not encrypted), backup and restore, import from the older app.
- **Browser window:** a small separate program with the system's own web view; it finds the videos on a page and keeps
  sign-ins for sites that need them. Without a web view only this part is missing.
- **Comfort:** light and dark, seven accent colours, keyboard shortcuts, `quicktube://` links.

## Known limits

- **Windows and macOS** builds are made and started by GitHub's machines, but have had little use on real computers yet.
  Please [report](https://github.com/devgalib/QuickTube-Desktop/issues/new/choose) what doesn't work. There the browser window
  still lacks its own keyboard shortcuts, hiding its bar for full-screen video, and the app's own sign-in window; clicking a
  notification does nothing.
- Sites change and sometimes refuse a network; the app then says so. Some posts need you to be signed in on their site.
- There is no AppImage: it would have to carry libmpv with several hundred libraries. The `.tar.gz` does the same job.

## The QuickTube apps

| | |
|---|---|
| **QuickTube Desktop** (this one) | Windows, macOS, Linux. Written in Rust. |
| [**QuickTube**](https://github.com/devgalib/QuickTube) | Android 7.0 and newer. Written in Kotlin. |

They are separate programs with the same purpose. The desktop app reads the backup file of the phone app.

## Privacy

No accounts, no servers of our own. Official releases send anonymous usage counts and the place of a crash; you can switch
that off on the first page or in *Settings → About*. Never links, titles, searches or file names. See [PRIVACY.md](PRIVACY.md).

## Build

Needs [Rust](https://rustup.rs), a C compiler and, on Linux, the development files of fontconfig, xkbcommon and WebKitGTK
(Fedora: `fontconfig-devel libxkbcommon-devel webkit2gtk4.1-devel`, Debian: `libfontconfig-dev libxkbcommon-dev
libwebkit2gtk-4.1-dev`).

```bash
cargo build --release
```

For development, keep test runs away from your own files, and run every check before a commit:

```bash
source scripts/dev-env.sh && cargo run -p qt-app
```

```bash
scripts/check.sh
```

`AGENTS.md` has the working rules, `docs/DECISIONS.md` the reasons and measurements, `docs/PROGRESS.md` what was verified.

## Packages

After `scripts/release.sh` (a release build without the names of your folders in it), for `.deb`, `.rpm` and `.tar.gz` in `dist/` (needs python3, dpkg-deb, rpmbuild and objdump):

```bash
scripts/package-linux.sh
```

The Windows installers and the `.zip` are packed on Linux from the `.exe` files (needs python3 and makensis). The player library and
ffmpeg are built from the pinned sources in `packaging/media/sources.txt`; the first lines of `build.sh` say what that needs:

```bash
packaging/media/build.sh windows .dev/media/windows
scripts/package-windows.sh folder-with-the-exe-files
```

On macOS `packaging/media/build.sh macos .dev/media/macos` and then `scripts/package-macos.sh` make the `.dmg`. `.github/workflows/build.yml` does all of this for every push to
`main` and publishes it as a release: see [docs/RELEASING.md](docs/RELEASING.md).

## Licence

GPL-3.0-or-later, see [LICENSE](LICENSE). It comes without any warranty. The app contains
[Slint](https://slint.dev) (GPL-3.0), the typeface Plus Jakarta Sans (OFL-1.1), Material Symbols (Apache-2.0) and the crates in
[assets/licences.txt](assets/licences.txt); the packages carry the whole licence texts. Parts of the YouTube code follow
[NewPipe Extractor](https://github.com/TeamNewPipe/NewPipeExtractor) (GPL-3.0).
