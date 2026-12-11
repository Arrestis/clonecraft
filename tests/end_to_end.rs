use clonecraft::actions::{self, Status};
use clonecraft::config::*;
use clonecraft::dups;
use clonecraft::scan::Progress;
use clonecraft::servers;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;

fn put(root: &Path, p: &str, body: &str) {
    let f = root.join(p);
    fs::create_dir_all(f.parent().unwrap()).unwrap();
    fs::write(f, body).unwrap();
}

fn cfg(root: &Path) -> Config {
    let mut c = Config { roots: vec![root.join("lib").to_string_lossy().into()], quarantine_dir: root.join("lib/q").to_string_lossy().into(), review_dir: root.join("lib/review").to_string_lossy().into(), delete_to: DeleteTo::Permanent, ..Default::default() };
    for r in [&mut c.exclude.movies, &mut c.exclude.tv, &mut c.exclude.files] {
        r.min_size = None;
    }
    // Temp folders sit inside AppData on Windows; the root itself is fine.
    c
}

fn sample() -> tempfile::TempDir {
    let d = tempfile::Builder::new().prefix("cc").tempdir().unwrap();
    let r = d.path();
    put(r, "lib/Movies/The.Matrix.1999.1080p.mkv", "matrix hd");
    put(r, "lib/Movies/The.Matrix.1999.1080p.en.srt", "subs");
    put(r, "lib/Old/The Matrix (1999) 720p.avi", "matrix sd");
    put(r, "lib/Movies/Dune (1984).mkv", "dune old");
    put(r, "lib/Movies/Dune (2021).mkv", "dune new");
    put(r, "lib/TV/Zeta/Season 01/Zeta.S01E02.1080p.mkv", "z102 hd");
    put(r, "lib/TV/Zeta/Season 01/Zeta - 1x02.avi", "z102 sd");
    put(r, "lib/TV/Alpha/Alpha.S02E01.mkv", "a201 one");
    put(r, "lib/TV/Alpha/alpha s02e01.mp4", "a201 two!");
    put(r, "lib/TV/Alpha/Alpha.S01E03.mkv", "a103 one");
    put(r, "lib/TV/Alpha/alpha s01e03.mp4", "a103 two!");
    put(r, "lib/Docs/report.pdf", "same bytes");
    put(r, "lib/Docs/copy/report (1).pdf", "same bytes");
    put(r, "lib/Docs/other.pdf", "othr bytes");
    put(r, "lib/node_modules/report.pdf", "same bytes");
    d
}

fn scan(c: &Config) -> dups::ScanResult {
    dups::run(c, &Progress::default()).unwrap()
}

#[test]
fn finds_everything_in_order() {
    let d = sample();
    let r = scan(&cfg(d.path()));
    let got: Vec<String> = r.groups.iter().map(|g| format!("{:?} {} {}", g.module, g.title, g.sub)).collect();
    assert_eq!(got, ["Movies The Matrix (1999) ", "Tv Alpha S01E03", "Tv Alpha S02E01", "Tv Zeta S01E02", "Files report.pdf 2 identical copies"]);
    assert!(r.groups[0].files[0].path.ends_with("The.Matrix.1999.1080p.mkv"));
    assert!(r.groups.iter().all(|g| g.files.iter().filter(|f| f.keep).count() == 1));
    assert_eq!(r.names.len(), 1);
}

#[test]
fn single_module_and_exclusions() {
    let d = sample();
    let mut c = cfg(d.path());
    c.modules = vec![Module::Tv];
    c.exclude.global.paths.push(d.path().join("lib/TV/Alpha").to_string_lossy().into());
    let r = scan(&c);
    assert_eq!(r.groups.len(), 1);
    assert_eq!(r.groups[0].title, "Zeta");
}

#[test]
fn delete_keeps_one_of_each() {
    let d = sample();
    let c = cfg(d.path());
    let r = scan(&c);
    let steps = actions::plan(&c, &r).unwrap();
    assert!(d.path().join("lib/Old/The Matrix (1999) 720p.avi").exists(), "planning changes nothing");
    let o = actions::execute(&steps, &r, &Progress::default());
    assert_eq!(o.count(Status::Done), 5);
    assert!(o.freed > 0 && o.movies_changed && o.tv_changed);
    for g in &r.groups {
        assert_eq!(g.files.iter().filter(|f| f.path.exists()).count(), 1);
    }
    // Running the same plan again can't remove anything more.
    let o = actions::execute(&steps, &r, &Progress::default());
    assert_eq!(o.count(Status::Done), 0);
}

#[test]
fn never_removes_the_last_copy() {
    let d = sample();
    let c = cfg(d.path());
    let mut r = scan(&c);
    let steps = actions::plan(&c, &r).unwrap();
    // The kept copies vanish between the preview and the clean-up.
    for f in r.groups.iter().flat_map(|g| &g.files).filter(|f| f.keep) {
        fs::remove_file(&f.path).unwrap();
    }
    let o = actions::execute(&steps, &r, &Progress::default());
    assert_eq!(o.count(Status::Done), 0);
    assert!(r.groups.iter().flat_map(|g| &g.files).filter(|f| !f.keep).all(|f| f.path.exists()));
    // And the marks can't be cleared either, even if set wrongly by hand.
    assert!(!r.groups[0].set_keep(0, false));
    for f in &mut r.groups[0].files {
        f.keep = false;
    }
    let steps = actions::plan(&c, &r).unwrap();
    let o = actions::execute(&steps, &r, &Progress::default());
    assert!(o.records.iter().filter(|x| x.from.contains("Matrix")).all(|x| x.status != Status::Done));
}

