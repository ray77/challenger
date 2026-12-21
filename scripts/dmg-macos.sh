#!/bin/sh
# Packs dist/Challenger.app (arm) or dist/x64/Challenger.app (x64) into
# dist/Challenger-<version>-ARM.dmg / -X64.dmg together with a link to /Applications, so it can be
# installed by drag and drop. The built-in updates take the DMG whose name ends like that.
#   ./scripts/dmg-macos.sh [arm|x64]
set -e
cd "$(dirname "$0")/.."
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d '"' -f2)
case "${1:-arm}" in
    arm) APP=dist/Challenger.app; DMG="dist/Challenger-$VERSION-ARM.dmg" ;;
    x64) APP=dist/x64/Challenger.app; DMG="dist/Challenger-$VERSION-X64.dmg" ;;
    *) echo "usage: $0 [arm|x64]" >&2; exit 2 ;;
esac
[ -d "$APP" ] || ./scripts/bundle-macos.sh "${1:-arm}"
STAGE=$(mktemp -d)
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Programme"
rm -f "$DMG"
hdiutil create -volname "Challenger $VERSION" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG" >/dev/null
rm -rf "$STAGE"
echo "Built $DMG"
