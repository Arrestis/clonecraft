//! The command line.
use crate::actions::{self, Status};
use crate::audit;
use crate::config::*;
use crate::dups::{self, ScanResult};
use crate::scan::{self, Progress};
use crate::{human, parse_size, servers};
use clap::Parser;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

#[derive(Parser, Debug)]
#[command(name = "clonecraft", version, about = "Find duplicate movies, TV episodes and files on every drive.\nShows a preview; nothing changes unless you add --apply.", after_help = "Examples:\n  clonecraft --movies --tv                     preview duplicate films and episodes on all drives\n  clonecraft --all-files --root D:\\ --apply     clean up identical files on D:, after asking\n  clonecraft --all --mode consolidate --review-dir E:\\Duplicates --apply")]
pub struct Args {
    /// Module 1: duplicate movies and special characters in names
    #[arg(long)]
    pub movies: bool,
    /// Module 2: duplicate TV episodes
    #[arg(long)]
    pub tv: bool,
    /// Module 3: any identical files
    #[arg(long)]
    pub all_files: bool,
    /// All three modules
    #[arg(long)]
    pub all: bool,
    /// Scan only this drive or folder (repeatable; default: all drives)
    #[arg(long, visible_alias = "drive", value_name = "PATH")]
    pub root: Vec<String>,
    /// Leave out a path, or a pattern such as "*.iso" (repeatable)
    #[arg(long, value_name = "PATH|GLOB")]
    pub exclude: Vec<String>,
    /// Leave out a file type (repeatable)
    #[arg(long, value_name = "EXT")]
    pub exclude_ext: Vec<String>,
    /// Leave out paths matching a regular expression (repeatable)
    #[arg(long, value_name = "REGEX")]
    pub exclude_regex: Vec<String>,
    /// Also scan Windows, Program Files and other system folders
    #[arg(long)]
    pub include_system: bool,
    /// Ignore files smaller than this, e.g. 5MB
    #[arg(long, value_name = "SIZE")]
    pub min_size: Option<String>,
    /// Ignore files larger than this
    #[arg(long, value_name = "SIZE")]
    pub max_size: Option<String>,
    #[arg(long, value_enum, help = "How sure to be that two videos match")]
    pub verify: Option<Verify>,
    #[arg(long, value_enum, help = "Which copy of a video to keep")]
    pub keep_media: Option<KeepMedia>,
    #[arg(long, value_enum, help = "Which copy of other files to keep")]
    pub keep_files: Option<KeepFiles>,
    /// Folder whose copies are preferred (repeatable, best first)
    #[arg(long, value_name = "PATH")]
    pub prefer: Vec<String>,
    #[arg(long, value_enum, help = "Hash for byte-for-byte checks")]
    pub hash: Option<HashKind>,
    #[arg(long, value_enum, help = "What to do with duplicates")]
    pub mode: Option<Mode>,
    #[arg(long, value_enum, help = "Where deleted files go")]
    pub delete_to: Option<DeleteTo>,
    #[arg(long, value_name = "PATH")]
    pub quarantine_dir: Option<String>,
    /// Where consolidate moves duplicates
    #[arg(long, value_name = "PATH")]
    pub review_dir: Option<String>,
    /// With consolidate: file kept copies into the movies and TV folders
    #[arg(long)]
    pub organize: bool,
    #[arg(long, value_name = "PATH")]
    pub movies_dir: Option<String>,
    #[arg(long, value_name = "PATH")]
    pub tv_dir: Option<String>,
    /// Rename movies that use special characters instead of spaces
    #[arg(long)]
    pub rename_special: bool,
    /// Make the changes (asks first)
    #[arg(long)]
    pub apply: bool,
    /// Preview only; the default, and it wins over --apply
    #[arg(long)]
    pub dry_run: bool,
    /// With --apply: don't ask
    #[arg(long, short = 'y', visible_alias = "force")]
    pub yes: bool,
    /// Don't tell the media servers
    #[arg(long)]
    pub no_refresh: bool,
    /// Check the media server settings and stop
    #[arg(long)]
    pub test_servers: bool,
    /// Ask the enabled media servers to rescan now and stop
    #[arg(long)]
    pub refresh_now: bool,
    /// List drives and stop
    #[arg(long)]
    pub list_drives: bool,
    /// Settings file (.yaml or .json)
    #[arg(long, value_name = "FILE")]
    pub config: Option<PathBuf>,
    /// Write a settings file with the defaults and stop
    #[arg(long, value_name = "FILE")]
    pub init_config: Option<PathBuf>,
    #[arg(long, value_name = "FILE")]
    pub export_json: Option<PathBuf>,
    #[arg(long, value_name = "FILE")]
    pub export_csv: Option<PathBuf>,
    #[arg(long, value_name = "PATH")]
    pub log_dir: Option<String>,
    /// Open the window
    #[arg(long)]
    pub gui: bool,
    /// Save a picture of the window to a file and exit
    #[arg(long, value_name = "FILE")]
    pub screenshot: Option<PathBuf>,
    /// Page to show in the window
    #[arg(long, value_name = "NAME", hide = true)]
    pub page: Option<String>,
}

