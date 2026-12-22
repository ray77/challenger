//! Disk images read with fstool (https://github.com/KarpelesLab/fstool): ext4,
//! NTFS, exFAT, FAT, HFS+, APFS, ISO 9660, UDF, SquashFS … in raw, qcow2,
//! VMDK, VHDX, DMG, sparse or LUKS containers. Shown as drives in Challenger
//! only, read-only; image files with a filesystem in `WRITABLE` can be opened
//! to write too (`probe_writable`).
//!
//! This file (and `device.rs`, which hands fstool a drive) is the only place
//! that uses fstool, and only its general entry points, so a new fstool
//! version rarely needs a change here:
//! - `block::open_image_read_only_with_password` / `block::open_image` open the container
//!   (`MemoryBackend` holds the small images `c64.rs` reads),
//! - `inspect::detect_partition_table` + `part::slice_partition` pick a partition,
//! - `inspect::summary` and `inspect::AnyFs` (`open` / `open_writable`) find the
//!   filesystem: `list`, `getattr`, `read_symlink`, `open_body_reader`, `statfs`,
//!   and to write `mkdir`, `add_file`, `remove`, `set_attrs`, `flush`,
//! - `fs::verify::verify_volume` checks a volume after writing.
//!
//! An image is opened once (`Disk`, an encrypted one is unlocked once) and
//! shared by its drives and copy jobs, each reading at its own position.
//! fstool's filesystems are not `Send`: each opened volume lives on its own
//! thread (`ImageBackend`); a writable volume has exactly one, shared by all
//! its users (two writers would destroy it). Every call into fstool runs
//! under `catch_unwind`, so a damaged image gives an error instead of taking
//! Challenger down. Writing: each fstool step is written out at once
//! (`step`), a failed one is dropped by reading the filesystem again, and
//! small volumes are checked after every change (`Writer`).

use super::backend::{changed_since, Backend, Error, Progress, RemoteEntry, Result};
use super::c64;
use crate::i18n::{t, tf};
use fstool::block::{BlockDevice, MemoryBackend};
use fstool::fs::{EntryKind, FileAttrs};
use fstool::inspect::AnyFs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

/// File name extensions offered "In Challenger einbinden".
pub const EXTENSIONS: &[&str] = &[
    "img", "iso", "dmg", "sparseimage", "qcow2", "qcow", "vmdk", "vhdx", "vhd", "dsk", "adf", "hdf", "ext2", "ext3",
    "ext4", "squashfs", "sqsh", "sfs", "cramfs", "udf", "raw", "luks", "hfs", "hfv", "fat", "vfat", "exfat", "ntfs",
    "xfs", "btrfs", "erofs", "f2fs", "apfs", "cdr",
];

/// Filesystems Challenger writes to (fstool's names); the rest stay read-only.
pub const WRITABLE: &[&str] = &["affs", "fat12", "fat16", "fat32", "ntfs", "ext2", "ext3", "ext4"];

pub fn writable_kind(kind: &str) -> bool {
    WRITABLE.contains(&kind) || c64::writable_kind(kind)
}

/// Volumes up to this size are checked after every write (`Writer::check`).
const CHECKED_SIZE: u64 = 1 << 30;

/// Images macOS mounts itself: a double-click keeps doing that.
const MAC_MOUNTS: &[&str] = &["dmg", "iso", "sparseimage", "cdr"];

fn ext_of(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty()).then(|| ext.to_ascii_lowercase())
}

/// The file name looks like a disk image Challenger can try to open.
pub fn is_image_name(name: &str) -> bool {
    ext_of(name).is_some_and(|e| EXTENSIONS.contains(&e.as_str())) || is_commodore(name)
}

/// An image of a Commodore disk or tape: `c64.rs` reads it, not fstool.
fn is_commodore(name: &str) -> bool {
    ext_of(name).is_some_and(|e| c64::EXTENSIONS.contains(&e.as_str()))
}

/// An Amiga floppy image. Without an AmigaDOS filesystem (game disks with
/// their own track format) no other app reads it either, so Challenger
/// explains that instead of handing it on.
pub fn amiga_floppy(name: &str) -> bool {
    ext_of(name).as_deref() == Some("adf")
}

/// A double-click opens it in Challenger (images macOS cannot mount).
pub fn opens_in_challenger(name: &str) -> bool {
    is_image_name(name) && !ext_of(name).is_some_and(|e| MAC_MOUNTS.contains(&e.as_str()))
}

/// Where the bytes come from.
#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    /// An image file.
    File(PathBuf),
    /// A partition or disk macOS did not mount (`device.rs`): "disk4s2".
    Device { node: String, name: String },
}

impl Origin {
    /// File name or drive name (for the drive's name).
    pub fn name(&self) -> String {
        match self {
            Origin::File(p) => p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string()),
            Origin::Device { name, .. } => name.clone(),
        }
    }

    /// The image file, or the device node ("/dev/disk4s2").
    pub fn path(&self) -> PathBuf {
        match self {
            Origin::File(p) => p.clone(),
            Origin::Device { node, .. } => PathBuf::from(format!("/dev/{node}")),
        }
    }

    pub fn is_file(&self) -> bool {
        matches!(self, Origin::File(_))
    }
}

/// An opened image, shared by all its drives (partitions) and their copy
/// jobs: an encrypted one is unlocked once (LUKS key derivation takes
/// seconds), and the password is not kept. Each user reads through its own
/// `DiskReader`. Closed when the last user is gone.
#[derive(Clone)]
pub struct Disk {
    dev: Arc<Mutex<Box<dyn BlockDevice>>>,
    size: u64,
    block: u32,
    /// Opened to write (`open_writable`).
    writable: bool,
}

impl Disk {
    /// Opens an image file (unlocking it with `password`) or a drive (macOS
    /// may ask for an administrator's password: `device::open`).
    pub fn open(origin: &Origin, password: Option<&str>) -> std::result::Result<Disk, OpenError> {
        let opened = match origin {
            // Not the "maybe compressed" variant: that unpacks a whole
            // .img.xz into memory.
            Origin::File(p) => catch_unwind(AssertUnwindSafe(|| unlocked(|| fstool::block::open_image_read_only_with_password(p, password)))),
            Origin::Device { node, .. } => match super::device::open(node) {
                Ok(dev) => Ok(Ok(Box::new(dev) as Box<dyn BlockDevice>)),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => return Err(OpenError::Canceled),
                Err(e) => return Err(OpenError::Failed(tf("Das Laufwerk konnte nicht geöffnet werden: {}", &[&e]))),
            },
        };
        let dev = match opened {
            Ok(Ok(dev)) => dev,
            Ok(Err(e)) => return Err(open_error(e, password.is_some())),
            Err(_) => return Err(OpenError::Failed(damaged())),
        };
        Ok(Disk { size: dev.total_size(), block: dev.block_size(), writable: false, dev: Arc::new(Mutex::new(dev)) })
    }

    /// Opens an image file to read and write. Encrypted images are not
    /// written (their password is not kept).
    pub fn open_writable(path: &Path) -> std::result::Result<Disk, OpenError> {
        let dev = match catch_unwind(AssertUnwindSafe(|| unlocked(|| fstool::block::open_image(path)))) {
            Ok(Ok(dev)) => dev,
            Ok(Err(e)) => return Err(open_error(e, false)),
            Err(_) => return Err(OpenError::Failed(damaged())),
        };
        Ok(Disk { size: dev.total_size(), block: dev.block_size(), writable: true, dev: Arc::new(Mutex::new(dev)) })
    }

    /// A small image as a whole, in memory (`c64.rs`).
    fn load(path: &Path) -> std::result::Result<Disk, OpenError> {
        let failed = |e: std::io::Error| OpenError::Failed(tf("Lesefehler: {}", &[&e]));
        let mut bytes = vec![];
        std::fs::File::open(path).map_err(failed)?.take(c64::MAX_SIZE).read_to_end(&mut bytes).map_err(failed)?;
        let dev = MemoryBackend::from_bytes(bytes);
        Ok(Disk { size: dev.total_size(), block: dev.block_size(), writable: false, dev: Arc::new(Mutex::new(Box::new(dev))) })
    }

    /// All its bytes.
    pub fn bytes(&self) -> std::result::Result<Vec<u8>, OpenError> {
        let mut bytes = vec![];
        self.reader().read_to_end(&mut bytes).map_err(|e| OpenError::Failed(tf("Lesefehler: {}", &[&e])))?;
        Ok(bytes)
    }

    fn reader(&self) -> DiskReader {
        DiskReader { disk: self.clone(), pos: 0 }
    }

    /// A panic while another user held the lock leaves the device as it was
    /// (reads keep no state that a later read relies on).
    fn lock(&self) -> MutexGuard<'_, Box<dyn BlockDevice>> {
        self.dev.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl PartialEq for Disk {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.dev, &other.dev)
    }
}

impl std::fmt::Debug for Disk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Disk({} bytes)", self.size)
    }
}

/// One user's view of a `Disk`, with its own position. Writes only to a
/// `Disk` opened to write.
struct DiskReader {
    disk: Disk,
    pos: u64,
}

fn denied() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::PermissionDenied, "read-only")
}

impl Read for DiskReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = (buf.len() as u64).min(self.disk.size.saturating_sub(self.pos)) as usize;
        if n == 0 {
            return Ok(0);
        }
        self.disk.lock().read_at(self.pos, &mut buf[..n]).map_err(std::io::Error::other)?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Write for DiskReader {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if !self.disk.writable {
            return Err(denied());
        }
        let n = (buf.len() as u64).min(self.disk.size.saturating_sub(self.pos)) as usize;
        if n == 0 && !buf.is_empty() {
            return Err(std::io::Error::from(std::io::ErrorKind::WriteZero));
        }
        self.disk.lock().write_at(self.pos, &buf[..n]).map_err(std::io::Error::other)?;
        self.pos += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.disk.writable {
            self.disk.lock().sync().map_err(std::io::Error::other)?;
        }
        Ok(())
    }
}

impl Seek for DiskReader {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(d) => self.disk.size.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        self.pos = pos.ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        Ok(self.pos)
    }
}

impl BlockDevice for DiskReader {
    fn block_size(&self) -> u32 {
        self.disk.block
    }

    fn total_size(&self) -> u64 {
        self.disk.size
    }

    fn sync(&mut self) -> fstool::Result<()> {
        if self.disk.writable {
            self.disk.lock().sync()
        } else {
            Ok(())
        }
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> fstool::Result<()> {
        self.disk.lock().read_at(offset, buf)
    }

    fn write_at(&mut self, offset: u64, buf: &[u8]) -> fstool::Result<()> {
        if !self.disk.writable {
            return Err(fstool::Error::Io(denied()));
        }
        self.disk.lock().write_at(offset, buf)
    }

    fn zero_range(&mut self, offset: u64, len: u64) -> fstool::Result<()> {
        if !self.disk.writable {
            return Err(fstool::Error::Io(denied()));
        }
        self.disk.lock().zero_range(offset, len)
    }
}

/// One volume of an image to open: the whole image or a partition.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageSpec {
    pub origin: Origin,
    /// Zero-based partition, `None` = the image has no partition table.
    pub partition: Option<usize>,
    pub disk: Disk,
    shared: SharedFs,
}

impl ImageSpec {
    pub fn new(origin: Origin, partition: Option<usize>, disk: Disk) -> Self {
        ImageSpec { origin, partition, disk, shared: SharedFs::default() }
    }

    pub fn writable(&self) -> bool {
        self.disk.writable
    }
}

/// The one filesystem thread of a writable volume: browsing and every copy
/// job send to it.
#[derive(Clone, Default)]
struct SharedFs(Arc<Mutex<Option<mpsc::Sender<Req>>>>);

