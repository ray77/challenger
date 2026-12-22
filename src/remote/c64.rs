//! Disk images of the Commodore 64 and its relatives, read with Sector64
//! (https://github.com/gsargent70/Sector64): D64, G64 and X64 (1541), D71
//! (1571), D81 (1581), D80 / D82 (8050 / 8250), D2M (CMD FD-2000, with its
//! subfolders) and T64 tapes. Shown as drives like the images fstool reads
//! (`image.rs`), read-only at first; disks (not G64, not tapes) can be opened
//! to write too.
//!
//! This is the only file that uses Sector64. An image is small (at most
//! `MAX_SIZE`): it is read into memory as a whole, and so are its files. They
//! are named like on the Commodore with the type as extension ("NAME.prg"); a
//! relative file is its records one after another, a GEOS file a CVT.
//!
//! Writing (`C64Backend::change`): the image file is read again, changed in
//! memory, checked there, and only then the blocks that differ are written to
//! the file. So a change that fails leaves the image as it was, and several
//! windows and copy jobs can have the same image open.

use super::backend::{changed_since, Backend, Error, Progress, RemoteEntry, Result};
use super::image::{OpenError, Volume, Writing};
use crate::i18n::{t, tf};
use sector64::directory::FileType;
use sector64::geometry::Geometry;
use sector64::{petscii, Disk, Entry};
use std::io::{Read, Seek, SeekFrom, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const EXTENSIONS: &[&str] = &["d64", "g64", "x64", "d71", "d81", "d80", "d82", "d2m", "t64"];

/// Larger than every image Sector64 knows (a D2M has 1.6 MB, tapes are small).
pub const MAX_SIZE: u64 = 16 << 20;

/// Folders inside each other on a CMD disk.
const DEPTH: usize = 16;

/// `Volume::kind` of the images read here begins with it.
const MAKER: &str = "Commodore ";

/// Drives whose disks Challenger writes. Sector64 reads a G64 but cannot
/// write one, and tapes stay as they are.
const WRITABLE: &[&str] = &["1541", "1571", "1581", "8050", "8250", "CMD"];

pub fn is_kind(kind: &str) -> bool {
    kind.starts_with(MAKER)
}

pub fn writable_kind(kind: &str) -> bool {
    kind.strip_prefix(MAKER).is_some_and(|k| WRITABLE.contains(&k))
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
    /// Its number in the directory it is in.
    index: usize,
    /// Why its bytes cannot be changed one by one (`fixed`).
    fixed: Option<String>,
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

fn add(files: &mut Vec<File>, path: String, data: std::result::Result<Vec<u8>, String>, index: usize) {
    let size = data.as_ref().map_or(0, |d| d.len() as u64);
    files.push(File { path, data: Some(data), size, index, fixed: None });
}

/// The type of an entry as file name extension.
fn extension(disk: &Disk, e: &Entry) -> &'static str {
    match e.file_type {
        FileType::Other(5) => "cbm",
        FileType::Other(_) => "",
        _ if disk.is_geos_file(e) => "cvt",
        kind => kind.mnemonic(),
    }
}

fn add_entries(disk: &Disk, entries: Vec<Entry>, dir: &str, above: &mut Vec<(u8, u8)>, files: &mut Vec<File>) {
    for (index, e) in entries.into_iter().enumerate() {
        let name = shown(&e.name_raw);
        if disk.is_subdirectory(&e) {
            let path = free_path(files, dir, &name, "");
            files.push(File { path: path.clone(), data: None, size: 0, index, fixed: None });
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
        let path = free_path(files, dir, &name, extension(disk, &e));
        add(files, path, member, index);
        if let Some(f) = files.last_mut() {
            f.fixed = fixed(disk, &e);
        }
    }
}

/// Files Sector64 does not give other bytes (`Disk::rewrite_entry`).
fn fixed(disk: &Disk, e: &Entry) -> Option<String> {
    if e.locked {
        return Some(t("Die Datei ist auf der Diskette gesperrt.").to_string());
    }
    let whole = e.file_type == FileType::Rel || disk.is_geos_file(e) || matches!(e.file_type, FileType::Other(_));
    whole.then(|| t("Relative Dateien, GEOS-Dateien und Partitionen kann Challenger nicht Byte für Byte ändern.").to_string())
}

/// How the C64 shows a byte in its upper-case character set; `None`: a graphic or a control code.
pub fn char_of(b: u8) -> Option<char> {
    Some(petscii::char_of(b)).filter(|c| *c != '.' || b == b'.')
}

/// The byte `char_of` shows as `c`.
pub fn byte_of(c: char) -> Option<u8> {
    match c {
        ' '..='_' => Some(c as u8),
        'a'..='z' => Some(c as u8 + 0x60),
        _ => None,
    }
}

fn parse(bytes: Vec<u8>) -> std::result::Result<Content, OpenError> {
    let mut files = vec![];
    if bytes.starts_with(b"C64") {
        for (index, f) in sector64::parse_t64(&bytes).map_err(|e| open_error(&e))?.into_iter().enumerate() {
            let raw: Vec<u8> = f.name.bytes().collect();
            let path = free_path(&files, "/", &shown(&raw), "prg");
            add(&mut files, path, Ok(f.data), index);
        }
        return Ok(Content { kind: format!("{MAKER}T64"), space: None, files });
    }
    let g64 = bytes.starts_with(b"GCR-");
    let disk = Disk::load(bytes).map_err(|e| open_error(&e))?;
    let drive = match disk.geometry() {
        _ if g64 => "G64",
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

pub struct C64Backend {
    content: Content,
    /// Opened to write: the image file and its bytes `content` was made from.
    file: Option<(PathBuf, Vec<u8>)>,
    /// Where the last file copied in went (`Backend::stored_as`).
    stored: Option<String>,
}

impl C64Backend {
    pub fn open(bytes: Vec<u8>) -> std::result::Result<C64Backend, OpenError> {
        Ok(C64Backend { content: read_content(bytes)?, file: None, stored: None })
    }

    /// Opens the image file to write.
    pub fn open_writable(path: &Path) -> std::result::Result<C64Backend, OpenError> {
        let bytes = read_image(path).map_err(|e| OpenError::Failed(tf("Lesefehler: {}", &[&e])))?;
        Ok(C64Backend { content: read_content(bytes.clone())?, file: Some((path.to_path_buf(), bytes)), stored: None })
    }

    /// Opened to write, the image may have changed since: by a copy job, in
    /// another window, in an emulator.
    fn refresh(&mut self) -> Result<()> {
        let Some((path, bytes)) = &mut self.file else { return Ok(()) };
        let now = read_image(path).map_err(|e| Error::Other(tf("Lesefehler: {}", &[&e])))?;
        if now != *bytes {
            self.content = read_content(now.clone()).map_err(|e| Error::Other(e.to_string()))?;
            *bytes = now;
        }
        Ok(())
    }

    /// One change to the disk, checked before anything is written.
    fn change(&mut self, change: impl FnOnce(&mut Disk, &[File]) -> Result<()>) -> Result<()> {
        static ONE: Mutex<()> = Mutex::new(());
        if self.file.is_none() {
            return read_only();
        }
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(_writing) = Writing::start() else { return Err(Error::Cancelled) };
        self.refresh()?;
        let Some((path, old)) = &self.file else { return read_only() };
        let files = &self.content.files;
        let changed = catch_unwind(AssertUnwindSafe(|| {
            let mut disk = Disk::load(old.clone()).map_err(disk_error)?;
            let before = faults(&disk);
            change(&mut disk, files)?;
            if faults(&disk) > before {
                return Err(Error::Other(damaged()));
            }
            Ok(disk.as_bytes().to_vec())
        }));
        let new = changed.unwrap_or_else(|_| Err(Error::Other(damaged())))?;
        let content = read_content(new.clone()).map_err(|e| Error::Other(e.to_string()))?;
        write_blocks(path, old, &new).map_err(|e| Error::Other(tf("Das Image konnte nicht geschrieben werden: {}", &[&e])))?;
        self.file = Some((path.clone(), new));
        self.content = content;
        Ok(())
    }
}

fn read_only<T>() -> Result<T> {
    Err(Error::Other(t("Das Laufwerk kann nur gelesen werden.").to_string()))
}

fn damaged() -> String {
    t("Das Image ist beschädigt oder wird nicht unterstützt.").to_string()
}

fn disk_error(e: sector64::Error) -> Error {
    Error::Other(match e {
        sector64::Error::DiskFull => t("Auf dem Laufwerk ist nicht genug Platz.").to_string(),
        sector64::Error::DirectoryFull => t("Das Verzeichnis der Diskette ist voll.").to_string(),
        sector64::Error::FileExists => t("Eine Datei mit diesem Namen gibt es auf der Diskette schon.").to_string(),
        sector64::Error::SubdirectoryNotEmpty => t("Der Ordner ist nicht leer.").to_string(),
        e => tf("Das Image ist beschädigt: {}", &[&e]),
    })
}

fn read_image(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = vec![];
    std::fs::File::open(path)?.take(MAX_SIZE).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Writes the blocks that differ. If one cannot be written, those before it
/// get their old content back.
fn write_blocks(path: &Path, old: &[u8], new: &[u8]) -> std::io::Result<()> {
    const BLOCK: usize = 256;
    if old.len() != new.len() {
        return Err(std::io::Error::other("size"));
    }
    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    let mut put = |from: &[u8], blocks: &[usize]| -> std::io::Result<()> {
        for at in blocks {
            file.seek(SeekFrom::Start(*at as u64))?;
            file.write_all(&from[*at..from.len().min(at + BLOCK)])?;
        }
        file.sync_all()
    };
    let blocks: Vec<usize> = (0..new.len()).step_by(BLOCK).filter(|at| old[*at..old.len().min(at + BLOCK)] != new[*at..new.len().min(at + BLOCK)]).collect();
    put(new, &blocks).inspect_err(|_| {
        let _ = put(old, &blocks);
    })
}

/// Blocks in more than one file, or used by one and marked free. A disk may
/// come with some (copy protection, pictures in the directory): only new ones
/// are a mistake.
fn faults(disk: &Disk) -> usize {
    disk.validate().map_or(usize::MAX, |r| r.cross_linked.len() + r.used_but_free.len())
}

/// The 16 characters a Commodore keeps of a name. What its DOS takes for
/// commands or wildcards and what it has no letter for becomes "-".
fn cbm_name(name: &str) -> String {
    let mut out = String::new();
    for c in crate::mac::nfc(name).trim().chars() {
        match c {
            'ä' | 'Ä' => out.push_str("AE"),
            'ö' | 'Ö' => out.push_str("OE"),
            'ü' | 'Ü' => out.push_str("UE"),
            'ß' => out.push_str("SS"),
            '*' | '?' | ':' | ',' | '=' | '"' | '@' | '$' | '/' => out.push('-'),
            c => out.push(Some(c.to_ascii_uppercase()).filter(|c| (' '..='_').contains(c)).unwrap_or('-')),
        }
    }
    out.chars().take(16).collect::<String>().trim_end().to_string()
}

/// `name`, or "NAME 2" … if `taken` has it already.
fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    (2..)
        .map(|n| {
            let number = format!(" {n}");
            let stem: String = name.chars().take(16 - number.len()).collect();
            format!("{}{number}", stem.trim_end())
        })
        .find(|n| !taken(n))
        .expect("a free name")
}

/// Whether the open directory has an entry (other than `but`) of this name.
fn taken(entries: &[Entry], name: &str, but: Option<usize>) -> bool {
    let raw = petscii::encode_field(name, 16);
    entries.iter().enumerate().any(|(i, e)| Some(i) != but && e.name_raw[..] == raw[..])
}

fn split_ext(name: &str) -> (&str, String) {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.trim().is_empty() => (stem, ext.to_ascii_lowercase()),
        _ => (name, String::new()),
    }
}

fn file_type(ext: &str) -> Option<FileType> {
    match ext {
        "prg" => Some(FileType::Prg),
        "seq" => Some(FileType::Seq),
        "usr" => Some(FileType::Usr),
        _ => None,
    }
}

/// Opens the folder `dir` of a CMD disk in `disk`.
fn enter(disk: &mut Disk, files: &[File], dir: &str) -> Result<()> {
    let missing = || Error::Other(tf("\"{}\" wurde nicht gefunden.", &[&dir]));
    let mut at = String::new();
    for part in dir.split('/').filter(|p| !p.is_empty()) {
        at = format!("{at}/{part}");
        let folder = files.iter().find(|f| f.path == at && f.data.is_none()).ok_or_else(missing)?;
        let entry = disk.directory().map_err(disk_error)?.get(folder.index).cloned().ok_or_else(missing)?;
        disk.enter_subdirectory(&entry).map_err(disk_error)?;
    }
    Ok(())
}

/// Opens the folder `path` is in and finds it there.
fn find(disk: &mut Disk, files: &[File], path: &str) -> Result<(usize, Entry)> {
    let missing = || Error::Other(tf("\"{}\" wurde nicht gefunden.", &[&path]));
    let file = files.iter().find(|f| f.path == path).ok_or_else(missing)?;
    enter(disk, files, &super::parent(path).unwrap_or_default())?;
    let entry = disk.directory().map_err(disk_error)?.get(file.index).cloned().ok_or_else(missing)?;
    Ok((file.index, entry))
}

/// Puts a file of the Mac into the open directory. Its extension is its type
/// on the Commodore: `.prg`, `.seq`, `.usr`, a PC64 container (`.p00`, `.s00`,
/// `.u00`, `.r00`) or a GEOS file (`.cvt`, GEOS disks only). Texts become SEQ,
/// everything else PRG, both with the whole name. Returns the name it got.
fn import(disk: &mut Disk, name: &str, data: &[u8]) -> Result<String> {
    let entries = disk.directory().map_err(disk_error)?;
    if disk.is_geos() && sector64::vlir::is_cvt(data) {
        disk.write_cvt(data).map_err(disk_error)?;
        let known = disk.directory().map_err(disk_error)?;
        let new = known.iter().find(|e| !entries.iter().any(|o| o.name_raw == e.name_raw));
        return Ok(new.map_or(name.to_string(), |e| format!("{}.cvt", shown(&e.name_raw))));
    }
    let (stem, ext) = split_ext(name);
    let pc64 = ext.len() == 3 && ext[1..].bytes().all(|b| b.is_ascii_digit());
    let (wanted, kind, data, record) = match (pc64, sector64::parse_p00(data)) {
        (true, Ok(f)) => {
            let kind = match &ext[..1] {
                "s" => FileType::Seq,
                "u" => FileType::Usr,
                "r" => FileType::Rel,
                _ => FileType::Prg,
            };
            (f.name.clone(), kind, f.data, f.record_len)
        }
        _ if ext == "rel" => return Err(Error::Other(tf("\"{}\" ist eine relative Datei; ihre Satzlänge ist außerhalb der Diskette nicht bekannt, deshalb kann sie nicht zurückkopiert werden.", &[&name]))),
        _ => match file_type(&ext) {
            Some(kind) => (stem.to_string(), kind, data.to_vec(), 0),
            None => (name.to_string(), if ext == "txt" { FileType::Seq } else { FileType::Prg }, data.to_vec(), 0),
        },
    };
    let wanted = cbm_name(&wanted);
    let got = free_name(if wanted.is_empty() { "-" } else { &wanted }, |n| taken(&entries, n, None));
    if kind == FileType::Rel {
        disk.write_rel(&got, record, &data).map_err(disk_error)?;
    } else {
        disk.write_file(&got, kind, &data).map_err(disk_error)?;
    }
    // Read back what is there now.
    let now = disk.directory().map_err(disk_error)?;
    let raw = petscii::encode_field(&got, 16);
    let same = now.iter().find(|e| e.name_raw[..] == raw[..]).and_then(|e| disk.archive_member(e).ok()).is_some_and(|m| m.data.starts_with(&data));
    if !same {
        return Err(Error::Other(damaged()));
    }
    Ok(format!("{}.{}", shown(&raw), kind.mnemonic()))
}

impl Backend for C64Backend {
    fn kind(&self) -> &'static str {
        "Image"
    }

    fn home(&mut self) -> Result<String> {
        Ok("/".into())
    }

    fn list(&mut self, dir: &str) -> Result<Vec<RemoteEntry>> {
        self.refresh()?;
        let files = &self.content.files;
        let dir = if dir == "/" { "" } else { dir.trim_end_matches('/') };
        if !dir.is_empty() && !files.iter().any(|f| f.path == dir && f.data.is_none()) {
            return Err(Error::Other(tf("\"{}\" wurde nicht gefunden.", &[&dir])));
        }
        let inside = files.iter().filter_map(|f| Some((f, f.path.strip_prefix(dir)?.strip_prefix('/')?)));
        let entries = inside.filter(|(_, name)| !name.contains('/'));
        Ok(entries.map(|(f, name)| RemoteEntry { name: name.into(), is_dir: f.data.is_none(), is_link: false, size: f.size, modified: None }).collect())
    }

    fn mkdir(&mut self, path: &str) -> Result<()> {
        self.change(|disk, files| {
            if !matches!(disk.geometry(), Geometry::CmdNative { .. }) {
                return Err(Error::Other(t("Auf einer Commodore-Diskette gibt es keine Ordner, nur Dateien.").to_string()));
            }
            enter(disk, files, &super::parent(path).unwrap_or_default())?;
            disk.make_subdirectory(&cbm_name(super::file_name(path))).map_err(disk_error)
        })
    }

    /// A new extension changes the type (PRG, SEQ, USR).
    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        if super::parent(from) != super::parent(to) {
            return Err(Error::Other(t("Zwischen den Ordnern dieser Diskette kann nicht verschoben werden.").to_string()));
        }
        self.change(|disk, files| {
            let (index, entry) = find(disk, files, from)?;
            let full = super::file_name(to);
            let (stem, ext) = split_ext(full);
            let (name, kind) = match file_type(&ext) {
                _ if disk.is_subdirectory(&entry) => (full, None),
                _ if ext == extension(disk, &entry) => (stem, None),
                Some(kind) => (stem, Some(kind)),
                None => (full, None),
            };
            let name = cbm_name(name);
            let entries = disk.directory().map_err(disk_error)?;
            if name.is_empty() || taken(&entries, &name, Some(index)) {
                return Err(disk_error(sector64::Error::FileExists));
            }
            disk.rename_entry(index, &name).map_err(disk_error)?;
            match kind {
                Some(kind) => disk.set_type(index, kind).map_err(disk_error),
                None => Ok(()),
            }
        })
    }

    fn remove_file(&mut self, path: &str) -> Result<()> {
        self.change(|disk, files| {
            let (index, entry) = find(disk, files, path)?;
            // A partition of a 1581 disk is no chain of blocks to free.
            if matches!(entry.file_type, FileType::Other(_)) {
                return Err(Error::Other(tf("\"{}\" wird nicht gelöscht.", &[&super::file_name(path)])));
            }
            disk.scratch_entry(index).map(|_| ()).map_err(disk_error)
        })
    }

    fn remove_dir(&mut self, path: &str) -> Result<()> {
        self.change(|disk, files| {
            let (index, _) = find(disk, files, path)?;
            disk.scratch_entry(index).map(|_| ()).map_err(disk_error)
        })
    }

    fn download(&mut self, remote: &str, out: &mut dyn Write, progress: Progress) -> Result<()> {
        self.refresh()?;
        let data = self.content.files.iter().find(|f| f.path == remote).and_then(|f| f.data.as_ref());
        match data {
            Some(Ok(data)) => super::backend::pump(&mut data.as_slice(), out, None, progress).map(|_| ()),
            Some(Err(e)) => Err(Error::Other(tf("Lesefehler: {}", &[e]))),
            None => Err(Error::Other(tf("\"{}\" wurde nicht gefunden.", &[&remote]))),
        }
    }

    fn upload(&mut self, input: &mut dyn Read, size: u64, remote: &str, progress: Progress) -> Result<()> {
        if self.file.is_none() {
            return read_only();
        }
        if size > MAX_SIZE {
            return Err(disk_error(sector64::Error::DiskFull));
        }
        let mut data = vec![];
        super::backend::pump(input, &mut data, None, progress)?;
        let dir = super::parent(remote).unwrap_or_default();
        let mut name = String::new();
        self.change(|disk, files| {
            enter(disk, files, &dir)?;
            name = import(disk, super::file_name(remote), &data)?;
            Ok(())
        })?;
        self.stored = Some(super::join(&dir, &name));
        Ok(())
    }

    fn stored_as(&mut self) -> Option<String> {
        self.stored.take()
    }

    /// The file keeps its blocks, its entry and its place in the directory.
    fn patch(&mut self, path: &str, old: &[u8], new: &[u8]) -> Result<()> {
        if old.len() != new.len() {
            return Err(changed_since(path));
        }
        self.change(|disk, files| {
            let (index, entry) = find(disk, files, path)?;
            if let Some(why) = fixed(disk, &entry) {
                return Err(Error::Other(why));
            }
            if disk.archive_member(&entry).map_err(disk_error)?.data != old {
                return Err(changed_since(path));
            }
            disk.rewrite_entry(index, new).map_err(disk_error)?;
            let now = disk.directory().map_err(disk_error)?.get(index).cloned();
            let same = now.is_some_and(|e| disk.archive_member(&e).is_ok_and(|m| m.data == new));
            same.then_some(()).ok_or_else(|| Error::Other(damaged()))
        })
    }

    fn fixed(&mut self, path: &str) -> Option<String> {
        self.content.files.iter().find(|f| f.path == path).and_then(|f| f.fixed.clone())
    }

    fn alive(&mut self) -> bool {
        true
    }

    fn space(&mut self) -> Option<(u64, u64)> {
        let _ = self.refresh();
        self.content.space
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector64::ImportFile;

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

    /// A disk image as a file.
    fn image(name: &str, disk: &Disk) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("challenger-c64-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, disk.as_bytes()).unwrap();
        path
    }

    fn put(b: &mut C64Backend, path: &str, data: &[u8]) -> Result<String> {
        b.upload(&mut &data[..], data.len() as u64, path, &mut |_| true).map(|()| b.stored_as().unwrap())
    }

    /// What is in the file, read by Sector64 alone; it must be sound.
    fn on_disk(path: &Path) -> Vec<(String, &'static str, Vec<u8>)> {
        let disk = Disk::load(std::fs::read(path).unwrap()).unwrap();
        assert!(disk.validate().unwrap().is_clean());
        assert_eq!(faults(&disk), 0);
        disk.directory().unwrap().iter().map(|e| (e.name.clone(), e.file_type.mnemonic(), disk.read_entry(e).unwrap())).collect()
    }

    #[test]
    fn writing() {
        let long: Vec<u8> = (0..40_000u32).map(|i| (i * 7 % 251) as u8).collect();
        for (n, mut disk) in [Disk::format("LEER", "64"), Disk::format_d71("LEER", "71"), Disk::format_d81("LEER", "81"), Disk::format_d80("LEER", "80"), Disk::format_d82("LEER", "82")].into_iter().enumerate() {
            disk.write_file("ALT", FileType::Prg, b"\x01\x08alt").unwrap();
            let path = image(&format!("schreiben-{n}.d64"), &disk);
            assert!(writable_kind(&volume(disk.as_bytes()).unwrap().kind));
            // One browses, the other copies, like a window and its transfer.
            let mut window = C64Backend::open_writable(&path).unwrap();
            let mut job = C64Backend::open_writable(&path).unwrap();
            let free = window.space().unwrap().1;
            assert_eq!(put(&mut job, "/spiel.prg", &long).unwrap(), "/SPIEL.prg");
            assert_eq!(put(&mut job, "/Grüße an alle Freunde.txt", b"hallo").unwrap(), "/GRUESSE AN ALLE.seq");
            assert_eq!(put(&mut job, "/Grüße an alle Feinde.txt", b"hallo 2").unwrap(), "/GRUESSE AN ALL 2.seq");
            assert_eq!(put(&mut job, "/leer.usr", b"").unwrap(), "/LEER.usr");
            assert!(window.space().unwrap().1 < free);
            let listed: Vec<String> = names(&mut window, "/").into_iter().map(|(n, _)| n).collect();
            assert_eq!(listed, ["ALT.prg", "SPIEL.prg", "GRUESSE AN ALLE.seq", "GRUESSE AN ALL 2.seq", "LEER.usr"]);
            assert_eq!(get(&mut window, "/SPIEL.prg").unwrap(), long);
            // Names that are taken, a new type, deleting.
            assert!(window.rename("/SPIEL.prg", "/alt.prg").is_err());
            window.rename("/SPIEL.prg", "/spiel neu.seq").unwrap();
            job.rename("/ALT.prg", "/älter.prg").unwrap();
            window.remove_file("/GRUESSE AN ALLE.seq").unwrap();
            window.remove_file("/GRUESSE AN ALL 2.seq").unwrap();
            assert!(window.remove_file("/fehlt.prg").is_err() && window.mkdir("/ORDNER").is_err());
            assert_eq!(on_disk(&path), [("AELTER".into(), "prg", b"\x01\x08alt".to_vec()), ("SPIEL NEU".into(), "seq", long.clone()), ("LEER".into(), "usr", vec![])]);
            window.remove_file("/SPIEL NEU.seq").unwrap();
            window.remove_file("/LEER.usr").unwrap();
            assert_eq!(window.space().unwrap().1, free, "every block is free again");
            std::fs::remove_file(&path).unwrap();
        }
    }

    /// Other bytes in a file (hex editor): nothing else on the disk changes.
    #[test]
    fn patching() {
        let old: Vec<u8> = (0..5000u32).map(|i| (i * 7 % 251) as u8).collect();
        for (n, mut disk) in [Disk::format("LEER", "64"), Disk::format_d71("LEER", "71"), Disk::format_d81("LEER", "81")].into_iter().enumerate() {
            disk.write_file("ERSTE", FileType::Seq, b"eins").unwrap();
            disk.write_file("SPIEL", FileType::Prg, &old).unwrap();
            disk.write_file("FEST", FileType::Prg, b"fest").unwrap();
            disk.set_locked(2, true).unwrap();
            let path = image(&format!("aendern-{n}.d64"), &disk);
            let before = std::fs::read(&path).unwrap();
            let mut b = C64Backend::open_writable(&path).unwrap();
            let mut new = old.clone();
            for at in [0, 253, 254, 4999] {
                new[at] ^= 0xFF;
            }
            b.patch("/SPIEL.prg", &old, &new).unwrap();
            let after = std::fs::read(&path).unwrap();
            assert_eq!((0..before.len()).filter(|i| before[*i] != after[*i]).count(), 4);
            assert_eq!(get(&mut b, "/SPIEL.prg").unwrap(), new);
            assert!(b.patch("/SPIEL.prg", &old, &new).is_err() && b.patch("/SPIEL.prg", &new, b"kurz").is_err());
            assert!(b.fixed("/SPIEL.prg").is_none() && b.fixed("/FEST.prg").is_some());
            assert!(b.patch("/FEST.prg", b"fest", b"lose").is_err());
            // Opened to read only.
            assert!(C64Backend::open(after.clone()).unwrap().patch("/SPIEL.prg", &new, &old).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), after);
            std::fs::remove_file(&path).unwrap();
        }
        for b in 0..=255u8 {
            if let Some(c) = char_of(b).filter(|_| !(0x61..=0x7A).contains(&b)) {
                assert_eq!(byte_of(c), Some(b));
            }
        }
    }

    /// What does not fit leaves the image as it was, byte for byte.
    #[test]
    fn full() {
        let path = image("voll.d64", &Disk::format("VOLL", "64"));
        let before = std::fs::read(&path).unwrap();
        let mut b = C64Backend::open_writable(&path).unwrap();
        assert_eq!(put(&mut b, "/zu gross.prg", &vec![1; 664 * 254 + 1]), Err(disk_error(sector64::Error::DiskFull)));
        assert!(put(&mut b, "/daten.rel", b"x").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        put(&mut b, "/passt.prg", &vec![1; 664 * 254]).unwrap();
        assert_eq!(b.space().unwrap().1, 0);
        b.remove_file("/PASST.prg").unwrap();
        // 144 files fit in the directory of a 1541.
        for n in 0..144 {
            put(&mut b, &format!("/datei {n}.prg"), b"x").unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        assert!(put(&mut b, "/datei 145.prg", b"x").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(on_disk(&path).len(), 144);
        std::fs::remove_file(&path).unwrap();
    }

    /// An X64 keeps its header, PC64 files come out of their container.
    #[test]
    fn containers() {
        let mut x64 = vec![0u8; 64];
        x64[..4].copy_from_slice(&[0x43, 0x15, 0x41, 0x64]);
        x64.extend_from_slice(Disk::format("X", "64").as_bytes());
        let path = image("alt.x64", &Disk::load(x64.clone()).unwrap());
        let mut b = C64Backend::open_writable(&path).unwrap();
        let p00 = sector64::write_p00(&ImportFile { name: "IN P00".into(), file_type: FileType::Prg, data: b"\x01\x08x".to_vec(), record_len: 0 });
        assert_eq!(put(&mut b, "/INP00.P00", &p00).unwrap(), "/IN P00.prg");
        let after = std::fs::read(&path).unwrap();
        assert_eq!((after.len(), &after[..64]), (x64.len(), &x64[..64]));
        assert_eq!(on_disk(&path), [("IN P00".into(), "prg", b"\x01\x08x".to_vec())]);
        std::fs::remove_file(&path).unwrap();
        assert!(!writable_kind("Commodore T64") && !writable_kind("Commodore G64") && !writable_kind("affs"));
    }

    #[test]
    fn names_stored() {
        assert_eq!(cbm_name("Große Datei, mit * und viel Text"), "GROSSE DATEI- MI");
        assert_eq!(cbm_name("e\u{301}tude 日本.x"), "-TUDE --.X");
        assert_eq!(free_name("ABCDEFGHIJKLMNOP", |n| n == "ABCDEFGHIJKLMNOP"), "ABCDEFGHIJKLMN 2");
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
        let files = [("BOULDERS", 9000), ("HIGHSCORES", 0), ("LABYRINTH", 24_000), ("LOADER", 1800), ("MOON BASE", 31_000), ("RASTER BARS", 6100), ("SPRITES", 4000), ("TITLE TUNE", 5200)];
        for (file, size) in files {
            let kind = if file == "HIGHSCORES" { FileType::Seq } else { FileType::Prg };
            // One entry a row of the hex editor.
            let scores = b"** BOULDERS **  1 MIA     8142002 NILS    7960503 EMMA    6115504 LUIS    5408005 IDA     4997506 OLAF    3321007 YUKI    2750508 PAUL    1904009 ALEX    000150";
            let data = if file == "HIGHSCORES" { [&scores[..], &[0; 80]].concat() } else { vec![7; size] };
            disk.write_file(file, kind, &data).unwrap();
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
