# Challenger

Explorer-style file manager for macOS, written in Rust with egui/eframe (glow).
macOS only (`main.rs` has a `compile_error!` for other targets).

Repo: https://github.com/ray77/challenger (public, branch `main`, tags `vX.Y.Z`).

## Build & run

```sh
cargo build                              # debug (deps optimised, see Cargo.toml)
./target/debug/Challenger [folder]       # start, optionally in a folder
cargo run --example lab                  # the lab: try out looks and motion without building Challenger
./scripts/bundle-macos.sh [arm|x64]      # release → dist/Challenger.app / dist/x64/Challenger.app (signed, stable local cert)
./scripts/dmg-macos.sh [arm|x64]         # → dist/Challenger-<version>-ARM.dmg / -X64.dmg
./scripts/publish-update.sh [notes.txt]  # bridge only: the ARM DMG + latest.txt to the old update server (SFTP, password from keychain)
```

`target/`, `shots/`, `dist/` are git-ignored.

## Release

Every release goes to GitHub with two DMGs, one per processor. Installed copies from 0.8.7 on ask GitHub for the
latest release and take the DMG whose name ends with theirs (`-ARM.dmg` Apple silicon, `-X64.dmg` Intel). Both run
from macOS 11 on (`MACOSX_DEPLOYMENT_TARGET=11.0` in `bundle-macos.sh`, `LSMinimumSystemVersion` in `build.rs`).

1. Bump `version` in `Cargo.toml` (+ `Cargo.lock` via `cargo build`), commit, push, tag `vX.Y.Z`, push the tag.
2. Build both: `./scripts/bundle-macos.sh arm && ./scripts/dmg-macos.sh arm && ./scripts/bundle-macos.sh x64 &&
   ./scripts/dmg-macos.sh x64` (Intel needs `rustup target add x86_64-apple-darwin`). If the user's Challenger runs from
   `dist/Challenger.app`, don't overwrite it: build a staged bundle (same steps as `bundle-macos.sh`, signed with
   `scripts/sign-macos.sh`) and make the DMG from that; copy it into `dist/` after the user quit the app.
