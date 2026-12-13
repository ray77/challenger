# Challenger

Explorer-style file manager for macOS, written in Rust with egui/eframe (glow).
macOS only (`main.rs` has a `compile_error!` for other targets).

Repo: https://github.com/ray77/challenger (private, branch `main`, tags `vX.Y.Z`).

## Build & run

```sh
cargo build                              # debug (deps optimised, see Cargo.toml)
./target/debug/Challenger [folder]       # start, optionally in a folder
./scripts/bundle-macos.sh                # release → dist/Challenger.app (signed, stable local cert)
./scripts/dmg-macos.sh                   # → dist/Challenger-<version>.dmg
./scripts/publish-update.sh [notes.txt]  # upload the DMG + latest.txt to the update server (SFTP, password from keychain)
```

`target/`, `shots/`, `dist/` are git-ignored.

## Release

Every release goes to GitHub **and** to the update server (installed copies only see what is on the server):

1. Bump `version` in `Cargo.toml` (+ `Cargo.lock` via `cargo build`), commit, push, tag `vX.Y.Z`, push the tag.
2. Build the DMG: `./scripts/bundle-macos.sh && ./scripts/dmg-macos.sh`. If the user's Challenger runs from
   `dist/Challenger.app`, don't overwrite it: build a staged bundle (same steps as `bundle-macos.sh`, signed with
   `scripts/sign-macos.sh`) and make the DMG from that; copy it into `dist/` after the user quit the app.
3. `gh release create vX.Y.Z dist/Challenger-X.Y.Z.dmg --title "Challenger X.Y.Z" --notes-file <notes.md>`
4. `./scripts/publish-update.sh <notes.txt>` (plain text, shown in the update window). It also deletes release DMGs
   older than the previous one, so only the new and the previous release stay on the server.
5. Check: `curl -s https://arcade4ever.net/challenger-release-88438843/latest.txt` shows the new version and the
   DMG's sha256.

## Layout

