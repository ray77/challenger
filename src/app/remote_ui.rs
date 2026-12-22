//! Servers in the window: server manager ("Mit Server verbinden"), the
//! "Server, Images und USB" section of the navigation pane, server tabs (listing, new folder,
//! rename, delete, copy / paste, drag & drop from Finder) and the transfer
//! progress window. Network work runs in `crate::remote`; this file only
//! sends requests and shows the answers.

use super::*;
use crate::remote::{
    self,
    backend::{Error as RemoteError, RemoteEntry},
    config::{self, Auth, Proto, Server},
    conn::{Conn, ConnectOpts, Reply, Source, State},
    keychain, keys,
    transfer::{self, Kind as TransferKind, RemoteItem},
};

pub(super) struct ServerMgr {
    /// Index into `servers` of the entry shown; None = a new server.
    sel: Option<usize>,
    form: Server,
    port_text: String,
    password: String,
    save_pw: bool,
    error: Option<String>,
    /// Connection being established from this dialog.
    connecting: Option<u32>,
    /// Unknown SSH server: (key type, SHA256 fingerprint) – asks the user.
    trust: Option<(String, String)>,
    /// Path from an address like sftp://host/path, opened after connecting.
    open_path: Option<String>,
    focus: bool,
    /// Private keys found in ~/.ssh (for the key choice).
    keys: Vec<PathBuf>,
}

/// A request to a server whose answer changes the list.
pub(super) enum RemoteOp {
    /// New folder: select and rename it afterwards.
    Mkdir { conn: u32, token: u64, path: PathBuf },
    Rename { conn: u32, token: u64, to: PathBuf },
    Remove { conn: u32, token: u64 },
}

impl RemoteOp {
    fn is(&self, id: u32, tok: u64) -> bool {
        match self {
            RemoteOp::Mkdir { conn, token, .. } | RemoteOp::Rename { conn, token, .. } | RemoteOp::Remove { conn, token } => *conn == id && *token == tok,
        }
    }
}

fn new_server() -> Server {
    Server { proto: Proto::Sftp, port: 22, ..Default::default() }
}

pub(super) fn servers_file() -> PathBuf {
    config_dir_path().join("server.txt")
}

fn keychain_error(s: &Server, e: &str) -> String {
    if s.uses_key() {
        tf("Die Passphrase konnte nicht im Schlüsselbund gesichert werden: {}", &[&e])
    } else {
        tf("Das Passwort konnte nicht im Schlüsselbund gesichert werden: {}", &[&e])
    }
}

fn known_hosts_file() -> PathBuf {
    config_dir_path().join("known_hosts")
}

/// A server item as a list entry (path = virtual path, see `remote::vpath`).
fn remote_entry(conn: u32, dir: &str, e: RemoteEntry) -> Entry {
    Entry {
        path: remote::vpath(conn, &remote::join(dir, &e.name)),
        hidden: e.name.starts_with('.'),
        name: crate::mac::nfc(&e.name),
        is_dir: e.is_dir,
        size: e.size,
        modified: e.modified,
        created: None,
        cloud: fsops::Cloud::Local,
        link: if e.is_link { fsops::Link::Symlink } else { fsops::Link::None },
    }
}

