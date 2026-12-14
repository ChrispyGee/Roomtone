//! Songs on a network share, played through a computer's Roomtone.
//!
//! The speakers read a shared music folder over the network (`x-file-cifs://…`), which a phone
//! can't open. If Roomtone runs on the computer that holds those files, its music server
//! (`sources::local`) can hand them out instead. The phone is told which computer the person
//! picked (found on the home network, or typed), asks that one computer which of its songs a share
//! address is, and plays `http://<that computer>/t/<code>.<ext>`.
//!
//! Safe by construction: the address must be on the home network, no redirect is followed, the
//! answer can only name a path of the music server (`/t/…`, `/a/…`), the host is always the one the
//! person chose, and nothing is guessed (see `local::match_share`).

use std::collections::HashMap;
use std::net::ToSocketAddrs;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::local::is_local_ip;
use super::LocalAddress;
use crate::model::Item;

/// The port the music server asks for first.
pub const DEFAULT_PORT: u16 = 52880;
const MISS_FOR: Duration = Duration::from_secs(60);

/// A computer address the person typed ("192.168.1.20", "192.168.1.20:52880", "studio-mac.local"),
/// checked to be on the home network. Returns "host:port".
pub fn clean_address(typed: &str) -> Result<String, String> {
    let t = typed.trim().trim_start_matches("http://").trim_end_matches('/');
    if t.is_empty() || t.contains(['/', '?', '#', '@', ' ']) {
        return Err("Type the computer's address like 192.168.1.20 (or 192.168.1.20:52880).".into());
    }
    let with_port = if t.starts_with('[') {
        if t.contains("]:") {
            t.to_string()
        } else {
            format!("{t}:{DEFAULT_PORT}")
        }
    } else if t.matches(':').count() == 1 {
        t.to_string()
    } else if t.contains(':') {
        format!("[{t}]:{DEFAULT_PORT}")
    } else {
        format!("{t}:{DEFAULT_PORT}")
    };
    let addrs: Vec<_> = with_port.to_socket_addrs().map_err(|_| "I can't find a computer at that address. Check it and that you are on the same network.".to_string())?.collect();
    if addrs.is_empty() || !addrs.iter().all(|a| is_local_ip(a.ip())) {
        return Err("That address isn't on your home network. Use the computer's address on the same Wi-Fi or network as this device.".into());
    }
    Ok(with_port)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().redirects(0).timeout(Duration::from_secs(4)).user_agent(concat!("Roomtone/", env!("CARGO_PKG_VERSION"))).build()
}

fn get_json(url: &str) -> Result<serde_json::Value, String> {
    get_json_up_to(url, 64 * 1024)
}

fn get_json_up_to(url: &str, cap: u64) -> Result<serde_json::Value, String> {
    let resp = agent().get(url).call().map_err(|e| match e {
        ureq::Error::Status(403, _) => "Sharing is off on that computer. In Roomtone there, turn on “Share my music with Roomtone on my phone”.".to_string(),
        ureq::Error::Status(404, _) => "That computer's Roomtone is too old for this. Update Roomtone there, then try again.".to_string(),
        _ => "Roomtone isn't answering on that computer. Open Roomtone there and check the address.".to_string(),
    })?;
    let mut body = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(resp.into_reader(), cap), &mut body).map_err(|_| "The computer sent something unreadable.".to_string())?;
    serde_json::from_str(&body).map_err(|_| "That isn't Roomtone's music server.".to_string())
}

/// The most songs, albums or artists one browse or search of a computer's library gathers.
const LIBRARY_MAX: usize = 1500;

/// What is at `id` in the computer's own library (`LOCAL:ROOT` when empty), or what matches `query`.
/// Read-only. Every address in the answer is rebuilt on the chosen computer; a folder view or an id
/// that isn't the library's own is dropped.
pub fn library(typed: &str, id: &str, query: &str) -> Result<Vec<Item>, String> {
    let addr = clean_address(typed)?;
    let id = id.trim();
    if !id.is_empty() && (!id.starts_with("LOCAL:") || id.contains("FOLDER") || id.len() > 400) {
        return Err("That isn't a list on your computer.".into());
    }
    let mut out: Vec<Item> = vec![];
    let mut offset = 0;
    loop {
        let url = if query.trim().is_empty() {
            format!("http://{addr}/library?id={}&offset={offset}", encode(id))
        } else {
            format!("http://{addr}/library?q={}&offset={offset}", encode(query.trim()))
        };
        let v = get_json_up_to(&url, 256 * 1024)?;
        let Some(list) = v["items"].as_array() else { return Err("That isn't Roomtone's music server.".into()) };
        out.extend(list.iter().filter_map(|e| library_item(e, &addr)));
        offset += list.len();
        if !v["more"].as_bool().unwrap_or(false) || list.is_empty() || out.len() >= LIBRARY_MAX {
            break;
        }
    }
    out.truncate(LIBRARY_MAX);
    Ok(out)
}

