//! File system helpers: listing, copying, moving, trash, formatting.

#[allow(unused_imports)]
use crate::i18n::{t, tf};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub cloud: Cloud,
    pub hidden: bool,
    /// Finder alias or symbolic link (shown with an arrow, type "Alias").
    pub link: Link,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Link {
    #[default]
    None,
    Alias,
    Symlink,
}

/// Finder alias files are bookmark files: they start with "book\0\0\0\0mark".
pub fn is_alias_file(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 12];
    match fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)) {
        Ok(()) => &head[0..4] == b"book" && &head[8..12] == b"mark",
        Err(_) => false,
    }
}

/// Where an alias or symbolic link points to.
pub fn link_target(path: &Path, link: Link) -> Option<PathBuf> {
    match link {
        Link::None => None,
        Link::Symlink => fs::canonicalize(path).ok().or_else(|| fs::read_link(path).ok()),
        Link::Alias => {
            {
                crate::mac::resolve_alias(path)
            }
        }
    }
}

impl Entry {
    pub fn ext(&self) -> String {
        if self.is_dir {
            return String::new();
        }
        Path::new(&self.name)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    }

    /// macOS app bundle (a folder that behaves like a program).
    pub fn is_app(&self) -> bool {
        self.is_dir && self.name.to_ascii_lowercase().ends_with(".app")
    }

    pub fn kind(&self) -> Kind {
        if self.is_app() {
            Kind::Program
        } else {
            kind_of(self.is_dir, &self.ext())
        }
    }

    pub fn type_name(&self) -> String {
        if self.is_app() {
            return t("Programm").into();
        }
        match self.link {
            Link::Alias => return t("Alias").into(),
            Link::Symlink => return t("Symbolischer Link").into(),
            Link::None => {}
        }
        if self.is_dir {
            return t("Dateiordner").into();
        }
        type_name_for_ext(&self.ext())
    }
}

/// Type names by file extension (column "Typ", details, Eigenschaften).
/// German name; the English one is its pair in `i18n` (proper names are the same).
const FORMATS: &[(&str, &str)] = &[
    ("7z", "7-Zip-Archiv"),
    ("adf", "Amiga-Diskettenabbild"),
    ("ai", "Adobe Illustrator"),
    ("avi", "Audio Video Interleave"),
    ("bmp", "Bitmap-Bild"),
    ("csv", "Kommagetrennte Werte"),
    ("dmg", "Apple-Festplattenimage"),
    ("doc", "Microsoft Word-Dokument"),
    ("docx", "Microsoft Word-Dokument"),
    ("epub", "Elektronische Publikation"),
    ("exe", "Windows-Programm"),
    ("flac", "Free Lossless Audio Codec"),
    ("gif", "Graphics Interchange Format"),
    ("gz", "Gzip-komprimierte Datei"),
    ("heic", "High Efficiency Image Container"),
    ("html", "Hypertext Markup Language"),
    ("htm", "Hypertext Markup Language"),
    ("iff", "Interchange File Format"),
    ("iso", "Abbild eines optischen Datenträgers"),
    ("jpeg", "Joint Photographic Experts Group-Bild"),
    ("jpg", "Joint Photographic Experts Group-Bild"),
    ("json", "JavaScript Object Notation"),
    ("mkv", "Matroska-Video"),
    ("mov", "QuickTime-Film"),
    ("mp3", "MPEG Audio Layer III"),
    ("mp4", "MPEG-4-Video"),
    ("odt", "OpenDocument-Text"),
    ("pdf", "Adobe Portable Document Format"),
    ("png", "Portable Network Graphics"),
    ("pptx", "Microsoft PowerPoint-Präsentation"),
    ("psd", "Adobe Photoshop"),
    ("rar", "Roshal-Archiv"),
    ("rtf", "Rich Text Format"),
    ("svg", "Scalable Vector Graphics"),
    ("tar", "Tape-Archiv"),
    ("tif", "Tagged Image File Format"),
    ("tiff", "Tagged Image File Format"),
    ("txt", "Reiner Text"),
    ("wav", "Waveform-Audiodatei"),
    ("webp", "WebP-Bild"),
    ("xlsx", "Microsoft Excel-Tabelle"),
    ("xml", "Extensible Markup Language"),
    ("zip", "ZIP-Archiv"),
];

