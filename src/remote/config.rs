//! Saved servers ("server.txt" in the settings folder). Never the password:
//! that one is in the keychain (see `keychain`).

use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Proto {
    /// SFTP; SCP when the server offers no SFTP.
    #[default]
    Sftp,
    Ftp,
    /// FTP with explicit TLS (AUTH TLS).
    Ftps,
}

impl Proto {
    pub const ALL: [Proto; 3] = [Proto::Sftp, Proto::Ftp, Proto::Ftps];

    pub fn key(self) -> &'static str {
        match self {
            Proto::Sftp => "sftp",
            Proto::Ftp => "ftp",
            Proto::Ftps => "ftps",
        }
    }
    pub fn from_key(k: &str) -> Option<Self> {
        Proto::ALL.into_iter().find(|p| p.key() == k)
    }
    pub fn default_port(self) -> u16 {
        match self {
            Proto::Sftp => 22,
            Proto::Ftp | Proto::Ftps => 21,
        }
    }
    /// Shown in the server manager.
    pub fn label(self) -> &'static str {
        match self {
            Proto::Sftp => crate::i18n::t("SFTP (SCP als Ersatz)"),
            Proto::Ftp => "FTP",
            Proto::Ftps => crate::i18n::t("FTPS (FTP mit TLS)"),
        }
    }
}

/// How to log in to an SFTP / SCP server (FTP always uses the password).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Auth {
    #[default]
    Password,
    /// SSH key: the file in `Server::key`, or automatically (ssh-agent and the
    /// usual files in ~/.ssh) when that is empty.
    Key,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Server {
    pub id: u32,
    /// Display name; empty = "user@host".
    pub name: String,
    pub proto: Proto,
    /// Domain or IP address.
    pub host: String,
    pub port: u16,
    pub user: String,
    /// Folder to open after connecting; empty = the server's start folder.
    pub start_dir: String,
    pub auth: Auth,
    /// Private key file ("~/…" allowed); empty = automatic.
    pub key: String,
}

impl Server {
    /// Logs in with an SSH key (only SFTP / SCP can).
    pub fn uses_key(&self) -> bool {
        self.proto == Proto::Sftp && self.auth == Auth::Key
    }

    pub fn title(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.trim().to_string();
        }
        if self.user.is_empty() {
            self.host.clone()
        } else {
            format!("{}@{}", self.user, self.host)
        }
    }

    /// "sftp://user@host:port" (port only when it is not the default).
    pub fn url(&self) -> String {
        let port = if self.port == self.proto.default_port() { String::new() } else { format!(":{}", self.port) };
        let user = if self.user.is_empty() { String::new() } else { format!("{}@", self.user) };
        format!("{}://{user}{}{port}", self.proto.key(), self.host)
    }
}

/// "sftp://user@host:port/path" (also ftp://, ftps://, scp:// = SFTP) → server
/// and path. Without a scheme nothing is recognised.
pub fn from_url(url: &str) -> Option<(Server, String)> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    let proto = match scheme.to_ascii_lowercase().as_str() {
        "sftp" | "ssh" | "scp" => Proto::Sftp,
        "ftp" => Proto::Ftp,
        "ftps" | "ftpes" => Proto::Ftps,
        _ => return None,
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let (user, hostport) = match authority.rsplit_once('@') {
        Some((u, h)) => (u.split(':').next().unwrap_or("").to_string(), h),
        None => (String::new(), authority),
    };
    // [v6::addr]:port or host:port
    let (host, port) = if let Some(r) = hostport.strip_prefix('[') {
        let (h, after) = r.split_once(']')?;
        (h.to_string(), after.strip_prefix(':').and_then(|p| p.parse().ok()))
    } else {
        match hostport.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(p.parse().ok()?)),
            None => (hostport.to_string(), None),
        }
    };
    if host.is_empty() {
        return None;
    }
    let port = port.unwrap_or(proto.default_port());
    Some((Server { proto, host, port, user, ..Default::default() }, path.to_string()))
}

/// Same server (protocol, host, port, user)?
pub fn same(a: &Server, b: &Server) -> bool {
    a.proto == b.proto && a.host.trim().eq_ignore_ascii_case(b.host.trim()) && a.port == b.port && a.user == b.user
}

