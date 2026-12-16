//! Unpacking ZIP, 7z and RAR archives with built-in code (no external program), in the background.
//!
//! "archiv.zip" is unpacked into a new folder "archiv" next to it ("archiv (2)" if that name is
//! taken). When everything in the archive already sits in one folder of that name, that level is
//! left out – no "archiv/archiv/…". Nothing can land outside the new folder: ".." and absolute
//! names are cut down to the folder, and no entry is written through a link. A downloaded
//! archive's quarantine flag is copied onto everything unpacked from it, so Gatekeeper still
//! checks programs that came inside. On failure or cancel the new folder is removed again.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::i18n::{t, tf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Zip,
    SevenZ,
    Rar,
}

/// The archive format by extension, for the archives Challenger unpacks itself.
pub fn format_of(path: &Path) -> Option<Format> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "zip" => Some(Format::Zip),
        "7z" => Some(Format::SevenZ),
        "rar" => Some(Format::Rar),
        _ => None,
    }
}

/// Name of the folder to unpack into: "archiv.zip" → "archiv", "film.part1.rar" → "film".
pub fn folder_name(archive: &Path) -> String {
    let mut stem = archive.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if format_of(archive) == Some(Format::Rar) {
        let lower = stem.to_ascii_lowercase();
        if let Some(i) = lower.rfind(".part") {
            if i > 0 && lower.len() > i + 5 && lower[i + 5..].bytes().all(|b| b.is_ascii_digit()) {
                stem.truncate(i);
            }
        }
    }
    let stem = stem.trim();
    if stem.is_empty() {
        t("Entpackt").to_string()
    } else {
        stem.to_string()
    }
}

/// How unpacking ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// The new folder.
    Done(PathBuf),
    Cancelled,
    /// The archive is encrypted and no password was given.
    NeedPassword,
    WrongPassword,
    Failed(String),
}

#[derive(Clone, Default)]
pub struct Progress {
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub files_done: u64,
    pub files_total: u64,
    pub current: String,
    pub finished: Option<Outcome>,
}

pub struct Job {
    state: Arc<Mutex<Progress>>,
    cancel: Arc<AtomicBool>,
    pub archive: PathBuf,
    pub started: std::time::Instant,
}