pub fn type_name_for_ext(ext: &str) -> String {
    if let Some((_, name)) = FORMATS.iter().find(|(e, _)| *e == ext) {
        return t(*name).to_string();
    }
    let known = match ext {
        "" => t("Datei"),
        "md" => t("Markdown-Datei"),
        "xls" | "ods" => t("Tabellendokument"),
        "ppt" | "odp" => t("Präsentation"),
        "tgz" => t("GZ-Archiv"),
        "xz" => t("XZ-Archiv"),
        "app" => t("Programm"),
        "sh" => t("Anwendung"),
        _ => "",
    };
    if known.is_empty() {
        tf("{}-Datei", &[&ext.to_uppercase()])
    } else {
        known.to_string()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Image,
    Audio,
    Video,
    Archive,
    Text,
    Code,
    Pdf,
    Doc,
    Program,
    Other,
}

pub fn kind_of(is_dir: bool, ext: &str) -> Kind {
    if is_dir {
        return Kind::Folder;
    }
    match ext {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "heic" | "svg" | "tiff" | "ico" => Kind::Image,
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" => Kind::Audio,
        "mp4" | "mov" | "mkv" | "avi" | "webm" => Kind::Video,
        "zip" | "tar" | "gz" | "7z" | "rar" | "xz" | "dmg" | "iso" => Kind::Archive,
        "txt" | "md" | "log" | "ini" | "cfg" | "conf" => Kind::Text,
        "rs" | "py" | "js" | "ts" | "c" | "h" | "cpp" | "java" | "go" | "json" | "toml" | "yaml"
        | "yml" | "html" | "css" | "xml" | "sh" => Kind::Code,
        "pdf" => Kind::Pdf,
        "doc" | "docx" | "odt" | "rtf" | "xls" | "xlsx" | "ods" | "csv" | "ppt" | "pptx" | "pages" => Kind::Doc,
        "app" | "exe" | "bin" | "appimage" | "deb" | "pkg" => Kind::Program,
        _ => Kind::Other,
    }
}

pub fn read_dir(path: &Path) -> io::Result<Vec<Entry>> {
    // Network drives (NAS, SMB, AFP, NFS): skip everything that reads inside
    // other files or folders – each extra access is a slow network round trip.
    let local = is_local(path);
    let mut out = Vec::new();
    for item in fs::read_dir(path)? {
        let Ok(item) = item else { continue };
        out.push(entry_from_ext(item.path(), local));
    }
    Ok(out)
}

/// True for disks in or attached to this Mac; false for network shares.
pub fn is_local(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return true };
    // SAFETY: statfs fills the zeroed struct; the path is a valid C string.
    unsafe {
        let mut st: libc::statfs = std::mem::zeroed();
        if libc::statfs(c.as_ptr(), &mut st) != 0 {
            return true;
        }
        st.f_flags & (libc::MNT_LOCAL as u32) != 0
    }
}

pub fn entry_from(path: PathBuf) -> Entry {
    let local = is_local(&path);
    entry_from_ext(path, local)
}

fn entry_from_ext(path: PathBuf, local: bool) -> Entry {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    let meta = fs::metadata(&path).or_else(|_| fs::symlink_metadata(&path));
    let (is_dir, size, modified, created) = match &meta {
        Ok(m) => (m.is_dir(), if m.is_dir() { 0 } else { m.len() }, m.modified().ok(), m.created().ok()),
        Err(_) => (false, 0, None, None),
    };
    let cloud = match &meta {
            Ok(m) if is_dir => {
                if file_flags(m).0 {
                    Cloud::Full
                } else if local {
                    folder_cloud_state(&path)
                } else {
                    Cloud::Local
                }
            }
            Ok(m) => {
                if file_flags(m).0 {
                    Cloud::Full
                } else {
                    Cloud::Local
                }
            }
            Err(_) => Cloud::Local,
        };
    let is_symlink = fs::symlink_metadata(&path).map(|m| m.file_type().is_symlink()).unwrap_or(false);
    // Only small files without a normal extension can be aliases ("Sonstiges",
    // "Bericht.pdf Alias") – keeps listing big folders fast.
    let ext_odd = Path::new(&name).extension().map(|e| e.to_string_lossy().contains(' ')).unwrap_or(true);
    let link = if is_symlink {
        Link::Symlink
    } else if local && !is_dir && size > 0 && size <= 256 * 1024 && ext_odd && is_alias_file(&path) {
        Link::Alias
    } else {
        Link::None
    };
    Entry {
        link,
        hidden: name.starts_with('.'),
        name,
        path,
        is_dir,
        size,
        modified,
        created,
        cloud,
    }
}

