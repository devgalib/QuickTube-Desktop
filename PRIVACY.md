# Privacy

QuickTube Desktop has no accounts and no servers of its own. Your downloads, history, playlists, vault and settings stay on
your computer.

## What the official releases send

The packages on the [Releases page](https://github.com/devgalib/QuickTube-Desktop/releases) can send anonymous counts to
Google Analytics:

- that the app was started or is still open, its version, language, and the kind of system (for example "Linux, x86_64")
- which page of the app was opened, for example "downloads" or "settings"
- that a download finished or failed: video, sound or other, one of a few fixed reasons, and the site only if it is one of
  about twenty well-known ones (for example "youtube.com"); every other site is counted as "other"
- after a crash: the place in the program's source code where it happened, or only that the app ended without being closed

They carry a random number made for this installation. It isn't connected to you or your computer's hardware; delete the file
`usage-id` in the app's data folder for a new one. As with every connection, Google sees your IP address. The data isn't used
for advertising.

**Never sent:** links, video titles, searches, file names, the names of less known sites, anything you type, error messages.

**Switch it off** on the first page of the app or in *Settings → About → Anonymous usage and crash reports*. Nothing is sent
before you press *Start* on the first page. Programs built from source send nothing at all.

The code is in [crates/qt-app/src/usage.rs](crates/qt-app/src/usage.rs).

## Other connections

The app talks directly to the sites you use, to `sponsor.ajay.app` if SponsorBlock is on, and to GitHub to look for new
versions (you can switch that off) and to fetch yt-dlp.
