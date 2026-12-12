//! FTP and FTPS (explicit TLS, certificates checked by macOS).

use super::backend::{pump, Backend, Error, Progress, RemoteEntry, Result};
use super::config::{Proto, Server};
use std::io::{Read, Write};
use std::str::FromStr;
use std::time::Duration;
use suppaftp::list::{File as FtpFile, ListParser};
use suppaftp::native_tls::TlsConnector;
use suppaftp::types::FileType;
use suppaftp::{FtpError, NativeTlsConnector, NativeTlsFtpStream, Status};

pub struct Ftp {
    s: NativeTlsFtpStream,
    tls: bool,
    /// Server understands MLSD (None = not tried yet).
    mlsd: Option<bool>,
}

fn map(e: FtpError) -> Error {
    match e {
        FtpError::ConnectionError(io) => Error::Connect(io.to_string()),
        FtpError::SecureError(s) => Error::Tls(s),
        FtpError::UnexpectedResponse(r) if r.status == Status::NotLoggedIn => Error::Auth,
        FtpError::UnexpectedResponse(r) => {
            let body = String::from_utf8_lossy(&r.body).trim().to_string();
            Error::Other(if body.is_empty() { format!("{:?}", r.status) } else { body })
        }
        other => Error::Other(other.to_string()),
    }
}

pub fn connect(s: &Server, password: &str) -> Result<Ftp> {
    let tcp = super::ssh::tcp_connect(&s.host, s.port)?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(60)));
    let mut ftp = NativeTlsFtpStream::connect_with_stream(tcp).map_err(map)?;
    // Servers behind NAT announce their private address for passive data
    // connections: use the address we reached them under.
    ftp.set_passive_nat_workaround(true);
    let tls = s.proto == Proto::Ftps;
    if tls {
        let ctx = TlsConnector::new().map_err(|e| Error::Tls(e.to_string()))?;
        ftp = ftp.into_secure(NativeTlsConnector::from(ctx), s.host.trim()).map_err(|e| match map(e) {
            Error::Other(m) => Error::Tls(m),
            other => other,
        })?;
    }
    let user = if s.user.is_empty() { "anonymous" } else { s.user.as_str() };
    ftp.login(user, password).map_err(map)?;
    ftp.transfer_type(FileType::Binary).map_err(map)?;
    Ok(Ftp { s: ftp, tls, mlsd: None })
}

impl Ftp {
    fn raw_list(&mut self) -> Result<Vec<FtpFile>> {
        if self.mlsd != Some(false) {
            match self.s.mlsd(None) {
                Ok(lines) => {
                    self.mlsd = Some(true);
                    return Ok(lines.iter().filter_map(|l| ListParser::parse_mlsd(l).ok()).collect());
                }
                Err(e @ FtpError::ConnectionError(_)) => return Err(map(e)),
                Err(e) if self.mlsd == Some(true) => return Err(map(e)),
                Err(_) => self.mlsd = Some(false),
            }
        }
        let lines = self.s.list(None).map_err(map)?;
        Ok(lines.iter().filter_map(|l| FtpFile::from_str(l).ok()).collect())
    }
}

impl Backend for Ftp {
    fn kind(&self) -> &'static str {
        if self.tls {
            "FTPS"
        } else {
            "FTP"
        }
    }

    fn home(&mut self) -> Result<String> {
        self.s.pwd().map_err(map)
    }

    fn list(&mut self, dir: &str) -> Result<Vec<RemoteEntry>> {
        // Change into the folder first: LIST with a path breaks on many
        // servers when the path contains spaces.
        self.s.cwd(dir).map_err(map)?;
        let files = self.raw_list()?;
        let mut out = vec![];
        for f in files {
            let name = f.name().to_string();
            if name == "." || name == ".." || name.is_empty() {
                continue;
            }
            let is_link = f.is_symlink();
            let mut is_dir = f.is_directory();
            if is_link {
                // Does the link lead to a folder? Try to change into it.
                is_dir = self.s.cwd(super::join(dir, &name)).is_ok();
                if is_dir {
                    self.s.cwd(dir).map_err(map)?;
                }
            }
            out.push(RemoteEntry { name, is_dir, is_link, size: if is_dir { 0 } else { f.size() as u64 }, modified: Some(f.modified()) });
        }
        Ok(out)
    }

    fn mkdir(&mut self, path: &str) -> Result<()> {
        self.s.mkdir(path).map_err(map)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        self.s.rename(from, to).map_err(map)
    }

    fn remove_file(&mut self, path: &str) -> Result<()> {
        self.s.rm(path).map_err(map)
    }

    fn remove_dir(&mut self, path: &str) -> Result<()> {
        self.s.rmdir(path).map_err(map)
    }

    fn download(&mut self, remote: &str, out: &mut dyn Write, progress: Progress) -> Result<()> {
        let mut st = self.s.retr_as_stream(remote).map_err(map)?;
        pump(&mut st, out, None, progress)?;
        st.finish().map_err(map)
    }

    fn upload(&mut self, input: &mut dyn Read, _size: u64, remote: &str, progress: Progress) -> Result<()> {
        let mut st = self.s.put_with_stream(remote).map_err(map)?;
        pump(input, &mut st, None, progress)?;
        st.finish().map_err(map)
    }

    fn alive(&mut self) -> bool {
        self.s.noop().is_ok()
    }
}