pub fn subdirs(path: &Path, show_hidden: bool) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = match fs::read_dir(path) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false) || e.path().is_dir())
            .filter(|e| show_hidden || !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path())
            .collect(),
        Err(_) => vec![],
    };
    v.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default());
    v
}

/// Recursive name search below `root`, limited in count and depth.
pub fn search(root: &Path, query: &str, show_hidden: bool, limit: usize) -> Vec<Entry> {
    let q = query.to_lowercase();
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for item in rd.flatten() {
            let name = item.file_name().to_string_lossy().to_string();
            if !show_hidden && name.starts_with('.') {
                continue;
            }
            let p = item.path();
            let is_dir = item.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if name.to_lowercase().contains(&q) {
                out.push(entry_from(p.clone()));
                if out.len() >= limit {
                    return out;
                }
            }
            if is_dir && depth < 8 {
                stack.push((p, depth + 1));
            }
        }
    }
    out
}

pub fn unique_target(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let p = Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let (stem, ext) = if stem.is_empty() { (name.to_string(), String::new()) } else { (stem, ext) };
    let first = dir.join(format!("{stem} - {}{ext}", if crate::i18n::en() { "Copy" } else { "Kopie" }));
    if !first.exists() {
        return first;
    }
    for i in 2.. {
        let c = dir.join(format!("{stem} - {} ({i}){ext}", if crate::i18n::en() { "Copy" } else { "Kopie" }));
        if !c.exists() {
            return c;
        }
    }
    unreachable!()
}

pub fn unique_new(dir: &Path, base: &str, ext: &str) -> PathBuf {
    let c = dir.join(format!("{base}{ext}"));
    if !c.exists() {
        return c;
    }
    for i in 2.. {
        let c = dir.join(format!("{base} ({i}){ext}"));
        if !c.exists() {
            return c;
        }
    }
    unreachable!()
}

pub fn copy_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    // A link stays a link (app bundles: Frameworks/…/Versions/Current → A);
    // following it would copy a folder twice or fail on a link to a folder.
    if meta.file_type().is_symlink() {
        return std::os::unix::fs::symlink(fs::read_link(src)?, dst);
    }
    if meta.is_dir() {
        if dst.starts_with(src) {
            return Err(io::Error::other(t("Ein Ordner kann nicht in sich selbst kopiert werden.")));
        }
        fs::create_dir_all(dst)?;
        for item in fs::read_dir(src)? {
            let item = item?;
            copy_recursive(&item.path(), &dst.join(item.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(src, dst).map(|_| ())
    }
}

pub fn move_path(src: &Path, dst: &Path) -> io::Result<()> {
    if dst.starts_with(src) {
        return Err(io::Error::other(t("Ein Ordner kann nicht in sich selbst verschoben werden.")));
    }
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        // Another volume: copy, then delete the original. Any other error
        // (e.g. no permission) is the real answer – copying would not help.
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            let existed = fs::symlink_metadata(dst).is_ok();
            if let Err(e) = copy_recursive(src, dst) {
                if !existed {
                    let _ = remove_permanently(dst);
                }
                return Err(e);
            }
            remove_permanently(src)
        }
        Err(e) => Err(e),
    }
}

pub fn remove_permanently(p: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(p)?;
    if meta.is_dir() {
        fs::remove_dir_all(p)
    } else {
        fs::remove_file(p)
    }
}

/// Moves an item to the trash of its volume, like Finder (no copying
/// across volumes). Items Challenger may not move give `PermissionDenied`
/// (see `mac::recycle_with_finder`).
/// Moves an item to the trash of its volume; returns where it is now (undo).
pub fn move_to_trash(p: &Path) -> io::Result<PathBuf> {
    crate::mac::trash_item(p)
}

/// Undo of `move_to_trash`: moves `trashed` back to `orig`, never over an
/// item that is there again (AlreadyExists) or from an emptied trash (NotFound).
pub fn put_back(orig: &Path, trashed: &Path) -> io::Result<()> {
    if fs::symlink_metadata(orig).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::symlink_metadata(trashed)?;
    move_path(trashed, orig)
}

