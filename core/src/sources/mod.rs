//! Music sources beyond the speakers' own library: folders on this computer,
//! internet radio, podcasts and the Internet Archive. Each gives items the speakers
//! can play directly, so S1 and S2 systems both work.

pub mod archive;
pub mod computer;
pub mod local;
pub mod memory;
pub mod podcasts;
pub mod progress;
pub mod radio;
pub mod smapi;
pub mod yearlookup;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::config::Config;
use crate::model::Item;

pub fn hash(s: &str) -> u64 {
    let mut h: u64 = 1469598103934665603;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}

/// Every place search can look, in the order results are shown.
pub const SEARCH_SOURCES: &[&str] = &["library", "favorites", "playlists", "local", "mystations", "radio", "podcasts", "archive"];

/// Names of the services the system offers that Roomtone has no card of its own for (BBC Sounds,
/// Audible, TuneIn...), learned from the system's list. The few dozen names are kept for the run.
fn extra_names() -> &'static Mutex<HashMap<u32, &'static str>> {
    static N: OnceLock<Mutex<HashMap<u32, &'static str>>> = OnceLock::new();
    N.get_or_init(Default::default)
}

pub fn learn_service_names(list: &[smapi::MusicService]) {
    let Ok(mut names) = extra_names().lock() else { return };
    for m in list.iter().filter(|m| m.sid > 0 && !m.name.is_empty() && !SERVICES.iter().any(|s| s.sid == m.sid)) {
        names.entry(m.sid).or_insert_with(|| Box::leak(m.name.clone().into_boxed_str()));
    }
}

/// The name of a streaming service by its number.
pub fn service_name(sid: u32) -> Option<&'static str> {
    SERVICES.iter().find(|s| s.sid == sid).map(|s| s.name).or_else(|| extra_names().lock().ok().and_then(|n| n.get(&sid).copied()))
}

/// Everything else the system offers: services Roomtone has no card of its own for, by name.
/// Each signs in on a web page, with a code, or not at all. Whether one works with a third-party
/// app is up to the service.
pub fn extra_services(offered: &[smapi::MusicService]) -> Vec<&smapi::MusicService> {
    let mut v: Vec<&smapi::MusicService> = offered
        .iter()
        .filter(|m| {
            m.sid > 0 && !m.uri.is_empty() && !m.name.is_empty() && !SERVICES.iter().any(|s| s.sid == m.sid) && ["Anonymous", "AppLink", "DeviceLink"].contains(&m.auth.as_str())
        })
        .collect();
    v.sort_by_key(|m| m.name.to_lowercase());
    v
}

pub fn source_label(id: &str) -> &'static str {
    if let Some(sid) = id.strip_prefix("svc:").and_then(|x| x.parse::<u32>().ok()) {
        return service_name(sid).unwrap_or(crate::i18n::tr(n_!("Streaming service")));
    }
    match id {
        "library" => crate::i18n::tr(n_!("System library")),
        "favorites" => crate::i18n::tr(n_!("Favorites")),
        "playlists" => crate::i18n::tr(n_!("Playlists")),
        "local" => crate::i18n::tr(n_!("This computer")),
        "mystations" => crate::i18n::tr(n_!("My stations")),
        "radio" => crate::i18n::tr(n_!("Radio directory")),
        "podcasts" => crate::i18n::tr(n_!("Podcasts")),
        "archive" => crate::i18n::tr(n_!("Internet Archive")),
        _ => crate::i18n::tr(n_!("Other")),
    }
}

/// Is this source switched on (the speakers' own lists always are)?
pub fn enabled(config: &Config, id: &str) -> bool {
    if let Some(sid) = id.strip_prefix("svc:").and_then(|x| x.parse::<u32>().ok()) {
        return config.account(sid).is_some() && !config.service_hidden(sid);
    }
    match id {
        "local" | "radio" | "podcasts" | "archive" => config.service_on(id),
        _ => true,
    }
}