impl Args {
    pub fn modules(&self) -> Vec<Module> {
        if self.all {
            return Module::ALL.to_vec();
        }
        [(self.movies, Module::Movies), (self.tv, Module::Tv), (self.all_files, Module::Files)].into_iter().filter(|x| x.0).map(|x| x.1).collect()
    }
    pub fn config_path(&self) -> PathBuf {
        self.config.clone().unwrap_or_else(Config::default_path)
    }
    /// Command-line choices win over the settings file.
    pub fn apply_to(&self, c: &mut Config) -> Result<(), String> {
        let m = self.modules();
        if !m.is_empty() {
            c.modules = m;
        }
        if !self.root.is_empty() {
            c.roots = self.root.clone();
        }
        let abs = |s: &String| std::path::absolute(s).map(|p| p.to_string_lossy().into_owned()).unwrap_or(s.clone());
        for e in &self.exclude {
            if e.contains(['*', '?', '[']) {
                c.exclude.global.globs.push(e.clone());
            } else if e.contains(['/', '\\', ':']) || std::path::Path::new(e).exists() {
                c.exclude.global.paths.push(abs(e));
            } else {
                c.exclude.global.names.push(e.clone());
            }
        }
        c.exclude.global.extensions.extend(self.exclude_ext.clone());
        c.exclude.global.regexes.extend(self.exclude_regex.clone());
        if self.include_system {
            c.exclude.system_folders = false;
        }
        let size = |s: &String| parse_size(s).ok_or(format!("\"{s}\" isn't a size; try 10MB"));
        if let Some(s) = &self.min_size {
            let n = Some(size(s)?);
            for r in [&mut c.exclude.movies, &mut c.exclude.tv, &mut c.exclude.files] {
                r.min_size = n;
            }
        }
        if let Some(s) = &self.max_size {
            c.exclude.global.max_size = Some(size(s)?);
        }
        macro_rules! set { ($($f:ident => $t:ident),*) => { $( if let Some(v) = self.$f { c.$t = v; } )* } }
        set!(verify => verify_movies, keep_media => keep_media, keep_files => keep_files, hash => hash, mode => mode, delete_to => delete_to);
        macro_rules! dir { ($($f:ident),*) => { $( if let Some(v) = &self.$f { c.$f = abs(v); } )* } }
        dir!(quarantine_dir, review_dir, movies_dir, tv_dir, log_dir);
        if !self.prefer.is_empty() {
            c.preferred_paths = self.prefer.iter().map(abs).collect();
        }
        c.organize |= self.organize;
        c.rename_special |= self.rename_special;
        Ok(())
    }
}

pub fn main(args: Args) -> i32 {
    match go(args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("clonecraft: {e}");
            2
        }
    }
}