#[test]
fn hard_links_are_one_file() {
    let d = sample();
    fs::hard_link(d.path().join("lib/Docs/other.pdf"), d.path().join("lib/Docs/linked.pdf")).unwrap();
    let r = scan(&cfg(d.path()));
    assert!(!r.groups.iter().flat_map(|g| &g.files).any(|f| f.path.ends_with("linked.pdf") || f.path.ends_with("other.pdf")));
}

#[test]
fn changed_file_is_left_alone() {
    let d = sample();
    let c = cfg(d.path());
    let r = scan(&c);
    let steps = actions::plan(&c, &r).unwrap();
    for s in &steps {
        fs::write(&s.from, "edited since").unwrap();
    }
    assert_eq!(actions::execute(&steps, &r, &Progress::default()).count(Status::Done), 0);
}

#[test]
fn consolidate_organize_and_rename() {
    let d = sample();
    let mut c = cfg(d.path());
    c.mode = Mode::Consolidate;
    c.organize = true;
    c.rename_special = true;
    assert!(actions::plan(&c, &scan(&c)).is_err(), "needs folders first");
    c.movies_dir = d.path().join("M").to_string_lossy().into();
    c.tv_dir = d.path().join("T").to_string_lossy().into();
    let r = scan(&c);
    let o = actions::execute(&actions::plan(&c, &r).unwrap(), &r, &Progress::default());
    assert_eq!(o.count(Status::Failed), 0, "{:?}", o.records);
    let p = |s: &str| d.path().join(s).exists();
    assert!(p("M/The Matrix (1999)/The Matrix (1999) 1080p.mkv"));
    assert!(p("M/The Matrix (1999)/The Matrix (1999) 1080p.en.srt"));
    assert!(p("T/Zeta/Season 01/Zeta.S01E02.1080p.mkv"));
    // Nothing lost: every duplicate is in the review folder, and later scans skip it.
    for g in &r.groups {
        for f in g.files.iter().filter(|f| !f.keep) {
            assert!(!f.path.exists());
        }
    }
    let moved: Vec<_> = o.records.iter().filter(|x| x.action == "Move duplicate").collect();
    assert_eq!(moved.len(), 5);
    assert!(moved.iter().all(|m| Path::new(&m.to).exists()));
    assert!(scan(&c).groups.is_empty());
}

#[test]
fn moving_never_overwrites() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "a.txt", "a");
    put(d.path(), "b.txt", "b");
    let to = actions::move_file(&d.path().join("a.txt"), &d.path().join("b.txt")).unwrap();
    assert!(to.ends_with("b (2).txt"));
    assert_eq!(fs::read_to_string(d.path().join("b.txt")).unwrap(), "b");
}

#[test]
fn settings_round_trip() {
    let d = tempfile::tempdir().unwrap();
    for n in ["c.yaml", "c.json"] {
        let p = d.path().join(n);
        let mut c = Config::default();
        c.servers.plex.key = "k".into();
        c.save(&p).unwrap();
        assert_eq!(Config::load(&p).unwrap(), c);
    }
    let p = d.path().join("bad.yaml");
    fs::write(&p, "exclude: [").unwrap();
    assert!(Config::load(&p).is_err());
}

#[test]
fn servers_are_asked_properly_and_failures_are_calm() {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut head, mut len) = (String::new(), 0);
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    len = n.trim().parse().unwrap();
                }
                head += &line;
            }
            let mut b = vec![0; len];
            r.read_exact(&mut b).unwrap();
            let body = if head.contains("/library/sections ") { r#"{"MediaContainer":{"Directory":[{"key":"1","type":"movie","title":"Films"},{"key":"2","type":"show","title":"Shows"}]}}"# } else { "{}" };
            write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            tx.send(format!("{head}{}", String::from_utf8_lossy(&b))).unwrap();
        }
    });
    let s = |u: &str| Server { enabled: true, url: u.into(), key: "secret".into() };
    let all = Servers { plex: s(&url), radarr: s(&url), sonarr: s("http://127.0.0.1:1"), jellyfin: s(&url) };
    let r = servers::refresh(&all, true, true);
    assert_eq!(r.iter().map(|x| x.ok).collect::<Vec<_>>(), [true, true, false, true], "{r:?}");
    assert!(r.iter().all(|x| !x.message.contains("secret")));
    let asked: Vec<String> = rx.try_iter().collect();
    let has = |a: &str, b: &str| asked.iter().any(|q| q.contains(a) && q.contains(b));
    assert!(has("GET /library/sections/1/refresh", "secret") && has("GET /library/sections/2/refresh", "secret"));
    assert!(has("POST /api/v3/command", "RescanMovie"));
    assert!(has("POST /Library/Refresh", "MediaBrowser Token=\"secret\""));
    // Off means off.
    let off = Servers { plex: Server::default(), radarr: Server::default(), sonarr: Server::default(), jellyfin: Server::default() };
    assert!(servers::refresh(&off, true, true).is_empty());
}
