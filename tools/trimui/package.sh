#!/usr/bin/env bash
# Package Overdeck for TrimUI handhelds (Brick, Smart Pro; stock firmware),
# laid out like the SD card, so it copies on in one go:
#
#   Roms/ports/Overdeck.sh      the Ports menu entry
#   Roms/ports/overdeck/        Overdeck, the plugins, their glibc, launch.sh
#
#   tools/pi/build.sh <freedj-3000> && tools/trimui/package.sh [--dial <this computer's IP>]
#   → target/trimui/overdeck-trimui.zip and target/trimui/sdcard/
#
# The build wants glibc 2.36, newer than TrimUI's, so the package brings
# the build's own: each binary's interpreter is set to /tmp/overdeck-ld.so
# (launch.sh copies lib/ld-linux-aarch64.so.1 there; a path on the card
# can't be the interpreter, since the card may not run programs) and its
# RPATH to $ORIGIN/lib.  The plugins need no change: they share the
# process's libc.
#
# --dial puts the development shell in (freedj-3000's deploy/trimui/dial.c):
# the handheld calls that computer on port 4448 with a root shell.  Leave
# it out for a build to hand to anyone else.
set -euo pipefail
cd "$(dirname "$0")/../.."
FREEDJ=${FREEDJ:-../freedj-3000}
dial_host=""
[ "${1:-}" = --dial ] && dial_host="${2:?--dial needs the address of this computer}"
IMG=overdeck-cross-aarch64
src=target/pi/overdeck-pi
[ -f "$src/overdeck" ] || { echo "no $src/overdeck — run tools/pi/build.sh first" >&2; exit 1; }
PATCHELF=${PATCHELF:-$(command -v patchelf || true)}
[ -x "$PATCHELF" ] || { echo "needs patchelf (pip install patchelf, or PATCHELF=<path>)" >&2; exit 1; }

rm -rf target/trimui/sdcard
od=target/trimui/sdcard/Roms/ports/overdeck
mkdir -p "$od/lib/fallback"
install -m 755 tools/trimui/Overdeck.sh target/trimui/sdcard/Roms/ports/Overdeck.sh
install -m 755 tools/trimui/launch.sh "$od/launch.sh"
cp tools/trimui/config.json tools/trimui/icon.png tools/trimui/handheld.toml "$od/"
install -m 755 "$src/overdeck" "$src/overdeck-handheld" "$od/"
cp "$src/OpenDeck.clap" "$src/OverdeckMixer.clap" "$src/VERSIONS" "$od/"
for b in overdeck overdeck-handheld; do
  "$PATCHELF" --set-interpreter /tmp/overdeck-ld.so --force-rpath --set-rpath '$ORIGIN/lib' "$od/$b"
done
# glibc, all of it (lib/, ahead of everything by RPATH: TrimUI's own ALSA
# and SDL would otherwise pull in its 2.33 libdl and libpthread beside our
# 2.36 libc); ALSA, SDL and libusb only as
# a fallback (lib/fallback, last): TrimUI's own SDL has the display driver,
# and its ALSA reads its own config.
docker run --rm -u "$(id -u):$(id -g)" -v "$PWD/$od/lib":/out "$IMG" sh -c '
  for l in ld-linux-aarch64.so.1 libc.so.6 libm.so.6 libdl.so.2 libpthread.so.0 librt.so.1 libresolv.so.2 libutil.so.1 libanl.so.1 \
           libnss_files.so.2 libnss_dns.so.2 libgcc_s.so.1; do cp -L /usr/aarch64-linux-gnu/lib/$l /out/; done
  for l in libasound.so.2 libSDL2-2.0.so.0 libusb-1.0.so.0; do cp -L /usr/lib/aarch64-linux-gnu/$l /out/fallback/; done'
chmod 755 "$od/lib/ld-linux-aarch64.so.1"
if [ -n "$dial_host" ]; then
  docker run --rm -u "$(id -u):$(id -g)" -v "$(realpath "$FREEDJ")/deploy/trimui":/src:ro -v "$PWD/$od":/out "$IMG" \
    sh -c 'aarch64-linux-gnu-gcc -O2 -Wall -static -s -o /out/dial /src/dial.c'
  echo "$dial_host" > "$od/dial-hosts.txt"
  echo 4448 > "$od/dial-port"
fi
rm -f target/trimui/overdeck-trimui.zip
(cd target/trimui/sdcard && zip -qr ../overdeck-trimui.zip Roms)
echo "target/trimui/overdeck-trimui.zip ($(du -h target/trimui/overdeck-trimui.zip | cut -f1))${dial_host:+, dials $dial_host:4448}"
