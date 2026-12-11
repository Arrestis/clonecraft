//! The three modules: movies, TV episodes, and any file at all.
use crate::config::*;
use crate::scan::{self, Found, Matcher, Progress};
use crate::{media, parse};
use rayon::prelude::*;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub size: u64,
    pub modified: SystemTime,
    pub score: i64,
    pub label: String,
    pub secs: Option<f64>,
    /// Stays where it is. Every group always has at least one.
    pub keep: bool,
}
impl Entry {
    fn bitrate(&self) -> Option<f64> {
        self.secs.filter(|s| *s > 1.0).map(|s| self.size as f64 * 8.0 / s)
    }
}

#[derive(Clone, Debug)]
pub struct Group {
    pub module: Module,
    /// Movie title, series name or file name.
    pub title: String,
    /// Episode code or "identical files".
    pub sub: String,
    pub season: u32,
    /// Folder to file the kept copy in, when organizing.
    pub folder: String,
    pub hash: String,
    pub files: Vec<Entry>,
}
impl Group {
    pub fn reclaim(&self) -> u64 {
        self.files.iter().filter(|f| !f.keep).map(|f| f.size).sum()
    }
    /// Change one copy's mark. Refuses to leave the group without a kept copy.
    pub fn set_keep(&mut self, i: usize, keep: bool) -> bool {
        if !keep && !self.files.iter().enumerate().any(|(j, f)| j != i && f.keep) {
            return false;
        }
        self.files[i].keep = keep;
        true
    }
}

