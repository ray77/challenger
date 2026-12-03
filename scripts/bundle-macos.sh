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
cp target/release/Challenger "$APP/Contents/MacOS/Challenger"
cp assets/icon.icns "$APP/Contents/Resources/icon.icns"
PLIST=$(ls -t target/release/build/challenger-*/out/Info.plist | head -1)
cp "$PLIST" "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"
# Ad-hoc signature so macOS starts it without "damaged" warnings on this Mac.
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true
echo "Built $APP (version $VERSION)"
