# Contributing

Thank you for helping! Problems with the phone app belong to [QuickTube for Android](https://github.com/devgalib/QuickTube).

- Be kind. One topic for each pull request, small ones are read sooner.
- Nothing that gets around DRM, and no links to pirated, adult or illegal content.
- [README.md](README.md#build) says what you need to build; [AGENTS.md](AGENTS.md) has the working rules of the code.

1. Fork the repository and make a branch from `main`.
2. Change it, with tests where it makes sense: everything that reads a page or an answer has some.
3. Run every check. It uses folders of its own, not your real downloads:

```bash
scripts/check.sh
```

4. Open a pull request. GitHub builds it for all systems; nothing is published from it.

New words in the interface need a Bengali translation in `crates/qt-ui/lang/bn`; `python3 scripts/words.py` lists missing ones.
By contributing you agree that your work is under the GPL-3.0-or-later.