- `src/main.rs` – entry, CLI args (`--screenshot <png>`, `--hidden` = start without a window, start folder), viewport setup
- `src/app.rs` – the whole UI and app state (`ChallengerApp`, `Action` enum, dialogs)
- `src/mac.rs` – AppKit / Apple events (`odoc`, `mvis` reveal; since macOS 27 "Show in Finder" arrives as `odoc` with the
  file), NSFileViewer default (global = bundle id; the Dock reads `com.apple.dock` NSFileViewer as the app's *path*, once
  per Dock process, so `sync_dock_viewer` writes the path there and `restart_dock` restarts it; macOS sends nothing when
  the Dock reveals Challenger itself), Finder integration, hide-on-close (`hide_window` / `show_window`, Dock reopen handler added
  to winit's delegate), files on the clipboard (NSPasteboard file URLs, `disk_path` turns decomposed names back into the
  stored spelling), drag source (`start_drag`, NSDraggingSession) and `draggingUpdated:` added to winit's view (winit only
  reports dropped files, so the drop position comes from `mouse_in_view`; drop targets are collected per frame in `drop_zones`),
  start at login (`set_login_item`: LaunchAgent `com.syntheticdevelopment.challenger.login` in ~/Library/LaunchAgents runs the
  installed app's program with `--hidden`; read at the next login, off = file deleted, never `launchctl bootout`, which would
  also end a Challenger it started; `sync_login_item` points it at the running app's copy at frame 30). `--hidden`: window
  transparent in frame 0 (eframe shows it after the first frame), hidden in frame 1, repaints until frame 31 so the frame-30
  jobs run; quits if Challenger is already open
- `src/desktop.rs` – event tap + Accessibility: double-click on a desktop folder opens Challenger (setting `desktop_folders`, one process holds `desktop.lock`)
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
- `src/remote/device.rs` – drives macOS did not mount: `unmounted` (diskutil `-plist`, read with `imageinfo::plist`),
  `open` (the node directly if the user may read it, else `/usr/libexec/authopen -stdoutpipe`, descriptor via
  SCM_RIGHTS; macOS asks for an administrator password), `FdDevice` (whole-sector reads through a 256 KiB window).
- `src/app/image_ui.rs` – image / drive UI: opening (probe thread), password question, "Laufwerk mit Challenger lesen …"
  picker, drives in the navigation pane and on "Dieser Rechner", eject; "Schreiben erlauben …" (question with backup
  checkbox, `WriteAsk`) and "Schreibschutz einschalten" eject the image's drives and open it again
  (`reopen_image`, refused while transfers run) at the same folder (`drive_path`); "Sicherungskopien anzeigen".
- fstool updates: read its CHANGELOG for "breaking" since the version in `Cargo.lock`, `cargo update -p fstool`,
  `cargo test` (plus `cargo test -- --ignored attached_device`), compare the release binary size (with fstool 0.6.1:
  19.9 MB, 13.8 MB without). New formats come with the update (feature groups `filesystems`, `containers`, `codecs`).
  Sample images: `CHALLENGER_MAKE_IMAGES=<dir> cargo test -- --ignored make_test_images`.
- `src/update.rs` – built-in updates: `latest.txt` (version, dmg, size, sha256, notes) in the release folder (`FEED`,
  HTTPS); download with curl to `~/Library/Caches/Challenger/update`, mount hidden, check sha256, version and that the
  app satisfies the running app's designated requirement (same certificate), swap via `.Challenger-update.app`, unmount,
  delete, relaunch. `Challenger --publish-update <dmg> [notes]` uploads by SFTP (keychain internet password of the upload
  server; unknown host key needs `CHALLENGER_ACCEPT_KEY=<SHA256 fingerprint>`, then it is kept in the settings folder's
  `known_hosts`) and deletes release DMGs older than the previous one (`prune_releases`). UI in `src/app/update_ui.rs`; quiet check at launch (frame 30, installed app only). Test aids:
  `CHALLENGER_UPDATE_URL=file:///dir/` (local feed), `CHALLENGER_SHOT_UPDATE=1|install` (with `CHALLENGER_SHOT_FRAME=500`
  for installs; screenshot runs never relaunch). Test with copies of the bundle signed by `scripts/sign-macos.sh`.
- `src/icons.rs` – icons painted with egui `Painter`
- `assets/logo.png` – wordmark (1200 px) for the About and Keyboard shortcuts windows; `docs/logo.png` (original) for the README
- `src/i18n.rs` – translations

## Conventions

- UI strings are written in **German** in code and wrapped in `t("…")`.
  Every new string needs an English pair in `PAIRS` in `src/i18n.rs`; the
  language follows the system locale.
- UI changes are triggered via `Action` and handled in `ChallengerApp::handle`.
- Screenshot test aids: `--screenshot out.png` plus `CHALLENGER_SHOT_*` env vars
  (e.g. `CHALLENGER_SHOT_SYSINT`, `CHALLENGER_SHOT_KEYS`, `CHALLENGER_SHOT_ABOUT`, `CHALLENGER_SHOT_REVEAL=path`) open dialogs or
  trigger actions at fixed frames (`CHALLENGER_SHOT_LIGHT` = light mode, any value, even empty). `CHALLENGER_AE_LOG=file` logs Apple events.
  `CHALLENGER_SHOT_PANE=details|preview` opens a pane, `CHALLENGER_SHOT_VIEW=xl|large|medium|tiles|content` sets the view, `CHALLENGER_SHOT_SIZE=WxH` sets the window size (the screen may
  limit it), `CHALLENGER_SHOT_WHEEL="x,y,dy"` scrolls at frames 60 and 90, `CHALLENGER_SHOT_CLICK="x,y;…"` clicks at frames 30, 50, 70 …
  (`r` before a point = right-click), `CHALLENGER_SHOT_PRESS="down;shift+down;…"` presses keys every 5 frames from frame 80
  (down, up, home, end, enter, delete), `CHALLENGER_SHOT_TYPE=text` types at frame 40, `CHALLENGER_SHOT_OPEN=path` double-clicks it at frame 10,
  `CHALLENGER_SHOT_IMAGE=path` opens a disk image in Challenger at frame 10 (`CHALLENGER_SHOT_IMAGE_PASS` = its password;
  `CHALLENGER_SHOT_IMAGE_WRITE=1` opens it to write after a backup, `=ask` shows "Schreiben erlauben" at frame 120),
  `CHALLENGER_SHOT_DEVICES` opens the "Laufwerk mit Challenger lesen" picker (list after ~200 frames; test a device with
  `hdiutil attach -imagekey diskimage-class=CRawDiskImage -nomount <img>`, it belongs to the user, so no authopen),
  `CHALLENGER_AUTHOPEN=<program>` replaces authopen in debug builds; `CHALLENGER_SERVER_TEST_DO` steps also run on such drives,
  `CHALLENGER_SHOT_MENU_ABOUT` chooses the app menu's "About Challenger" item, `CHALLENGER_SHOT_QUIT` quits at frame 60 like
  "Challenger beenden" (`mac::quit` queues terminate:, called inside a frame winit would panic and abort; only with
  `--screenshot`, an idle window draws no frames; `on_exit` runs),
  `CHALLENGER_SHOT_DROP="x,y;/path/a|/path/b"` drags the files over x,y from frame 40 and drops them at frame 100 (prints `DROP …`).
  A real drag out of the window cannot be simulated (AppKit follows the real mouse).
  `CHALLENGER_DESKTOP=1` turns the desktop double-click on for one run without
  touching the setting; `CHALLENGER_SHOT_SYSINT=desktop` shows the dialog with it on.
  `CHALLENGER_DOCKMENU=n[@secs]` prints the Dock menu to stderr and picks item n
  (the Dock itself cannot be scripted). Recent folders: `ordner-zuletzt.txt` in the settings folder.
- `CHALLENGER_CONFIG_DIR=dir` uses another settings folder (tests must not touch the real `server.txt` / `known_hosts`).
- `CHALLENGER_LAUNCH_AGENTS_DIR=dir` replaces ~/Library/LaunchAgents (tests must not create a real login item);
  `CHALLENGER_WINDOW_LOG=0,1,30` prints the window state (visible, minimized, alpha) at those frames.
- Servers: `CHALLENGER_SERVER_TEST=sftp://user@127.0.0.1:port` + `CHALLENGER_SERVER_TEST_PASS` opens the manager
  filled in; `CHALLENGER_SERVER_TEST_CONNECT=1` connects (trusts the key only for 127.0.0.1; `=ask` shows the question);
  `CHALLENGER_SERVER_TEST_DO="newfolder;rename:X;upload:/path;select:name;copy;download:/dir;delete;open:name"` runs steps.
  `CHALLENGER_SERVER_TEST_KEY=auto|<file>` logs in with an SSH key (`_PASS` = passphrase); `CHALLENGER_SERVER_TEST_PICK=1`
  opens the key file panel after 2 s (blocks). `CHALLENGER_SSH_DIR` replaces ~/.ssh – with `SSH_AUTH_SOCK` pointing to
  the test agent, tests never touch the user's own keys or agent.
- Throwaway test servers: `scripts/remote-test-servers.py <dir>` (needs `asyncssh`, `pyftpdlib` in a venv) starts
  SFTP, SSH without SFTP (SCP), FTP, FTPS and key-only SFTP / SCP (like Home Assistant) on 127.0.0.1, makes test keys
  and its own ssh-agent, and prints `CHALLENGER_TEST_*` variables; with those set (and `SSH_AUTH_SOCK=$CHALLENGER_TEST_AGENT`),
  `cargo test -- --ignored remote::live` runs the live tests (the keychain test adds and removes two test items).
- README avoids naming the other operating system the look is based on.
