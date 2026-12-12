//! One open server connection: a worker thread owns the protocol session and
//! answers requests (list, new folder, rename, delete) through channels.
//! A lost connection is re-established once before a request fails.

use super::backend::{remove_tree, Backend, Error, RemoteEntry, Result};
use super::config::{Proto, Server};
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

/// Opens a new protocol session (also used by transfer jobs).
pub fn open(s: &Server, password: &str, o: &ConnectOpts) -> Result<Box<dyn Backend>> {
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
    Connected { kind: &'static str, home: String },
    Failed(Error),
    Listed { token: u64, dir: String, result: Result<Vec<RemoteEntry>> },
    Done { token: u64, result: Result<()> },
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Connecting,
    Ready { kind: &'static str, home: String },
    Failed(Error),
}

pub struct Conn {
    pub id: u32,
    pub server: Server,
    /// Kept in memory only, for transfer connections and reconnects.
    pub password: String,
    pub opts: ConnectOpts,
    pub state: State,
    tx: Option<Sender<Req>>,
    rx: Receiver<Reply>,
    next_token: u64,
}

impl Conn {
    pub fn start(id: u32, server: Server, password: String, opts: ConnectOpts) -> Conn {
        let (tx, req_rx) = channel::<Req>();
        let (reply_tx, rx) = channel::<Reply>();
        let (s, p, o) = (server.clone(), password.clone(), opts.clone());
        std::thread::Builder::new()
            .name(format!("server-{id}"))
            .spawn(move || worker(s, p, o, req_rx, reply_tx))
            .expect("thread");
        Conn { id, server, password, opts, state: State::Connecting, tx: Some(tx), rx, next_token: 1 }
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
                Reply::Connected { kind, home } => self.state = State::Ready { kind, home: home.clone() },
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
            Reply::Connected { kind, home } => self.state = State::Ready { kind, home: home.clone() },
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

fn worker(server: Server, password: String, opts: ConnectOpts, rx: Receiver<Req>, tx: Sender<Reply>) {
    let wake = crate::mac::wake_ui;
    let mut b = match open(&server, &password, &opts) {
        Ok(b) => b,
        Err(e) => {
            let _ = tx.send(Reply::Failed(e));
            wake();
            return;
        }
    };
    let home = b.home().unwrap_or_else(|_| "/".into());
    let _ = tx.send(Reply::Connected { kind: b.kind(), home });
    wake();
    for req in rx {
        let mut reply = handle(b.as_mut(), &req);
        // Connection gone (server timeout, network change): reconnect once and retry.
        if failed(&reply).is_some_and(|e| !matches!(e, Error::Auth | Error::Cancelled)) && !b.alive() {
            match open(&server, &password, &opts) {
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
        if tx.send(reply).is_err() {
            break;
        }
        wake();
    }
}
