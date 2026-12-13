#!/bin/sh
# Overdeck from the Ports menu: the freedj deck with its own screen, on the
# handheld (overdeck-handheld: SDL, the pad). START+SELECT quits.
# Runs from internal storage (/storage/overdeck), not the SD card.
# The log of the last run: /storage/overdeck/log.txt (the one before: log.prev.txt).
D=/storage/overdeck
cd "$D" || exit 1
[ -f log.txt ] && mv -f log.txt log.prev.txt
for db in /storage/.config/SDL-GameControllerDB/gamecontrollerdb.txt /usr/config/SDL-GameControllerDB/gamecontrollerdb.txt; do
  [ -f "$db" ] && { export SDL_GAMECONTROLLERCONFIG_FILE="$db"; break; }
done
export SDL_VIDEODRIVER=KMSDRM OVERDECK_FULLSCREEN=1
export OPENDECK_STRETCH=wsola OPENDECK_MLOCK=0 OPENDECK_RENDERER=sdl RUST_LOG=info
# The decks' bare screen: no drawn keys around it (the players and the pad
# are the controls).
export OPENDECK_BARE_SCREEN=1
export OVERDECK_CONFIG_DIR="$D" HOME="$D"
echo "-- $(date)" > log.txt
./overdeck run handheld.toml >> log.txt 2>&1
echo "-- exit $?" >> log.txt
sync