impl PartialEq for SharedFs {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for SharedFs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SharedFs")
    }
}

/// A volume found in an image.
#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub partition: Option<usize>,
    /// "ext4", "ntfs", "fat32", "iso9660" … (fstool's name).
    pub kind: String,
    /// Partition name from the table (GPT), if any.
    pub label: Option<String>,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OpenError {
    /// Encrypted (LUKS, encrypted qcow2): ask for the password.
    NeedPassword,
    WrongPassword,
    /// The administrator password question was cancelled (drives).
    Canceled,
    /// The image opened, but no partition or the whole image holds a
    /// filesystem fstool reads.
    NoFilesystem,
    /// Already translated.
    Failed(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::NeedPassword => write!(f, "{}", t("Das Image ist verschlüsselt.")),
            OpenError::WrongPassword => write!(f, "{}", t("Das Passwort ist falsch.")),
            OpenError::Canceled => write!(f, "{}", t("Abgebrochen.")),
            OpenError::NoFilesystem => write!(f, "{}", t("Kein lesbares Dateisystem gefunden.")),
            OpenError::Failed(e) => write!(f, "{e}"),
        }
    }
}

fn describe(e: &fstool::Error) -> String {
    match e {
        fstool::Error::Io(io) => tf("Lesefehler: {}", &[io]),
        fstool::Error::Unsupported(m) => tf("Wird nicht unterstützt: {}", &[m]),
        fstool::Error::InvalidImage(m) => tf("Das Image ist beschädigt: {}", &[m]),
        fstool::Error::NoSpace { .. } => t("Auf dem Laufwerk ist nicht genug Platz.").to_string(),
        other => {
            let text = other.to_string();
            // "affs: no free blocks on volume", "ext: filesystem has no free data blocks" …
            if ["no free blocks", "no free data blocks", "no space left", "no free cluster"].iter().any(|m| text.contains(m)) {
                t("Auf dem Laufwerk ist nicht genug Platz.").to_string()
            } else {
                text
            }
        }
    }
}

/// fstool locks image files (`flock`: readers share, a writer is alone).
/// The thread of a volume just closed may still hold its lock for a moment:
/// opening waits up to 3 s for it.
fn unlocked<T>(open: impl Fn() -> fstool::Result<T>) -> fstool::Result<T> {
    let mut waited = 0;
    loop {
        match open() {
            Err(e) if locked(&e) && waited < 60 => {
                std::thread::sleep(Duration::from_millis(50));
                waited += 1;
            }
            r => return r,
        }
    }
}

fn locked(e: &fstool::Error) -> bool {
    matches!(e, fstool::Error::Io(io) if io.kind() == std::io::ErrorKind::WouldBlock)
}

fn open_error(e: fstool::Error, had_password: bool) -> OpenError {
    if locked(&e) {
        return OpenError::Failed(t("Das Image ist gerade in einem anderen Programm geöffnet (oder in Challenger zum Schreiben).").to_string());
    }
    // fstool asks for one with "… open it with a passphrase" and refuses a
    // wrong one with "no keyslot accepted the passphrase".
    if e.to_string().contains("passphrase") {
        return if had_password { OpenError::WrongPassword } else { OpenError::NeedPassword };
    }
    OpenError::Failed(describe(&e))
}

fn damaged() -> String {
    t("Das Image ist beschädigt oder wird nicht unterstützt.").to_string()
}

fn unknown_fs() -> OpenError {
    OpenError::NoFilesystem
}

/// Opens an image and finds its volumes: one per readable partition, or the
/// whole image.
pub fn probe(origin: &Origin, password: Option<&str>) -> std::result::Result<(Disk, Vec<Volume>), OpenError> {
    if let Origin::File(path) = origin {
        if is_commodore(&origin.name()) {
            let disk = Disk::load(path)?;
            let volume = c64::volume(&disk.bytes()?)?;
            return Ok((disk, vec![volume]));
        }
    }
    let disk = Disk::open(origin, password)?;
    let vols = catch_unwind(AssertUnwindSafe(|| volumes(&disk))).unwrap_or_else(|_| Err(OpenError::Failed(damaged())))?;
    Ok((disk, vols))
}

/// Where the copies of an image made before writing to it are kept: one
/// folder per image under ~/Library/Caches/Challenger/image-backups, with a
/// note of the image's path.
pub fn backup_dir(image: &Path) -> PathBuf {
    backup_dir_in(&backups_base(), image)
}

/// `~/Library/Caches/Challenger/image-backups` (`CHALLENGER_BACKUP_DIR` in tests).
pub fn backups_base() -> PathBuf {
    match std::env::var_os("CHALLENGER_BACKUP_DIR") {
        Some(d) => PathBuf::from(d),
        None => dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("Challenger").join("image-backups"),
    }
}

fn backup_dir_in(base: &Path, image: &Path) -> PathBuf {
    // FNV-1a: the same folder for the same image in every Challenger version
    // (std's hasher may change between Rust releases).
    use std::os::unix::ffi::OsStrExt;
    let hash = image.as_os_str().as_bytes().iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3));
    let stem = image.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let short: String = stem.chars().filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-').take(40).collect();
    base.join(format!("{} {:016x}", short.trim(), hash))
}

/// Backups kept per image.
pub const BACKUPS: usize = 5;

/// Copies the image before it is written to ("2026-12-13 20.45.10.123 Name.adf";
/// on APFS a clone, which costs no space until the image changes) and keeps
/// the newest `BACKUPS`. Returns the copy.
pub fn backup(image: &Path) -> std::io::Result<PathBuf> {
    backup_into(&backup_dir(image), image)
}

fn backup_into(dir: &Path, image: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("Image.txt"), format!("{}\n", image.display()))?;
    let name = image.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    // Names sort by age: "2026-12-13 20.45.10.123 Name.adf", "… .123-02 Name.adf".
    let stamp = chrono::Local::now().format("%Y-%m-%d %H.%M.%S%.3f");
    let mut copy = dir.join(format!("{stamp} {name}"));
    let mut k = 2;
    while copy.exists() {
        copy = dir.join(format!("{stamp}-{k:02} {name}"));
        k += 1;
    }
    std::fs::copy(image, &copy)?;
    let mut old: Vec<PathBuf> = std::fs::read_dir(dir)?.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.file_name().is_some_and(|n| n != "Image.txt")).collect();
    old.sort();
    let excess = old.len().saturating_sub(BACKUPS);
    for p in &old[..excess] {
        let _ = std::fs::remove_file(p);
    }
    Ok(copy)
}

/// `probe` for writing: an image file without encryption.
pub fn probe_writable(path: &Path) -> std::result::Result<(Disk, Vec<Volume>), OpenError> {
    if path.file_name().is_some_and(|n| is_commodore(&n.to_string_lossy())) {
        let disk = Disk::load(path)?;
        let volume = c64::volume(&disk.bytes()?)?;
        if !c64::writable_kind(&volume.kind) {
            return Err(OpenError::Failed(tf("{} kann Challenger nur lesen.", &[&volume.kind])));
        }
        // `c64.rs` writes the file itself; may it?
        std::fs::OpenOptions::new().write(true).open(path).map_err(|e| OpenError::Failed(e.to_string()))?;
        return Ok((Disk { writable: true, ..disk }, vec![volume]));
    }
    let disk = Disk::open_writable(path)?;
    let vols = catch_unwind(AssertUnwindSafe(|| volumes(&disk))).unwrap_or_else(|_| Err(OpenError::Failed(damaged())))?;
    Ok((disk, vols))
}

fn volumes(disk: &Disk) -> std::result::Result<Vec<Volume>, OpenError> {
    let mut dev = disk.reader();
    let total = disk.size;
    let table = fstool::inspect::detect_partition_table(&mut dev).map_err(|e| OpenError::Failed(describe(&e)))?;
    let mut vols = vec![];
    if let Some(table) = &table {
        let labels: Vec<Option<String>> = table.partitions().iter().map(|p| p.name.clone().filter(|n| !n.trim().is_empty())).collect();
        for (i, label) in labels.into_iter().enumerate() {
            let found = catch_unwind(AssertUnwindSafe(|| -> fstool::Result<(String, u64)> {
                let mut slice = fstool::part::slice_partition(table.as_table(), &mut dev, i)?;
                let size = slice.total_size();
                Ok((fstool::inspect::summary(&mut slice)?.kind.to_string(), size))
            }));
            if let Ok(Ok((kind, size))) = found {
                vols.push(Volume { partition: Some(i), kind, label, size });
            }
        }
    }
    // No table, or none of its partitions readable (an ISO with a hybrid MBR):
    // the image itself may be the filesystem.
    if vols.is_empty() {
        match fstool::inspect::summary(&mut dev) {
            Ok(s) => vols.push(Volume { partition: None, kind: s.kind.to_string(), label: None, size: total }),
            Err(fstool::Error::Io(e)) => return Err(OpenError::Failed(tf("Lesefehler: {}", &[&e]))),
            Err(_) => return Err(unknown_fs()),
        }
    }
    Ok(vols)
}

// ---------------------------------------------------------------------------
// An opened volume, on its own thread.

const CHUNK: usize = 1 << 20;

enum Req {
    List(String, mpsc::Sender<Result<Vec<RemoteEntry>>>),
    /// Streams the file in chunks; an empty chunk ends it. Dropping the
    /// receiver stops the reading.
    Read(String, mpsc::SyncSender<Result<Vec<u8>>>),
    Ping(mpsc::Sender<()>),
    /// Bytes in all and free.
    Space(mpsc::Sender<Option<(u64, u64)>>),
    Write(Op, mpsc::Sender<Result<()>>),
}

/// A change to a writable volume.
enum Op {
    Mkdir(String),
    /// Stores the file on the Mac (a temporary copy) at the path.
    Put(String, PathBuf),
    /// A file or an empty folder.
    Remove(String),
    Rename(String, String),
    /// Other bytes for a file where it is: what it holds, what it is to hold (AFFS).
    Patch(String, Vec<u8>, Vec<u8>),
}

/// A volume of an image, read through Challenger's server machinery
/// (`Backend`): listing, opening and copying out work like on a server,
/// and on a writable volume creating, copying in, renaming and deleting.
pub struct ImageBackend {
    tx: mpsc::Sender<Req>,
    /// Bytes in all and free, when opened.
    space: Option<(u64, u64)>,
    writable: bool,
}

impl ImageBackend {
    /// Opens the volume (on a new thread) and waits until it is readable. A
    /// writable volume has one thread for all its users: the first opens it,
    /// the others join it.
    pub fn open(spec: &ImageSpec) -> std::result::Result<Self, OpenError> {
        if !spec.writable() {
            return Self::start(spec);
        }
        let mut shared = spec.shared.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = shared.as_ref() {
            let (stx, srx) = mpsc::channel();
            return match tx.send(Req::Space(stx)).ok().and_then(|()| srx.recv().ok()) {
                Some(space) => Ok(ImageBackend { tx: tx.clone(), space, writable: true }),
                // The thread ended (a panic, or the check after writing
                // failed): the volume stays closed until it is mounted again.
                None => Err(OpenError::Failed(gone_text())),
            };
        }
        let b = Self::start(spec)?;
        *shared = Some(b.tx.clone());
        Ok(b)
    }

