//! Reading movie and episode names.
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

pub const VIDEO: &[&str] = &["mkv", "mp4", "avi", "m4v", "mov", "wmv", "mpg", "mpeg", "ts", "m2ts", "webm", "flv", "vob", "divx", "ogm", "3gp"];
pub const SIDECAR: &[&str] = &["srt", "sub", "idx", "ass", "ssa", "vtt", "nfo", "jpg", "jpeg", "png", "tbn"];

pub fn is_video(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| VIDEO.contains(&e.to_ascii_lowercase().as_str()))
}

macro_rules! re {
    ($n:ident, $r:literal) => {
        static $n: LazyLock<Regex> = LazyLock::new(|| Regex::new($r).unwrap());
    };
}

re!(SXXEXX, r"(?i)(?:^|[^a-z0-9])s(\d{1,4})[\s._-]*e(\d{1,4})((?:[\s._]*-?[\s._]*e\d{1,4}|-\d{1,3}\b)*)");
re!(NXNN, r"(?i)(?:^|[^a-z0-9])(\d{1,2})x(\d{2,3})((?:-(?:\d{1,2}x)?\d{2,3})*)(?:[^0-9a-z]|$)");
re!(NX, r"(?i)\d+x");
re!(LONG, r"(?i)season[\s._-]*(\d{1,3})[\s._,-]*episode[\s._-]*(\d{1,4})");
re!(DATED, r"(?:^|[^0-9])((?:19|20)\d{2})[.\-_ ](0[1-9]|1[0-2])[.\-_ ](0[1-9]|[12]\d|3[01])(?:[^0-9]|$)");
re!(SEASON_DIR, r"(?i)^(?:season|series|staffel|saison|s)[\s._-]*(\d{1,4})$|^(specials)$");
re!(EP_ONLY, r"(?i)^(?:e|ep|episode)?[\s._-]*(\d{1,3})(?:[\s._-]|$)");
re!(NUM, r"\d+");
re!(YEAR, r"(?:^|[^0-9A-Za-z])((?:19|20)\d{2})(?:[^0-9A-Za-z]|$)");
re!(TAG, r"(?i)(?:^|[\s._\-\[\](){}+~])(480[pi]|576[pi]|720[pi]|1080[pi]|1440p|2160p|4k|uhd|blu-?ray|bdrip|brrip|web-?dl|web-?rip|web|hdtv|hdrip|dvd-?rip|dvdscr|dvd|remux|x26[45]|h\.?26[45]|hevc|xvid|divx|av1|10bit|hdr10?|proper|repack|multi|dubbed|subbed|unrated|extended|remastered|theatrical|imax|director'?s?.cut|final.cut|special.edition|criterion|cd\d|part\d|disc\d)(?:[\s._\-\[\](){}+~]|$)");
re!(EDITION, r"(?i)(?:^|[^a-z0-9])(director'?s?[\s._-]*cut|final[\s._-]*cut|extended|unrated|theatrical|remastered|imax|special[\s._-]*edition|redux|uncut|criterion|3d|half-?sbs|hsbs|black[\s._-]*and[\s._-]*chrome)(?:[^a-z0-9]|$)");
re!(PART, r"(?i)[\s._\-(\[](?:cd|part|pt|disc|disk|dvd)[\s._-]*(\d{1,2})(?:[^0-9a-z]|$)");

