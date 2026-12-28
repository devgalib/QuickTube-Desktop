# Decisions

Newest at the bottom. Each says what was chosen, why, and what it was measured against.

## 1. Player library: libmpv (26 Dec 2026)
Prototype: Slint window 1280×760 with a rounded translucent overlay, release build, AMD Renoir GPU, private virtual
KWin session (its output paces at about 55 Hz, which caps the frame rate for both).

| | libmpv (render API into a GL texture) | libVLC 3 (frames copied to a bitmap, as the old app does) |
|---|---|---|
| 1080p60 H.264: CPU of one core | 15 % | 110 % |
| 1080p60: frames shown | 54.9 fps | 53.4 fps |
| 1080p60: RAM | 217 MB | 274 MB |
| 4K30 VP9: CPU | 12 % | 146 % |
| 4K30 VP9: frames shown | 30.0 fps, 0 lost | 19.0 fps, 101 lost |
| 4K30 VP9: RAM | 225 MB | 409 MB |

libVLC loses clearly, so the "if equal, keep libVLC" rule doesn't apply. The library is loaded while running, so the app
starts without it and can explain what is missing. It sits behind a `Player` trait.

## 2. YouTube streams: Android VR and iOS clients
Tested 26 Dec 2026 without sign-in or PO token. `ANDROID_VR` 1.65 gives up to 2160p and `IOS` 21.02 gives up to 1080p plus
HLS, both with addresses that return real bytes. `ANDROID` gives no addresses (server-driven streaming only). yt-dlp is the last step.
Some addresses give 403 past the first megabytes, so the client is changed when a range test fails.

## 3. Building without system packages
The development computer has no libmpv, packaging tools or `sudo`. Signed Fedora packages are unpacked into `.dev/sysroot`,
which git ignores. Nothing is installed on the system.

## 4. Vault PIN: Argon2id
The old app used a fast hash. Files are only hidden, not encrypted, and the page says so.

## 5. Our games: the built-in list
The old desktop app also uses only the built-in list. No Firebase.

## 6. Left out because a computer has no use for it
Screen brightness, mobile data and Wi-Fi rules, app uninstaller, wallpaper colours, decoder pack.
Their values in a phone backup are kept and written back unchanged.

## 7. yt-dlp keeps certificate checks on
The old app turned them off. The download is also checked against the published SHA-256.

## 8. Interface: Slint with the FemtoVG renderer
Prototype numbers (release, 1280×760, 26 Dec 2026):