    fn start(spec: &ImageSpec) -> std::result::Result<Self, OpenError> {
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        // Not the shared sender: the thread would keep itself alive.
        let spec = ImageSpec { shared: SharedFs::default(), ..spec.clone() };
        std::thread::Builder::new()
            .name("image".into())
            .spawn(move || {
                let ready = ready_tx.clone();
                if catch_unwind(AssertUnwindSafe(|| serve(&spec, rx, &ready))).is_err() {
                    let _ = ready_tx.send(Err(OpenError::Failed(damaged())));
                }
            })
            .map_err(|e| OpenError::Failed(e.to_string()))?;
        match ready_rx.recv() {
            Ok(Ok((space, writable))) => Ok(ImageBackend { tx, space, writable }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(OpenError::Failed(damaged())),
        }
    }

    fn send(&self, req: Req) -> Result<()> {
        self.tx.send(req).map_err(|_| gone())
    }

    fn write(&mut self, op: Op) -> Result<()> {
        if !self.writable {
            return Err(read_only());
        }
        let (tx, rx) = mpsc::channel();
        self.send(Req::Write(op, tx))?;
        rx.recv().map_err(|_| gone())?
    }
}

fn gone_text() -> String {
    t("Das Laufwerk ist nicht mehr lesbar (das Image ist beschädigt oder wird nicht unterstützt).").to_string()
}

fn gone() -> Error {
    Error::Other(gone_text())
}

fn read_only() -> Error {
    Error::Other(t("Das Laufwerk kann nur gelesen werden.").to_string())
}

/// Bytes in all and free, and whether the volume is written to.
type Ready = mpsc::Sender<std::result::Result<(Option<(u64, u64)>, bool), OpenError>>;

fn serve(spec: &ImageSpec, rx: mpsc::Receiver<Req>, ready: &Ready) {
    let mut disk = spec.disk.reader();
    let writable = spec.writable();
    let Some(i) = spec.partition else { return run(&mut disk, rx, ready, writable) };
    let table = match fstool::inspect::detect_partition_table(&mut disk) {
        Ok(Some(t)) => t,
        Ok(None) => {
            let _ = ready.send(Err(unknown_fs()));
            return;
        }
        Err(e) => {
            let _ = ready.send(Err(OpenError::Failed(describe(&e))));
            return;
        }
    };
    match fstool::part::slice_partition(table.as_table(), &mut disk, i) {
        Ok(mut slice) => run(&mut slice, rx, ready, writable),
        Err(e) => {
            let _ = ready.send(Err(OpenError::Failed(describe(&e))));
        }
    }
}

/// Bytes in all and free; `None` when the filesystem does not say (NTFS).
fn space_of(fs: &mut AnyFs, dev: &mut dyn BlockDevice) -> Option<(u64, u64)> {
    match fs.statfs(dev) {
        Ok(s) if s.blocks > 0 => Some((s.total_bytes(), s.blocks_avail.saturating_mul(s.block_size as u64))),
        _ if fs.kind_string() == "affs" => affs_space(dev).map(|(free, _)| (dev.total_size(), free)),
        _ => None,
    }
}

/// Free bytes fstool can use, and its allocation unit; `None` = unknown.
fn room(fs: &mut AnyFs, dev: &mut dyn BlockDevice) -> Option<(u64, u64)> {
    match fs.statfs(dev) {
        Ok(s) if s.blocks > 0 => Some((s.blocks_free.saturating_mul(s.block_size as u64), (s.block_size as u64).max(1))),
        _ if fs.kind_string() == "affs" => affs_space(dev),
        _ => None,
    }
}

/// Free bytes on an AFFS volume and its block size, counted in its bitmap
/// (fstool 0.6.1 has no `statfs` for AFFS; drop this when it has). The root
/// block sits in the middle and lists the bitmap pages (more in extension
/// blocks on big volumes); each page holds 127 words, a set bit is a free
/// block, counted from block 2.
fn affs_space(dev: &mut dyn BlockDevice) -> Option<(u64, u64)> {
    const BS: u64 = 512;
    let n = dev.total_size() / BS;
    if n < 4 {
        return None;
    }
    let mut buf = [0u8; BS as usize];
    let long = |b: &[u8; BS as usize], i: usize| u32::from_be_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]);
    dev.read_at(n.div_ceil(2) * BS, &mut buf).ok()?;
    // T_HEADER, ST_ROOT
    if long(&buf, 0) != 2 || long(&buf, 127) != 1 {
        return None;
    }
    let mut pages: Vec<u32> = (79..104).map(|i| long(&buf, i)).collect();
    let mut ext = long(&buf, 104);
    let mut hops = 0;
    while ext != 0 && (ext as u64) < n && hops < 64 {
        dev.read_at(ext as u64 * BS, &mut buf).ok()?;
        pages.extend((0..127).map(|i| long(&buf, i)));
        ext = long(&buf, 127);
        hops += 1;
    }
    let (mut free, mut block) = (0u64, 2u64);
    for page in pages.into_iter().filter(|p| *p != 0 && (*p as u64) < n) {
        dev.read_at(page as u64 * BS, &mut buf).ok()?;
        for i in 1..128 {
            let word = long(&buf, i);
            for bit in 0..32 {
                if block >= n {
                    return Some((free * BS, BS));
                }
                free += (word >> bit & 1) as u64;
                block += 1;
            }
        }
    }
    Some((free * BS, BS))
}

fn run(dev: &mut dyn BlockDevice, rx: mpsc::Receiver<Req>, ready: &Ready, writable: bool) {
    let opened = if writable { AnyFs::open_writable(dev) } else { AnyFs::open(dev) };
    let mut fs = match opened {
        Ok(fs) => fs,
        Err(fstool::Error::Io(e)) => {
            let _ = ready.send(Err(OpenError::Failed(tf("Lesefehler: {}", &[&e]))));
            return;
        }
        Err(_) => {
            let _ = ready.send(Err(unknown_fs()));
            return;
        }
    };
    // On an image opened to write, a volume of another kind is only read.
    let writable = writable && writable_kind(fs.kind_string());
    let mut writer = Writer { writable, checked: writable && dev.total_size() <= CHECKED_SIZE, baseline: None };
    if writer.checked {
        writer.baseline = verify_errors(dev).ok().flatten();
    }
    let _ = ready.send(Ok((space_of(&mut fs, dev), writable)));
    for req in rx {
        // A panic drops the request's reply channel (the caller gets an
        // error) and ends the thread: the filesystem state is unknown now.
        match catch_unwind(AssertUnwindSafe(|| handle(&mut fs, dev, req, &mut writer))) {
            Ok(true) => {}
            Ok(false) | Err(_) => return,
        }
    }
}

/// Handles one request; false ends the thread (a failed check after writing).
fn handle(fs: &mut AnyFs, dev: &mut dyn BlockDevice, req: Req, writer: &mut Writer) -> bool {
    match req {
        Req::List(dir, reply) => {
            let _ = reply.send(list(fs, dev, &dir));
        }
        Req::Read(path, out) => {
            if let Err(e) = read(fs, dev, &path, &out) {
                let _ = out.send(Err(e));
            }
        }
        Req::Ping(reply) => {
            let _ = reply.send(());
        }
        Req::Space(reply) => {
            let _ = reply.send(space_of(fs, dev));
        }
        Req::Write(_, reply) if !writer.writable => {
            let _ = reply.send(Err(read_only()));
        }
        Req::Write(op, reply) => {
            let Some(_writing) = Writing::start() else {
                let _ = reply.send(Err(Error::Cancelled));
                return true;
            };
            let dir = op.dir();
            let mut torn = false;
            let done = apply(fs, dev, op, &mut torn);
            // A step fstool could not finish may have left its state in
            // memory half done (AFFS: blocks taken for a file that did not
            // fit). The image holds every finished step: read it again.
            if torn {
                match catch_unwind(AssertUnwindSafe(|| AnyFs::open_writable(dev))) {
                    Ok(Ok(fresh)) => *fs = fresh,
                    _ => {
                        let _ = reply.send(Err(Error::Other(damaged_text())));
                        return false;
                    }
                }
            }
            if let Some(problem) = writer.check(dev, &dir) {
                let _ = reply.send(Err(Error::Other(problem)));
                return false;
            }
            let _ = reply.send(done);
        }
    }
    true
}

static WRITING: AtomicUsize = AtomicUsize::new(0);
static CLOSING: AtomicBool = AtomicBool::new(false);

/// A change being written (`finish_writes` waits for it).
pub(super) struct Writing;

