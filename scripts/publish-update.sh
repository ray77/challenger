#!/bin/sh
# Bridge for copies of Challenger up to 0.8.6: they look for updates on the old web server, not
# on GitHub. Puts dist/Challenger-<version>-ARM.dmg there (they all run on Apple silicon), so they
# offer it ("Nach Updates suchen …"); once installed, that version asks GitHub. Uploads by SFTP;
# the password is the keychain's internet password for the server (see update.rs).
#   ./scripts/publish-update.sh [notes.txt]
# notes.txt: what is new (plain text, shown in the update window of those old copies).
set -e
cd "$(dirname "$0")/.."
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d '"' -f2)
DMG="dist/Challenger-$VERSION-ARM.dmg"
[ -f "$DMG" ] || ./scripts/dmg-macos.sh arm
cargo build --release --quiet
./target/release/Challenger --publish-update "$DMG" "$@"
