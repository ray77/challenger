//! Packing files and folders into ZIP or 7z archives, in the background.
//!
//! "Windows-compatible" mode works like BlueHarvest: macOS-only data
//! (.DS_Store, AppleDouble "._" files, .Spotlight-V100, .fseventsd, .Trashes,
//! __MACOSX, Icon\r …) is left out, symbolic links are skipped and names that
//! Windows can't store are made safe.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Zip,
    SevenZ,
}

impl Format {
    pub fn ext(self) -> &'static str {
        match self {
            Format::Zip => ".zip",
            Format::SevenZ => ".7z",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Format::Zip => "zip",
            Format::SevenZ => "7z",
        }
    }
    pub fn from_key(k: &str) -> Option<Self> {
        match k {
            "zip" => Some(Format::Zip),
            "7z" => Some(Format::SevenZ),
            _ => None,
        }
    }
}

/// Names of macOS system files and folders that Windows doesn't need.
const MAC_JUNK: &[&str] = &[
    ".DS_Store",
    ".AppleDouble",
    ".AppleDB",
    ".AppleDesktop",
    ".LSOverride",
    ".DocumentRevisions-V100",
    ".fseventsd",
    ".Spotlight-V100",
    ".TemporaryItems",
    ".Trashes",
    ".VolumeIcon.icns",
    ".com.apple.timemachine.donotpresent",
    ".com.apple.timemachine.supported",
    ".apdisk",
    ".localized",
    ".PKInstallSandboxManager",
    ".PKInstallSandboxManager-SystemSoftware",
    "__MACOSX",
    "Icon\r",
    "Network Trash Folder",
    "Temporary Items",
];

pub fn is_mac_junk(name: &str) -> bool {
    name.starts_with("._") || MAC_JUNK.contains(&name)
}

/// Makes a single name safe for Windows: no < > : " \ | ? * or control
/// characters, no trailing dots or spaces, no reserved device names.
fn windows_safe(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*') || (c as u32) < 32 { '_' } else { c })
        .collect();
    while s.ends_with('.') || s.ends_with(' ') {
        s.pop();
    }
    if s.is_empty() {
        s.push('_');
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2",
        "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem.as_str()) {
        s.insert(0, '_');
    }
    s
}

struct Item {
    path: PathBuf,
    name: String,
    is_dir: bool,
    size: u64,
}

fn collect(sources: &[PathBuf], win: bool, skipped: &mut u64) -> Vec<Item> {
    let mut out = vec![];
    for src in sources {
        let base = src.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let mut stack = vec![src.clone()];
        while let Some(p) = stack.pop() {
            let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
            let file_name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if win && (is_mac_junk(&file_name) || meta.file_type().is_symlink()) {
                *skipped += 1;
                continue;
            }
            let rel = p.strip_prefix(&base).unwrap_or(&p);
            let mut parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
            if win {
                parts = parts.iter().map(|s| windows_safe(s)).collect();
            }
            let name = parts.join("/");
            if meta.is_dir() {
                out.push(Item { path: p.clone(), name, is_dir: true, size: 0 });
                if let Ok(rd) = std::fs::read_dir(&p) {
                    let mut kids: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
                    kids.sort();
                    kids.reverse();
                    stack.extend(kids);
                }
            } else if meta.is_file() || !win {
                out.push(Item { path: p.clone(), name, is_dir: false, size: if meta.is_file() { meta.len() } else { 0 } });
            }
        }
    }
    out
}

#[derive(Clone, Default)]
pub struct Progress {
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub files_done: u64,
    pub files_total: u64,
    pub skipped: u64,
    /// Bytes already written to the archive (shown while 7-Zip works).
    pub written: u64,
    /// Extra step after the data is packed (e.g. "Archiv wird abgeschlossen …"); empty otherwise.
    pub phase: &'static str,
    pub current: String,
    /// Some(Ok(archive)) when finished, Some(Err(message)) on failure / cancel.
    pub finished: Option<Result<PathBuf, String>>,
}

