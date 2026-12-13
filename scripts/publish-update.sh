#!/bin/sh
# Puts dist/Challenger-<version>.dmg on the update server, so installed copies
# of Challenger offer it ("Nach Updates suchen …"). Uploads by SFTP; the
# password is the keychain's internet password for the server (see update.rs).
# Release DMGs older than the previous one are deleted from the server.
#   ./scripts/publish-update.sh [notes.txt]
# notes.txt: what is new (plain text, shown in the update window).
set -e
cd "$(dirname "$0")/.."
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d '"' -f2)
DMG="dist/Challenger-$VERSION.dmg"
[ -f "$DMG" ] || ./scripts/dmg-macos.sh
cargo build --release --quiet
./target/release/Challenger --publish-update "$DMG" "$@"