pub fn trash_dir() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    Some(home.join(".Trash"))
}

/// "12 KB" style (Windows details column: rounded up to whole KB).
/// Size column: switches unit every 1024 (KB, MB, GB, TB); at least "1 KB" like Windows.
pub fn size_kb(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        let kb = bytes.div_ceil(1024).max(if bytes > 0 { 1 } else { 0 });
        return format!("{kb} KB");
    }
    size_human(bytes)
}

pub fn group_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(if crate::i18n::en() { ',' } else { '.' });
        }
        out.push(c);
    }
    out
}

/// "2,34 MB" style human size.
pub fn size_human(bytes: u64) -> String {
    let units = ["Bytes", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} Bytes");
    }
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < units.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    let s = if v >= 100.0 { format!("{v:.0}") } else if v >= 10.0 { format!("{v:.1}") } else { format!("{v:.2}") };
    let s = if crate::i18n::en() { s } else { s.replace('.', ",") };
    format!("{} {}", s, units[u])
}

pub fn fmt_time(t: Option<SystemTime>) -> String {
    match t {
        Some(t) => {
            let dt: chrono::DateTime<chrono::Local> = t.into();
            if crate::i18n::en() {
                dt.format("%-m/%-d/%Y %-I:%M %p").to_string()
            } else {
                dt.format("%d.%m.%Y %H:%M").to_string()
            }
        }
        None => String::new(),
    }
}

pub struct Drive {
    pub name: String,
    pub path: PathBuf,
    /// (total, free) bytes, if known.
    pub space: Option<(u64, u64)>,
}

pub fn drives() -> Vec<Drive> {
    let mut v = Vec::new();
    {
        v.push(Drive { name: "Macintosh HD (/)".into(), path: PathBuf::from("/"), space: None });
        if let Ok(rd) = fs::read_dir("/Volumes") {
            for e in rd.flatten() {
                let p = e.path();
                let real = fs::canonicalize(&p).unwrap_or(p.clone());
                if real == Path::new("/") {
                    continue;
                }
                v.push(Drive { name: e.file_name().to_string_lossy().to_string(), path: p, space: None });
            }
        }
    }
    for d in &mut v {
        // On macOS the system volume reports the shared APFS container; use the data volume when present.
        let probe = if d.path == Path::new("/") && Path::new("/System/Volumes/Data").is_dir() {
            PathBuf::from("/System/Volumes/Data")
        } else {
            d.path.clone()
        };
        d.space = disk_space(&probe);
    }
    v
}

/// (total bytes, free bytes available to the user) of the file system holding `p`.
pub fn disk_space(p: &Path) -> Option<(u64, u64)> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let c = CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let frag = if st.f_frsize > 0 { st.f_frsize as u64 } else { st.f_bsize as u64 };
    let total = st.f_blocks as u64 * frag;
    let free = st.f_bavail as u64 * frag;
    if total == 0 {
        None
    } else {
        Some((total, free))
    }
}


/// "12,3 GB" with decimal-comma; Windows uses 1024-based units labelled GB/TB.
pub fn size_gb(bytes: u64) -> String {
    size_human(bytes)
}

/// Where a file's content lives (iCloud "Speicher optimieren" keeps only placeholders on the Mac).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cloud {
    /// Normal file, completely on this computer.
    Local,
    /// Folder where some files are only in the cloud.
    Partial,
    /// Only in the cloud (placeholder on this computer).
    Full,
}

impl Cloud {
    pub fn label(self) -> &'static str {
        match self {
            Cloud::Local => "",
            Cloud::Partial => t("Teils in der Cloud"),
            Cloud::Full => t("In der Cloud"),
        }
    }
    pub fn tooltip(self) -> &'static str {
        match self {
            Cloud::Local => "",
            Cloud::Partial => t("Ein Teil der Dateien liegt nur in iCloud und ist nicht auf diesem Mac geladen."),
            Cloud::Full => t("Nur online verfügbar: liegt in iCloud und belegt auf diesem Mac fast keinen Platz. Beim Öffnen wird es heruntergeladen."),
        }
    }
}

/// (only in the cloud, compressed) from the macOS file flags.
pub fn file_flags(m: &fs::Metadata) -> (bool, bool) {
    use std::os::macos::fs::MetadataExt;
    const UF_COMPRESSED: u32 = 0x0000_0020;
    const SF_DATALESS: u32 = 0x4000_0000;
    let f = m.st_flags();
    (f & SF_DATALESS != 0, f & UF_COMPRESSED != 0)
}