#[derive(Clone, Debug)]
pub struct NameIssue {
    pub path: PathBuf,
    pub folder: bool,
    pub chars: String,
    pub suggestion: String,
    pub apply: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ScanResult {
    pub roots: Vec<PathBuf>,
    pub modules: Vec<Module>,
    pub groups: Vec<Group>,
    pub names: Vec<NameIssue>,
    pub excluded: Vec<(PathBuf, String)>,
    pub excluded_files: u64,
    pub files_seen: u64,
    pub errors: u64,
    pub cancelled: bool,
    pub notes: Vec<String>,
    pub secs: f64,
}
impl ScanResult {
    /// Paths that will go, each counted once even when two modules list it. A kept mark anywhere wins.
    pub fn doomed(&self) -> HashMap<&Path, u64> {
        let kept: HashSet<&Path> = self.groups.iter().flat_map(|g| &g.files).filter(|f| f.keep).map(|f| f.path.as_path()).collect();
        self.groups.iter().flat_map(|g| &g.files).filter(|f| !f.keep && !kept.contains(f.path.as_path())).map(|f| (f.path.as_path(), f.size)).collect()
    }
    pub fn reclaimable(&self) -> u64 {
        self.doomed().values().sum()
    }
    pub fn of(&self, m: Module) -> impl Iterator<Item = &Group> {
        self.groups.iter().filter(move |g| g.module == m)
    }
}

/// Pick the kept copy again after the keep rules changed.
pub fn reapply(cfg: &Config, r: &mut ScanResult) {
    for g in &mut r.groups {
        if g.module == Module::Files {
            g.files.sort_by(|a, b| by_rule_files(cfg, a, b));
        } else {
            g.files.sort_by(|a, b| by_rule_media(cfg, a, b));
        }
        for (i, f) in g.files.iter_mut().enumerate() {
            f.keep = i == 0;
        }
    }
}

pub fn run(cfg: &Config, pr: &Progress) -> Result<ScanResult, String> {
    let t0 = std::time::Instant::now();
    if cfg.modules.is_empty() {
        return Err("Choose at least one of Movies, TV shows or All files.".into());
    }
    let m = Matcher::new(&cfg.exclude, &[&cfg.quarantine_dir, &cfg.review_dir])?;
    pr.set("Looking through your drives", 0);
    let roots = scan::roots(cfg);
    if roots.is_empty() {
        return Err("No drives or folders to scan.".into());
    }
    let mut w = scan::walk(&roots, &m, pr);
    w.files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut r = ScanResult { roots, modules: cfg.modules.clone(), files_seen: w.files.len() as u64, errors: w.errors, excluded_files: w.excluded_files, ..Default::default() };
    for (p, why) in &w.excluded {
        if why == "not found" {
            r.notes.push(format!("{} was not found, so it was not scanned.", p.display()));
        }
    }
    r.excluded = w.excluded;
    let on = |x| cfg.modules.contains(&x);
    let videos: Vec<&Found> = w.files.iter().filter(|f| parse::is_video(&f.path)).collect();

    if on(Module::Movies) && !pr.cancelled() {
        pr.set("Comparing movies", 0);
        let films: Vec<&Found> = videos.iter().copied().filter(|f| m.movies.file(f).is_none() && !parse::looks_like_tv(&f.path)).collect();
        let mut by: BTreeMap<String, Vec<(&Found, parse::Movie)>> = BTreeMap::new();
        let mut folders = HashSet::new();
        for f in films {
            names(f, cfg, &mut r.names, &mut folders);
            if let Some(mv) = parse::movie(&f.path) {
                by.entry(mv.key()).or_default().push((f, mv));
            }
        }
        for (_, v) in by.into_iter().filter(|(_, v)| v.len() > 1) {
            let mv = v[0].1.clone();
            let undated = mv.year.is_none();
            for files in media_groups(v.iter().map(|x| x.0).collect(), cfg, undated, pr, &mut r.notes, &mv.display()) {
                r.groups.push(Group { module: Module::Movies, title: mv.display(), sub: if undated { "no year in the name, same running time".into() } else { String::new() }, season: 0, folder: mv.folder(), hash: String::new(), files });
            }
        }
    }

    if on(Module::Tv) && !pr.cancelled() {
        pr.set("Comparing TV episodes", 0);
        let mut by: BTreeMap<(String, u32, String, String), Vec<(&Found, parse::Episode)>> = BTreeMap::new();
        for f in videos.iter().copied().filter(|f| m.tv.file(f).is_none()) {
            if let Some(e) = parse::episode(&f.path) {
                by.entry((parse::norm(&e.series), e.season, e.code.clone(), e.variant.clone())).or_default().push((f, e));
            }
        }
        // One spelling per series, so it groups under one heading.
        let mut spelling: HashMap<String, String> = HashMap::new();
        for ((k, ..), v) in by.into_iter().filter(|(_, v)| v.len() > 1) {
            let e = v[0].1.clone();
            let series = spelling.entry(k).or_insert(e.series.clone()).clone();
            let what = format!("{series} {}", e.code);
            for files in media_groups(v.iter().map(|x| x.0).collect(), cfg, false, pr, &mut r.notes, &what) {
                let sub = if e.variant.is_empty() { e.code.clone() } else { format!("{} - {}", e.code, e.variant) };
                r.groups.push(Group { module: Module::Tv, title: series.clone(), sub, season: e.season, folder: series.clone(), hash: String::new(), files });
            }
        }
    }

    if on(Module::Files) && !pr.cancelled() {
        let cand: Vec<&Found> = w.files.iter().filter(|f| f.size > 0 && m.files.file(f).is_none()).collect();
        let sets: Vec<HashSet<&Path>> = r.groups.iter().map(|g| g.files.iter().map(|f| f.path.as_path()).collect()).collect();
        let mut found = identical(cand, cfg.hash, pr, &mut r.notes);
        // Already listed as a movie or an episode: don't ask twice.
        found.retain(|(_, v)| !sets.iter().any(|s| v.iter().all(|f| s.contains(f.path.as_path()))));
        found.sort_by(|a, b| (b.1[0].size * (b.1.len() as u64 - 1)).cmp(&(a.1[0].size * (a.1.len() as u64 - 1))).then(a.1[0].path.cmp(&b.1[0].path)));
        for (hash, v) in found {
            let mut files: Vec<Entry> = v.into_iter().map(|f| entry(f, false)).collect();
            files.sort_by(|a, b| by_rule_files(cfg, a, b));
            files[0].keep = true;
            let title = files[0].path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            r.groups.push(Group { module: Module::Files, title, sub: format!("{} identical copies", files.len()), season: 0, folder: String::new(), hash, files });
        }
    }
    if r.notes.len() > 200 {
        let n = r.notes.len() - 200;
        r.notes.truncate(200);
        r.notes.push(format!("... and {n} more notes"));
    }
    r.cancelled = pr.cancelled();
    r.secs = t0.elapsed().as_secs_f64();
    Ok(r)
}

fn names(f: &Found, cfg: &Config, out: &mut Vec<NameIssue>, seen: &mut HashSet<PathBuf>) {
    let Some(stem) = f.path.file_stem().and_then(|s| s.to_str()) else { return };
    let mut add = |path: PathBuf, folder: bool, s: parse::Special| {
        out.push(NameIssue { path, folder, chars: s.chars.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(" "), suggestion: parse::safe_name(&s.suggestion), apply: !folder });
    };
    if parse::is_release_name(stem) {
        if let Some(s) = parse::special(stem) {
            add(f.path.clone(), false, s);
        }
    }
    if cfg.check_folder_names {
        if let Some(d) = f.path.parent() {
            if let Some(n) = d.file_name().and_then(|n| n.to_str()) {
                if parse::is_release_name(n) && seen.insert(d.to_path_buf()) {
                    if let Some(s) = parse::special(n) {
                        add(d.to_path_buf(), true, s);
                    }
                }
            }
        }
    }
}

fn entry(f: &Found, video: bool) -> Entry {
    let mut e = Entry { path: f.path.clone(), size: f.size, modified: f.modified, score: 0, label: String::new(), secs: None, keep: false };
    if video {
        let i = media::probe(&f.path);
        // The folder often carries the quality tags.
        let name = f.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let dir = f.path.parent().and_then(|d| d.file_name()).unwrap_or_default().to_string_lossy().into_owned();
        (e.score, e.label) = parse::quality(&name, i.dims);
        let (s, l) = parse::quality(&format!("{name} {dir}"), i.dims);
        if e.label.is_empty() {
            (e.score, e.label) = (s, l);
        }
        e.secs = i.secs;
    }
    e
}

fn preferred(cfg: &Config, p: &Path) -> usize {
    let f = scan::flat(p);
    cfg.preferred_paths.iter().position(|x| !x.trim().is_empty() && scan::inside(&f, &scan::flat(Path::new(x.trim())))).unwrap_or(usize::MAX)
}

/// Best first.
fn by_rule_media(cfg: &Config, a: &Entry, b: &Entry) -> Ordering {
    let quality = b.score.cmp(&a.score).then(b.size.cmp(&a.size));
    let first = match cfg.keep_media {
        KeepMedia::Quality => Ordering::Equal,
        KeepMedia::Bitrate => match (a.bitrate(), b.bitrate()) {
            (Some(x), Some(y)) => y.total_cmp(&x),
            // Some lengths unknown: fall back to size so the order stays consistent.
            _ => b.size.cmp(&a.size),
        },
        KeepMedia::Largest => b.size.cmp(&a.size),
        KeepMedia::Newest => b.modified.cmp(&a.modified),
        KeepMedia::Oldest => a.modified.cmp(&b.modified),
        KeepMedia::Preferred => preferred(cfg, &a.path).cmp(&preferred(cfg, &b.path)),
    };
    first.then(quality).then(preferred(cfg, &a.path).cmp(&preferred(cfg, &b.path))).then(a.modified.cmp(&b.modified)).then(a.path.cmp(&b.path))
}

fn by_rule_files(cfg: &Config, a: &Entry, b: &Entry) -> Ordering {
    let len = |e: &Entry| e.path.as_os_str().len();
    let first = match cfg.keep_files {
        KeepFiles::Oldest => a.modified.cmp(&b.modified),
        KeepFiles::Newest => b.modified.cmp(&a.modified),
        KeepFiles::Shortest => len(a).cmp(&len(b)),
        KeepFiles::Preferred => preferred(cfg, &a.path).cmp(&preferred(cfg, &b.path)),
    };
    first.then(preferred(cfg, &a.path).cmp(&preferred(cfg, &b.path))).then(a.modified.cmp(&b.modified)).then(len(a).cmp(&len(b))).then(a.path.cmp(&b.path))
}

/// Two names for one file on disk (hard links) free nothing and must never look like two copies.
fn drop_links<'a>(v: Vec<&'a Found>) -> Vec<&'a Found> {
    let mut seen: Vec<same_file::Handle> = vec![];
    v.into_iter()
        .filter(|f| match same_file::Handle::from_path(&f.path) {
            Ok(h) => {
                let new = !seen.contains(&h);
                seen.push(h);
                new
            }
            Err(_) => false,
        })
        .collect()
}

