//! Drives macOS does not mount itself (ext4, btrfs, XFS … on a USB disk),
//! read with fstool like an image (`image.rs`), read-only.
//!
//! `unmounted` lists, via `diskutil`, the partitions (or whole disks without
//! a partition table) that macOS left unmounted. Their device nodes belong to
//! root, so Apple's `authopen` opens one: macOS asks for an administrator's
//! password, authopen sends the open file back over a socket (`SCM_RIGHTS`),
//! and Challenger never runs as root. A node the user may read already (a
//! disk image attached with `diskutil image attach --noMount`) is opened
//! directly. `FdDevice` reads raw devices in whole sectors, as they require.

use crate::i18n::t;
use fstool::block::BlockDevice;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileExt, FileTypeExt};
use std::process::{Command, Stdio};

/// A partition (or a whole disk) macOS has not mounted.
#[derive(Clone, Debug, PartialEq)]
pub struct Partition {
    /// "disk4s2"
    pub node: String,
    /// Partition type as diskutil names it: "Linux", "Linux Filesystem",
    /// "Microsoft Basic Data" …
    pub content: String,
    pub size: u64,
    /// Volume name, if macOS knows the filesystem.
    pub volume: String,
    /// Name of the disk ("SanDisk Ultra", "Disk Image").
    pub media: String,
}

impl Partition {
    /// Name of the drive in Challenger.
    pub fn title(&self) -> String {
        if self.volume.trim().is_empty() {
            format!("{} ({})", self.media, self.node)
        } else {
            self.volume.clone()
        }
    }
}

/// Partition types that hold no files to read (or that macOS reads itself
/// whenever they are there: APFS containers show up as their own disks).
const SKIP: &[&str] = &[
    "EFI",
    "Apple_APFS",
    "Apple_APFS_ISC",
    "Apple_APFS_Recovery",
    "Apple_Boot",
    "Apple_KernelCoreDump",
    "Apple_partition_map",
    "Apple_Free",
    "Apple_Driver43",
    "Apple_Driver_ATAPI",
    "Microsoft Reserved",
    "BIOS Boot Partition",
    "Linux Swap",
    "Linux_Swap",
];

/// A node name diskutil gave: "disk4" or "disk4s2", nothing else (it ends
/// up in a path).
fn valid_node(node: &str) -> bool {
    let Some(rest) = node.strip_prefix("disk") else { return false };
    let (disk, part) = rest.split_once('s').unwrap_or((rest, "1"));
    !disk.is_empty() && !part.is_empty() && disk.bytes().chain(part.bytes()).all(|b| b.is_ascii_digit())
}

fn diskutil(args: &[&str]) -> io::Result<crate::imageinfo::Val> {
    let out = Command::new("/usr/sbin/diskutil").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!("diskutil {}: {}", args.join(" "), out.status)));
    }
    crate::imageinfo::plist(&out.stdout).ok_or_else(|| io::Error::other("diskutil: unreadable output"))
}

/// External partitions and disks macOS has not mounted (takes a moment:
/// runs diskutil).
pub fn unmounted() -> io::Result<Vec<Partition>> {
    let list = diskutil(&["list", "-plist", "external"])?;
    let mut out = vec![];
    for disk in list.get("AllDisksAndPartitions").map(|v| v.list()).unwrap_or_default() {
        let node = disk.str("DeviceIdentifier");
        // A synthesized APFS container: macOS mounts its volumes itself.
        if !valid_node(node) || disk.get("APFSVolumes").is_some() {
            continue;
        }
        let media = diskutil(&["info", "-plist", node]).ok().map(|i| i.str("MediaName").trim().to_string()).filter(|m| !m.is_empty());
        let media = media.unwrap_or_else(|| t("Laufwerk").to_string());
        let parts = disk.get("Partitions").map(|v| v.list()).unwrap_or_default();
        // No partition table: the whole disk may be the filesystem.
        let entries = if parts.is_empty() && disk.get("Partitions").is_none() { vec![disk] } else { parts.iter().collect() };
        for p in entries {
            let node = p.str("DeviceIdentifier");
            let content = p.str("Content");
            if !valid_node(node) || !p.str("MountPoint").is_empty() || SKIP.contains(&content) {
                continue;
            }
            out.push(Partition {
                node: node.to_string(),
                content: content.to_string(),
                size: p.get("Size").and_then(|v| v.num()).unwrap_or(0.0) as u64,
                volume: p.str("VolumeName").to_string(),
                media: media.clone(),
            });
        }
    }
    Ok(out)
}

/// Opens the raw device of `node` read-only: directly if the user may read
/// it, else through authopen (macOS asks for an administrator's password).
/// `ErrorKind::Interrupted` = the user cancelled the password question.
pub fn open(node: &str) -> io::Result<FdDevice> {
    if !valid_node(node) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let path = format!("/dev/r{node}");
    let file = match File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => authopen(&authopen_program(), &path)?,
        Err(e) => return Err(e),
    };
    FdDevice::new(file)
}