#[derive(Clone, Debug, PartialEq)]
pub struct Movie {
    pub title: String,
    pub year: Option<u16>,
    /// Cuts and parts that are different films on disk, never duplicates of each other.
    pub edition: String,
}
impl Movie {
    pub fn key(&self) -> String {
        format!("{}|{}|{}", norm(&self.title), self.year.unwrap_or(0), self.edition)
    }
    /// "The Matrix (1999)"
    pub fn folder(&self) -> String {
        match self.year {
            Some(y) => format!("{} ({y})", self.title),
            None => self.title.clone(),
        }
    }
    pub fn display(&self) -> String {
        let mut s = self.folder();
        if !self.edition.is_empty() {
            s += &format!(" - {}", self.edition);
        }
        s
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Episode {
    pub series: String,
    /// 0 is specials; dated shows use the year.
    pub season: u32,
    pub code: String,
    pub variant: String,
}
impl Episode {
    pub fn key(&self) -> String {
        format!("{}|{}|{}", norm(&self.series), self.code, self.variant)
    }
}

/// Lower-case words only, so "The.Matrix" and "The Matrix" compare equal.
pub fn norm(s: &str) -> String {
    let s = s.to_lowercase().replace('&', " and ").replace(['\'', '’', '`'], "");
    let s: String = s.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let mut w: Vec<&str> = s.split_whitespace().collect();
    if w.len() > 1 && matches!(w[w.len() - 1], "the" | "a" | "an") {
        let l = w.pop().unwrap();
        w.insert(0, l);
    }
    w.join(" ")
}

fn tidy(s: &str) -> String {
    let s: String = s.chars().map(|c| if matches!(c, '.' | '_' | '~' | '+') { ' ' } else { c }).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ").trim_matches([' ', '-', '(', '[', '{']).to_string()
}

/// The last plausible year that isn't the very start of the name, so "2012.2009" and "1917 (2019)" work.
fn find_year(stem: &str) -> Option<(usize, u16)> {
    let max = chrono::Datelike::year(&chrono::Local::now()) as u16 + 1;
    let limit = TAG.find(stem).map_or(stem.len(), |m| m.start());
    let mut best = None;
    let mut at = 0;
    while let Some(m) = YEAR.captures_at(stem, at).and_then(|c| c.get(1)) {
        let y: u16 = m.as_str().parse().unwrap_or(0);
        let has_title = stem[..m.start()].chars().any(char::is_alphanumeric);
        // A year after the quality tags is only trusted if there was none before them.
        if y <= max && has_title && (m.start() <= limit + 1 || best.is_none()) {
            best = Some((m.start(), y));
        }
        at = m.end();
    }
    best
}

/// Byte offset where the title stops, and the year.
fn title_end(stem: &str) -> (usize, Option<u16>) {
    let tag = TAG.find(stem).map(|m| m.start()).filter(|&i| i > 0);
    match (find_year(stem), tag) {
        (Some((y, n)), Some(t)) => (y.min(t), Some(n)),
        (Some((y, n)), None) => (y, Some(n)),
        (None, Some(t)) => (t, None),
        (None, None) => (stem.len(), None),
    }
}

/// Cuts ("extended") are read after the title only, parts ("cd2") anywhere.
fn edition(stem: &str, from: usize) -> String {
    let mut e: Vec<String> = EDITION.captures_iter(&stem[from..]).map(|c| norm(&c[1]).replace("director s", "directors")).collect();
    e.extend(PART.captures_iter(stem).map(|c| format!("part {}", c[1].trim_start_matches('0'))));
    e.sort();
    e.dedup();
    e.join(", ")
}

pub fn movie(p: &Path) -> Option<Movie> {
    let stem = p.file_stem()?.to_str()?;
    let (end, mut year) = title_end(stem);
    let mut title = tidy(&stem[..end]);
    if year.is_none() {
        if let Some(folder) = p.parent().and_then(|d| d.file_name()).and_then(|f| f.to_str()) {
            let (fe, fy) = title_end(folder);
            let ft = tidy(&folder[..fe]);
            // Only when the folder is really about this film.
            if fy.is_some() && norm(&ft).replace(' ', "") == norm(&title).replace(' ', "") {
                year = fy;
                title = ft;
            }
        }
    }
    if norm(&title).is_empty() {
        return None;
    }
    Some(Movie { edition: edition(stem, end), title, year })
}

fn series_name(raw: &str) -> String {
    let mut t = tidy(raw);
    // "Show 2005" and "Show (2005)" read the same, but the year stays: remakes differ.
    let year = YEAR.captures(&t).and_then(|c| c.get(1)).filter(|m| m.start() > 0 && m.end() >= t.trim_end_matches([')', ']']).len()).map(|m| (m.start(), m.as_str().to_string()));
    if let Some((i, y)) = year {
        t = format!("{} ({y})", t[..i].trim_end_matches([' ', '(', '[', '-']));
    }
    t.trim_end_matches([' ', '-', '(', '[']).to_string()
}

fn folder_series(p: &Path) -> (Option<u32>, String) {
    let mut d = p.parent();
    let mut season = None;
    if let Some(n) = d.and_then(|d| d.file_name()).and_then(|n| n.to_str()) {
        if let Some(c) = SEASON_DIR.captures(n.trim()) {
            season = Some(c.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0));
            d = d.and_then(|d| d.parent());
        }
    }
    (season, d.and_then(|d| d.file_name()).and_then(|n| n.to_str()).map(series_name).unwrap_or_default())
}

pub fn episode(p: &Path) -> Option<Episode> {
    let stem = p.file_stem()?.to_str()?;
    let (dir_season, dir_series) = folder_series(p);
    let pick = |raw: &str| {
        let s = series_name(raw);
        if norm(&s).is_empty() {
            dir_series.clone()
        } else {
            s
        }
    };
    for (re, extra) in [(&*SXXEXX, true), (&*NXNN, true), (&*LONG, false)] {
        let Some(c) = re.captures(stem) else { continue };
        let season: u32 = c[1].parse().ok()?;
        let first: u32 = c[2].parse().ok()?;
        let mut eps = vec![first];
        if extra {
            let x = c.get(3).map_or("", |m| m.as_str());
            let nx = NX.replace_all(x, "");
            let nums: Vec<u32> = NUM.find_iter(&nx).filter_map(|m| m.as_str().parse().ok()).filter(|&n| n > first && n < first + 30).collect();
            // "E01-E03" means one to three.
            match nums.as_slice() {
                [l] if x.contains('-') => eps.extend(first + 1..=*l),
                n => eps.extend(n),
            }
        }
        let code = format!("S{season:02}{}", eps.iter().map(|e| format!("E{e:02}")).collect::<String>());
        let all = c.get(0).unwrap();
        let series = pick(&stem[..all.start()]);
        if norm(&series).is_empty() {
            return None;
        }
        return Some(Episode { series, season, code, variant: edition(stem, all.end()) });
    }
    if let Some(c) = DATED.captures(stem) {
        let before = &stem[..c.get(1).unwrap().start()];
        // A dated home video in a random folder isn't a show.
        if !norm(before).is_empty() || (dir_season.is_some() && !norm(&dir_series).is_empty()) {
            return Some(Episode { series: pick(before), season: c[1].parse().ok()?, code: format!("{}-{}-{}", &c[1], &c[2], &c[3]), variant: String::new() });
        }
    }
    if let (Some(season), Some(c)) = (dir_season, EP_ONLY.captures(stem)) {
        let e: u32 = c[1].parse().ok()?;
        if norm(&dir_series).is_empty() {
            return None;
        }
        return Some(Episode { series: dir_series, season, code: format!("S{season:02}E{e:02}"), variant: edition(stem, c.get(1).unwrap().end()) });
    }
    None
}

/// Anything filed like an episode must not be treated as a film, even if it couldn't be fully read.
pub fn looks_like_tv(p: &Path) -> bool {
    folder_series(p).0.is_some() || episode(p).is_some() || p.file_stem().and_then(|s| s.to_str()).is_some_and(|s| SXXEXX.is_match(s))
}

// ---------------------------------------------------------------- special characters

const KEEP_HYPHEN: &[&str] = &[
    "spider-man", "x-men", "wall-e", "ant-man", "kick-ass", "catch-22", "face-off", "half-blood", "re-animator", "sci-fi", "t-rex", "u-571", "semi-pro", "butt-head", "jean-claude", "x-ray",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Special {
    /// The characters standing in for spaces.
    pub chars: Vec<char>,
    /// Suggested name without extension.
    pub suggestion: String,
}

/// A dot belonging to dotted initials, as in S.W.A.T.
fn acronym_at(c: &[char], i: usize) -> bool {
    let lone = |j: usize| c[j].is_alphabetic() && (j == 0 || !c[j - 1].is_alphanumeric()) && (j + 1 >= c.len() || !c[j + 1].is_alphanumeric());
    if c[i] != '.' || i == 0 || !lone(i - 1) {
        return false;
    }
    (i >= 3 && c[i - 2] == '.' && lone(i - 3)) || (i + 1 < c.len() && lone(i + 1))
}

/// Carries a year or a quality tag, so it's a film rather than a home clip.
pub fn is_release_name(stem: &str) -> bool {
    title_end(stem).0 < stem.len()
}

/// Find punctuation used instead of spaces in the title part of a movie name (no extension).
pub fn special(stem: &str) -> Option<Special> {
    let (end, year) = title_end(stem);
    let title: Vec<char> = stem[..end].chars().collect();
    let core_len = title.iter().rposition(|c| c.is_alphanumeric()).map_or(0, |i| i + 1);
    if core_len == 0 {
        return None;
    }
    let after = stem[end..].chars().next();
    let has_space = title[..core_len].contains(&' ');
    let mut joins: Vec<(usize, char)> = vec![];
    for i in 1..title.len() {
        let c = title[i];
        if !matches!(c, '.' | '_' | '-' | '+' | '~' | '=' | '#' | ',' | ';' | '%') {
            continue;
        }
        let prev = title[i - 1];
        let Some(next) = title.get(i + 1).copied().or(after) else { continue };
        let prev_ok = prev.is_alphanumeric() || prev == c;
        // "Title.(1999)" counts; "Title. (1999)" and "Mr. X" don't.
        let next_ok = next.is_alphanumeric() || next == c || (i >= core_len && matches!(next, '(' | '['));
        if !prev_ok || !next_ok {
            continue;
        }
        if c == '%' && !(title.get(i + 1) == Some(&'2') && title.get(i + 2) == Some(&'0')) {
            continue;
        }
        // S.W.A.T, 2.0 and 1,000 are fine.
        if acronym_at(&title, i) || (matches!(c, '.' | ',') && prev.is_ascii_digit() && next.is_ascii_digit() && i < core_len) {
            continue;
        }
        joins.push((i, c));
    }
    let known = KEEP_HYPHEN.contains(&title[..core_len].iter().collect::<String>().to_lowercase().as_str());
    let mut bad: Vec<char> = vec![];
    for &(_, c) in &joins {
        let k = joins.iter().filter(|j| j.1 == c).count();
        let flag = match c {
            '_' | '%' => true,
            '-' => !has_space && k >= 2,
            '.' | '~' | '=' | '+' | '#' => !has_space || k >= 2,
            _ => !has_space && k >= 2,
        };
        if flag && !bad.contains(&c) {
            bad.push(c);
        }
    }
    if bad.is_empty() {
        return None;
    }
    let mut t = String::new();
    let mut skip = 0;
    for i in 0..title.len() {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        if !joins.iter().any(|j| j.0 == i && bad.contains(&j.1)) {
            t.push(title[i]);
            continue;
        }
        if title[i] == '%' {
            skip = 2;
        }
        // Keep hyphens that belong to the word.
        if title[i] == '-' && i < core_len {
            let start = title[..i].iter().rposition(|c| !c.is_alphanumeric()).map_or(0, |j| j + 1);
            let r: String = title[i + 1..].iter().take_while(|c| c.is_alphanumeric()).collect();
            let l: String = title[start..i].iter().collect();
            if known || KEEP_HYPHEN.contains(&format!("{l}-{r}").to_lowercase().as_str()) {
                t.push('-');
                continue;
            }
        }
        t.push(' ');
    }
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = t.trim_end_matches(['(', '[', '{', ' ', '-', '_']).to_string();
    let mut tail = &stem[end..];
    if let Some(y) = year {
        out += &format!(" ({y})");
        tail = tail.strip_prefix(&y.to_string()).unwrap_or(tail);
    }
    let tail = clean_tail(tail);
    if !tail.is_empty() {
        out += " ";
        out += &tail;
    }
    (out != stem).then_some(Special { chars: bad, suggestion: out })
}

/// Quality tags keep their meaning: 5.1 and H.264 stay together.
fn clean_tail(s: &str) -> String {
    let c: Vec<char> = s.trim_start_matches([')', ']', '}', '.', '_', '-', ' ', '~', '+']).chars().collect();
    let mut o = String::new();
    for i in 0..c.len() {
        let next_digit = c.get(i + 1).is_some_and(|c| c.is_ascii_digit());
        let one_digit = i > 0 && c[i - 1].is_ascii_digit() && (i < 2 || !c[i - 2].is_ascii_digit());
        let keep = c[i] == '.' && next_digit && i > 0 && (one_digit || matches!(c[i - 1], 'H' | 'h'));
        o.push(if matches!(c[i], '.' | '_' | '~' | '+') && !keep { ' ' } else { c[i] });
    }
    o.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------- quality

/// Score from the name, optionally improved by the real picture size.
pub fn quality(name: &str, dims: Option<(u32, u32)>) -> (i64, String) {
    let n = format!(" {} ", norm(name));
    let has = |w: &[&str]| w.iter().any(|w| n.contains(&format!(" {w} ")));
    let named = [(2160, &["2160p", "4k", "uhd"][..]), (1440, &["1440p"]), (1080, &["1080p", "1080i"]), (720, &["720p"]), (576, &["576p", "576i"]), (480, &["480p", "480i"])];
    let res = match dims {
        Some((w, h)) if w > 0 && h > 0 => {
            // Wide films are cropped in height, so the width decides too.
            match h.max((w as u64 * 9 / 16) as u32) {
                1800.. => 2160,
                1300.. => 1440,
                900.. => 1080,
                650.. => 720,
                540.. => 576,
                _ => 480,
            }
        }
        _ => named.iter().find(|x| has(x.1)).map_or(0, |x| x.0),
    };
    let mut s = match res {
        2160 => 5000,
        1440 => 4500,
        1080 => 4000,
        720 => 3000,
        576 => 2200,
        480 => 2000,
        _ => 1000,
    };
    let mut label: Vec<String> = match res {
        0 => vec![],
        2160 => vec!["4K".into()],
        r => vec![format!("{r}p")],
    };
    let sources = [
        (&["remux"][..], 500, "Remux"),
        (&["cam", "camrip", "hdcam", "telesync", "hdts", "screener", "dvdscr"], -3500, "CAM"),
        (&["bluray", "blu ray", "bdrip", "brrip"], 400, "BluRay"),
        (&["webrip", "web rip"], 250, "WEBRip"),
        (&["web dl", "webdl", "web"], 300, "WEB"),
        (&["hdtv"], 150, "HDTV"),
        (&["dvdrip", "dvd", "dvd rip"], 100, "DVD"),
    ];
    if let Some((_, p, l)) = sources.iter().find(|x| has(x.0)) {
        s += p;
        label.push(l.to_string());
    }
    for (w, p, l) in [(&["hdr", "hdr10", "hdr10plus", "dv", "dovi", "dolby vision"][..], 60, "HDR"), (&["x265", "h265", "h 265", "hevc", "av1"], 50, "HEVC"), (&["atmos", "truehd", "dts hd"], 40, "HD audio"), (&["proper", "repack"], 10, "Proper")] {
        if has(w) {
            s += p;
            label.push(l.into());
        }
    }
    (s, label.join(", "))
}

/// A name that is safe as a single path component everywhere.
pub fn safe_name(s: &str) -> String {
    let t: String = s.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { ' ' } else { c }).collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches(['.', ' ']).to_string();
    let base = t.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (base.len() == 4 && (base.starts_with("COM") || base.starts_with("LPT")));
    if t.is_empty() || reserved {
        format!("_{t}")
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn m(s: &str) -> Movie {
        movie(Path::new(s)).unwrap()
    }
    fn sp(s: &str) -> Option<String> {
        special(s).map(|s| s.suggestion)
    }

    #[test]
    fn movies() {
        assert_eq!(m("The.Matrix.1999.1080p.mkv").key(), m("The Matrix (1999).mp4").key());
        assert_eq!(m("Matrix, The (1999).mp4").key(), m("the_matrix_1999_720p.avi").key());
        assert_eq!(m("2012.2009.mkv").year, Some(2009));
        assert_eq!(m("2012.2009.mkv").title, "2012");
        assert_eq!(m("Blade.Runner.2049.2017.2160p.mkv").title, "Blade Runner 2049");
        assert_eq!(m("1917 (2019).mkv").title, "1917");
        assert_eq!(m("2012.mkv").year, None);
        assert_ne!(m("Aliens.1986.Directors.Cut.mkv").key(), m("Aliens.1986.mkv").key());
        assert_ne!(m("Film 1999 cd1.avi").key(), m("Film 1999 cd2.avi").key());
        assert_ne!(m("Film part1 1999.avi").key(), m("Film part2 1999.avi").key());
        assert_eq!(m("/x/Heat (1995)/Heat.mkv").year, Some(1995));
        assert_ne!(m("Dune.1984.mkv").key(), m("Dune.2021.mkv").key());
    }

    #[test]
    fn episodes() {
        let e = |s: &str| episode(Path::new(s));
        let a = e("Breaking.Bad.S01E02.720p.mkv").unwrap();
        assert_eq!((a.series.as_str(), a.season, a.code.as_str()), ("Breaking Bad", 1, "S01E02"));
        assert_eq!(a.key(), e("Breaking Bad - 1x02 - Title.avi").unwrap().key());
        assert_eq!(a.key(), e("/tv/Breaking Bad/Season 01/02 - Cat.mkv").unwrap().key());
        assert_eq!(a.key(), e("/tv/Breaking Bad/Season 1/S01E02.mkv").unwrap().key());
        assert_eq!(e("Show.S01E01E02.mkv").unwrap().code, "S01E01E02");
        assert_eq!(e("Show.S01E01-E03.mkv").unwrap().code, "S01E01E02E03");
        assert_eq!(e("The.Daily.Show.2024.01.15.mkv").unwrap().code, "2024-01-15");
        assert!(e("The Matrix (1999) 1920x1080.mkv").is_none());
        assert!(e("The.Matrix.1999.1080p.x264.mkv").is_none());
        assert_ne!(e("Battlestar Galactica (1978) S01E01.mkv").unwrap().key(), e("Battlestar Galactica (2003) S01E01.mkv").unwrap().key());
    }

    #[test]
    fn specials() {
        assert_eq!(sp("The.Matrix.1999.1080p").as_deref(), Some("The Matrix (1999) 1080p"));
        assert_eq!(sp("Inception_2010_BluRay").as_deref(), Some("Inception (2010) BluRay"));
        assert_eq!(sp("Spider-Man-2002").as_deref(), Some("Spider-Man (2002)"));
        assert_eq!(sp("The-Dark-Knight-2008-1080p").as_deref(), Some("The Dark Knight (2008) 1080p"));
        assert_eq!(sp("Toy~Story+1995").as_deref(), Some("Toy Story (1995)"));
        assert_eq!(sp("The.Thing.(1982).DTS.5.1.x264-GRP").as_deref(), Some("The Thing (1982) DTS 5.1 x264-GRP"));
        for ok in [
            "Spider-Man (2002)", "Spider-Man 2002 1080p.BluRay.x264", "WALL-E (2008)", "S.W.A.T. (2003)", "Mr. Nobody (2009)", "Face-Off (1997)", "The Matrix (1999).1080p.x264-GRP",
            "Movie 2.0 (2018)", "X-Men - First Class (2011)", "Se7en (1995)", "Heat", "Romeo + Juliet (1996)", "The Matrix (1999) [1080p]",
        ] {
            assert_eq!(sp(ok), None, "{ok}");
        }
    }

    #[test]
    fn scores() {
        assert!(quality("a 2160p", None).0 > quality("a 1080p remux", None).0);
        assert!(quality("a 720p bluray", None).0 > quality("a 1080p cam", None).0);
        assert_eq!(quality("a", Some((1920, 800))).1, "1080p");
        assert_eq!(safe_name("AC/DC: Live?"), "AC DC Live");
    }
}
