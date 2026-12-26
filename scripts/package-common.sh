# Sourced by the other package scripts.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
export LC_ALL=C.UTF-8
umask 022
version="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "no usable version in Cargo.toml: '$version'" >&2; exit 1; }
# Packages made twice from the same commit are the same.
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || date +%s)}"
# GNU first, then the one macOS has.
day="$(date -u -d "@$SOURCE_DATE_EPOCH" +%F 2>/dev/null || date -u -r "$SOURCE_DATE_EPOCH" +%F)"
dist="${DIST:-dist}"
mkdir -p "$dist"
need() { for t in "$@"; do command -v "$t" > /dev/null || { echo "missing tool: $t" >&2; exit 1; }; done; }
# licences_into FOLDER TARGET: our licence, the crates' and the font's.
licences_into() {
  mkdir -p "$1"
  cp LICENSE "$1/LICENSE.txt"
  cp packaging/licences/OFL-1.1.txt "$1/"
  # An already collected list may be given, e.g. when this computer has no cargo.
  if [ -n "${NOTICES:-}" ]; then cp "$NOTICES" "$1/THIRD-PARTY.txt"; else python3 packaging/notices.py "$2" > "$1/THIRD-PARTY.txt"; fi
}
