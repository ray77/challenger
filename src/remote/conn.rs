//! One open connection: a worker thread owns the protocol session and
//! answers requests (list, new folder, rename, delete) through channels.
//! A lost connection is re-established once before a request fails.
//!
//! A connection reads from a server or from a volume of a disk image
//! (`Source`); an image is shown as a drive, not as a server.

use super::backend::{remove_tree, Backend, Error, RemoteEntry, Result};
use super::config::{Proto, Server};
use super::image::{ImageBackend, ImageSpec, Volume};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

#[derive(Clone, Debug, Default)]
pub struct ConnectOpts {
    /// SHA256 fingerprint the user accepted for an unknown SSH server.
    pub accept_key: Option<String>,
    /// Challenger's own known_hosts file.
    pub known_hosts: PathBuf,
    /// SCP even when SFTP is available (tests).
    pub force_scp: bool,
    /// Folder with the usual key files; None = ~/.ssh (`keys::ssh_dir`).
    pub ssh_dir: Option<PathBuf>,
    /// ssh-agent socket; None = $SSH_AUTH_SOCK.
    pub agent_sock: Option<PathBuf>,
}

/// What a connection reads from.
#[derive(Clone)]
pub enum Source {
    Server {
        server: Server,
        /// Kept in memory only, for transfer connections and reconnects.
        password: String,
        opts: ConnectOpts,
    },
    /// A volume of a disk image, read-only, shown as a drive.
    Image { spec: ImageSpec, volume: Volume },
}

impl Source {
    pub fn server(server: Server, password: String, opts: ConnectOpts) -> Source {
        Source::Server { server, password, opts }
    }
}

/// Opens a new session (also used by transfer jobs).
pub fn open(src: &Source) -> Result<Box<dyn Backend>> {
    match src {
        Source::Server { server, password, opts } => open_server(server, password, opts),
        Source::Image { spec, volume } if super::c64::is_kind(&volume.kind) => {
            let opened = if spec.writable() {
                super::c64::C64Backend::open_writable(&spec.origin.path())
            } else {
                spec.disk.bytes().and_then(super::c64::C64Backend::open)
            };
            opened.map(|b| Box::new(b) as Box<dyn Backend>).map_err(|e| Error::Other(e.to_string()))
        }
        Source::Image { spec, .. } => match ImageBackend::open(spec) {
            Ok(b) => Ok(Box::new(b)),
            Err(e) => Err(Error::Other(e.to_string())),
        },
    }
}

pub fn open_server(s: &Server, password: &str, o: &ConnectOpts) -> Result<Box<dyn Backend>> {
    match s.proto {
        Proto::Sftp => {
            let opt = super::ssh::Options {
                accept_key: o.accept_key.as_deref(),
                own_known_hosts: &o.known_hosts,
                force_scp: o.force_scp,
                ssh_dir: o.ssh_dir.as_deref(),
                agent_sock: o.agent_sock.as_deref(),
            };
            Ok(Box::new(super::ssh::connect(s, password, &opt)?))
        }
        Proto::Ftp | Proto::Ftps => Ok(Box::new(super::ftp::connect(s, password)?)),
    }
}

pub enum Req {
    List { token: u64, dir: String },
    Mkdir { token: u64, path: String },
    Rename { token: u64, from: String, to: String },
    /// (path, is_dir, is_link)
    Remove { token: u64, items: Vec<(String, bool, bool)> },
}

