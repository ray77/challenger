# Challenger

A file manager for **macOS** in the style of the classic Windows 10 Explorer:
ribbon (File / Home / Share / View), address bar with breadcrumbs, search, navigation pane
with Quick access, and Details / List / Icons / Tiles / Content views.

## Features

- Copy, cut, paste, rename, delete to trash or permanently (Shift+Del), new folder / text file, zip
- Sortable, movable and resizable columns (Name, Status, Size, Date modified, Type, Date created)
- "This Computer" (Dieser Rechner) with drives and free-space bars (blue, red when less than 10 % free), eject, live drive updates
- Properties with full folder size calculated in the background, including iCloud-only and compressed files
- Cloud status for iCloud "online only" files
- Light and dark mode, German and English (follows the system language)
- Remembers layout, columns, sort order and window size

## Build

```sh
cargo build --release
./target/release/Challenger            # start
./target/release/Challenger ~/Documents  # start in a folder
```

macOS app bundle (release): `./scripts/bundle-macos.sh` → `dist/Challenger.app`

Requires macOS and Rust (stable).

(c) 2026 by Synthetic Development
