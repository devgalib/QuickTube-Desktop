# Progress

State words: `todo`, `built` (code exists), `verified` (seen working, with evidence).
Read this first in a new session, then carry on at **Next**.

## Phases

| # | Phase | State |
|---|---|---|
| 0 | Prototypes, working docs | verified |
| 1 | Models, common, store, net, CLI | verified |
| 2 | Link resolving | verified, 15 live sites (tests/live.rs) |
| 3 | Download engine | verified: kill and resume with only the missing pieces, full disk, expired links, every format through ffprobe (crates/qt-download/tests) |
| 4 | App shell | verified: all pages at 360×640, 800×600, 1280×820, 1920×1080 and 3840×2160, dark and light |
| 5 | Main pages | verified: find → watch → download → play offline, by mouse and by keyboard only |
| 6 | Full player, music, history | verified |
| 7 | Bulk, vault, bins, backup, settings, Bengali | verified; Bengali complete, not yet read by a native speaker |
| 8 | Browser helper (media library and photo tools dropped by the user) | verified |
| 9 | Performance, accessibility, states | verified, see Measurements |
| 10 | Packages, clean install, second pass | todo |

## Next

Nothing open on Linux. A real Windows, macOS, a first CI run and signing need the user.

## Measurements

Release build on the development computer (Fedora 44, 12 cores, 13 GB, Wayland), 2026-12-27.

| | Old app | Target | QuickTube RS |
|---|---|---|---|
| Installer (rpm / deb) | 84 / 74 MB | ≤ 20 MB | 12.5 / 12.5 MB, `.tar.gz` 18.9 MB |
| Installed | 174 MB | ≤ 45 MB | 41.8 MB, with the browser |
| Memory at home (RSS / PSS) | ~640 MB | ≤ 150 MB | 106 / 67 MB |
| Memory playing 1080p60 | not measured | ≤ 300 MB | 218 / 163 MB |
| Start to the first picture of the window | not measured | ≤ 0.7 s | 0.63–0.67 s (six starts); 0.8–1.2 s when the computer is busy or at the first start |
| Idle processor use | not measured | ~0 % | 0 % |
| Playing 1080p60 | not measured | no dropped frames | 603 window frames in 10 s, longest gap 17 ms, none dropped while playing (9 while the video opened), ~22 % of one core |
| Scrolling | not measured | 60 fps | 465 cards: 240 of 240 frames, longest gap 29 ms with a second copy of the app running; 285 cards: longest gap 18 ms |
| An hour of use | not measured | no growth | 195 MB on average at first, 221 MB at the end; nothing piles up at rest, see below |

A 4K video takes about 500 MB while it plays and gives it back afterwards.

Memory over time (2026-12-27, own memory with swapped memory counted):

- 55 minutes of constant use (4K and 1080p videos, scrolling, YouTube, downloads): five-minute averages 195, 210, 213, 216,
  193, 212, 217, 219, 226, 221 MB, highest 278 MB; about +0.5 MB a minute. The last video was still open in the small player.
- To see whether that is kept: the same things in blocks, and after each block the player stopped and ten seconds of rest at
  home. Songs 61, 62, 62, 62 MB; videos 99, 96, 97, 91; online video and YouTube pages 69, 81, 83; everything mixed 85, 89,
  90; downloads 45, 46, 48, 49 (seven more finished downloads in each block). Threads and open files stay the same.
- So it levels off; only the list of downloads grows, by about 0.15 MB for each. Not measured: more than an hour.

Survival (release build, 2026-12-27): a 40 MB download was killed with SIGKILL at 34.7 MB, went on from there after the
restart, lost its server for 7 s, and finished; picture and sound are identical to the original (MD5).

Packages (final build, 2026-12-27): the `.rpm` in a clean Fedora 44 and the `.deb` in a clean Debian sid container:
installed, started, two pages looked at, removed without leftovers in the program folders. No video was played there.

Windows (2026-12-27): app and browser compile and link for `x86_64-pc-windows-gnu` (debug build); under Wine only
`quicktube-rs.exe --version` was run. Nothing was run on a real Windows, and the installer was not built with real programs.

A clean checkout passes `scripts/check.sh` (179 tests). No file of the reference project, the old app or its data changed
since the first commit.

## Live sites, 2026-12-27