pub fn is_source_id(id: &str) -> bool {
    ["LOCAL:", "RADIO:", "POD:", "IA:", "SVC:", "ARTIST:"].iter().any(|p| id.starts_with(p))
}

pub struct Service {
    pub id: &'static str,
    /// The speakers' number for this service (0 for the free sources built into this app).
    pub sid: u32,
    pub name: &'static str,
    pub blurb: &'static str,
    pub ready: bool,
    pub note: &'static str,
}

pub const SERVICES: &[Service] = &[
    Service { id: "local", sid: 0, name: n_!("This computer"), blurb: n_!("Music folders on this Mac, or drives and network shares mounted on it"), ready: true, note: "" },
    Service {
        id: "radio",
        sid: 0,
        name: n_!("Radio directory"),
        blurb: n_!("Tens of thousands of free internet radio stations from a community directory"),
        ready: true,
        note: "",
    },
    Service { id: "podcasts", sid: 0, name: n_!("Podcasts"), blurb: n_!("Search any public podcast, subscribe and play episodes"), ready: true, note: "" },
    Service { id: "archive", sid: 0, name: n_!("Internet Archive"), blurb: n_!("Free live concerts, old recordings and public-domain music"), ready: true, note: "" },
    Service { id: "svc:9", sid: 9, name: "Spotify", blurb: n_!("Songs, albums, playlists and podcasts"), ready: false, note: "" },
    Service {
        id: "svc:204",
        sid: 204,
        name: "Apple Music",
        blurb: n_!("Songs, albums, playlists and radio"),
        ready: false,
        note: n_!("Apple only lets the speaker maker's own app sign in. Save Apple Music albums, playlists and stations to Favorites there and they play here."),
    },
    Service { id: "svc:201", sid: 201, name: "Amazon Music", blurb: n_!("Songs, albums, playlists and stations"), ready: false, note: "" },
    Service {
        id: "svc:284",
        sid: 284,
        name: "YouTube Music",
        blurb: n_!("Songs, albums and mixes"),
        ready: false,
        note: n_!("Google only lets the speaker maker's own app sign in. Save YouTube Music items to Favorites there and they play here."),
    },
    Service { id: "svc:2", sid: 2, name: "Deezer", blurb: n_!("Songs, albums, playlists and Flow"), ready: false, note: "" },
    Service { id: "svc:174", sid: 174, name: "TIDAL", blurb: n_!("High-quality streaming"), ready: false, note: "" },
    Service {
        id: "svc:160",
        sid: 160,
        name: "SoundCloud",
        blurb: n_!("Independent artists and mixes"),
        ready: false,
        note: n_!("SoundCloud only lets the speaker maker's own app sign in. Save SoundCloud items to Favorites there and they play here."),
    },
    Service { id: "svc:31", sid: 31, name: "Qobuz", blurb: n_!("Hi-res streaming"), ready: false, note: "" },
];

/// Does this saved item come from the streaming service with this number?
pub fn from_service(item: &Item, sid: u32) -> bool {
    let u = item.uri.replace("&amp;", "&");
    let tag = format!("sid={sid}");
    let in_uri = u.match_indices(&tag).any(|(i, _)| !u[i + tag.len()..].starts_with(|c: char| c.is_ascii_digit()));
    in_uri || item.meta.contains(&format!("SA_RINCON{}_", sid * 256 + 7))
}

/// The streaming service a saved item comes from, if any.
pub fn service_of_item(item: &Item) -> Option<&'static Service> {
    SERVICES.iter().filter(|s| s.sid > 0).find(|s| from_service(item, s.sid))
}

/// What a phone or computer needs to play an item itself: a web address and a few details.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalAddress {
    pub url: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art: Option<String>,
    /// Seconds; 0 for a live stream or when the source doesn't say.
    pub duration: f32,
    pub is_stream: bool,
}

