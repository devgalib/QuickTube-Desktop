#!/usr/bin/env bash
# The release programs, in target/release (or CARGO_TARGET_DIR), without the names of this computer's folders in them.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$PWD=/src"
cargo build --release --locked -j "${JOBS:-4}" -p qt-app -p qt-browser