/// authopen itself; debug builds take CHALLENGER_AUTHOPEN instead (a test
/// stand-in that sends the descriptor the same way, without asking).
fn authopen_program() -> std::ffi::OsString {
    if cfg!(debug_assertions) {
        if let Some(p) = std::env::var_os("CHALLENGER_AUTHOPEN") {
            return p;
        }
    }
    "/usr/libexec/authopen".into()
}

/// `authopen -stdoutpipe path`: its stdout is one end of a socket pair, the
/// opened file arrives on the other as SCM_RIGHTS.
fn authopen(program: &std::ffi::OsStr, path: &str) -> io::Result<File> {
    let mut fds = [0; 2];
    // SAFETY: socketpair fills two new descriptors on success.
    if unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both descriptors are new and owned here from now on.
    let (ours, theirs) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    cloexec(&ours);
    // The Command (with our copy of `theirs`) is gone after this statement,
    // so the socket reports EOF when authopen exits without sending.
    let mut child = Command::new(program).arg("-stdoutpipe").arg(path).stdin(Stdio::null()).stdout(Stdio::from(theirs)).stderr(Stdio::piped()).spawn()?;
    let fd = recv_fd(&ours);
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut err);
    }
    let status = child.wait()?;
    match fd {
        Some(fd) => {
            cloexec(&fd);
            Ok(File::from(fd))
        }
        // -60006 = errAuthorizationCanceled.
        None if err.contains("-60006") => Err(io::Error::from(io::ErrorKind::Interrupted)),
        None => Err(io::Error::new(io::ErrorKind::PermissionDenied, if err.trim().is_empty() { format!("authopen: {status}") } else { err.trim().to_string() })),
    }
}

fn cloexec(fd: &OwnedFd) {
    // SAFETY: plain fcntl on a descriptor we own.
    unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
}

