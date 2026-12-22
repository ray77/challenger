//! File system helpers: listing, copying, moving, trash, formatting.

#[allow(unused_imports)]
use crate::i18n::{t, tf};
use crate::volumes;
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
    ("nfo", "NFO-Textdatei"),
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
        "d64" | "g64" | "x64" | "d71" | "d81" | "d80" | "d82" | "d2m" => t("Commodore-Diskettenabbild"),
        "t64" => t("C64-Kassettenabbild"),
        "prg" => t("C64-Programm"),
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
        "txt" | "nfo" | "diz" | "md" | "log" | "ini" | "cfg" | "conf" => Kind::Text,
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

/// A file's name as Challenger shows it: composed ("ü" as one character). Names
/// can be stored decomposed ("u" + U+0308, common for files from older Macs, ZIP
/// files and Git); egui would draw the lone mark as a box, and a search for "ü"
/// would miss them. Only for showing, searching and comparing, never to reach the
/// file: a server or a case-sensitive volume may tell the two spellings apart.
pub fn shown_name(path: &Path) -> String {
    path.file_name().map(|n| crate::mac::nfc(&n.to_string_lossy())).unwrap_or_default()
}

/// The whole path as Challenger shows it (see `shown_name`).
pub fn shown_path(path: &Path) -> String {
    crate::mac::nfc(&path.to_string_lossy())
}

/// A shown name for sorting: lower case, "ä" next to "a" like in Finder instead of after "z".
pub fn sort_key(name: &str) -> String {
    let low = name.to_lowercase();
    if low.is_ascii() {
        return low;
    }
    low.chars()
        .map(|c| match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
            'ď' | 'đ' => 'd',
            'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
            'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
            'ł' | 'ĺ' | 'ļ' | 'ľ' => 'l',
            'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
            'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
            'ŕ' | 'ŗ' | 'ř' => 'r',
            'ß' | 'ś' | 'ŝ' | 'ş' | 'š' => 's',
            'ţ' | 'ť' => 't',
            'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            c => c,
        })
        .collect()
}

pub fn entry_from(path: PathBuf) -> Entry {
    let local = is_local(&path);
    entry_from_ext(path, local)
}

fn entry_from_ext(path: PathBuf, local: bool) -> Entry {
    let name = if path.file_name().is_some() { shown_name(&path) } else { shown_path(&path) };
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
    v.sort_by_cached_key(|p| sort_key(&shown_name(p)));
    v
}

/// Recursive name search below `root`, limited in count and depth.
pub fn search(root: &Path, query: &str, show_hidden: bool, limit: usize) -> Vec<Entry> {
    let q = crate::mac::nfc(query).to_lowercase();
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for item in rd.flatten() {
            let name = crate::mac::nfc(&item.file_name().to_string_lossy());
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

/// The folder all `paths` are in, if it is the same one.
pub fn common_folder<'a>(mut paths: impl Iterator<Item = &'a PathBuf>) -> Option<PathBuf> {
    let dir = paths.next()?.parent()?;
    paths.all(|p| p.parent() == Some(dir)).then(|| dir.to_path_buf())
}

/// Follows a copy (`copy_tree`, `move_with`): the file being copied, bytes as
/// they are written, and whether to stop. Called on the copying thread; `bytes`
/// also from inside copyfile(3), so it must not panic or block.
pub trait CopyWatch {
    fn file(&self, _path: &Path) {}
    fn bytes(&self, _n: u64) {}
    fn file_done(&self) {}
    fn stopped(&self) -> bool {
        false
    }
}

/// Copies without anyone watching.
pub struct NoWatch;
impl CopyWatch for NoWatch {}

/// The error a stopped copy ends with.
pub fn stopped_error() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "cancelled")
}

pub fn copy_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    copy_tree(src, dst, &NoWatch)
}

/// `copy_recursive` that reports to `w` and stops when it says so.
pub fn copy_tree(src: &Path, dst: &Path, w: &dyn CopyWatch) -> io::Result<()> {
    if w.stopped() {
        return Err(stopped_error());
    }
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
            copy_tree(&item.path(), &dst.join(item.file_name()), w)?;
        }
        Ok(())
    } else {
        w.file(src);
        copy_file(src, dst, meta.len(), w)?;
        w.file_done();
        Ok(())
    }
}

