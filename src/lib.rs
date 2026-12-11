//! CloneCraft: find duplicate movies, TV episodes and files, and tidy them up safely.
pub mod actions;
pub mod audit;
pub mod cli;
pub mod config;
pub mod dups;
#[cfg(feature = "gui")]
pub mod gui;
pub mod media;
pub mod parse;
pub mod scan;
pub mod servers;

pub fn human(n: u64) -> String {
    const U: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 5 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else if v >= 100.0 {
        format!("{v:.0} {}", U[i])
    } else {
        format!("{v:.1} {}", U[i])
    }
}

/// "500MB", "1.5 GB", "2048" -> bytes.
pub fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim().to_ascii_lowercase().replace(' ', "");
    let split = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
    let n: f64 = s[..split].parse().ok()?;
    if !n.is_finite() || n < 0.0 {
        return None;
    }
    let m = match s[split..].trim_end_matches("ib").trim_end_matches('b') {
        "" => 1.0,
        "k" => 1024.0,
        "m" => 1048576.0,
        "g" => 1073741824.0,
        "t" => 1099511627776.0,
        _ => return None,
    };
    Some((n * m) as u64)
}

/// "1 file", "2 files".
pub fn count(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else if let Some(w) = what.strip_suffix('y').filter(|w| !w.ends_with(['a', 'e', 'o', 'u'])) {
        format!("{n} {w}ies")
    } else {
        format!("{n} {what}s")
    }
}
