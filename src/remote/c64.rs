//! Disk images of the Commodore 64 and its relatives, read with Sector64
//! (https://github.com/gsargent70/Sector64): D64, G64 and X64 (1541), D71
//! (1571), D81 (1581), D80 / D82 (8050 / 8250), D2M (CMD FD-2000, with its
//! subfolders) and T64 tapes. Shown as drives like the images fstool reads
//! (`image.rs`), read-only.
//!
//! This is the only file that uses Sector64. An image is small (at most
//! `MAX_SIZE`): it is read into memory once, and so are its files. They are
//! named like on the Commodore with the type as extension ("NAME.prg"); a
//! relative file is its records one after another, a GEOS file a CVT.

use super::backend::{Backend, Error, Progress, RemoteEntry, Result};
use super::image::{OpenError, Volume};
use crate::i18n::{t, tf};
use sector64::directory::FileType;
use sector64::geometry::Geometry;
use sector64::{petscii, Entry};
use std::io::{Read, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};

pub const EXTENSIONS: &[&str] = &["d64", "g64", "x64", "d71", "d81", "d80", "d82", "d2m", "t64"];

/// Larger than every image Sector64 knows (a D2M has 1.6 MB, tapes are small).
pub const MAX_SIZE: u64 = 16 << 20;

/// Folders inside each other on a CMD disk.
const DEPTH: usize = 16;

/// `Volume::kind` of the images read here begins with it.
const MAKER: &str = "Commodore ";

pub fn is_kind(kind: &str) -> bool {
    kind.starts_with(MAKER)
}

/// What is in an image.
struct Content {
    kind: String,
    /// Bytes in all and free (disks).
    space: Option<(u64, u64)>,
    files: Vec<File>,
}

struct File {
    /// "/NAME.prg"
    path: String,
    /// `None`: a folder.
    data: Option<std::result::Result<Vec<u8>, String>>,
    size: u64,
}

fn open_error(e: &sector64::Error) -> OpenError {
    OpenError::Failed(match e {
        sector64::Error::UnknownImageSize(_) | sector64::Error::InvalidContainer => t("Das Image ist beschädigt oder wird nicht unterstützt.").to_string(),
        e => tf("Das Image ist beschädigt: {}", &[e]),
    })
}

/// The name as shown: graphics become "·" (Sector64's "." would hide a file
/// that begins with one), "/" (which separates folders here) becomes "-".
fn shown(raw: &[u8]) -> String {
    let end = raw.iter().position(|b| *b == petscii::PAD).unwrap_or(raw.len());
    let name: String = raw[..end]
        .iter()
        .map(|&b| match petscii::char_of(b) {
            '.' if b != b'.' => '·',
            '/' => '-',
            c => c,
        })
        .collect();
    let name = name.trim();
    if name.is_empty() { "·".into() } else { name.into() }
}

/// `dir`/`name`.`ext`, or "name (2).ext" if it is taken.
fn free_path(files: &[File], dir: &str, name: &str, ext: &str) -> String {
    let dot = if ext.is_empty() { "" } else { "." };
    (1..)
        .map(|n| super::join(dir, &if n == 1 { format!("{name}{dot}{ext}") } else { format!("{name} ({n}){dot}{ext}") }))
        .find(|p| !files.iter().any(|f| f.path == *p))
        .expect("a free name")
}

fn add(files: &mut Vec<File>, path: String, data: std::result::Result<Vec<u8>, String>) {
    let size = data.as_ref().map_or(0, |d| d.len() as u64);
    files.push(File { path, data: Some(data), size });
}

