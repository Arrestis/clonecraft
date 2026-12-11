//! Finding drives and walking them, minus everything excluded.
use crate::config::{Config, Exclude, Rules};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use regex::{Regex, RegexBuilder};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::SystemTime;

/// Shared between the worker and whoever is watching.
#[derive(Default)]
pub struct Progress {
    pub phase: Mutex<String>,
    pub detail: Mutex<String>,
    pub files: AtomicU64,
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}
impl Progress {
    pub fn set(&self, phase: &str, total: u64) {
        *self.phase.lock().unwrap() = phase.to_string();
        self.done.store(0, Relaxed);
        self.total.store(total, Relaxed);
    }
    pub fn note(&self, s: String) {
        *self.detail.lock().unwrap() = s;
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
}

#[derive(Clone, Debug)]
pub struct Drive {
    pub path: PathBuf,
    pub label: String,
    pub total: u64,
    pub free: u64,
}

pub fn drives() -> Vec<Drive> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut v: Vec<Drive> = vec![];
    for d in disks.list() {
        let p = d.mount_point().to_path_buf();
        let s = p.to_string_lossy();
        let fs = d.file_system().to_string_lossy().to_lowercase();
        let hidden = if cfg!(target_os = "macos") {
            s.starts_with("/System") || s.starts_with("/private")
        } else if cfg!(unix) {
            ["/boot", "/snap", "/proc", "/sys", "/dev", "/var/lib", "/efi"].iter().any(|x| Path::new(&*s).starts_with(x)) || ["tmpfs", "overlay", "squashfs", "devtmpfs", "ramfs"].contains(&fs.as_str())
        } else {
            false
        };
        if hidden || v.iter().any(|x| x.path == p) {
            continue;
        }
        v.push(Drive { path: p, label: d.name().to_string_lossy().into_owned(), total: d.total_space(), free: d.available_space() });
    }
    // Mapped network drives.
    if cfg!(windows) {
        let found: Vec<PathBuf> = std::thread::scope(|s| {
            let h: Vec<_> = ('A'..='Z')
                .map(|c| PathBuf::from(format!("{c}:\\")))
                .filter(|p| !v.iter().any(|x| x.path == *p))
                .map(|p| s.spawn(move || std::fs::read_dir(&p).is_ok().then_some(p)))
                .collect();
            h.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
        });
        v.extend(found.into_iter().map(|path| Drive { path, label: "Other drive".into(), total: 0, free: 0 }));
    }
    v.sort_by(|a, b| a.path.cmp(&b.path));
    v
}

pub fn roots(cfg: &Config) -> Vec<PathBuf> {
    let r: Vec<PathBuf> = if cfg.roots.is_empty() {
        drives().into_iter().map(|d| d.path).collect()
    } else {
        cfg.roots
            .iter()
            .map(|s| {
                let s = s.trim();
                // "D:" alone means the whole drive.
                let p = if s.len() == 2 && s.ends_with(':') { PathBuf::from(format!("{s}\\")) } else { PathBuf::from(s) };
                std::path::absolute(&p).unwrap_or(p)
            })
            .collect()
    };
    let mut out: Vec<PathBuf> = vec![];
    for p in r {
        if !out.iter().any(|o| flat(o) == flat(&p)) {
            out.push(p);
        }
    }
    out
}

/// One spelling for comparing paths.
pub fn flat(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/');
    if cfg!(any(windows, target_os = "macos")) {
        s.to_lowercase()
    } else {
        s.to_string()
    }
}
pub fn inside(p: &str, base: &str) -> bool {
    p == base || (p.starts_with(base) && p.as_bytes().get(base.len()) == Some(&b'/'))
}

#[derive(Default)]
pub struct Compiled {
    paths: Vec<String>,
    names: HashSet<String>,
    exts: HashSet<String>,
    name_globs: GlobSet,
    path_globs: GlobSet,
    regexes: Vec<Regex>,
    min: u64,
    max: u64,
}