#[derive(Debug)]
pub enum Reply {
    Connected { kind: &'static str, home: String, space: Option<(u64, u64)> },
    Failed(Error),
    Listed { token: u64, dir: String, result: Result<Vec<RemoteEntry>> },
    Done { token: u64, result: Result<()> },
    /// Bytes in all and free of a drive, after a listing (changes on a
    /// writable image).
    Space(Option<(u64, u64)>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Connecting,
    Ready { kind: &'static str, home: String },
    Failed(Error),
}

pub struct Conn {
    pub id: u32,
    pub source: Source,
    pub state: State,
    /// Bytes in all and free (image drives).
    pub space: Option<(u64, u64)>,
    tx: Option<Sender<Req>>,
    rx: Receiver<Reply>,
    next_token: u64,
}

impl Conn {
    pub fn start(id: u32, server: Server, password: String, opts: ConnectOpts) -> Conn {
        Conn::open(id, Source::server(server, password, opts))
    }

    pub fn open(id: u32, source: Source) -> Conn {
        let (tx, req_rx) = channel::<Req>();
        let (reply_tx, rx) = channel::<Reply>();
        let src = source.clone();
        std::thread::Builder::new()
            .name(format!("conn-{id}"))
            .spawn(move || worker(src, req_rx, reply_tx))
            .expect("thread");
        Conn { id, source, state: State::Connecting, space: None, tx: Some(tx), rx, next_token: 1 }
    }

    pub fn server(&self) -> Option<&Server> {
        match &self.source {
            Source::Server { server, .. } => Some(server),
            Source::Image { .. } => None,
        }
    }

    /// An image volume: shown as a drive under "Dieser Rechner".
    pub fn is_drive(&self) -> bool {
        matches!(self.source, Source::Image { .. })
    }

    /// Nothing can be changed: image volumes, unless the image was opened to
    /// write and the volume's filesystem is one Challenger writes.
    pub fn read_only(&self) -> bool {
        match &self.source {
            Source::Image { spec, volume } => !(spec.writable() && super::image::writable_kind(&volume.kind)),
            Source::Server { .. } => false,
        }
    }

    /// An image file with a filesystem Challenger writes: it can be opened to write.
    pub fn can_write(&self) -> bool {
        matches!(&self.source, Source::Image { spec, volume } if spec.origin.is_file() && super::image::writable_kind(&volume.kind))
    }

    /// Name in the navigation pane, tabs and messages.
    pub fn title(&self) -> String {
        match &self.source {
            Source::Server { server, .. } => server.title(),
            Source::Image { spec, volume } => match (&volume.label, volume.partition) {
                (Some(l), _) => l.clone(),
                (None, Some(i)) => format!("{} ({})", crate::mac::nfc(&spec.origin.name()), i + 1),
                (None, None) => crate::mac::nfc(&spec.origin.name()),
            },
        }
    }

    /// "sftp://user@host" before a path ("Adresse kopieren"); empty for drives.
    pub fn url(&self) -> String {
        match &self.source {
            Source::Server { server, .. } => server.url(),
            Source::Image { .. } => String::new(),
        }
    }

    /// The start folder set for the server ("" = its home).
    pub fn start_dir(&self) -> &str {
        match &self.source {
            Source::Server { server, .. } => server.start_dir.trim(),
            Source::Image { .. } => "",
        }
    }

    fn send(&mut self, make: impl FnOnce(u64) -> Req) -> u64 {
        let token = self.next_token;
        self.next_token += 1;
        if let Some(tx) = &self.tx {
            let _ = tx.send(make(token));
        }
        token
    }

    pub fn list(&mut self, dir: &str) -> u64 {
        let dir = dir.to_string();
        self.send(|token| Req::List { token, dir })
    }
    pub fn mkdir(&mut self, path: &str) -> u64 {
        let path = path.to_string();
        self.send(|token| Req::Mkdir { token, path })
    }
    pub fn rename(&mut self, from: &str, to: &str) -> u64 {
        let (from, to) = (from.to_string(), to.to_string());
        self.send(|token| Req::Rename { token, from, to })
    }
    pub fn remove(&mut self, items: Vec<(String, bool, bool)>) -> u64 {
        self.send(|token| Req::Remove { token, items })
    }

    /// Replies that arrived since the last call; keeps `state` up to date.
    pub fn poll(&mut self) -> Vec<Reply> {
        let mut out = vec![];
        while let Ok(r) = self.rx.try_recv() {
            match &r {
                Reply::Connected { kind, home, space } => {
                    self.state = State::Ready { kind, home: home.clone() };
                    self.space = *space;
                }
                Reply::Failed(e) => self.state = State::Failed(e.clone()),
                _ => {}
            }
            out.push(r);
        }
        out
    }

    /// Blocks until the next reply (tests).
    #[cfg(test)]
    pub fn wait(&mut self) -> Option<Reply> {
        let r = self.rx.recv().ok()?;
        match &r {
            Reply::Connected { kind, home, space } => {
                self.state = State::Ready { kind, home: home.clone() };
                self.space = *space;
            }
            Reply::Failed(e) => self.state = State::Failed(e.clone()),
            _ => {}
        }
        Some(r)
    }

    pub fn kind(&self) -> &'static str {
        match &self.state {
            State::Ready { kind, .. } => kind,
            _ => "",
        }
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        // Closing the channel ends the worker (and its session).
        self.tx = None;
    }
}

fn handle(b: &mut dyn Backend, req: &Req) -> Reply {
    match req {
        Req::List { token, dir } => Reply::Listed { token: *token, dir: dir.clone(), result: b.list(dir) },
        Req::Mkdir { token, path } => Reply::Done { token: *token, result: b.mkdir(path) },
        Req::Rename { token, from, to } => Reply::Done { token: *token, result: b.rename(from, to) },
        Req::Remove { token, items } => {
            let mut result = Ok(());
            for (path, is_dir, is_link) in items {
                if let Err(e) = remove_tree(b, path, *is_dir && !*is_link) {
                    result = Err(e);
                    break;
                }
            }
            Reply::Done { token: *token, result }
        }
    }
}

fn failed(r: &Reply) -> Option<&Error> {
    match r {
        Reply::Listed { result: Err(e), .. } | Reply::Done { result: Err(e), .. } => Some(e),
        _ => None,
    }
}

fn worker(source: Source, rx: Receiver<Req>, tx: Sender<Reply>) {
    let wake = crate::mac::wake_ui;
    let mut b = match open(&source) {
        Ok(b) => b,
        Err(e) => {
            let _ = tx.send(Reply::Failed(e));
            wake();
            return;
        }
    };
    let home = b.home().unwrap_or_else(|_| "/".into());
    let _ = tx.send(Reply::Connected { kind: b.kind(), home, space: b.space() });
    wake();
    for req in rx {
        let mut reply = handle(b.as_mut(), &req);
        // Connection gone (server timeout, network change): reconnect once and retry.
        if failed(&reply).is_some_and(|e| !matches!(e, Error::Auth | Error::Cancelled)) && !b.alive() {
            match open(&source) {
                Ok(nb) => {
                    b = nb;
                    reply = handle(b.as_mut(), &req);
                }
                Err(e) => {
                    reply = match req {
                        Req::List { token, dir } => Reply::Listed { token, dir, result: Err(e) },
                        Req::Mkdir { token, .. } | Req::Rename { token, .. } | Req::Remove { token, .. } => Reply::Done { token, result: Err(e) },
                    }
                }
            }
        }
        let listed = matches!(reply, Reply::Listed { .. });
        if tx.send(reply).is_err() {
            break;
        }
        if listed && matches!(source, Source::Image { .. }) && tx.send(Reply::Space(b.space())).is_err() {
            break;
        }
        wake();
    }
}