fn add_entries(disk: &sector64::Disk, entries: Vec<Entry>, dir: &str, above: &mut Vec<(u8, u8)>, files: &mut Vec<File>) {
    for e in entries {
        let name = shown(&e.name_raw);
        if disk.is_subdirectory(&e) {
            let path = free_path(files, dir, &name, "");
            files.push(File { path: path.clone(), data: None, size: 0 });
            let at = (e.first_track, e.first_sector);
            // A damaged disk may have a folder inside itself.
            if above.len() < DEPTH && !above.contains(&at) {
                above.push(at);
                add_entries(disk, disk.subdirectory(&e), &path, above, files);
                above.pop();
            }
            continue;
        }
        let member = disk.archive_member(&e).map(|m| m.data).map_err(|e| e.to_string());
        // Lines and pictures drawn in the directory, without a file behind them.
        if e.file_type == FileType::Del && member.as_ref().map_or(true, |d| d.is_empty()) {
            continue;
        }
        let ext = match e.file_type {
            FileType::Other(5) => "cbm",
            FileType::Other(_) => "",
            _ if disk.is_geos_file(&e) => "cvt",
            kind => kind.mnemonic(),
        };
        let path = free_path(files, dir, &name, ext);
        add(files, path, member);
    }
}

fn parse(bytes: Vec<u8>) -> std::result::Result<Content, OpenError> {
    let mut files = vec![];
    if bytes.starts_with(b"C64") {
        for f in sector64::parse_t64(&bytes).map_err(|e| open_error(&e))? {
            let raw: Vec<u8> = f.name.bytes().collect();
            let path = free_path(&files, "/", &shown(&raw), "prg");
            add(&mut files, path, Ok(f.data));
        }
        return Ok(Content { kind: format!("{MAKER}T64"), space: None, files });
    }
    let disk = sector64::Disk::load(bytes).map_err(|e| open_error(&e))?;
    let drive = match disk.geometry() {
        Geometry::Cbm1541 { .. } => "1541",
        Geometry::Cbm1571 => "1571",
        Geometry::Cbm1581 => "1581",
        Geometry::Cbm8050 => "8050",
        Geometry::Cbm8250 => "8250",
        Geometry::CmdNative { .. } => "CMD",
    };
    let entries = disk.directory().map_err(|e| open_error(&e))?;
    add_entries(&disk, entries, "/", &mut vec![], &mut files);
    let free = disk.blocks_free().ok().map(|b| b as u64 * 256);
    let space = free.map(|free| (disk.geometry().total_blocks() as u64 * 256, free));
    Ok(Content { kind: format!("{MAKER}{drive}"), space, files })
}

/// `parse` that survives a mistake in it on a damaged image.
fn read_content(bytes: Vec<u8>) -> std::result::Result<Content, OpenError> {
    catch_unwind(AssertUnwindSafe(|| parse(bytes))).unwrap_or_else(|_| Err(OpenError::Failed(t("Das Image ist beschädigt oder wird nicht unterstützt.").to_string())))
}

/// The one volume of the image.
pub fn volume(bytes: &[u8]) -> std::result::Result<Volume, OpenError> {
    let content = read_content(bytes.to_vec())?;
    Ok(Volume { partition: None, kind: content.kind, label: None, size: bytes.len() as u64 })
}

pub struct C64Backend(Content);

impl C64Backend {
    pub fn open(bytes: Vec<u8>) -> std::result::Result<C64Backend, OpenError> {
        read_content(bytes).map(C64Backend)
    }
}

fn read_only<T>() -> Result<T> {
    Err(Error::Other(t("Das Laufwerk kann nur gelesen werden.").to_string()))
}