/// Looks at up to 300 files inside a folder (two levels deep) to tell
/// whether its content is on this computer or only in the cloud.
pub fn folder_cloud_state(dir: &Path) -> Cloud {
    let (mut cloud, mut local, mut seen) = (0u32, 0u32, 0u32);
    let mut queue = vec![(dir.to_path_buf(), 0u8)];
    while let Some((d, depth)) = queue.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > 300 {
                break;
            }
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                if file_flags(&m).0 {
                    cloud += 1;
                } else if depth < 1 {
                    queue.push((e.path(), depth + 1));
                }
            } else if file_flags(&m).0 {
                cloud += 1;
            } else if !e.file_name().to_string_lossy().starts_with('.') {
                local += 1;
            }
        }
        if seen > 300 {
            break;
        }
    }
    match (cloud, local) {
        (0, _) => Cloud::Local,
        (_, 0) => Cloud::Full,
        _ => Cloud::Partial,
    }
}

#[cfg(test)]
mod format_tests {
    /// The format list as given (dateiformate.txt): English names must match it.
    const LIST: &str = "7Z - 7-Zip Archive
ADF - Amiga Disk File
AI - Adobe Illustrator
AVI - Audio Video Interleave
BMP - Bitmap Image
CSV - Comma-Separated Values
DMG - Apple Disk Image
DOC - Microsoft Word Document
DOCX - Microsoft Word Document
EPUB - Electronic Publication
EXE - Windows Executable
FLAC - Free Lossless Audio Codec
GIF - Graphics Interchange Format
GZ - Gzip Compressed File
HEIC - High Efficiency Image Container
HTML - Hypertext Markup Language
IFF - Interchange File Format
ISO - Optical Disc Image
JPEG - Joint Photographic Experts Group Image
JPG - Joint Photographic Experts Group Image
JSON - JavaScript Object Notation
MKV - Matroska Video
MOV - QuickTime Movie
MP3 - MPEG Audio Layer III
MP4 - MPEG-4 Video
ODT - OpenDocument Text
PDF - Adobe Portable Document Format
PNG - Portable Network Graphics
PPTX - Microsoft PowerPoint Presentation
PSD - Adobe Photoshop
RAR - Roshal Archive
RTF - Rich Text Format
SVG - Scalable Vector Graphics
TAR - Tape Archive
TIF - Tagged Image File Format
TIFF - Tagged Image File Format
TXT - Plain Text
WAV - Waveform Audio File
WEBP - WebP Image
XLSX - Microsoft Excel Spreadsheet
XML - Extensible Markup Language
ZIP - ZIP Archive";

    #[test]
    fn english_names_match_format_list() {
        for line in LIST.lines() {
            let (ext, name) = line.split_once(" - ").unwrap();
            let ext = ext.to_lowercase();
            let de = super::FORMATS.iter().find(|(e, _)| *e == ext).unwrap_or_else(|| panic!("{ext} missing")).1;
            assert_eq!(crate::i18n::english(de), name, "{ext}");
        }
        assert_eq!(super::FORMATS.len(), LIST.lines().count() + 1, "list plus the htm alias");
    }
}

#[cfg(test)]
mod nas_bench {
    /// NAS=/Volumes/video cargo test nas_listing -- --ignored --nocapture
    #[test]
    #[ignore]
    fn nas_listing() {
        let Ok(p) = std::env::var("NAS") else { return };
        let p = std::path::PathBuf::from(p);
        println!("local: {}", super::is_local(&p));
        let t = std::time::Instant::now();
        let n = super::read_dir(&p).unwrap().len();
        println!("new: {n} entries in {:?}", t.elapsed());
        let t = std::time::Instant::now();
        let n = std::fs::read_dir(&p).unwrap().flatten().map(|e| super::entry_from_ext(e.path(), true)).count();
        println!("old (as local): {n} entries in {:?}", t.elapsed());
    }
}