All 15 gave real bytes (`crates/qt-extract/tests/live.rs`): YouTube (two videos), TikTok, Facebook, Instagram reel, X,
Reddit, Vimeo, Dailymotion, Bilibili, Twitch, SoundCloud, Bandcamp, media.ccc.de, Pinterest. Also YouTube's search, channel,
playlist, music, suggestions, comments. Refused without an account: Instagram photos and profiles, Reddit galleries.
YouTube refused some video addresses for a moment after many test requests; the app then took another way.

## Features (section 5 of the brief)

### 5.1 Home and links
- `verified` Paste a link or type a search in one field. Links from the clipboard are offered, not opened by themselves. — *typed, pasted and clicked in the running app; the clipboard offer is a bar on the home page*
- `verified` YouTube videos, channels and playlists open inside the app. Links to one post/video on other sites open the download window. A site's plain home page opens in the web browser with a hint to copy a video's link. — *each kind of link opened from the search field*
- `verified` Shortcuts to all tools; optional "Recommended" row (off by default); "Our games" row and page. — *Tools page and home tiles looked at; games open their page on the web*
- `verified` "How to" help pages per platform. — *help page looked at, every platform's text*
- `verified` Sites list: built-in ones plus the user's own (add, remove, reorder). — *added an own site, saw its error for a wrong address (2026-12-27); moving and removing is in its menu*

### 5.2 Search and YouTube
- `verified` Suggestions while typing, search history (delete one / all). — *typed with live answers; history deleted one by one and whole*
- `verified` Filters: All, Videos, Shorts, Playlists, Channels, Music. Endless scrolling. — *every filter opened; paged past the first answer*
- `verified` YouTube feed with topics: For you, Subscriptions, Music, Gaming, News, Sports, Learning, Comedy, Tech, Movies, Food, Travel, Cars. — *topics opened live*
- `verified` **For you** is made on the computer from watch history, no account: see `core/data/K/core/data/ForYouFeed.kt`. — *ported tests, and the page filled from test history*
- `verified` Cards: thumbnail, length, LIVE, views, age, channel, red "watched" bar, quick download button. — *looked at in every list, small and large*
- `verified` Content region: automatic or chosen. — *changed in settings, home feed follows*

### 5.3 Video page
- `verified` Player, title, views, date, likes, channel with subscriber count, Subscribe, Download, Watch later, Save to playlist, Share (copy link), Listen as audio. — *live video pages, each button used*
- `verified` Description with working links and clickable times; chapters; comments with replies; related videos. — *links work; replies and "More replies" opened (2026-12-27)*
- `verified` Autoplay next with countdown (on by default); playlist queue with "3 / 12". — *watched it count down and go on; queue shows its place*
- `verified` Quality menu (Auto ≈ 1080p on desktop), speed, captions, audio language, sleep timer. — *each menu used; sleep timer "at the end" stopped before the next file (2026-12-27)*
- `verified` **SponsorBlock**: skip sponsor/intro/etc. using the private 4-character hash lookup (`Chapters.kt`). — *segments skipped in a live video; only the first four characters of the hash are sent (unit test)*
- `verified` The page appears at once with the clicked card's title and picture while the rest loads. — *seen with a slow network*

### 5.4 Channels, playlists, subscriptions
- `verified` Channel: Home shelves, Videos, Shorts, Live, Playlists, Releases, About. — *every tab opened live*
- `verified` Playlist: play all, shuffle, download all, pick several. — *43 videos, "1 / 43" (2026-12-27)*
- `verified` Subscriptions without an account: combined newest-first feed, channel list, notifications for new videos. — *feed and channel list live; the notice for a new video was not seen live, because no channel posted while testing*
- `verified` Local playlists for videos and for music: create, rename, reorder, delete, import a YouTube / YouTube Music / SoundCloud playlist, share as links, download all. — *imported a 43-video YouTube playlist (2026-12-27); created, renamed, sorted and shared earlier*
- `verified` Watch later. Watch history grouped by day, with progress, remove one / clear all. — *used by mouse and keyboard; days with progress*

### 5.5 Music
- `verified` Moods: For you, Relax, Energize, Workout, Romance, Sad, Party, Focus, Bollywood, Bangla. — *opened live*
- `verified` Shelves: speed dial, quick picks, songs, artists, playlists, your playlists (`feature/home/K/feature/home/MusicHome.kt`). — *opened live*
- `verified` Music player with large cover, cover-coloured background, queue (reorder, remove, play next), shuffle, repeat. — *looked at small and large; queue sorted by dragging*
- `verified` Look up a song's stream only when it is about to play. Media keys and the system's media panel work. — *seen in the log; MPRIS checked over D-Bus (play, pause, next, metadata)*