fn library_item(e: &serde_json::Value, addr: &str) -> Option<Item> {
    let id = e["id"].as_str().filter(|i| i.starts_with("LOCAL:") && !i.contains("FOLDER") && i.len() <= 400)?;
    let text = |k: &str| e[k].as_str().unwrap_or_default().chars().take(300).collect::<String>();
    let container = e["container"].as_bool().unwrap_or(false);
    let uri = if container { String::new() } else { format!("http://{addr}{}", e["path"].as_str().filter(|p| plain_path(p, "/t/"))?) };
    let art = e["art"].as_str().filter(|p| plain_path(p, "/a/")).map(|p| format!("http://{addr}{p}"));
    Some(Item {
        id: id.to_string(),
        title: text("title"),
        artist: text("artist"),
        album: text("album"),
        class: if container {
            Some(text("class")).filter(|c| c.starts_with("object.container") && c.len() < 80).unwrap_or_else(|| "object.container".into())
        } else {
            "object.item.audioItem.musicTrack".into()
        },
        uri,
        art,
        is_container: container,
        duration: e["duration"].as_f64().unwrap_or(0.0).clamp(0.0, 86_400.0) as f32,
        year: e["year"].as_u64().unwrap_or(0).min(3000) as u32,
        track_no: e["track_no"].as_u64().unwrap_or(0).min(9999) as u32,
        genre: text("genre"),
        source: "local".into(),
        ..Default::default()
    })
}

/// Is Roomtone's music server answering at this address? Gives the number of songs it holds.
pub fn check(typed: &str) -> Result<usize, String> {
    let addr = clean_address(typed)?;
    let v = get_json(&format!("http://{addr}/hello"))?;
    if v["roomtone"] != "library" {
        return Err("That isn't Roomtone's music server.".into());
    }
    Ok(v["songs"].as_u64().unwrap_or(0) as usize)
}

type Answers = Mutex<HashMap<String, (Instant, Option<LocalAddress>)>>;

fn cache() -> &'static Answers {
    static C: OnceLock<Answers> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// A path of the music server and nothing else: `/t/<code>.<ext>` or `/a/<code>`.
