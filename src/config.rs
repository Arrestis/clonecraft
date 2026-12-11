use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Module {
    Movies,
    Tv,
    Files,
}
impl Module {
    pub const ALL: [Module; 3] = [Module::Movies, Module::Tv, Module::Files];
    pub fn name(self) -> &'static str {
        match self {
            Module::Movies => "Movies",
            Module::Tv => "TV shows",
            Module::Files => "All files",
        }
    }
}

macro_rules! choice {
    ($n:ident { $($v:ident = $l:literal),+ $(,)? } default $d:ident) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, clap::ValueEnum)]
        #[serde(rename_all = "lowercase")]
        pub enum $n { $($v),+ }
        impl $n {
            pub const ALL: &'static [$n] = &[$($n::$v),+];
            pub fn label(self) -> &'static str { match self { $($n::$v => $l),+ } }
        }
        impl Default for $n { fn default() -> Self { $n::$d } }
    };
}
choice!(Verify { Off = "Title and year only", Duration = "Also compare running time", Hash = "Only byte-for-byte copies" } default Duration);
choice!(KeepMedia { Quality = "Best quality", Bitrate = "Highest bitrate", Largest = "Largest file", Newest = "Newest file", Oldest = "Oldest file", Preferred = "Preferred folder order" } default Quality);
choice!(KeepFiles { Oldest = "Oldest file", Newest = "Newest file", Shortest = "Shortest path", Preferred = "Preferred folder order" } default Oldest);
choice!(Mode { Delete = "Delete duplicates", Consolidate = "Consolidate" } default Delete);
choice!(DeleteTo { Trash = "Recycle Bin / Trash", Quarantine = "Quarantine folder", Permanent = "Delete permanently" } default Trash);
choice!(HashKind { Blake3 = "BLAKE3 (fast)", Sha256 = "SHA-256" } default Blake3);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    /// Full paths of files or folders to leave alone.
    pub paths: Vec<String>,
    /// Exact file or folder names, anywhere.
    pub names: Vec<String>,
    /// File extensions, without the dot.
    pub extensions: Vec<String>,
    /// Glob patterns, e.g. `**/samples/**` or `*-trailer.*`.
    pub globs: Vec<String>,
    /// Regular expressions tested against the full path.
    pub regexes: Vec<String>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Exclude {
    /// Skip operating-system and program folders.
    pub system_folders: bool,
    pub global: Rules,
    pub movies: Rules,
    pub tv: Rules,
    pub files: Rules,
}