pub struct Job {
    pub state: Arc<Mutex<Progress>>,
    cancel: Arc<AtomicBool>,
    pub target: PathBuf,
    /// For the window: the folder all items come from, and their number.
    pub from: Option<PathBuf>,
    pub count: usize,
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

/// Counts bytes as they are read (for the progress bar) and stops on cancel.
struct Counting<R> {
    inner: R,
    state: Arc<Mutex<Progress>>,
    cancel: Arc<AtomicBool>,
    pending: u64,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("cancelled"));
        }
        let n = self.inner.read(buf)?;
        self.pending += n as u64;
        if self.pending > 256 * 1024 || n == 0 {
            self.state.lock().unwrap().done_bytes += self.pending;
            self.pending = 0;
        }
        Ok(n)
    }
}

pub fn start(sources: Vec<PathBuf>, target: PathBuf, format: Format, win: bool) -> Job {
    let state = Arc::new(Mutex::new(Progress::default()));
    let cancel = Arc::new(AtomicBool::new(false));
    let (st, cn, tgt) = (state.clone(), cancel.clone(), target.clone());
    let (from, count) = (crate::fsops::common_folder(sources.iter()), sources.len());
    std::thread::spawn(move || {
        let mut skipped = 0;
        let items = collect(&sources, win, &mut skipped);
        {
            let mut s = st.lock().unwrap();
            s.total_bytes = items.iter().map(|i| i.size).sum();
            s.files_total = items.iter().filter(|i| !i.is_dir).count() as u64;
            s.skipped = skipped;
        }
        let res = match format {
            Format::Zip => write_zip(&items, &tgt, win, &st, &cn),
            Format::SevenZ => write_7z(&items, &tgt, &st, &cn),
        };
        let res = match res {
            Ok(()) => Ok(tgt.clone()),
            Err(e) => {
                let _ = std::fs::remove_file(&tgt);
                Err(if cn.load(Ordering::Relaxed) { String::new() } else { e.to_string() })
            }
        };
        st.lock().unwrap().finished = Some(res);
    });
    Job { state, cancel, target, from, count, started: std::time::Instant::now() }
}

fn zip_time(p: &Path) -> zip::DateTime {
    use chrono::{Datelike, Timelike};
    let t: chrono::DateTime<chrono::Local> = std::fs::metadata(p)
        .and_then(|m| m.modified())
        .map(|t| t.into())
        .unwrap_or_else(|_| chrono::Local::now());
    zip::DateTime::from_date_and_time(
        t.year().clamp(1980, 2107) as u16,
        t.month() as u8,
        t.day() as u8,
        t.hour() as u8,
        t.minute() as u8,
        t.second().min(58) as u8,
    )
    .unwrap_or_default()
}

/// Files that are already compressed: packing them again costs a lot of time
/// and saves (almost) nothing, so they are stored as they are.
pub fn already_compressed(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "avif" | "mp3" | "m4a" | "aac" | "ogg" | "opus" | "flac"
            | "mp4" | "m4v" | "mov" | "mkv" | "avi" | "webm" | "zip" | "7z" | "rar" | "gz" | "tgz" | "bz2" | "xz" | "zst"
            | "lz4" | "dmg" | "pkg" | "jar" | "apk" | "ipa" | "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "pages"
            | "numbers" | "key" | "epub" | "woff" | "woff2"
    )
}

fn zip_options(it: &Item, win: bool) -> zip::write::SimpleFileOptions {
    use zip::write::SimpleFileOptions;
    let store = already_compressed(&it.name) || it.size < 128;
    let mut opts = SimpleFileOptions::default()
        .compression_method(if store { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated })
        .last_modified_time(zip_time(&it.path))
        .large_file(it.size >= 0xFFFF_0000);
    if !store {
        // Level 5: nearly the size of the default with clearly more speed.
        opts = opts.compression_level(Some(5));
    }
    if !win {
        if let Ok(m) = std::fs::metadata(&it.path) {
            use std::os::unix::fs::PermissionsExt;
            opts = opts.unix_permissions(m.permissions().mode() & 0o7777);
        }
    }
    opts
}

