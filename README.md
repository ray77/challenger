# Challenger

A file manager for **macOS** in the style of a well-known explorer from another operating system:
ribbon (File / Home / Share / View), address bar with breadcrumbs, search, navigation pane
with Quick access, and Details / List / Icons / Tiles / Content views.

| Dark | Light |
|------|-------|
| ![Challenger in dark mode](docs/screenshot-dark.png) | ![Challenger in light mode](docs/screenshot-light.png) |

## Features

- Copy, cut, paste, rename, delete to trash or permanently (Option-⌘-Delete), new folder / text file, ZIP and 7-Zip
- Batch rename like Finder (add text, replace text, format with index / counter / date), undo with ⌘-Z
- Rename by holding the mouse button on an item for a second (with visual progress)
- Send to Mail, AirDrop, Messages or the Desktop (alias or copy), open folders in Terminal
- Optional: double-clicking a folder on the desktop opens it in Challenger instead of Finder (needs Accessibility; hold Option for Finder), and "Show in Finder" in other programs can open Challenger
- Fast listing of network shares (NAS) through a change-aware cache
- Sortable, movable and resizable columns (Name, Status, Size, Date modified, Type, Date created)
- "This Computer" (Dieser Rechner) with drives and free-space bars (blue, red when less than 10 % free), eject, live drive updates
- Properties with full folder size calculated in the background, including iCloud-only and compressed files
- Cloud status for iCloud "online only" files
- Closing the window keeps Challenger running like Finder (click the Dock icon to get it back, ⌘-Q quits)
- Dock menu (right-click the Dock icon) with the last three folders and "New Window"
- Light and dark mode, German and English (follows the system language)
- Remembers layout, columns, sort order and window size

## Build

```sh
cargo build --release
./target/release/Challenger            # start
./target/release/Challenger ~/Documents  # start in a folder
```

macOS app bundle (release): `./scripts/bundle-macos.sh` → `dist/Challenger.app`

Disk image with a link to Applications: `./scripts/dmg-macos.sh` → `dist/Challenger-<version>.dmg`

The bundle is signed with a stable local certificate (created on first build in its own
keychain), so macOS keeps Full Disk Access and folder permissions across rebuilds.

Requires macOS and Rust (stable).

(c) 2026 by Synthetic Development