impl Job {
    pub fn snapshot(&self) -> Progress {
        self.state.lock().unwrap().clone()
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn cancelling(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// Creates the target folder next to the archive and unpacks into it on a background thread.
pub fn start(archive: PathBuf, password: Option<String>) -> io::Result<Job> {
    let format = format_of(&archive).ok_or_else(|| io::Error::other(t("Dieses Archivformat wird nicht unterstützt.")))?;
    let dir = archive.parent().ok_or_else(|| io::Error::other(t("Kein Ordner")))?.to_path_buf();
    let name = folder_name(&archive);
    let target = crate::fsops::unique_new(&dir, &name, "");
    fs::create_dir(&target)?;
    let state = Arc::new(Mutex::new(Progress::default()));
    let cancel = Arc::new(AtomicBool::new(false));
    let (st, cn, src, tgt) = (state.clone(), cancel.clone(), archive.clone(), target.clone());
    std::thread::spawn(move || {
        let mut out = Out::new(tgt.clone(), name, &st, &cn, quarantine_of(&src));
        let res = match format {
            Format::Zip => unzip(&src, &mut out, password.as_deref()),
            Format::SevenZ => un7z(&src, &mut out, password.as_deref()),
            Format::Rar => unrar(&src, &mut out, password.as_deref()),
        }
        .and_then(|()| out.finish());
        let outcome = match res {
            Ok(()) => Outcome::Done(tgt.clone()),
            Err(f) => {
                let _ = fs::remove_dir_all(&tgt);
                match f {
                    _ if cn.load(Ordering::Relaxed) => Outcome::Cancelled,
                    Fail::Cancelled => Outcome::Cancelled,
                    Fail::NeedPassword => Outcome::NeedPassword,
                    Fail::WrongPassword => Outcome::WrongPassword,
                    Fail::Corrupt(m) => Outcome::Failed(tf("Das Archiv ist beschädigt oder wird nicht unterstützt ({}).", &[&m])),
                    Fail::Io(e) => Outcome::Failed(e.to_string()),
                    Fail::Msg(m) => Outcome::Failed(m),
                }
            }
        };
        st.lock().unwrap().finished = Some(outcome);
        crate::mac::wake_ui();
    });
    Ok(Job { state, cancel, archive, started: std::time::Instant::now() })
}

enum Fail {
    Cancelled,
    NeedPassword,
    WrongPassword,
    /// Reading / decoding the archive failed (damaged, unsupported – or a wrong password).
    Corrupt(String),
    /// Writing failed (disk full, no permission …).
    Io(io::Error),
    /// Shown as it is.
    Msg(String),
}

impl From<io::Error> for Fail {
    fn from(e: io::Error) -> Self {
        Fail::Io(e)
    }
}

/// The archive's quarantine flag (set by browsers and mail on downloads), if any.
fn quarantine_of(path: &Path) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    let p = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let name = c"com.apple.quarantine";
    let mut buf = vec![0u8; 1024];
    // SAFETY: valid C strings and a buffer of the given size.
    let n = unsafe { libc::getxattr(p.as_ptr(), name.as_ptr(), buf.as_mut_ptr().cast(), buf.len(), 0, 0) };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    Some(buf)
}

/// The parts of an entry name, or None when nothing is left. ".." can't climb out: it is dropped
/// like "." and empty parts, so "/etc/x" and "../../x" stay inside the target folder.
fn parts_of(name: &str) -> Option<Vec<String>> {
    let parts: Vec<String> = name.split(['/', '\\']).filter(|c| !matches!(*c, "" | "." | "..")).map(str::to_string).collect();
    (!parts.is_empty()).then_some(parts)
}

/// True when every entry sits in one top folder named like the target folder – that level is left out.
fn single_top_folder(entries: &[(String, bool)], name: &str) -> bool {
    let name = name.to_lowercase();
    let mut any = false;
    for (entry, is_dir) in entries {
        let Some(p) = parts_of(entry) else { continue };
        if p[0] == "__MACOSX" {
            continue;
        }
        if p[0].to_lowercase() != name || (p.len() == 1 && !is_dir) {
            return false;
        }
        any = true;
    }
    any
}

/// Writes the unpacked items below the target folder, safely.
struct Out<'a> {
    root: PathBuf,
    name: String,
    strip: bool,
    st: &'a Mutex<Progress>,
    cancel: &'a AtomicBool,
    quarantine: Option<Vec<u8>>,
    /// Folders with their mode and time, set at the end (children change a folder's time).
    dirs: Vec<(PathBuf, Option<u32>, Option<SystemTime>)>,
    buf: Vec<u8>,
}

impl<'a> Out<'a> {
    fn new(root: PathBuf, name: String, st: &'a Mutex<Progress>, cancel: &'a AtomicBool, quarantine: Option<Vec<u8>>) -> Self {
        Out { root, name, strip: false, st, cancel, quarantine, dirs: vec![], buf: vec![0; 1 << 20] }
    }

    fn totals(&mut self, entries: &[(String, bool)], bytes: u64) {
        self.strip = single_top_folder(entries, &self.name);
        let mut s = self.st.lock().unwrap();
        s.total_bytes = bytes;
        s.files_total = entries.iter().filter(|(_, d)| !d).count() as u64;
    }