impl Backend for C64Backend {
    fn kind(&self) -> &'static str {
        "Image"
    }

    fn home(&mut self) -> Result<String> {
        Ok("/".into())
    }

    fn list(&mut self, dir: &str) -> Result<Vec<RemoteEntry>> {
        let dir = if dir == "/" { "" } else { dir.trim_end_matches('/') };
        if !dir.is_empty() && !self.0.files.iter().any(|f| f.path == dir && f.data.is_none()) {
            return Err(Error::Other(tf("\"{}\" wurde nicht gefunden.", &[&dir])));
        }
        let inside = self.0.files.iter().filter_map(|f| Some((f, f.path.strip_prefix(dir)?.strip_prefix('/')?)));
        let entries = inside.filter(|(_, name)| !name.contains('/'));
        Ok(entries.map(|(f, name)| RemoteEntry { name: name.into(), is_dir: f.data.is_none(), is_link: false, size: f.size, modified: None }).collect())
    }

    fn mkdir(&mut self, _path: &str) -> Result<()> {
        read_only()
    }

    fn rename(&mut self, _from: &str, _to: &str) -> Result<()> {
        read_only()
    }

    fn remove_file(&mut self, _path: &str) -> Result<()> {
        read_only()
    }

    fn remove_dir(&mut self, _path: &str) -> Result<()> {
        read_only()
    }

    fn download(&mut self, remote: &str, out: &mut dyn Write, progress: Progress) -> Result<()> {
        let data = self.0.files.iter().find(|f| f.path == remote).and_then(|f| f.data.as_ref());
        match data {
            Some(Ok(data)) => super::backend::pump(&mut data.as_slice(), out, None, progress).map(|_| ()),
            Some(Err(e)) => Err(Error::Other(tf("Lesefehler: {}", &[e]))),
            None => Err(Error::Other(tf("\"{}\" wurde nicht gefunden.", &[&remote]))),
        }
    }

    fn upload(&mut self, _input: &mut dyn Read, _size: u64, _remote: &str, _progress: Progress) -> Result<()> {
        read_only()
    }

    fn alive(&mut self) -> bool {
        true
    }

    fn space(&mut self) -> Option<(u64, u64)> {
        self.0.space
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector64::{Disk, ImportFile};

    fn names(b: &mut C64Backend, dir: &str) -> Vec<(String, u64)> {
        b.list(dir).unwrap().into_iter().map(|e| (e.name, e.size)).collect()
    }

    fn get(b: &mut C64Backend, path: &str) -> Result<Vec<u8>> {
        let mut out = vec![];
        b.download(path, &mut out, &mut |_| true).map(|()| out)
    }

    #[test]
    fn disks() {
        let long: Vec<u8> = (0..40_000u32).map(|i| (i * 7 % 251) as u8).collect();
        for (mut disk, kind, blocks) in [
            (Disk::format("SPIELE", "64"), "Commodore 1541", 683),
            (Disk::format_d71("SPIELE", "71"), "Commodore 1571", 1366),
            (Disk::format_d81("SPIELE", "81"), "Commodore 1581", 3200),
        ] {
            disk.write_file("LADER", FileType::Prg, b"\x01\x08hallo").unwrap();
            disk.write_file("A/B", FileType::Seq, &long).unwrap();
            let bytes = disk.image_bytes().to_vec();
            assert_eq!(volume(&bytes).unwrap().kind, kind);
            assert!(is_kind(kind) && !is_kind("affs"));
            let mut b = C64Backend::open(bytes).unwrap();
            assert_eq!(names(&mut b, "/"), [("LADER.prg".into(), 7), ("A-B.seq".into(), 40_000)], "{kind}");
            assert_eq!(get(&mut b, "/LADER.prg").unwrap(), b"\x01\x08hallo");
            assert_eq!(get(&mut b, "/A-B.seq").unwrap(), long);
            assert!(get(&mut b, "/fehlt.prg").is_err() && b.list("/fehlt").is_err());
            let (all, free) = b.space().unwrap();
            assert!(all == blocks * 256 && free < all && free > 0, "{kind}: {free} of {all}");
            assert!(b.remove_file("/LADER.prg").is_err() && b.mkdir("/X").is_err());
        }
    }

    #[test]
    fn tape() {
        let file = |name: &str, data: &[u8]| ImportFile { name: name.into(), file_type: FileType::Prg, data: data.to_vec(), record_len: 0 };
        // Two of the same name: both are there.
        let t64 = sector64::container::write_t64(&[file("SPIEL", b"\x01\x08eins"), file("SPIEL", b"\x01\x08zwei")]);
        assert_eq!(volume(&t64).unwrap().kind, "Commodore T64");
        let mut b = C64Backend::open(t64).unwrap();
        assert_eq!(names(&mut b, "/"), [("SPIEL.prg".into(), 6), ("SPIEL (2).prg".into(), 6)]);
        assert_eq!(get(&mut b, "/SPIEL (2).prg").unwrap(), b"\x01\x08zwei");
    }

    #[test]
    fn names_shown() {
        assert_eq!(shown(b"GIANA SISTERS\xA0\xA0\xA0"), "GIANA SISTERS");
        assert_eq!(shown(b"\x12\xB0AB.C/D\xA0"), "··AB.C-D");
        assert_eq!(shown(b"\xA0\xA0"), "·");
    }

    /// Images to look at in the window: `CHALLENGER_MAKE_IMAGES=<dir> cargo test -- --ignored make_c64_images`
    #[test]
    #[ignore]
    fn make_c64_images() {
        let Some(dir) = std::env::var_os("CHALLENGER_MAKE_IMAGES").map(std::path::PathBuf::from) else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for (mut disk, name) in [(Disk::format("SPIELE", "64"), "Spiele.d64"), (Disk::format_d81("ARCHIV", "81"), "Archiv.d81")] {
            for (file, kind, size) in [("LADER", FileType::Prg, 1800), ("RASTERBALKEN", FileType::Prg, 6100), ("LABYRINTH", FileType::Prg, 38_000), ("HIGHSCORES", FileType::Seq, 300)] {
                disk.write_file(file, kind, &vec![7; size]).unwrap();
            }
            std::fs::write(dir.join(name), disk.image_bytes()).unwrap();
        }
    }

    /// The disk in the README's film (`scripts/readme-gifs.py`).
    #[test]
    #[ignore]
    fn film_disk_c64() {
        let Some(dir) = std::env::var_os("CHALLENGER_MAKE_IMAGES").map(std::path::PathBuf::from) else { return };
        let mut disk = Disk::format("GAMES", "64");
        let files = [("BOULDERS", 9000), ("HIGHSCORES", 300), ("LABYRINTH", 24_000), ("LOADER", 1800), ("MOON BASE", 31_000), ("RASTER BARS", 6100), ("SPRITES", 4000), ("TITLE TUNE", 5200)];
        for (file, size) in files {
            let kind = if file == "HIGHSCORES" { FileType::Seq } else { FileType::Prg };
            disk.write_file(file, kind, &vec![7; size]).unwrap();
        }
        std::fs::write(dir.join("Games.d64"), disk.image_bytes()).unwrap();
    }

    /// Nothing in a damaged image takes Challenger down.
    #[test]
    fn damaged() {
        assert!(volume(b"").is_err() && volume(b"C64").is_err() && volume(&[0; 1000]).is_err());
        let mut disk = Disk::format("KAPUTT", "01");
        for n in 0..12 {
            disk.write_file(&format!("DATEI {n}"), FileType::Prg, &vec![n as u8; 3000]).unwrap();
        }
        let good = disk.image_bytes().to_vec();
        let mut seed = 1u32;
        for _ in 0..300 {
            let mut bad = good.clone();
            for _ in 0..40 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                // Mostly in the directory's track.
                let at = if seed % 3 == 0 { seed as usize >> 3 } else { 357 * 256 + (seed as usize >> 8) % (19 * 256) };
                bad[at % good.len()] = (seed >> 24) as u8;
            }
            if let Ok(mut b) = C64Backend::open(bad) {
                for (name, _) in names(&mut b, "/") {
                    let _ = get(&mut b, &format!("/{name}"));
                }
            }
        }
    }
}