/// The web address a device other than a speaker can play for this item, or the reason it can't.
/// Only addresses that are plain web audio qualify: radio streams (turned back from the speaker
/// form), podcast episodes, Internet Archive files and songs served from a computer's library.
/// Anything that only a speaker can decode (a streaming service, Sonos Radio, line-in, the queue)
/// is refused in words a person can read.
pub fn local_address(item: &Item) -> Result<LocalAddress, String> {
    let name = &item.title;
    if item.is_container || item.uri.trim().is_empty() {
        return Err(format!("“{name}” is a list, not something to play. Open it and pick a song, station or episode."));
    }
    let u = item.uri.trim();
    let url = if let Some(rest) = u.strip_prefix("x-rincon-mp3radio://") {
        format!("http://{rest}")
    } else if u.starts_with("http://") || u.starts_with("https://") {
        u.to_string()
    } else if u.starts_with("x-sonos-spotify:") || service_of_item(item).is_some_and(|s| s.id == "svc:9") {
        return Err(format!("“{name}” is from Spotify, which only plays on Sonos speakers. Pick a speaker to play it."));
    } else if u.starts_with("x-sonosapi-") || u.starts_with("x-sonos-http:") || u.starts_with("x-sonos-") || from_any_service(item) {
        return Err(format!("“{name}” comes from a streaming service or Sonos Radio, which only plays on Sonos speakers. Pick a speaker to play it."));
    } else if u.starts_with("x-file-cifs:") {
        return Err(format!("“{name}” is a file on a network share. Pick a speaker to play it, or open Roomtone on your computer to play it here."));
    } else {
        return Err(format!("“{name}” can only play on Sonos speakers."));
    };
    if from_any_service(item) {
        return Err(format!("“{name}” comes from a streaming service, which only plays on Sonos speakers. Pick a speaker to play it."));
    }
    let is_stream = item.is_stream();
    Ok(LocalAddress {
        url,
        title: name.clone(),
        artist: item.artist.clone(),
        album: if is_stream { String::new() } else { item.album.clone() },
        art: item.art.clone(),
        duration: if is_stream { 0.0 } else { item.duration },
        is_stream,
    })
}

/// Can only a Sonos speaker play this? It is the test behind *Plays on Sonos speakers only* and
/// behind hiding such music while the place to play is This computer or a Cast device (both play
/// exactly what [`local_address`] accepts). A list to open counts as speaker-only when it is a
/// streaming service's own list or lives in the speakers' own library (artists, albums, folders,
/// playlists, Sonos Radio); Roomtone's own lists (radio, podcasts, the Internet Archive, this
/// computer's library, favorites) may hold something that plays, so they stay.
pub fn speakers_only(item: &Item) -> bool {
    if item.is_container {
        ["SVC:", "FVSVC:", "A:", "S:", "SQ:", "R:"].iter().any(|p| item.id.starts_with(p))
    } else {
        local_address(item).is_err()
    }
}

/// Keep only what can play on This computer or a Cast device, and say how many were left out.
pub fn only_playable_here(items: Vec<Item>) -> (Vec<Item>, usize) {
    let total = items.len();
    let kept: Vec<Item> = items.into_iter().filter(|i| !speakers_only(i)).collect();
    let hidden = total - kept.len();
    (kept, hidden)
}

fn from_any_service(item: &Item) -> bool {
    service_of_item(item).is_some() || item.meta.contains("SA_RINCON") && !item.meta.contains("SA_RINCON65031_")
}

/// The list of favorites saved from one service ("FVSVC:204").
pub fn favorites_id(sid: u32) -> String {
    format!("FVSVC:{sid}")
}

