//! The record of a run: a readable log, plus JSON and CSV.
use crate::actions::{Outcome, Status};
use crate::config::Module;
use crate::dups::ScanResult;
use crate::human;
use crate::servers::Reply;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct Run<'a> {
    pub started: String,
    pub result: Option<&'a ScanResult>,
    pub outcome: Option<&'a Outcome>,
    pub servers: &'a [Reply],
}

pub fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}
/// For file names.
pub fn stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S%.3f").to_string().replace('.', "-")
}

impl Run<'_> {
    pub fn text(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(s, "CloneCraft {} run log\nStarted:  {}\nWritten:  {}\nMode:     {}", env!("CARGO_PKG_VERSION"), self.started, now(), if self.outcome.is_some() { "changes made" } else { "preview only, nothing changed" });
        if let Some(r) = self.result {
            let _ = writeln!(s, "Modules:  {}", r.modules.iter().map(|m| m.name()).collect::<Vec<_>>().join(", "));
            let _ = writeln!(s, "\nSCANNED ({} files, {:.1} s{})", r.files_seen, r.secs, if r.cancelled { ", stopped early" } else { "" });
            for p in &r.roots {
                let _ = writeln!(s, "  {}", p.display());
            }
            let _ = writeln!(s, "\nEXCLUDED ({} folders, {} files; {} unreadable)", r.excluded.len(), r.excluded_files, r.errors);
            for (p, w) in &r.excluded {
                let _ = writeln!(s, "  {}  [{w}]", p.display());
            }
            for m in Module::ALL {
                if !r.modules.contains(&m) {
                    continue;
                }
                let _ = writeln!(s, "\nDUPLICATES: {}", m.name().to_uppercase());
                let mut last = "";
                for g in r.of(m) {
                    if m == Module::Tv {
                        if g.title != last {
                            let _ = writeln!(s, "  {}", g.title);
                            last = &g.title;
                        }
                        let _ = writeln!(s, "    {}  (can free {})", g.sub, human(g.reclaim()));
                    } else {
                        let _ = writeln!(s, "  {} {}  (can free {})", g.title, g.sub, human(g.reclaim()));
                    }
                    if !g.hash.is_empty() {
                        let _ = writeln!(s, "      hash {}", g.hash);
                    }
                    for f in &g.files {
                        let _ = writeln!(s, "      {}  {:>9}  {}{}", if f.keep { "KEEP  " } else { "EXTRA " }, human(f.size), f.path.display(), if f.label.is_empty() { String::new() } else { format!("  [{}]", f.label) });
                    }
                }
                if r.of(m).next().is_none() {
                    let _ = writeln!(s, "  none");
                }
            }
            if r.modules.contains(&Module::Movies) {
                let _ = writeln!(s, "\nSPECIAL CHARACTERS INSTEAD OF SPACES ({})", r.names.len());
                for n in &r.names {
                    let _ = writeln!(s, "  {}  [{}]\n      suggested: {}", n.path.display(), n.chars, n.suggestion);
                }
            }
            let _ = writeln!(s, "\nSPACE THAT CAN BE FREED: {}", human(r.reclaimable()));
            for n in &r.notes {
                let _ = writeln!(s, "Note: {n}");
            }
        }
        if let Some(o) = self.outcome {
            let _ = writeln!(s, "\nACTIONS ({} done, {} skipped, {} failed)", o.count(Status::Done), o.count(Status::Skipped), o.count(Status::Failed));
            for a in &o.records {
                let _ = writeln!(s, "  {}  {:?}  {}  {}{}{}", a.time, a.status, a.action, a.from, if a.to.is_empty() { String::new() } else { format!(" -> {}", a.to) }, if a.detail.is_empty() { String::new() } else { format!("  ({})", a.detail) });
            }
            let _ = writeln!(s, "\nSPACE RECOVERED: {}\nWAITING IN THE RECYCLE BIN: {}", human(o.freed), human(o.in_trash));
            let _ = writeln!(s, "\nMEDIA SERVERS");
            if self.servers.is_empty() {
                let _ = writeln!(s, "  none asked");
            }
            for x in self.servers {
                let _ = writeln!(s, "  {}: {}{}", x.server, if x.ok { "" } else { "NOT refreshed, " }, x.message);
            }
        }
        s
    }

    pub fn json(&self) -> Value {
        let time = |t: std::time::SystemTime| chrono::DateTime::<chrono::Local>::from(t).to_rfc3339();
        let mut v = json!({ "version": env!("CARGO_PKG_VERSION"), "started": self.started, "written": now(), "dry_run": self.outcome.is_none() });
        if let Some(r) = self.result {
            v["scanned"] = json!(r.roots);
            v["modules"] = json!(r.modules);
            v["files_seen"] = json!(r.files_seen);
            v["excluded_files"] = json!(r.excluded_files);
            v["unreadable"] = json!(r.errors);
            v["excluded_folders"] = r.excluded.iter().map(|(p, w)| json!({ "path": p.to_string_lossy(), "reason": w })).collect();
            v["duplicates"] = r
                .groups
                .iter()
                .map(|g| {
                    json!({ "module": g.module, "title": g.title, "detail": g.sub, "hash": g.hash, "reclaimable": g.reclaim(),
                        "files": g.files.iter().map(|f| json!({ "path": f.path.to_string_lossy(), "size": f.size, "modified": time(f.modified), "quality": f.label, "seconds": f.secs, "keep": f.keep })).collect::<Vec<_>>() })
                })
                .collect();
            v["special_characters"] = r.names.iter().map(|n| json!({ "path": n.path.to_string_lossy(), "folder": n.folder, "characters": n.chars, "suggestion": n.suggestion })).collect();
            v["reclaimable"] = json!(r.reclaimable());
            v["notes"] = json!(r.notes);
        }
        if let Some(o) = self.outcome {
            v["actions"] = json!(o.records);
            v["space_recovered"] = json!(o.freed);
            v["space_in_trash"] = json!(o.in_trash);
            v["servers"] = json!(self.servers);
        }
        v
    }

    pub fn csv(&self) -> Result<String, String> {
        let mut w = csv::Writer::from_writer(vec![]);
        let e = |e: csv::Error| e.to_string();
        w.write_record(["type", "module", "group", "detail", "path", "size_bytes", "quality", "result", "destination", "note"]).map_err(e)?;
        if let Some(r) = self.result {
            for g in &r.groups {
                for f in &g.files {
                    w.write_record(["duplicate", g.module.name(), &g.title, &g.sub, &f.path.to_string_lossy(), &f.size.to_string(), &f.label, if f.keep { "keep" } else { "extra" }, "", &g.hash]).map_err(e)?;
                }
            }
            for n in &r.names {
                w.write_record(["special characters", "Movies", "", &n.chars, &n.path.to_string_lossy(), "", "", "", &n.suggestion, ""]).map_err(e)?;
            }
            for (p, why) in &r.excluded {
                w.write_record(["excluded", "", "", why, &p.to_string_lossy(), "", "", "", "", ""]).map_err(e)?;
            }
        }
        if let Some(o) = self.outcome {
            for a in &o.records {
                let st = format!("{:?}", a.status).to_lowercase();
                w.write_record(["action", a.module.name(), "", a.action, &a.from, &a.size.to_string(), "", &st, &a.to, &a.detail]).map_err(e)?;
            }
            for x in self.servers {
                w.write_record(["server", "", x.server, "", "", "", "", if x.ok { "refreshed" } else { "failed" }, "", &x.message]).map_err(e)?;
            }
        }
        let b = w.into_inner().map_err(|e| e.to_string())?;
        String::from_utf8(b).map_err(|e| e.to_string())
    }

    /// Writes the log and its JSON twin; returns the log's path.
    pub fn write(&self, dir: &str, stamp: &str) -> Result<PathBuf, String> {
        let d = Path::new(dir.trim());
        if d.as_os_str().is_empty() {
            return Err("no log folder is set".into());
        }
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        let p = d.join(format!("clonecraft-{stamp}.log"));
        std::fs::write(&p, self.text()).map_err(|e| e.to_string())?;
        std::fs::write(p.with_extension("json"), serde_json::to_string_pretty(&self.json()).unwrap_or_default()).map_err(|e| e.to_string())?;
        Ok(p)
    }
}