impl Writing {
    /// `None` once Challenger quits. Counted before the check, so
    /// `finish_writes` either waits for this change or it does not start.
    pub(super) fn start() -> Option<Writing> {
        WRITING.fetch_add(1, Ordering::SeqCst);
        if CLOSING.load(Ordering::SeqCst) {
            WRITING.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(Writing)
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        WRITING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Challenger quits: no change starts any more, and the one being written
/// is finished (at most `max`), so no image is left half written.
pub fn finish_writes(max: Duration) {
    CLOSING.store(true, Ordering::SeqCst);
    let start = std::time::Instant::now();
    while WRITING.load(Ordering::SeqCst) > 0 && start.elapsed() < max {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Checks a writable volume after each change (small volumes only: a check
/// reads all of its metadata).
struct Writer {
    writable: bool,
    checked: bool,
    /// Errors fstool's check found when the volume was opened (an image may
    /// come with some): only new ones count. `None` = no check for this
    /// filesystem (AFFS, NTFS): it is opened afresh and the folder read instead.
    baseline: Option<usize>,
}

/// The errors `verify_volume` finds; `None` when it has no check for the filesystem.
fn verify_errors(dev: &mut dyn BlockDevice) -> std::result::Result<Option<usize>, ()> {
    let opts = fstool::fs::verify::VerifyOpts::default();
    match catch_unwind(AssertUnwindSafe(|| fstool::fs::verify::verify_volume(dev, &opts))) {
        Ok(Ok(report)) => Ok(Some(report.errors().count())),
        Ok(Err(fstool::Error::Unsupported(_))) => Ok(None),
        _ => Err(()),
    }
}

impl Writer {
    /// A description of the damage, if the volume is not sound after a change.
    fn check(&self, dev: &mut dyn BlockDevice, dir: &str) -> Option<String> {
        if !self.checked {
            return None;
        }
        let bad = || Some(damaged_text());
        match (self.baseline, verify_errors(dev)) {
            (Some(before), Ok(Some(now))) if now > before => bad(),
            (Some(_), Ok(Some(_))) => None,
            (_, Err(())) => bad(),
            // No check for this filesystem: it must still open and list the folder.
            _ => match catch_unwind(AssertUnwindSafe(|| AnyFs::open(dev).and_then(|mut f| f.list(dev, dir)))) {
                Ok(Ok(_)) => None,
                _ => bad(),
            },
        }
    }
}

impl Op {
    /// The folder the change happens in.
    fn dir(&self) -> String {
        match self {
            Op::Mkdir(p) | Op::Put(p, _) | Op::Remove(p) | Op::Rename(_, p) | Op::Patch(p, ..) => parent(p).to_string(),
        }
    }
}

fn exists(fs: &mut AnyFs, dev: &mut dyn BlockDevice, path: &str) -> Option<EntryKind> {
    attrs(fs, dev, path).map(|a| a.kind)
}

fn damaged_text() -> String {
    t("Nach dem Schreiben ist das Dateisystem im Image fehlerhaft. Challenger schreibt nicht weiter hinein; die Sicherungskopie liegt unter „Sicherungskopien anzeigen“.").to_string()
}

/// One change through fstool, written to the image at once, so the image is
/// whole after every step. A step that fails sets `torn`: what fstool holds
/// in memory is not written then (`handle` reads the filesystem again).
fn step(fs: &mut AnyFs, dev: &mut dyn BlockDevice, torn: &mut bool, change: impl FnOnce(&mut AnyFs, &mut dyn BlockDevice) -> fstool::Result<()>) -> Result<()> {
    match change(fs, dev).and_then(|()| fs.flush(dev)) {
        Ok(()) => Ok(()),
        Err(e) => {
            *torn = true;
            Err(fs_err(e))
        }
    }
}

/// Whether `bytes` in `entries` files and folders fit, with room for the
/// filesystem's own blocks (AFFS: 24 bytes per 512-byte block, a header per
/// file); `freed` = what the change frees first. Unknown space: let fstool try.
fn fits(fs: &mut AnyFs, dev: &mut dyn BlockDevice, bytes: u64, entries: u64, freed: u64) -> bool {
    let Some((free, bs)) = room(fs, dev) else { return true };
    bytes + bytes / 16 + (entries + 4) * bs <= free.saturating_add(freed)
}

fn no_space() -> Error {
    Error::Other(t("Auf dem Laufwerk ist nicht genug Platz.").to_string())
}

/// Bytes and entries below `path` (itself included).
fn tree_size(fs: &mut AnyFs, dev: &mut dyn BlockDevice, path: &str) -> (u64, u64) {
    match attrs(fs, dev, path) {
        Some(a) if a.kind == EntryKind::Dir => {
            let names: Vec<String> = fs.list(dev, path).map(|v| v.into_iter().map(|e| e.name).filter(|n| !n.is_empty() && n != "." && n != "..").collect()).unwrap_or_default();
            names.iter().fold((0, 1), |(b, n), name| {
                let (cb, cn) = tree_size(fs, dev, &super::join(path, name));
                (b + cb, n + cn)
            })
        }
        Some(a) => (a.size, 1),
        None => (0, 0),
    }
}

fn apply(fs: &mut AnyFs, dev: &mut dyn BlockDevice, op: Op, torn: &mut bool) -> Result<()> {
    match op {
        Op::Mkdir(p) => match exists(fs, dev, &p) {
            Some(EntryKind::Dir) => Ok(()),
            Some(_) => Err(taken(&p)),
            None => step(fs, dev, torn, |fs, dev| fs.mkdir(dev, &p)),
        },
        Op::Put(p, file) => {
            let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
            let old = match exists(fs, dev, &p) {
                Some(EntryKind::Dir) => return Err(taken(&p)),
                Some(_) => attrs(fs, dev, &p).map_or(0, |a| a.size),
                None => 0,
            };
            // Checked before the old file goes: a file that does not fit
            // leaves the old one in place.
            if !fits(fs, dev, size, 1, old) {
                return Err(no_space());
            }
            if exists(fs, dev, &p).is_some() {
                step(fs, dev, torn, |fs, dev| fs.remove(dev, &p))?;
            }
            step(fs, dev, torn, |fs, dev| fs.add_file(dev, &p, &file))
        }
        Op::Remove(p) => {
            if normalize(&p) == "/" {
                return Err(Error::Other(tf("\"{}\" wird nicht gelöscht.", &[&p])));
            }
            step(fs, dev, torn, |fs, dev| fs.remove(dev, &p))
        }
        Op::Rename(from, to) => {
            let (from, to) = (normalize(&from), normalize(&to));
            if from == "/" || to == from || to.starts_with(&format!("{from}/")) {
                return Err(Error::Other(t("Ein Ordner kann nicht in sich selbst verschoben werden.").to_string()));
            }
            if exists(fs, dev, &to).is_some() {
                return Err(taken(&to));
            }
            // fstool renames in no filesystem Challenger writes: copy, then
            // delete, so the copy needs room first.
            let (bytes, entries) = tree_size(fs, dev, &from);
            if !fits(fs, dev, bytes, entries, 0) {
                return Err(no_space());
            }
            copy_tree(fs, dev, &from, &to, torn)?;
            remove_tree(fs, dev, &from, torn)
        }
        Op::Patch(p, old, new) => patch(fs, dev, &p, &old, &new),
    }
}

/// Puts `new` into the blocks of an AmigaDOS file; its header (date, comment, protection) and
/// every other block stay as they are. fstool can only delete a file and add it again. Nothing is
/// written unless the blocks found here hold exactly what fstool reads.
fn patch(fs: &mut AnyFs, dev: &mut dyn BlockDevice, path: &str, old: &[u8], new: &[u8]) -> Result<()> {
    let content = |fs: &mut AnyFs, dev: &mut dyn BlockDevice| -> Result<Vec<u8>> {
        let mut now = vec![];
        let mut body = fs.open_body_reader(dev, path).map_err(fs_err)?;
        body.read_to_end(&mut now).map_err(|e| Error::Other(tf("Lesefehler: {}", &[&e])))?;
        Ok(now)
    };
    if fs.kind_string() != "affs" {
        return Err(read_only());
    }
    if old.len() != new.len() || content(fs, dev)? != old {
        return Err(changed_since(path));
    }
    let refused = || Error::Other(tf("\"{}\" kann Challenger nicht Byte für Byte ändern.", &[&super::file_name(path)]));
    let blocks = affs_file(dev, path).ok_or_else(refused)?;
    if !blocks.iter().flat_map(|b| b.data()).eq(old) {
        return Err(refused());
    }
    let mut at = 0;
    let mut changed = vec![];
    for b in blocks {
        let part = &new[at..at + b.len];
        at += b.len;
        if b.data() != part {
            changed.push((b.with(part), b));
        }
    }
    let failed = |e: &dyn std::fmt::Display| Error::Other(tf("Das Image konnte nicht geschrieben werden: {}", &[e]));
    let mut written = changed.iter().try_for_each(|(new, _)| new.write(dev)).and_then(|()| dev.sync()).map_err(|e| failed(&describe(&e)));
    if written.is_ok() && content(fs, dev)? != new {
        written = Err(Error::Other(damaged()));
    }
    // As it was before.
    written.inspect_err(|_| {
        for (_, old) in &changed {
            let _ = old.write(dev);
        }
        let _ = dev.sync();
    })
}

const AFFS_BLOCK: usize = 512;

/// A block of an AmigaDOS volume with bytes of a file.
struct AffsBlock {
    number: u64,
    bytes: [u8; AFFS_BLOCK],
    /// The file's bytes in it. The old filesystem has a header before them, with a checksum.
    from: usize,
    len: usize,
}

impl AffsBlock {
    fn read(dev: &mut dyn BlockDevice, number: u64) -> Option<AffsBlock> {
        let mut bytes = [0u8; AFFS_BLOCK];
        if number == 0 || number >= dev.total_size() / AFFS_BLOCK as u64 {
            return None;
        }
        dev.read_at(number * AFFS_BLOCK as u64, &mut bytes).ok()?;
        Some(AffsBlock { number, bytes, from: 0, len: 0 })
    }

    fn long(&self, i: usize) -> u32 {
        u32::from_be_bytes([self.bytes[i * 4], self.bytes[i * 4 + 1], self.bytes[i * 4 + 2], self.bytes[i * 4 + 3]])
    }

    fn data(&self) -> &[u8] {
        &self.bytes[self.from..self.from + self.len]
    }

    fn with(&self, data: &[u8]) -> AffsBlock {
        let mut b = AffsBlock { bytes: self.bytes, ..*self };
        b.bytes[self.from..self.from + self.len].copy_from_slice(data);
        if self.from != 0 {
            // The longs of the block add up to 0.
            b.bytes[20..24].fill(0);
            let sum = (0..AFFS_BLOCK / 4).fold(0u32, |a, i| a.wrapping_add(b.long(i)));
            b.bytes[20..24].copy_from_slice(&sum.wrapping_neg().to_be_bytes());
        }
        b
    }

    fn write(&self, dev: &mut dyn BlockDevice) -> fstool::Result<()> {
        dev.write_at(self.number * AFFS_BLOCK as u64, &self.bytes)
    }
}

/// The blocks with the bytes of the AmigaDOS file `path`, in order; `None`: there is none, or it
/// is laid out in a way not known here.
fn affs_file(dev: &mut dyn BlockDevice, path: &str) -> Option<Vec<AffsBlock>> {
    const FILE: u32 = -3i32 as u32;
    let blocks = dev.total_size() / AFFS_BLOCK as u64;
    let mut boot = [0u8; 4];
    dev.read_at(0, &mut boot).ok()?;
    // "DOS" and the kind: odd ones are the fast filesystem, whose blocks hold nothing but data.
    let fast = boot.strip_prefix(b"DOS")?[0] & 1 == 1;
    let mut at = AffsBlock::read(dev, blocks.div_ceil(2))?;
    for name in path.split('/').filter(|n| !n.is_empty()) {
        // Root (1) or a folder (2): 72 chains of what is in it.
        if !matches!(at.long(127), 1 | 2) {
            return None;
        }
        let mut found = None;
        let mut hops = 0;
        'chains: for i in 6..78 {
            let mut next = at.long(i);
            while next != 0 {
                hops += 1;
                if hops > blocks {
                    return None;
                }
                let entry = AffsBlock::read(dev, next as u64)?;
                let len = entry.bytes[432] as usize;
                let same = entry.bytes.get(433..433 + len)?.iter().map(|b| *b as char).eq(name.chars());
                if same {
                    found = Some(entry);
                    break 'chains;
                }
                next = entry.long(124);
            }
        }
        at = found?;
    }
    if at.long(127) != FILE {
        return None;
    }
    let mut left = at.long(81) as usize;
    let mut out: Vec<AffsBlock> = vec![];
    // The header lists the first 72 data blocks (backwards), extension blocks the others.
    let mut hops = 0;
    loop {
        for i in (6..78).rev() {
            if left == 0 {
                return Some(out);
            }
            let mut b = AffsBlock::read(dev, at.long(i) as u64)?;
            (b.from, b.len) = if fast { (0, left.min(AFFS_BLOCK)) } else { (24, b.long(3) as usize) };
            if b.len == 0 || b.len > left || b.from + b.len > AFFS_BLOCK || (!fast && b.long(0) != 8) {
                return None;
            }
            left -= b.len;
            out.push(b);
        }
        hops += 1;
        if left == 0 {
            return Some(out);
        }
        if hops > blocks {
            return None;
        }
        at = AffsBlock::read(dev, at.long(126) as u64)?;
    }
}

fn taken(path: &str) -> Error {
    Error::Other(tf("\"{}\" gibt es dort schon.", &[&super::file_name(path)]))
}

/// Temporary copies of files being written (`upload`, renaming).
fn spool_dir() -> PathBuf {
    std::env::temp_dir().join("challenger-image-write")
}

fn spool_file() -> std::io::Result<PathBuf> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = spool_dir();
    std::fs::create_dir_all(&dir)?;
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(dir.join(format!("{}-{n}", std::process::id())))
}

/// Removes the temporary copy when done.
struct Spooled(PathBuf);

impl Drop for Spooled {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn copy_tree(fs: &mut AnyFs, dev: &mut dyn BlockDevice, from: &str, to: &str, torn: &mut bool) -> Result<()> {
    let a = fs.getattr(dev, Path::new(from)).map_err(fs_err)?;
    match a.kind {
        EntryKind::Dir => {
            step(fs, dev, torn, |fs, dev| fs.mkdir(dev, to))?;
            let names: Vec<String> = fs.list(dev, from).map_err(fs_err)?.into_iter().map(|e| e.name).filter(|n| !n.is_empty() && n != "." && n != "..").collect();
            for n in names {
                copy_tree(fs, dev, &super::join(from, &n), &super::join(to, &n), torn)?;
            }
        }
        EntryKind::Regular => {
            let tmp = Spooled(spool_file().map_err(|e| Error::Other(e.to_string()))?);
            {
                let mut out = std::fs::File::create(&tmp.0).map_err(|e| Error::Other(e.to_string()))?;
                let mut body = fs.open_body_reader(dev, from).map_err(fs_err)?;
                std::io::copy(&mut body, &mut out).map_err(|e| Error::Other(tf("Lesefehler: {}", &[&e])))?;
            }
            step(fs, dev, torn, |fs, dev| fs.add_file(dev, to, &tmp.0))?;
        }
        _ => return Err(Error::Other(tf("\"{}\" kann hier nicht umbenannt werden.", &[&super::file_name(from)]))),
    }
    // Owner, permissions and date as before (a filesystem without them ignores this).
    let keep = fstool::fs::SetAttrs { mode: Some(a.mode), uid: Some(a.uid), gid: Some(a.gid), mtime: (a.mtime != 0).then_some(a.mtime), ..Default::default() };
    // Not every filesystem keeps them: a refusal is no failure.
    let _ = fs.set_attrs(dev, Path::new(to), keep);
    if fs.flush(dev).is_err() {
        *torn = true;
    }
    Ok(())
}

fn remove_tree(fs: &mut AnyFs, dev: &mut dyn BlockDevice, path: &str, torn: &mut bool) -> Result<()> {
    if exists(fs, dev, path) == Some(EntryKind::Dir) {
        let names: Vec<String> = fs.list(dev, path).map_err(fs_err)?.into_iter().map(|e| e.name).filter(|n| !n.is_empty() && n != "." && n != "..").collect();
        for n in names {
            remove_tree(fs, dev, &super::join(path, &n), torn)?;
        }
    }
    step(fs, dev, torn, |fs, dev| fs.remove(dev, path))
}

fn fs_err(e: fstool::Error) -> Error {
    Error::Other(describe(&e))
}

fn attrs(fs: &mut AnyFs, dev: &mut dyn BlockDevice, path: &str) -> Option<FileAttrs> {
    fs.getattr(dev, Path::new(path)).ok()
}

/// "/a/./b/../c" → "/a/c" (never above "/").
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = vec![];
    for c in path.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    format!("/{}", parts.join("/"))
}

fn parent(path: &str) -> &str {
    match path.trim_end_matches('/').rfind('/') {
        Some(0) | None => "/",
        Some(i) => &path[..i],
    }
}

/// `path` with every link in it followed (absolute links count from the
/// image's root, like when the image is the root of a system).
fn resolve(fs: &mut AnyFs, dev: &mut dyn BlockDevice, path: &str) -> Option<String> {
    let mut todo: Vec<String> = normalize(path).split('/').filter(|c| !c.is_empty()).map(String::from).rev().collect();
    let mut cur = String::from("/");
    let mut hops = 0;
    while let Some(c) = todo.pop() {
        let next = if c == ".." { parent(&cur).to_string() } else { super::join(&cur, &c) };
        if c != ".." && attrs(fs, dev, &next)?.kind == EntryKind::Symlink {
            hops += 1;
            if hops > 32 {
                return None;
            }
            let target = fs.read_symlink(dev, &next).ok()?;
            if target.starts_with('/') {
                cur = String::from("/");
            }
            todo.extend(target.split('/').filter(|c| !c.is_empty() && *c != ".").map(String::from).rev());
            continue;
        }
        cur = next;
    }
    Some(cur)
}

fn list(fs: &mut AnyFs, dev: &mut dyn BlockDevice, dir: &str) -> Result<Vec<RemoteEntry>> {
    let (dir, entries) = match fs.list(dev, dir) {
        Ok(e) => (dir.to_string(), e),
        // A link to a folder somewhere in the path.
        Err(e) => match resolve(fs, dev, dir) {
            Some(r) if r != dir => {
                let e = fs.list(dev, &r).map_err(fs_err)?;
                (r, e)
            }
            _ => return Err(fs_err(e)),
        },
    };
    let mut out = Vec::with_capacity(entries.len());
    // Dates come from getattr; a filesystem without them gives 0 (and its
    // getattr lists the folder each time): stop asking when the first 8
    // entries had none.
    let (mut dated, mut undated) = (false, 0);
    for e in entries {
        if e.name == "." || e.name == ".." || e.name.is_empty() {
            continue;
        }
        let path = super::join(&dir, &e.name);
        let mut is_dir = e.kind == EntryKind::Dir;
        let is_link = e.kind == EntryKind::Symlink;
        let mut size = e.size;
        let mut modified = None;
        if dated || undated < 8 {
            match attrs(fs, dev, &path) {
                Some(a) if a.mtime != 0 => {
                    dated = true;
                    modified = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(a.mtime as u64));
                    if size == 0 && a.kind == EntryKind::Regular {
                        size = a.size;
                    }
                }
                _ => undated += 1,
            }
        }
        if is_link {
            if let Some(a) = resolve(fs, dev, &path).and_then(|r| attrs(fs, dev, &r)) {
                is_dir = a.kind == EntryKind::Dir;
                size = if is_dir { 0 } else { a.size };
            }
        }
        out.push(RemoteEntry { name: e.name, is_dir, is_link, size, modified });
    }
    Ok(out)
}

fn read(fs: &mut AnyFs, dev: &mut dyn BlockDevice, path: &str, out: &mpsc::SyncSender<Result<Vec<u8>>>) -> Result<()> {
    let path = match attrs(fs, dev, path) {
        Some(a) if a.kind == EntryKind::Regular => path.to_string(),
        _ => resolve(fs, dev, path).unwrap_or_else(|| path.to_string()),
    };
    let mut reader = fs.open_body_reader(dev, &path).map_err(fs_err)?;
    loop {
        let mut buf = vec![0u8; CHUNK];
        let mut n = 0;
        while n < CHUNK {
            let k = reader.read(&mut buf[n..]).map_err(|e| Error::Other(tf("Lesefehler: {}", &[&e])))?;
            if k == 0 {
                break;
            }
            n += k;
        }
        buf.truncate(n);
        let last = n < CHUNK;
        // Sending fails when the copy was cancelled: stop reading.
        if n > 0 && out.send(Ok(buf)).is_err() {
            return Ok(());
        }
        if last {
            let _ = out.send(Ok(vec![]));
            return Ok(());
        }
    }
}

impl Backend for ImageBackend {
    fn kind(&self) -> &'static str {
        "Image"
    }

    fn home(&mut self) -> Result<String> {
        Ok("/".into())
    }

    fn list(&mut self, dir: &str) -> Result<Vec<RemoteEntry>> {
        let (tx, rx) = mpsc::channel();
        self.send(Req::List(dir.to_string(), tx))?;
        rx.recv().map_err(|_| gone())?
    }

    fn mkdir(&mut self, path: &str) -> Result<()> {
        self.write(Op::Mkdir(path.to_string()))
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        self.write(Op::Rename(from.to_string(), to.to_string()))
    }

    fn remove_file(&mut self, path: &str) -> Result<()> {
        self.write(Op::Remove(path.to_string()))
    }

    fn remove_dir(&mut self, path: &str) -> Result<()> {
        self.write(Op::Remove(path.to_string()))
    }

    fn download(&mut self, remote: &str, out: &mut dyn std::io::Write, progress: Progress) -> Result<()> {
        let (tx, rx) = mpsc::sync_channel(2);
        self.send(Req::Read(remote.to_string(), tx))?;
        let mut done = 0u64;
        loop {
            match rx.recv() {
                Ok(Ok(chunk)) if chunk.is_empty() => return Ok(()),
                Ok(Ok(chunk)) => {
                    out.write_all(&chunk).map_err(|e| Error::Other(e.to_string()))?;
                    done += chunk.len() as u64;
                    if !progress(done) {
                        return Err(Error::Cancelled);
                    }
                }
                Ok(Err(e)) => return Err(e),
                Err(_) => return Err(gone()),
            }
        }
    }

    /// fstool stores files from a path: the data goes to a temporary file
    /// first, then into the image.
    fn upload(&mut self, input: &mut dyn Read, _size: u64, remote: &str, progress: Progress) -> Result<()> {
        if !self.writable {
            return Err(read_only());
        }
        let tmp = Spooled(spool_file().map_err(|e| Error::Other(e.to_string()))?);
        {
            let mut out = std::fs::File::create(&tmp.0).map_err(|e| Error::Other(e.to_string()))?;
            let mut buf = vec![0u8; CHUNK];
            let mut done = 0u64;
            loop {
                let n = input.read(&mut buf).map_err(|e| Error::Other(tf("Lesefehler: {}", &[&e])))?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n]).map_err(|e| Error::Other(e.to_string()))?;
                done += n as u64;
                if !progress(done) {
                    return Err(Error::Cancelled);
                }
            }
        }
        self.write(Op::Put(remote.to_string(), tmp.0.clone()))
    }

