# Source this before running or testing: keeps every development run away from the user's real files.
_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export XDG_DATA_HOME="$_root/.dev/data" XDG_CACHE_HOME="$_root/.dev/cache" XDG_CONFIG_HOME="$_root/.dev/config"
# Development builds ask YouTube only once for each page.
export QT_REPLAY="$_root/.dev/replay"
export QT_DOWNLOAD_DIR="$_root/.dev/downloads"
export PATH="$HOME/.cargo/bin:$_root/.dev/sysroot/usr/bin:$PATH"
export LD_LIBRARY_PATH="$_root/.dev/sysroot/usr/lib64${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
mkdir -p "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_CONFIG_HOME" "$QT_DOWNLOAD_DIR"
