//! Asking Plex, Radarr, Sonarr and Jellyfin to look again. A server that's off never stops the run.
use crate::config::{Server, Servers};
use std::time::Duration;

#[derive(Clone, Debug, serde::Serialize)]
pub struct Reply {
    pub server: &'static str,
    pub ok: bool,
    pub message: String,
}

pub const NAMES: [&str; 4] = ["Plex", "Radarr", "Sonarr", "Jellyfin"];

pub fn get<'a>(s: &'a Servers, name: &str) -> &'a Server {
    match name {
        "Plex" => &s.plex,
        "Radarr" => &s.radarr,
        "Sonarr" => &s.sonarr,
        _ => &s.jellyfin,
    }
}
pub fn get_mut<'a>(s: &'a mut Servers, name: &str) -> &'a mut Server {
    match name {
        "Plex" => &mut s.plex,
        "Radarr" => &mut s.radarr,
        "Sonarr" => &mut s.sonarr,
        _ => &mut s.jellyfin,
    }
}

fn request(method: &str, s: &Server, path: &str, name: &str) -> ureq::Request {
    let base = s.url.trim().trim_end_matches('/');
    let base = if base.contains("://") { base.to_string() } else { format!("http://{base}") };
    let key = s.key.trim();
    // No redirects: the key must not follow one to somewhere else.
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).redirects(0).build();
    let r = agent.request(method, &format!("{base}{path}")).set("Accept", "application/json");
    match name {
        "Plex" => r.set("X-Plex-Token", key),
        "Jellyfin" => r.set("Authorization", &format!("MediaBrowser Token=\"{key}\"")),
        _ => r.set("X-Api-Key", key),
    }
}

fn explain(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(401 | 403, _) => "it answered, but the key was not accepted".into(),
        ureq::Error::Status(404, _) => "it answered, but the address looks wrong".into(),
        ureq::Error::Status(c, _) => format!("it answered with error {c}"),
        ureq::Error::Transport(t) => match t.kind() {
            ureq::ErrorKind::InvalidUrl | ureq::ErrorKind::UnknownScheme => "the address isn't valid".into(),
            _ => "could not be reached; is it running?".into(),
        },
    }
}

fn ready(s: &Server) -> Result<(), String> {
    if s.url.trim().is_empty() {
        return Err("no address set".into());
    }
    if s.key.trim().is_empty() {
        return Err("no key set".into());
    }
    Ok(())
}

fn call(method: &str, s: &Server, path: &str, name: &str) -> Result<ureq::Response, String> {
    let r = request(method, s, path, name).call().map_err(explain)?;
    if r.status() >= 300 {
        return Err("it sent us to another address; enter that one instead".into());
    }
    Ok(r)
}

/// Is it there, and is the key right?
pub fn test(name: &'static str, s: &Server) -> Reply {
    let go = || -> Result<String, String> {
        ready(s)?;
        match name {
            "Plex" => {
                let n = sections(s)?.len();
                Ok(format!("connected, {}", if n == 1 { "1 library".into() } else { format!("{n} libraries") }))
            }
            _ => {
                let j: serde_json::Value = call("GET", s, if name == "Jellyfin" { "/System/Info" } else { "/api/v3/system/status" }, name)?.into_json().map_err(|_| "that address answers, but not like the right program")?;
                let v = j["version"].as_str().or(j["Version"].as_str()).unwrap_or("");
                Ok(format!("connected {v}").trim().to_string())
            }
        }
    };
    reply(name, go())
}

fn reply(server: &'static str, r: Result<String, String>) -> Reply {
    match r {
        Ok(message) => Reply { server, ok: true, message },
        Err(message) => Reply { server, ok: false, message },
    }
}

fn sections(s: &Server) -> Result<Vec<(String, String, String)>, String> {
    let j: serde_json::Value = call("GET", s, "/library/sections", "Plex")?.into_json().map_err(|_| "that address answers, but not like Plex")?;
    let t = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
    Ok(j["MediaContainer"]["Directory"].as_array().map(|a| a.iter().map(|d| (t(&d["key"]), t(&d["type"]), t(&d["title"]))).collect()).unwrap_or_default())
}

/// Ask every enabled server that cares about what changed.
pub fn refresh(s: &Servers, movies: bool, tv: bool) -> Vec<Reply> {
    let mut out = vec![];
    if s.plex.enabled && (movies || tv) {
        out.push(reply("Plex", ready(&s.plex).and_then(|_| plex(&s.plex, movies, tv))));
    }
    if s.radarr.enabled && movies {
        out.push(reply("Radarr", ready(&s.radarr).and_then(|_| arr(&s.radarr, "Radarr", "RescanMovie"))));
    }
    if s.sonarr.enabled && tv {
        out.push(reply("Sonarr", ready(&s.sonarr).and_then(|_| arr(&s.sonarr, "Sonarr", "RescanSeries"))));
    }
    if s.jellyfin.enabled && (movies || tv) {
        out.push(reply("Jellyfin", ready(&s.jellyfin).and_then(|_| call("POST", &s.jellyfin, "/Library/Refresh", "Jellyfin").map(|_| "library scan started".into()))));
    }
    out
}

fn plex(s: &Server, movies: bool, tv: bool) -> Result<String, String> {
    let want: Vec<_> = sections(s)?.into_iter().filter(|x| (movies && x.1 == "movie") || (tv && x.1 == "show")).collect();
    if want.is_empty() {
        return Err("it has no matching library to refresh".into());
    }
    for x in &want {
        call("GET", s, &format!("/library/sections/{}/refresh", x.0), "Plex")?;
    }
    Ok(format!("refreshing {}", want.iter().map(|x| x.2.as_str()).collect::<Vec<_>>().join(", ")))
}

fn arr(s: &Server, name: &'static str, cmd: &str) -> Result<String, String> {
    let r = request("POST", s, "/api/v3/command", name).send_json(serde_json::json!({ "name": cmd })).map_err(explain)?;
    if r.status() >= 300 {
        return Err("it sent us to another address; enter that one instead".into());
    }
    Ok("disk scan started".into())
}