    fn patch(&mut self, path: &str, old: &[u8], new: &[u8]) -> Result<()> {
        self.write(Op::Patch(path.to_string(), old.to_vec(), new.to_vec()))
    }

    fn space(&mut self) -> Option<(u64, u64)> {
        if self.writable {
            let (tx, rx) = mpsc::channel();
            if self.send(Req::Space(tx)).is_ok() {
                if let Ok(s) = rx.recv() {
                    self.space = s;
                }
            }
        }
        self.space
    }

    fn alive(&mut self) -> bool {
        let (tx, rx) = mpsc::channel();
        self.send(Req::Ping(tx)).is_ok() && rx.recv_timeout(Duration::from_secs(5)).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("challenger-image-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// Bytes that differ from block to block (a copy that mixes up chunks fails).
    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| ((i / 7) as u32).wrapping_mul(2654435761).to_le_bytes()[1]).collect()
    }

    /// ext4 image with folders, a 3 MB file (several chunks) and links.
    fn make_ext4(path: &Path, password: Option<&str>) {
        let b = fstool::Image::builder().ext4().max_size(48 << 20).autogrow(false);
        let mut img = match password {
            Some(p) => b.password(p).create(path),
            None => b.create(path),
        }
        .unwrap();
        img.mkdir("/etc").unwrap();
        img.mkdir("/usr").unwrap();
        img.mkdir("/usr/bin").unwrap();
        img.write("/etc/hostname", b"guest\n").unwrap();
        img.write("/usr/bin/tool", pattern(3 * 1024 * 1024 + 123)).unwrap();
        img.close().unwrap();
    }

    fn open(path: &Path, partition: Option<usize>, password: Option<&str>) -> ImageBackend {
        let origin = Origin::File(path.into());
        let disk = Disk::open(&origin, password).unwrap();
        ImageBackend::open(&ImageSpec::new(origin, partition, disk)).unwrap()
    }

    /// The whole image as a drive, if it opens.
    fn try_open(path: &Path) -> Option<ImageBackend> {
        let origin = Origin::File(path.into());
        let disk = Disk::open(&origin, None).ok()?;
        ImageBackend::open(&ImageSpec::new(origin, None, disk)).ok()
    }

    /// The volumes `probe` finds.
    fn vols(path: &Path, password: Option<&str>) -> std::result::Result<Vec<Volume>, OpenError> {
        probe(&Origin::File(path.into()), password).map(|(_, v)| v)
    }

    fn get(b: &mut ImageBackend, path: &str) -> Vec<u8> {
        let mut out = vec![];
        b.download(path, &mut out, &mut |_| true).unwrap();
        out
    }

    fn names(b: &mut ImageBackend, dir: &str) -> Vec<(String, bool, u64)> {
        let mut v: Vec<_> = b.list(dir).unwrap().into_iter().map(|e| (e.name, e.is_dir, e.size)).collect();
        v.sort();
        v
    }

    /// A disk with an MBR: the partitions one after the other from sector 2048.
    fn mbr_disk(parts: &[(u8, &[u8])]) -> Vec<u8> {
        let mut disk = vec![0u8; 2048 * 512];
        for (slot, (ty, bytes)) in parts.iter().enumerate() {
            let start = disk.len() / 512;
            let e = 0x1BE + slot * 16;
            disk[e + 4] = *ty;
            disk[e + 8..e + 12].copy_from_slice(&(start as u32).to_le_bytes());
            disk[e + 12..e + 16].copy_from_slice(&(bytes.len().div_ceil(512) as u32).to_le_bytes());
            disk.extend_from_slice(bytes);
            disk.resize(disk.len().div_ceil(512) * 512, 0);
        }
        disk[510] = 0x55;
        disk[511] = 0xAA;
        disk
    }