/// Waits for one descriptor sent over `sock`; `None` at EOF.
fn recv_fd(sock: &OwnedFd) -> Option<OwnedFd> {
    let mut data = [0u8; 64];
    let mut iov = libc::iovec { iov_base: data.as_mut_ptr().cast(), iov_len: data.len() };
    // u64s: control messages need their header's alignment.
    let mut control = [0u64; 16];
    // SAFETY: an all-zero msghdr is valid; the pointers set below outlive the call.
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = std::mem::size_of_val(&control) as _;
    loop {
        // SAFETY: msg points at live buffers of the stated sizes.
        let n = unsafe { libc::recvmsg(sock.as_raw_fd(), &mut msg, 0) };
        if n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        if n <= 0 {
            return None;
        }
        break;
    }
    let mut found = None;
    // SAFETY: walking the control messages recvmsg filled in, as CMSG_* intend.
    unsafe {
        let mut c = libc::CMSG_FIRSTHDR(&msg);
        while !c.is_null() {
            if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                let count = ((*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / std::mem::size_of::<libc::c_int>();
                let first = libc::CMSG_DATA(c) as *const libc::c_int;
                for k in 0..count {
                    let fd = OwnedFd::from_raw_fd(std::ptr::read_unaligned(first.add(k)));
                    // Keep the first, close any others.
                    if found.is_none() {
                        found = Some(fd);
                    }
                }
            }
            c = libc::CMSG_NXTHDR(&msg, c);
        }
    }
    found
}

/// The raw device as fstool's `BlockDevice`, read-only. Raw devices only
/// take reads of whole sectors at sector offsets: reads go through an
/// aligned window that also serves the many small reads of a filesystem.
pub struct FdDevice {
    file: File,
    size: u64,
    block: u32,
    window: u64,
    cache: Option<(u64, Vec<u8>)>,
    pos: u64,
}

const WINDOW: u64 = 256 * 1024;

// <sys/disk.h>: _IOR('d', 24, uint32_t) and _IOR('d', 25, uint64_t).
const DKIOCGETBLOCKSIZE: libc::c_ulong = 0x4004_6418;
const DKIOCGETBLOCKCOUNT: libc::c_ulong = 0x4008_6419;

impl FdDevice {
    pub fn new(file: File) -> io::Result<FdDevice> {
        let kind = file.metadata()?.file_type();
        let (size, block) = if kind.is_char_device() || kind.is_block_device() {
            let (mut block, mut count) = (0u32, 0u64);
            // SAFETY: the two ioctls write one u32 / u64 into the given places.
            unsafe {
                if libc::ioctl(file.as_raw_fd(), DKIOCGETBLOCKSIZE, &mut block) != 0 || libc::ioctl(file.as_raw_fd(), DKIOCGETBLOCKCOUNT, &mut count) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            (count.saturating_mul(block as u64), block.max(1))
        } else {
            (file.metadata()?.len(), 512)
        };
        let window = WINDOW.div_ceil(block as u64) * block as u64;
        Ok(FdDevice { file, size, block, window, cache: None, pos: 0 })
    }

    fn read_exact(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        if offset.checked_add(buf.len() as u64).is_none_or(|end| end > self.size) {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        }
        let mut done = 0;
        while done < buf.len() {
            let at = offset + done as u64;
            let start = at / self.window * self.window;
            if self.cache.as_ref().is_none_or(|(s, _)| *s != start) {
                self.cache = None;
                let mut chunk = vec![0u8; self.window.min(self.size - start) as usize];
                self.file.read_exact_at(&mut chunk, start)?;
                self.cache = Some((start, chunk));
            }
            let (_, chunk) = self.cache.as_ref().expect("filled above");
            let from = (at - start) as usize;
            let n = (chunk.len() - from).min(buf.len() - done);
            buf[done..done + n].copy_from_slice(&chunk[from..from + n]);
            done += n;
        }
        Ok(())
    }
}

impl Read for FdDevice {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = (buf.len() as u64).min(self.size.saturating_sub(self.pos)) as usize;
        self.read_exact(self.pos, &mut buf[..n])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Write for FdDevice {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        Err(io::Error::from(io::ErrorKind::PermissionDenied))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for FdDevice {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(d) => self.size.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        self.pos = pos.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.pos)
    }
}

impl BlockDevice for FdDevice {
    fn block_size(&self) -> u32 {
        self.block
    }

    fn total_size(&self) -> u64 {
        self.size
    }

    fn sync(&mut self) -> fstool::Result<()> {
        Ok(())
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> fstool::Result<()> {
        Ok(self.read_exact(offset, buf)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_names() {
        for ok in ["disk4", "disk4s2", "disk12s10"] {
            assert!(valid_node(ok), "{ok}");
        }
        for bad in ["", "disk", "disks1", "disk4s", "disk4s2/../x", "rdisk4", "disk4 s1", "/dev/disk4"] {
            assert!(!valid_node(bad), "{bad}");
        }
    }

    /// The descriptor arrives over the socket like authopen sends it; a
    /// cancelled password question and a refusal are told apart. Uses a
    /// python3 stand-in (ignored by default: on a Mac without the developer
    /// tools /usr/bin/python3 offers to install them).
    #[test]
    #[ignore]
    fn authopen_hands_over_the_file() {
        let d = std::env::temp_dir().join(format!("challenger-authopen-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let fake = d.join("authopen");
        std::fs::write(
            &fake,
            "#!/usr/bin/env -S python3 -I\n\
             import os, socket, sys\n\
             assert sys.argv[1] == '-stdoutpipe'\n\
             path = sys.argv[2]\n\
             if path.endswith('cancel'):\n    print('authopen: error -60006', file=sys.stderr); sys.exit(1)\n\
             if path.endswith('deny'):\n    print('authopen: not allowed', file=sys.stderr); sys.exit(1)\n\
             socket.send_fds(socket.socket(fileno=1), [b'x'], [os.open(path, os.O_RDONLY)])\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let data = d.join("data");
        std::fs::write(&data, b"hello from authopen").unwrap();
        let f = authopen(fake.as_os_str(), data.to_str().unwrap()).unwrap();
        let mut dev = FdDevice::new(f).unwrap();
        let mut buf = [0u8; 5];
        dev.read_at(11, &mut buf).unwrap();
        assert_eq!(&buf, b"authopen"[..5].as_ref());
        assert_eq!(authopen(fake.as_os_str(), "/x/cancel").unwrap_err().kind(), io::ErrorKind::Interrupted);
        let e = authopen(fake.as_os_str(), "/x/deny").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
        assert!(e.to_string().contains("not allowed"), "{e}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Unaligned reads through the window match the file, also across
    /// window borders and at the very end.
    #[test]
    fn windowed_reads() {
        let p = std::env::temp_dir().join(format!("challenger-fddev-{}", std::process::id()));
        let bytes: Vec<u8> = (0..(WINDOW as usize * 3 + 1000)).map(|i| (i * 31 % 251) as u8).collect();
        std::fs::write(&p, &bytes).unwrap();
        let mut d = FdDevice::new(File::open(&p).unwrap()).unwrap();
        assert_eq!(d.total_size(), bytes.len() as u64);
        for (at, len) in [(0usize, 1usize), (511, 2), (WINDOW as usize - 3, 10), (5, WINDOW as usize * 2 + 7), (bytes.len() - 9, 9)] {
            let mut buf = vec![0; len];
            d.read_at(at as u64, &mut buf).unwrap();
            assert_eq!(buf, bytes[at..at + len], "{at}+{len}");
        }
        assert!(d.read_at(bytes.len() as u64 - 2, &mut [0; 3]).is_err());
        let mut all = vec![];
        d.seek(SeekFrom::Start(0)).unwrap();
        d.read_to_end(&mut all).unwrap();
        assert_eq!(all, bytes);
        assert!(d.write(b"x").is_err());
        std::fs::remove_file(&p).unwrap();
    }
}
