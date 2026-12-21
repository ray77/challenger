#!/bin/sh
# Builds the release version of Challenger.app (macOS) for Apple silicon (arm, the default) or for
# Intel Macs (x64): dist/Challenger.app or dist/x64/Challenger.app. Both run from macOS 11 on.
#   ./scripts/bundle-macos.sh [arm|x64]
set -e
cd "$(dirname "$0")/.."
case "${1:-arm}" in
    arm) TRIPLE=aarch64-apple-darwin; APP=dist/Challenger.app ;;
    x64) TRIPLE=x86_64-apple-darwin; APP=dist/x64/Challenger.app ;;
    *) echo "usage: $0 [arm|x64]" >&2; exit 2 ;;
esac
export MACOSX_DEPLOYMENT_TARGET=11.0
cargo build --release --target "$TRIPLE"
OUT=target/$TRIPLE/release
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d '"' -f2)
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp -X "$OUT/Challenger" "$APP/Contents/MacOS/Challenger"
cp assets/icon.icns "$APP/Contents/Resources/icon.icns"
PLIST=$(ls -t "$OUT"/build/challenger-*/out/Info.plist | head -1)
cp "$PLIST" "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"
# Sign with a stable local certificate. An ad-hoc signature changes with every
# build, so macOS forgot "Full Disk Access" / folder permissions after each
# rebuild and asked again. A fixed certificate keeps the app's identity, and
# the built-in updates only take an app signed like the running one.
./scripts/sign-macos.sh "$APP"
echo "Built $APP (version $VERSION, $(lipo -archs "$APP/Contents/MacOS/Challenger"))"
