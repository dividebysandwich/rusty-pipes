#!/bin/bash
# Packs a finished release binary into an AppImage.
#
#   tools/make-appimage.sh <binary> <x86_64|aarch64> <output.AppImage>
#
# Nothing but the program, its icon and its desktop entry goes in: the
# binary only needs the C library and ALSA, and loads the window system,
# the graphics driver and JACK from the machine it runs on, where they
# have to match what is installed anyway.
set -euo pipefail

BINARY=$1
ARCH=$2
OUTPUT=$3
REPO=$(cd "$(dirname "$0")/.." && pwd)
WORK=$(mktemp -d)
APPDIR=$WORK/AppDir

mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" \
    "$APPDIR/usr/share/icons/hicolor/512x512/apps"
install -m 755 "$BINARY" "$APPDIR/usr/bin/rusty-pipes"
cp "$REPO/assets/rusty-pipes.desktop" "$APPDIR/usr/share/applications/"
cp "$REPO/assets/rusty-pipes.png" "$APPDIR/usr/share/icons/hicolor/512x512/apps/"
# appimagetool looks for these three at the top of the AppDir.
ln -s usr/share/applications/rusty-pipes.desktop "$APPDIR/rusty-pipes.desktop"
ln -s usr/share/icons/hicolor/512x512/apps/rusty-pipes.png "$APPDIR/rusty-pipes.png"
ln -s usr/bin/rusty-pipes "$APPDIR/AppRun"

curl -sSL --fail -o "$WORK/appimagetool" \
    "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-$ARCH.AppImage"
chmod +x "$WORK/appimagetool"
# Build machines often have no FUSE, so the tool unpacks itself to run.
ARCH=$ARCH "$WORK/appimagetool" --appimage-extract-and-run "$APPDIR" "$OUTPUT"
rm -rf "$WORK"
