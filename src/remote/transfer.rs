//! Downloads and uploads on a connection of their own, so browsing stays
//! responsive. Progress and cancelling follow `compress::Job`.

use super::backend::{Backend, Error};
use super::conn::{open, Source};
use crate::i18n::tf;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub total: u64,
    pub done: u64,
    pub files_total: usize,
    pub files_done: usize,
    /// Name of the file being transferred.
    pub current: String,
    pub finished: bool,
    pub error: Option<String>,
    /// Top-level items created at the destination (local paths or server paths).
    pub created: Vec<String>,
}

/// A remote item to download: path, folder?, link?, size.
#[derive(Clone, Debug)]
pub struct RemoteItem {
    pub path: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub size: u64,
}

pub enum Kind {
    /// Server → Mac. `open_after`: to open the files afterwards (the window does it), replacing older copies.
    /// `limit`: more bytes than this are refused before anything is written.
    Download { items: Vec<RemoteItem>, dest: PathBuf, cut: bool, open_after: bool, limit: Option<u64> },
    /// Mac → server.
    Upload { items: Vec<PathBuf>, dest: String, cut: bool },
}

pub struct Job {
    pub conn: u32,
    pub upload: bool,
    pub open_after: bool,
    pub started: std::time::Instant,
    state: Arc<Mutex<Progress>>,
    cancel: Arc<AtomicBool>,
}