fn media_groups(v: Vec<&Found>, cfg: &Config, undated: bool, pr: &Progress, notes: &mut Vec<String>, what: &str) -> Vec<Vec<Entry>> {
    if pr.cancelled() {
        return vec![];
    }
    let v = drop_links(v);
    if v.len() < 2 {
        return vec![];
    }
    pr.note(what.to_string());
    let mut sets: Vec<Vec<Entry>> = if cfg.verify_movies == Verify::Hash {
        identical(v, cfg.hash, pr, notes).into_iter().map(|(_, f)| f.into_iter().map(|f| entry(f, true)).collect()).collect()
    } else {
        let all: Vec<Entry> = v.into_par_iter().map(|f| entry(f, true)).collect();
        if undated || cfg.verify_movies == Verify::Duration {
            let tol = if undated { 2.0 } else { cfg.duration_tolerance_secs };
            let (mut known, unknown): (Vec<Entry>, Vec<Entry>) = all.into_iter().partition(|e| e.secs.is_some());
            known.sort_by(|a, b| a.secs.unwrap().total_cmp(&b.secs.unwrap()));
            let mut sets: Vec<Vec<Entry>> = vec![];
            for e in known {
                match sets.last_mut() {
                    // Against the first of the set, so small steps can't add up.
                    Some(s) if e.secs.unwrap() - s[0].secs.unwrap() <= tol => s.push(e),
                    _ => sets.push(vec![e]),
                }
            }
            if sets.len() > 1 {
                notes.push(format!("{what}: copies have different running times, so they were not all treated as duplicates."));
            }
            if undated {
            } else if sets.len() <= 1 {
                // Length can't be read for some formats; the name match stands.
                let mut s = sets.pop().unwrap_or_default();
                s.extend(unknown);
                sets.push(s);
            }
            sets
        } else {
            vec![all]
        }
    };
    sets.retain(|s| s.len() > 1);
    for s in &mut sets {
        // Bitrate only means something when every length is known.
        if cfg.keep_media == KeepMedia::Bitrate && s.iter().any(|e| e.bitrate().is_none()) {
            s.iter_mut().for_each(|e| e.secs = None);
        }
        s.sort_by(|a, b| by_rule_media(cfg, a, b));
        s[0].keep = true;
    }
    sets
}