/// One file with copyfile(3), like `fs::copy` (clone on APFS, data,
/// permissions, extended attributes), but reporting the bytes as they are
/// written so a big file moves the progress bar, and able to stop half-way.
fn copy_file(src: &Path, dst: &Path, size: u64, w: &dyn CopyWatch) -> io::Result<()> {
    use libc::{c_char, c_int, c_void, copyfile_state_t};
    use std::os::unix::ffi::OsStrExt;
    struct Ctx<'a> {
        w: &'a dyn CopyWatch,
        seen: u64,
    }
    extern "C" fn status(what: c_int, stage: c_int, state: copyfile_state_t, _: *const c_char, _: *const c_char, ctx: *mut c_void) -> c_int {
        // SAFETY: ctx is the `Ctx` below, alive for the whole copyfile call.
        let ctx = unsafe { &mut *(ctx as *mut Ctx) };
        if stage == libc::COPYFILE_ERR {
            // A data error must end the copy (CONTINUE would write again and
            // again into a full disk); a missing extended attribute does not,
            // as without a callback.
            return if what == libc::COPYFILE_COPY_XATTR { libc::COPYFILE_CONTINUE } else { libc::COPYFILE_QUIT };
        }
        if what == libc::COPYFILE_COPY_DATA && stage == libc::COPYFILE_PROGRESS {
            let mut copied: libc::off_t = 0;
            // SAFETY: COPYFILE_STATE_COPIED is an off_t.
            if unsafe { libc::copyfile_state_get(state, libc::COPYFILE_STATE_COPIED as u32, &mut copied as *mut _ as *mut c_void) } == 0 {
                let c = copied.max(0) as u64;
                if c > ctx.seen {
                    ctx.w.bytes(c - ctx.seen);
                    ctx.seen = c;
                }
            }
            if ctx.w.stopped() {
                return libc::COPYFILE_QUIT;
            }
        }
        libc::COPYFILE_CONTINUE
    }
    let from = std::ffi::CString::new(src.as_os_str().as_bytes())?;
    let to = std::ffi::CString::new(dst.as_os_str().as_bytes())?;
    let mut ctx = Ctx { w, seen: 0 };
    // SAFETY: plain copyfile(3) calls; the state is freed below, `ctx` outlives it.
    let res = unsafe {
        let state = libc::copyfile_state_alloc();
        let cb: libc::copyfile_callback_t = Some(status);
        libc::copyfile_state_set(state, libc::COPYFILE_STATE_STATUS_CB as u32, cb.map_or(std::ptr::null(), |f| f as *const c_void));
        libc::copyfile_state_set(state, libc::COPYFILE_STATE_STATUS_CTX as u32, &mut ctx as *mut Ctx as *const c_void);
        let r = libc::copyfile(from.as_ptr(), to.as_ptr(), state, libc::COPYFILE_CLONE | libc::COPYFILE_METADATA | libc::COPYFILE_DATA);
        let err = io::Error::last_os_error();
        libc::copyfile_state_free(state);
        if r == 0 { Ok(()) } else { Err(err) }
    };
    match res {
        // A clone (or a small file) reports no progress: count what is left.
        Ok(()) => {
            w.bytes(size.saturating_sub(ctx.seen));
            Ok(())
        }
        // Not ours (copyfile never writes over an item that is there).
        Err(e) if e.raw_os_error() == Some(libc::EEXIST) => Err(e),
        Err(e) if e.raw_os_error() == Some(libc::ECANCELED) || w.stopped() => {
            let _ = fs::remove_file(dst);
            Err(stopped_error())
        }
        Err(e) => {
            let _ = fs::remove_file(dst);
            Err(e)
        }
    }
}

pub fn move_path(src: &Path, dst: &Path) -> io::Result<()> {
    move_with(src, dst, &NoWatch)
}