impl Job {
    pub fn snapshot(&self) -> Progress {
        self.state.lock().unwrap().clone()
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn cancelling(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

pub fn start(conn: u32, source: Source, kind: Kind) -> Job {
    let state = Arc::new(Mutex::new(Progress::default()));
    let cancel = Arc::new(AtomicBool::new(false));
    let upload = matches!(kind, Kind::Upload { .. });
    let open_after = matches!(kind, Kind::Download { open_after: true, .. });
    let (st, c) = (state.clone(), cancel.clone());
    std::thread::Builder::new()
        .name("transfer".into())
        .spawn(move || {
            let r = open(&source).and_then(|mut b| run(b.as_mut(), kind, &st, &c));
            let mut p = st.lock().unwrap();
            if let Err(e) = r {
                p.error = Some(e.to_string());
            }
            p.finished = true;
            drop(p);
            crate::mac::wake_ui();
        })
        .expect("thread");
    Job { conn, upload, open_after, started: std::time::Instant::now(), state, cancel }
}

enum Step {
    LocalDir(PathBuf),
    RemoteDir(String),
    Get { from: String, to: PathBuf, size: u64 },
    Put { from: PathBuf, to: String, size: u64 },
}

fn run(b: &mut dyn Backend, kind: Kind, st: &Mutex<Progress>, cancel: &AtomicBool) -> Result<(), Error> {
    let mut steps = vec![];
    let mut created = vec![];
    match &kind {
        Kind::Download { items, dest, open_after, .. } => {
            for it in items {
                let name = local_name(super::file_name(&it.path));
                let target = if *open_after {
                    let t = dest.join(&name);
                    let _ = std::fs::remove_file(&t);
                    t
                } else {
                    crate::fsops::unique_target(dest, &name)
                };
                created.push(target.to_string_lossy().to_string());
                plan_download(b, it, &target, &mut steps, cancel)?;
            }
        }
        Kind::Upload { items, dest, .. } => {
            let mut taken: HashSet<String> = b.list(dest)?.into_iter().map(|e| e.name).collect();
            for p in items {
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let unique = super::unique_name(&taken, &name, true);
                taken.insert(unique.clone());
                let target = super::join(dest, &unique);
                created.push(target.clone());
                plan_upload(p, &target, &mut steps)?;
            }
        }
    }
    {
        let mut p = st.lock().unwrap();
        p.files_total = steps.iter().filter(|s| matches!(s, Step::Get { .. } | Step::Put { .. })).count();
        p.total = steps.iter().map(|s| if let Step::Get { size, .. } | Step::Put { size, .. } = s { *size } else { 0 }).sum();
    }
    if let Kind::Download { limit: Some(limit), .. } = &kind {
        let total = st.lock().unwrap().total;
        if total > *limit {
            let (total, limit) = (crate::fsops::size_human(total), crate::fsops::size_human(*limit));
            return Err(Error::Other(tf("Zum Herausziehen ist das zu groß ({}, höchstens {}). Mit „Kopieren“ und „Einfügen“ geht es.", &[&total, &limit])));
        }
    }
    let mut base = 0u64;
    for step in steps {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        match step {
            Step::LocalDir(d) => std::fs::create_dir_all(&d).map_err(|e| Error::Other(tf("\"{}\": {}", &[&d.display(), &e])))?,
            Step::RemoteDir(d) => b.mkdir(&d)?,
            Step::Get { from, to, size } => {
                st.lock().unwrap().current = crate::mac::nfc(super::file_name(&from));
                let mut f = std::fs::File::create(&to).map_err(|e| Error::Other(tf("\"{}\": {}", &[&to.display(), &e])))?;
                let r = b.download(&from, &mut f, &mut |n| {
                    st.lock().unwrap().done = base + n;
                    !cancel.load(Ordering::Relaxed)
                });
                if let Err(e) = r {
                    drop(f);
                    let _ = std::fs::remove_file(&to);
                    return Err(e);
                }
                base += size;
                let mut p = st.lock().unwrap();
                p.files_done += 1;
                p.done = base;
            }
            Step::Put { from, to, size } => {
                st.lock().unwrap().current = crate::fsops::shown_name(&from);
                let mut f = std::fs::File::open(&from).map_err(|e| Error::Other(tf("\"{}\": {}", &[&from.display(), &e])))?;
                let r = b.upload(&mut f, size, &to, &mut |n| {
                    st.lock().unwrap().done = base + n;
                    !cancel.load(Ordering::Relaxed)
                });
                if let Err(e) = r {
                    let _ = b.remove_file(&to);
                    return Err(e);
                }
                if let (Some(stored), Some(c)) = (b.stored_as(), created.iter_mut().find(|c| **c == to)) {
                    *c = stored;
                }
                base += size;
                let mut p = st.lock().unwrap();
                p.files_done += 1;
                p.done = base;
            }
        }
    }
    // Moving ("Ausschneiden"): remove the originals only after everything arrived.
    match &kind {
        Kind::Download { items, cut: true, .. } => {
            for it in items {
                super::backend::remove_tree(b, &it.path, it.is_dir && !it.is_link)?;
            }
        }
        Kind::Upload { items, cut: true, .. } => {
            for p in items {
                crate::fsops::move_to_trash(p).map_err(|e| Error::Other(e.to_string()))?;
            }
        }
        _ => {}
    }
    st.lock().unwrap().created = created;
    Ok(())
}

/// The name on the Mac. A damaged image may hold names that would lead out of the folder.
fn local_name(name: &str) -> String {
    match name {
        "" | "." | ".." => "_".into(),
        n => n.replace(['/', '\0'], "-"),
    }
}

fn plan_download(b: &mut dyn Backend, it: &RemoteItem, target: &Path, steps: &mut Vec<Step>, cancel: &AtomicBool) -> Result<(), Error> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    if !it.is_dir {
        steps.push(Step::Get { from: it.path.clone(), to: target.to_path_buf(), size: it.size });
        return Ok(());
    }
    steps.push(Step::LocalDir(target.to_path_buf()));
    // A link to a folder is copied as the folder it points to, but not followed further down.
    for e in b.list(&it.path)? {
        let child = RemoteItem { path: super::join(&it.path, &e.name), is_dir: e.is_dir && !e.is_link, is_link: e.is_link, size: e.size };
        if e.is_dir && e.is_link {
            continue;
        }
        plan_download(b, &child, &target.join(local_name(&e.name)), steps, cancel)?;
    }
    Ok(())
}

fn plan_upload(p: &Path, target: &str, steps: &mut Vec<Step>) -> Result<(), Error> {
    let meta = std::fs::symlink_metadata(p).map_err(|e| Error::Other(tf("\"{}\": {}", &[&p.display(), &e])))?;
    if meta.file_type().is_symlink() {
        // Links: upload what they point to if it is a file; skip linked folders (loops).
        match std::fs::metadata(p) {
            Ok(m) if m.is_file() => steps.push(Step::Put { from: p.to_path_buf(), to: target.to_string(), size: m.len() }),
            _ => {}
        }
        return Ok(());
    }
    if meta.is_file() {
        steps.push(Step::Put { from: p.to_path_buf(), to: target.to_string(), size: meta.len() });
        return Ok(());
    }
    if meta.is_dir() {
        steps.push(Step::RemoteDir(target.to_string()));
        let mut kids: Vec<PathBuf> = std::fs::read_dir(p).map_err(|e| Error::Other(e.to_string()))?.flatten().map(|e| e.path()).collect();
        kids.sort();
        for k in kids {
            let name = k.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if name == ".DS_Store" {
                continue;
            }
            plan_upload(&k, &super::join(target, &name), steps)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::backend::{Progress as Report, RemoteEntry, Result};

    /// A drive whose only folder holds files with names that lead out of it.
    struct Evil;

    impl Backend for Evil {
        fn kind(&self) -> &'static str {
            "Image"
        }
        fn home(&mut self) -> Result<String> {
            Ok("/".into())
        }
        fn list(&mut self, _dir: &str) -> Result<Vec<RemoteEntry>> {
            let file = |name: &str| RemoteEntry { name: name.into(), is_dir: false, is_link: false, size: 4, modified: None };
            Ok(vec![file("../../out.txt"), file(".."), file("/etc/x"), file("good.txt")])
        }
        fn mkdir(&mut self, _: &str) -> Result<()> {
            Ok(())
        }
        fn rename(&mut self, _: &str, _: &str) -> Result<()> {
            Ok(())
        }
        fn remove_file(&mut self, _: &str) -> Result<()> {
            Ok(())
        }
        fn remove_dir(&mut self, _: &str) -> Result<()> {
            Ok(())
        }
        fn download(&mut self, _: &str, out: &mut dyn std::io::Write, _: Report) -> Result<()> {
            out.write_all(b"data").map_err(|e| Error::Other(e.to_string()))
        }
        fn upload(&mut self, _: &mut dyn std::io::Read, _: u64, _: &str, _: Report) -> Result<()> {
            Ok(())
        }
        fn alive(&mut self) -> bool {
            true
        }
    }

    fn take(dest: &Path, limit: Option<u64>) -> Result<Vec<String>> {
        let items = vec![RemoteItem { path: "/Disk".into(), is_dir: true, is_link: false, size: 0 }];
        let state = Mutex::new(Progress::default());
        run(&mut Evil, Kind::Download { items, dest: dest.into(), cut: false, open_after: false, limit }, &state, &AtomicBool::new(false))?;
        let created = state.lock().unwrap().created.clone();
        Ok(created)
    }

    #[test]
    fn stays_in_the_folder() {
        let dir = std::env::temp_dir().join(format!("challenger-transfer-{}", std::process::id()));
        let dest = dir.join("a/b");
        std::fs::create_dir_all(&dest).unwrap();
        assert!(take(&dest, Some(15)).is_err(), "16 bytes are over the limit");
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0);
        assert_eq!(take(&dest, Some(16)).unwrap(), [dest.join("Disk").to_string_lossy()]);
        let mut names: Vec<String> = std::fs::read_dir(dest.join("Disk")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        names.sort();
        assert_eq!(names, ["-etc-x", "..-..-out.txt", "_", "good.txt"]);
        assert!(!dir.join("out.txt").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
