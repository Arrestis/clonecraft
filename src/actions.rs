//! Planning and carrying out the clean-up. Nothing here runs without a plan the person has seen.
use crate::config::*;
use crate::dups::ScanResult;
use crate::parse;
use crate::scan::{flat, Progress};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Trash,
    Delete,
    Quarantine,
    MoveDuplicate,
    Organize,
    Rename,
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Trash => "Recycle Bin",
            Kind::Delete => "Delete",
            Kind::Quarantine => "Quarantine",
            Kind::MoveDuplicate => "Move duplicate",
            Kind::Organize => "Organize",
            Kind::Rename => "Rename",
        }
    }
    pub fn removes(self) -> bool {
        matches!(self, Kind::Trash | Kind::Delete | Kind::Quarantine | Kind::MoveDuplicate)
    }
}

#[derive(Clone, Debug)]
pub struct Step {
    pub kind: Kind,
    pub from: PathBuf,
    pub to: Option<PathBuf>,
    pub size: u64,
    pub module: Module,
    group: Option<usize>,
    modified: Option<std::time::SystemTime>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Done,
    Skipped,
    Failed,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Record {
    pub time: String,
    pub action: &'static str,
    pub module: Module,
    pub from: String,
    pub to: String,
    pub size: u64,
    pub status: Status,
    pub detail: String,
    #[serde(skip)]
    pub kind: Option<Kind>,
}

#[derive(Clone, Debug, Default)]
pub struct Outcome {
    pub records: Vec<Record>,
    /// Bytes freed for good.
    pub freed: u64,
    /// Bytes in the Recycle Bin, freed once it's emptied.
    pub in_trash: u64,
    pub movies_changed: bool,
    pub tv_changed: bool,
}
impl Outcome {
    pub fn count(&self, s: Status) -> usize {
        self.records.iter().filter(|r| r.status == s).count()
    }
}

pub fn plan(cfg: &Config, r: &ScanResult) -> Result<Vec<Step>, String> {
    let need = |s: &str, what: &str| {
        let p = PathBuf::from(s.trim());
        if p.is_absolute() {
            Ok(p)
        } else {
            Err(format!("Choose a full path for the {what} folder."))
        }
    };
    let (kind, base) = match (cfg.mode, cfg.delete_to) {
        (Mode::Delete, DeleteTo::Trash) => (Kind::Trash, None),
        (Mode::Delete, DeleteTo::Permanent) => (Kind::Delete, None),
        (Mode::Delete, DeleteTo::Quarantine) => (Kind::Quarantine, Some(need(&cfg.quarantine_dir, "quarantine")?)),
        (Mode::Consolidate, _) => (Kind::MoveDuplicate, Some(need(&cfg.review_dir, "duplicates")?)),
    };
    let mut steps = vec![];
    let doomed = r.doomed();
    let mut seen: HashSet<&Path> = HashSet::new();
    for (gi, g) in r.groups.iter().enumerate() {
        for f in g.files.iter().filter(|f| !f.keep && doomed.contains_key(f.path.as_path())) {
            if seen.insert(&f.path) {
                steps.push(Step { kind, from: f.path.clone(), to: base.as_ref().map(|b| mirror(b, &f.path)), size: f.size, module: g.module, group: Some(gi), modified: Some(f.modified) });
            }
        }
    }
    if cfg.rename_special {
        for n in r.names.iter().filter(|n| n.apply && !n.folder && !doomed.contains_key(n.path.as_path())) {
            let ext = n.path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            steps.push(Step { kind: Kind::Rename, from: n.path.clone(), to: Some(n.path.with_file_name(format!("{}{ext}", n.suggestion))), size: 0, module: Module::Movies, group: None, modified: None });
        }
    }
    if cfg.mode == Mode::Consolidate && cfg.organize {
        let mut placed: HashSet<&Path> = HashSet::new();
        for g in r.groups.iter().filter(|g| g.module != Module::Files) {
            let dir = match g.module {
                Module::Movies => need(&cfg.movies_dir, "movies")?.join(parse::safe_name(&g.folder)),
                _ => need(&cfg.tv_dir, "TV shows")?.join(parse::safe_name(&g.folder)).join(if g.season == 0 { "Specials".to_string() } else { format!("Season {:02}", g.season) }),
            };
            for f in g.files.iter().filter(|f| f.keep) {
                if f.path.parent().map(flat) != Some(flat(&dir)) && placed.insert(&f.path) {
                    steps.push(Step { kind: Kind::Organize, from: f.path.clone(), to: Some(dir.join(f.path.file_name().unwrap_or_default())), size: f.size, module: g.module, group: None, modified: Some(f.modified) });
                }
            }
        }
    }
    Ok(steps)
}

/// D:\Films\a.mkv -> base\D\Films\a.mkv, so it's clear where everything came from.
fn mirror(base: &Path, p: &Path) -> PathBuf {
    let mut out = base.to_path_buf();
    for c in p.components() {
        match c {
            Component::Prefix(x) => out.push(x.as_os_str().to_string_lossy().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect::<String>().trim_matches('_')),
            Component::Normal(x) => out.push(x),
            _ => {}
        }
    }
    out
}

pub fn execute(steps: &[Step], r: &ScanResult, pr: &Progress) -> Outcome {
    pr.set("Cleaning up", steps.len() as u64);
    let mut out = Outcome::default();
    // Where renamed files are now.
    let mut moved: HashMap<PathBuf, PathBuf> = HashMap::new();
    for s in steps {
        if pr.cancelled() {
            record(&mut out, s, &s.from, None, Status::Skipped, "stopped by you".into());
            continue;
        }
        pr.note(s.from.display().to_string());
        let from = moved.get(&s.from).cloned().unwrap_or_else(|| s.from.clone());
        let (status, to, detail) = match perform(s, &from, r) {
            Ok(Done::Yes(to, d)) => (Status::Done, to, d),
            Ok(Done::Skip(d)) => (Status::Skipped, None, d),
            Err(e) => (Status::Failed, None, e),
        };
        if status == Status::Done {
            match s.kind {
                Kind::Trash => out.in_trash += s.size,
                Kind::Delete => out.freed += s.size,
                _ => {}
            }
            if let Some(t) = &to {
                moved.insert(s.from.clone(), t.clone());
            }
            if parse::is_video(&s.from) {
                match s.module {
                    Module::Movies => out.movies_changed = true,
                    Module::Tv => out.tv_changed = true,
                    Module::Files => {
                        if parse::looks_like_tv(&s.from) {
                            out.tv_changed = true
                        } else {
                            out.movies_changed = true
                        }
                    }
                }
            }
        }
        record(&mut out, s, &from, to, status, detail);
        pr.done.fetch_add(1, Relaxed);
    }
    out
}

fn record(out: &mut Outcome, s: &Step, from: &Path, to: Option<PathBuf>, status: Status, detail: String) {
    out.records.push(Record {
        time: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        action: s.kind.label(),
        module: s.module,
        from: from.display().to_string(),
        to: to.map(|t| t.display().to_string()).unwrap_or_default(),
        size: s.size,
        status,
        detail,
        kind: Some(s.kind),
    });
}

enum Done {
    Yes(Option<PathBuf>, String),
    Skip(String),
}

fn unchanged(p: &Path, size: u64, modified: std::time::SystemTime) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && m.len() == size && m.modified().ok() == Some(modified))
}

