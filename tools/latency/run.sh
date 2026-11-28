#!/bin/sh
# How fast a freedj deck answers inside Overdeck (docs/plans/11-real-deck-tests.md,
# test 1 step 1): PLAY, pause, a paused scrub, and a pitch move while playing,
# each measured from the frame the deck took the control to the change in its output.
#   tools/latency/run.sh [block] [out-dir]       (OPENDECK_STRETCH=wsola|bungee to compare)
set -e
here=$(cd "$(dirname "$0")" && pwd); root=$here/../..
block=${1:-256}; out=${2:-$(mktemp -d)}
mkdir -p "$out"
python3 "$here/clicks.py" "$out/clicks.wav"
sed -e "s|CLICKS|$out/clicks.wav|" -e "s/^block = .*/block = $block/" "$here/lat.toml" > "$out/lat.toml"
"$root/target/release/overdeck" render "$out/lat.toml" --seconds 17 --out "$out" >/dev/null 2>&1
python3 "$here/analyse.py" "$out"