    /// Sample images for trying it in the app:
    /// CHALLENGER_MAKE_IMAGES=dir cargo test -- --ignored make_test_images
    /// root.img (ext4 like a Linux system), disk.img (MBR: FAT32 "EFI" + ext4),
    /// secret.img (LUKS, password "challenger-test-only"), disk.adf (empty), broken.img.
    #[test]
    #[ignore]
    fn make_test_images() {
        let Ok(dir) = std::env::var("CHALLENGER_MAKE_IMAGES") else { return };
        let d = PathBuf::from(dir);
        fs::create_dir_all(&d).unwrap();
        let root = d.join("root.img");
        let _ = fs::remove_file(&root);
        make_ext4(&root, None);
        {
            let mut dev = fstool::block::open_image(&root).unwrap();
            let mut fs = fstool::inspect::open(dev.as_mut()).unwrap();
            let meta = fstool::fs::FileMeta { mtime: 1_765_000_000, mode: 0o755, ..Default::default() };
            for dir in ["/home", "/home/pi", "/home/pi/Bilder", "/var", "/var/log"] {
                fs.create_dir(dev.as_mut(), Path::new(dir), meta).unwrap();
            }
            fs.create_symlink(dev.as_mut(), Path::new("/bin"), Path::new("usr/bin"), meta).unwrap();
            fs.flush(dev.as_mut()).unwrap();
        }
        let mut w = fstool::Image::builder().open(&root).unwrap();
        w.write("/home/pi/notizen.txt", b"Hallo aus dem ext4-Image\n").unwrap();
        w.write("/var/log/syslog", pattern(150_000)).unwrap();
        // Two at the top, to open together.
        w.write("/eins.txt", b"eins").unwrap();
        w.write("/zwei.txt", b"zwei").unwrap();
        w.close().unwrap();

        let fat = d.join("efi.tmp");
        let _ = fs::remove_file(&fat);
        let mut w = fstool::Image::builder().fat32().max_size(40 << 20).autogrow(false).create(&fat).unwrap();
        w.mkdir("/EFI").unwrap();
        w.write("/EFI/boot.txt", b"efi").unwrap();
        w.close().unwrap();
        let disk = mbr_disk(&[(0x0C, &fs::read(&fat).unwrap()), (0x83, &fs::read(&root).unwrap())]);
        fs::write(d.join("disk.img"), disk).unwrap();
        fs::remove_file(&fat).unwrap();

        make_adf(&d.join("disk.adf"));
        let secret = d.join("secret.img");
        let _ = fs::remove_file(&secret);
        make_ext4(&secret, Some("challenger-test-only"));
        fs::write(d.join("broken.img"), pattern(1 << 20)).unwrap();
    }

    /// A disk attached as a device without mounting (like a Linux USB disk):
    /// listed by `device::unmounted`, opened, read, detached again.
    /// `cargo test -- --ignored attached_device` (uses hdiutil).
    #[test]
    #[ignore]
    fn attached_device() {
        let d = temp("dev");
        let ext = d.join("ext.img");
        make_ext4(&ext, None);
        let img = d.join("disk.img");
        fs::write(&img, mbr_disk(&[(0x83, &fs::read(&ext).unwrap())])).unwrap();
        let out = std::process::Command::new("hdiutil").args(["attach", "-imagekey", "diskimage-class=CRawDiskImage", "-nomount"]).arg(&img).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let disk = text.split_whitespace().find_map(|w| w.strip_prefix("/dev/")).unwrap().to_string();
        let result = std::panic::catch_unwind(|| {
            let found = super::super::device::unmounted().unwrap();
            let p = found.iter().find(|p| p.node == format!("{disk}s1")).unwrap_or_else(|| panic!("{disk}s1 not in {found:?}"));
            assert_eq!(p.content, "Linux");
            let origin = Origin::Device { node: p.node.clone(), name: p.title() };
            let (disk, v) = probe(&origin, None).unwrap();
            assert_eq!(v[0].kind, "ext4");
            let mut b = ImageBackend::open(&ImageSpec::new(origin, v[0].partition, disk)).unwrap();
            assert_eq!(get(&mut b, "/usr/bin/tool"), pattern(3 * 1024 * 1024 + 123));
        });
        let _ = std::process::Command::new("hdiutil").args(["detach", &disk]).output();
        fs::remove_dir_all(&d).unwrap();
        result.unwrap();
    }

    #[test]
    fn names_and_double_click() {
        assert!(is_image_name("disk.IMG"));
        assert!(is_image_name("root.ext4"));
        assert!(!is_image_name("notes.txt"));
        assert!(!is_image_name(".img"));
        assert!(opens_in_challenger("vm.qcow2"));
        assert!(is_image_name("Spiele.D64") && opens_in_challenger("Spiele.t64"));
        assert!(!opens_in_challenger("Installer.dmg"));
        assert!(!opens_in_challenger("ubuntu.iso"));
    }

    #[test]
    fn paths() {
        assert_eq!(normalize("/a/./b/../c/"), "/a/c");
        assert_eq!(normalize("/../.."), "/");
        assert_eq!(parent("/a/b"), "/a");
        assert_eq!(parent("/a"), "/");
    }

    #[test]
    fn ext4_image() {
        let d = temp("ext4");
        let img = d.join("root.img");
        make_ext4(&img, None);
        let vols = vols(&img, None).unwrap();
        assert_eq!(vols.len(), 1, "{vols:?}");
        assert_eq!((vols[0].partition, vols[0].kind.as_str()), (None, "ext4"));

        let mut b = open(&img, None, None);
        assert!(b.space().is_some_and(|(total, free)| total > 0 && free > 0), "{:?}", b.space());
        let root = names(&mut b, "/");
        assert!(root.contains(&("etc".into(), true, 0)), "{root:?}");
        assert!(!root.iter().any(|(n, ..)| n == "." || n == ".."));
        assert_eq!(names(&mut b, "/etc"), vec![("hostname".into(), false, 6)]);
        assert_eq!(get(&mut b, "/etc/hostname"), b"guest\n");
        assert_eq!(get(&mut b, "/usr/bin/tool"), pattern(3 * 1024 * 1024 + 123));

        // Cancelled after the first chunk: stops, and the volume stays usable.
        let mut out = vec![];
        let r = b.download("/usr/bin/tool", &mut out, &mut |_| false);
        assert_eq!(r, Err(Error::Cancelled));
        assert_eq!(out.len(), CHUNK);
        assert_eq!(get(&mut b, "/etc/hostname"), b"guest\n");
        assert!(b.alive());

        assert!(b.list("/missing").is_err());
        assert!(b.download("/missing", &mut vec![], &mut |_| true).is_err());
        assert_eq!(b.mkdir("/x"), Err(read_only()));
        assert_eq!(b.remove_file("/etc/hostname"), Err(read_only()));
        fs::remove_dir_all(&d).unwrap();
    }