fn plain_path(p: &str, kind: &str) -> bool {
    let p = p.strip_suffix("?s=1").unwrap_or(p);
    p.strip_prefix(kind).is_some_and(|r| !r.is_empty() && r.len() < 64 && r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.'))
}

/// The web address on the person's computer for a song on a network share, or why not.
pub fn resolve(item: &Item, typed: &str) -> Result<LocalAddress, String> {
    let name = &item.title;
    let addr = clean_address(typed)?;
    let key = format!("{addr}|{}", item.uri);
    if let Some((at, found)) = cache().lock().ok().and_then(|c| c.get(&key).cloned()) {
        match found {
            Some(f) => return Ok(f),
            None if at.elapsed() < MISS_FOR => return Err(not_there(name)),
            None => {}
        }
    }
    let url = format!(
        "http://{addr}/share?u={}&title={}&artist={}&album={}&d={}",
        encode(&item.uri),
        encode(&item.title),
        encode(&item.artist),
        encode(&item.album),
        item.duration.round() as i64
    );
    let v = get_json(&url).map_err(|e| format!("“{name}” is on a shared folder. {e}"))?;
    let found = if v.is_null() { None } else { parse_answer(&v, &addr, item) };
    if let Ok(mut c) = cache().lock() {
        if c.len() > 5000 {
            c.clear();
        }
        c.insert(key, (Instant::now(), found.clone()));
    }
    found.ok_or_else(|| not_there(name))
}

fn not_there(name: &str) -> String {
    format!("“{name}” is on a shared folder, and your computer's Roomtone doesn't have that song in its music folders. Add the folder in Roomtone on the computer, or pick a speaker to play it.")
}

fn parse_answer(v: &serde_json::Value, addr: &str, item: &Item) -> Option<LocalAddress> {
    let path = v["path"].as_str().filter(|p| plain_path(p, "/t/"))?;
    let art = v["art"].as_str().filter(|p| plain_path(p, "/a/")).map(|p| format!("http://{addr}{p}"));
    let text = |k: &str, own: &str| v[k].as_str().filter(|s| !s.is_empty()).unwrap_or(own).to_string();
    Some(LocalAddress {
        url: format!("http://{addr}{path}"),
        title: text("title", &item.title),
        artist: text("artist", &item.artist),
        album: text("album", &item.album),
        art: art.or_else(|| item.art.clone().filter(|a| a.starts_with("http"))),
        duration: v["duration"].as_f64().map(|d| d as f32).filter(|d| *d > 0.0).unwrap_or(item.duration),
        is_stream: false,
    })
}

/// Is this a song on a network share (only a computer's Roomtone can serve it to a phone)?
pub fn is_share_song(item: &Item) -> bool {
    !item.is_container && item.uri.trim().starts_with("x-file-cifs:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_must_be_on_the_home_network() {
        assert_eq!(clean_address("192.168.1.20").unwrap(), "192.168.1.20:52880");
        assert_eq!(clean_address(" http://10.0.0.5:6000/ ").unwrap(), "10.0.0.5:6000");
        assert_eq!(clean_address("127.0.0.1:1").unwrap(), "127.0.0.1:1");
        for bad in ["8.8.8.8", "93.184.216.34:80", "", "192.168.1.2/x", "me@192.168.1.2", "a b"] {
            assert!(clean_address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_the_music_servers_own_paths_are_believed() {
        assert!(plain_path("/t/ab12cd.flac", "/t/"));
        assert!(!plain_path("/t/../x", "/t/"));
        assert!(!plain_path("//evil.example/t/a", "/t/"));
        assert!(!plain_path("/t/a b", "/t/"));
        assert!(!plain_path("http://evil.example/t/a.mp3", "/t/"));
        let item = Item { title: "A".into(), ..Default::default() };
        let hostile = serde_json::json!({"path": "http://evil.example/t/a.mp3"});
        assert!(parse_answer(&hostile, "10.0.0.5:52880", &item).is_none());
        let good = serde_json::json!({"path": "/t/ab12.mp3", "art": "http://evil.example/a", "title": "B", "duration": 90.0});
        let got = parse_answer(&good, "10.0.0.5:52880", &item).unwrap();
        assert_eq!(got.url, "http://10.0.0.5:52880/t/ab12.mp3", "the host is always the chosen computer");
        assert_eq!(got.art, None, "a picture address from elsewhere is dropped");
        assert_eq!(got.title, "B");
    }

    #[test]
    fn a_library_listing_is_rebuilt_on_the_chosen_computer() {
        let song = serde_json::json!({"id": "LOCAL:T/ab12", "title": "S", "artist": "A", "container": false, "path": "/t/ab12.mp3?s=1", "art": "http://evil.example/a/x", "duration": 61.0});
        let got = library_item(&song, "10.0.0.5:52880").unwrap();
        assert_eq!(got.uri, "http://10.0.0.5:52880/t/ab12.mp3?s=1");
        assert_eq!(got.art, None, "a picture from elsewhere is dropped");
        assert!(!got.is_container);
        let hostile = serde_json::json!({"id": "LOCAL:T/ab12", "container": false, "path": "http://evil.example/t/a.mp3"});
        assert!(library_item(&hostile, "10.0.0.5:52880").is_none());
        let folder = serde_json::json!({"id": "LOCAL:FOLDER/Users/me", "container": true});
        assert!(library_item(&folder, "10.0.0.5:52880").is_none(), "folder views are never taken");
        let outside = serde_json::json!({"id": "A:ARTIST", "container": true});
        assert!(library_item(&outside, "10.0.0.5:52880").is_none());
        let album = serde_json::json!({"id": "LOCAL:ALBUM/x", "title": "Al", "container": true, "class": "object.container.album.musicAlbum", "art": "/a/ab12?s=1"});
        let a = library_item(&album, "10.0.0.5:52880").unwrap();
        assert!(a.is_container && a.uri.is_empty());
        assert_eq!(a.class, "object.container.album.musicAlbum", "an album stays an album, so the phone can show it as one");
        let odd = serde_json::json!({"id": "LOCAL:ALBUM/x", "container": true, "class": "object.item.audioItem"});
        assert_eq!(library_item(&odd, "10.0.0.5:52880").unwrap().class, "object.container");
        assert_eq!(a.art.as_deref(), Some("http://10.0.0.5:52880/a/ab12?s=1"));
        assert!(library("8.8.8.8", "", "").is_err());
        assert!(library("127.0.0.1:9", "LOCAL:FOLDERS", "").is_err());
    }

    #[test]
    fn a_computer_that_is_not_there_says_so_in_words() {
        let item = Item { title: "A".into(), uri: "x-file-cifs://nas/Music/a/b.mp3".into(), ..Default::default() };
        let e = resolve(&item, "127.0.0.1:9").unwrap_err();
        assert!(e.contains("Open Roomtone"), "{e}");
        assert!(is_share_song(&item));
    }
}
