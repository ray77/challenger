//! Servers ("Mit Server verbinden"): SFTP (preferred), SCP when a server has
//! no SFTP, FTP and FTPS.
//!
//! Every connection runs on worker threads (`conn`, `transfer`); the UI only
//! talks to them through channels and never waits for the network.
//! Passwords live in the macOS keychain (`keychain`), never in a file.

pub mod backend;
pub mod c64;
pub mod config;
pub mod conn;
pub mod ftp;
pub mod device;
pub mod image;
pub mod keychain;
pub mod keys;
pub mod lsparse;
pub mod ssh;
pub mod transfer;

#[cfg(test)]
mod live_tests;

use std::path::{Path, PathBuf};

/// Entries of a server tab get paths below this folder. It never exists on
/// the Mac, so local code that is called on such a path by mistake fails
/// instead of touching a local file that happens to have the same path.
pub const VROOT: &str = "/::remote";

/// Virtual local path for `remote` on connection `conn`.
pub fn vpath(conn: u32, remote: &str) -> PathBuf {
    let mut s = format!("{VROOT}/{conn}");
    if !remote.starts_with('/') {
        s.push('/');
    }
    s.push_str(remote);
    PathBuf::from(s)
}

/// (connection, remote path) behind a virtual path.
pub fn split_vpath(p: &Path) -> Option<(u32, String)> {
    let s = p.to_str()?;
    let rest = s.strip_prefix(VROOT)?.strip_prefix('/')?;
    let (id, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    Some((id.parse().ok()?, path.to_string()))
}

pub fn is_virtual(p: &Path) -> bool {
    p.starts_with(VROOT)
}

/// `dir` + `name` with "/" (server paths are POSIX style).
pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        return name.to_string();
    }
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// Folder that contains `path` ("/" for top-level items), None for "/".
pub fn parent(path: &str) -> Option<String> {
    let t = path.trim_end_matches('/');
    if t.is_empty() {
        return None;
    }
    match t.rfind('/') {
        Some(0) => Some("/".into()),
        Some(i) => Some(t[..i].to_string()),
        None => Some(".".into()),
    }
}

/// Last part of a server path.
pub fn file_name(path: &str) -> &str {
    let t = path.trim_end_matches('/');
    t.rsplit('/').next().unwrap_or(t)
}

/// A name that is not in `taken`, like Finder's / fsops' copies:
/// "Name - Kopie.txt", "Name - Kopie (2).txt" … (`copy` = false: "Name (2)").
pub fn unique_name(taken: &std::collections::HashSet<String>, name: &str, copy: bool) -> String {
    if !taken.contains(name) {
        return name.to_string();
    }
    let p = Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let (stem, ext) = if stem.is_empty() || stem.starts_with('.') && ext.is_empty() { (name.to_string(), String::new()) } else { (stem, ext) };
    let word = if crate::i18n::en() { "Copy" } else { "Kopie" };
    if copy {
        let first = format!("{stem} - {word}{ext}");
        if !taken.contains(&first) {
            return first;
        }
    }
    for i in 2.. {
        let c = if copy { format!("{stem} - {word} ({i}){ext}") } else { format!("{stem} ({i}){ext}") };
        if !taken.contains(&c) {
            return c;
        }
    }
    unreachable!()
}

/// Shell quoting for commands sent to a server (SCP mode): '…' with ' escaped.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Standard Base64 without padding (SSH fingerprints are written that way).
pub fn base64_nopad(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len() * 4 / 3 + 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        let chars = chunk.len() + 1;
        for i in 0..chars {
            out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_paths_round_trip() {
        let v = vpath(3, "/home/anna/Mein Ordner");
        assert_eq!(v, PathBuf::from("/::remote/3/home/anna/Mein Ordner"));
        assert_eq!(split_vpath(&v), Some((3, "/home/anna/Mein Ordner".into())));
        assert_eq!(split_vpath(&vpath(7, "/")), Some((7, "/".into())));
        assert_eq!(split_vpath(Path::new("/::remote/12")), Some((12, "/".into())));
        assert!(split_vpath(Path::new("/Users/anna")).is_none());
        assert!(is_virtual(&v) && !is_virtual(Path::new("/Users")));
        // The virtual root never exists on the Mac.
        assert!(!Path::new(VROOT).exists());
    }

    #[test]
    fn posix_helpers() {
        assert_eq!(join("/var/www", "a b.txt"), "/var/www/a b.txt");
        assert_eq!(join("/", "etc"), "/etc");
        assert_eq!(parent("/var/www/x"), Some("/var/www".into()));
        assert_eq!(parent("/var"), Some("/".into()));
        assert_eq!(parent("/"), None);
        assert_eq!(file_name("/var/www/x.txt"), "x.txt");
        assert_eq!(file_name("/var/www/"), "www");
    }

    #[test]
    fn unique_names() {
        let taken: std::collections::HashSet<String> = ["a.txt", "a - Kopie.txt", "Neuer Ordner"].iter().map(|s| s.to_string()).collect();
        assert_eq!(unique_name(&taken, "b.txt", true), "b.txt");
        assert_eq!(unique_name(&taken, "a.txt", true), "a - Kopie (2).txt");
        assert_eq!(unique_name(&taken, "Neuer Ordner", false), "Neuer Ordner (2)");
    }

    #[test]
    fn quoting_and_base64() {
        assert_eq!(shell_quote("it's here"), "'it'\\''s here'");
        assert_eq!(base64_nopad(b"hello"), "aGVsbG8");
        assert_eq!(base64_nopad(b"hi!"), "aGkh");
    }
}