/// Where a server file is put for opening: a folder per server and server folder,
/// so equal names from different folders don't overwrite each other.
fn open_cache_dir(c: &Conn, remote_path: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let clean = |v: &str| v.chars().map(|c| if c.is_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect::<String>();
    let key = match &c.source {
        Source::Server { server: s, .. } => format!("{}_{}_{}", s.user, s.host.trim(), s.port),
        Source::Image { spec, .. } => {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (spec.origin.path(), spec.partition).hash(&mut h);
            format!("image_{}_{:08x}", spec.origin.name(), h.finish() as u32)
        }
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    remote::parent(remote_path).unwrap_or_default().hash(&mut h);
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Challenger/remote")
        .join(clean(&key))
        .join(format!("{:016x}", h.finish()))
}

/// Key of the navigation pane's section "Server, Images und USB" in `expanded`.
pub(super) const MOUNTED: &str = "::mounted";

impl ChallengerApp {
    // ------------------------------------------------------------ state

    /// (connection, folder) of the active tab, if it shows a server.
    pub(super) fn remote_here(&self) -> Option<(u32, String)> {
        match &self.tab().loc {
            Loc::Remote { conn, path, .. } => Some((*conn, path.clone())),
            _ => None,
        }
    }

    pub(super) fn conn(&self, id: u32) -> Option<&Conn> {
        self.conns.iter().find(|c| c.id == id)
    }

    fn conn_mut(&mut self, id: u32) -> Option<&mut Conn> {
        self.conns.iter_mut().find(|c| c.id == id)
    }

    pub(super) fn remote_loc(&self, id: u32, path: String) -> Option<Loc> {
        let c = self.conn(id)?;
        let kind = match &c.source {
            Source::Server { .. } => RemoteKind::Server,
            Source::Image { spec, .. } if spec.origin.is_file() => RemoteKind::Image,
            Source::Image { .. } => RemoteKind::Device,
        };
        Some(Loc::Remote { conn: id, server: c.title(), path, kind })
    }

    /// The folder a connection opens with: its start folder or the server's home.
    fn conn_start(&self, id: u32) -> Option<String> {
        let c = self.conn(id)?;
        let State::Ready { home, .. } = &c.state else { return None };
        let start = c.start_dir();
        Some(if start.is_empty() {
            home.clone()
        } else if start.starts_with('/') {
            start.to_string()
        } else {
            remote::join(home, start)
        })
    }

    /// "sftp://user@host/path" for "Pfad kopieren".
    pub(super) fn remote_url(&self, conn: u32, path: &str) -> String {
        match self.conn(conn) {
            Some(c) => format!("{}{}", c.url(), path),
            None => path.to_string(),
        }
    }

    /// Server items for `paths` (virtual paths of the active tab).
    pub(super) fn remote_items(&self, paths: &[PathBuf]) -> Vec<RemoteItem> {
        let tab = self.tab();
        paths
            .iter()
            .filter_map(|p| {
                let (_, path) = remote::split_vpath(p)?;
                let e = tab.entries.iter().find(|e| &e.path == p);
                Some(RemoteItem {
                    path,
                    is_dir: e.map(|e| e.is_dir).unwrap_or(false),
                    is_link: e.map(|e| e.link == fsops::Link::Symlink).unwrap_or(false),
                    size: e.map(|e| e.size).unwrap_or(0),
                })
            })
            .collect()
    }

    /// The clipboard for the current selection (remembers server items).
    pub(super) fn make_clip(&self, cut: bool) -> Option<Clip> {
        let paths = self.selected_paths();
        if paths.is_empty() {
            return None;
        }
        let remote = self.remote_here().map(|(conn, _)| (conn, self.remote_items(&paths)));
        Some(Clip { paths, cut, remote })
    }

    // ------------------------------------------------------------ listing

    /// Asks the server for the tab's folder; the answer arrives in `poll_remote`.
    pub(super) fn reload_remote(&mut self, idx: usize) {
        let Loc::Remote { conn, path, .. } = self.tabs[idx].loc.clone() else { return };
        let vdir = remote::vpath(conn, &path);
        let tab = &mut self.tabs[idx];
        // Same folder again (refresh): keep showing it until the new list arrives.
        if !tab.entries.iter().all(|e| e.path.parent() == Some(vdir.as_path())) {
            tab.entries.clear();
        }
        match self.conns.iter_mut().find(|c| c.id == conn) {
            Some(c) if matches!(c.state, State::Ready { .. }) => tab.loading = Some(c.list(&path)),
            other => {
                let drive = other.is_some_and(|c| c.is_drive());
                tab.entries.clear();
                tab.loading = None;
                tab.error = Some(if drive { t("Das Laufwerk ist nicht mehr lesbar.") } else { t("Die Verbindung zum Server besteht nicht mehr.") }.into());
            }
        }
    }

    /// Answers from the servers (called every frame; the workers wake the UI).
    pub(super) fn poll_remote(&mut self) {
        let mut events = vec![];
        for c in &mut self.conns {
            for r in c.poll() {
                events.push((c.id, r));
            }
        }
        for (id, r) in events {
            match r {
                Reply::Connected { home, .. } => self.on_connected(id, home),
                Reply::Failed(e) => self.on_connect_failed(id, e),
                Reply::Listed { token, dir, result } => self.on_listed(id, token, &dir, result),
                Reply::Done { token, result } => self.on_done(id, token, result),
                Reply::Space(space) => {
                    if let Some(c) = self.conns.iter_mut().find(|c| c.id == id) {
                        c.space = space;
                    }
                }
            }
        }
    }

    fn on_connected(&mut self, id: u32, home: String) {
        let Some((drive, server)) = self.conn(id).map(|c| (c.is_drive(), c.server().cloned())) else { return };
        // Opened again to write: now what was dropped or pasted goes in.
        if let Some((_, put)) = self.put_when_open.take_if(|(i, _)| *i == id) {
            self.put_into(id, put.dir, put.clip);
        }
        // A drive opens in the tab only if it was asked for (an image with
        // several partitions shows the first one).
        if drive && self.drive_to_show.take_if(|d| *d == id).is_none() {
            return;
        }
        let mut open_path = None;
        if let Some(server) = server {
            if let Some(m) = self.server_mgr.take_if(|m| m.connecting == Some(id)) {
                if m.save_pw && !m.password.is_empty() {
                    if let Err(e) = keychain::set(&server, &m.password) {
                        self.error = Some(keychain_error(&server, &e));
                    }
                } else if !m.save_pw {
                    keychain::delete(&server);
                }
                open_path = m.open_path.filter(|p| !p.is_empty());
                self.remember_server(&server);
            }
        }
        if drive {
            open_path = self.drive_path.take();
        }
        let path = open_path.or_else(|| self.conn_start(id)).unwrap_or(home);
        if let Some(loc) = self.remote_loc(id, path) {
            self.navigate(loc);
        }
    }

    fn on_connect_failed(&mut self, id: u32, e: RemoteError) {
        let title = self.conn(id).map(|c| c.title()).unwrap_or_default();
        let drive = self.conn(id).is_some_and(|c| c.is_drive());
        self.put_when_open.take_if(|(i, _)| *i == id);
        self.conns.retain(|c| c.id != id);
        if let Some(m) = self.server_mgr.as_mut().filter(|m| m.connecting == Some(id)) {
            m.connecting = None;
            match e {
                RemoteError::UnknownHost { key_type, fingerprint, .. } => m.trust = Some((key_type, fingerprint)),
                // Only keys allowed (e.g. Home Assistant): switch the form over.
                RemoteError::KeyOnly => {
                    m.form.auth = Auth::Key;
                    m.password.clear();
                    m.error = Some(format!("{} {}", RemoteError::KeyOnly, t("Bei „Anmeldung“ ist jetzt „SSH-Schlüssel“ gewählt – Schlüssel auswählen (oder „Automatisch“ lassen) und erneut verbinden.")));
                }
                other => m.error = Some(other.to_string()),
            }
        } else if drive {
            self.error = Some(tf("\"{}\" konnte nicht geöffnet werden: {}", &[&title, &e]));
        } else if !matches!(e, RemoteError::Cancelled) {
            self.error = Some(tf("Verbindung zu \"{}\" fehlgeschlagen.\n{}", &[&title, &e]));
        }
    }

    fn on_listed(&mut self, id: u32, token: u64, dir: &str, result: Result<Vec<RemoteEntry>, RemoteError>) {
        let sort = self.sort;
        let show_hidden = self.show_hidden;
        let Some(i) = self.tabs.iter().position(|t| t.loading == Some(token) && matches!(&t.loc, Loc::Remote { conn, .. } if *conn == id)) else {
            return;
        };
        let tab = &mut self.tabs[i];
        tab.loading = None;
        match result {
            Ok(list) => {
                tab.error = None;
                tab.entries = list.into_iter().map(|e| remote_entry(id, dir, e)).filter(|e| show_hidden || !e.hidden).collect();
                sort_entries(&mut tab.entries, sort);
                let existing: HashSet<PathBuf> = tab.entries.iter().map(|e| e.path.clone()).collect();
                tab.selected.retain(|p| existing.contains(p));
            }
            Err(e) => {
                tab.entries.clear();
                tab.error = Some(tf("Auf \"{}\" kann nicht zugegriffen werden.\n{}", &[&dir, &e]));
            }
        }
        if let Some((paths, rename)) = tab.select_after.take() {
            let found: Vec<PathBuf> = paths.into_iter().filter(|p| tab.entries.iter().any(|e| &e.path == p)).collect();
            if let Some(first) = found.first().cloned() {
                tab.selected = found.iter().cloned().collect();
                tab.anchor = None;
                tab.cursor = None;
                self.scroll_to = Some(first.clone());
                if rename && i == self.active {
                    let text = remote::file_name(&remote::split_vpath(&first).map(|x| x.1).unwrap_or_default()).to_string();
                    self.rename = Some(Rename { path: first, text, focus: true });
                }
            }
        }
    }

    fn on_done(&mut self, id: u32, token: u64, result: Result<(), RemoteError>) {
        let Some(pos) = self.remote_ops.iter().position(|o| o.is(id, token)) else { return };
        let op = self.remote_ops.remove(pos);
        let select = match (&op, &result) {
            (RemoteOp::Mkdir { path, .. }, Ok(())) => Some((vec![path.clone()], true)),
            (RemoteOp::Rename { to, .. }, Ok(())) => Some((vec![to.clone()], false)),
            _ => None,
        };
        if let Err(e) = result {
            self.error = Some(match op {
                RemoteOp::Mkdir { .. } => tf("Der Ordner konnte nicht erstellt werden: {}", &[&e]),
                RemoteOp::Rename { .. } => tf("Umbenennen fehlgeschlagen: {}", &[&e]),
                RemoteOp::Remove { .. } => tf("Löschen fehlgeschlagen: {}", &[&e]),
            });
        }
        self.reload_conn_tabs(id, select);
    }

    /// Reloads every tab showing connection `id`; `select` is selected afterwards
    /// in the tab showing its folder (bool: and renamed).
    fn reload_conn_tabs(&mut self, id: u32, select: Option<(Vec<PathBuf>, bool)>) {
        for i in 0..self.tabs.len() {
            let Loc::Remote { conn, path, .. } = &self.tabs[i].loc else { continue };
            if *conn != id {
                continue;
            }
            let vdir = remote::vpath(id, path);
            if let Some((paths, rename)) = &select {
                if paths.iter().any(|p| p.parent() == Some(vdir.as_path())) {
                    self.tabs[i].select_after = Some((paths.clone(), *rename));
                }
            }
            self.reload(i);
        }
    }

    // ------------------------------------------------------------ actions

    /// Double-click / "Öffnen" on a server item: folders open in the tab,
    /// files are downloaded into the cache and opened with their program.
    /// False = not a server item.
    pub(super) fn remote_open(&mut self, path: &Path) -> bool {
        let Some((conn, rpath)) = remote::split_vpath(path) else { return false };
        let entry = self.tab().entries.iter().find(|e| e.path == path).cloned();
        let Some(e) = entry else { return true };
        if e.is_dir {
            if let Some(loc) = self.remote_loc(conn, rpath) {
                self.navigate(loc);
            }
            return true;
        }
        let Some(c) = self.conn(conn) else { return true };
        let dest = open_cache_dir(c, &rpath);
        if let Err(err) = std::fs::create_dir_all(&dest) {
            self.error = Some(tf("\"{}\" konnte nicht geöffnet werden: {}", &[&e.name, &err]));
            return true;
        }
        let item = RemoteItem { path: rpath, is_dir: false, is_link: e.link == fsops::Link::Symlink, size: e.size };
        self.start_transfer(conn, TransferKind::Download { items: vec![item], dest, cut: false, open_after: true, limit: None });
        true
    }

    /// Opens several server files: one download for all of them, then their apps get them together.
    pub(super) fn remote_open_all(&mut self, paths: &[PathBuf]) {
        let Some((conn, _)) = paths.iter().find_map(|p| remote::split_vpath(p)) else { return };
        let files: Vec<PathBuf> = self.tab().entries.iter().filter(|e| !e.is_dir && paths.contains(&e.path)).map(|e| e.path.clone()).collect();
        let mut by_folder: Vec<(PathBuf, Vec<RemoteItem>)> = vec![];
        for item in self.remote_items(&files) {
            let Some(c) = self.conn(conn) else { return };
            let dest = open_cache_dir(c, &item.path);
            match by_folder.iter_mut().find(|(d, _)| *d == dest) {
                Some((_, v)) => v.push(item),
                None => by_folder.push((dest, vec![item])),
            }
        }
        for (dest, items) in by_folder {
            if let Err(err) = std::fs::create_dir_all(&dest) {
                self.error = Some(tf("\"{}\" konnte nicht geöffnet werden: {}", &[&dest.display(), &err]));
                return;
            }
            self.start_transfer(conn, TransferKind::Download { items, dest, cut: false, open_after: true, limit: None });
        }
    }

    /// Downloads the selected server items into a local folder (context menu "Herunterladen").
    pub(super) fn remote_download_to(&mut self, dest: PathBuf) {
        let Some((conn, _)) = self.remote_here() else { return };
        let items = self.remote_items(&self.selected_paths());
        if !items.is_empty() {
            self.start_transfer(conn, TransferKind::Download { items, dest, cut: false, open_after: false, limit: None });
        }
    }

    pub(super) fn start_transfer(&mut self, conn: u32, kind: TransferKind) {
        let Some(c) = self.conn(conn) else {
            self.error = Some(t("Die Verbindung zum Server besteht nicht mehr.").into());
            return;
        };
        let job = transfer::start(conn, c.source.clone(), kind);
        self.transfers.push(job);
    }

    pub(super) fn remote_new_folder(&mut self, conn: u32, dir: &str) {
        let taken: HashSet<String> = self.tab().entries.iter().map(|e| e.name.clone()).collect();
        let name = remote::unique_name(&taken, t("Neuer Ordner"), false);
        let path = remote::join(dir, &name);
        if let Some(c) = self.conn_mut(conn) {
            let token = c.mkdir(&path);
            self.remote_ops.push(RemoteOp::Mkdir { conn, token, path: remote::vpath(conn, &path) });
        }
    }

    /// Inline rename of a server item; false = not a server item.
    pub(super) fn remote_rename(&mut self, from: &Path, new_name: &str) -> bool {
        let Some((conn, rfrom)) = remote::split_vpath(from) else { return false };
        if self.tab().entries.iter().any(|e| e.name == new_name) {
            self.error = Some(tf("In diesem Ordner gibt es bereits ein Element namens \"{}\".", &[&new_name]));
            return true;
        }
        let dir = remote::parent(&rfrom).unwrap_or_else(|| "/".into());
        let to = remote::join(&dir, new_name);
        if let Some(c) = self.conn_mut(conn) {
            let token = c.rename(&rfrom, &to);
            self.remote_ops.push(RemoteOp::Rename { conn, token, to: remote::vpath(conn, &to) });
        }
        true
    }

    /// Deletes server items (after the confirmation); false = not server items.
    pub(super) fn remote_delete(&mut self, paths: &[PathBuf]) -> bool {
        let Some((conn, _)) = paths.first().and_then(|p| remote::split_vpath(p)) else { return false };
        let items: Vec<(String, bool, bool)> = self.remote_items(paths).into_iter().map(|i| (i.path, i.is_dir, i.is_link)).collect();
        if let Some(c) = self.conn_mut(conn) {
            let token = c.remove(items);
            self.remote_ops.push(RemoteOp::Remove { conn, token });
        }
        true
    }

    /// "Einfügen" in a server folder.
    pub(super) fn remote_paste(&mut self, conn: u32, dir: String) {
        let Some(clip) = self.clip.clone() else { return };
        if self.put_into(conn, dir, clip.clone()) && clip.cut {
            self.clip = None;
        }
    }

    /// Files can be dropped and pasted on this connection (an image that is not open to write:
    /// Challenger asks first).
    pub(super) fn takes_files(&self, conn: u32) -> bool {
        self.conn(conn).is_some_and(|c| matches!(c.state, State::Ready { .. }) && (!c.read_only() || c.can_write()))
    }

    /// The open folder takes files.
    pub(super) fn can_put_here(&self) -> bool {
        match self.remote_here() {
            Some((conn, _)) => self.takes_files(conn),
            None => self.tab().loc.path().is_some(),
        }
    }

    /// Puts `clip` into a folder of a connection: uploads it from the Mac, or moves it on the same
    /// server. An image that is only read: asks whether to allow writing, then it goes on. False =
    /// not possible.
    pub(super) fn put_into(&mut self, conn: u32, dir: String, clip: Clip) -> bool {
        if self.conn(conn).is_some_and(|c| c.read_only()) {
            return self.ask_write_for(conn, dir, clip);
        }
        match clip.remote {
            None => {
                if !clip.paths.is_empty() {
                    self.start_transfer(conn, TransferKind::Upload { items: clip.paths, dest: dir, cut: clip.cut });
                }
            }
            Some((src, items)) if src == conn && clip.cut => {
                // The stored spelling, not the shown one (`Entry::name`). A folder that is not
                // open: the drive refuses a name that is taken there.
                let here = self.remote_here() == Some((conn, dir.clone()));
                let entries = self.tab().entries.iter().filter(|_| here);
                let mut taken: HashSet<String> = entries.filter_map(|e| Some(e.path.file_name()?.to_string_lossy().to_string())).collect();
                for it in items {
                    if remote::parent(&it.path).as_deref() == Some(dir.as_str()) {
                        continue;
                    }
                    let name = remote::unique_name(&taken, remote::file_name(&it.path), false);
                    taken.insert(name.clone());
                    let to = remote::join(&dir, &name);
                    if let Some(c) = self.conn_mut(conn) {
                        let token = c.rename(&it.path, &to);
                        self.remote_ops.push(RemoteOp::Rename { conn, token, to: remote::vpath(conn, &to) });
                    }
                }
            }
            Some((src, _)) => {
                self.error = Some(if src == conn {
                    t("Kopieren innerhalb eines Servers ist nicht möglich. Zum Verschieben \"Ausschneiden\" verwenden – oder zuerst auf den Mac kopieren.").into()
                } else {
                    t("Zwischen zwei Servern kann nicht direkt kopiert werden. Bitte zuerst auf den Mac kopieren.").into()
                });
                return false;
            }
        }
        true
    }

    /// "Einfügen" in a folder on the Mac with server items on the clipboard: download.
    /// False = the clipboard holds no server items.
    pub(super) fn paste_from_remote(&mut self, dir: &Path) -> bool {
        let Some(clip) = self.clip.take() else { return false };
        let Some((conn, items)) = clip.remote.clone() else {
            self.clip = Some(clip);
            return false;
        };
        self.start_transfer(conn, TransferKind::Download { items, dest: dir.to_path_buf(), cut: clip.cut, open_after: false, limit: None });
        if !clip.cut {
            self.clip = Some(clip);
        }
        true
    }

    /// While files are dragged over a server tab.
    pub(super) fn paint_upload_hint(&self, ctx: &egui::Context, content: Rect) {
        let Some((conn, _)) = self.remote_here() else { return };
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop_upload")));
        p.rect_filled(content.shrink(6.0), CornerRadius::same(8), ACCENT.gamma_multiply(0.18));
        p.rect_stroke(content.shrink(6.0), CornerRadius::same(8), Stroke::new(2.0_f32, ACCENT), StrokeKind::Inside);
        let Some(c) = self.conn(conn) else { return };
        let text = if c.is_drive() { tf("Zum Kopieren auf „{}“ loslassen", &[&c.title()]) } else { tf("Zum Hochladen auf \"{}\" loslassen", &[&c.title()]) };
        p.text(content.center(), Align2::CENTER_CENTER, text, FontId::proportional(16.0), c_text());
    }

    /// While files are dragged over a drive that cannot take them (a tape, an ISO …).
    pub(super) fn paint_read_only_hint(&self, ctx: &egui::Context, content: Rect) {
        let Some(c) = self.remote_here().and_then(|(id, _)| self.conn(id)) else { return };
        if !c.is_drive() || self.takes_files(c.id) {
            return;
        }
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop_upload")));
        p.rect_filled(content.shrink(6.0), CornerRadius::same(8), c_bg().gamma_multiply(0.8));
        p.text(content.center(), Align2::CENTER_CENTER, tf("„{}“ kann nur gelesen werden", &[&c.title()]), FontId::proportional(16.0), c_muted());
    }

    pub(super) fn disconnect(&mut self, id: u32) {
        self.stop_taking_out(id);
        self.conns.retain(|c| c.id != id);
        for j in self.transfers.iter().filter(|j| j.conn == id) {
            j.cancel();
        }
        self.remote_ops.retain(|o| !matches!(o, RemoteOp::Mkdir { conn, .. } | RemoteOp::Rename { conn, .. } | RemoteOp::Remove { conn, .. } if *conn == id));
        if self.clip.as_ref().and_then(|c| c.remote.as_ref()).is_some_and(|(c, _)| *c == id) {
            self.clip = None;
        }
        let gone = |l: &Loc| matches!(l, Loc::Remote { conn, .. } if *conn == id);
        for i in 0..self.tabs.len() {
            let tab = &mut self.tabs[i];
            tab.back.retain(|l| !gone(l));
            tab.fwd.retain(|l| !gone(l));
            if gone(&tab.loc) {
                tab.loc = Loc::ThisPc;
                tab.selected.clear();
                tab.loading = None;
                self.reload(i);
            }
        }
        if self.rename.as_ref().is_some_and(|r| remote::split_vpath(&r.path).is_some_and(|(c, _)| c == id)) {
            self.rename = None;
        }
    }

    // ------------------------------------------------------------ navigation pane

    /// "Server, Images und USB": everything that is not built into the Mac – connected servers,
    /// NAS, USB drives, mounted DMGs, images and drives opened in Challenger.
    pub(super) fn nav_mounted(&mut self, ui: &mut Ui, cur: &Loc) {
        let branch = self.nav_branch(ui, 0, Path::new(MOUNTED), false, t("Server, Images und USB"), icons::server);
        branch.row.context_menu(|ui| {
            if ui.button(t("Mit Server verbinden …")).clicked() {
                self.open_server_manager();
                ui.close();
            }
            if ui.button(t("Laufwerk mit Challenger lesen …")).clicked() {
                self.open_device_picker();
                ui.close();
            }
        });
        self.nav_inside(ui, branch, |this, ui| {
            this.nav_servers(ui, cur);
            this.nav_volumes(ui, cur, &[volumes::Kind::Network, volumes::Kind::External, volumes::Kind::Image]);
            this.nav_image_drives(ui, cur);
            if nav_row(ui, 1, None, false, t("Mit Server verbinden …"), |p, r| icons::plus(p, r, ACCENT)).1.clicked() {
                this.open_server_manager();
            }
        });
    }

    /// Server connections.
    fn nav_servers(&mut self, ui: &mut Ui, cur: &Loc) {
        let rows: Vec<(u32, String, bool, String)> = self
            .conns
            .iter()
            .filter(|c| !c.is_drive())
            .map(|c| (c.id, c.title(), matches!(c.state, State::Ready { .. }), c.url()))
            .collect();
        for (id, title, ready, url) in rows {
            let selected = matches!(cur, Loc::Remote { conn, .. } if *conn == id);
            let label = if ready { title.clone() } else { tf("{} (verbindet …)", &[&title]) };
            let (_, resp) = nav_row(ui, 1, None, selected, &label, |p, r| icons::server(p, r));
            if eject_button(ui, &resp, selected) {
                self.disconnect(id);
                return;
            }
            if let Some(dir) = self.conn_start(id).filter(|_| self.dnd_hover && self.takes_files(id)) {
                self.drop_zone(ui, resp.rect, nav_icon(resp.rect, 1), DropDest::Remote(id, dir));
            }
            let resp = resp.on_hover_text(&url);
            if resp.clicked() {
                if let Some(loc) = self.conn_start(id).and_then(|p| self.remote_loc(id, p)) {
                    self.pending.push(Action::Navigate(loc));
                }
            }
            resp.context_menu(|ui| {
                if ui.add_enabled(ready, egui::Button::new(t("Öffnen"))).clicked() {
                    if let Some(loc) = self.conn_start(id).and_then(|p| self.remote_loc(id, p)) {
                        self.pending.push(Action::Navigate(loc));
                    }
                    ui.close();
                }
                if ui.button(t("Adresse kopieren")).clicked() {
                    ui.ctx().copy_text(url.clone());
                    ui.close();
                }
                ui.separator();
                if ui.button(t("Trennen")).clicked() {
                    self.disconnect(id);
                    ui.close();
                }
            });
        }
    }

    // ------------------------------------------------------------ context menu

    pub(super) fn remote_item_menu(&mut self, resp: &egui::Response, path: &Path, is_dir: bool) {
        // Image drives: read-only, no address.
        let ro = self.read_only_here();
        resp.context_menu(|ui| {
            ui.set_min_width(220.0);
            if ui.button(egui::RichText::new(t("Öffnen")).strong()).clicked() {
                self.pending.push(Action::OpenAll(self.marked_files(Some(path))));
                ui.close();
            }
            if !is_dir && self.hex_here() && ui.button(t("Im HEX-Editor öffnen")).clicked() {
                self.open_hex(path);
                ui.close();
            }
            if let Some(dl) = dirs::download_dir() {
                if ui.button(t("In \"Downloads\" laden")).clicked() {
                    self.remote_download_to(dl);
                    ui.close();
                }
            }
            ui.separator();
            if ui.add_enabled(!ro, egui::Button::new(t("Ausschneiden")).shortcut_text("⌘-X")).clicked() {
                self.pending.push(Action::Cut);
                ui.close();
            }
            if ui.add(egui::Button::new(t("Kopieren")).shortcut_text("⌘-C")).clicked() {
                self.pending.push(Action::Copy);
                ui.close();
            }
            if ui.button(if ro { t("Pfad kopieren") } else { t("Adresse kopieren") }).clicked() {
                if let Some((conn, p)) = remote::split_vpath(path) {
                    ui.ctx().copy_text(self.remote_url(conn, &p));
                }
                ui.close();
            }
            if is_dir && ui.add_enabled(self.can_put_here() && self.can_paste(), egui::Button::new(t("Einfügen")).shortcut_text("⌘-V")).clicked() {
                if let Some((conn, p)) = remote::split_vpath(path) {
                    self.clip_from_pasteboard();
                    self.remote_paste(conn, p);
                }
                ui.close();
            }
            if ro {
                return;
            }
            ui.separator();
            ui.menu_button(t("Neu"), |ui| {
                if ui.button(t("Ordner")).clicked() {
                    self.pending.push(Action::NewFolder);
                    ui.close();
                }
            });
            ui.separator();
            if ui.add(egui::Button::new(t("Umbenennen")).shortcut_text("F2")).clicked() {
                self.pending.push(Action::Rename);
                ui.close();
            }
            if ui.add(egui::Button::new(t("Endgültig löschen")).shortcut_text(t("⌘-Rückschritt"))).clicked() {
                self.pending.push(Action::Delete(true));
                ui.close();
            }
        });
    }

    // ------------------------------------------------------------ transfers

    /// What happens when an upload / download ends (`progress` shows the running ones).
    pub(super) fn transfers_done(&mut self) {
        while let Some(i) = self.transfers.iter().position(|j| j.snapshot().finished) {
            let job = self.transfers.remove(i);
            self.transfer_done(job);
        }
    }

    fn transfer_done(&mut self, job: transfer::Job) {
        let p = job.snapshot();
        if let Some(err) = &p.error {
            if !job.cancelling() {
                self.error = Some(if job.upload { tf("Hochladen fehlgeschlagen: {}", &[err]) } else { tf("Herunterladen fehlgeschlagen: {}", &[err]) });
            }
        }
        if job.open_after {
            if p.error.is_none() {
                self.launch(p.created.iter().map(PathBuf::from).collect(), None);
            }
            return;
        }
        if job.upload {
            let created: Vec<PathBuf> = p.created.iter().map(|r| remote::vpath(job.conn, r)).collect();
            self.reload_conn_tabs(job.conn, (!created.is_empty()).then_some((created, false)));
            // "Ausschneiden" on the Mac: the originals went to the trash.
            for i in 0..self.tabs.len() {
                if matches!(self.tabs[i].loc, Loc::Dir(_)) {
                    self.reload(i);
                }
            }
        } else {
            let created: HashSet<PathBuf> = p.created.iter().map(PathBuf::from).collect();
            for i in 0..self.tabs.len() {
                if matches!(self.tabs[i].loc, Loc::Dir(_)) {
                    self.reload(i);
                    let tab = &mut self.tabs[i];
                    let here: HashSet<PathBuf> = tab.entries.iter().map(|e| e.path.clone()).filter(|p| created.contains(p)).collect();
                    if !here.is_empty() {
                        tab.selected = here;
                    }
                }
            }
            // Moved from the server: it is gone there now.
            self.reload_conn_tabs(job.conn, None);
        }
    }

    // ------------------------------------------------------------ server manager

    pub(super) fn open_server_manager(&mut self) {
        if self.server_mgr.is_some() {
            return;
        }
        self.server_mgr = Some(ServerMgr {
            sel: None,
            form: new_server(),
            port_text: "22".into(),
            password: String::new(),
            save_pw: true,
            error: None,
            connecting: None,
            trust: None,
            open_path: None,
            focus: true,
            keys: keys::list(&keys::ssh_dir()),
        });
        if !self.servers.is_empty() {
            self.mgr_select(Some(0));
        }
    }

    /// Opens the manager filled in from an address (sftp://user@host/path).
    pub(super) fn open_server_url(&mut self, url: &str) -> bool {
        let Some((server, path)) = config::from_url(url) else { return false };
        // Already connected: just go there.
        if let Some(id) = self.conns.iter().find(|c| c.server().is_some_and(|s| config::same(s, &server)) && matches!(c.state, State::Ready { .. })).map(|c| c.id) {
            let path = if path.is_empty() { self.conn_start(id).unwrap_or_else(|| "/".into()) } else { path };
            if let Some(loc) = self.remote_loc(id, path) {
                self.pending.push(Action::Navigate(loc));
            }
            return true;
        }
        self.server_mgr = None;
        self.open_server_manager();
        let saved = self.servers.iter().position(|s| config::same(s, &server));
        match saved {
            Some(i) => self.mgr_select(Some(i)),
            None => {
                self.mgr_select(None);
                let m = self.server_mgr.as_mut().unwrap();
                m.port_text = server.port.to_string();
                m.form = server;
            }
        }
        if let Some(m) = self.server_mgr.as_mut() {
            m.open_path = (!path.is_empty()).then_some(path);
        }
        true
    }

    fn mgr_select(&mut self, i: Option<usize>) {
        let form = i.and_then(|i| self.servers.get(i).cloned()).unwrap_or_else(new_server);
        // Only saved servers have a password in the keychain.
        let password = if i.is_some() { keychain::get(&form).unwrap_or_default() } else { String::new() };
        let Some(m) = self.server_mgr.as_mut() else { return };
        m.sel = i;
        m.port_text = form.port.to_string();
        m.form = form;
        m.password = password;
        m.save_pw = true;
        m.error = None;
        m.trust = None;
        m.open_path = None;
        m.focus = true;
    }

    /// Checks the form; Some(error) if something is missing.
    fn mgr_validate(&mut self) -> Option<String> {
        let m = self.server_mgr.as_mut()?;
        m.form.host = m.form.host.trim().to_string();
        if m.form.host.is_empty() {
            return Some(t("Bitte einen Server (Domain oder IP-Adresse) eingeben.").into());
        }
        match m.port_text.trim().parse::<u16>() {
            Ok(p) if p > 0 => m.form.port = p,
            _ => return Some(t("Der Port muss eine Zahl zwischen 1 und 65535 sein.").into()),
        }
        None
    }

    fn mgr_save(&mut self) {
        if let Some(e) = self.mgr_validate() {
            if let Some(m) = self.server_mgr.as_mut() {
                m.error = Some(e);
            }
            return;
        }
        let Some(m) = self.server_mgr.as_mut() else { return };
        let mut form = m.form.clone();
        let (pw, save_pw) = (m.password.clone(), m.save_pw);
        let idx = match m.sel {
            Some(i) if i < self.servers.len() => {
                // Server, user or protocol changed: the old keychain entry belongs to the old one.
                let old = self.servers[i].clone();
                if !config::same(&old, &form) {
                    keychain::delete(&old);
                }
                form.id = old.id;
                self.servers[i] = form.clone();
                i
            }
            _ => {
                form.id = self.servers.iter().map(|s| s.id).max().unwrap_or(0) + 1;
                self.servers.push(form.clone());
                self.servers.len() - 1
            }
        };
        let mut err = self.save_servers().err().map(|e| tf("Die Serverliste konnte nicht gesichert werden: {}", &[&e]));
        if save_pw && !pw.is_empty() {
            if let Err(e) = keychain::set(&form, &pw) {
                err = Some(keychain_error(&form, &e));
            }
        } else if !save_pw {
            keychain::delete(&form);
        }
        if let Some(m) = self.server_mgr.as_mut() {
            m.sel = Some(idx);
            m.form = form;
            m.error = err;
        }
    }

    fn mgr_delete(&mut self) {
        let Some(i) = self.server_mgr.as_ref().and_then(|m| m.sel) else { return };
        if i >= self.servers.len() {
            return;
        }
        let s = self.servers.remove(i);
        keychain::delete(&s);
        if let Err(e) = self.save_servers() {
            self.error = Some(tf("Die Serverliste konnte nicht gesichert werden: {}", &[&e]));
        }
        let next = if self.servers.is_empty() { None } else { Some(i.min(self.servers.len() - 1)) };
        self.mgr_select(next);
    }

    fn save_servers(&mut self) -> std::io::Result<()> {
        self.share_common();
        if self.screenshot.is_some() {
            return Ok(());
        }
        config::save(&servers_file(), &self.servers)
    }

    /// A server that was connected to is kept in the list (like "recent servers").
    fn remember_server(&mut self, s: &Server) {
        if self.servers.iter().any(|x| config::same(x, s)) {
            return;
        }
        let mut s = s.clone();
        s.id = self.servers.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        self.servers.push(s);
        let _ = self.save_servers();
    }

    fn mgr_connect(&mut self, accept_key: Option<String>) {
        if let Some(e) = self.mgr_validate() {
            if let Some(m) = self.server_mgr.as_mut() {
                m.error = Some(e);
            }
            return;
        }
        let Some(m) = self.server_mgr.as_ref() else { return };
        let form = m.form.clone();
        // Already connected to it: show that connection.
        if let Some(id) = self.conns.iter().find(|c| c.server().is_some_and(|s| config::same(s, &form)) && matches!(c.state, State::Ready { .. })).map(|c| c.id) {
            let path = m.open_path.clone().or_else(|| self.conn_start(id)).unwrap_or_else(|| "/".into());
            self.server_mgr = None;
            if let Some(loc) = self.remote_loc(id, path) {
                self.navigate(loc);
            }
            return;
        }
        let password = if m.password.is_empty() { keychain::get(&form).unwrap_or_default() } else { m.password.clone() };
        let id = self.next_conn;
        self.next_conn += 1;
        let opts = ConnectOpts { accept_key, known_hosts: known_hosts_file(), ..Default::default() };
        self.conns.push(Conn::start(id, form, password, opts));
        if let Some(m) = self.server_mgr.as_mut() {
            m.connecting = Some(id);
            m.error = None;
            m.trust = None;
        }
    }

    fn mgr_cancel_connect(&mut self) {
        if let Some(id) = self.server_mgr.as_mut().and_then(|m| m.connecting.take()) {
            self.conns.retain(|c| c.id != id);
        }
    }

    pub(super) fn server_manager(&mut self, ctx: &egui::Context) {
        let Some(m) = self.server_mgr.as_ref() else { return };
        let connecting = m.connecting.is_some();
        let trust = m.trust.clone();
        let mut select: Option<Option<usize>> = None;
        let mut act_connect = false;
        let mut act_save = false;
        let mut act_delete = false;
        let mut act_close = false;
        let mut act_trust = None;
        let mut act_cancel = false;
        let mut act_pick_key = false;
        let servers: Vec<String> = self.servers.iter().map(|s| s.title()).collect();
        let m = self.server_mgr.as_mut().unwrap();
        // Shade behind that also catches clicks, like the other dialogs (`modal`).
        let behind = shade(ctx, "srv_shade", egui::Order::Middle);
        let shown = window(ctx, t("Mit Server verbinden"))
            .id(egui::Id::new("server_mgr"))
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .fixed_size(vec2(660.0, 0.0))
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    // Saved servers
                    ui.vertical(|ui| {
                        ui.set_width(200.0);
                        ui.label(egui::RichText::new(t("Gespeicherte Server")).strong());
                        ui.add_space(4.0);
                        egui::Frame::new().stroke(Stroke::new(1.0_f32, c_border())).inner_margin(Margin::same(4)).show(ui, |ui| {
                            ui.set_width(190.0);
                            ui.set_min_height(250.0);
                            egui::ScrollArea::vertical().scroll_source(NO_DRAG_SCROLL).max_height(250.0).auto_shrink([false, true]).show(ui, |ui| {
                                if servers.is_empty() {
                                    ui.label(egui::RichText::new(t("Noch keine Server gespeichert.")).color(c_muted()).size(12.0));
                                }
                                for (i, name) in servers.iter().enumerate() {
                                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
                                    if m.sel == Some(i) {
                                        ui.painter().rect_filled(r, CornerRadius::same(3), c_sel());
                                    } else if resp.hovered() {
                                        ui.painter().rect_filled(r, CornerRadius::same(3), c_hover());
                                    }
                                    icons::server(ui.painter(), Rect::from_center_size(pos2(r.min.x + 14.0, r.center().y), vec2(16.0, 16.0)));
                                    ui.painter().with_clip_rect(r).text(pos2(r.min.x + 30.0, r.center().y), Align2::LEFT_CENTER, name, FontId::proportional(13.0), c_text());
                                    if resp.clicked() && !connecting {
                                        select = Some(Some(i));
                                    }
                                    if resp.double_clicked() && !connecting {
                                        act_connect = true;
                                    }
                                }
                            });
                        });
                        ui.add_space(6.0);
                        if ui.add_enabled(!connecting, egui::Button::new(t("+ Neuer Server"))).clicked() {
                            select = Some(None);
                        }
                    });
                    ui.add_space(10.0);
                    // Form
                    ui.vertical(|ui| {
                        ui.add_enabled_ui(!connecting && trust.is_none(), |ui| {
                            egui::Grid::new("srv_form").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                                let w = 300.0;
                                ui.label(t("Name"));
                                ui.add(egui::TextEdit::singleline(&mut m.form.name).desired_width(w).hint_text(egui::RichText::new(t("optional, z. B. Webserver")).color(c_muted())));
                                ui.end_row();
                                ui.label(t("Protokoll"));
                                let before = m.form.proto;
                                egui::ComboBox::from_id_salt("srv_proto").width(w).selected_text(m.form.proto.label()).show_ui(ui, |ui| {
                                    for p in Proto::ALL {
                                        ui.selectable_value(&mut m.form.proto, p, p.label());
                                    }
                                });
                                if m.form.proto != before && m.port_text.trim() == before.default_port().to_string() {
                                    m.port_text = m.form.proto.default_port().to_string();
                                }
                                ui.end_row();
                                ui.label(t("Server"));
                                let host = ui.add(egui::TextEdit::singleline(&mut m.form.host).desired_width(w).hint_text(egui::RichText::new(t("Domain oder IP-Adresse")).color(c_muted())));
                                if m.focus {
                                    host.request_focus();
                                    m.focus = false;
                                }
                                ui.end_row();
                                ui.label("Port");
                                ui.add(egui::TextEdit::singleline(&mut m.port_text).desired_width(70.0));
                                ui.end_row();
                                ui.label(t("Benutzer"));
                                ui.add(egui::TextEdit::singleline(&mut m.form.user).desired_width(w));
                                ui.end_row();
                                if m.form.proto == Proto::Sftp {
                                    ui.label(t("Anmeldung"));
                                    ui.horizontal(|ui| {
                                        let before = m.form.auth;
                                        ui.radio_value(&mut m.form.auth, Auth::Password, t("Passwort"));
                                        ui.add_space(12.0);
                                        ui.radio_value(&mut m.form.auth, Auth::Key, t("SSH-Schlüssel"));
                                        if m.form.auth != before {
                                            // A password is no passphrase (and the other way round).
                                            m.password.clear();
                                        }
                                    });
                                    ui.end_row();
                                }
                                let key = m.form.uses_key();
                                if key {
                                    ui.label(t("Schlüssel"));
                                    let auto = t("Automatisch (ssh-agent, ~/.ssh)");
                                    let chosen = keys::expand(&m.form.key);
                                    let text = if m.form.key.trim().is_empty() { auto.to_string() } else { keys::display(&chosen) };
                                    egui::ComboBox::from_id_salt("srv_key").width(w).selected_text(text).show_ui(ui, |ui| {
                                        if ui.selectable_label(m.form.key.trim().is_empty(), auto).clicked() {
                                            m.form.key.clear();
                                        }
                                        for k in &m.keys {
                                            let d = keys::display(k);
                                            if ui.selectable_label(!m.form.key.trim().is_empty() && chosen == *k, &d).clicked() {
                                                m.form.key = d;
                                            }
                                        }
                                        ui.separator();
                                        if ui.selectable_label(false, t("Andere Datei …")).clicked() {
                                            act_pick_key = true;
                                        }
                                    });
                                    ui.end_row();
                                }
                                ui.label(if key { t("Passphrase") } else { t("Passwort") });
                                let mut pw = egui::TextEdit::singleline(&mut m.password).password(true).desired_width(w);
                                if key {
                                    pw = pw.hint_text(egui::RichText::new(t("nur bei geschütztem Schlüssel")).color(c_muted()));
                                }
                                ui.add(pw);
                                ui.end_row();
                                ui.label("");
                                ui.checkbox(&mut m.save_pw, if key { t("Passphrase im Schlüsselbund sichern") } else { t("Passwort im Schlüsselbund sichern") });
                                ui.end_row();
                                ui.label(t("Startordner"));
                                ui.add(egui::TextEdit::singleline(&mut m.form.start_dir).desired_width(w).hint_text(egui::RichText::new(t("leer = Standardordner des Servers")).color(c_muted())));
                                ui.end_row();
                            });
                            ui.add_space(6.0);
                            let (note, warn) = match m.form.proto {
                                Proto::Sftp if m.form.auth == Auth::Key => (
                                    t("Anmeldung mit SSH-Schlüssel: Der öffentliche Schlüssel (.pub) muss auf dem Server in ~/.ssh/authorized_keys stehen. „Automatisch“ probiert die Schlüssel im ssh-agent und id_ed25519, id_ecdsa, id_rsa in ~/.ssh."),
                                    false,
                                ),
                                Proto::Sftp => (t("Verschlüsselt. Bietet der Server kein SFTP, verbindet Challenger automatisch per SCP."), false),
                                Proto::Ftp => (t("Achtung: FTP überträgt Passwort und Daten unverschlüsselt."), true),
                                Proto::Ftps => (t("FTP mit TLS-Verschlüsselung; das Zertifikat des Servers wird von macOS geprüft."), false),
                            };
                            ui.add(egui::Label::new(egui::RichText::new(note).size(12.0).color(if warn { Color32::from_rgb(230, 140, 30) } else { c_muted() })).wrap());
                        });
                    });
                });
                ui.add_space(8.0);
                if let Some((key_type, fp)) = &trust {
                    egui::Frame::new().stroke(Stroke::new(1.0_f32, Color32::from_rgb(232, 160, 0))).inner_margin(Margin::same(10)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(egui::RichText::new(tf("Der Server \"{}\" ist noch nicht bekannt.", &[&m.form.host])).strong());
                        ui.label(tf("Schlüssel ({}): {}", &[key_type, fp]));
                        ui.add(
                            egui::Label::new(egui::RichText::new(t("Nur verbinden, wenn dieser Fingerabdruck zum Server gehört (z. B. vom Anbieter oder Administrator). Er wird dann gespeichert und bei jeder Verbindung geprüft.")).size(12.0).color(c_muted()))
                                .wrap(),
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.add(egui::Button::new(egui::RichText::new(t("Vertrauen und verbinden")).color(Color32::WHITE)).fill(ACCENT)).clicked() {
                                act_trust = Some(fp.clone());
                            }
                            if ui.button(t("Abbrechen")).clicked() {
                                act_cancel = true;
                            }
                        });
                    });
                    ui.add_space(6.0);
                }
                if let Some(e) = &m.error {
                    ui.add(egui::Label::new(egui::RichText::new(e).color(Color32::from_rgb(230, 90, 70))).wrap());
                    ui.add_space(6.0);
                }
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!connecting && trust.is_none(), |ui| {
                        if ui.button(t("Sichern")).clicked() {
                            act_save = true;
                        }
                        if m.sel.is_some() && ui.button(t("Löschen")).clicked() {
                            act_delete = true;
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(egui::Button::new(t("Schließen")).min_size(vec2(90.0, 28.0))).clicked() {
                            act_close = true;
                        }
                        if connecting {
                            if ui.add(egui::Button::new(t("Abbrechen")).min_size(vec2(90.0, 28.0))).clicked() {
                                act_cancel = true;
                            }
                            ui.label(t("Verbinde …"));
                            ui.add(egui::Spinner::new().size(16.0));
                        } else if trust.is_none() {
                            let b = egui::Button::new(egui::RichText::new(t("Verbinden")).color(Color32::WHITE)).fill(ACCENT).min_size(vec2(100.0, 28.0));
                            if ui.add(b).clicked() {
                                act_connect = true;
                            }
                        }
                    });
                });
                if !connecting && trust.is_none() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    act_connect = true;
                }
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    if connecting || trust.is_some() {
                        act_cancel = true;
                    } else {
                        act_close = true;
                    }
                }
            });
        opens(ctx, &shown, Some(behind));
        if let Some(i) = select {
            self.mgr_select(i);
        }
        if act_pick_key {
            if let Some(p) = crate::mac::pick_file(t("SSH-Schlüssel auswählen (die private Datei, nicht .pub)"), &keys::ssh_dir()) {
                if let Some(m) = self.server_mgr.as_mut() {
                    // Picked the .pub by mistake: take the private key next to it.
                    let p = match p.extension() {
                        Some(e) if e == "pub" && p.with_extension("").is_file() => p.with_extension(""),
                        _ => p,
                    };
                    m.error = (!keys::is_private_key(&p)).then(|| tf("{} ist kein privater SSH-Schlüssel.", &[&keys::display(&p)]));
                    m.form.key = keys::display(&p);
                }
            }
        }
        if act_save {
            self.mgr_save();
        }
        if act_delete {
            self.mgr_delete();
        }
        if act_cancel {
            self.mgr_cancel_connect();
            if let Some(m) = self.server_mgr.as_mut() {
                m.trust = None;
            }
        }
        if let Some(fp) = act_trust {
            self.mgr_connect(Some(fp));
        } else if act_connect {
            self.mgr_connect(None);
        }
        if act_close {
            self.mgr_cancel_connect();
            self.server_mgr = None;
        }
    }

    /// Test aid: CHALLENGER_SERVER_TEST=sftp://user@127.0.0.1:port plus
    /// CHALLENGER_SERVER_TEST_PASS opens the manager filled in (password not
    /// saved; with CHALLENGER_SERVER_TEST_KEY=auto|file the key passphrase). CHALLENGER_SERVER_TEST_CONNECT=1 connects right away and – only
    /// for 127.0.0.1 – trusts the test server's key (=ask: shows the question).
    /// CHALLENGER_SERVER_TEST_DO="step;step…" then runs steps like the buttons:
    /// newfolder, select:NAME, copy, cut, paste, upload:LOCALPATH,
    /// download:LOCALDIR, rename:NEWNAME, delete, open:NAME.
    pub(super) fn server_test_aid(&mut self) {
        use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
        static DONE: AtomicBool = AtomicBool::new(false);
        static STEP: AtomicUsize = AtomicUsize::new(0);
        static IDLE: AtomicU32 = AtomicU32::new(0);
        // The steps (CHALLENGER_SERVER_TEST_DO) also run on a drive opened with
        // CHALLENGER_SHOT_IMAGE or picked after CHALLENGER_SHOT_DEVICES.
        let url = std::env::var("CHALLENGER_SERVER_TEST").ok();
        if url.is_none() && std::env::var_os("CHALLENGER_SHOT_IMAGE").is_none() && std::env::var_os("CHALLENGER_SHOT_DEVICES").is_none() {
            return;
        }
        let connect = std::env::var("CHALLENGER_SERVER_TEST_CONNECT").ok();
        if let Some(url) = url.filter(|_| !DONE.swap(true, Relaxed)) {
            self.open_server_url(&url);
            if let Some(m) = self.server_mgr.as_mut() {
                m.password = std::env::var("CHALLENGER_SERVER_TEST_PASS").unwrap_or_default();
                m.save_pw = false;
                // CHALLENGER_SERVER_TEST_KEY=auto|<key file>: log in with a key.
                if let Ok(k) = std::env::var("CHALLENGER_SERVER_TEST_KEY") {
                    m.form.auth = Auth::Key;
                    m.form.key = if k == "auto" { String::new() } else { k };
                }
            }
            if connect.is_some() {
                self.mgr_connect(None);
            }
        }
        // CHALLENGER_SERVER_TEST_PICK=1: opens the key file panel once (blocks until closed).
        static PICKED: AtomicBool = AtomicBool::new(false);
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let started = START.get_or_init(std::time::Instant::now).elapsed();
        // Not while the app is still starting: like a click, a moment later.
        if std::env::var_os("CHALLENGER_SERVER_TEST_PICK").is_some() && self.server_mgr.is_some() && started.as_secs() >= 2 && !PICKED.swap(true, Relaxed) {
            eprintln!("SERVER_TEST pick: open");
            let r = crate::mac::pick_file(t("SSH-Schlüssel auswählen (die private Datei, nicht .pub)"), &keys::ssh_dir());
            eprintln!("SERVER_TEST pick: {r:?}");
        }
        if connect.as_deref().is_some_and(|v| v != "ask") {
            let fp = self.server_mgr.as_ref().filter(|m| m.form.host == "127.0.0.1").and_then(|m| m.trust.as_ref()).map(|t| t.1.clone());
            if let Some(fp) = fp {
                self.mgr_connect(Some(fp));
            }
        }
        let Ok(script) = std::env::var("CHALLENGER_SERVER_TEST_DO") else { return };
        let Some((conn, dir)) = self.remote_here() else { return };
        let busy = self.tab().loading.is_some() || !self.mounting.is_empty() || self.put_when_open.is_some() || !self.transfers.is_empty() || !self.taking_out.is_empty() || !self.remote_ops.is_empty() || self.hex_busy();
        if busy {
            IDLE.store(0, Relaxed);
            return;
        }
        // A few quiet frames between steps, like a person clicking.
        if IDLE.fetch_add(1, Relaxed) < 15 {
            return;
        }
        IDLE.store(0, Relaxed);
        let steps: Vec<&str> = script.split(';').map(str::trim).filter(|s| !s.is_empty()).collect();
        let n = STEP.fetch_add(1, Relaxed);
        let Some(step) = steps.get(n) else { return };
        eprintln!("SERVER_TEST step {n}: {step}");
        let (cmd, arg) = step.split_once(':').unwrap_or((step, ""));
        let by_name = |app: &Self, name: &str| app.tab().entries.iter().find(|e| e.name == name).map(|e| e.path.clone());
        match cmd {
            "newfolder" => self.handle(Action::NewFolder),
            "select" => {
                if let Some(p) = by_name(self, arg) {
                    let tab = self.tab_mut();
                    tab.selected.clear();
                    tab.selected.insert(p);
                }
            }
            "copy" => self.handle(Action::Copy),
            "cut" => self.handle(Action::Cut),
            "paste" => self.handle(Action::Paste),
            "upload" => {
                self.clip = Some(Clip { paths: vec![PathBuf::from(arg)], cut: false, remote: None });
                self.handle(Action::Paste);
            }
            // "Einfügen" in this folder on the Mac.
            "download" => {
                let here = std::mem::replace(&mut self.tab_mut().loc, Loc::Dir(PathBuf::from(arg)));
                self.handle(Action::Paste);
                self.tab_mut().loc = here;
            }
            "rename" => {
                if self.rename.is_none() {
                    self.handle(Action::Rename);
                }
                if let Some(r) = self.rename.as_mut() {
                    r.text = arg.to_string();
                }
                self.commit_rename();
            }
            "delete" => {
                let paths = self.selected_paths();
                self.remote_delete(&paths);
            }
            // Another image drive; "yes" to "Schreiben erlauben".
            "drive" => {
                if let Some(loc) = self.image_drives().iter().find(|d| d.title == arg).and_then(|d| self.remote_loc(d.id, "/".into())) {
                    self.navigate(loc);
                }
            }
            "allow" => self.allow_write(),
            "hex" => {
                if let Some(p) = by_name(self, arg) {
                    self.open_hex(&p);
                }
            }
            "hexgo" | "hextext" | "hextype" | "hexsave" | "hexclose" => self.hex_test(cmd, arg),
            "open" => {
                if let Some(p) = by_name(self, arg) {
                    self.handle(Action::Open(p));
                }
            }
            other => eprintln!("SERVER_TEST unknown step {other} ({conn} {dir})"),
        }
    }
}
