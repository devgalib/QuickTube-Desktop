#!/usr/bin/env python3
"""notices.py TARGET… > THIRD-PARTY.txt: the licence texts of every crate built into the programs for these systems.

Reads the sources cargo has already fetched. Equal texts are printed once, with the crates they belong to."""
import json
import pathlib
import re
import subprocess
import sys

args = ["cargo", "metadata", "--format-version=1", "--locked"]
for t in sys.argv[1:]:
    args += ["--filter-platform", t]
meta = json.loads(subprocess.run(args, check=True, capture_output=True, text=True).stdout)
own = set(meta["workspace_members"])
tree = ["cargo", "tree", "--workspace", "--locked", "--edges=normal", "--prefix=none", "--format={p}"]
for t in sys.argv[1:]:
    tree += ["--target", t]
# "name v1.2.3 (from somewhere)"
used = {tuple(l.split()[:2]) for l in subprocess.run(tree, check=True, capture_output=True, text=True).stdout.splitlines() if l}
texts, bare = {}, []
for p in sorted((p for p in meta["packages"] if p["id"] not in own and (p["name"], "v" + p["version"]) in used), key=lambda p: (p["name"], p["version"])):
    name = f'{p["name"]} {p["version"]}'
    root = pathlib.Path(p["manifest_path"]).parent
    files = [f for f in sorted(root.iterdir()) if f.is_file() and re.match(r"(?i)(un)?licen[cs]e|copying|notice|copyright", f.name)]
    if p.get("license_file"):
        files.append((root / p["license_file"]).resolve())
    found = False
    for f in dict.fromkeys(files):
        if not f.is_file():
            continue
        text = f.read_text("utf-8", "replace").strip()
        key = re.sub(r"\s+", " ", text)
        if len(key) > 40:
            texts.setdefault(key, (text, []))[1].append(name)
            found = True
    if not found:
        bare.append(f'{name}: {p.get("license") or "see " + (p.get("repository") or "crates.io")}')
print("QuickTube Desktop is built from the free software below.\n")
for text, names in texts.values():
    print("=" * 100, "\n" + ", ".join(dict.fromkeys(names)), "\n" + "=" * 100 + f"\n{text}\n")
print("=" * 100, "\nThese name their licence but bring no text of their own:\n" + "=" * 100)
print("\n".join(bare))