3. `gh release create vX.Y.Z dist/Challenger-X.Y.Z-ARM.dmg dist/Challenger-X.Y.Z-X64.dmg --title "Challenger X.Y.Z"
   --notes-file <notes.md>`. Never a draft or pre-release (GitHub's "latest" leaves them out). The notes need a
   `## What's new` section: the update window shows it as plain text, up to the next `## ` heading or the 🤖 line.
4. Check: `curl -s https://api.github.com/repos/ray77/challenger/releases/latest` lists both DMGs, each with a
   `sha256:` digest (GitHub computes it; the update refuses a DMG without one).
5. Bridge, for 0.8.7 only: copies up to 0.8.6 ask the old update server. `./scripts/publish-update.sh <notes.txt>`
   (plain text) puts the ARM DMG there; check `curl -s https://arcade4ever.net/challenger-release-88438843/latest.txt`.
   Later releases don't go there.

## Layout

- `src/main.rs` – entry, CLI args (`--screenshot <png>`, `--hidden` = start without a window, start folder), viewport setup
- `src/app.rs` – the whole UI and app state (`ChallengerApp`, `Action` enum, dialogs)
- `src/mac.rs` – AppKit / Apple events (`odoc`, `mvis` reveal; since macOS 27 "Show in Finder" arrives as `odoc` with the
  file), NSFileViewer default (global = bundle id; the Dock reads `com.apple.dock` NSFileViewer as the app's *path*, once
  per Dock process, so `sync_dock_viewer` writes the path there and `restart_dock` restarts it; macOS sends nothing when
  the Dock reveals Challenger itself), Finder integration, hide-on-close (`hide_window` / `show_window`, Dock reopen handler added
  to winit's delegate), files on the clipboard (NSPasteboard file URLs, `disk_path` turns decomposed names back into the
  stored spelling), drag source (`start_drag`, NSDraggingSession) and `draggingUpdated:` added to winit's view (winit only
  reports dropped files, so the drop position comes from `mouse_in_view`; drop targets are collected per frame in `drop_zones`,
  each with the icon of what takes them), `draggingEntered:` / `draggingExited:` put around winit's on its window delegate
  (files over a file window: macOS's drag pictures are emptied and kept, `hide_drag_images`, and given back on the way out,
  since macOS does not promise that; not with "Reduce motion"; test `pictures_come_back` with real NSDraggingItems),
  start at login (`set_login_item`: LaunchAgent `com.syntheticdevelopment.challenger.login` in ~/Library/LaunchAgents runs the
  installed app's program with `--hidden`; read at the next login, off = file deleted, never `launchctl bootout`, which would
  also end a Challenger it started; `sync_login_item` points it at the running app's copy at frame 30). `--hidden`: window
  transparent in frame 0 (eframe shows it after the first frame), hidden in frame 1, repaints until frame 31 so the frame-30
  jobs run; quits if Challenger is already open
- `src/desktop.rs` – event tap + Accessibility: double-click on a desktop folder opens Challenger (setting `desktop_folders`, one process holds `desktop.lock`).
  What Finder tells about its desktop differs between macOS versions, so `desktop_folder_at` asks only for an element of
  Finder with an AXURL (the icon or its name) that has no AXWindow above it (AXDesktop subrole or the application);
  every question may take `WAIT`, all together `BUDGET`, else the click goes to Finder; Finder is asked once when the
  tap starts (its first answer is slow). `CHALLENGER_DESKTOP_LOG=1` logs to stderr why a double-click was or was not
  taken, plus `report()` (Finder's desktop elements and what a double-click on each icon would find) at the start; for
  the user: quit Challenger, then `open -n --env CHALLENGER_DESKTOP_LOG=1 --stderr <file> /Applications/Challenger.app`.
  Tests (need Accessibility for the program running them; read only): `cargo test -- --ignored desktop_report
  --nocapture`, `finder_window_is_not_desktop` (opens a Finder window of its own for 2 s and closes it)
- `src/desktop_drop.rs` – items dragged from a window to the desktop are copied / moved by Challenger (own progress window,
  ⌘-Z), not by Finder: during our own drag an invisible window per screen lies one level above the desktop icons (widgets
  are above it) and takes the drop. Over folders, drives, apps, aliases and stacks on the desktop it ignores the mouse, so
  Finder gets the drop (places from `desktop::container_icons`, Accessibility, asked once per drag on a thread; switched
  in `draggingSession:movedToPoint:`). Finder does all of it without the permission, when it does not answer, with ⌥⌘
  (alias) and for items that are on the desktop already. Test: `CHALLENGER_DESKTOP_DIR=dir` (drops go there, logs
  `DESKTOP …`; always set it in tests) + `CHALLENGER_SHOT_DESKTOP_DROP="x,y;/path/a|/path/b"` (screen point, frames 40–160)
- `src/admin.rs` – deleting items Challenger may not delete (they belong to the system / another user) with an
  administrator password: `osascript` with `do shell script … with administrator privileges` (macOS's own password
  dialog), one `/bin/mv -n` into the volume's trash or `/bin/rm -rf` per item; paths only as arguments, shell-quoted by
  `quoted form of`; `refused` keeps root away from "/", its direct folders, volume roots and home folders; `put_back`
  moves items back from the trash the same way. The
  question is in `src/app/admin_ui.rs` (after the delete question, drop on the trash and drag to the Dock trash; keys
  count only from its second frame). Never click "Mit Passwort löschen …" in tests: `CHALLENGER_SHOT_ADMIN=path[|permanent]`
  shows the question only.
- Undo (⌘-Z, `ChallengerApp::undo` = `UndoStep`s): renames, and moves to the trash (`fsops::move_to_trash` returns the
  item's place in the trash; `put_back` never overwrites; items moved there as root go back via `admin::put_back`, macOS
  asks for the password again). Test on a volume of your own, not the real trash: `hdiutil create -fs APFS` + attach,
  `CHALLENGER_SHOT_PRESS="down;delete;enter" CHALLENGER_SHOT_UNDO=130` (frame of the ⌘-Z, default 90).
  Also copies (they go to the trash; that is no new undo step) and moves (`copyjob::start_back`, never over an item),
  from `Outcome::done`; not while a job runs. What Finder does (drag into a Finder window, paste on the Desktop) is Finder's
  own undo. Test: `CHALLENGER_SHOT_DROP` + `CHALLENGER_SHOT_UNDO=200`.
- Volumes without a trash (network drives: NSFileManager error 3328, `ErrorKind::Unsupported`): `deleted` asks "Auf „x“
  gibt es keinen Papierkorb … endgültig löschen?" and remembers the volume (`no_trash`), the next delete there asks that
  right away. Never decide it beforehand: `URLForDirectory:NSTrashDirectory` also gives 3328 on a volume whose trash was
  not made yet. Enter counts only when pressed anew. Test on a WebDAV server on 127.0.0.1 (`mount_webdav -S`).
- `src/copyjob.rs` – copying / moving (paste, drop) and deleting for good (`JobKind`) on a thread of its own: same-volume moves are renames,
  the rest is counted, then copied file by file with copyfile(3) (`fsops::copy_tree` / `move_with` with a `CopyWatch`:
  clone on APFS, else bytes reported while writing, stop half-way; a stopped item is removed, a stopped move keeps the
  original). One job at a time, the next ones wait (`copy_queue`); `copy_dialogs` reloads and selects when done;
  quitting stops it (`cancel_jobs`, packing and unpacking too). `CHALLENGER_SLOW_COPY=ms` waits before every file. Never copy or delete on the UI thread (the window would hang).
  Another volume: `CHALLENGER_TEST_VOLUME=/Volumes/x cargo test -- --ignored copy_to_volume` (small APFS image; never FAT: macOS's
  driver hung with it and took Finder and every Challenger along until a restart)
- File names: shown, searched, sorted and compared composed (NFC: `fsops::shown_name` / `shown_path`, `Entry::name`; `tf`
  composes its result), since egui draws a lone combining mark ("u" + U+0308) as a box. Paths (`Entry::path`) keep the
  stored spelling; never build a path to an existing file from a shown name (typed paths go through `mac::disk_path`).
  Characters egui's fonts lack (CJK, Vietnamese, "ẞ" …) come from the Mac's own fonts (`mac::fallback_fonts`, mapped, added
  last in `fonts()`). egui has no text shaping: Arabic and Hebrew run left to right, Arabic letters are not joined.
- `src/volumes.rs` – what kind of drive a volume is (`Kind`: Internal, External, Image, Network): mount table without
  waiting for servers, Disk Arbitration for disks. The navigation pane shows Internal ones under "Dieser Rechner", all others
  under "Server, Images und USB" (`remote_ui::nav_mounted`: servers, NAS, USB, DMGs, then image drives); the page
  "Dieser Rechner" has them all. Ejecting runs on a thread (`ChallengerApp::eject`): `diskutil eject` does not know network
  volumes, they need `unmount`. Sizes come from `statfs`, as `statvfs` counts blocks in 32 bits (wrong from 4 TB on).
  What the Mac has now: `cargo test -- --ignored list_drives --nocapture`
- `src/fsops.rs` – file operations, type names by extension (`FORMATS`, German; English pairs in i18n, test checks them
  against the format list); `src/compress.rs` – ZIP / 7-Zip
- `src/extract.rs` – unpacking ZIP / 7z / RAR built in (`zip`, `sevenz-rust`, `unrar` = UnRAR source compiled in), background
  job: `name.zip` → folder `name` (`name (2)` if taken; a single top folder of the same name is not nested), no entry
  outside the folder or through a link, quarantine flag copied, folder removed on failure / cancel / password needed.
  Double-click / Enter / context menu "Entpacken" (`Action::Extract`); "Mit App öffnen" (`Action::OpenWithApp`) opens archives
  in the default app instead. RAR samples: `CHALLENGER_TEST_RAR_DIR=<unrar crate>/data cargo test -- --ignored rar_samples`
- `src/remote/` – servers: `Backend` trait (`ssh.rs` SFTP with SCP fallback via `ls -la` parsing in `lsparse.rs`,
  `ftp.rs` FTP/FTPS), one worker thread per connection (`conn.rs`), transfers on their own connection (`transfer.rs`),
  `config.rs` (`server.txt`, never the password), `keychain.rs` (internet passwords; key passphrases as account
  "user [ssh-key]"), `keys.rs` (key files in ~/.ssh, passphrase check). SSH login: password, or key file / automatic
  (ssh-agent, then id_ed25519, id_ecdsa, id_rsa). Entries of a server tab have
  virtual paths `/::remote/<conn>/<path>` (`remote::vpath`) so local code can never hit a real file by mistake.
  Host keys: `~/.ssh/known_hosts` is only read; accepted keys go to `known_hosts` in the settings folder.
- `src/imageinfo.rs` – pictures via macOS ImageIO (FFI): scaled preview (EXIF orientation applied, sRGB, premultiplied RGBA)
  and the details rows (size, colour, EXIF / TIFF / GPS, all metadata); thread-safe
- `src/app/picture.rs` – picture in the preview / details pane (background thread, one at a time) and `Thumbs`:
  thumbnails in the picture area of the file icon for large / extra large icons (only visible items are queued,
  3 worker threads, LRU texture cache). Files only in iCloud are never read (would download them).
  Animated ones (GIF, APNG, WebP) play in both panes (`Player`): a thread decodes a few pictures ahead (`imageinfo::play`, the file
  read into memory, up to 200 MB) and ends when the picture is no longer drawn (`Pictures::rest`); still with "Reduce motion".
- `src/app/windows.rs` – all windows live in one process and under one Dock icon: each is a `ChallengerApp`; the first
  (`win` 0) is egui's root viewport and only ever hidden, the others are deferred viewports shown from the root's pass
  (`Windows::update`). `new_window` / the Dock menu ask for one (`mac::request_window`), `open_next` opens it. Threads must
  repaint their own window (`request_repaint_of`), panel ids carry the window number (`own_id`: egui keeps panel state per
  id for the whole program). Settings, pins and servers are shared through `COMMON` (`common_rev`), cut items through `CUT`.
  A window closed while it works is hidden until the work is done and comes back if that ends with an error or question.
  Dock: `mac::open_windows` at the top of the menu with "•  " (the Dock draws no item images), badge = number of open
  windows from 2 on (`show_window_count`). Tests: `CHALLENGER_WINDOWS="/a|/b"` opens more windows at frame 10,
  `CHALLENGER_SHOT_WINDOW=n` takes the picture of window n (and prints the Dock menu and badge),
  `CHALLENGER_WINDOWS_DO="new;copy:1:/item:/dir;close:1;pick:0;pack:0:/item;unpack:0:/zip;quit"` does one step a second and
  prints the open windows.
- `src/app/progress_ui.rs` – the progress window: one macOS window of its own for the jobs of all Challenger windows
  (copying, moving, deleting, packing, unpacking, server / image transfers). Every window hands in its jobs each frame
  (`ChallengerApp::progress` → `post`, after 0.3 s) and gets back what to stop; `Board` is the shared state. Of each kind but
  transfers one job runs (full size alone, smaller below each other), waiting ones are rows with a cross (`Queue`: jobs
  keep their number, running ones are told apart by `started`, so a click never stops the job that came next). Folded
  (`MINI`, setting `progress_mini`): a bar per running job. Speed = last 4 s, shown anew twice a second (`Meter`).
  The window (a deferred viewport, opened with the first job, then only hidden and shown) is sized to its content
  (`mac::size_panel`, after the frame), never takes the keyboard by itself, floats above Challenger's windows only while
  Challenger is active, lies below a window that shows a question (`mac::float_panel`). Its close button hides it
  until all jobs are done; the status bar then shows the progress (`status`, click = back). Its background drags it
  (`StartDrag`), so buttons need `on_button()`: pressing a bare `Sense::click` would drag the window and lose the click.
  `mac::enter_window` / `enter_panel` tell new NSWindows apart because only one is opened at a time (`all_known`).
  `circle_stroke` draws outside its radius: the ring's track is a path like the blue part. Test:
  `CHALLENGER_SHOT_PROGRESS=copy|move|delete|pack|finish|unpack|upload|count|cancel|queue|server|all` (made-up numbers;
  the picture is the progress window's; `CHALLENGER_SHOT_FRAME=300` for a speed, at most about 560; `=closed` pictures
  the status bar), `CHALLENGER_SHOT_MINI=1` folded; `CHALLENGER_WINDOWS_DO` steps `fold`, `closepanel`, `reopen`,
  `click:x:y` / `hold:x:y` (AppKit mouse events into it; it prints `PROGRESS …`)
- `src/apps.rs` – which apps open a file (NSWorkspace): default app, all apps for it (one per bundle id, without
  Challenger), opening (`open`: grouped by app, every app gets all its files in ONE call, so VLC makes a playlist; on a
  thread) and setting the default for one file (attribute `com.apple.LaunchServices.OpenWith`) or its whole type.
  macOS reports success even when it keeps the old app (e.g. apps in a temporary folder), so `check_new_app` looks again.
  macOS 11 lacks NSWorkspace's calls for both (from macOS 12): `app_urls_11` (LSCopyApplicationURLsForURL) and
  `set_default_11` (the attribute for one file, LSSetDefaultRoleHandlerForContentType for a type, no question from
  macOS). `CHALLENGER_AS_MACOS11=1` takes those ways on a newer Mac too. Any other call newer than macOS 11 needs a
  `respondsToSelector:` check (like `activate` in `mac.rs`): the SDK's headers tell (`API_AVAILABLE(macos(…))`).
  Tests change the app of files of their own only; setting one for a whole type changes the Mac: never in a test.
- `src/app/open_ui.rs` – opening the marked files together (`marked_files`: folders stay out, a click on an unmarked item
  means only that one; double-click on a marked one brings the selection back, `before_click`), question from 100 files on,
  "Öffnen mit" in the context menu, "Öffnen mit:" in the Eigenschaften window (`AppRow`). Several server files are one
  download, opened together at its end (`transfer_done`). Test: `CHALLENGER_OPEN_DRY=1` prints `OPEN [files] with app`
  instead of starting apps; `CHALLENGER_TEST_APP=/x.app CHALLENGER_TEST_LOG=/log cargo test -- --ignored opens_files_together`
- `src/app/settings_ui.rs` – settings window (app menu "Einstellungen …" ⌘-, from `mac::install`, File menu) with the tabs
  Kompression, Systemintegration, Terminal, Sprache, fstool; the ribbon's "Optionen" keeps only what belongs to the view. While a
  window opened from it (or the update window) is in front it is not `interactable`, so a click cannot raise it. Test:
  `CHALLENGER_SHOT_SETTINGS=compression|integration|terminal|language|fstool` opens a tab, `=menu` presses ⌘-, in the menu bar
  (both print the app menu's titles)
- `src/app/licenses.rs` – fstool's link in the About window and the window with the licenses of everything built in, from
  `assets/licenses/third-party.txt`. After any change of `Cargo.lock` run `python3 scripts/licenses.py` (offline; a test
  compares the versions); C code or fonts inside a new crate go into `VENDORED` there. Test: `CHALLENGER_SHOT_ABOUT=licenses`
- `src/app/remote_ui.rs` – server UI (manager dialog, nav section, file actions, transfers); child module of `app`
- `src/remote/image.rs` – disk images and drives read (and image files written) with fstool; with `device.rs` the
  only files that use fstool, and only its general entry points (`block::open_image_read_only_with_password` /
  `block::open_image`, `inspect::detect_partition_table`, `part::slice_partition`, `inspect::summary`,
  `inspect::AnyFs`, `fs::verify::verify_volume`), never a format module outside tests.
  `probe` opens an `Origin` (image file or device) once as a shared `Disk` (an encrypted image is unlocked once, the
  password is not kept; each user reads at its own position through `DiskReader`) and finds the volumes: one per readable
  partition, else the whole image. `ImageBackend` (a `Backend`) runs one volume on its own thread (fstool
  filesystems are not `Send`), every fstool call under `catch_unwind`. A drive is a `Conn` with `Source::Image`, so
  browsing, opening and copying out reuse the server machinery (virtual paths, transfers); in the window it is a drive
  under "Dieser Rechner" (`RemoteKind::Image` / `Device`), never a server. `MAC_MOUNTS` (dmg, iso, sparseimage, cdr)
  keep opening with macOS on double-click; "In Challenger einbinden" opens any `EXTENSIONS` file. Encrypted DMGs are not
  read (macOS mounts them).
  Writing (image files only, kinds in `WRITABLE`: affs, FAT, NTFS, ext2/3/4; never devices or encrypted images):
  `probe_writable` opens the file read-write (fstool locks it: one writer, no readers elsewhere; `unlocked` waits 3 s
  for a closing thread's lock). A writable volume has ONE fs thread for browsing and all transfers (`SharedFs` in the
  `ImageSpec`); `Op`s (mkdir, put = spooled temp file + `add_file`, remove, rename = copy + delete, AnyFs has no
  rename). Every fstool step is flushed at once (`step`); a failed step sets `torn` and the filesystem is opened again
  without flushing (AFFS keeps blocks of a file that did not fit in memory). `fits` refuses what has no room first
  (free space from `statfs`; AFFS has none in fstool 0.6.1, `affs_space` counts its bitmap; NTFS: unknown). After
  each change on volumes ≤ 1 GiB `Writer::check` compares `verify_volume` errors with those at opening (formats without a
  check: open afresh, list the folder); a failed check ends the thread. Quitting waits for the change being written
  (`finish_writes`, from `on_exit`). Backups: `backup` copies the image (APFS clone) to
  `~/Library/Caches/Challenger/image-backups/<name> <FNV hash of the path>/`, last 5 kept (`CHALLENGER_BACKUP_DIR`
  in tests). Check an ADF the way AmigaDOS reads it (checksums, hash buckets, bitmap) after UI tests, and only ever
  write to copies of the user's images.
- `src/remote/c64.rs` – Commodore disk and tape images (D64, G64, D71, D81, T64 …) with Sector64, a git dependency (tag in
  `Cargo.toml`; not on crates.io). `image::probe` hands them over by their extension, `Disk` holds them in memory, the volume's
  kind begins with "Commodore " (`is_kind`). Read-only at first like the others; D64 / X64 / D71 / D81 / D80 / D82 / D2M can be
  opened to write (`writable_kind`; Sector64 cannot write G64, tapes stay read-only). `C64Backend::change` is the only way to the
  file: read it again, change it in memory, check it (`faults`: no new block used twice or marked free), then write the blocks
  that differ; so no lock and no shared thread, several windows may have the image open. Names: `cbm_name` (16 characters,
  capitals), extension = type (`import`), `stored_as` tells the transfer which name a file got. Sample images:
  `CHALLENGER_MAKE_IMAGES=<dir> cargo test -- --ignored make_c64_images`. Update: change the tag, `python3 scripts/licenses.py`, `cargo test`.
- `src/app/hex_ui.rs` – hex editor for files on C64 and Amiga disks ("Im HEX-Editor öffnen" in the context menu, `hex_here`): hex on
  the left, text on the right (PETSCII / ASCII or Latin-1), up to 8 MB. Bytes are only overwritten, never added, so saving
  is `Backend::patch(path, old, new)`: C64 = Sector64's `rewrite_entry` (same blocks, same directory entry), AFFS = our own
  block patch in `image.rs` (`patch`, `affs_file`; fstool cannot write in place there): it walks the file's blocks itself,
  writes nothing unless that gives exactly what fstool reads, then only the blocks that differ (OFS: with their checksum), reads
  them back and restores them if that fails. Both refuse when the file is no longer `old`. `Backend::fixed` says why a file cannot
  be changed (locked, REL, GEOS). A disk that is only read asks "Schreiben erlauben" first (`WriteAsk::saves`), then
  `hex_poll` saves. An editor is found by image + partition + path, since the connection's number changes then. Changes not saved
  are asked about when an editor or an extra window closes, not at ⌘Q. Test: `CHALLENGER_SERVER_TEST_DO` steps `hex:Name`,
  `hexgo:<offset>`, `hextext`, `hextype:…`, `hexsave`, `hexclose` (on copies of images)
- `src/remote/device.rs` – drives macOS did not mount: `unmounted` (diskutil `-plist`, read with `imageinfo::plist`),
  `open` (the node directly if the user may read it, else `/usr/libexec/authopen -stdoutpipe`, descriptor via
  SCM_RIGHTS; macOS asks for an administrator password), `FdDevice` (whole-sector reads through a 256 KiB window).
- `src/app/image_ui.rs` – image / drive UI: opening (probe thread), password question, "Laufwerk mit Challenger lesen …"
  picker, drives in the navigation pane and on "Dieser Rechner", eject; "Schreiben erlauben …" (question with backup
  checkbox, `WriteAsk`) and "Schreibschutz einschalten" eject the image's drives and open it again
  (`reopen_image`, refused while transfers run) at the same folder (`drive_path`); "Sicherungskopien anzeigen".
  What is dropped or pasted on an image that is only read asks the same question first (`remote_ui::put_into` →
  `ask_write_for`, `Put`) and goes in when the drive is open again (`put_when_open`); never refuse silently.
- `src/app/take_out.rs` – items of an image drive as files in `~/Library/Caches/Challenger/out/<pid>-<n>` (kept a day): for a drag
  out of the window (starts when they are there and the button is still held) and after "Kopieren", so Finder, other programs and
  other windows can paste them. `taken_out` files are always copied, never moved or trashed; dropped on another folder of
  the same drive the items are moved there (`drag_home`). At most 256 MB, image drives only (not servers).
- fstool updates: read its CHANGELOG for "breaking" since the version in `Cargo.lock`, `cargo update -p fstool`, `python3 scripts/licenses.py`,
  `cargo test` (plus `cargo test -- --ignored attached_device`), compare the release binary size (with fstool 0.6.1:
  19.9 MB, 13.8 MB without). New formats come with the update (feature groups `filesystems`, `containers`, `codecs`).
  Sample images: `CHALLENGER_MAKE_IMAGES=<dir> cargo test -- --ignored make_test_images`.
- `src/update.rs` – built-in updates: the latest release from GitHub's API (`RELEASES`, JSON read with serde_json:
  `tag_name`, the asset ending in `-<ARCH>.dmg`, its `size` and `digest` "sha256:…", the "What's new" part of `body` as
  plain text, `whats_new`); DMGs only from the repository's release downloads (`DOWNLOADS`). Download with curl to
  `~/Library/Caches/Challenger/update`, mount hidden, check sha256, version and that the app satisfies the running app's
  designated requirement (same certificate), swap via `.Challenger-update.app`, unmount, delete, relaunch
  (`RELAUNCH`: an `sh` helper in a process group of its own waits for the pid to end, then `open`s the app until its
  program runs, five tries; right after the end macOS 15 on a slow Mac still counted the old app as running and nothing
  started; log `~/Library/Caches/Challenger/relaunch.log`; test `CHALLENGER_TEST_DIR=<dir> cargo test -- --ignored
  relaunch_opens_the_app`, a made-up app, not Challenger). Copies up to
  0.8.6 read `latest.txt` (version, dmg, size, sha256, notes) on the old server (`FEED`); `Challenger --publish-update
  <Challenger-X.Y.Z-ARM.dmg> [notes]` puts a bridge release there by SFTP (version without "-ARM", `bridge_version`;
  keychain internet password of the upload server; unknown host key needs `CHALLENGER_ACCEPT_KEY=<SHA256 fingerprint>`,
  then it is kept in the settings folder's `known_hosts`). UI in `src/app/update_ui.rs`; quiet check at launch (frame
  30, installed app only). Test aids: `CHALLENGER_UPDATE_URL=file:///dir/latest.json` (a release in GitHub's JSON; its
  DMGs may then be anywhere, e.g. file://), `CHALLENGER_SHOT_UPDATE=1|install` (with `CHALLENGER_SHOT_FRAME=500` for
  installs; screenshot runs never relaunch). Test with copies of the bundle signed by `scripts/sign-macos.sh`; the Intel
  build runs here under Rosetta (`arch -x86_64`).
- `src/icons.rs` – icons painted with egui `Painter`. The user's desktop is a blue folder (`desktop`, chosen in the lab) wherever a folder with a path is
  drawn: use `folder_icon` / `named_folder` in `app.rs`, not `icons::folder`. Other folders called "Desktop" stay yellow
- `src/app/motion.rs` – side panes coming and going (`motion::Pane::show` instead of `egui::SidePanel::show`, used by
  `ChallengerApp::side_panes`: `Effect::Cascade`, 530 ms, none with macOS's "Reduce motion" and on server tabs). Needs only
  egui; the lab shows all its effects. A moving pane is drawn in its final width into a layer of its own (not clickable),
  its shapes are taken back and added again shifted, faded or, via `Context::tessellate`, bent. `pane_shown` remembers what
  a closing pane shows. Test: `CHALLENGER_SHOT_PANES_AT=0..1` holds the panes there.
- `src/app/switch.rs` – files changing from one view to another (`Effect::Fly`, 340 ms, none with "Reduce motion"; used in
  `ChallengerApp::content`). Every view draws as always and notes between `Items::start` and `done` which shapes belong to
  which file (`unseen` = only its place, for files just outside); `show` keeps the last picture and mixes it file by file with
  the new view, which can be clicked at once. A new view must note its files, else they only fade. Another folder
  (`folder_key`) or a frame without the view ends it. `keep_in_view` scrolls the new view to the files that were in sight.
  Views draw only what is in the clip rect (`small_item` too: 20000 files). Test: `CHALLENGER_SHOT_VIEW_AT=0..1` holds it there,
  change the view with `CHALLENGER_SHOT_CLICK` on the ribbon's "Ansicht" tab.
- `src/app/fold.rs` – the ribbon folding and changing tabs (`fold::show` around its body in `ChallengerApp::ribbon`:
  `Effect::Slide`, 180 ms, none with "Reduce motion"; the tab stays marked until it has folded, `fold::seen`). Draws the body
  in place, takes the shapes back and moves them; which shapes belong to one button it reads from egui's widget rects of
  the pass, so the ribbon's buttons need no change. Nothing can be clicked while it folds, nor while it opens until the
  buttons are nearly there. Test: `CHALLENGER_SHOT_RIBBON_AT=0..1` holds it there. Two clicks within 0.3 s count as a
  double click anywhere in egui: on a tab that folds the ribbon again, so space test clicks on tabs.
- `src/app/unfold.rs` – branches of the navigation pane opening and closing (`Effect::Cascade`, 280 ms, none with "Reduce
  motion"). A branch is `ChallengerApp::nav_branch` (its row, the arrow turns along) and then `nav_inside` with its rows,
  which are drawn as long as it still closes. Only a branch that was clicked moves; what opens by itself is simply there. The
  same folder can be in the tree twice, so ids go by place. Rows are drawn where they belong, taken back and moved; a long
  branch moves as if it ended at the edge of the window. Test: `CHALLENGER_SHOT_TREE_AT=0..1` holds the branch clicked last
  (`CHALLENGER_SHOT_CLICK` on its arrow) there.
- `src/app/pointer.rs` – over the files of an old computer's disk (`old_disk_here`: ADF = `Kind::Amiga`, Commodore images =
  `Kind::C64`, a glowing crosshair) its pointer stands in for the arrow and turns into macOS's when the mouse leaves them
  (`POINTER` = `Effect::Morph`, 300 ms; the lab has all effects; none of it with "Reduce motion"). Text fields and the edges of columns and
  panes keep theirs, windows and menus above the files have the arrow, the change goes on unseen meanwhile. Drawn dot
  by dot for the screen: macOS enlarges every pointer by the setting `mouseDriverCursorSize`, so the picture is made that
  much smaller and whole points large, else it is blurred. A real NSCursor: `install` puts `reset_cursor_rects` around winit's
  `resetCursorRects`; outside the window `put` sets it directly while the change still runs. Pictures of the window do not
  show pointers: `CHALLENGER_POINTER_LOG=1` prints them; `POINTER_PNG=<file> cargo test effects_meet` draws all effects.
- `src/app/long_name.rs` – names too long for their room run out (more and more see-through) instead of being cut off;
  `NAMES` = `End::Extension`, 36 points: the extension stays whole (`ChallengerApp::kept_end`: not for folders, not with
  hidden extensions). Used for names in details, list, small icons, tiles, content, Quick access and the navigation pane.
- `src/app/drag.rs` – files dragged over a window (ours or from Finder): a card with the first name and the count follows
  the pointer instead of macOS's picture (`ChallengerApp::drag_effect`, after `handle_drop`, which says what is under the
  pointer); outside the window macOS draws the drag. `DRAGGING` = `Effect::Both`, 430 ms: a see-through rubber
  band ties the card to where the files are (files from Finder have none here: no band), the card springs after the pointer, the folder under it pulls (magnet); dropped, it flies
  into the icon of the folder, from which zeros and ones rise and fade (`Style::digits`) (content views, Quick access, the folder tree, the Trash, "Dieser Rechner"), into the open folder it
  fades where it is, refused it snaps back to where our drag started. Dragged items are dimmed while away (`drag_set`, `dim_dragged`).
  No jumps anywhere (test `nothing_jolts`): springs in fixed small steps, a landing goes on at the card's speed, the card and the digits are drawn as
  meshes (egui puts text on whole pixels, which trembles in slow motion), the frame around the target glides (`drag_marks`).
  Folders of the navigation pane can be dragged too (`nav_drag`; not drives): shortcuts, and folders macOS needs where they are (`fsops::stays`), are only copied
  (`mac::only_copied`, also in another window). On the right the preview / details pane takes files into the open folder and shows them (`DropDest::Pane`), the
  terminal see `term_ui.rs`. Tabs inside a folder that was moved go along (`follow`).
  None of it with "Reduce motion". The right mouse button calls our drag off (`mac::watch_drag`, polled in `moved`,
  `draggingUpdated:` and the source window's frames): AppKit cannot end a drag before the button is let go, so
  `cancel_drag` empties the drag pasteboard (nothing anywhere can take it), refuses every operation and empties its
  pictures; the card flies back. Test: `CHALLENGER_SHOT_DROP` (frames 40–100) with `CHALLENGER_SHOT_FRAME`
  (90 = over the folder, 110 / 122 = landing); a real drag (and whether Finder's pictures come back) needs the real mouse.
- `src/app/popup.rs` – windows inside a Challenger window opening and closing: `POPPING` = `Effect::Genie`, 150 ms,
  `SEE_THROUGH` 50 %, `BLUR` 7 points (chosen in the lab; "Reduce motion" = no motion, "Reduce transparency" = solid). A new
  window is made with `window(ctx, title)` in `app.rs` (its frame, no fading by egui), `shade(…)` if it needs one, and
  noted with `opens(ctx, &shown, shade)`; `ChallengerApp::windows_move` runs `Pops::frame` after all of them: takes the
  shapes back, puts them on the screen moved. A closed window's last picture plays it backwards (70 % of the time). It grows
  out of where the mouse was pressed last (within 1 s) or files were dropped (`Pops::from`), else from above.
  A window's cross pulses under the pointer (`popup::close_button`, found among egui's widgets, its lines changed; steady
  with "Reduce motion"; test: pointer with `CHALLENGER_SHOT_WHEEL="x,y,0"`). Questions that follow each other share their shade. Test: `CHALLENGER_SHOT_POPUP_AT=0..1` holds the windows there.
  The progress window is a macOS window of its own: the first time a picture of it opens that way inside the window the job
  belongs to (`progress_ui::opens_in`), then the real one stands in its place; otherwise, and when it closes, it fades
  (`mac::show_panel` / `hide_panel`). It is see-through (`mac::panel_glass`: clear NSWindow, blur by the window server with
  CGSSetWindowBackgroundBlurRadius, the private call winit's `set_blur` uses; OpenGL surface not opaque, `gl_see_through`).
  Pictures of single windows (`screencapture -l`) show grey instead of that blur, only the real screen has it.
- `src/app/glass.rs` – frosted glass, the only OpenGL of our own (`eframe::glow`, no further crate): a paint callback
  right before the window copies the picture so far at half its size, blurs it (Gaussian, across and down, only where the
  window is) into an egui texture as large as the window; a mesh with the window's shape on the screen shows it. The GL
  objects exist once (`TOOLS`, all windows share one context). `picture` gives it sharp, for `Effect::Water` (lab only).
- `src/app/film.rs` – films the window for the README: `python3 scripts/readme-gifs.py <work folder> [name …]` (release build
  first, or `CHALLENGER_APP=<program>`; needs ffmpeg, Pillow, numpy) makes `docs/effect-*.gif` from the scripts in it (`CHALLENGER_FILM=<script>`, one step
  per line). egui's clock runs in fixed steps of 1/50 s, so the motion is even however slow a frame is; real mouse and keys are
  ignored; made-up home folder on its own APFS image (`/Volumes/Challenger Demo`, ejected afterwards). The progress window
  is drawn inside the window then (`progress_ui::film`), with made-up jobs; drives of the Mac are not listed (`fsops::drives`); the
  pointer is painted from `Pointer::now`, the floppy images come from the ignored tests `film_disk_*`. `--still` = a picture to read coordinates from.
  After a change of an effect or the ribbon film again and look at the GIFs; keep each below about 3 MB (`crop`, `every`, `width`).
- Dark or light is Challenger's own setting (`dark`, dark by default), never macOS's appearance: `setup_style` sets egui's
  theme too (`set_theme`), else egui switches to its other, unstyled style when macOS changes (test `system_theme_does_not_win`).
- `examples/lab/` – the lab, a small window for trying out effects before they go into Challenger (builds in 2 s; shares
  `src/icons.rs`, `src/app/motion.rs`, `src/app/switch.rs`, `src/app/fold.rs`, `unfold.rs`, `long_name.rs`, `drag.rs`, `popup.rs`, `pointer.rs`, `view_icon.rs`, `term.rs`, `term_look.rs` and `glass.rs` by `#[path]`; their tests also run with
  `cargo test --example lab`). `main.rs`: frame, frame times, `Timing`, list of experiments
  (`trait Experiment`); `look.rs`: Challenger's colours and ribbon buttons; `window.rs`: made-up Challenger window with all
  panes and views, same sizes as in `src/app.rs`; `panes.rs` / `views.rs` / `names.rs` (long names running out
  at the end of their column, `LAB_COMPARE=0` = in the list) / `ribbon.rs` / `dragging.rs` (dragging files with the real mouse onto
  the made-up folders, or a demo: `LAB_COUNT=1..5` files, `LAB_AT` holds the demo, played frame by frame up to there; `LAB_VIEW=0` = extra large icons, `LAB_SLOW=1`, `LAB_ENDLESS=1`) /
  `tree.rs` (branches of the navigation pane opening and closing), `popups.rs` (windows opening: copy window, shortcuts, question, settings, made up in `dialogs.rs`;
  `LAB_OPEN=copy|keys|ask|settings`, `LAB_GLASS=0..90` percent see-through, negative = with the text, `LAB_BLUR=0..40` points, `LAB_TURN` degrees, `LAB_MS`): the experiments. `tree.rs` takes `LAB_LONG=1`; `pointers.rs` (the real mouse pointer, enlarged in a card; `LAB_KIND=c64`, `LAB_DOTS=n`), `symbols.rs` (symbols of the views, all looks side by side; `LAB_COMPARE=0` = the files), `terminals.rs` (the terminal as a third pane on the right with a real shell, in made-up folders in the temporary folder; `LAB_EFFECT=0..2` = look of the three letters, `LAB_SIZE=0..2`, `LAB_HEAD`, `LAB_SKIN`, `LAB_FOLDER=1`, `LAB_TYPE`, `LAB_APPLY=1`, `LAB_FOLLOW=1`; with `LAB_SHOT` always `HOME=<scratch folder>`), `desktops.rs` (the folder "Desktop" in blue, five looks; `LAB_COMPARE=0` = the files). Tests: `LAB_TAB=0..10` (the order in `main.rs`, 9 by default), `LAB_WAIT=secs` before the picture, `LAB_SHOT=out.png` with `LAB_EFFECT=n`, `LAB_AT=0..1` (held
  there), `LAB_FROM` / `LAB_TO` (views in ribbon order, or ribbon tabs), `LAB_RIGHT=details`, `LAB_LIGHT=1`; `LAB_BENCH=1` plays every
  effect and prints the frame times.
- `assets/logo.png` – wordmark (1200 px) for the About and Keyboard shortcuts windows (`ChallengerApp::logo`: scaled on
  the CPU to exactly the pixels it covers; scaled by the GPU it broke up on screens without Retina); `docs/logo.png`
  (original) for the README. `CHALLENGER_SHOT_ZOOM=0.5` draws a Retina window at one pixel per point
- `src/textfile.rs` – bytes of a text file as text for the preview and details panes: UTF-16 with its mark, UTF-8, CP437 for
  `.nfo` / `.diz` (their frames and blocks), else Windows-1252. The preview (`text_preview`) fits an NFO's font to the pane, wraps
  `.txt` / `.md` and reads only the first 20,000 bytes, in every frame
- `src/app/view_icon.rs` – symbols of the eight views in the ribbon's "Layout" (`LAYOUT` = `Look::Grid`, chosen in the lab), on
  a grid of 16 × 16 whole points
- `src/app/term.rs` – a terminal of our own (screen parsed by the crate `vt100`): the user's login shell on a pty, one thread
  reads, one writes; screen, keys, mouse and marking in `Term::show`. `Filter` adds what `vt100` lacks (REP, the old line
  characters). `go_to` types `cd '…'` at the prompt; refused while a program runs (`tcgetpgrp`) and for names with control
  characters, which the shell would take for keys even within quotes. Where the shell is comes from the kernel (`folder`), so
  nothing has to be set up in it. Output cannot reach the clipboard (OSC 52 ignored). A line too long for the pane stays one
  line (`lines` joins the rows `vt100` broke it into): the view moves to the side (trackpad, bar below, along with the cursor
  while typing) and lines that go on get dark at the edge (`darken`), as do the first and last ones when there are more above (`more_above`) or below; full-screen programs are shown as they are. `vt100` cuts lines when
  it gets narrower, so `printed_again` prints everything anew into a screen of the new size (when the mouse is let go). The shell
  hears of a new width only when that does not break the command being typed anew (`breaks_anew`) and not between the end of a
  command and the prompt (at most 0.3 s), else zsh and bash draw it
  in the wrong rows. `Answers::floor` keeps what was there before `clear` out of sight. `ls` is in colours (`CLICOLOR`, `LSCOLORS`,
  unless the user has set them). The prompt is only ">" (`command`): zsh reads start files of ours (`ZDOTDIR`, written to
  `terminal/` in the settings folder), which read the user's own first and then set it before every command; bash gets it
  through `PROMPT_COMMAND`, fish with `-C`; the user's files are never changed. It is printed in a marker colour (`PROMPT_MARK`)
  and drawn in `Colors::prompt`: green while the shell is in the open folder, all of them at once. `Filter` adds a background that is
  never drawn, the number of the folder it was printed in: with the mouse over a ">" `Term::over` is that folder (hint). The block cursor fades
  (`fade`, 25 frames a second, for a minute after the last key; steady with "Reduce motion"). Dropped, it sends SIGHUP several times: right between fork and exec a signal is lost
- `src/app/term_ui.rs` – the terminal as third pane on the right (`Pane::Terminal`, a `motion::Pane` and width of its own, also on
  server tabs), with "Folgen" (setting `terminal_follow`) and "Im Ordner anwenden", chosen in the lab. How it looks is in `term_look.rs`: three font sizes to
  tick (`SIZES`, `LETTERS`; setting `terminal_font`) and four designs (`Skin`, black by default; settings tab "Terminal", setting `terminal_design`),
  the same in all windows. One per window; the shell starts
  when the pane is first shown, runs on while it is closed, ends with the window (`terminal_keeps_open` asks while a
  program runs; ⌘Q does not ask). While it has the keyboard `terminal_keys` takes the keys out of egui's input at the start of the frame, so
  no shortcut or question acts on them too; only ⌘N, ⌘W, ⌘F1, ⌘, and ⌘Q stay Challenger's. Focus: `Memory::has_focus`, not
  `Response::has_focus` (false in a window behind others, as all test windows are). Test, always with `HOME=<scratch folder>`:
  `CHALLENGER_SHOT_PANE=terminal` + `CHALLENGER_SHOT_TYPE` / `_PRESS=enter`, `CHALLENGER_SHOT_FOCUS=1` (as if in front: full cursor), `CHALLENGER_SHOT_TERMINAL_ASK=1` (question at frame 150),
  `CHALLENGER_WINDOWS_DO` steps `term:<window>:<line>` (prints `TERMINAL …`), `termend:<window>`.
  Files dragged over it (`terminal_offers`): above "In „x“ ablegen" (`DropDest::Dir` of the shell's folder, with the folder icon they fly into), below
  "Pfad eintippen"; files that are there already can only be typed
- `src/app/term_files.rs` – which file a text in the terminal names (`Finder`, on a thread, one question at a time): `Term::spot` is what the mouse
  is over with where it was printed (folder of the prompt above, the command's arguments, "dir:" headings of `ls`), the longest name in those folders or path
  around it wins. The answer (`Term::named`) is underlined, and pressing it sets `Term::pulled` instead of marking text (⌥ marks), then `side_press` like a row of
  the navigation pane. Not in full-screen programs. Test: `CHALLENGER_SHOT_PANE=terminal` + `_TYPE="ls -1"` `_PRESS=enter` + `CHALLENGER_SHOT_DRAG` from a name
- `src/i18n.rs` – translations

## Conventions

- UI strings are written in **German** in code and wrapped in `t("…")`.
  Every new string needs an English pair in `PAIRS` in `src/i18n.rs`; the
  language follows the system locale.
- UI changes are triggered via `Action` and handled in `ChallengerApp::handle`.
- Screenshot test aids: `--screenshot out.png` plus `CHALLENGER_SHOT_*` env vars
  (e.g. `CHALLENGER_SHOT_SYSINT`, `CHALLENGER_SHOT_KEYS`, `CHALLENGER_SHOT_ABOUT`, `CHALLENGER_SHOT_REVEAL=path`) open dialogs or
  trigger actions at fixed frames (`CHALLENGER_SHOT_LIGHT` = light mode, any value, even empty). `CHALLENGER_AE_LOG=file` logs Apple events.
  `CHALLENGER_SHOT_PANE=details|preview|terminal` opens a pane, `CHALLENGER_SHOT_VIEW=xl|large|medium|tiles|content` sets the view, `CHALLENGER_SHOT_SIZE=WxH` sets the window size (the screen may
  limit it), `CHALLENGER_SHOT_WHEEL="x,y,dy[,frame]"` scrolls at frames 60 and 90 (or that one), `CHALLENGER_SHOT_CLICK="x,y;…"` clicks at frames 30, 50, 70 …
  (`r` before a point = right-click), `CHALLENGER_SHOT_PRESS="down;shift+down;…"` presses keys every 5 frames from frame 80
  (down, up, home, end, enter, delete, escape), `CHALLENGER_SHOT_TYPE=text` types at frame 40, `CHALLENGER_SHOT_OPEN=path` double-clicks it at frame 10,
  `CHALLENGER_SHOT_IMAGE=path` opens a disk image in Challenger at frame 10 (`CHALLENGER_SHOT_IMAGE_PASS` = its password;
  `CHALLENGER_SHOT_IMAGE_WRITE=1` opens it to write after a backup, `=ask` shows "Schreiben erlauben" at frame 120),
  `CHALLENGER_SHOT_DEVICES` opens the "Laufwerk mit Challenger lesen" picker (list after ~200 frames; test a device with
  `hdiutil attach -imagekey diskimage-class=CRawDiskImage -nomount <img>`, it belongs to the user, so no authopen),
  `CHALLENGER_AUTHOPEN=<program>` replaces authopen in debug builds; `CHALLENGER_SERVER_TEST_DO` steps also run on such drives,
  `CHALLENGER_SHOT_MENU_ABOUT` chooses the app menu's "About Challenger" item, `CHALLENGER_SHOT_QUIT` quits at frame 60 like
  "Challenger beenden" (`mac::quit` queues terminate:, called inside a frame winit would panic and abort; only with
  `--screenshot`, an idle window draws no frames; `on_exit` runs),
  `CHALLENGER_SHOT_DROP="x,y;/path/a|/path/b"` drags the files over x,y from frame 40 and drops them at frame 100 (prints `DROP …`).
  `CHALLENGER_SHOT_DRAG="x,y;x2,y2"` drags the item at x,y and drops it on x2,y2 in the window, again and again (prints `DRAG …`, `DROP …`). Test runs
  never start a real AppKit drag: it follows the user's mouse and would drop the files wherever that is.
  For the user to try: `open -n --env CHALLENGER_LABEL=TEST --env CHALLENGER_DRAG_LOG=1 --stderr <file> dist/Challenger.app` puts TEST into
  the window titles (the installed Challenger usually runs too and looks the same) and logs real drags.
  `CHALLENGER_DESKTOP=1` turns the desktop double-click on for one run without
  touching the setting; `CHALLENGER_SHOT_SYSINT=desktop` shows the dialog with it on.
  `CHALLENGER_DOCKMENU=n[@secs]` prints the Dock menu to stderr and picks item n
  (the Dock itself cannot be scripted). Recent folders: `ordner-zuletzt.txt` in the settings folder.
- `CHALLENGER_CONFIG_DIR=dir` uses another settings folder (tests must not touch the real `server.txt` / `known_hosts`).
- `CHALLENGER_LAUNCH_AGENTS_DIR=dir` replaces ~/Library/LaunchAgents (tests must not create a real login item);
  `CHALLENGER_WINDOW_LOG=0,1,30` prints the window state (visible, minimized, alpha) at those frames.
- Servers: `CHALLENGER_SERVER_TEST=sftp://user@127.0.0.1:port` + `CHALLENGER_SERVER_TEST_PASS` opens the manager
  filled in; `CHALLENGER_SERVER_TEST_CONNECT=1` connects (trusts the key only for 127.0.0.1; `=ask` shows the question);
  `CHALLENGER_SERVER_TEST_DO="newfolder;rename:X;upload:/path;select:name;copy;download:/dir;delete;open:name"` runs steps
  (`download` = "Einfügen" there; `drive:Name.adf` = go to that image drive, `allow` = yes to "Schreiben erlauben"). With `copy` / `cut` always set `CHALLENGER_PASTEBOARD=name`: a clipboard of its own instead of the user's.
  `CHALLENGER_SERVER_TEST_KEY=auto|<file>` logs in with an SSH key (`_PASS` = passphrase); `CHALLENGER_SERVER_TEST_PICK=1`
  opens the key file panel after 2 s (blocks). `CHALLENGER_SSH_DIR` replaces ~/.ssh – with `SSH_AUTH_SOCK` pointing to
  the test agent, tests never touch the user's own keys or agent.
- Throwaway test servers: `scripts/remote-test-servers.py <dir>` (needs `asyncssh`, `pyftpdlib` in a venv) starts
  SFTP, SSH without SFTP (SCP), FTP, FTPS and key-only SFTP / SCP (like Home Assistant) on 127.0.0.1, makes test keys
  and its own ssh-agent, and prints `CHALLENGER_TEST_*` variables; with those set (and `SSH_AUTH_SOCK=$CHALLENGER_TEST_AGENT`),
  `cargo test -- --ignored remote::live` runs the live tests (the keychain test adds and removes two test items).
- README avoids naming the other operating system the look is based on.