    fn check_cancel(&self) -> Result<(), Fail> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(Fail::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Where an entry goes, or None to skip it (nothing left of the name, macOS "__MACOSX" extras).
    fn dest(&self, name: &str) -> Option<PathBuf> {
        let mut p = parts_of(name)?;
        if p[0] == "__MACOSX" {
            return None;
        }
        if self.strip {
            p.remove(0);
        }
        (!p.is_empty()).then(|| p.iter().fold(self.root.clone(), |a, c| a.join(c)))
    }

    /// Creates the folders above `dest` as real folders. False if the way leads through a link or a
    /// file (an archive trying to write elsewhere through a link it made) – the entry is skipped.
    /// An earlier item of the same name that is not a folder is replaced.
    fn prepare(&mut self, dest: &Path) -> Result<bool, Fail> {
        let Ok(rel) = dest.strip_prefix(&self.root) else { return Ok(false) };
        let comps: Vec<_> = rel.components().collect();
        let mut cur = self.root.clone();
        for c in &comps[..comps.len().saturating_sub(1)] {
            cur.push(c);
            match fs::symlink_metadata(&cur) {
                Ok(m) if m.file_type().is_dir() => {}
                Ok(_) => return Ok(false),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    fs::create_dir(&cur)?;
                    self.mark(&cur);
                    self.dirs.push((cur.clone(), None, None));
                }
                Err(e) => return Err(e.into()),
            }
        }
        if let Ok(m) = fs::symlink_metadata(dest) {
            if !m.file_type().is_dir() {
                fs::remove_file(dest)?;
            }
        }
        Ok(true)
    }

    fn set_current(&self, name: &str) {
        self.st.lock().unwrap().current = crate::mac::nfc(name);
    }

    fn dir(&mut self, name: &str, mode: Option<u32>, time: Option<SystemTime>) -> Result<(), Fail> {
        let Some(dest) = self.dest(name) else { return Ok(()) };
        if !self.prepare(&dest)? {
            return Ok(());
        }
        match fs::symlink_metadata(&dest) {
            Ok(m) if m.file_type().is_dir() => {}
            _ => {
                fs::create_dir(&dest)?;
                self.mark(&dest);
            }
        }
        self.dirs.retain(|(p, _, _)| p != &dest);
        self.dirs.push((dest, mode, time));
        Ok(())
    }

    /// Writes one file from `r`. `encrypted`: a read error then most likely means a wrong password.
    fn file(&mut self, name: &str, r: &mut dyn Read, mode: Option<u32>, time: Option<SystemTime>, encrypted: bool) -> Result<(), Fail> {
        self.check_cancel()?;
        let Some(dest) = self.dest(name) else { return Ok(()) };
        self.set_current(name);
        if self.prepare(&dest)? {
            // create_new: never opens an existing file or follows a link at this name.
            let mut f = File::options().write(true).create_new(true).open(&dest)?;
            loop {
                self.check_cancel()?;
                let n = match r.read(&mut self.buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) if encrypted => return Err(Fail::WrongPassword),
                    Err(e) => return Err(Fail::Corrupt(e.to_string())),
                };
                f.write_all(&self.buf[..n])?;
                self.st.lock().unwrap().done_bytes += n as u64;
            }
            if let Some(t) = time {
                let _ = f.set_times(fs::FileTimes::new().set_modified(t));
            }
            if let Some(m) = mode.map(|m| m & 0o777).filter(|m| *m != 0) {
                use std::os::unix::fs::PermissionsExt;
                let _ = f.set_permissions(fs::Permissions::from_mode(m));
            }
            drop(f);
            self.mark(&dest);
        }
        self.st.lock().unwrap().files_done += 1;
        Ok(())
    }

    fn symlink(&mut self, name: &str, target: &str) -> Result<(), Fail> {
        let Some(dest) = self.dest(name) else { return Ok(()) };
        if !target.is_empty() && !target.contains('\0') && self.prepare(&dest)? {
            std::os::unix::fs::symlink(target, &dest)?;
        }
        self.st.lock().unwrap().files_done += 1;
        Ok(())
    }

