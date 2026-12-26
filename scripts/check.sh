#!/usr/bin/env bash
# Everything that must be green before a commit. Stops at the first failure.
# The test programs don't depend on each other, so four of them run at a time.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/dev-env.sh
# EXCEPT="--exclude qt-browser" leaves a crate out while someone else is writing it.
read -ra some <<< "${EXCEPT:-}"
[ -n "${EXCEPT:-}" ] || cargo fmt --check
python3 scripts/words.py --check
cargo clippy -q -j "${JOBS:-8}" --workspace "${some[@]}" --all-targets -- -D warnings
logs=.dev/tests; rm -rf "$logs"; mkdir -p "$logs"
cargo test -q -j "${JOBS:-8}" --workspace "${some[@]}" --no-run --message-format=json 2> "$logs/build" |
  python3 -I -c '
import json,sys,os
for l in sys.stdin:
    m = json.loads(l) if l.startswith("{") else {}
    if m.get("executable") and m.get("profile", {}).get("test"):
        print(os.path.dirname(m["manifest_path"]), m["executable"])
' > "$logs/list"
[ -s "$logs/list" ] || { cat "$logs/build"; exit 1; }
one() { cd "$1"; if "$2" -q > "$3/$(basename "$2").log" 2>&1; then :; else echo "FAILED $(basename "$2")"; tail -40 "$3/$(basename "$2").log"; exit 1; fi; }
export -f one
xargs -P 4 -L 1 bash -c 'one "$0" "$1" "'"$PWD/$logs"'"' < "$logs/list"
cargo test -q -j 4 --workspace "${some[@]}" --doc > "$logs/doc" 2>&1 || { cat "$logs/doc"; exit 1; }
echo "ALL GREEN: $(cat "$logs"/*.log | grep -oE '[0-9]+ passed' | awk '{s+=$1} END {print s}') tests"