/// Open a source container (album, folder, podcast, station list...).
pub fn browse(id: &str, config: &Config) -> Result<Vec<Item>, String> {
    if let Some(rest) = id.strip_prefix("SVC:") {
        let (sid, inner) = rest.split_once('/').unwrap_or((rest, ""));
        let sid: u32 = sid.parse().map_err(|_| "Unknown service".to_string())?;
        let acc = config.account(sid).ok_or("That service isn't connected")?;
        return smapi::browse(acc, if inner.is_empty() { "root" } else { inner });
    }
    if id.starts_with("LOCAL:") {
        return Ok(local::browse(id, &config.folders));
    }
    if let Some(rest) = id.strip_prefix("RADIO:") {
        return match rest {
            "MINE" => Ok(config.stations.iter().map(radio::my_station_item).collect()),
            "TOP" => radio::top(),
            other => match other.strip_prefix("TAG/") {
                Some(tag) => radio::by_tag(tag),
                None => Ok(vec![]),
            },
        };
    }
    if let Some(rest) = id.strip_prefix("POD:") {
        return match rest {
            "SUBS" => Ok(config.podcasts.iter().map(podcasts::show_item).collect()),
            other => match other.strip_prefix("FEED/") {
                Some(feed) => podcasts::episodes(feed),
                None => Ok(vec![]),
            },
        };
    }
    if let Some(rest) = id.strip_prefix("IA:") {
        return match rest {
            "FEATURED" => archive::featured(),
            other => match other.strip_prefix("ITEM/") {
                Some(ident) => archive::tracks(ident),
                None => Ok(vec![]),
            },
        };
    }
    Ok(vec![])
}

/// Search one non-speaker source.
pub fn search(source: &str, term: &str, config: &Config) -> Result<Vec<Item>, String> {
    let t = term.to_lowercase();
    if let Some(sid) = source.strip_prefix("svc:").and_then(|x| x.parse::<u32>().ok()) {
        let acc = config.account(sid).ok_or("That service isn't connected")?;
        return smapi::search(acc, term);
    }
    match source {
        "local" => Ok(local::search(term)),
        "mystations" => Ok(config.stations.iter().filter(|s| s.name.to_lowercase().contains(&t) || s.genre.to_lowercase().contains(&t)).map(radio::my_station_item).collect()),
        "radio" => radio::search(term),
        "podcasts" => {
            let mut subs: Vec<Item> = config.podcasts.iter().filter(|p| p.title.to_lowercase().contains(&t)).map(podcasts::show_item).collect();
            for found in podcasts::search(term)? {
                if !subs.iter().any(|s| s.id == found.id) {
                    subs.push(found);
                }
            }
            Ok(subs)
        }
        "archive" => archive::search(term),
        _ => Ok(vec![]),
    }
}