/// Reads blocks of "key=value" lines, each starting with "[server]".
pub fn parse(text: &str) -> Vec<Server> {
    let mut out: Vec<Server> = vec![];
    let mut cur: Option<Server> = None;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim() == "[server]" {
            out.extend(cur.take());
            cur = Some(Server::default());
            continue;
        }
        let (Some(s), Some((k, v))) = (cur.as_mut(), line.split_once('=')) else { continue };
        match k.trim() {
            "id" => s.id = v.trim().parse().unwrap_or(0),
            "name" => s.name = v.to_string(),
            "proto" => s.proto = Proto::from_key(v.trim()).unwrap_or_default(),
            "host" => s.host = v.trim().to_string(),
            "port" => s.port = v.trim().parse().unwrap_or(0),
            "user" => s.user = v.to_string(),
            "dir" => s.start_dir = v.to_string(),
            "auth" => s.auth = if v.trim() == "key" { Auth::Key } else { Auth::Password },
            "key" => s.key = v.trim().to_string(),
            _ => {}
        }
    }
    out.extend(cur);
    // Ids are unique and not 0; a missing port gets the protocol's default.
    let mut next = out.iter().map(|s| s.id).max().unwrap_or(0) + 1;
    let mut seen = std::collections::HashSet::new();
    for s in &mut out {
        if s.id == 0 || !seen.insert(s.id) {
            s.id = next;
            seen.insert(next);
            next += 1;
        }
        if s.port == 0 {
            s.port = s.proto.default_port();
        }
    }
    out.retain(|s| !s.host.is_empty());
    out
}

pub fn render(list: &[Server]) -> String {
    let clean = |v: &str| v.replace(['\n', '\r'], " ");
    let mut out = String::new();
    for s in list {
        out.push_str("[server]\n");
        out.push_str(&format!("id={}\n", s.id));
        out.push_str(&format!("name={}\n", clean(&s.name)));
        out.push_str(&format!("proto={}\n", s.proto.key()));
        out.push_str(&format!("host={}\n", clean(s.host.trim())));
        out.push_str(&format!("port={}\n", s.port));
        out.push_str(&format!("user={}\n", clean(&s.user)));
        out.push_str(&format!("dir={}\n", clean(&s.start_dir)));
        if s.auth == Auth::Key {
            out.push_str("auth=key\n");
            out.push_str(&format!("key={}\n", clean(s.key.trim())));
        }
        out.push('\n');
    }
    out
}

pub fn load(file: &Path) -> Vec<Server> {
    std::fs::read_to_string(file).map(|t| parse(&t)).unwrap_or_default()
}

pub fn save(file: &Path, list: &[Server]) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(file, render(list))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let list = vec![
            Server { id: 1, name: "Web".into(), proto: Proto::Sftp, host: "example.org".into(), port: 2222, user: "anna".into(), start_dir: "/var/www".into(), ..Default::default() },
            Server { id: 2, proto: Proto::Ftps, host: "ftp.example.org".into(), port: 21, user: "bob = x".into(), ..Default::default() },
            Server { id: 3, name: "Home Assistant".into(), host: "homeassistant.local".into(), port: 22, user: "root".into(), auth: Auth::Key, key: "~/.ssh/ha".into(), ..Default::default() },
            Server { id: 4, host: "h".into(), port: 22, auth: Auth::Key, ..Default::default() },
        ];
        assert!(list[2].uses_key() && !list[1].uses_key());
        assert_eq!(parse(&render(&list)), list);
    }

    #[test]
    fn repairs_ids_ports_and_drops_empty_hosts() {
        let text = "[server]\nhost=a\nproto=ftp\n[server]\nid=5\nhost=b\n[server]\nid=5\nhost=c\nport=x\n[server]\nname=leer\n";
        let l = parse(text);
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].port, 21);
        let ids: std::collections::HashSet<u32> = l.iter().map(|s| s.id).collect();
        assert_eq!(ids.len(), 3);
        assert!(!ids.contains(&0));
        assert_eq!(l[2].port, 22);
    }

    #[test]
    fn parses_urls() {
        let (s, p) = from_url("sftp://anna@example.org:2222/var/www").unwrap();
        assert_eq!((s.proto, s.user.as_str(), s.host.as_str(), s.port, p.as_str()), (Proto::Sftp, "anna", "example.org", 2222, "/var/www"));
        let (s, p) = from_url("FTP://ftp.example.org").unwrap();
        assert_eq!((s.proto, s.user.as_str(), s.port, p.as_str()), (Proto::Ftp, "", 21, ""));
        let (s, _) = from_url("ftps://bob:geheim@[::1]:990/").unwrap();
        assert_eq!((s.proto, s.user.as_str(), s.host.as_str(), s.port), (Proto::Ftps, "bob", "::1", 990));
        assert!(from_url("/Users/anna").is_none());
        assert!(from_url("http://example.org").is_none());
        assert!(from_url("sftp://host:x").is_none());
        assert!(same(&from_url("sftp://a@H").unwrap().0, &from_url("sftp://a@h:22").unwrap().0));
    }

    #[test]
    fn titles_and_urls() {
        let s = Server { id: 1, proto: Proto::Sftp, host: "h".into(), port: 22, user: "u".into(), ..Default::default() };
        assert_eq!(s.title(), "u@h");
        assert_eq!(s.url(), "sftp://u@h");
        let f = Server { proto: Proto::Ftp, port: 2121, host: "h".into(), ..s.clone() };
        assert_eq!(f.url(), "ftp://u@h:2121");
    }
}