/// ZIP on all processor cores: compressible files are split into balanced groups,
/// each core packs its group into a part file, and the parts are joined (a raw
/// copy of the already-compressed data). Files that are stored as they are
/// (photos, videos, archives) go straight into the final archive – so big media
/// folders are never copied twice.
fn write_zip(items: &[Item], target: &Path, win: bool, st: &Arc<Mutex<Progress>>, cn: &Arc<AtomicBool>) -> io::Result<()> {
    let stored = |it: &Item| already_compressed(&it.name) || it.size < 128;
    let files: Vec<&Item> = items.iter().filter(|i| !i.is_dir && !stored(i)).collect();
    let direct: Vec<&Item> = items.iter().filter(|i| !i.is_dir && stored(i)).collect();
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 16);
    let workers = cores.min(files.len()).max(if files.is_empty() { 0 } else { 1 });
    // Balanced groups: biggest files first, always to the group with the least bytes.
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(files[i].size));
    let mut groups: Vec<(u64, Vec<usize>)> = vec![(0, vec![]); workers];
    for i in order {
        let g = groups.iter_mut().min_by_key(|g| g.0).unwrap();
        g.0 += files[i].size;
        g.1.push(i);
    }
    let dir = target.parent().unwrap_or(Path::new("."));
    let stem = target.file_name().unwrap_or_default().to_string_lossy().to_string();
    let parts: Vec<PathBuf> = (0..workers).map(|i| dir.join(format!(".{stem}.part{i}"))).collect();

    let copy_into = |w: &mut zip::ZipWriter<io::BufWriter<File>>, it: &Item| -> io::Result<()> {
        if cn.load(Ordering::Relaxed) {
            return Err(io::Error::other("cancelled"));
        }
        st.lock().unwrap().current = crate::mac::nfc(&it.name);
        w.start_file(it.name.clone(), zip_options(it, win)).map_err(io::Error::other)?;
        let f = File::open(&it.path)?;
        let mut r = Counting { inner: io::BufReader::with_capacity(1 << 20, f), state: st.clone(), cancel: cn.clone(), pending: 0 };
        io::copy(&mut r, w)?;
        st.lock().unwrap().files_done += 1;
        Ok(())
    };

    let result: io::Result<()> = std::thread::scope(|scope| {
        let mut handles = vec![];
        for (gi, (_, idx)) in groups.iter().enumerate() {
            let part = parts[gi].clone();
            let files = &files;
            let copy_into = &copy_into;
            handles.push(scope.spawn(move || -> io::Result<()> {
                let mut w = zip::ZipWriter::new(io::BufWriter::with_capacity(1 << 20, File::create(&part)?));
                for &i in idx {
                    copy_into(&mut w, files[i])?;
                }
                w.finish().map_err(io::Error::other)?;
                Ok(())
            }));
        }
        for h in handles {
            h.join().map_err(|_| io::Error::other("worker failed"))??;
        }
        Ok(())
    });
    let finish = || -> io::Result<()> {
        result?;
        let mut w = zip::ZipWriter::new(io::BufWriter::with_capacity(1 << 20, File::create(target)?));
        for it in items.iter().filter(|i| i.is_dir) {
            w.add_directory(format!("{}/", it.name), zip_options(it, win)).map_err(io::Error::other)?;
        }
        if !parts.is_empty() {
            st.lock().unwrap().phase = "Teile werden zusammengefügt …";
        }
        for part in &parts {
            if cn.load(Ordering::Relaxed) {
                return Err(io::Error::other("cancelled"));
            }
            let a = zip::ZipArchive::new(io::BufReader::new(File::open(part)?)).map_err(io::Error::other)?;
            w.merge_archive(a).map_err(io::Error::other)?;
            let _ = std::fs::remove_file(part);
        }
        st.lock().unwrap().phase = "";
        for it in &direct {
            copy_into(&mut w, it)?;
        }
        st.lock().unwrap().phase = "Archiv wird abgeschlossen …";
        w.finish().map_err(io::Error::other)?;
        Ok(())
    };
    let r = finish();
    for part in &parts {
        let _ = std::fs::remove_file(part);
    }
    r
}

