#!/bin/sh
# Puts Overdeck in the Ports menu of whatever ROMs card is in (or, with no
# card, internal storage's /storage/roms). Run at every boot by
# overdeck-port.service, after the card mounts and before EmulationStation
# starts. Everything else (the build, the config, the track, the log) lives
# on internal storage in /storage/overdeck, so a broken, read-only or
# swapped card can't break Overdeck: at worst its menu entry is missing.
D=/storage/overdeck
P=/storage/roms/ports_scripts    # EmulationStation's Ports folder (es_systems.cfg)
mkdir -p "$P" 2>/dev/null
cmp -s "$D/Overdeck.sh" "$P/Overdeck.sh" || { cp "$D/Overdeck.sh" "$P/Overdeck.sh" && sync; }
exit 0