impl Compiled {
    pub fn new(r: &Rules) -> Result<Compiled, String> {
        let (mut n, mut p) = (GlobSetBuilder::new(), GlobSetBuilder::new());
        for g in r.globs.iter().map(|g| g.trim()).filter(|g| !g.is_empty()) {
            let g2 = g.replace('\\', "/");
            let glob = GlobBuilder::new(&g2).case_insensitive(true).build().map_err(|e| format!("Exclusion pattern \"{g}\": {}", e.kind()))?;
            if g2.contains('/') {
                p.add(glob);
            } else {
                n.add(glob);
            }
        }
        let mut regexes = vec![];
        for x in r.regexes.iter().map(|g| g.trim()).filter(|g| !g.is_empty()) {
            regexes.push(RegexBuilder::new(x).case_insensitive(true).build().map_err(|_| format!("Exclusion pattern \"{x}\" isn't a valid regular expression"))?);
        }
        let clean = |v: &[String]| v.iter().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect::<HashSet<_>>();
        Ok(Compiled {
            paths: r.paths.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).map(|s| flat(Path::new(s))).collect(),
            names: clean(&r.names),
            exts: clean(&r.extensions).into_iter().map(|e| e.trim_start_matches(['*', '.']).to_string()).collect(),
            name_globs: n.build().map_err(|e| e.to_string())?,
            path_globs: p.build().map_err(|e| e.to_string())?,
            regexes,
            min: r.min_size.unwrap_or(0),
            max: r.max_size.unwrap_or(u64::MAX),
        })
    }
    fn common(&self, p: &Path, name: &str) -> Option<&'static str> {
        let f = flat(p);
        if self.paths.iter().any(|x| inside(&f, x)) {
            return Some("excluded path");
        }
        if self.names.contains(&name.to_lowercase()) {
            return Some("excluded name");
        }
        let slash = p.to_string_lossy().replace('\\', "/");
        if self.name_globs.is_match(name) || self.path_globs.is_match(&slash) || self.regexes.iter().any(|r| r.is_match(&p.to_string_lossy()) || r.is_match(&slash)) {
            return Some("excluded pattern");
        }
        None
    }
    pub fn dir(&self, p: &Path, name: &str) -> Option<&'static str> {
        self.common(p, name).or_else(|| {
            // "**/samples/**" should stop at the folder itself.
            (!self.path_globs.is_empty() && self.path_globs.is_match(format!("{}/x", p.to_string_lossy().replace('\\', "/")))).then_some("excluded pattern")
        })
    }
    pub fn file(&self, f: &Found) -> Option<&'static str> {
        let name = f.path.file_name().unwrap_or_default().to_string_lossy();
        if f.size < self.min {
            return Some("too small");
        }
        if f.size > self.max {
            return Some("too large");
        }
        if f.path.extension().is_some_and(|e| self.exts.contains(&e.to_string_lossy().to_lowercase())) {
            return Some("excluded extension");
        }
        // Folder names count too, so a "Samples" folder is skipped by one module only.
        if !self.names.is_empty() && f.path.parent().is_some_and(|d| d.components().any(|c| self.names.contains(&c.as_os_str().to_string_lossy().to_lowercase()))) {
            return Some("excluded name");
        }
        self.common(&f.path, &name)
    }
}

pub struct Matcher {
    pub global: Compiled,
    pub movies: Compiled,
    pub tv: Compiled,
    pub files: Compiled,
    system: bool,
}
impl Matcher {
    /// `own` are folders CloneCraft itself fills (quarantine and so on).
    pub fn new(e: &Exclude, own: &[&str]) -> Result<Matcher, String> {
        let mut global = Compiled::new(&e.global)?;
        global.paths.extend(own.iter().filter(|s| !s.trim().is_empty()).map(|s| flat(Path::new(s.trim()))));
        Ok(Matcher { global, movies: Compiled::new(&e.movies)?, tv: Compiled::new(&e.tv)?, files: Compiled::new(&e.files)?, system: e.system_folders })
    }
    pub fn dir(&self, p: &Path) -> Option<&'static str> {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        if self.system && is_system(p, &name) {
            return Some("system folder");
        }
        self.global.dir(p, &name)
    }
}

fn is_system(p: &Path, name: &str) -> bool {
    let n = name.to_lowercase();
    const ANY: &[&str] = &[
        "$recycle.bin", "system volume information", ".trash", ".trashes", ".spotlight-v100", ".fseventsd", "lost+found", "appdata", ".cache", ".local", ".config", ".var", ".cargo", ".rustup", "steamapps",
        "windowsapps", "xboxgames", ".npm", ".gradle", ".m2",
    ];
    if ANY.contains(&n.as_str()) || n.starts_with(".trash-") {
        return true;
    }
    if cfg!(windows) {
        const TOP: &[&str] = &[
            "windows", "windows.old", "program files", "program files (x86)", "programdata", "recovery", "perflogs", "msocache", "config.msi", "$winreagent", "$windows.~bt", "$windows.~ws", "boot", "efi",
            "onedrivetemp", "$sysreset", "documents and settings",
        ];
        return p.parent().is_some_and(|d| d.parent().is_none()) && TOP.contains(&n.as_str());
    }
    if cfg!(target_os = "macos") && ([".app", ".photoslibrary", ".fcpbundle", ".imovielibrary", ".musiclibrary"].iter().any(|x| n.ends_with(x)) || (n == "library" && p.components().count() <= 4)) {
        return true;
    }
    const UNIX: &[&str] = &[
        "/proc", "/sys", "/dev", "/run", "/boot", "/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/etc", "/var", "/snap", "/tmp", "/opt", "/nix", "/gnu", "/efi", "/System", "/Library", "/Applications", "/private", "/cores",
        "/Network",
    ];
    UNIX.iter().any(|x| p == Path::new(x))
}