| | FemtoVG | Skia |
|---|---|---|
| Program size | 21.6 MB | 29.1 MB |
| RAM, page of text | 91 MB | 73–78 MB (drawn in software) |
| 1,000 picture cards scrolling | 53–55 fps (the session's limit), 7 % CPU | 8.6 % CPU |
| Idle CPU | 0.0 % | 0.0 % |
| Video under the controls | works | the OpenGL hook was never called here |

Bengali, Hindi, Arabic, Chinese and Japanese are shaped correctly by both. Both share one text engine, so emoji (one colour) and
one Korean syllable look the same in both; that is handled by choosing fallback fonts.

## 9. YouTube's own language is always English
Numbers and dates in the answers ("1.2M views", "3 years ago") are read as English text. Only the country changes with the setting.

## 10. YouTube streams: own lookup first, yt-dlp when YouTube holds back (26 Dec 2026)

Measured with real bytes, not only addresses. ANDROID_VR and IOS hand out plain addresses, but for most videos they
answer HTTP 403 after about the first minute of each stream (offsets 0 and sometimes 1 MB work, 3/4 never does, with or
without a visitor id). The rest needs a proof-of-origin token made by YouTube's bot check. This app does not imitate that
check. yt-dlp (2026.12.12 with a JavaScript engine) gives whole files: every offset of every format, 2 to 7 MB/s.

- Page facts (title, comments, related, captions) always come from the app's own calls, in about one second.
- The own stream lookup asks for bytes three quarters into the smallest stream. If they come, its addresses are used
  (short videos; everything on days YouTube is generous). If not, yt-dlp is asked. After one refusal both start
  together for an hour, so no time is lost waiting for the refusal.
- yt-dlp's plain addresses open a few seconds after they are given (`available_at`); the app waits for that.
- The JavaScript engine: deno, node or bun when present, else QuickJS-ng 0.19.0 (2.7 MB) is fetched, checked against its
  published SHA-256. Lookup takes about 5 s with node, about 13 s with QuickJS.
- The lookup is slow, so the player should start on the first minute the own addresses do give, and carry on with
  yt-dlp's addresses of the same format (same bytes, same length).

## 11. Sites through yt-dlp

SoundCloud, Bandcamp and media.ccc.de go through yt-dlp or the page reader rather than through readers of their own; the
choices are the same. X's public embed endpoint answers 403 to this network for every post, so X goes through yt-dlp too
(the own reader stays first, for networks where it works). Posts that need an account say "Needs sign-in on this site".

## 12. Debug builds never use the user's folders

A debug build without `XDG_DATA_HOME` and `QT_DOWNLOAD_DIR` uses the project's `.dev` folder. A test run started without
`scripts/dev-env.sh` once put yt-dlp into `~/.local/share/QuickTube-rs`; it was removed.

## 13. Downloads

- HLS pieces are fetched by the app itself (parallel, resumable, only the needed ones for a cut), then ffmpeg reads them
  from the disk. The old app let ffmpeg fetch the stream: no resume, and cookies were visible in its arguments.
- Cuts of plain files go through a relay on 127.0.0.1 with an unguessable path, which adds the site's headers. A cut
  starts at the key frame before the chosen moment, as in the old app.
- When an address expires, finished pieces stay and only the rest is fetched from the new address.
- Without internet a download waits and goes on by itself; it isn't marked as failed.
- The recycle bin is a hidden folder `.quicktube-bin` beside the files, so it works at once on every drive.
- Vimeo publishers can turn on DRM (the brief's old test video has it now): shown as "Protected video (DRM)".

## 14. No media library, photo viewer, photo editor or collage

Section 5.10 of the brief and the WhatsApp status saver were dropped by the user on 2026-12-27: a computer already has
programs for that, and QuickTube is for finding, watching and downloading. The player stays, because it plays online
videos and downloads.

## 15. The browser is a program of its own

`quicktube-browser` (wry, the system's web view) starts only when it is wanted, so the main app never loads a web engine
and still opens where none is installed. It hands a request over as a private file named by a `quicktube://browser/…`
link; cookies are one 0600 file for each site. Look-ups, profiles and downloads take a site's cookies from there. YouTube
is the exception: it is asked without an account first, and with one only for a video that demands it. Cookies of "are you
human" checks aren't handed on: they were given to that browser, not to the app.

## 16. Interface details

- The interface is a crate of its own (`qt-ui`). With the `live` feature it reads the `.slint` files at start, so a change
  to a page takes seconds instead of a full build.
- Slint's list view can't show a grid, so grids are virtual by the app's own arithmetic: only visible rows exist, and
  cards are made when they are first shown.
- Wayland lets no window put itself on top. The small player window is a normal window; KDE and GNOME offer "keep above"
  in the window's menu.
- Bengali letters are drawn 10 % larger than Latin ones, or they look too small beside them.

## 17. Playing starts early

The page asks YouTube the quick way for the first addresses and plays them through the relay; the complete list arrives
later and replaces them without a stop. An address that expires is renewed while playing. mpv takes a changed zoom in only
with its next picture, so a paused video is sought to where it stands.

## 18. Left out from the phone app

Brightness by swiping, limits for mobile data, the app uninstaller, colours from the wallpaper and the extra decoder pack:
a computer has other ways for these or doesn't need them.

## 19. Release build: small, with fast parts

| Build | Program | Home (RSS) | Start |
|---|---|---|---|
| `opt-level = 3` everywhere | 46.9 MB | 136 MB | not measured |
| `"s"`, and 3 for drawing, pictures, database, hashing | 36.7 MB | see PROGRESS.md | 0.64 s |

`panic` stays at its default, "unwind": a crash in one background task then ends that task, not the app and its downloads.

## 20. Packages

No AppImage: it would carry libmpv with several hundred libraries, and graphics drivers still come from the system. The
programs lie in `/usr/lib/quicktube-desktop` with a link in `/usr/bin`. The Windows installer is made with NSIS on Linux.
ffprobe isn't shipped; the app reads what it needs from ffmpeg. A package needs at least the C library it was built with,
so the CI builds on Debian 12; one built on Fedora 44 runs only on equally new systems. Releases are tagged `vX.Y.Z`
in this repository; the earlier app's are in another one.

## 21. Name, releases and reports

The app is QuickTube Desktop; its data folder is still called `QuickTube-rs`, so nobody loses settings or downloads. Every
push to `main` that changes more than texts makes a release (docs/RELEASING.md). There is no Crashlytics or Analytics
library for desktop programs, so counts and the place of a crash go to Google Analytics' Measurement Protocol, and only
when a build has both values (`QT_GA_ID`, `QT_GA_KEY`).

## 22. Smooth video on every computer

- mpv reports a property only when it changes, and a new video with the size of the last one brings no report. So all
  facts are asked for when a file is open, its picture is set up, and playing begins; events before that belong to the
  video before and are ignored.
- While another quality opens, the last picture stays.
- `smooth.rs` counts pictures left out and waits for the network each second. A slow computer first loses filters nobody
  sees, then gets a lower automatic quality, remembered for a week; a slow network lowers it until the app is closed.
  A quality chosen by hand is never changed, only a lower one offered. "Automatic" forgets all of it.
- Scaling is plain (`bicubic_fast`), and the window's display is handed to mpv, so decoded pictures stay on the graphics
  chip.
- Built-in browser on Linux: GStreamer's VP9 and AV1 decoders on the graphics chip stop at the first picture inside
  WebKitGTK (measured with VP9 on AMD), so they are switched off, and pages are told to prefer H.264.

## 23. 1080p, no breaks, and a window for the video alone (27 Dec 2026)
- **Quality:** videos play and download in 1080p until another one is chosen; that choice is kept in the settings
  (`play_height`, `default_quality`). A video without it gives the nearest lower one. There is no "Automatic" and no
  "Recommended" any more. Replaces what decision "smooth video" said about both.
- **Not smooth:** a lower quality now counts for that video only, and is offered as the choice for all. First come two steps
  that need no other stream. A program starting beside it (measured with a load of 20 on 12 threads) used to make the
  app open the stream anew up to three times, each about a second without sound: that was the "skipping".
- **Changing the picture** adds the new stream beside the old one (`video-add`), so the sound never stops. mpv's `mc` is
  raised for three seconds, else the picture runs up to a second beside the sound and needs five to come back.
- **SponsorBlock is off** until asked for: jumps nobody expects look like a fault.
- **Small window:** a second Slint window (`mini.rs`, `mini.slint`). mpv draws into one window at a time; the one that has the
  picture frees its renderer in its own frame, then the other makes one. The app's window stays usable. On KDE with Wayland a
  small KWin script keeps it above the others and fetches the app's window back; other Wayland desktops get a hint instead.

## 24. The Vulkan loader comes with the Windows app (28 Dec 2026)
- `libmpv-2.dll` is linked to `vulkan-1.dll`. Graphics drivers bring that file, Windows doesn't; without it the player library
  fails with error 126 and no video plays. Tried on a Windows machine with the file taken away, then given back.
- The release test had passed because GitHub's machines have it. The test now takes it away and runs
  `quicktube-desktop.exe --check`, which starts the player and ffmpeg.
- "Missing" and "doesn't load" are told apart, the reason is shown, and **Repair** fetches the whole installer.
- Suggestions and comments load without a player too. `QT_NO_PLAYER=1` tries that in a debug build.

## 25. Player library and ffmpeg are built here (28 Dec 2026)
- **Why:** ready-made builds each carry the whole of FFmpeg with every encoder. `packaging/media/build.sh` builds both from
  pinned sources, and both use the same FFmpeg libraries, so the codecs are there once.
- **What is in it:** every decoder, demuxer and protocol FFmpeg has itself, dav1d for AV1, DASH through libxml2, hardware
  decoding (Direct3D 11, DXVA2, NVIDIA; VideoToolbox), system TLS (Schannel, Secure Transport: TLS 1.2). Of encoders,
  muxers and filters only what the app uses, plus a few plain ones. x264 stays (8 bit): the slide show asks for it, and
  Windows N and Server have no encoder of their own. Something new the app wants from ffmpeg has to be added there, and to
  `packaging/media/check.py`.
- **Not taken:** shinchiro's and zhongfly's current builds of libmpv are as big as the one before (32-34 MB packed for the
  library alone); media-kit's small one for Windows is from 2023; FFmpeg's shared builds by BtbN need 94 MB zipped.
- **Nothing foreign:** the Windows build fails when a file needs a DLL that is not on a list of those every Windows 10
  has. So `vulkan-1.dll` (decision 24) is neither needed nor shipped any more; the install test still takes it away.
- `ffmpeg.exe` now lies beside the app instead of in `tools`, where it would not find the shared libraries.
- **Tested in every build:** `check.py` does each kind of work the app gives ffmpeg and plays H.264, HEVC, VP9 and AV1 with AAC and
  Opus to the end, drawn through OpenGL; the app's own tests of downloads and playing use the same files.
