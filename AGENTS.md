# Working rules

Read this file, `docs/PROGRESS.md`, `docs/DECISIONS.md` at the start of every session, then carry on.

## Never
- Change the Android project from here, or open its key files.
- Touch `~/.local/share/QuickTube`, `~/Downloads/QuickTube` or `/opt/quicktube`.
- Use `sudo`, commit secrets, circumvent DRM. Usage counts only as described in `PRIVACY.md`.
- Rename the release files (`scripts/collect-release.py`): websites link to them.
- Push without being asked: every push to `main` publishes a release (`docs/RELEASING.md`).
- Log full URLs, titles, file names or cookies.
- `todo!()`, placeholders, fake data, dead buttons.

## Always
- `source scripts/dev-env.sh` before running or testing: separate XDG folders and `QT_DOWNLOAD_DIR`.
- `cargo ... -j 4` or less (13 GB RAM, little disk). Clean only this project's build output.
- Done = built, run in the real app, used, looked at. Record evidence in `docs/PROGRESS.md`.
- Before a commit: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- Commit locally after each working step; `main` always builds.
- Record choices and measurements in `docs/DECISIONS.md`.

## Architecture
- Workspace crates under `crates/`; UI -> state -> services. Services do not know the UI.
- One tokio runtime. Nothing blocks the UI thread. Page loads are cancelled when the page is left.
- Typed errors in libraries, one short sentence for the user, details in the log. No `unwrap()` on outside data.
- `unsafe` only in the player binding, each with a soundness comment.
- Parsers are pure `&str -> data` functions with fixture tests.
- ffmpeg/yt-dlp get argument lists, never a shell; `--` before links.