/// The hard safeguard: a copy may only go while another, kept, unchanged and physically separate
/// copy from the same group is really on disk at this moment.
fn safe_to_remove(s: &Step, r: &ScanResult) -> Result<(), String> {
    let Some(g) = s.group.and_then(|i| r.groups.get(i)) else { return Err("not part of a duplicate group".into()) };
    let Some(me) = g.files.iter().find(|f| f.path == s.from) else { return Err("not part of a duplicate group".into()) };
    if me.keep {
        return Err("marked to keep".into());
    }
    if !s.modified.is_some_and(|m| unchanged(&s.from, s.size, m)) {
        return Err("changed or gone since the scan".into());
    }
    let other = g.files.iter().any(|f| f.keep && f.path != s.from && unchanged(&f.path, f.size, f.modified) && matches!(same_file::is_same_file(&f.path, &s.from), Ok(false)));
    if other {
        Ok(())
    } else {
        Err("last remaining copy, so it was kept".into())
    }
}

fn perform(s: &Step, from: &Path, r: &ScanResult) -> Result<Done, String> {
    if s.kind.removes() {
        if let Err(e) = safe_to_remove(s, r) {
            return Ok(Done::Skip(e));
        }
    }
    match s.kind {
        Kind::Trash => trash::delete(from).map(|_| Done::Yes(None, String::new())).map_err(|e| format!("could not move to the Recycle Bin, so it was left in place ({e})")),
        Kind::Delete => std::fs::remove_file(from).map(|_| Done::Yes(None, String::new())).map_err(|e| e.to_string()),
        Kind::Quarantine | Kind::MoveDuplicate => {
            let to = s.to.clone().ok_or("no destination")?;
            let to = move_file(from, &to).map_err(|e| e.to_string())?;
            Ok(Done::Yes(Some(to), String::new()))
        }
        Kind::Organize | Kind::Rename => {
            if !from.is_file() {
                return Ok(Done::Skip("no longer there".into()));
            }
            let mut to = s.to.clone().ok_or("no destination")?;
            if s.kind == Kind::Organize {
                // It may have been renamed a moment ago.
                to = to.with_file_name(from.file_name().unwrap_or_default());
            }
            let side = sidecars(from);
            let to = move_file(from, &to).map_err(|e| e.to_string())?;
            let (old, new) = (stem(from), stem(&to));
            let mut extra = 0;
            for f in side {
                let tail = f.file_name().unwrap_or_default().to_string_lossy()[old.len()..].to_string();
                extra += move_file(&f, &to.with_file_name(format!("{new}{tail}"))).is_ok() as usize;
            }
            Ok(Done::Yes(Some(to), if extra > 0 { format!("with {}", crate::count(extra, "companion file")) } else { String::new() }))
        }
    }
}