fn go(mut args: Args) -> Result<i32, String> {
    if let Some(p) = &args.init_config {
        if p.exists() {
            return Err(format!("{} already exists", p.display()));
        }
        Config::default().save(p)?;
        println!("Wrote {}", p.display());
        return Ok(0);
    }
    if args.list_drives {
        for d in scan::drives() {
            println!("{:<24} {:<18} {:>9} free of {}", d.path.display(), d.label, human(d.free), human(d.total));
        }
        return Ok(0);
    }
    let mut cfg = Config::load(&args.config_path())?.with_env();
    args.apply_to(&mut cfg)?;
    if args.test_servers {
        let mut ok = true;
        let mut any = false;
        for n in servers::NAMES {
            let s = servers::get(&cfg.servers, n);
            if s.enabled {
                any = true;
                let r = servers::test(n, s);
                ok &= r.ok;
                println!("{:<9} {} {}", r.server, if r.ok { "OK  " } else { "FAIL" }, r.message);
            }
        }
        if !any {
            println!("No media servers are turned on in {}", args.config_path().display());
        }
        return Ok(if ok { 0 } else { 1 });
    }
    if args.refresh_now {
        let r = servers::refresh(&cfg.servers, true, true);
        show_servers(&r);
        return Ok(if r.iter().all(|x| x.ok) { 0 } else { 1 });
    }
    let bare = std::env::args_os().len() == 1;
    if args.modules().is_empty() && std::io::stdin().is_terminal() && (bare || args.config.is_some()) {
        match menu(&mut cfg)? {
            Some(apply) => args.apply = apply,
            None => return Ok(0),
        }
    } else if args.modules().is_empty() && bare {
        return Err("choose --movies, --tv, --all-files or --all (see --help)".into());
    }
    let started = audit::now();
    let stamp = audit::stamp();
    let pr = Arc::new(Progress::default());
    let result = with_progress(&pr, || dups::run(&cfg, &pr))?;
    print_result(&result);
    let steps = actions::plan(&cfg, &result)?;
    println!("\nPLAN ({}{})", cfg.mode.label(), if cfg.mode == Mode::Delete { format!(": {}", cfg.delete_to.label()) } else { String::new() });
    for s in &steps {
        println!("  {:<14} {}{}", s.kind.label(), s.from.display(), s.to.as_ref().map(|t| format!("\n{:>17}-> {}", "", t.display())).unwrap_or_default());
    }
    if steps.is_empty() {
        println!("  nothing to do");
    }
    let mut outcome = None;
    let mut replies = vec![];
    if args.apply && !args.dry_run && !steps.is_empty() {
        if args.yes || confirm(steps.len(), &cfg)? {
            let o = with_progress(&pr, || actions::execute(&steps, &result, &pr));
            println!("\n{} done, {} skipped, {} failed. {} recovered{}.", o.count(Status::Done), o.count(Status::Skipped), o.count(Status::Failed), human(o.freed), if o.in_trash > 0 { format!(", {} more once the Recycle Bin is emptied", human(o.in_trash)) } else { String::new() });
            for r in o.records.iter().filter(|r| r.status != Status::Done) {
                println!("  {:?}: {} ({})", r.status, r.from, r.detail);
            }
            if !args.no_refresh {
                replies = servers::refresh(&cfg.servers, o.movies_changed, o.tv_changed);
                show_servers(&replies);
            }
            outcome = Some(o);
        } else {
            println!("Nothing was changed.");
        }
    } else if !steps.is_empty() {
        println!("\nThis was a preview; nothing was changed. Add --apply to make these changes.");
    }
    let run = audit::Run { started, result: Some(&result), outcome: outcome.as_ref(), servers: &replies };
    match run.write(&cfg.log_dir, &stamp) {
        Ok(p) => println!("Log: {}", p.display()),
        Err(e) => eprintln!("The log could not be written: {e}"),
    }
    if let Some(p) = &args.export_json {
        std::fs::write(p, serde_json::to_string_pretty(&run.json()).unwrap_or_default()).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    if let Some(p) = &args.export_csv {
        std::fs::write(p, run.csv()?).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    Ok(outcome.is_some_and(|o| o.count(Status::Failed) > 0) as i32)
}

fn show_servers(r: &[servers::Reply]) {
    for x in r {
        println!("{}: {}{}", x.server, if x.ok { "" } else { "not refreshed, " }, x.message);
    }
}

fn ask(q: &str) -> Result<String, String> {
    print!("{q}");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    let n = std::io::stdin().read_line(&mut s).map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("no answer".into());
    }
    Ok(s.trim().to_string())
}

fn confirm(n: usize, cfg: &Config) -> Result<bool, String> {
    if !std::io::stdin().is_terminal() {
        return Err("can't ask for confirmation here; add --yes to go ahead".into());
    }
    let word = if cfg.mode == Mode::Delete && cfg.delete_to == DeleteTo::Permanent { "DELETE" } else { "yes" };
    Ok(ask(&format!("\nMake these {n} changes? Type {word} to go ahead: "))? == word)
}

fn menu(cfg: &mut Config) -> Result<Option<bool>, String> {
    println!("CloneCraft {}\n\n  1  Movies\n  2  TV shows\n  3  All duplicate files\n  4  Everything\n  q  Quit\n", env!("CARGO_PKG_VERSION"));
    let a = ask("Which? You can pick several, e.g. 1 2: ")?;
    if a.starts_with(['q', 'Q']) || a.is_empty() {
        return Ok(None);
    }
    let mut m = vec![];
    for (c, x) in [('1', Module::Movies), ('2', Module::Tv), ('3', Module::Files)] {
        if a.contains(c) || a.contains('4') {
            m.push(x);
        }
    }
    if m.is_empty() {
        return Err("pick a number from 1 to 4".into());
    }
    cfg.modules = m;
    let r = ask("Scan which drives or folders? Separate with ; or press Enter for all: ")?;
    if !r.is_empty() {
        cfg.roots = r.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    }
    let a = ask("Then:  1 only show me   2 delete duplicates (Recycle Bin)   3 move duplicates aside  [1]: ")?;
    cfg.mode = if a == "3" { Mode::Consolidate } else { Mode::Delete };
    cfg.delete_to = DeleteTo::Trash;
    Ok(Some(a == "2" || a == "3"))
}

fn with_progress<T: Send>(pr: &Arc<Progress>, f: impl FnOnce() -> T + Send) -> T {
    let show = std::io::stderr().is_terminal();
    std::thread::scope(|s| {
        let h = s.spawn(f);
        while !h.is_finished() {
            std::thread::sleep(std::time::Duration::from_millis(120));
            if show {
                let (d, t) = (pr.done.load(Relaxed), pr.total.load(Relaxed));
                let pct = if t > 0 { format!(" {:.0}%", d as f64 * 100.0 / t as f64) } else { String::new() };
                eprint!("\r{:<70}", format!("{}{pct}  ({} files)", pr.phase.lock().unwrap(), pr.files.load(Relaxed)));
            }
        }
        if show {
            eprint!("\r{:<70}\r", "");
        }
        h.join().unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}

fn print_result(r: &ScanResult) {
    println!("Scanned {} files on {} in {:.1} s ({} folders and {} files excluded)", r.files_seen, r.roots.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "), r.secs, r.excluded.len(), r.excluded_files);
    for m in Module::ALL {
        if !r.modules.contains(&m) {
            continue;
        }
        println!("\n{} - {} with duplicates", m.name().to_uppercase(), crate::count(r.of(m).count(), "item"));
        let mut last = "";
        for g in r.of(m) {
            let pad = if m == Module::Tv {
                if g.title != last {
                    println!("  {}", g.title);
                    last = &g.title;
                }
                println!("    {}   can free {}", g.sub, human(g.reclaim()));
                "      "
            } else {
                println!("  {} {}  can free {}", g.title, g.sub, human(g.reclaim()));
                "    "
            };
            for f in &g.files {
                println!("{pad}{} {:>9}  {}{}", if f.keep { "keep " } else { "extra" }, human(f.size), f.path.display(), if f.label.is_empty() { String::new() } else { format!("  [{}]", f.label) });
            }
        }
        if m == Module::Movies {
            println!("\nSPECIAL CHARACTERS INSTEAD OF SPACES - {}", r.names.len());
            for n in &r.names {
                println!("  {} [{}]\n      -> {}", n.path.display(), n.chars, n.suggestion);
            }
        }
    }
    println!("\nSpace that can be freed: {}", human(r.reclaimable()));
    for n in &r.notes {
        println!("Note: {n}");
    }
}