    /// Copies the archive's quarantine flag onto a new item (never through a link).
    fn mark(&self, path: &Path) {
        use std::os::unix::ffi::OsStrExt;
        let Some(q) = &self.quarantine else { return };
        let Ok(p) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return };
        // SAFETY: valid C strings and the flag's bytes; XATTR_NOFOLLOW = 1.
        unsafe {
            libc::setxattr(p.as_ptr(), c"com.apple.quarantine".as_ptr(), q.as_ptr().cast(), q.len(), 0, 1);
        }
    }

    /// Folder modes and times, deepest first, then the quarantine flag on the new folder itself.
    fn finish(&mut self) -> Result<(), Fail> {
        use std::os::unix::fs::PermissionsExt;
        self.dirs.sort_by_key(|(p, _, _)| std::cmp::Reverse(p.components().count()));
        for (p, mode, time) in &self.dirs {
            if let Some(t) = time {
                if let Ok(f) = File::open(p) {
                    let _ = f.set_times(fs::FileTimes::new().set_modified(*t));
                }
            }
            if let Some(m) = mode.map(|m| m & 0o777).filter(|m| *m != 0) {
                // Always keep the folder usable for its owner.
                let _ = fs::set_permissions(p, fs::Permissions::from_mode(m | 0o700));
            }
        }
        self.mark(&self.root.clone());
        Ok(())
    }
}

// ------------------------------------------------------------------- ZIP

fn zip_time(t: zip::DateTime) -> Option<SystemTime> {
    use chrono::TimeZone;
    // ZIP stores local time without a zone.
    let local = chrono::Local
        .with_ymd_and_hms(t.year() as i32, t.month() as u32, t.day() as u32, t.hour() as u32, t.minute() as u32, t.second() as u32)
        .earliest()?;
    Some(local.into())
}

fn zip_fail(e: zip::result::ZipError, have_password: bool) -> Fail {
    use zip::result::ZipError;
    match e {
        ZipError::UnsupportedArchive(m) if m == ZipError::PASSWORD_REQUIRED => Fail::NeedPassword,
        ZipError::InvalidPassword => {
            if have_password {
                Fail::WrongPassword
            } else {
                Fail::NeedPassword
            }
        }
        ZipError::Io(e) => Fail::Corrupt(e.to_string()),
        e => Fail::Corrupt(e.to_string()),
    }
}

fn unzip(path: &Path, out: &mut Out, password: Option<&str>) -> Result<(), Fail> {
    let f = File::open(path)?;
    let mut z = zip::ZipArchive::new(io::BufReader::with_capacity(1 << 16, f)).map_err(|e| zip_fail(e, false))?;
    let mut entries = Vec::with_capacity(z.len());
    let mut bytes = 0;
    let mut encrypted = false;
    for i in 0..z.len() {
        let e = z.by_index_raw(i).map_err(|e| zip_fail(e, false))?;
        bytes += e.size();
        encrypted |= e.encrypted();
        entries.push((e.name().to_string(), e.is_dir()));
    }
    if encrypted && password.is_none() {
        return Err(Fail::NeedPassword);
    }
    out.totals(&entries, bytes);
    for i in 0..z.len() {
        out.check_cancel()?;
        let enc = z.by_index_raw(i).map(|e| e.encrypted()).unwrap_or(false);
        let mut e = match (enc, password) {
            (true, Some(p)) => z.by_index_decrypt(i, p.as_bytes()),
            _ => z.by_index(i),
        }
        .map_err(|e| zip_fail(e, password.is_some()))?;
        let name = e.name().to_string();
        let mode = e.unix_mode();
        let time = e.last_modified().and_then(zip_time);
        if e.is_dir() {
            out.dir(&name, mode, time)?;
        } else if e.is_symlink() {
            let mut target = String::new();
            (&mut e).take(4096).read_to_string(&mut target).map_err(|e| Fail::Corrupt(e.to_string()))?;
            out.symlink(&name, &target)?;
        } else {
            out.file(&name, &mut e, mode, time, enc)?;
        }
    }
    Ok(())
}

// -------------------------------------------------------------------- 7z

/// 7-Zip keeps Unix modes in the upper half of the Windows attributes (flag 0x8000).
fn sevenz_mode(e: &sevenz_rust::SevenZArchiveEntry) -> Option<u32> {
    (e.has_windows_attributes && e.windows_attributes & 0x8000 != 0).then_some(e.windows_attributes >> 16)
}

fn sevenz_time(e: &sevenz_rust::SevenZArchiveEntry) -> Option<SystemTime> {
    if !e.has_last_modified_date {
        return None;
    }
    // 100 ns steps since 1601-01-01.
    let raw = e.last_modified_date.to_raw();
    let secs = (raw / 10_000_000).checked_sub(11_644_473_600)?;
    Some(UNIX_EPOCH + Duration::new(secs, (raw % 10_000_000) as u32 * 100))
}