fn sv(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

impl Default for Exclude {
    fn default() -> Self {
        let media = || Rules {
            extensions: sv(&["nfo", "srt", "sub", "idx", "ass", "jpg", "png", "part", "!qb", "crdownload"]),
            names: sv(&["sample", "samples", "trailer", "trailers", "extras", "featurettes", "behind the scenes", "deleted scenes", "interviews", "plex versions"]),
            globs: sv(&["*-trailer.*", "*-sample.*", "*.sample.*", "sample.*", "sample-*"]),
            ..Default::default()
        };
        Exclude {
            system_folders: true,
            global: Rules {
                names: sv(&[".git", ".svn", "node_modules", ".ds_store", "thumbs.db", "desktop.ini"]),
                extensions: sv(&["lock", "lck", "tmp"]),
                globs: sv(&["~$*"]),
                ..Default::default()
            },
            movies: Rules { min_size: Some(50 << 20), ..media() },
            tv: Rules { min_size: Some(10 << 20), ..media() },
            files: Rules { min_size: Some(10 << 10), ..Default::default() },
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    pub enabled: bool,
    pub url: String,
    /// API key or token.
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Servers {
    pub plex: Server,
    pub radarr: Server,
    pub sonarr: Server,
    pub jellyfin: Server,
}
impl Default for Servers {
    fn default() -> Self {
        let s = |u: &str| Server { enabled: false, url: u.into(), key: String::new() };
        Servers { plex: s("http://localhost:32400"), radarr: s("http://localhost:7878"), sonarr: s("http://localhost:8989"), jellyfin: s("http://localhost:8096") }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Empty means every drive.
    pub roots: Vec<String>,
    pub modules: Vec<Module>,
    pub exclude: Exclude,
    pub verify_movies: Verify,
    pub duration_tolerance_secs: f64,
    pub check_folder_names: bool,
    pub keep_media: KeepMedia,
    pub keep_files: KeepFiles,
    /// Earlier entries win.
    pub preferred_paths: Vec<String>,
    pub hash: HashKind,
    pub mode: Mode,
    pub delete_to: DeleteTo,
    /// Used for "quarantine".
    pub quarantine_dir: String,
    /// Where "consolidate" moves the duplicates.
    pub review_dir: String,
    /// In consolidate mode, also file the kept copies neatly.
    pub organize: bool,
    pub movies_dir: String,
    pub tv_dir: String,
    pub rename_special: bool,
    pub log_dir: String,
    pub servers: Servers,
}
impl Default for Config {
    fn default() -> Self {
        let home = dirs::document_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("."));
        let base = home.join("CloneCraft");
        let p = |s: &str| base.join(s).to_string_lossy().into_owned();
        Config {
            roots: vec![],
            modules: Module::ALL.to_vec(),
            exclude: Exclude::default(),
            verify_movies: Verify::default(),
            duration_tolerance_secs: 90.0,
            check_folder_names: true,
            keep_media: KeepMedia::default(),
            keep_files: KeepFiles::default(),
            preferred_paths: vec![],
            hash: HashKind::default(),
            mode: Mode::default(),
            delete_to: DeleteTo::default(),
            quarantine_dir: p("Quarantine"),
            review_dir: p("Duplicates"),
            organize: false,
            movies_dir: String::new(),
            tv_dir: String::new(),
            rename_special: false,
            log_dir: p("Logs"),
            servers: Servers::default(),
        }
    }
}

impl Config {
    pub fn default_path() -> PathBuf {
        for n in ["clonecraft.yaml", "clonecraft.json"] {
            let here = PathBuf::from(n);
            if here.is_file() {
                return here;
            }
        }
        dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("CloneCraft").join("clonecraft.yaml")
    }

    /// A missing file gives the defaults; a broken one is an error, never silently ignored
    /// (its exclusions may be protecting something).
    pub fn load(path: &Path) -> Result<Config, String> {
        if !path.exists() {
            return Ok(Config::default());
        }
        let t = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let r = if is_json(path) { serde_json::from_str(&t).map_err(|e| e.to_string()) } else { serde_yaml::from_str(&t).map_err(|e| e.to_string()) };
        r.map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let t = if is_json(path) { serde_json::to_string_pretty(self).map_err(|e| e.to_string())? } else { serde_yaml::to_string(self).map_err(|e| e.to_string())? };
        std::fs::write(path, t).map_err(|e| e.to_string())
    }

    /// `.env` in the current folder, then the environment: CLONECRAFT_PLEX_URL, CLONECRAFT_PLEX_KEY, ...
    /// Applied to a copy used for running, so keys from here are never written to the settings file.
    pub fn with_env(mut self) -> Config {
        let mut vars = std::collections::HashMap::new();
        if let Ok(t) = std::fs::read_to_string(".env") {
            for l in t.lines() {
                let l = l.trim().trim_start_matches("export ");
                if l.starts_with('#') {
                    continue;
                }
                if let Some((k, v)) = l.split_once('=') {
                    vars.insert(k.trim().to_string(), v.trim().trim_matches(['"', '\'']).to_string());
                }
            }
        }
        vars.extend(std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))));
        let s = &mut self.servers;
        for (n, s) in [("PLEX", &mut s.plex), ("RADARR", &mut s.radarr), ("SONARR", &mut s.sonarr), ("JELLYFIN", &mut s.jellyfin)] {
            if let Some(u) = vars.get(&format!("CLONECRAFT_{n}_URL")) {
                s.url = u.clone();
            }
            for k in ["KEY", "TOKEN"] {
                if let Some(u) = vars.get(&format!("CLONECRAFT_{n}_{k}")) {
                    s.key = u.clone();
                    s.enabled = true;
                }
            }
        }
        self
    }
}

fn is_json(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"))
}
