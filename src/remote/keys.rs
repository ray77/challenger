//! SSH key files: finding them in ~/.ssh and telling whether one is
//! protected with a passphrase (so the user is told that, instead of a
//! "wrong passphrase").

use std::path::{Path, PathBuf};

/// The files ssh tries when no key file is given, in this order.
pub const DEFAULT_NAMES: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];

/// ~/.ssh (`CHALLENGER_SSH_DIR` replaces it in tests, so they never use the
/// user's own keys).
pub fn ssh_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("CHALLENGER_SSH_DIR") {
        return PathBuf::from(d);
    }
    dirs::home_dir().unwrap_or_default().join(".ssh")
}

/// "~/…" → in the home folder.
pub fn expand(p: &str) -> PathBuf {
    let p = p.trim();
    if let (Some(rest), Some(home)) = (p.strip_prefix("~/"), dirs::home_dir()) {
        return home.join(rest);
    }
    PathBuf::from(p)
}

/// The home folder shown as "~".
pub fn display(p: &Path) -> String {
    match dirs::home_dir().and_then(|h| p.strip_prefix(h).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => p.display().to_string(),
    }
}

/// A PEM-style private key ("-----BEGIN … PRIVATE KEY-----")?
pub fn is_private_key(p: &Path) -> bool {
    use std::io::Read;
    if !p.is_file() || p.metadata().map(|m| m.len() > 64 * 1024).unwrap_or(true) {
        return false;
    }
    let mut head = [0u8; 80];
    let n = std::fs::File::open(p).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    let head = String::from_utf8_lossy(&head[..n]);
    let first = head.lines().next().unwrap_or("");
    first.starts_with("-----BEGIN ") && first.contains("PRIVATE KEY-----")
}

/// The private keys in `dir`: the usual names first, then by name.
pub fn list(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| is_private_key(p)).collect();
    let rank = |p: &PathBuf| {
        let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        (DEFAULT_NAMES.iter().position(|d| *d == n).unwrap_or(DEFAULT_NAMES.len()), n.to_lowercase())
    };
    v.sort_by_key(rank);
    v
}

/// Some(true): the key needs a passphrase. None: not readable or a format
/// that is not known here.
pub fn is_encrypted(p: &Path) -> Option<bool> {
    let text = std::fs::read_to_string(p).ok()?;
    let first = text.lines().next()?.trim();
    if first == "-----BEGIN OPENSSH PRIVATE KEY-----" {
        // "openssh-key-v1\0", then the cipher name as SSH string ("none" = open).
        let body: String = text.lines().skip(1).take_while(|l| !l.starts_with("-----END")).collect();
        let raw = b64decode(body.trim())?;
        let rest = raw.strip_prefix(b"openssh-key-v1\0")?;
        let len = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        return Some(rest.get(4..4 + len)? != b"none");
    }
    if first == "-----BEGIN ENCRYPTED PRIVATE KEY-----" {
        return Some(true);
    }
    if first.starts_with("-----BEGIN ") && first.ends_with("PRIVATE KEY-----") {
        return Some(text.contains("Proc-Type: 4,ENCRYPTED"));
    }
    None
}

fn b64decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        acc = (acc << 6) | val(c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn decodes_base64() {
        assert_eq!(b64decode("aGFsbG8gd2VsdA==").unwrap(), b"hallo welt");
        assert_eq!(b64decode("YQ").unwrap(), b"a");
        assert!(b64decode("a!b").is_none());
    }

    /// Keys made with the system's ssh-keygen in a temporary folder.
    #[test]
    fn finds_keys_and_tells_protected_ones() {
        let dir = std::env::temp_dir().join(format!("challenger-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let gen = |name: &str, args: &[&str]| {
            let ok = Command::new("ssh-keygen").args(args).args(["-q", "-C", "test", "-f"]).arg(dir.join(name)).status().map(|s| s.success()).unwrap_or(false);
            assert!(ok, "ssh-keygen {name}");
        };
        gen("id_rsa", &["-t", "rsa", "-b", "2048", "-m", "PEM", "-N", ""]);
        gen("id_ed25519", &["-t", "ed25519", "-N", ""]);
        gen("homeassistant", &["-t", "ed25519", "-N", "geheim"]);
        gen("pem_geschuetzt", &["-t", "rsa", "-b", "2048", "-m", "PEM", "-N", "geheim"]);
        std::fs::write(dir.join("config"), "Host x\n").unwrap();
        std::fs::write(dir.join("known_hosts"), "x ssh-ed25519 AAAA\n").unwrap();
        let names: Vec<String> = list(&dir).iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect();
        assert_eq!(names, ["id_ed25519", "id_rsa", "homeassistant", "pem_geschuetzt"]);
        assert_eq!(is_encrypted(&dir.join("id_ed25519")), Some(false));
        assert_eq!(is_encrypted(&dir.join("id_rsa")), Some(false));
        assert_eq!(is_encrypted(&dir.join("homeassistant")), Some(true));
        assert_eq!(is_encrypted(&dir.join("pem_geschuetzt")), Some(true));
        assert_eq!(is_encrypted(&dir.join("config")), None);
        assert!(!is_private_key(&dir.join("id_ed25519.pub")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn expands_home() {
        let home = dirs::home_dir().unwrap();
        assert_eq!(expand("~/.ssh/id_rsa"), home.join(".ssh/id_rsa"));
        assert_eq!(expand(" /etc/x "), PathBuf::from("/etc/x"));
        assert_eq!(display(&home.join(".ssh/a")), "~/.ssh/a");
    }
}