### 5.6 Download window
- `verified` Title, picture, length, then a short list (two audio, three video) and "All formats". — *looked at for YouTube, TikTok, Instagram, SoundCloud links*
- `verified` Video: every height; H.264 first, then VP9, then AV1. Vertical videos are named by their short side. — *unit tests for the order and vertical names; list looked at*
- `verified` Audio: M4A, Opus, MP3 128/192/320, AAC, FLAC, WAV, with size estimates (`AudioFormats.kt`). — *every format made and checked with ffprobe (crates/qt-download/tests/media.rs)*
- `verified` Default format setting: Recommended (≈720p), 144p … 2160p, Best, Audio, MP3. A missing height picks the next higher one, else the nearest lower. — *unit tests from the old app; changed in settings*
- `verified` **Cut**: download only a part, with a range slider and typed times. — *made in the app and by tests; length checked with ffprobe*
- `verified` **Download later**: in an hour, tonight at 1:00, at a chosen time. — *"In an hour" shows "Starts at 01:22"; with its time come, it started by itself at the next start (2026-12-27)*
- `verified` Extra options (setting): audio languages (several in one file), subtitles inside the video, thumbnail. — *two languages, captions and thumbnail in one file, checked with ffprobe (crates/qt-download/tests/media.rs)*
- `verified` Photo posts and carousels: tick the photos/videos wanted; photo posts with music can become a video. — *an Instagram post with three videos: two ticked, two saved (2026-12-27); photo lists and photo video by tests with real pages. Instagram shows photos only to signed-in people*
- `verified` "Already downloaded: download again?" with the existing file. — *seen with "Me at the zoo"*
- `verified` Clear messages for removed/private, live and DRM videos. "Technical details" shows what was tried. — *unit tests and live links*

### 5.7 Downloads library
- `verified` All / Videos / Music / Downloading / Failed, search, sort. Progress, speed, time left, size. — *every tab, search and sort used*
- `verified` Pause, resume, retry, cancel, pause all, resume all; play, open with the system player, show in folder, open the source page, delete to recycle bin. — *used while downloading*
- `verified` Finds existing files in the download folder. Files deleted outside the app move to "Deleted downloads". — *a file copied into the folder appeared at the top by itself (2026-12-27)*
- `verified` **Recycle bin**: 30 days, restore, delete for good. **Deleted downloads**: "Download again" gets fresh links. — *deleted, restored and downloaded again*
- `verified` **Vault**: files hidden behind a PIN, moved to private app storage. Store the PIN only as a salted, slow hash (Argon2id). State honestly in the UI that this hides files, unless you also encrypt them. — *PIN set, files moved in and out, wrong PIN; Argon2id; the page says the files are hidden, not encrypted*

### 5.8 Bulk and profile download
- `verified` Bulk: paste hundreds of links or open a `.txt`; name, one quality (Music, 360p, 720p, 1080p, Best), own folder; count per site; per-link status; filter; retry failed; skip already downloaded; continues after a restart. — *three links with one bad and one protected: 1 done, 2 failed with reasons; goes on after a restart (engine test)*
- `verified` Profile: all videos of a TikTok, Instagram or Facebook profile, listed with pictures, choose, download into one folder. — *TikTok live. Instagram and Facebook show profiles only to signed-in people: the page says so (2026-12-27)*

### 5.9 Player (downloaded files and online)
- `verified` Play/pause, previous/next, seek bar with buffered part and chapters, volume 0–150 %, mute, speed 0.25–4×, full screen. — *used by mouse and keyboard*
- `verified` Hold for fast speed (default 2×), seek step setting (default 10 s), resume from the last position per file or video (start at the key frame just before it, so it opens at once). — *held the button: 2×, let go: 1× (2026-12-27); files go on where they stopped*
- `verified` Captions: inside the file, beside it (`.srt`, `.vtt`), online tracks, or opened by hand. Style: size, colour, bold, outline, background none/box/gradient, opacity, position, with live preview. — *a `.srt` beside the file shows (2026-12-27); inside, online and opened by hand earlier; preview looked at*
- `verified` Aspect: fit, stretch, crop; zoom and pan; rotate; audio only; extract audio. — *stretch, crop, zoom 2×, drag, turn, listen only and "Save the sound" used, playing and paused (2026-12-27)*
- `verified` Equalizer, sleep timer (15/30/45/60/own/end of video), when a video ends: next / stop / repeat / random. — *presets reach mpv's filter (crates/qt-player/tests/play.rs), not judged by ear; sleep timer and repeat seen in the app (2026-12-27)*
- `verified` Folder strip: the other videos beside it, instant switching. — *clicked through the folder*
- `verified` Mini player inside the app, and a small **always-on-top window** as the computer's picture-in-picture. — *both used. On Wayland a window can't put itself on top: KDE and GNOME offer it in the window's menu*
- `verified` File details; a friendly message for files that can't be played. — *looked at; a broken file shows the message*

