#!/usr/bin/env python3
"""Writes assets/licences.txt: every crate in the program with its licence. Run after changing dependencies."""
import json, subprocess, pathlib
root = pathlib.Path(__file__).resolve().parent.parent
m = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked"], cwd=root))
pk = {p["id"]: p for p in m["packages"]}
nodes = {n["id"]: n for n in m["resolve"]["nodes"]}
todo = [i for i, p in pk.items() if p["name"] in ("qt-app",)]
seen = set()
while todo:
    i = todo.pop()
    if i in seen: continue
    seen.add(i)
    for d in nodes[i]["deps"]:
        # What only builds or tests the program isn't in it.
        if any(k["kind"] is None for k in d["dep_kinds"]): todo.append(d["pkg"])
rows = sorted({(p["name"], p["version"], p["license"] or "see its page") for p in (pk[i] for i in seen) if p["source"]})
(root / "assets/licences.txt").write_text("".join(f"{n}\t{v}\t{l}\n" for n, v, l in rows))
print(len(rows), "crates")