/// Everything playable inside a source container, for "Play" and "Add to queue".
pub fn tracks_for(item: &Item, config: &Config) -> Result<Vec<Item>, String> {
    if !item.is_container || item.id.starts_with("SVC:") && !item.uri.is_empty() {
        return Ok(vec![item.clone()]);
    }
    let mut out = vec![];
    let mut todo = vec![item.id.clone()];
    while let Some(id) = todo.pop() {
        for child in browse(&id, config)? {
            if child.is_container {
                if todo.len() < 200 {
                    todo.insert(0, child.id.clone());
                }
            } else if !child.uri.is_empty() {
                out.push(child);
            }
            if out.len() >= 500 {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

/// Every source search can look in: the fixed ones plus each connected streaming service.
/// Whether a system can use a service. Each system offers its own list (the same service can have
/// another number, and many are missing), and a sign-in works only on the system it was made on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceState {
    /// Not in the system's list: it can't play from it.
    NotOffered,
    /// Offered, and a sign-in made on this system (or one that has played here), or it needs no sign-in.
    Here,
    /// Signed in only on another system, and nothing has played from it here yet.
    ElsewhereOnly,
    /// Offered, but nobody is signed in to it.
    NotConnected,
}

/// The service number Sonos Radio has. On current systems TuneIn stations play through it.
const SONOS_RADIO: u32 = 303;
const TUNEIN: u32 = 254;

pub fn service_state(config: &Config, catalogue: &[smapi::MusicService], household: &str, sid: u32) -> ServiceState {
    // With no list yet (not asked, or the speakers didn't answer) nothing is ruled out.
    let listed = |id: u32| catalogue.iter().find(|m| m.sid == id);
    if !catalogue.is_empty() {
        let offered = listed(sid).is_some() || (sid == TUNEIN && listed(SONOS_RADIO).is_some());
        if !offered {
            return ServiceState::NotOffered;
        }
        if listed(sid).is_some_and(|m| m.auth == "Anonymous") || sid == TUNEIN || sid == SONOS_RADIO {
            return ServiceState::Here;
        }
    }
    let played = config.service_plays.iter().any(|p| p.household == household && p.sid == sid);
    match config.account(sid) {
        Some(a) if a.household.is_empty() || a.household == household || played => ServiceState::Here,
        Some(_) => ServiceState::ElsewhereOnly,
        None if played => ServiceState::Here,
        None => ServiceState::NotConnected,
    }
}

pub fn all_search_sources(config: &Config) -> Vec<String> {
    let mut v: Vec<String> = SEARCH_SOURCES.iter().map(|s| s.to_string()).collect();
    v.extend(config.accounts.iter().map(|a| format!("svc:{}", a.sid)));
    v
}

#[cfg(test)]
mod unit {
    fn offered(sid: u32, name: &str, auth: &str, uri: &str) -> smapi::MusicService {
        smapi::MusicService { sid, name: name.into(), uri: uri.into(), auth: auth.into(), manifest: String::new() }
    }

    #[test]
    fn a_system_can_use_a_service_it_offers_and_is_signed_in_on_or_has_played() {
        let cat = |ids: &[(u32, &str)]| -> Vec<smapi::MusicService> { ids.iter().map(|(s, a)| offered(*s, "S", a, "https://x")).collect() };
        let mut c = Config::default();
        c.accounts.push(crate::config::Account { sid: 9, name: "Spotify".into(), household: "HOME".into(), ..Default::default() });
        let reception = cat(&[(9, "AppLink"), (254, "Anonymous"), (303, "DeviceLink")]);
        let london = cat(&[(12, "AppLink"), (303, "DeviceLink")]);
        use ServiceState::*;
        assert_eq!(service_state(&c, &reception, "HOME", 9), Here, "signed in on this system");
        assert_eq!(service_state(&c, &reception, "REC", 9), ElsewhereOnly, "signed in on another system only");
        assert_eq!(service_state(&c, &london, "LON", 9), NotOffered, "not in this system's list (it numbers Spotify 12)");
        assert_eq!(service_state(&c, &london, "LON", 254), Here, "TuneIn plays through Sonos Radio");
        assert_eq!(service_state(&c, &reception, "REC", 201), NotOffered);
        assert_eq!(service_state(&c, &[], "REC", 9), ElsewhereOnly, "no list yet: only the sign-in decides");
        c.service_plays.push(crate::config::ServicePlay { household: "REC".into(), sid: 9 });
        assert_eq!(service_state(&c, &reception, "REC", 9), Here, "it has played here");
        assert_eq!(service_state(&Config::default(), &reception, "REC", 9), NotConnected);
    }

    #[test]
    fn the_other_services_a_system_offers_are_listed_by_name_without_the_ones_we_have() {
        let list = vec![
            offered(9, "Spotify", "AppLink", "https://s"),
            offered(325, "BBC Sounds", "AppLink", "https://b"),
            offered(254, "TuneIn", "Anonymous", "https://t"),
            offered(239, "audible", "AppLink", "https://a"),
            offered(900, "No address", "AppLink", ""),
            offered(901, "Odd sign-in", "Mystery", "https://o"),
            offered(0, "Zero", "AppLink", "https://z"),
        ];
        let names: Vec<&str> = extra_services(&list).iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["audible", "BBC Sounds", "TuneIn"], "ours, address-less and unknown sign-ins are left out, and it is sorted by name");
    }

    #[test]
    fn names_of_other_services_are_learned_for_labels() {
        assert_eq!(source_label("svc:4321"), crate::i18n::tr(n_!("Streaming service")), "unknown until learned");
        learn_service_names(&[offered(4321, "Name Test Radio", "Anonymous", "https://x")]);
        assert_eq!(source_label("svc:4321"), "Name Test Radio");
        assert_eq!(service_name(9), Some("Spotify"), "ours keep their own names");
    }

    #[test]
    fn a_service_with_no_sign_in_plays_with_account_zero_and_the_others_from_one() {
        let anon = crate::config::Account { auth: "Anonymous".into(), ..Default::default() };
        let signed = crate::config::Account { sn: 0, auth: "AppLink".into(), ..Default::default() };
        let old = crate::config::Account::default();
        assert_eq!((anon.number(), signed.number(), old.number()), (0, 1, 1));
        assert!(anon.is_anonymous() && !signed.is_anonymous() && !old.is_anonymous(), "saves from before this was recorded all signed in");
    }

    use super::*;

    #[test]
    fn hashing_is_stable() {
        assert_eq!(hash("abc"), hash("abc"));
        assert_ne!(hash("abc"), hash("abd"));
    }

    #[test]
    fn source_ids_and_labels() {
        crate::test_support::isolate();
        for id in ["LOCAL:ALBUMS", "RADIO:TOP", "POD:SUBS", "IA:FEATURED", "SVC:9/root", "ARTIST:Nova"] {
            assert!(is_source_id(id), "{id}");
        }
        assert!(!is_source_id("A:ALBUM"));
        assert_eq!(source_label("local"), "This computer");
        assert_eq!(source_label("svc:9"), "Spotify");
        assert_eq!(source_label("svc:99999"), "Streaming service");
        assert_eq!(favorites_id(204), "FVSVC:204");
    }

    #[test]
    fn which_service_a_favorite_comes_from() {
        let apple = Item { uri: "x-rincon-cpcontainer:1006206cplaylist?sid=204&flags=8300&sn=2".into(), ..Default::default() };
        assert!(from_service(&apple, 204));
        assert!(!from_service(&apple, 20), "sid=204 isn't sid=20");
        assert_eq!(service_of_item(&apple).map(|s| s.name), Some("Apple Music"));
        let by_desc = Item { meta: "<desc>SA_RINCON52231_X_#Svc52231-0-Token</desc>".into(), ..Default::default() };
        assert!(from_service(&by_desc, 204), "204 × 256 + 7 = 52231");
        let plain = Item { uri: "x-file-cifs://nas/a.mp3".into(), ..Default::default() };
        assert!(service_of_item(&plain).is_none());
    }

    #[test]
    fn switched_on_sources_and_search_places() {
        let mut c = Config::default();
        assert!(enabled(&c, "radio"));
        c.services.retain(|s| s != "radio");
        assert!(!enabled(&c, "radio"));
        assert!(enabled(&c, "favorites"), "the speakers' own lists are always on");
        assert!(!enabled(&c, "svc:9"));
        c.accounts.push(crate::config::Account { sid: 9, name: "Spotify".into(), ..Default::default() });
        assert!(enabled(&c, "svc:9"));
        assert!(all_search_sources(&c).contains(&"svc:9".to_string()));
        c.hidden_services.push(9);
        assert!(!enabled(&c, "svc:9"), "a hidden service is left out of search");
        assert!(c.account(9).is_some(), "but it stays connected");
    }

    #[test]
    fn old_saved_settings_have_no_hidden_services() {
        let c: Config = serde_json::from_str(r#"{"folders": []}"#).unwrap();
        assert!(c.hidden_services.is_empty());
    }

    #[test]
    fn services_list_is_consistent() {
        let mut ids: Vec<&str> = SERVICES.iter().map(|s| s.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), SERVICES.len(), "service ids are unique");
        for s in SERVICES.iter().filter(|s| s.sid > 0) {
            assert_eq!(s.id, format!("svc:{}", s.sid));
        }
    }

    #[test]
    fn a_single_item_plays_as_itself() {
        let song = Item { uri: "x-file-cifs://a".into(), title: "A".into(), ..Default::default() };
        let tracks = tracks_for(&song, &Config::default()).unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].title, "A");
    }

    #[test]
    fn only_what_plays_off_the_speakers_is_kept_for_this_computer_and_cast() {
        let radio = Item { uri: "x-rincon-mp3radio://stream.example.com/a".into(), title: "Radio".into(), ..Default::default() };
        let web = Item { uri: "https://example.com/ep.mp3".into(), title: "Episode".into(), ..Default::default() };
        let spotify = Item { uri: "x-sonos-spotify:abc".into(), title: "Song".into(), ..Default::default() };
        let share = Item { uri: "x-file-cifs://nas/a.mp3".into(), title: "Share".into(), ..Default::default() };
        let svc = Item { id: "SVC:204/".into(), is_container: true, title: "Apple Music".into(), ..Default::default() };
        let show = Item { id: "POD:FEED/x".into(), is_container: true, title: "Show".into(), ..Default::default() };
        let mine = Item { id: "LOCAL:ALBUM/a".into(), is_container: true, title: "Album".into(), ..Default::default() };
        let sonos_album = Item { id: "A:ALBUM/1".into(), is_container: true, title: "Sonos album".into(), ..Default::default() };
        let playlist = Item { id: "SQ:3".into(), is_container: true, title: "Playlist".into(), ..Default::default() };
        let (kept, hidden) = only_playable_here(vec![radio, web, spotify, share, svc, show, mine, sonos_album, playlist]);
        assert_eq!(kept.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["Radio", "Episode", "Show", "Album"]);
        assert_eq!(hidden, 5);
    }

    fn item(uri: &str) -> Item {
        Item { title: "Thing".into(), uri: uri.into(), ..Default::default() }
    }

    #[test]
    fn stations_turn_back_into_web_addresses() {
        let st = radio::my_station_item(&crate::config::Station { name: "Jazz".into(), url: "http://a.example/jazz.mp3".into(), genre: String::new() });
        let a = local_address(&st).unwrap();
        assert_eq!(a.url, "http://a.example/jazz.mp3");
        assert!(a.is_stream);
        assert_eq!(a.duration, 0.0);
        let https = radio::station_item("Safe", "https://b.example/live", "", "", None, "radio");
        assert_eq!(local_address(&https).unwrap().url, "https://b.example/live");
    }

    #[test]
    fn episodes_archive_files_and_library_songs_play_as_they_are() {
        let ep = Item { duration: 61.0, artist: "Show".into(), album: "Show".into(), ..item("https://cdn.example/ep1.mp3") };
        let a = local_address(&ep).unwrap();
        assert_eq!((a.url.as_str(), a.duration, a.artist.as_str(), a.is_stream), ("https://cdn.example/ep1.mp3", 61.0, "Show", false));
        assert!(local_address(&item("https://archive.org/download/x/y.mp3")).is_ok());
        assert!(local_address(&item("http://192.168.1.5:52880/t/abc.flac")).is_ok());
    }

    #[test]
    fn what_only_a_speaker_can_decode_is_refused_in_words() {
        let spotify = local_address(&item("x-sonos-spotify:spotify%3atrack%3a1?sid=9&flags=8232&sn=1")).unwrap_err();
        assert!(spotify.contains("Spotify") && spotify.contains("Sonos speakers"), "{spotify}");
        for uri in [
            "x-sonosapi-hls-static:abc?sid=204",
            "x-sonosapi-radio:station?sid=303",
            "x-sonos-http:song.mp4?sid=2&flags=8224",
            "x-rincon-queue:RINCON_1#0",
            "x-sonos-htastream:RINCON_1:spdif",
        ] {
            assert!(local_address(&item(uri)).is_err(), "{uri}");
        }
        assert!(local_address(&item("x-file-cifs://nas/music/a.mp3")).unwrap_err().contains("network share"));
        let folder = Item { is_container: true, ..item("") };
        assert!(local_address(&folder).unwrap_err().contains("not something to play"));
        let tagged = Item { meta: "<desc>SA_RINCON2823_</desc>".into(), ..item("https://example/x.mp3") };
        assert!(local_address(&tagged).is_err(), "an item tagged with a service plays only on speakers");
    }
}
