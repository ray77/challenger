#!/bin/sh
# Packs dist/Challenger.app into dist/Challenger-<version>.dmg together with a
# link to /Applications, so it can be installed by drag and drop.
set -e
cd "$(dirname "$0")/.."
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d '"' -f2)
APP=dist/Challenger.app
[ -d "$APP" ] || ./scripts/bundle-macos.sh
DMG="dist/Challenger-$VERSION.dmg"
STAGE=$(mktemp -d)
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Programme"
rm -f "$DMG"
hdiutil create -volname "Challenger $VERSION" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG" >/dev/null
rm -rf "$STAGE"
echo "Built $DMG"
