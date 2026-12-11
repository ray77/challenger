#!/bin/sh
# Builds the release version of Challenger.app (macOS) into dist/Challenger.app
set -e
cd "$(dirname "$0")/.."
cargo build --release
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d '"' -f2)
APP=dist/Challenger.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
rm -f "$APP/Contents/MacOS/challenger"
cp -X target/release/Challenger "$APP/Contents/MacOS/Challenger"
cp assets/icon.icns "$APP/Contents/Resources/icon.icns"
PLIST=$(ls -t target/release/build/challenger-*/out/Info.plist | head -1)
cp "$PLIST" "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"
# Sign with a stable local certificate. An ad-hoc signature changes with every
# build, so macOS forgot "Full Disk Access" / folder permissions after each
# rebuild and asked again. A fixed certificate keeps the app's identity.
./scripts/sign-macos.sh "$APP"
echo "Built $APP (version $VERSION)"
