#!/usr/bin/env python3
"""set-version.py NUMBER: writes <major>.<minor>.NUMBER into Cargo.toml and Cargo.lock and prints it.

The first two parts are the ones in Cargo.toml: change them there for a bigger step. GitHub gives the number."""
import pathlib, re, sys

root = pathlib.Path(__file__).resolve().parent.parent
number = int(sys.argv[1])
toml = root / "Cargo.toml"
text = toml.read_text()
m = re.search(r'(\[workspace\.package\][^\[]*?\nversion = ")(\d+)\.(\d+)\.\d+"', text)
if not m:
    sys.exit("no version in Cargo.toml")
version = f"{m[2]}.{m[3]}.{number}"
toml.write_text(text[: m.start()] + f'{m[1]}{version}"' + text[m.end() :])
# Only the project's own crates have neither a source nor a checksum.
lock = root / "Cargo.lock"
blocks = lock.read_text().split("[[package]]\n")
own = [b if "\nsource = " in b or not b.startswith('name = "qt-') else re.sub(r'(?m)^version = ".*"', f'version = "{version}"', b, count=1) for b in blocks]
lock.write_text("[[package]]\n".join(own))
print(version)
