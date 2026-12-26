<p align="center">
  <img src="docs/logo.png" alt="Challenger – File Browser" width="640">
</p>

A file manager for **macOS** in the style of a well-known explorer from another operating system:
ribbon (File / Home / Share / View), address bar with breadcrumbs, search, navigation pane
with Quick access, and Details / List / Icons / Tiles / Content views.

| Dark | Light |
|------|-------|
| ![Challenger in dark mode](docs/screenshot-dark.png) | ![Challenger in light mode](docs/screenshot-light.png) |

## In motion

A terminal next to your files, with your own shell: one click takes it to the open folder, the prompt is green while it
is there, long lines fade out at the edge and scroll to the side:

![The terminal pane: listing a folder, scrolling to the side, going to the open folder](docs/effect-terminal.gif)

A hex editor for the files on Amiga and Commodore disks, hex on the left, text on the right. Only the bytes you type are
written, after a backup of the disk:

![A high score on a C64 disk changed in the hex editor and saved](docs/effect-hex.gif)

| Change the view and every file flies to its new place | The NTFS disk of an old PC opens with a double-click, thanks to [fstool](https://github.com/KarpelesLab/fstool); a photo is taken out of it |
|---|---|
| ![Files flying from the details list to extra large icons, tiles and back](docs/effect-views.gif) | ![An NTFS image opened like a drive, a photo downloaded from it](docs/effect-image.gif) |
| **Dragged files hang on a rubber band, the folder pulls them in like a magnet** | **Copying, packing and uploading in one window that folds to small bars** |
| ![Files dragged onto folders](docs/effect-drag.gif) | ![Progress window with several jobs, folded and unfolded](docs/effect-progress.gif) |
| **Over the files of an Amiga floppy image the pointer turns into the Amiga's own** *(slowed down here)* | **Over those of a Commodore image into a glowing crosshair** |
| ![The pointer turning into the Amiga's red arrow and back](docs/effect-amiga.gif) | ![The pointer turning into a crosshair and back](docs/effect-c64.gif) |

And in slow motion: the band stretches, the folder pulls, the files go in as zeros and ones; let go in the wrong place they snap back:

![Three photos dragged onto a folder on a rubber band, a file snapping back, in slow motion](docs/effect-rubber.gif)

With macOS's "Reduce motion" Challenger does without the motion, with "Reduce transparency" without the glass.

## Install

Challenger runs on macOS 11 Big Sur and later. Download the DMG for your Mac from the
[latest release](https://github.com/ray77/challenger/releases/latest): `Challenger-<version>-ARM.dmg` for Apple silicon
(M1 and later), `Challenger-<version>-X64.dmg` for Intel Macs. Open it and drag **Challenger** onto **Programme**
(Applications).

The app is not notarized by Apple, so macOS blocks it on first launch: click **Done**, open
**System Settings → Privacy & Security**, click **Open Anyway** next to the message about Challenger and confirm.
Up to macOS 14, right-clicking the app and choosing **Open** is enough. Updates installed by Challenger itself
don't need this again.

## Features

**Browsing**
- Quick access start page with frequently used folders and recent files; pin and unpin folders
- Navigation pane with Quick access, "This Computer", a folder tree and "Servers, Images and USB": connected servers, NAS, USB drives,
  mounted DMGs and images opened in Challenger in one place, each with an eject button; resizable
- Address bar with breadcrumbs; type a path (or a server address) to go there; back / forward with a history list
- Search in the open folder and its subfolders
- Details, List, Icons (four sizes), Tiles and Content views; large and extra large icons show pictures as thumbnails; file icons show the kind of file (e.g. a note for audio, a film reel for video)
- Changing the view lets every file fly to its new place, panes slide in entry by entry (not with macOS's "Reduce motion");
  the files that were in sight stay in sight
- Sortable, movable and resizable columns (Name, Status, Size, Date modified, Type, Date created)
- "This Computer" (Dieser Rechner) with drives and free-space bars (blue, red when less than 10 % free), eject, live drive updates
- Preview pane for pictures (animated GIF, PNG and WebP play), text (also `.nfo` with its character graphics) and source files; details pane with file information and,
  for pictures, a preview, dimensions, colour profile and camera data (EXIF: date taken, camera, lens,
  exposure, focal length, location with a link to Maps, all metadata)
- Terminal pane with your own shell: "Go to This Folder" takes it to the open folder, "Follow" keeps it there while you browse.
  The prompt is only `>`, green while the terminal is in the open folder; point at it for the full path. Long lines scroll to the side.
  Three font sizes ("A A A" above it) and four designs in the settings: Black, Challenger, Amiga and C64.
- Show or hide hidden items and file name extensions, item check boxes, striped rows
- Cloud status for iCloud "online only" files
- Fast listing of network shares (NAS) through a change-aware cache

**Files**
- Copy, cut, paste, rename, delete to trash or permanently (Option-⌘-Delete), new folder / text file; items go to the
  trash of their own drive (a network drive without a trash: Challenger asks whether to delete for good); items that belong
  to the system (e.g. an app from the App Store) can be deleted with an administrator password, which macOS asks for
  itself; ⌘-Z puts items moved to the trash back and undoes copying (the copy goes to the trash) and moving
- Copied files go on the system clipboard: paste them in Finder or on the Desktop, and paste files copied in Finder here
- Drag & drop like Finder: drag items to Finder, the Desktop, other apps or the Trash in the Dock; drop on a folder in the
  list, the navigation pane or the open folder (same volume = move, other volume = copy, ⌥ copies, ⌘ moves), also files
  dragged in from Finder. Folders of the navigation pane can be dragged too (shortcuts and folders like Documents are only
  copied). Dropped on the preview a file is shown there. The terminal has two places to drop: into its folder, or type the
  path; and a file named in its output (`ls`, `git status` …) can be dragged out of it (hold ⌥ to mark text there). What
  lands on the desktop is copied by Challenger, with its own progress window and ⌘-Z (needs Accessibility, otherwise Finder
  copies). Holding the button to rename gives way as soon as the mouse moves
- Select with Shift-click or Shift-↑/↓ (also Home / End), ⌘-click to add single items
- Move to / Copy to a folder of choice; select all, select none, invert selection; copy path
- Batch rename like Finder (add text, replace text, format with index / counter / date), undo with ⌘-Z
- Rename by holding the mouse button on an item for a second (with visual progress)
- One progress window for copying, moving, deleting, packing, unpacking and server transfers, from all Challenger windows:
  percentage, amount, speed and time left; several jobs stand below each other, waiting ones can be cancelled one by one.
  It can be moved anywhere and folded to a small bar per job; closed, the status bar shows the progress
- Compress to ZIP or 7-Zip, optionally Windows-compatible (without macOS system files) and with a question before
- Extract ZIP, 7-Zip and RAR with built-in code (no extra program): double-click or "Extract" unpacks `name.zip` into a
  folder `name` next to it – with progress, password prompt, and the download quarantine kept on the unpacked files
- Properties with full folder size calculated in the background, including iCloud-only and compressed files
- Marked files open together: every app gets all of them at once, so a media player makes one playlist
- "Open with" in the context menu; the default app can be changed in the Properties, for one file or all files of its type
- Send to Mail, AirDrop, Messages or the Desktop (alias or copy), open folders in Terminal

**Servers**
- Connect to Server (⌘-K): SFTP (falls back to SCP when a server has no SFTP), FTP and FTPS. A small server manager keeps
  servers and passwords (in the macOS keychain); SFTP / SCP also log in with an SSH key (ssh-agent, ~/.ssh or a chosen key
  file, with passphrase). Connected servers appear in the navigation pane and are browsed like local
  folders: open, copy / paste in both directions, drag in from Finder, new folder, rename, delete. Unknown SSH host keys are
  shown for confirmation; changed keys are refused

**Disk images and Linux drives** (built in with [fstool](https://github.com/KarpelesLab/fstool), no macFUSE)
- Open disk images macOS cannot mount – `.img`, `.qcow2`, `.vmdk`, `.vhdx`, `.vhd`, LUKS-encrypted images and more – with
  ext4, btrfs, XFS, NTFS, exFAT, FAT, HFS+, APFS, ISO 9660, UDF, SquashFS and other filesystems: double-click (or
  "Open in Challenger") shows each readable partition as a drive under "Servers, Images and USB", like a mounted DMG; eject
  closes it. Browse and open files, drag them out to a folder, Finder or the Desktop (up to 256 MB at once), or copy
  them and paste them anywhere, also in Finder or another image. Drives are read-only at first
- Commodore disk and tape images (`.d64`, `.g64`, `.x64`, `.d71`, `.d81`, `.d80`, `.d82`, `.d2m`, `.t64`) with
  [Sector64](https://github.com/gsargent70/Sector64): programs and files appear as `NAME.prg`, `NAME.seq` …; disks can be
  written too (see below), `.g64` and tapes are read-only. Files copied in get a Commodore name (16 characters, capitals);
  `.prg`, `.seq` and `.usr` set the file type, relative files (`.rel`) cannot be copied back
- Over the files of an Amiga floppy image the mouse pointer turns into the Amiga's own, over those of a Commodore image into a crosshair
- Hex editor for files on Amiga and Commodore disks (context menu): hex on the left, text on the right
- Write to Amiga floppies (`.adf`), Commodore disks and images with FAT, NTFS or ext2/3/4: drop or paste files into the
  image and Challenger asks to allow writing, then copies them ("Allow Writing …" in the drive's context menu does the same
  beforehand). You can also create folders, rename and delete. Before the first change Challenger puts a backup of the
  image in its cache (the last 5 per image, "Show Backups"); each change is written to the image right away, and small
  images are checked after every change (Commodore, FAT, ext). The image must not be open in another program (e.g. an
  emulator) meanwhile
- Read drives macOS leaves unmounted, e.g. an ext4 USB disk from Linux: "Read drive with Challenger …" under "This
  Computer" lists them; macOS asks for an administrator password (Apple's `authopen`), Challenger never runs as root

**macOS**
- Optional: double-clicking a folder on the desktop opens it in Challenger instead of Finder (needs Accessibility; hold Option for Finder), and "Show in Finder" in other programs and in the Dock can open Challenger (Settings → System Integration; not for Challenger's own Dock icon, macOS sends nothing there)
- Optional: start at login without a window, as after clicking the close button; the Dock icon opens it (Settings → System Integration, installed app only)
- Helps to grant Full Disk Access
- Closing the window keeps Challenger running like Finder (click the Dock icon to get it back, ⌘-Q quits)
- Several windows under one Dock icon: the Dock menu (right-click the icon) lists the open ones with a dot, then recent
  folders, "New Window" and "Connect to Server"; from two windows on, a badge on the icon shows how many are open
- Light and dark mode; German and English (follows the system language or chosen in the settings)
- Settings window in the app menu (Challenger → Settings …, ⌘-,) with tabs for compression, system integration, language and fstool
- The About window lists every built-in library with its license
- Remembers layout, columns, sort order and window size
- Built-in updates: checks GitHub for a new release at launch and with "Check for Updates …" (app menu, File menu, About window); downloads the DMG for its own processor (ARM or Intel), checks its checksum and that the app in it carries the same signature, replaces the app, removes the DMG and restarts

## Build

```sh
cargo build --release
./target/release/Challenger            # start
./target/release/Challenger ~/Documents  # start in a folder
```

macOS app bundle (release): `./scripts/bundle-macos.sh` → `dist/Challenger.app` (Apple silicon),
`./scripts/bundle-macos.sh x64` → `dist/x64/Challenger.app` (Intel; needs `rustup target add x86_64-apple-darwin`)

Disk image with a link to Applications: `./scripts/dmg-macos.sh [arm|x64]` → `dist/Challenger-<version>-ARM.dmg` /
`-X64.dmg`

The bundle is signed with a stable local certificate (created on first build in its own
keychain), so macOS keeps Full Disk Access and folder permissions across rebuilds.

Requires macOS and Rust (stable).

## License

[MIT](LICENSE), (c) 2026 by Synthetic Development. The built-in libraries keep their own licenses, listed in
[third-party.txt](assets/licenses/third-party.txt) and in the About window; the UnRAR source may not be used to
re-create the RAR compression.