/// Finds an installed 7-Zip command-line program (uses all cores, much faster).
fn seven_zip_tool() -> Option<PathBuf> {
    let dirs = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/snap/bin"];
    for name in ["7zz", "7z", "7za"] {
        for d in dirs {
            let p = Path::new(d).join(name);
            if p.is_file() {
                return Some(p);
            }
        }
        if let Ok(path) = std::env::var("PATH") {
            for d in path.split(':') {
                let p = Path::new(d).join(name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn write_7z(items: &[Item], target: &Path, st: &Arc<Mutex<Progress>>, cn: &Arc<AtomicBool>) -> io::Result<()> {
    // Fast path: the installed 7-Zip program, fed exactly our (already filtered) file list.
    if let Some(tool) = seven_zip_tool() {
        if let Some(r) = write_7z_tool(&tool, items, target, st, cn) {
            return r;
        }
    }
    use sevenz_rust::lzma::LZMA2Options;
    use sevenz_rust::{MethodOptions, SevenZArchiveEntry, SevenZMethod, SevenZMethodConfiguration, SevenZWriter};
    let mut w = SevenZWriter::create(target).map_err(io::Error::other)?;
    // Preset 3: much faster than the default with a similar result.
    w.set_content_methods(vec![SevenZMethodConfiguration::new(SevenZMethod::LZMA2)
        .with_options(MethodOptions::LZMA2(LZMA2Options::with_preset(3)))]);
    for it in items {
        if cn.load(Ordering::Relaxed) {
            return Err(io::Error::other("cancelled"));
        }
        st.lock().unwrap().current = crate::mac::nfc(&it.name);
        let entry = SevenZArchiveEntry::from_path(&it.path, it.name.clone());
        if it.is_dir {
            w.push_archive_entry::<File>(entry, None).map_err(io::Error::other)?;
        } else {
            let f = File::open(&it.path)?;
            let r = Counting { inner: io::BufReader::with_capacity(1 << 20, f), state: st.clone(), cancel: cn.clone(), pending: 0 };
            w.push_archive_entry(entry, Some(r)).map_err(io::Error::other)?;
            st.lock().unwrap().files_done += 1;
        }
    }
    w.finish()?;
    Ok(())
}

/// Runs 7-Zip on our filtered list. Returns None when a name had to be changed
/// for Windows (7-Zip can't rename while packing) – then the built-in packer is used.
fn write_7z_tool(tool: &Path, items: &[Item], target: &Path, st: &Arc<Mutex<Progress>>, cn: &Arc<AtomicBool>) -> Option<io::Result<()>> {
    use std::io::BufRead;
    // All sources share one parent folder; names in the archive are relative to it.
    let base = items.first().map(|i| {
        let depth = i.name.split('/').count();
        let mut b = i.path.clone();
        for _ in 0..depth {
            b.pop();
        }
        b
    })?;
    // Names that had to be changed for Windows: packed under the real name,
    // renamed inside the archive afterwards ("7z rn").
    let mut renames: Vec<(String, String)> = vec![];
    for it in items.iter().filter(|i| !i.is_dir) {
        let orig = it.path.strip_prefix(&base).ok()?.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect::<Vec<_>>().join("/");
        if orig != it.name {
            renames.push((orig, it.name.clone()));
        }
    }
    let orig_name = |it: &Item| -> String {
        it.path.strip_prefix(&base).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect::<Vec<_>>().join("/")).unwrap_or_else(|_| it.name.clone())
    };
    let files: Vec<&Item> = items.iter().filter(|i| !i.is_dir).collect();
    let total: u64 = files.iter().map(|i| i.size).sum();
    // Windows names without rewriting the archive afterwards: pack from a hidden
    // staging folder of hard links that already carry the new names (instant,
    // no data is copied). Only if that's impossible (other drive) fall back to
    // renaming inside the archive.
    let mut stage: Option<PathBuf> = None;
    let mut workdir = base.clone();
    if !renames.is_empty() {
        let dir = base.join(format!(".challenger-stage-{}", std::process::id()));
        let ok = (|| -> io::Result<()> {
            for it in &files {
                let dst = dir.join(&it.name);
                if let Some(par) = dst.parent() {
                    std::fs::create_dir_all(par)?;
                }
                std::fs::hard_link(&it.path, &dst)?;
            }
            Ok(())
        })();
        match ok {
            Ok(()) => {
                workdir = dir.clone();
                renames.clear();
            }
            Err(_) => {
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
        stage = Some(dir);
    }
    let staged = renames.is_empty() && stage.as_ref().map(|d| d.is_dir()).unwrap_or(false);
    let cleanup = |stage: &Option<PathBuf>| {
        if let Some(d) = stage {
            // Only removes the hard links; the original files stay untouched.
            let _ = std::fs::remove_dir_all(d);
        }
    };
    // Two passes, so everything compressible is really packed (LZMA2, level 5 =
    // 7-Zip's "Normal") while photos, videos and archives – which can't get
    // smaller – are stored as they are. Pass 2 appends to the archive; 7-Zip then
    // only copies the (small) packed data of pass 1, nothing is packed twice.
    let name_of = |i: &Item| if staged { i.name.clone() } else { orig_name(i) };
    let packable: Vec<&Item> = files.iter().copied().filter(|i| !already_compressed(&i.name)).collect();
    let as_is: Vec<&Item> = files.iter().copied().filter(|i| already_compressed(&i.name)).collect();
    let mut passes: Vec<(&str, Vec<&Item>)> = vec![];
    if !packable.is_empty() {
        passes.push(("-mx=5", packable));
    }
    if !as_is.is_empty() {
        passes.push(("-mx=0", as_is));
    }
    let list = target.with_extension("7z-list.txt");
    let errors = Arc::new(Mutex::new(String::new()));
    let mut offset = 0u64;
    let mut files_offset = 0u64;
    let pass_count = passes.len();
    let mut status: io::Result<std::process::ExitStatus> = Err(io::Error::other("7-Zip"));
    for (pi, (level, group)) in passes.iter().enumerate() {
        let last = pi + 1 == pass_count;
        let names: Vec<String> = group.iter().map(|i| name_of(i)).collect();
        let pass_total: u64 = group.iter().map(|i| i.size).sum();
        let pass_files = group.len() as u64;
        if std::fs::write(&list, names.join("\n")).is_err() {
            cleanup(&stage);
            return None;
        }
        let child = std::process::Command::new(tool)
            .arg("a")
            .arg("-t7z")
            .arg(level)
            // No ARM64/x86 executable filters: older 7-Zip (Windows < 23, p7zip on
            // others) and many other unpackers can't open archives that use them.
            .arg("-mf=off")
            .arg("-mmt=on")
            .arg("-bsp1")
            .arg("-bso0")
            .arg("-bse1")
            .arg("-scsUTF-8")
            .arg("-spd")
            .arg(target)
            .arg(format!("@{}", list.display()))
            .current_dir(&workdir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(_) => {
                let _ = std::fs::remove_file(&list);
                cleanup(&stage);
                return None;
            }
        };
        // Read 7-Zip's progress (" 42% 17 + name", separated by backspaces) on its own thread,
        // so the main loop below can react to "Abbrechen" immediately.
        if let Some(out) = child.stdout.take() {
            let (st, errors) = (st.clone(), errors.clone());
            std::thread::spawn(move || {
                let mut reader = io::BufReader::new(out);
                let mut buf = vec![];
                loop {
                    buf.clear();
                    match reader.read_until(b'%', &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let txt = String::from_utf8_lossy(&buf).replace('\u{8}', "\n");
                            for line in txt.lines() {
                                let l = line.trim();
                                if let Some(name) = l.split_once("+ ").map(|x| x.1) {
                                    st.lock().unwrap().current = crate::mac::nfc(name.trim());
                                } else if l.contains("ERROR") || l.contains("WARNING") {
                                    errors.lock().unwrap().push_str(&format!("{l}\n"));
                                }
                            }
                            let digits: String = txt.trim_end_matches('%').chars().rev().take_while(|c| c.is_ascii_digit()).collect();
                            if let Ok(pct) = digits.chars().rev().collect::<String>().parse::<u64>() {
                                let mut s = st.lock().unwrap();
                                let pct = pct.min(100);
                                if pct >= 100 && last {
                                    s.phase = "Archiv wird abgeschlossen …";
                                }
                                s.done_bytes = s.done_bytes.max(offset + pass_total * pct / 100);
                                s.files_done = s.files_done.max(files_offset + pass_files * pct / 100);
                            }
                        }
                    }
                }
            });
        }
        // Wait, but check every 100 ms for "Abbrechen" and show how much was written.
        status = loop {
            if cn.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&list);
                cleanup(&stage);
                return Some(Err(io::Error::other("cancelled")));
            }
            match child.try_wait() {
                Ok(Some(s)) => break Ok(s),
                Ok(None) => {
                    let written = std::fs::metadata(target).map(|m| m.len()).or_else(|_| {
                        // 7-Zip writes to a temporary file next to the target first.
                        std::fs::read_dir(target.parent().unwrap_or(Path::new(".")))
                            .map(|rd| {
                                let stem = target.file_name().unwrap_or_default().to_string_lossy().to_string();
                                rd.flatten()
                                    .filter(|e| e.file_name().to_string_lossy().starts_with(&stem))
                                    .filter_map(|e| e.metadata().ok())
                                    .map(|m| m.len())
                                    .max()
                                    .unwrap_or(0)
                            })
                    });
                    st.lock().unwrap().written = written.unwrap_or(0);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(e) => break Err(e),
            }
        };
        if !matches!(&status, Ok(s) if s.success() || s.code() == Some(1)) {
            break;
        }
        offset += pass_total;
        files_offset += pass_files;
    }
    if pass_count == 0 {
        // Only empty folders: nothing for 7-Zip to do with a file list.
        let _ = std::fs::remove_file(&list);
        cleanup(&stage);
        return None;
    }
    let _ = std::fs::remove_file(&list);
    cleanup(&stage);
    let ok = matches!(&status, Ok(s) if s.success() || s.code() == Some(1));
    if ok && !renames.is_empty() {
        st.lock().unwrap().phase = "Namen werden für Windows angepasst …";
        // Full old path → full new path per file; -spd: names are literal (no wildcards).
        for chunk in renames.chunks(200) {
            let mut cmd = std::process::Command::new(tool);
            cmd.arg("rn").arg("-spd").arg("-bso0").arg("-bsp0").arg(target);
            for (o, n) in chunk {
                cmd.arg(o).arg(n);
            }
            if !cmd.stdin(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false) {
                return Some(Err(io::Error::other("7-Zip: Umbenennen im Archiv fehlgeschlagen")));
            }
        }
    }
    Some(match status {
        Ok(s) if s.success() => Ok(()),
        // Exit code 1 = finished with warnings (e.g. a file could not be read).
        Ok(s) if s.code() == Some(1) => Ok(()),
        Ok(_) => {
            let msg = errors.lock().unwrap().trim().to_string();
            Err(io::Error::other(if msg.is_empty() { "7-Zip".to_string() } else { msg }))
        }
        Err(e) => Err(e),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(job: &Job) -> Progress {
        loop {
            let p = job.snapshot();
            if p.finished.is_some() {
                return p;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn windows_mode_leaves_out_mac_files() {
        let root = std::env::temp_dir().join(format!("challenger-zip-test-{}", std::process::id()));
        let src = root.join("Projekt");
        std::fs::create_dir_all(src.join("Unterordner/.Spotlight-V100")).unwrap();
        std::fs::write(src.join("Bericht.txt"), "Hallo Welt".repeat(100)).unwrap();
        std::fs::write(src.join(".DS_Store"), "x").unwrap();
        std::fs::write(src.join("._Bericht.txt"), "x").unwrap();
        std::fs::write(src.join("Notiz: wichtig?.txt"), "y").unwrap();
        std::fs::write(src.join("Unterordner/Bild.png"), [1u8; 5000]).unwrap();
        std::fs::write(src.join("Unterordner/.Spotlight-V100/store.db"), "z").unwrap();

        let target = root.join("Projekt.zip");
        let p = wait(&start(vec![src.clone()], target.clone(), Format::Zip, true));
        assert!(matches!(p.finished, Some(Ok(_))));
        if std::env::var("KEEP_ARCHIVES").is_ok() {
            let _ = std::fs::copy(&target, "/tmp/challenger-check.zip");
        }
        let mut a = zip::ZipArchive::new(File::open(&target).unwrap()).unwrap();
        let names: Vec<String> = (0..a.len()).map(|i| a.by_index(i).unwrap().name().to_string()).collect();
        assert!(names.contains(&"Projekt/Bericht.txt".to_string()), "{names:?}");
        assert!(names.contains(&"Projekt/Notiz_ wichtig_.txt".to_string()), "{names:?}");
        assert!(names.contains(&"Projekt/Unterordner/Bild.png".to_string()), "{names:?}");
        assert!(!names.iter().any(|n| n.contains(".DS_Store") || n.contains("._") || n.contains("Spotlight")), "{names:?}");

        let target7 = root.join("Projekt.7z");
        let p = wait(&start(vec![src.clone()], target7.clone(), Format::SevenZ, true));
        assert!(matches!(p.finished, Some(Ok(_))), "{:?}", p.finished);
        assert!(std::fs::metadata(&target7).unwrap().len() > 0);
        if std::env::var("KEEP").is_err() { let _ = std::fs::remove_dir_all(&root); }
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    /// BENCH_DIR=/some/folder cargo test bench_ -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_zip() {
        let Ok(dir) = std::env::var("BENCH_DIR") else { return };
        for (fmt, name) in [(Format::Zip, "bench.zip"), (Format::SevenZ, "bench.7z")] {
            if std::env::var("BENCH_ONLY_ZIP").is_ok() && fmt == Format::SevenZ { continue; }
            let target = std::env::temp_dir().join(name);
            let t0 = std::time::Instant::now();
            let job = start(vec![PathBuf::from(&dir)], target.clone(), fmt, true);
            let p = loop {
                let p = job.snapshot();
                if p.finished.is_some() { break p; }
                std::thread::sleep(std::time::Duration::from_millis(20));
            };
            let out = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
            eprintln!("BENCH {:?}: {} bytes in -> {} bytes out, {:.2}s ({:?})", fmt, p.total_bytes, out, t0.elapsed().as_secs_f64(), p.finished.map(|r| r.is_ok()));
            let _ = std::fs::remove_file(&target);
        }
    }
}

#[cfg(test)]
mod tests7 {
    use super::*;

    #[test]
    fn seven_zip_renames_and_cancels() {
        if seven_zip_tool().is_none() {
            return;
        }
        let root = std::env::temp_dir().join(format!("challenger-7z-test-{}", std::process::id()));
        let src = root.join("Projekt");
        std::fs::create_dir_all(src.join("Ordner: A")).unwrap();
        std::fs::write(src.join("Notiz?.txt"), "y".repeat(1000)).unwrap();
        std::fs::write(src.join("Ordner: A/x*.txt"), "z".repeat(1000)).unwrap();
        std::fs::write(src.join(".DS_Store"), "x").unwrap();
        std::fs::write(src.join("Foto.jpg"), vec![7u8; 4000]).unwrap();
        let target = root.join("Projekt.7z");
        let job = start(vec![src.clone()], target.clone(), Format::SevenZ, true);
        let p = loop {
            let p = job.snapshot();
            if p.finished.is_some() {
                break p;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert!(matches!(p.finished, Some(Ok(_))), "{:?}", p.finished);
        let head = std::fs::read(&target).unwrap();
        assert_eq!(&head[..6], b"7z\xBC\xAF\x27\x1C", "not a real 7z file");
        if std::env::var("KEEP_ARCHIVES").is_ok() {
            let _ = std::fs::copy(&target, "/tmp/challenger-check.7z");
        }
        assert!(!root.join("Projekt").join(".challenger-stage").exists());
        let out = std::process::Command::new(seven_zip_tool().unwrap()).arg("l").arg("-slt").arg(&target).output().unwrap();
        let listing = String::from_utf8_lossy(&out.stdout);
        assert!(listing.contains("Path = Projekt/Notiz_.txt"), "{listing}");
        assert!(listing.contains("Path = Projekt/Ordner_ A/x_.txt"), "{listing}");
        assert!(!listing.contains(".DS_Store"), "{listing}");
        // Text is really packed, the photo is stored as it is.
        assert!(listing.contains("Method = LZMA2"), "{listing}");
        assert!(listing.contains("Method = Copy"), "{listing}");
        assert!(listing.contains("Path = Projekt/Foto.jpg"), "{listing}");

        // Cancel: a big random file, cancelled right away, must stop within a second.
        let big = root.join("Gross");
        std::fs::create_dir_all(&big).unwrap();
        let mut data = vec![0u8; 64 << 20];
        let mut x: u64 = 88172645463325252;
        for b in data.iter_mut() {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *b = x as u8;
        }
        for i in 0..6 {
            std::fs::write(big.join(format!("daten{i}.bin")), &data).unwrap();
        }
        let job = start(vec![big], root.join("Gross.7z"), Format::SevenZ, true);
        std::thread::sleep(std::time::Duration::from_millis(500));
        job.cancel();
        let t0 = std::time::Instant::now();
        loop {
            if job.snapshot().finished.is_some() {
                break;
            }
            assert!(t0.elapsed().as_secs_f32() < 2.0, "cancel too slow");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