    /// Links (a Linux root: /bin → usr/bin) are followed when listing and reading.
    #[test]
    fn ext4_links() {
        let d = temp("links");
        let img = d.join("root.img");
        make_ext4(&img, None);
        {
            let mut dev = fstool::block::open_image(&img).unwrap();
            let mut fs = fstool::inspect::open(dev.as_mut()).unwrap();
            let meta = fstool::fs::FileMeta::default();
            fs.create_symlink(dev.as_mut(), Path::new("/bin"), Path::new("usr/bin"), meta).unwrap();
            fs.create_symlink(dev.as_mut(), Path::new("/etc/name"), Path::new("/etc/hostname"), meta).unwrap();
            fs.create_symlink(dev.as_mut(), Path::new("/loop"), Path::new("loop"), meta).unwrap();
            fs.create_dir(dev.as_mut(), Path::new("/d"), meta).unwrap();
            fs.create_dir(dev.as_mut(), Path::new("/d/dated"), fstool::fs::FileMeta { mtime: 1_700_000_000, ..meta }).unwrap();
            fs.flush(dev.as_mut()).unwrap();
        }
        let mut b = open(&img, None, None);
        let root = b.list("/").unwrap();
        let bin = root.iter().find(|e| e.name == "bin").unwrap();
        assert!(bin.is_link && bin.is_dir, "{bin:?}");
        let lp = root.iter().find(|e| e.name == "loop").unwrap();
        assert!(lp.is_link && !lp.is_dir);
        assert_eq!(names(&mut b, "/bin"), vec![("tool".into(), false, 3 * 1024 * 1024 + 123)]);
        assert_eq!(get(&mut b, "/bin/tool").len(), 3 * 1024 * 1024 + 123);
        let name = b.list("/etc").unwrap().into_iter().find(|e| e.name == "name").unwrap();
        assert_eq!((name.is_link, name.is_dir, name.size), (true, false, 6));
        assert_eq!(get(&mut b, "/etc/name"), b"guest\n");
        assert!(b.download("/loop", &mut vec![], &mut |_| true).is_err());
        let dated = b.list("/d").unwrap().remove(0);
        assert_eq!(dated.modified, Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn fat_and_exfat_images() {
        let d = temp("fat");
        for (name, b) in [("fat.img", fstool::Image::builder().fat32()), ("exfat.img", fstool::Image::builder().exfat())] {
            let img = d.join(name);
            let mut w = b.max_size(64 << 20).autogrow(false).create(&img).unwrap();
            w.mkdir("/DCIM").unwrap();
            w.write("/DCIM/photo.jpg", pattern(200_000)).unwrap();
            w.close().unwrap();
            let vols = vols(&img, None).unwrap();
            assert_eq!(vols.len(), 1, "{name}: {vols:?}");
            let mut b = open(&img, None, None);
            assert_eq!(names(&mut b, "/DCIM"), vec![("photo.jpg".into(), false, 200_000)], "{name}");
            assert_eq!(get(&mut b, "/DCIM/photo.jpg"), pattern(200_000), "{name}");
        }
        fs::remove_dir_all(&d).unwrap();
    }

    /// An ISO made by macOS (hdiutil makehybrid).
    #[test]
    fn iso_image() {
        let d = temp("iso");
        fs::create_dir_all(d.join("src/docs")).unwrap();
        fs::write(d.join("src/docs/readme.txt"), b"hello iso").unwrap();
        let iso = d.join("cd.iso");
        let st = std::process::Command::new("hdiutil")
            .args(["makehybrid", "-quiet", "-iso", "-joliet", "-default-volume-name", "TESTCD", "-o"])
            .arg(&iso)
            .arg(d.join("src"))
            .status()
            .unwrap();
        assert!(st.success());
        let vols = vols(&iso, None).unwrap();
        assert_eq!(vols[0].kind, "iso9660", "{vols:?}");
        let mut b = open(&iso, vols[0].partition, None);
        let docs = names(&mut b, "/");
        assert!(docs.iter().any(|(n, dir, _)| n.eq_ignore_ascii_case("docs") && *dir), "{docs:?}");
        let dir = docs.iter().find(|(n, ..)| n.eq_ignore_ascii_case("docs")).unwrap().0.clone();
        let file = b.list(&format!("/{dir}")).unwrap().remove(0);
        assert!(file.name.to_ascii_lowercase().starts_with("readme"), "{file:?}");
        assert_eq!(get(&mut b, &format!("/{dir}/{}", file.name)), b"hello iso");
        fs::remove_dir_all(&d).unwrap();
    }

    /// A disk with an MBR and two partitions (FAT32, ext4): one volume each.
    #[test]
    fn partitioned_disk() {
        let d = temp("mbr");
        let fat = d.join("fat.img");
        let mut w = fstool::Image::builder().fat32().max_size(40 << 20).autogrow(false).create(&fat).unwrap();
        w.write("/boot.txt", b"efi").unwrap();
        w.close().unwrap();
        let ext = d.join("ext.img");
        make_ext4(&ext, None);
        let (fat, ext) = (fs::read(&fat).unwrap(), fs::read(&ext).unwrap());

        let img = d.join("disk.img");
        fs::write(&img, mbr_disk(&[(0x0C, &fat), (0x83, &ext)])).unwrap();

        let vols = vols(&img, None).unwrap();
        let kinds: Vec<_> = vols.iter().map(|v| (v.partition, v.kind.as_str())).collect();
        assert_eq!(kinds, vec![(Some(0), "fat32"), (Some(1), "ext4")]);
        assert_eq!(vols[1].size, ext.len() as u64);
        let mut b = open(&img, Some(0), None);
        assert_eq!(get(&mut b, "/boot.txt"), b"efi");
        let mut b = open(&img, Some(1), None);
        assert_eq!(get(&mut b, "/etc/hostname"), b"guest\n");
        fs::remove_dir_all(&d).unwrap();
    }

    /// LUKS: no password → asks, wrong → says so, right → opens.
    #[test]
    fn encrypted_image() {
        let d = temp("luks");
        let img = d.join("secret.img");
        let pw = "challenger-test-only";
        make_ext4(&img, Some(pw));
        assert_eq!(vols(&img, None), Err(OpenError::NeedPassword));
        assert_eq!(vols(&img, Some("wrong")), Err(OpenError::WrongPassword));
        // Unlocked once, shared: a second drive and a copy job read it
        // side by side, each at its own position.
        let origin = Origin::File(img.clone());
        let (disk, v) = probe(&origin, Some(pw)).unwrap();
        assert_eq!(v[0].kind, "ext4");
        let spec = ImageSpec::new(origin, None, disk);
        let mut a = ImageBackend::open(&spec).unwrap();
        let mut b = ImageBackend::open(&spec).unwrap();
        let mut big = vec![];
        let mut first = true;
        a.download("/usr/bin/tool", &mut big, &mut |_| {
            if std::mem::take(&mut first) {
                assert_eq!(get(&mut b, "/etc/hostname"), b"guest\n");
            }
            true
        })
        .unwrap();
        assert_eq!(big, pattern(3 * 1024 * 1024 + 123));
        fs::remove_dir_all(&d).unwrap();
    }

    /// Garbage, a cut-off image and damaged metadata give errors, never a
    /// crash; whatever still opens can be listed and read without one.
    #[test]
    fn damaged_images() {
        let d = temp("bad");
        let junk = d.join("junk.img");
        fs::write(&junk, pattern(1 << 20)).unwrap();
        assert!(matches!(vols(&junk, None), Err(OpenError::NoFilesystem | OpenError::Failed(_))));
        let empty = d.join("empty.img");
        fs::write(&empty, b"").unwrap();
        assert!(vols(&empty, None).is_err());
        assert!(vols(&d.join("missing.img"), None).is_err());

        let good = d.join("good.img");
        make_ext4(&good, None);
        let bytes = fs::read(&good).unwrap();
        let cut = d.join("cut.img");
        fs::write(&cut, &bytes[..64 * 1024]).unwrap();
        if let Some(mut b) = try_open(&cut) {
            let _ = b.list("/");
            let _ = b.download("/etc/hostname", &mut vec![], &mut |_| true);
        }
        // Scribble over the metadata at many places, one image each.
        for (n, at) in (0..24).map(|i| (i, 1024 + i * 37_123)).filter(|(_, at)| *at + 64 < bytes.len()) {
            let mut b2 = bytes.clone();
            for (k, byte) in b2[at..at + 64].iter_mut().enumerate() {
                *byte ^= 0x5A ^ (k as u8);
            }
            let p = d.join(format!("bad{n}.img"));
            fs::write(&p, &b2).unwrap();
            let _ = probe(&Origin::File(p.clone()), None);
            if let Some(mut b) = try_open(&p) {
                for dir in ["/", "/etc", "/usr/bin"] {
                    let _ = b.list(dir);
                }
                let _ = b.download("/usr/bin/tool", &mut vec![], &mut |_| true);
            }
        }
        fs::remove_dir_all(&d).unwrap();
    }

    // -----------------------------------------------------------------
    // Writing

    fn blank(path: &Path, size: u64) {
        let _ = fs::remove_file(path);
        fs::File::create(path).unwrap().set_len(size).unwrap();
    }

    fn make_adf(path: &Path) {
        blank(path, 901_120);
        let mut dev = fstool::block::open_image(path).unwrap();
        let mut opts = fstool::fs::affs::AffsFormatOpts::default();
        opts.volume_name = "Test".into();
        let mut a = fstool::fs::affs::Affs::format(dev.as_mut(), &opts).unwrap();
        fstool::fs::Filesystem::flush(&mut a, dev.as_mut()).unwrap();
    }

    /// The disk in the README's film (`scripts/readme-gifs.py`).
    #[test]
    #[ignore]
    fn film_disk_amiga() {
        let Ok(dir) = std::env::var("CHALLENGER_MAKE_IMAGES") else { return };
        let path = Path::new(&dir).join("Workbench.adf");
        make_adf(&path);
        let (mut b, _) = backend(&path, true);
        for drawer in ["Demos", "Fonts", "Music", "Pictures", "Utilities"] {
            b.mkdir(&format!("/{drawer}")).unwrap();
        }
        for (file, size) in [("Letter.txt", 900), ("Sine scroller", 21_000), ("Title.iff", 34_000)] {
            b.upload(&mut pattern(size).as_slice(), size as u64, &format!("/{file}"), &mut |_| true).unwrap();
        }
    }

    /// The disk of an old Windows PC with the photos from a folder, for the README's film.
    #[test]
    #[ignore]
    fn film_disk_ntfs() {
        let (Ok(dir), Ok(photos)) = (std::env::var("CHALLENGER_MAKE_IMAGES"), std::env::var("CHALLENGER_FILM_PHOTOS")) else { return };
        let path = Path::new(&dir).join("Windows PC.img");
        make_ntfs(&path);
        let (mut b, _) = backend(&path, true);
        for folder in ["Holiday photos", "Program Files", "Users", "Windows"] {
            b.mkdir(&format!("/{folder}")).unwrap();
        }
        let mut put = |to: String, data: Vec<u8>| b.upload(&mut data.as_slice(), data.len() as u64, &to, &mut |_| true).unwrap();
        put("/boot.ini".into(), b"[boot loader]\r\ntimeout=30\r\n".to_vec());
        put("/Letter to Emma.doc".into(), vec![7; 26_000]);
        for e in fs::read_dir(photos).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "jpg")) {
            put(format!("/Holiday photos/{}", e.file_name().to_string_lossy()), fs::read(e.path()).unwrap());
        }
    }

    fn make_ntfs(path: &Path) {
        blank(path, 16 << 20);
        let mut dev = fstool::block::open_image(path).unwrap();
        let mut opts = fstool::fs::ntfs::format::FormatOpts::default();
        opts.volume_label = "Test".into();
        let mut n = fstool::fs::ntfs::Ntfs::format(dev.as_mut(), &opts).unwrap();
        fstool::fs::Filesystem::flush(&mut n, dev.as_mut()).unwrap();
    }

    fn make_fat(path: &Path) {
        let _ = fs::remove_file(path);
        let w = fstool::Image::builder().fat32().max_size(40 << 20).autogrow(false).create(path).unwrap();
        w.close().unwrap();
    }

    /// The first volume of an image, to write (`writable`) or to read.
    fn backend(img: &Path, writable: bool) -> (ImageBackend, ImageSpec) {
        let origin = Origin::File(img.to_path_buf());
        let (disk, vols) = if writable { probe_writable(img).unwrap() } else { probe(&origin, None).unwrap() };
        let spec = ImageSpec::new(origin, vols[0].partition, disk);
        (ImageBackend::open(&spec).unwrap(), spec)
    }

    fn put(b: &mut ImageBackend, path: &str, data: &[u8]) -> Result<()> {
        b.upload(&mut &data[..], data.len() as u64, path, &mut |_| true)
    }

    fn plain_names(b: &mut ImageBackend, dir: &str) -> Vec<String> {
        names(b, dir).into_iter().map(|(n, _, _)| n).collect()
    }

    /// Creates, copies in, overwrites, renames and deletes, then checks the
    /// result through a fresh read-only open.
    fn exercise(img: &Path) {
        let big = pattern(300_000);
        {
            let (mut b, spec) = backend(img, true);
            b.mkdir("/Ordner").unwrap();
            b.mkdir("/Ordner").unwrap();
            put(&mut b, "/Ordner/daten.bin", &big).unwrap();
            put(&mut b, "/Größe.txt", b"klein").unwrap();
            put(&mut b, "/Größe.txt", b"neu").unwrap();
            assert_eq!(get(&mut b, "/Größe.txt"), b"neu");
            b.rename("/Größe.txt", "/Umbenannt.txt").unwrap();
            b.rename("/Ordner", "/Neu").unwrap();
            assert!(b.rename("/Neu", "/Neu/drin").is_err());
            assert!(b.rename("/Umbenannt.txt", "/Neu").is_err());
            b.mkdir("/weg").unwrap();
            put(&mut b, "/weg/x.txt", b"x").unwrap();
            // A copy job joins the same thread and sees the changes.
            let mut job = ImageBackend::open(&spec).unwrap();
            assert_eq!(get(&mut job, "/Neu/daten.bin"), big);
            super::super::backend::remove_tree(&mut job, "/weg", true).unwrap();
            assert!(b.remove_file("/").is_err());
        }
        let (mut r, _) = backend(img, false);
        let root = plain_names(&mut r, "/");
        for (name, there) in [("Neu", true), ("Umbenannt.txt", true), ("Ordner", false), ("Größe.txt", false), ("weg", false)] {
            assert_eq!(root.iter().any(|n| n == name), there, "{name} in {root:?} ({})", img.display());
        }
        assert_eq!(get(&mut r, "/Umbenannt.txt"), b"neu");
        assert_eq!(get(&mut r, "/Neu/daten.bin"), big);
        assert!(r.mkdir("/nein").is_err());
    }

    /// fstool's own check finds no errors (FAT, ext).
    fn sound(img: &Path) {
        let mut dev = unlocked(|| fstool::block::open_image(img)).unwrap();
        assert_eq!(verify_errors(dev.as_mut()), Ok(Some(0)), "{}", img.display());
    }

    /// Every header block of an AmigaDOS volume (root, folders, files) and the
    /// bitmap carry a valid checksum: the longs of the block add up to 0.
    fn affs_checksums(img: &Path) -> usize {
        let d = fs::read(img).unwrap();
        let long = |b: usize, i: usize| u32::from_be_bytes(d[b * 512 + i * 4..b * 512 + i * 4 + 4].try_into().unwrap());
        let sum_ok = |b: usize| (0..128).fold(0u32, |a, i| a.wrapping_add(long(b, i))) == 0;
        assert!(sum_ok(880), "root");
        let bitmap = long(880, 79) as usize;
        assert!(sum_ok(bitmap), "bitmap");
        let mut todo: Vec<usize> = (6..78).map(|i| long(880, i) as usize).filter(|&b| b != 0).collect();
        let mut seen = 0;
        while let Some(b) = todo.pop() {
            assert!(sum_ok(b), "block {b}");
            seen += 1;
            if long(b, 124) != 0 {
                todo.push(long(b, 124) as usize); // next in the hash chain
            }
            if long(b, 127) == 2 {
                todo.extend((6..78).map(|i| long(b, i) as usize).filter(|&b| b != 0)); // a folder
            }
        }
        seen
    }

