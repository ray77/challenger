//! What every server protocol offers Challenger, and the errors it reports.

use crate::i18n::{t, tf};
use std::io::{Read, Write};
use std::time::SystemTime;

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The server's key is not known yet: ask the user to trust it.
    UnknownHost { host: String, key_type: String, fingerprint: String },
    /// The server's key differs from the one known for it: refuse.
    HostKeyChanged { host: String, fingerprint: String },
    /// User name or password wrong.
    Auth,
    /// Password login chosen, but the server only takes SSH keys.
    KeyOnly,
    /// SSH key login failed; the text says why (already translated).
    Key(String),
    /// Server not reachable, connection lost.
    Connect(String),
    /// TLS certificate (FTPS) not trusted or TLS refused.
    Tls(String),
    Cancelled,
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::UnknownHost { host, .. } => write!(f, "{}", tf("Der Server \"{}\" ist noch nicht bekannt.", &[host])),
            Error::HostKeyChanged { host, fingerprint } => write!(
                f,
                "{}",
                tf("ACHTUNG: Der Schlüssel des Servers \"{}\" hat sich geändert ({}). Das kann ein Angriff sein – die Verbindung wurde abgelehnt. Wenn der Server neu eingerichtet wurde, den alten Eintrag aus known_hosts entfernen.", &[host, fingerprint])
            ),
            Error::Auth => write!(f, "{}", t("Anmeldung fehlgeschlagen: Benutzername oder Passwort ist falsch.")),
            Error::KeyOnly => write!(f, "{}", t("Der Server erlaubt nur die Anmeldung mit SSH-Schlüssel.")),
            Error::Key(e) => write!(f, "{e}"),
            Error::Connect(e) => write!(f, "{}", tf("Keine Verbindung zum Server: {}", &[e])),
            Error::Tls(e) => write!(f, "{}", tf("Sichere Verbindung (TLS) nicht möglich: {}", &[e])),
            Error::Cancelled => write!(f, "{}", t("Abgebrochen.")),
            Error::Other(e) => write!(f, "{e}"),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Progress callback: bytes of the current file so far; false = cancel.
pub type Progress<'a> = &'a mut dyn FnMut(u64) -> bool;

pub trait Backend: Send {
    /// "SFTP", "SCP", "FTP" or "FTPS".
    fn kind(&self) -> &'static str;
    /// The folder the server starts in (absolute if the server tells it).
    fn home(&mut self) -> Result<String>;
    fn list(&mut self, dir: &str) -> Result<Vec<RemoteEntry>>;
    fn mkdir(&mut self, path: &str) -> Result<()>;
    /// Renames / moves; the target must not exist.
    fn rename(&mut self, from: &str, to: &str) -> Result<()>;
    fn remove_file(&mut self, path: &str) -> Result<()>;
    /// Removes an empty folder.
    fn remove_dir(&mut self, path: &str) -> Result<()>;
    fn download(&mut self, remote: &str, out: &mut dyn Write, progress: Progress) -> Result<()>;
    fn upload(&mut self, input: &mut dyn Read, size: u64, remote: &str, progress: Progress) -> Result<()>;
    /// The path the last uploaded file got, if not the one asked for (disks with rules of their
    /// own for names).
    fn stored_as(&mut self) -> Option<String> {
        None
    }
    /// Puts other bytes into a file where it is (hex editor): `old` is what it held when it was
    /// read, `new` as long as that. Only disks of a C64 and an Amiga can.
    fn patch(&mut self, _path: &str, _old: &[u8], _new: &[u8]) -> Result<()> {
        Err(Error::Other(t("Das Laufwerk kann nur gelesen werden.").to_string()))
    }
    /// Why `patch` refuses this file, if that is known beforehand.
    fn fixed(&mut self, _path: &str) -> Option<String> {
        None
    }
    /// Cheap check that the connection still works.
    fn alive(&mut self) -> bool;
    /// Bytes in all and free, where known (image volumes).
    fn space(&mut self) -> Option<(u64, u64)> {
        None
    }
}

/// `patch` found another content than the one that was edited.
pub fn changed_since(path: &str) -> Error {
    Error::Other(tf("„{}“ wurde inzwischen geändert. Bitte neu öffnen.", &[&super::file_name(path)]))
}

/// Copies in 64 KB pieces and reports progress.
pub fn pump(input: &mut dyn Read, out: &mut dyn Write, limit: Option<u64>, progress: Progress) -> Result<u64> {
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        let want = match limit {
            Some(l) if l - done == 0 => break,
            Some(l) => buf.len().min((l - done) as usize),
            None => buf.len(),
        };
        let n = input.read(&mut buf[..want]).map_err(|e| Error::Connect(e.to_string()))?;
        if n == 0 {
            if limit.is_some_and(|l| done < l) {
                return Err(Error::Connect(t("Übertragung vorzeitig beendet.").into()));
            }
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| Error::Other(e.to_string()))?;
        done += n as u64;
        if !progress(done) {
            return Err(Error::Cancelled);
        }
    }
    Ok(done)
}

/// Deletes a file, link or whole folder. Refuses "/" and empty paths.
pub fn remove_tree(b: &mut dyn Backend, path: &str, is_dir: bool) -> Result<()> {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed.ends_with("/..") || trimmed.ends_with("/.") {
        return Err(Error::Other(tf("\"{}\" wird nicht gelöscht.", &[&path])));
    }
    if !is_dir {
        return b.remove_file(path);
    }
    for e in b.list(path)? {
        let child = super::join(path, &e.name);
        // A link to a folder is removed as a link – never what it points to.
        remove_tree(b, &child, e.is_dir && !e.is_link)?;
    }
    b.remove_dir(path)
}

/// Does `path` exist? (Looks it up in its folder – works for every protocol.)
#[cfg(test)]
pub fn exists(b: &mut dyn Backend, path: &str) -> Result<bool> {
    let Some(dir) = super::parent(path) else { return Ok(true) };
    let name = super::file_name(path);
    Ok(b.list(&dir)?.iter().any(|e| e.name == name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pump_copies_reports_and_cancels() {
        let data = vec![7u8; 200_000];
        let mut out = vec![];
        let mut calls = 0;
        let n = pump(&mut &data[..], &mut out, None, &mut |_| {
            calls += 1;
            true
        })
        .unwrap();
        assert_eq!(n, 200_000);
        assert_eq!(out, data);
        assert!(calls >= 3);
        let mut out = vec![];
        assert_eq!(pump(&mut &data[..], &mut out, None, &mut |_| false), Err(Error::Cancelled));
        // With a limit it stops there, and complains when data is missing.
        let mut out = vec![];
        assert_eq!(pump(&mut &data[..], &mut out, Some(1000), &mut |_| true).unwrap(), 1000);
        assert!(pump(&mut &data[..10], &mut vec![], Some(1000), &mut |_| true).is_err());
    }
}