### 5.10 Media on this computer (the phone's Gallery)
- `dropped` by the user on 2026-12-27: "it is for computer and computer defaultly have these things". That is the photo
  and media library, the photo viewer, the photo editor and the collage maker. The player for online videos and
  downloads stays, and a file from the computer still plays when it is dropped on the window or given on the command line.

### 5.11 In-app browser with video detection
- `verified` Build it as a **separate small program** (`quicktube-browser`) with the system's own web view (`wry`: WebView2 on Windows, WebKitGTK on Linux). It starts only when the user opens it, so the main app stays light. — *4.9 MB; opened from the app, 2026-12-27*
- `verified` Features: address bar, tabs or back/forward, bookmarks, history, media detection, "Download" and "Download all on this page", sign-in windows, shared cookies for that site's downloads. See `feature/browser/`. — *page → "Download" in the browser → the download window of the app, end to end (2026-12-27); tabs, bookmarks, history, sign-in window and "Download all" on test pages, YouTube, Vimeo and Dailymotion. No real account was used to sign in*
- `verified` If the system web view is missing, explain it and keep every other feature working. — *without the program: a sentence and "Open in your browser" (2026-12-27); without the library: exit 127 is told as such (crates/qt-browser/bridge)*

### 5.12 Settings, tools and system
- `verified` Appearance: System/Light/Dark, seven accents (Mint, Ocean, Violet, Sunset, Rose, Lime, Gold), pure black. — *all accents, both themes and pure black looked at*
- `verified` Downloads: folder, simultaneous downloads 1–8 (default 4), speed limit, default format, extra options, captions. — *each changed and seen working*
- `verified` Player: everything in 5.9 plus history on/off, clear history, resume, autoplay, SponsorBlock, background play. — *each changed and seen working*
- `verified` Notifications, content region, language (English and Bengali interface; all text in language files from day one). — *notices seen on D-Bus; 1002 texts in Bengali, checked by scripts/words.py; no native speaker has read them*
- `verified` Storage: cache, temporary files, large files. Backup to a file and restore; accept the phone app's backup (`core/data/K/core/data/Backup.kt`). — *backup written with mode 0600, restore asks first with its contents (2026-12-27); a phone backup is accepted by a unit test only*
- `verified` Tools: state and update of yt-dlp, ffmpeg, player library, JavaScript runtime. About, licences, feedback, app data folder. — *from an empty data folder yt-dlp was fetched, checked and shown with its version (2026-12-27)*
- `verified` Check for updates on GitHub releases: tell the user and open the page; don't replace system packages yourself. — *tested against made-up answers; nothing is published yet*

### 5.13 Phone-only features
- `verified` Wheel and keys for volume and seek; small on-top window; clipboard offer, dropped links, command line, `quicktube://`; desktop notifications — *used; a second start handed its `quicktube://` link over and ended (2026-12-27). Dropping a link with a real mouse was not seen: it runs the same code as pasting*
- `dropped` WhatsApp statuses: they were part of the media library
- Left out: see `DECISIONS.md`

## Smooth playing, measured on 2026-12-27

1080p at 60 pictures a second; private session, 5 seconds after the start. "Weak" is two processor cores without a graphics
chip, which also carry the desktop.

| Case | Before | After |
|---|---|---|
| AMD Vega, Wayland, 60 and 75 Hz | 60 a second, longest gap 18 ms | the same, decoded pictures stay on the chip |
| X11; decoding on 4 cores | not measured | 60 a second |
| 4K, full screen, online | not measured | 60 a second, longest gap 17 ms |
| Weak | 10 a second | 33 to 37 a second |
| 130 KB a second (YouTube) | not measured | 480p after 20 s, then without a stop |
| No network for 34 s | not measured | goes on by itself from the same second |
| Quality changed to one of the same size | sound with a still thumbnail | picture back after about half a second |
| VP9 in the built-in browser | stops at the first picture | 60 a second |