fn sevenz_fail(e: sevenz_rust::Error, have_password: bool) -> Fail {
    use sevenz_rust::Error;
    match e {
        Error::PasswordRequired => Fail::NeedPassword,
        Error::MaybeBadPassword(_) => Fail::WrongPassword,
        Error::ChecksumVerificationFailed if have_password => Fail::WrongPassword,
        Error::Io(e, _) | Error::FileOpen(e, _) if e.kind() == io::ErrorKind::NotFound => Fail::Io(e),
        e => Fail::Corrupt(e.to_string()),
    }
}

fn un7z(path: &Path, out: &mut Out, password: Option<&str>) -> Result<(), Fail> {
    let pw = password.map(sevenz_rust::Password::from).unwrap_or_else(sevenz_rust::Password::empty);
    let mut r = sevenz_rust::SevenZReader::open(path, pw).map_err(|e| sevenz_fail(e, password.is_some()))?;
    let files = &r.archive().files;
    let entries: Vec<(String, bool)> = files.iter().filter(|e| !e.is_anti_item).map(|e| (e.name.clone(), e.is_directory)).collect();
    let bytes = files.iter().map(|e| e.size).sum();
    out.totals(&entries, bytes);
    // The reader only stops on an error: keep ours aside and hand it a placeholder.
    let mut failure: Option<Fail> = None;
    let res = r.for_each_entries(|e, rd| {
        if e.is_anti_item {
            return Ok(true);
        }
        let mode = sevenz_mode(e);
        let res = if e.is_directory {
            out.dir(&e.name, mode, sevenz_time(e))
        } else if mode.is_some_and(|m| m & 0o170000 == 0o120000) {
            let mut target = String::new();
            match rd.take(4096).read_to_string(&mut target) {
                Ok(_) => out.symlink(&e.name, &target),
                Err(err) => Err(Fail::Corrupt(err.to_string())),
            }
        } else {
            out.file(&e.name, rd, mode, sevenz_time(e), password.is_some())
        };
        match res {
            // The reader doesn't skip by itself: read what a skipped entry left over.
            Ok(()) => io::copy(rd, &mut io::sink()).map(|_| true).map_err(|e| sevenz_rust::Error::io(e)),
            Err(f) => {
                failure = Some(f);
                Err(sevenz_rust::Error::other("stopped"))
            }
        }
    });
    if let Some(f) = failure {
        return Err(f);
    }
    res.map_err(|e| sevenz_fail(e, password.is_some()))
}

// ------------------------------------------------------------------- RAR

fn rar_fail(e: unrar::error::UnrarError, have_password: bool) -> Fail {
    use unrar::error::Code;
    match e.code {
        Code::MissingPassword => Fail::NeedPassword,
        Code::BadPassword => Fail::WrongPassword,
        Code::BadData if have_password => Fail::WrongPassword,
        // The next part of a multi-part archive is missing.
        Code::EOpen if e.when != unrar::error::When::Open => Fail::Msg(t("Ein Teil des mehrteiligen Archivs fehlt.").to_string()),
        Code::ECreate | Code::EWrite => Fail::Io(io::Error::other(e.to_string())),
        _ => Fail::Corrupt(e.to_string()),
    }
}