fn stem(p: &Path) -> String {
    p.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// Subtitles, artwork and info files that belong to a video: same name, different ending.
fn sidecars(p: &Path) -> Vec<PathBuf> {
    let start = format!("{}.", stem(p));
    let dash = format!("{}-", stem(p));
    std::fs::read_dir(p.parent().unwrap_or(Path::new(".")))
        .map(|d| {
            d.flatten()
                .map(|e| e.path())
                .filter(|f| f != p && f.extension().is_some_and(|e| parse::SIDECAR.contains(&e.to_string_lossy().to_lowercase().as_str())))
                .filter(|f| f.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&start) || n.starts_with(&dash)))
                .collect()
        })
        .unwrap_or_default()
}

/// Never overwrites: picks "name (2)" if taken. Across drives it copies, verifies, then removes.
pub fn move_file(from: &Path, to: &Path) -> std::io::Result<PathBuf> {
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    let case_only = flat(from) == flat(to);
    let mut dest = to.to_path_buf();
    let mut n = 2;
    while !case_only && std::fs::symlink_metadata(&dest).is_ok() {
        let ext = to.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        dest = to.with_file_name(format!("{} ({n}){ext}", stem(to)));
        n += 1;
    }
    match std::fs::rename(from, &dest) {
        Ok(()) => return Ok(dest),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {}
        Err(e) => return Err(e),
    }
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".clonecraft-part");
    let tmp = dest.with_file_name(name);
    let copy = || -> std::io::Result<()> {
        std::fs::copy(from, &tmp)?;
        let t = std::fs::metadata(from)?.modified()?;
        let f = std::fs::OpenOptions::new().write(true).open(&tmp)?;
        let _ = f.set_modified(t);
        f.sync_all()?;
        let pr = Progress::default();
        let h = |p| crate::dups::full_hash(p, HashKind::Blake3, &pr);
        if h(from)? != h(&tmp)? {
            return Err(std::io::Error::other("the copy did not match the original"));
        }
        std::fs::rename(&tmp, &dest)
    };
    if let Err(e) = copy() {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::remove_file(from)?;
    Ok(dest)
}