/// Size, then a quick hash of the start, middle and end, then the whole file.
fn identical<'a>(v: Vec<&'a Found>, kind: HashKind, pr: &Progress, notes: &mut Vec<String>) -> Vec<(String, Vec<&'a Found>)> {
    let mut by: HashMap<u64, Vec<&Found>> = HashMap::new();
    for f in v {
        by.entry(f.size).or_default().push(f);
    }
    let sets: Vec<Vec<&Found>> = by.into_values().filter(|v| v.len() > 1).collect();
    pr.set("Comparing files of the same size", sets.iter().map(|s| s.len() as u64).sum());
    let failed = std::sync::atomic::AtomicU64::new(0);
    let quick: Vec<Vec<&Found>> = sets
        .into_par_iter()
        .flat_map_iter(|s| {
            let mut by: HashMap<[u8; 32], Vec<&Found>> = HashMap::new();
            for f in s {
                if pr.cancelled() {
                    break;
                }
                pr.done.fetch_add(1, Relaxed);
                match quick_hash(&f.path, f.size) {
                    Ok(h) => by.entry(h).or_default().push(f),
                    Err(_) => {
                        failed.fetch_add(1, Relaxed);
                    }
                }
            }
            by.into_values().filter(|v| v.len() > 1).map(drop_links).filter(|v| v.len() > 1).collect::<Vec<_>>()
        })
        .collect();
    pr.set("Checking matches byte for byte", quick.iter().flatten().map(|f| f.size).sum());
    let hashed: Vec<(String, &Found)> = quick
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .into_par_iter()
        .filter_map(|f| match full_hash(&f.path, kind, pr) {
            Ok(h) => Some((format!("{h}:{}", f.size), f)),
            Err(_) => {
                failed.fetch_add(1, Relaxed);
                None
            }
        })
        .collect();
    let n = failed.load(Relaxed);
    if n > 0 && !pr.cancelled() {
        notes.push(format!("{} could not be read and {} left out.", crate::count(n as usize, "file"), if n == 1 { "was" } else { "were" }));
    }
    let mut by: BTreeMap<String, Vec<&Found>> = BTreeMap::new();
    for (h, f) in hashed {
        by.entry(h).or_default().push(f);
    }
    by.into_iter().filter(|(_, v)| v.len() > 1).map(|(h, v)| (h.split(':').next().unwrap_or("").to_string(), v)).collect()
}

fn quick_hash(p: &Path, size: u64) -> std::io::Result<[u8; 32]> {
    const N: u64 = 16 << 10;
    let mut f = std::fs::File::open(p)?;
    let mut h = blake3::Hasher::new();
    let mut spots = vec![0];
    if size > 3 * N {
        spots.extend([size / 2, size - N]);
    }
    for s in spots {
        f.seek(SeekFrom::Start(s))?;
        let mut b = Vec::new();
        (&mut f).take(N).read_to_end(&mut b)?;
        h.update(&b);
    }
    Ok(*h.finalize().as_bytes())
}

pub fn full_hash(p: &Path, kind: HashKind, pr: &Progress) -> std::io::Result<String> {
    use sha2::Digest;
    let mut f = std::fs::File::open(p)?;
    let mut b = vec![0u8; 1 << 20];
    let mut b3 = blake3::Hasher::new();
    let mut s2 = sha2::Sha256::new();
    loop {
        if pr.cancelled() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let n = match f.read(&mut b) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            x => x?,
        };
        if n == 0 {
            break;
        }
        pr.done.fetch_add(n as u64, Relaxed);
        match kind {
            HashKind::Blake3 => {
                b3.update(&b[..n]);
            }
            HashKind::Sha256 => s2.update(&b[..n]),
        }
    }
    Ok(match kind {
        HashKind::Blake3 => b3.finalize().to_hex().to_string(),
        HashKind::Sha256 => s2.finalize().iter().map(|x| format!("{x:02x}")).collect(),
    })
}