fn unrar(path: &Path, out: &mut Out, password: Option<&str>) -> Result<(), Fail> {
    let open = || match password {
        Some(p) => unrar::Archive::with_password(path, p.as_bytes()),
        None => unrar::Archive::new(path),
    }
    .as_first_part();
    let have_pw = password.is_some();
    // First pass: names and sizes (headers only).
    let mut entries = vec![];
    let mut bytes = 0;
    let mut encrypted = false;
    for h in open().open_for_listing().map_err(|e| rar_fail(e, have_pw))? {
        let h = h.map_err(|e| rar_fail(e, have_pw))?;
        bytes += h.unpacked_size;
        encrypted |= h.is_encrypted();
        entries.push((h.filename.to_string_lossy().into_owned(), h.is_directory()));
    }
    if encrypted && !have_pw {
        return Err(Fail::NeedPassword);
    }
    out.totals(&entries, bytes);
    let mut a = open().open_for_processing().map_err(|e| rar_fail(e, have_pw))?;
    while let Some(h) = a.read_header().map_err(|e| rar_fail(e, have_pw))? {
        out.check_cancel()?;
        let e = h.entry();
        let name = e.filename.to_string_lossy().into_owned();
        let size = e.unpacked_size;
        if e.is_directory() {
            out.dir(&name, None, None)?;
            a = h.skip().map_err(|e| rar_fail(e, have_pw))?;
            continue;
        }
        let dest = out.dest(&name);
        match dest {
            Some(dest) if out.prepare(&dest)? => {
                out.set_current(&name);
                a = h.extract_to(&dest).map_err(|e| rar_fail(e, have_pw))?;
                out.mark(&dest);
            }
            _ => a = h.skip().map_err(|e| rar_fail(e, have_pw))?,
        }
        let mut s = out.st.lock().unwrap();
        s.done_bytes += size;
        s.files_done += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(job: &Job) -> Outcome {
        for _ in 0..600 {
            if let Some(o) = job.snapshot().finished {
                return o;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("unpacking did not finish");
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("challenger-extract-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn names() {
        assert_eq!(folder_name(Path::new("/x/archive77.zip")), "archive77");
        assert_eq!(folder_name(Path::new("/x/Fotos 2024.7z")), "Fotos 2024");
        assert_eq!(folder_name(Path::new("/x/film.part1.rar")), "film");
        assert_eq!(folder_name(Path::new("/x/film.part12.RAR")), "film");
        assert_eq!(folder_name(Path::new("/x/my.part.rar")), "my.part");
        assert_eq!(format_of(Path::new("a.ZIP")), Some(Format::Zip));
        assert_eq!(format_of(Path::new("a.tar")), None);
        assert_eq!(parts_of("../../etc/passwd").unwrap(), vec!["etc", "passwd"]);
        assert_eq!(parts_of("/abs/x").unwrap(), vec!["abs", "x"]);
        assert!(parts_of("./..").is_none());
        let e = |v: &[(&str, bool)]| v.iter().map(|(n, d)| (n.to_string(), *d)).collect::<Vec<_>>();
        assert!(single_top_folder(&e(&[("Proj/", true), ("Proj/a.txt", false), ("__MACOSX/._a", false)]), "proj"));
        assert!(!single_top_folder(&e(&[("Proj/a.txt", false), ("b.txt", false)]), "Proj"));
        assert!(!single_top_folder(&e(&[("Proj", false)]), "Proj"));
        assert!(!single_top_folder(&e(&[("Other/a.txt", false)]), "Proj"));
    }

    fn make_zip(path: &Path, entries: &[(&str, &[u8])], top: Option<&str>) {
        use zip::write::SimpleFileOptions;
        let mut w = zip::ZipWriter::new(File::create(path).unwrap());
        let opt = SimpleFileOptions::default().unix_permissions(0o755);
        if let Some(t) = top {
            w.add_directory(format!("{t}/"), opt).unwrap();
        }
        for (name, data) in entries {
            let name = match top {
                Some(t) => format!("{t}/{name}"),
                None => name.to_string(),
            };
            w.start_file(name, opt).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }

    #[test]
    fn zip_into_folder_named_like_archive() {
        let d = tmp("zip");
        let a = d.join("archive77.zip");
        make_zip(&a, &[("a.txt", b"hello"), ("sub/b.txt", b"world"), ("../evil.txt", b"x"), ("__MACOSX/._a.txt", b"junk")], None);
        let job = start(a.clone(), None).unwrap();
        assert_eq!(wait(&job), Outcome::Done(d.join("archive77")));
        let t = d.join("archive77");
        assert_eq!(fs::read(t.join("a.txt")).unwrap(), b"hello");
        assert_eq!(fs::read(t.join("sub/b.txt")).unwrap(), b"world");
        // ".." stays inside, macOS extras are left out.
        assert_eq!(fs::read(t.join("evil.txt")).unwrap(), b"x");
        assert!(!d.join("evil.txt").exists());
        assert!(!t.join("__MACOSX").exists());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(t.join("a.txt")).unwrap().permissions().mode() & 0o777, 0o755);
        // Again: the folder name is taken now.
        let job = start(a, None).unwrap();
        assert_eq!(wait(&job), Outcome::Done(d.join("archive77 (2)")));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn zip_with_same_top_folder_is_not_nested() {
        let d = tmp("zip-top");
        let a = d.join("Projekt.zip");
        make_zip(&a, &[("a.txt", b"1"), ("x/b.txt", b"2")], Some("Projekt"));
        let job = start(a, None).unwrap();
        assert_eq!(wait(&job), Outcome::Done(d.join("Projekt")));
        assert_eq!(fs::read(d.join("Projekt/a.txt")).unwrap(), b"1");
        assert_eq!(fs::read(d.join("Projekt/x/b.txt")).unwrap(), b"2");
        assert!(!d.join("Projekt/Projekt").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn zip_link_cannot_lead_outside() {
        use zip::write::SimpleFileOptions;
        let d = tmp("zip-link");
        let outside = d.join("outside");
        fs::create_dir(&outside).unwrap();
        let a = d.join("bad.zip");
        let mut w = zip::ZipWriter::new(File::create(&a).unwrap());
        let opt = SimpleFileOptions::default();
        w.add_symlink("link", outside.to_string_lossy(), opt).unwrap();
        w.start_file("link/pwned.txt", opt).unwrap();
        w.write_all(b"x").unwrap();
        w.start_file("ok.txt", opt).unwrap();
        w.write_all(b"fine").unwrap();
        w.finish().unwrap();
        let job = start(a, None).unwrap();
        assert_eq!(wait(&job), Outcome::Done(d.join("bad")));
        assert!(!outside.join("pwned.txt").exists());
        assert!(fs::symlink_metadata(d.join("bad/link")).unwrap().file_type().is_symlink());
        assert_eq!(fs::read(d.join("bad/ok.txt")).unwrap(), b"fine");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn zip_password() {
        use zip::write::SimpleFileOptions;
        let d = tmp("zip-pw");
        let a = d.join("geheim.zip");
        let mut w = zip::ZipWriter::new(File::create(&a).unwrap());
        let opt = SimpleFileOptions::default().with_aes_encryption(zip::AesMode::Aes256, "richtig");
        w.start_file("s.txt", opt).unwrap();
        w.write_all(b"secret").unwrap();
        w.finish().unwrap();
        assert_eq!(wait(&start(a.clone(), None).unwrap()), Outcome::NeedPassword);
        assert!(!d.join("geheim").exists(), "folder left behind");
        assert_eq!(wait(&start(a.clone(), Some("falsch".into())).unwrap()), Outcome::WrongPassword);
        assert_eq!(wait(&start(a, Some("richtig".into())).unwrap()), Outcome::Done(d.join("geheim")));
        assert_eq!(fs::read(d.join("geheim/s.txt")).unwrap(), b"secret");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn sevenz_roundtrip() {
        let d = tmp("7z");
        let src = d.join("Quelle");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), b"seven").unwrap();
        fs::write(src.join("sub/b.txt"), vec![7u8; 300_000]).unwrap();
        let a = d.join("Paket.7z");
        sevenz_rust::compress_to_path(&src, &a).unwrap();
        let job = start(a, None).unwrap();
        assert_eq!(wait(&job), Outcome::Done(d.join("Paket")));
        assert_eq!(fs::read(d.join("Paket/a.txt")).unwrap(), b"seven");
        assert_eq!(fs::read(d.join("Paket/sub/b.txt")).unwrap().len(), 300_000);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn broken_archive_leaves_nothing() {
        let d = tmp("broken");
        for name in ["kaputt.zip", "kaputt.7z", "kaputt.rar"] {
            let a = d.join(name);
            fs::write(&a, b"this is not an archive at all").unwrap();
            let o = wait(&start(a, None).unwrap());
            assert!(matches!(o, Outcome::Failed(_)), "{name}: {o:?}");
            assert!(!d.join("kaputt").exists(), "{name}: folder left behind");
        }
        let _ = fs::remove_dir_all(&d);
    }

    /// RAR samples (e.g. the `data` folder of the unrar crate):
    /// `CHALLENGER_TEST_RAR_DIR=… cargo test -- --ignored extract::tests::rar_samples --nocapture`
    #[test]
    #[ignore]
    fn rar_samples() {
        let src = PathBuf::from(std::env::var("CHALLENGER_TEST_RAR_DIR").expect("CHALLENGER_TEST_RAR_DIR"));
        let d = tmp("rar-samples");
        let run = |name: &str, pw: Option<&str>| -> (Outcome, Vec<(String, Vec<u8>)>) {
            let a = d.join(name);
            fs::copy(src.join(name), &a).unwrap();
            let o = wait(&start(a.clone(), pw.map(str::to_string)).unwrap());
            let mut files = vec![];
            if let Outcome::Done(t) = &o {
                let mut stack = vec![t.clone()];
                while let Some(p) = stack.pop() {
                    for e in fs::read_dir(&p).unwrap().flatten() {
                        if e.file_type().unwrap().is_dir() {
                            stack.push(e.path());
                        } else {
                            files.push((e.path().strip_prefix(t).unwrap().display().to_string(), fs::read(e.path()).unwrap()));
                        }
                    }
                }
                fs::remove_dir_all(t).unwrap();
            }
            fs::remove_file(&a).unwrap();
            files.sort();
            eprintln!("{name}: {o:?} {:?}", files.iter().map(|(n, b)| (n, b.len())).collect::<Vec<_>>());
            (o, files)
        };
        let (o, files) = run("version.rar", None);
        assert!(matches!(o, Outcome::Done(_)));
        assert!(!files.is_empty());
        assert!(matches!(run("solid.rar", None).0, Outcome::Done(_)));
        assert!(matches!(run("unicode.rar", None).0, Outcome::Done(_)));
        assert_eq!(run("crypted.rar", None).0, Outcome::NeedPassword);
        assert_eq!(run("crypted.rar", Some("falsch")).0, Outcome::WrongPassword);
        let (o, files) = run("crypted.rar", Some("unrar"));
        assert!(matches!(o, Outcome::Done(_)));
        assert!(!files.is_empty());
        // Encrypted names: even the list needs the password.
        assert_eq!(run("comment-hpw-password.rar", None).0, Outcome::NeedPassword);
        assert!(matches!(run("comment-hpw-password.rar", Some("password")).0, Outcome::Done(_)));
        // First part without the others: an error, nothing left behind.
        assert!(matches!(run("archive.part1.rar", None).0, Outcome::Failed(_)));
        assert!(!d.join("archive").exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// RAR files can't be made here (no packer); with `rar` installed this checks a real one.
    #[test]
    fn rar_if_tool_available() {
        let Some(rar) = ["/opt/homebrew/bin/rar", "/usr/local/bin/rar"].into_iter().map(PathBuf::from).find(|p| p.is_file()) else {
            return;
        };
        let d = tmp("rar");
        fs::create_dir_all(d.join("src/sub")).unwrap();
        fs::write(d.join("src/a.txt"), b"rar!").unwrap();
        fs::write(d.join("src/sub/b.txt"), b"deep").unwrap();
        let ok = std::process::Command::new(rar).current_dir(d.join("src")).args(["a", "-r", "-idq", "../Daten.rar", "."]).status().unwrap();
        assert!(ok.success());
        assert_eq!(wait(&start(d.join("Daten.rar"), None).unwrap()), Outcome::Done(d.join("Daten")));
        assert_eq!(fs::read(d.join("Daten/a.txt")).unwrap(), b"rar!");
        assert_eq!(fs::read(d.join("Daten/sub/b.txt")).unwrap(), b"deep");
        let _ = fs::remove_dir_all(&d);
    }
}
