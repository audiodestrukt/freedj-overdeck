#!/bin/sh
# Overdeck on a TrimUI handheld (Brick, Smart Pro; stock firmware), from the
# Ports menu: Roms/ports/Overdeck.sh runs this.  The handheld as the mixer
# for the Pro DJ Link players (handheld.toml), its screen and pad
# (overdeck-handheld).  START + SELECT quits.
#
# POSIX sh: stock TrimUI has busybox, no bash.  Each run writes log.txt
# (the one before: log.prev.txt) and diag.txt here.
#
# The build needs a newer glibc than TrimUI's, so it brings its own (lib/):
# every binary's interpreter is /tmp/overdeck-ld.so (copied there at each
# launch) and its RPATH is $ORIGIN/lib.  TrimUI's own SDL (/usr/trimui/lib,
# which has the display driver) and ALSA come first; lib/fallback has the
# build's, for anything missing.

cd "$(dirname "$0")" || exit 1
D="$(pwd)"
[ -f log.txt ] && mv -f log.txt log.prev.txt

# ── Development shell (only when dial-hosts.txt exists) ─────────────────────
# Stock TrimUI runs no SSH server: dial calls each computer in
# dial-hosts.txt with a root shell (freedj-3000 deploy/trimui/README.md).
# OpenDeck's port starts the same one: whichever runs first keeps it.
if [ -f dial-hosts.txt ] && [ -f dial ] && ! { [ -f /tmp/od-dial.pid ] && kill -0 "$(cat /tmp/od-dial.pid)" 2>/dev/null; }; then
  cp dial /tmp/od-dial && chmod +x /tmp/od-dial
  /tmp/od-dial "$D/dial-hosts.txt" "$(cat dial-port 2>/dev/null || echo 4448)" </dev/null >/dev/null 2>&1 &
  echo $! > /tmp/od-dial.pid
fi

# ── Where it runs from: the card if it runs programs, else /tmp ────────────
cp lib/ld-linux-aarch64.so.1 /tmp/overdeck-ld.so && chmod +x /tmp/overdeck-ld.so
BIN="$D"
export LD_LIBRARY_PATH="/usr/trimui/lib:${LD_LIBRARY_PATH:+$LD_LIBRARY_PATH:}/usr/lib:/lib:$BIN/lib/fallback"
chmod +x overdeck overdeck-handheld 2>/dev/null
./overdeck >/dev/null 2>&1    # no command: prints its usage, exits 1; 126/127 if it can't run
if [ $? -ge 126 ]; then
  BIN=/tmp/overdeck-run
  rm -rf "$BIN"; mkdir -p "$BIN"
  cp -r overdeck overdeck-handheld ./*.clap lib "$BIN/" && chmod +x "$BIN/overdeck" "$BIN/overdeck-handheld"
  LD_LIBRARY_PATH="/usr/trimui/lib:${LD_LIBRARY_PATH:+$LD_LIBRARY_PATH:}/usr/lib:/lib:$BIN/lib/fallback"
fi

{
  echo "== $(date) =="
  uname -a
  cat /proc/device-tree/model 2>/dev/null; echo
  (ldd --version 2>&1 || /lib/libc.so.6 2>&1) | head -1
  ls /usr/trimui/lib/libSDL2* 2>/dev/null
  cat /proc/asound/cards 2>/dev/null
  ip -br addr 2>/dev/null || ifconfig 2>/dev/null
  echo "-- running from $BIN"
  "$BIN/overdeck" 2>&1 | head -2
} > diag.txt 2>&1

# ── Settings ────────────────────────────────────────────────────────────────
export HOME="$D" OVERDECK_CONFIG_DIR="$D"
export OVERDECK_FULLSCREEN=1              # 640×480 drawn, scaled to the screen (4:3)
export OPENDECK_RENDERER=sdl OPENDECK_MLOCK=0 OPENDECK_STRETCH=wsola
export OPENDECK_BARE_SCREEN=1             # the decks' screen only: the players and the pad are the controls
export RUST_LOG="${RUST_LOG:-info}"
export OVERDECK_VIEW="${OVERDECK_VIEW:-waves}"   # first view: the players' live waveforms (Y: meters, mixer, decks)
[ -f settings.env ] && sh -n settings.env 2>/dev/null && { set -a; . ./settings.env; set +a; }

# Wi-Fi power save off while it runs (with it on, Link beats and the
# players' audio arrive up to ~300 ms late); put back after.
ps_was=""
if [ "${OVERDECK_WIFI_POWERSAVE:-off}" != keep ] && command -v iw >/dev/null 2>&1; then
  ps_was=$(iw dev wlan0 get power_save 2>/dev/null | sed -n 's/.*: *//p')
  iw dev wlan0 set power_save off 2>/dev/null
  ( while sleep 30; do iw dev wlan0 set power_save off 2>/dev/null; done ) &
  ps_loop=$!
fi
# A link-local address (169.254.x.y) beside the one DHCP gives, kept while
# it runs: Pro DJ Link players on a switch with no DHCP server give
# themselves one, and without one of our own in their range we hear their
# status and audio but can't reach them to load a track.  Re-added every
# 5 s: joining another Wi-Fi network clears it.  From the Wi-Fi MAC, so two
# handhelds pick different ones.  OVERDECK_LINK_LOCAL=off: not added.
ll=""
if [ "${OVERDECK_LINK_LOCAL:-on}" != off ] && command -v ip >/dev/null 2>&1; then
  mac=$(cat /sys/class/net/wlan0/address 2>/dev/null)
  a=$(( 0x$(echo "$mac" | cut -d: -f5) % 253 + 1 )); b=$(( 0x$(echo "$mac" | cut -d: -f6) ))
  ll="169.254.$a.$b"
  ( while :; do
      ip -4 addr show dev wlan0 2>/dev/null | grep -q "inet $ll/" || ip addr add "$ll/16" dev wlan0 2>/dev/null
      sleep 5
    done ) &
  ll_loop=$!
fi
# No sleep while it runs: TrimUI's keymon suspends after 5 min without a
# button press unless /tmp/stay_awake exists.
made_awake=""
[ -e /tmp/stay_awake ] || { : > /tmp/stay_awake && made_awake=1; }

# The config's plugins are relative to where it runs.
[ "$BIN" = "$D" ] || cp handheld.toml "$BIN/"
echo "-- $(date)" > log.txt
(cd "$BIN" && ./overdeck run handheld.toml) >> log.txt 2>&1
echo "-- exit $?" >> log.txt

[ -n "${ps_loop:-}" ] && kill "$ps_loop" 2>/dev/null
[ -n "${ll_loop:-}" ] && { kill "$ll_loop" 2>/dev/null; ip addr del "$ll/16" dev wlan0 2>/dev/null; }
[ -n "$made_awake" ] && rm -f /tmp/stay_awake
[ "$ps_was" = on ] && iw dev wlan0 set power_save on 2>/dev/null
sync