/// `move_path` that reports a copy to another volume to `w`.
pub fn move_with(src: &Path, dst: &Path, w: &dyn CopyWatch) -> io::Result<()> {
    if dst.starts_with(src) {
        return Err(io::Error::other(t("Ein Ordner kann nicht in sich selbst verschoben werden.")));
    }
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        // Another volume: copy, then delete the original. Any other error
        // (e.g. no permission) is the real answer – copying would not help.
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            let existed = fs::symlink_metadata(dst).is_ok();
            if let Err(e) = copy_tree(src, dst, w) {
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

/// `remove_permanently` that reports each file to `w` and stops when it says
/// so (what is deleted by then stays deleted). Links are deleted, not followed.
pub fn remove_tree(p: &Path, w: &dyn CopyWatch) -> io::Result<()> {
    if w.stopped() {
        return Err(stopped_error());
    }
    if !fs::symlink_metadata(p)?.is_dir() {
        w.file(p);
        fs::remove_file(p)?;
        w.file_done();
        return Ok(());
    }
    // The whole list first: some file servers skip entries while deleting.
    let items = fs::read_dir(p)?.collect::<io::Result<Vec<_>>>()?;
    for item in items {
        match remove_tree(&item.path(), w) {
            // "._name" disappears together with "name" (FAT, file servers).
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            r => r?,
        }
    }
    fs::remove_dir(p)
}

/// The device `p` is on (a link itself, not where it points to).
pub fn device(p: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(p).ok().map(|m| m.dev())
}

/// The volume `p` is on: what is mounted where (tells volumes apart), and its
/// name. Asks the folder around `p`, so a link is not followed.
pub fn volume_of(p: &Path) -> Option<(String, String)> {
    use std::os::unix::ffi::OsStrExt;
    let dir = std::ffi::CString::new(p.parent().unwrap_or(p).as_os_str().as_bytes()).ok()?;
    // SAFETY: statfs fills the struct; the names in it end with a NUL.
    let (from, on) = unsafe {
        let mut s: libc::statfs = std::mem::zeroed();
        if libc::statfs(dir.as_ptr(), &mut s) != 0 {
            return None;
        }
        let text = |c: &[libc::c_char]| std::ffi::CStr::from_ptr(c.as_ptr()).to_string_lossy().to_string();
        (text(&s.f_mntfromname), text(&s.f_mntonname))
    };
    let name = Path::new(&on).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| on.clone());
    Some((format!("{from} on {on}"), name))
}

/// Moves an item to the trash of its volume, like Finder (no copying across
/// volumes); returns where it is now (undo). Items Challenger may not move give
/// `PermissionDenied`, volumes without a trash `Unsupported`.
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

/// Folders that stay where they are when someone drags them by mistake: the home folder, what macOS
/// puts into it and what lies right under "/" (drives too). They are only ever copied.
pub fn stays(path: &Path) -> bool {
    const HOME: [&str; 9] = ["Applications", "Desktop", "Documents", "Downloads", "Library", "Movies", "Music", "Pictures", "Public"];
    let Some(parent) = path.parent() else { return true };
    if ["/", "/Users", "/Volumes"].iter().any(|p| parent == Path::new(p)) {
        return true;
    }
    dirs::home_dir().is_some_and(|h| path == h || parent == h && path.file_name().is_some_and(|n| HOME.iter().any(|x| n == *x)))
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
    pub kind: volumes::Kind,
    /// (total, free) bytes, if known.
    pub space: Option<(u64, u64)>,
}

pub fn drives() -> Vec<Drive> {
    let mut v = Vec::new();
    {
        let kinds = volumes::kinds();
        v.push(Drive { name: "Macintosh HD (/)".into(), path: PathBuf::from("/"), kind: volumes::Kind::Internal, space: None });
        // The README's films (`film.rs`) show nothing of the Mac they are made on.
        let filmed = std::env::var_os("CHALLENGER_FILM").is_some();
        if let Some(rd) = fs::read_dir("/Volumes").ok().filter(|_| !filmed) {
            for e in rd.flatten() {
                let p = e.path();
                let real = fs::canonicalize(&p).unwrap_or(p.clone());
                if real == Path::new("/") {
                    continue;
                }
                v.push(Drive { name: shown_name(&p), kind: volumes::kind_of(&kinds, &p), path: p, space: None });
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
    // Not `statvfs`: it counts blocks in 32 bits, a NAS of 7 TB shows up as 3 TB.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let total = st.f_blocks * st.f_bsize as u64;
    let free = st.f_bavail * st.f_bsize as u64;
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
        assert_eq!(super::FORMATS.len(), LIST.lines().count() + 2, "list plus the htm alias and nfo");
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
mod name_tests {
    use super::*;

    /// "Müll" stored as "u" + U+0308: shown and found as one character, the path keeps its spelling.
    #[test]
    fn decomposed_names_are_shown_composed() {
        let dir = std::env::temp_dir().join(format!("challenger-names-{}", std::process::id()));
        let stored = dir.join("Mu\u{308}ll");
        fs::create_dir_all(stored.join("A\u{308}pfel")).unwrap();
        let list = read_dir(&dir).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "M\u{fc}ll");
        assert_eq!(list[0].path, stored);
        assert_eq!(shown_path(&stored), format!("{}/M\u{fc}ll", dir.display()));
        for q in ["m\u{fc}ll", "MU\u{308}LL"] {
            let hits = search(&dir, q, false, 10);
            assert_eq!(hits.iter().map(|e| e.path.clone()).collect::<Vec<_>>(), vec![stored.clone()], "{q:?}");
        }
        assert_eq!(crate::i18n::tf("\"{}\" komprimieren", &[&"Mu\u{308}ll"]).matches('\u{308}').count(), 0);
        fs::remove_dir_all(&dir).unwrap();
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

    /// Copies to another volume (no clone, so copyfile reports progress):
    /// the bytes come in parts, stopping half-way through a file removes it,
    /// a stopped move keeps the original, a full disk is an error, not a hang.
    /// Needs a small mounted test volume (e.g. 64 MB FAT):
    /// CHALLENGER_TEST_VOLUME=/Volumes/x cargo test -- --ignored copy_to_volume
    #[test]
    #[ignore]
    fn copy_to_volume() {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        struct W {
            calls: AtomicU64,
            bytes: AtomicU64,
            stop_at: u64,
        }
        impl super::CopyWatch for W {
            fn bytes(&self, n: u64) {
                self.calls.fetch_add(1, Relaxed);
                self.bytes.fetch_add(n, Relaxed);
            }
            fn stopped(&self) -> bool {
                self.stop_at > 0 && self.bytes.load(Relaxed) >= self.stop_at
            }
        }
        let w = |stop_at| W { calls: AtomicU64::new(0), bytes: AtomicU64::new(0), stop_at };
        let Ok(vol) = std::env::var("CHALLENGER_TEST_VOLUME") else { return };
        let vol = PathBuf::from(vol);
        let d = temp("vol");
        let data: Vec<u8> = (0..20_000_000u32).map(|i| (i % 253) as u8).collect();
        fs::write(d.join("big.bin"), &data).unwrap();

        let dst = vol.join("cj-big.bin");
        let watch = w(0);
        super::copy_tree(&d.join("big.bin"), &dst, &watch).unwrap();
        assert!(watch.calls.load(Relaxed) > 2, "no progress while copying");
        assert_eq!(watch.bytes.load(Relaxed), 20_000_000);
        assert_eq!(fs::read(&dst).unwrap(), data);
        // There is one: not overwritten, not deleted.
        let err = super::copy_tree(&d.join("big.bin"), &dst, &w(0)).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(libc::EEXIST), "{err}");
        assert_eq!(fs::metadata(&dst).unwrap().len(), 20_000_000);
        fs::remove_file(&dst).unwrap();

        let half = vol.join("cj-half.bin");
        let err = super::copy_tree(&d.join("big.bin"), &half, &w(5_000_000)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Interrupted, "{err}");
        assert!(fs::symlink_metadata(&half).is_err(), "half file left");

        let tree = d.join("Ordner");
        fs::create_dir_all(&tree).unwrap();
        for i in 0..4 {
            fs::write(tree.join(format!("{i}.bin")), &data[..4_000_000]).unwrap();
        }
        let moved = vol.join("cj-Ordner");
        let err = super::move_with(&tree, &moved, &w(9_000_000)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Interrupted, "{err}");
        assert!(fs::symlink_metadata(&moved).is_err(), "half folder left");
        assert_eq!(fs::read_dir(&tree).unwrap().count(), 4);

        // Fills the volume: an error after a while, never a hang.
        let t0 = std::time::Instant::now();
        let mut full = None;
        for i in 0..20 {
            if let Err(e) = super::copy_tree(&d.join("big.bin"), &vol.join(format!("cj-fill{i}.bin")), &w(0)) {
                full = Some((i, e));
                break;
            }
        }
        let (i, e) = full.expect("volume never full");
        assert_eq!(e.raw_os_error(), Some(libc::ENOSPC), "{e}");
        assert!(fs::symlink_metadata(vol.join(format!("cj-fill{i}.bin"))).is_err(), "half file left");
        assert!(t0.elapsed().as_secs() < 60);
        for i in 0..i {
            fs::remove_file(vol.join(format!("cj-fill{i}.bin"))).unwrap();
        }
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

#[cfg(test)]
mod stays_tests {
    use super::*;

    /// Home, what macOS puts there and what lies right under "/" are only copied when dragged.
    #[test]
    fn some_folders_stay() {
        let home = dirs::home_dir().unwrap();
        for p in [Path::new("/"), Path::new("/Applications"), Path::new("/Volumes/Stick"), &home, &home.join("Documents"), &home.join("Library")] {
            assert!(stays(p), "{p:?}");
        }
        for p in [home.join("Projekt"), home.join("Documents/Library"), "/Volumes/Stick/Fotos".into(), "/private/tmp/Desktop".into()] {
            assert!(!stays(&p), "{p:?}");
        }
    }
}
