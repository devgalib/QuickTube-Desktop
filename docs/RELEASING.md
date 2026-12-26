# Releasing

**Push to `main`, and GitHub does the rest.** `.github/workflows/build.yml` checks the code, builds the packages for Windows,
macOS and Linux, installs and starts them where it can, and publishes a release. If one step fails, nothing is published and
the previous version stays the newest. A push that only changes texts (`*.md`, `docs/`) doesn't make a release. To make one
by hand: *Actions → Build and release → Run workflow*.

```bash
git push origin main
```

## Version numbers

`2.0.37` = `<major>.<minor>` from `Cargo.toml` and the number of GitHub's run. The last part always grows, sometimes by more
than one, because pull requests count too. For a bigger step change the first two parts in `Cargo.toml` (`2.0.0` → `2.1.0`).

## Download links

The files have the same names in every release, so these links never change and always give the newest version. A website
can use them as they are:

| System | Lasting link |
|---|---|
| Windows installer | `https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Windows-x64-Setup.exe` |
| Windows, small installer | `https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Windows-x64-Setup-Small.exe` |
| Windows, portable | `https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Windows-x64-Portable.zip` |
| macOS, Apple silicon | `https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-macOS-arm64.dmg` |
| macOS, Intel | `https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-macOS-x64.dmg` |
| Debian, Ubuntu | `https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Linux-x64.deb` |
| Fedora, openSUSE | `https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Linux-x64.rpm` |
| Other Linux | `https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Linux-x64.tar.gz` |
| Linux on ARM | the three above with `arm64` instead of `x64` |
| Checksums | `https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/SHA256SUMS.txt` |
| Version, date, sizes | `https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/latest.json` |

The version isn't in the file's name but in the release, in the app and in `latest.json`. For one certain version put
`download/v2.0.37/` in place of `latest/download/`.

To show the version on a website, ask GitHub's API: browsers may read it from any page, but not `latest.json`, which is
for servers and scripts.

```html
<a href="https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Windows-x64-Setup.exe">Download for Windows</a>
<span id="version"></span>
<script>
  fetch("https://api.github.com/repos/devgalib/QuickTube-Desktop/releases/latest")
    .then(r => r.json())
    .then(r => { document.getElementById("version").textContent = r.tag_name; });
</script>
```

The list of names is in `scripts/collect-release.py`. Don't rename them: links on the web would break.

## Settings of the repository

| Name | Kind | What for |
|---|---|---|
| `QT_GA_ID` | variable | The Google Analytics stream ("G-…") that gets the usage counts |
| `QT_GA_KEY` | secret | The stream's Measurement Protocol API secret |

Both are optional: without them the app reports nothing and has no switch for it. The key only allows sending counts, not
reading any; it is inside the published programs, so it isn't in the source but can't be a real secret either.

The files are signed by GitHub (build provenance), not with a Windows or Apple certificate, which cost money. Pull requests
never see the secret and can't publish.