#[derive(Clone, Debug)]
pub struct Found {
    pub path: PathBuf,
    pub size: u64,
    pub modified: SystemTime,
}

#[derive(Default)]
pub struct Walked {
    pub files: Vec<Found>,
    /// Folders skipped, with why.
    pub excluded: Vec<(PathBuf, String)>,
    pub excluded_files: u64,
    pub errors: u64,
}

/// Online-only cloud files: reading them would download them.
fn cloud_only(_m: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        return _m.file_attributes() & (0x1000 | 0x40000 | 0x400000) != 0;
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        return _m.st_flags() & 0x4000_0000 != 0;
    }
    #[allow(unreachable_code)]
    false
}

pub fn walk(roots: &[PathBuf], m: &Matcher, pr: &Progress) -> Walked {
    let all: Vec<String> = roots.iter().map(|r| flat(r)).collect();
    let parts: Vec<Walked> = std::thread::scope(|s| {
        let h: Vec<_> = roots
            .iter()
            .map(|root| {
                let all = &all;
                s.spawn(move || {
                    let mut w = Walked::default();
                    if let Some(r) = m.global.dir(root, &root.file_name().unwrap_or_default().to_string_lossy()) {
                        w.excluded.push((root.clone(), r.into()));
                        return w;
                    }
                    if !root.exists() {
                        w.excluded.push((root.clone(), "not found".into()));
                        return w;
                    }
                    let mut it = walkdir::WalkDir::new(root).follow_links(false).into_iter();
                    while let Some(e) = it.next() {
                        if pr.cancelled() {
                            break;
                        }
                        let Ok(e) = e else {
                            w.errors += 1;
                            continue;
                        };
                        if e.file_type().is_dir() {
                            if e.depth() == 0 {
                                continue;
                            }
                            // Another root inside this one is walked on its own.
                            if all.contains(&flat(e.path())) {
                                it.skip_current_dir();
                            } else if let Some(r) = m.dir(e.path()) {
                                w.excluded.push((e.path().to_path_buf(), r.into()));
                                it.skip_current_dir();
                            } else if e.depth() <= 4 {
                                pr.note(e.path().display().to_string());
                            }
                            continue;
                        }
                        if !e.file_type().is_file() {
                            continue;
                        }
                        let Ok(md) = e.metadata() else {
                            w.errors += 1;
                            continue;
                        };
                        let f = Found { path: e.into_path(), size: md.len(), modified: md.modified().unwrap_or(SystemTime::UNIX_EPOCH) };
                        if cloud_only(&md) || m.global.file(&f).is_some() {
                            w.excluded_files += 1;
                            continue;
                        }
                        pr.files.fetch_add(1, Relaxed);
                        w.files.push(f);
                    }
                    w
                })
            })
            .collect();
        h.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut out = Walked::default();
    for p in parts {
        out.files.extend(p.files);
        out.excluded.extend(p.excluded);
        out.excluded_files += p.excluded_files;
        out.errors += p.errors;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn f(p: &str, size: u64) -> Found {
        Found { path: p.into(), size, modified: SystemTime::now() }
    }
    #[test]
    fn rules() {
        let r = Rules { paths: vec!["/data/keep".into()], names: vec!["Samples".into()], extensions: vec![".nfo".into()], globs: vec!["*-trailer.*".into(), "**/old/**".into()], regexes: vec!["secret".into()], min_size: Some(10), max_size: Some(100) };
        let c = Compiled::new(&r).unwrap();
        for (p, n) in [("/data/keep/a.x", 50), ("/d/samples/a.x", 50), ("/d/a.NFO", 50), ("/d/x-trailer.mkv", 50), ("/d/old/a.x", 50), ("/d/Secret/a.x", 50), ("/d/a.x", 5), ("/d/a.x", 500)] {
            assert!(c.file(&f(p, n)).is_some(), "{p}");
        }
        assert!(c.file(&f("/data/keeper/a.x", 50)).is_none());
        assert!(c.dir(Path::new("/d/old"), "old").is_some());
        assert!(Compiled::new(&Rules { regexes: vec!["(".into()], ..Default::default() }).is_err());
    }
}