    #[test]
    fn write_adf() {
        let d = temp("w-adf");
        let img = d.join("test.adf");
        make_adf(&img);
        exercise(&img);
        assert_eq!(affs_checksums(&img), 3);
        fs::remove_dir_all(&d).unwrap();
    }

    /// Other bytes in a file (hex editor): on the disk nothing changes but these bytes and the
    /// checksums of their blocks, with both filesystems, in a folder and beyond the 72 blocks a
    /// header lists.
    #[test]
    fn patch_adf() {
        let d = temp("w-patch");
        for ffs in [false, true] {
            let img = d.join(format!("patch-{ffs}.adf"));
            blank(&img, 901_120);
            {
                let mut dev = fstool::block::open_image(&img).unwrap();
                let mut opts = fstool::fs::affs::AffsFormatOpts::default();
                (opts.volume_name, opts.ffs) = ("Test".into(), ffs);
                let mut a = fstool::fs::affs::Affs::format(dev.as_mut(), &opts).unwrap();
                fstool::fs::Filesystem::flush(&mut a, dev.as_mut()).unwrap();
            }
            let old = pattern(100_000);
            let (mut b, spec) = backend(&img, true);
            b.mkdir("/Größe").unwrap();
            put(&mut b, "/Größe/Spiel", &old).unwrap();
            for i in 0..90 {
                put(&mut b, &format!("/Größe/f{i}"), b"kurz").unwrap();
            }
            let before = fs::read(&img).unwrap();
            let mut new = old.clone();
            for at in [0, 487, 488, 511, 512, 40_000, 99_999] {
                new[at] ^= 0xFF;
            }
            b.patch("/Größe/Spiel", &old, &new).unwrap();
            assert_eq!(get(&mut b, "/Größe/Spiel"), new);
            // Nothing to change; what it held before; a file that is not there, a folder.
            b.patch("/Größe/Spiel", &new, &new).unwrap();
            assert!(b.patch("/Größe/Spiel", &old, &new).is_err());
            assert!(b.patch("/Größe/Spiel", &new, &new[1..]).is_err());
            assert!(b.patch("/Größe/fehlt", b"kurz", b"lang").is_err());
            assert!(b.patch("/Größe", b"", b"").is_err());
            drop((b, spec));
            let after = fs::read(&img).unwrap();
            let changed: Vec<usize> = (0..before.len()).filter(|i| before[*i] != after[*i]).collect();
            let blocks: std::collections::BTreeSet<usize> = changed.iter().map(|i| i / 512).collect();
            if ffs {
                assert_eq!((changed.len(), blocks.len()), (7, 4));
            } else {
                // Each block's checksum (4 bytes) with them, and the data blocks add up to 0.
                assert_eq!(blocks.len(), 4);
                assert!(changed.iter().filter(|i| !(20..24).contains(&(*i % 512))).count() == 7);
                for b in &blocks {
                    assert_eq!(after[b * 512..b * 512 + 512].chunks(4).fold(0u32, |a, c| a.wrapping_add(u32::from_be_bytes(c.try_into().unwrap()))), 0);
                }
            }
            assert_eq!(affs_checksums(&img), 92);
            let (mut r, _) = backend(&img, false);
            assert_eq!(get(&mut r, "/Größe/Spiel"), new);
            assert!(r.patch("/Größe/Spiel", &new, &old).is_err());
        }
        // Other filesystems are not patched.
        let img = d.join("p.img");
        make_fat(&img);
        let (mut b, _) = backend(&img, true);
        put(&mut b, "/a.txt", b"alt").unwrap();
        assert!(b.patch("/a.txt", b"alt", b"neu").is_err());
        assert_eq!(get(&mut b, "/a.txt"), b"alt");
        fs::remove_dir_all(&d).unwrap();
    }

    /// fstool keeps the blocks of a file that did not fit (in memory): the
    /// image is read again after a failed step, so they are not lost.
    #[test]
    fn torn_step() {
        let d = temp("w-torn");
        let img = d.join("torn.adf");
        make_adf(&img);
        let big = d.join("big.bin");
        fs::write(&big, pattern(900 * 1024)).unwrap();
        let small = d.join("small.bin");
        fs::write(&small, b"klein").unwrap();
        let mut dev = fstool::block::open_image(&img).unwrap();
        let mut fs = AnyFs::open_writable(dev.as_mut()).unwrap();
        let before = affs_space(dev.as_mut()).unwrap().0;
        assert!(before > 800 * 1024, "{before}");
        let mut torn = false;
        let err = step(&mut fs, dev.as_mut(), &mut torn, |fs, dev| fs.add_file(dev, "/big.bin", &big)).unwrap_err();
        assert!(torn);
        assert_eq!(err.to_string(), "Auf dem Laufwerk ist nicht genug Platz.");
        fs = AnyFs::open_writable(dev.as_mut()).unwrap();
        assert_eq!(affs_space(dev.as_mut()).unwrap().0, before);
        let mut torn = false;
        step(&mut fs, dev.as_mut(), &mut torn, |fs, dev| fs.add_file(dev, "/small.bin", &small)).unwrap();
        assert!(!torn);
        assert_eq!(affs_space(dev.as_mut()).unwrap().0, before - 1024);
        drop((fs, dev));
        assert_eq!(affs_checksums(&img), 1);
        fs::remove_dir_all(&d).unwrap();
    }

    /// A full floppy: what does not fit is refused before anything changes
    /// (fstool would keep the blocks it took for it), an old file of that
    /// name stays, and renaming needs room for the copy.
    #[test]
    fn write_adf_full() {
        let d = temp("w-adf-full");
        let img = d.join("full.adf");
        make_adf(&img);
        let (mut b, _) = backend(&img, true);
        let free = |b: &mut ImageBackend| Backend::space(b).unwrap().1;
        let big = pattern(780 * 1024);
        put(&mut b, "/Gross.bin", &big).unwrap();
        put(&mut b, "/klein.txt", b"alt").unwrap();
        let before = free(&mut b);
        assert!(before > 4096 && before < 100 * 1024, "{before}");
        let err = put(&mut b, "/klein.txt", &pattern(before as usize)).unwrap_err();
        assert_eq!(err.to_string(), "Auf dem Laufwerk ist nicht genug Platz.");
        assert_eq!(get(&mut b, "/klein.txt"), b"alt");
        assert!(b.rename("/Gross.bin", "/Anders.bin").is_err());
        assert_eq!(free(&mut b), before);
        // What still fits is written.
        put(&mut b, "/noch.txt", &pattern(4096)).unwrap();
        drop(b);
        let (mut r, _) = backend(&img, false);
        assert_eq!(get(&mut r, "/Gross.bin"), big);
        assert_eq!(get(&mut r, "/noch.txt"), pattern(4096));
        assert_eq!(affs_checksums(&img), 3);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn write_fat_and_ext4() {
        let d = temp("w-fat");
        let fat = d.join("fat.img");
        make_fat(&fat);
        exercise(&fat);
        sound(&fat);
        let ext = d.join("ext.img");
        make_ext4(&ext, None);
        {
            let (mut b, _) = backend(&ext, true);
            put(&mut b, "/etc/neu.txt", b"aus Challenger").unwrap();
            b.rename("/etc/hostname", "/etc/name").unwrap();
            b.rename("/usr", "/programme").unwrap();
        }
        let (mut r, _) = backend(&ext, false);
        assert_eq!(get(&mut r, "/etc/neu.txt"), b"aus Challenger");
        assert_eq!(get(&mut r, "/etc/name"), b"guest\n");
        assert_eq!(get(&mut r, "/programme/bin/tool"), pattern(3 * 1024 * 1024 + 123));
        drop(r);
        sound(&ext);
        exercise(&ext);
        sound(&ext);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn write_ntfs() {
        let d = temp("w-ntfs");
        let img = d.join("ntfs.img");
        make_ntfs(&img);
        exercise(&img);
        fs::remove_dir_all(&d).unwrap();
    }

    /// A FAT partition behind an MBR is written in place; the bytes before it stay.
    #[test]
    fn write_partition() {
        let d = temp("w-part");
        let fat = d.join("fat.tmp");
        make_fat(&fat);
        let img = d.join("disk.img");
        fs::write(&img, mbr_disk(&[(0x0C, &fs::read(&fat).unwrap())])).unwrap();
        let head = fs::read(&img).unwrap()[..2048 * 512].to_vec();
        exercise(&img);
        assert_eq!(fs::read(&img).unwrap()[..2048 * 512], head[..]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn not_written() {
        let d = temp("w-not");
        // exFAT is read, not written, even on an image opened to write.
        let ex = d.join("exfat.img");
        let w = fstool::Image::builder().exfat().max_size(40 << 20).autogrow(false).create(&ex).unwrap();
        w.close().unwrap();
        let (mut b, _) = backend(&ex, true);
        assert!(b.list("/").is_ok() && b.mkdir("/x").is_err() && put(&mut b, "/y", b"y").is_err());
        drop(b);
        // Opened read-only: every change is refused.
        let fat = d.join("fat.img");
        make_fat(&fat);
        let before = fs::read(&fat).unwrap();
        let (mut b, _) = backend(&fat, false);
        assert!(b.mkdir("/x").is_err() && put(&mut b, "/y", b"y").is_err() && b.remove_file("/z").is_err());
        drop(b);
        assert_eq!(fs::read(&fat).unwrap(), before);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn backups() {
        let d = temp("w-backup");
        let img = d.join("Disk 1.adf");
        fs::write(&img, b"version 0").unwrap();
        let dir = backup_dir_in(&d.join("backups"), &img);
        assert_eq!(dir, backup_dir_in(&d.join("backups"), &img));
        assert_ne!(dir, backup_dir_in(&d.join("backups"), &d.join("Disk 2.adf")));
        let mut copies = vec![];
        for i in 0..7 {
            fs::write(&img, format!("version {i}")).unwrap();
            copies.push(backup_into(&dir, &img).unwrap());
        }
        let mut left: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        left.sort();
        assert_eq!(left.len(), BACKUPS + 1, "{left:?}");
        assert!(left.contains(&"Image.txt".to_string()));
        assert_eq!(fs::read(copies.last().unwrap()).unwrap(), b"version 6");
        assert!(!copies[0].exists() && !copies[1].exists() && copies[2].exists());
        fs::remove_dir_all(&d).unwrap();
    }

    /// macOS reads what Challenger wrote: a FAT image, attached read-only with
    /// hdiutil (macOS 27 has no NTFS reader of its own, so NTFS is checked by
    /// fstool only). cargo test -- --ignored macos_reads_written
    #[test]
    #[ignore]
    fn macos_reads_written() {
        let d = temp("w-mac");
        for (name, make) in [("fat.img", make_fat as fn(&Path))] {
            let img = d.join(name);
            make(&img);
            exercise(&img);
            let out = std::process::Command::new("hdiutil")
                .args(["attach", "-readonly", "-nobrowse", "-imagekey", "diskimage-class=CRawDiskImage", "-mountrandom"])
                .arg(&d)
                .arg(&img)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            assert!(out.status.success(), "{name}: {text} {}", String::from_utf8_lossy(&out.stderr));
            let line = text.lines().find(|l| l.contains(&d.display().to_string())).unwrap_or_else(|| panic!("{name}: not mounted: {text}"));
            let node = line.split_whitespace().next().unwrap().to_string();
            let mount = PathBuf::from(line.split('\t').next_back().unwrap().trim());
            let read = (fs::read(mount.join("Umbenannt.txt")), fs::read(mount.join("Neu/daten.bin")));
            let _ = std::process::Command::new("hdiutil").args(["detach", &node]).status();
            assert_eq!(read.0.unwrap(), b"neu", "{name}");
            assert_eq!(read.1.unwrap(), pattern(300_000), "{name}");
        }
        fs::remove_dir_all(&d).unwrap();
    }
}
