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
```

`target/`, `shots/`, `dist/` are git-ignored.

## Layout

- `src/main.rs` – entry, CLI args (`--screenshot <png>`, start folder), viewport setup
- `src/app.rs` – the whole UI and app state (`ChallengerApp`, `Action` enum, dialogs)
- `src/mac.rs` – AppKit / Apple events (`odoc`, `mvis` reveal), NSFileViewer default, Finder integration,
  hide-on-close (`hide_window` / `show_window`, Dock reopen handler added to winit's delegate)
- `src/desktop.rs` – event tap + Accessibility: double-click on a desktop folder opens Challenger (setting `desktop_folders`, one process holds `desktop.lock`)
- `src/fsops.rs` – file operations; `src/compress.rs` – ZIP / 7-Zip
- `src/icons.rs` – icons painted with egui `Painter`
- `src/i18n.rs` – translations

## Conventions

- UI strings are written in **German** in code and wrapped in `t("…")`.
  Every new string needs an English pair in `PAIRS` in `src/i18n.rs`; the
  language follows the system locale.
- UI changes are triggered via `Action` and handled in `ChallengerApp::handle`.
- Screenshot test aids: `--screenshot out.png` plus `CHALLENGER_SHOT_*` env vars
  (e.g. `CHALLENGER_SHOT_SYSINT`, `CHALLENGER_SHOT_REVEAL=path`) open dialogs or
  trigger actions at fixed frames. `CHALLENGER_AE_LOG=file` logs Apple events.
  `CHALLENGER_DESKTOP=1` turns the desktop double-click on for one run without
  touching the setting; `CHALLENGER_SHOT_SYSINT=desktop` shows the dialog with it on.
  `CHALLENGER_DOCKMENU=n[@secs]` prints the Dock menu to stderr and picks item n
  (the Dock itself cannot be scripted). Recent folders: `ordner-zuletzt.txt` in the settings folder.
- README avoids naming the other operating system the look is based on.
