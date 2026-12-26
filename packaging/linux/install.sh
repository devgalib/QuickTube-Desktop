#!/usr/bin/env bash
# Adds QuickTube Desktop to your applications menu and opens quicktube:// links with it. Only for you, no administrator
# rights. The program stays in this folder. "./install.sh --remove" takes the menu entry away again.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
share="${XDG_DATA_HOME:-$HOME/.local/share}"
entry="$share/applications/quicktube-desktop.desktop"
if [ "${1:-}" = "--remove" ]; then
  rm -f "$entry" "$share/applications/com.edureminder.quicktube.browser.desktop" "$share"/icons/hicolor/*/apps/quicktube-desktop.png
  echo "Removed from the menu. Your downloads and settings are untouched; delete this folder to remove the program."
else
  # A desktop entry has its own quoting rules; an odd folder name must not become a command.
  case "$here" in *[$'\n"`$\\']*) echo "Move this folder somewhere without quotes, \$ or \\ in its path first." >&2; exit 1 ;; esac
  mkdir -p "$share/applications"
  put() { # NAME.desktop PROGRAM
    while IFS= read -r line; do
      case "$line" in Exec=*) printf 'Exec="%s/%s" %%u\n' "${here//%/%%}" "$2" ;; *) printf '%s\n' "$line" ;; esac
    done < "$here/share/applications/$1" > "$share/applications/$1"
  }
  put quicktube-desktop.desktop quicktube-desktop
  put com.edureminder.quicktube.browser.desktop quicktube-browser
  (cd "$here/share/icons" && find hicolor -name '*.png' -exec install -Dm644 {} "$share/icons/{}" \;)
  echo "QuickTube Desktop is in your applications menu now."
fi
if command -v update-desktop-database > /dev/null; then update-desktop-database -q "$share/applications" || true; fi