#[cfg(test)]
mod move_tests {
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::path::PathBuf;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("challenger-move-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// Undo puts an item back, but never over a new item of that name and
    /// not from an emptied trash.
    #[test]
    fn put_back() {
        let d = temp("putback");
        let (orig, trashed) = (d.join("a.txt"), d.join("trash a.txt"));
        fs::write(&trashed, b"old").unwrap();
        super::put_back(&orig, &trashed).unwrap();
        assert_eq!(fs::read(&orig).unwrap(), b"old");
        assert!(!trashed.exists());
        fs::write(&trashed, b"other").unwrap();
        assert_eq!(super::put_back(&orig, &trashed).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&orig).unwrap(), b"old");
        fs::remove_file(&trashed).unwrap();
        assert_eq!(super::put_back(&d.join("b"), &trashed).unwrap_err().kind(), std::io::ErrorKind::NotFound);
        fs::remove_dir_all(&d).unwrap();
    }

    /// A framework inside an app bundle: Versions/Current → A plus links to
    /// folders and files. Links are copied as links (following them failed:
    /// "neither a regular file nor a symlink to a regular file").
    #[test]
    fn copy_keeps_links() {
        let d = temp("links");
        let fw = d.join("Steam.app/Contents/Frameworks/Qt.framework");
        fs::create_dir_all(fw.join("Versions/A/Resources")).unwrap();
        fs::write(fw.join("Versions/A/Qt"), b"binary").unwrap();
        fs::write(fw.join("Versions/A/Resources/Info.plist"), b"plist").unwrap();
        symlink("A", fw.join("Versions/Current")).unwrap();
        symlink("Versions/Current/Resources", fw.join("Resources")).unwrap();
        symlink("Versions/Current/Qt", fw.join("Qt")).unwrap();
        symlink("/nonexistent/target", fw.join("Dangling")).unwrap();

        let dst = d.join("copy.app");
        super::copy_recursive(&d.join("Steam.app"), &dst).unwrap();
        let cfw = dst.join("Contents/Frameworks/Qt.framework");
        for (link, target) in [("Versions/Current", "A"), ("Resources", "Versions/Current/Resources"), ("Qt", "Versions/Current/Qt"), ("Dangling", "/nonexistent/target")] {
            let m = fs::symlink_metadata(cfw.join(link)).unwrap();
            assert!(m.file_type().is_symlink(), "{link} is not a link");
            assert_eq!(fs::read_link(cfw.join(link)).unwrap(), PathBuf::from(target));
        }
        assert_eq!(fs::read(cfw.join("Resources/Info.plist")).unwrap(), b"plist");
        assert_eq!(fs::read(cfw.join("Qt")).unwrap(), b"binary");
        fs::remove_dir_all(&d).unwrap();
    }

    /// No permission is the answer, not a copy (the old fallback copied
    /// whatever `rename` refused and left the copy behind).
    #[test]
    fn move_without_permission_does_not_copy() {
        let d = temp("perm");
        let locked = d.join("locked");
        fs::create_dir_all(locked.join("App.app/Contents")).unwrap();
        fs::write(locked.join("App.app/Contents/x"), b"x").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
        let dst = d.join("App.app");
        let err = super::move_path(&locked.join("App.app"), &dst).unwrap_err();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{err}");
        assert!(fs::symlink_metadata(&dst).is_err(), "a copy was left behind");
        assert!(locked.join("App.app/Contents/x").exists());
        fs::remove_dir_all(&d).unwrap();
    }

    /// The trash of the item's own volume, done by NSFileManager; no
    /// permission comes back as PermissionDenied (→ Finder asks).
    /// Needs a mounted test volume: CHALLENGER_TEST_VOLUME=/Volumes/x cargo test -- --ignored trash_on_volume
    #[test]
    #[ignore]
    fn trash_on_volume() {
        let Ok(vol) = std::env::var("CHALLENGER_TEST_VOLUME") else { return };
        let vol = PathBuf::from(vol);
        let f = vol.join("trash-me.txt");
        fs::write(&f, b"bye").unwrap();
        super::move_to_trash(&f).unwrap();
        assert!(!f.exists());
        let uid = unsafe { libc::getuid() };
        let trash = vol.join(format!(".Trashes/{uid}"));
        let found: Vec<_> = fs::read_dir(&trash).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        assert!(found.iter().any(|n| n.starts_with("trash-me")), "{found:?}");

        let locked = vol.join("locked");
        fs::create_dir_all(locked.join("App.app")).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
        let err = super::move_to_trash(&locked.join("App.app")).unwrap_err();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{err}");
        assert!(locked.join("App.app").exists());
    }
}
