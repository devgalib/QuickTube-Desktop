#!/usr/bin/env bash
# Runs a command inside a private, invisible KWin session (GPU, Wayland + Xwayland), away from the real desktop.
#   QT_VSIZE=1920x1080 QT_VSCALE=1 scripts/virtual-session.sh <command…>
set -u
size=${QT_VSIZE:-1920x1080}
run=$(mktemp -d /tmp/qtv.XXXXXX); chmod 700 "$run"
trap 'rm -rf "$run"' EXIT
wrapper="$run/cmd.sh"
{ echo '#!/usr/bin/env bash'; printf 'export LD_LIBRARY_PATH=%q\n' "${LD_LIBRARY_PATH:-}"; printf '%q ' "$@"; echo '2>&9'; echo "echo \$? > $run/code"; } > "$wrapper"; chmod +x "$wrapper"
exec 9>&2
env -u WAYLAND_DISPLAY -u DISPLAY XDG_RUNTIME_DIR="$run" XDG_CONFIG_HOME="$run/config" LD_LIBRARY_PATH= \
  dbus-run-session -- kwin_wayland --virtual --xwayland --no-lockscreen --width "${size%x*}" --height "${size#*x}" \
  --scale "${QT_VSCALE:-1}" --socket qtv --exit-with-session "$wrapper" 2> "$run/kwin.log"
cat "$run/code" 2>/dev/null | grep -qx 0
