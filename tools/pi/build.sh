#!/usr/bin/env bash
# Cross-compile Overdeck (host, panel, mixer, click) and the freedj plugin for
# a 64-bit Pi, in a container, into target/pi/overdeck-pi.
#   tools/pi/build.sh [path to freedj-3000]     (default: ../freedj-3000)
# freedj is mounted read-only; everything is built under this repo's target/.
set -euo pipefail
cd "$(dirname "$0")/../.."
FREEDJ=$(realpath "${1:-../freedj-3000}")
IMG=overdeck-cross-aarch64
T=aarch64-unknown-linux-gnu
docker build -q -t "$IMG" tools/pi > /dev/null
mkdir -p target/pi ~/.cargo/registry ~/.cargo/git
run() {   # run <source dir> <target dir under target/pi> <command...>
  local src=$1 tgt=$2; shift 2
  mkdir -p "target/pi/$tgt"
  docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -e CARGO_TARGET_DIR=/out \
    -v "$src":/work:ro -v "$PWD/target/pi/$tgt":/out -w /work \
    -v "$HOME/.cargo/registry":/cargo-home/registry -v "$HOME/.cargo/git":/cargo-home/git \
    "$IMG" "$@"
}
run "$PWD" overdeck cargo build --release --locked --workspace --target "$T"
# sdl: the deck draws its screen in software where wgpu cannot (the R36's libmali).
run "$FREEDJ" freedj cargo build --release --locked -p opendeck-plugin --features sdl --target "$T"

out=target/pi/overdeck-pi
rm -rf "$out" && mkdir -p "$out"
o=target/pi/overdeck/$T/release
cp "$o/overdeck" "$o/overdeck-panel" "$o/overdeck-handheld" "$out/"
cp "$o/liboverdeck_mixer.so" "$out/OverdeckMixer.clap"
cp "$o/liboverdeck_click.so" "$out/OverdeckClick.clap"
cp "target/pi/freedj/$T/release/libopendeck_plugin.so" "$out/OpenDeck.clap"
docker run --rm -u "$(id -u):$(id -g)" -v "$PWD/$out":/b "$IMG" sh -c 'aarch64-linux-gnu-strip --strip-unneeded /b/overdeck /b/overdeck-panel /b/overdeck-handheld /b/*.clap'
git -C "$FREEDJ" log -1 --format='freedj %h %s' > "$out/VERSIONS"
git log -1 --format='overdeck %h %s' >> "$out/VERSIONS"
ls -la "$out"
