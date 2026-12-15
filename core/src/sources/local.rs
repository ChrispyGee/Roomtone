//! Music folders on this computer (or drives mounted on it). The folders are scanned
//! for audio files, and a small web server lets the speakers fetch them, so S1 and S2
//! speakers play them like any other song.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{OnceLock, RwLock};
use std::thread;
use std::time::Duration;

use lofty::prelude::*;

use crate::model::Item;

const AUDIO: &[&str] = &["mp3", "flac", "m4a", "aac", "ogg", "oga", "wav", "aif", "aiff", "wma", "opus", "alac"];
const COVERS: &[&str] = &["cover.jpg", "folder.jpg", "front.jpg", "album.jpg", "cover.png", "folder.png", "Cover.jpg", "Folder.jpg", "AlbumArtSmall.jpg"];

#[derive(Clone, Debug)]
pub struct Track {
    pub id: String,
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub track_no: u32,
    /// From the file's tags (0: not tagged).
    pub year: u32,
    pub duration: f32,
    pub ext: String,
}

#[derive(Default)]
pub struct Library {
    pub tracks: Vec<Track>,
    pub by_id: HashMap<String, usize>,
    /// The folders this was scanned from.
    #[allow(dead_code)]
    pub roots: Vec<PathBuf>,
}

fn lib() -> &'static RwLock<Library> {
    static LIB: OnceLock<RwLock<Library>> = OnceLock::new();
    LIB.get_or_init(|| RwLock::new(Library::default()))
}

fn proxies() -> &'static std::sync::Mutex<HashMap<String, String>> {
    static P: OnceLock<std::sync::Mutex<HashMap<String, String>>> = OnceLock::new();
    P.get_or_init(Default::default)
}

/// A plain-http address on this computer that relays `url`. Older S1 speakers can't
/// open many modern https addresses; this lets them play podcasts, archive recordings
/// and https radio. Only addresses the app itself registered are relayed.
pub fn proxied(url: &str) -> String {
    let Some(b) = base_url() else { return url.to_string() };
    let id = format!("{:016x}", super::hash(url));
    if let Ok(mut m) = proxies().lock() {
        m.insert(id.clone(), url.to_string());
    }
    super::memory::remember_relay(&id, url);
    format!("{b}/p/{id}.{}", relay_extension(url))
}

/// The file ending a relayed address gets. The speakers decide what kind of audio a plain web
/// address is from its ending, and refuse one with none (an S1 speaker answers "error 804" to an
/// address like `/p/3f9a…`). So the relay path carries the original's ending, or `mp3`.
fn relay_extension(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    AUDIO.iter().copied().find(|a| *a == ext).map(|a| if a == "alac" { "m4a" } else { a }).unwrap_or("mp3")
}

fn base() -> &'static RwLock<String> {
    static BASE: OnceLock<RwLock<String>> = OnceLock::new();
    BASE.get_or_init(|| RwLock::new(String::new()))
}

fn port() -> &'static OnceLock<u16> {
    static PORT: OnceLock<u16> = OnceLock::new();
    &PORT
}

/// This app's own server address, as the speakers see it.
pub fn base_url() -> Option<String> {
    base().read().ok().map(|b| b.clone()).filter(|b| !b.is_empty())
}

/// Work out this computer's network address again (it can change after sleep).
pub fn refresh_address() {
    if let Some(p) = port().get() {
        if let Ok(mut b) = base().write() {
            *b = format!("http://{}:{p}", lan_ip());
        }
    }
}

pub fn track_count() -> usize {
    lib().read().map(|l| l.tracks.len()).unwrap_or(0)
}

/// This computer's address on the home network, as the speakers will see it.
pub fn lan_ip() -> String {
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("192.168.255.255:9")?;
            s.local_addr()
        })
        .or_else(|_| {
            let s = UdpSocket::bind("0.0.0.0:0")?;
            s.connect("8.8.8.8:80")?;
            s.local_addr()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "127.0.0.1".into())
}

/// Start the file server once; returns its address ("http://ip:port").
pub fn start_server() -> String {
    if let Some(b) = base_url() {
        return b;
    }
    let listener = TcpListener::bind("0.0.0.0:52880").or_else(|_| TcpListener::bind("0.0.0.0:0"));
    let Ok(listener) = listener else {
        return String::new();
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let url = format!("http://{}:{port}", lan_ip());
    let _ = self::port().set(port);
    if let Ok(mut b) = base().write() {
        *b = url.clone();
    }
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            // Only machines on a home or office network (or this one) are served at all.
            if !stream.peer_addr().is_ok_and(|p| is_local(p.ip())) {
                continue;
            }
            // A speaker opens a few connections; a flood is turned away at once.
            if OPEN.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                OPEN.fetch_sub(1, Ordering::SeqCst);
                let mut stream = stream;
                let _ = stream.write_all(b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                continue;
            }
            thread::spawn(move || {
                let _release = Release;
                let _ = serve(stream);
            });
        }
    });
    url
}

/// How many connections the file server handles at once.
const MAX_CONNECTIONS: usize = 64;
static OPEN: AtomicUsize = AtomicUsize::new(0);

/// Gives a connection's place back when it ends, however it ends.
struct Release;
impl Drop for Release {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A request that hasn't been sent in this long is dropped.
const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// A speaker that stops reading for this long is dropped (it pauses while its buffer is full).
const WRITE_TIMEOUT: Duration = Duration::from_secs(120);
/// The longest request line or header line, and the most header lines, that are read.
const MAX_HEAD_LINE: usize = 8 * 1024;
const MAX_HEAD_LINES: usize = 64;

/// Is this address on this computer or a home or office network? (Loopback, private, link-local
/// and unique-local addresses; never a public one.)
pub(crate) fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local(),
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return is_local(IpAddr::V4(v4));
            }
            a.is_loopback() || (a.segments()[0] & 0xfe00) == 0xfc00 || (a.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// Is this a computer on a home or office network (or this one)?
pub(crate) fn is_local_ip(ip: IpAddr) -> bool {
    is_local(ip)
}

/// Read one line of a request, but never more than `MAX_HEAD_LINE` bytes of it.
fn head_line(reader: &mut BufReader<TcpStream>, out: &mut String) -> std::io::Result<usize> {
    let n = reader.by_ref().take(MAX_HEAD_LINE as u64).read_line(out)?;
    if n >= MAX_HEAD_LINE && !out.ends_with('\n') {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "request line too long"));
    }
    Ok(n)
}

fn hash_id(p: &Path) -> String {
    format!("{:016x}", super::hash(&p.to_string_lossy()))
}

fn scan_dir(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 14 || out.len() > 60_000 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() {
            scan_dir(&p, depth + 1, out);
        } else if let Some(ext) = p.extension().map(|x| x.to_string_lossy().to_lowercase()) {
            if AUDIO.contains(&ext.as_str()) {
                out.push(p);
            }
        }
    }
}

fn read_track(p: &Path) -> Track {
    let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
    let stem = p.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
    let parent = p.parent().and_then(|d| d.file_name()).map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
    let mut t = Track { id: hash_id(p), path: p.to_path_buf(), title: stem, artist: String::new(), album: parent, genre: String::new(), track_no: 0, year: 0, duration: 0.0, ext };
    if let Ok(f) = lofty::read_from_path(p) {
        t.duration = f.properties().duration().as_secs_f32();
        if let Some(tag) = f.primary_tag().or_else(|| f.first_tag()) {
            if let Some(v) = tag.title() {
                if !v.trim().is_empty() {
                    t.title = v.trim().to_string();
                }
            }
            if let Some(v) = tag.artist() {
                t.artist = v.trim().to_string();
            }
            if let Some(v) = tag.album() {
                if !v.trim().is_empty() {
                    t.album = v.trim().to_string();
                }
            }
            if let Some(v) = tag.genre() {
                t.genre = v.trim().to_string();
            }
            t.track_no = tag.track().unwrap_or(0);
            t.year = tag.date().map(|d| u32::from(d.year)).filter(|y| (1900..=2099).contains(y)).unwrap_or(0);
        }
    }
    if t.artist.is_empty() {
        t.artist = "Unknown artist".into();
    }
    t
}

/// Songs the person dropped on the window, kept across a rescan until Roomtone quits. They are
/// served to the speakers like any song in the music folders, and nothing else is.
fn dropped() -> &'static std::sync::Mutex<Vec<PathBuf>> {
    static D: OnceLock<std::sync::Mutex<Vec<PathBuf>>> = OnceLock::new();
    D.get_or_init(Default::default)
}

/// At most this many songs from one drop.
const MAX_DROPPED: usize = 500;

/// The audio files in `paths` (folders are searched), made playable. Anything that isn't audio is
/// ignored. Returns the songs in the order given.
pub fn add_dropped(paths: &[PathBuf]) -> Vec<Item> {
    let mut files = vec![];
    for p in paths {
        if p.is_dir() {
            scan_dir(p, 0, &mut files);
        } else if p.extension().is_some_and(|x| AUDIO.contains(&x.to_string_lossy().to_lowercase().as_str())) && p.is_file() {
            files.push(p.clone());
        }
        if files.len() >= MAX_DROPPED {
            files.truncate(MAX_DROPPED);
            break;
        }
    }
    let mut items = vec![];
    for f in files {
        let t = read_track(&f);
        if let Ok(mut d) = dropped().lock() {
            if !d.contains(&f) {
                d.push(f.clone());
            }
        }
        if let Ok(mut l) = lib().write() {
            if !l.by_id.contains_key(&t.id) {
                let at = l.tracks.len();
                l.by_id.insert(t.id.clone(), at);
                l.tracks.push(t.clone());
            }
        }
        items.push(track_item(&t));
    }
    items
}

/// Re-read every folder. Runs on a background thread; `progress` gets status lines.
pub fn rescan(folders: &[String], progress: impl Fn(String)) {
    let roots: Vec<PathBuf> = folders.iter().map(PathBuf::from).collect();
    let mut files = vec![];
    for r in &roots {
        scan_dir(r, 0, &mut files);
    }
    // Songs dropped on the window stay playable, whether or not they are in a folder.
    if let Ok(d) = dropped().lock() {
        let extra: Vec<PathBuf> = d.iter().filter(|f| f.is_file() && !files.contains(f)).cloned().collect();
        files.extend(extra);
    }
    let total = files.len();
    let mut tracks = Vec::with_capacity(total);
    for (i, f) in files.iter().enumerate() {
        tracks.push(read_track(f));
        if i % 200 == 0 && total > 200 {
            progress(format!("Reading {} of {total} songs…", i + 1));
        }
    }
    tracks.sort_by(|a, b| {
        (a.artist.to_lowercase(), a.album.to_lowercase(), a.track_no, a.title.to_lowercase()).cmp(&(
            b.artist.to_lowercase(),
            b.album.to_lowercase(),
            b.track_no,
            b.title.to_lowercase(),
        ))
    });
    let by_id = tracks.iter().enumerate().map(|(i, t)| (t.id.clone(), i)).collect();
    if let Ok(mut l) = lib().write() {
        *l = Library { tracks, by_id, roots };
    }
    progress(if total == 0 && !folders.is_empty() {
        "No music files found in your folders".into()
    } else {
        format!("{total} songs in {} folder{}", folders.len(), if folders.len() == 1 { "" } else { "s" })
    });
}

fn album_key(artist: &str, album: &str) -> String {
    format!("{artist}\u{1f}{album}")
}

/// The file on this computer behind a song address from this app's own music server
/// (`http://…/t/<code>.<ext>`).
pub fn path_of_address(uri: &str) -> Option<PathBuf> {
    let id = uri.split_once("/t/")?.1.split(['.', '?']).next()?;
    let l = lib().read().ok()?;
    l.tracks.get(*l.by_id.get(id)?).map(|t| t.path.clone())
}

/// The song in the music folders for a file path from a playlist. Tries the exact file first,
/// then a file with the same last folder and name (so a list made on another computer, with its
/// own drive letters or home folder, still finds your copies).
pub fn item_for_path(path: &Path) -> Option<Item> {
    let l = lib().read().ok()?;
    let exact = std::fs::canonicalize(path).ok();
    if let Some(t) = l.tracks.iter().find(|t| t.path == path || exact.as_ref().is_some_and(|e| std::fs::canonicalize(&t.path).ok().as_ref() == Some(e))) {
        return Some(track_item(t));
    }
    let tail = |p: &str| -> Vec<String> {
        let parts: Vec<String> = p.split(['/', '\\']).filter(|s| !s.is_empty()).map(|s| s.to_lowercase()).collect();
        parts.into_iter().rev().take(2).collect()
    };
    let wanted = tail(&path.to_string_lossy());
    if wanted.len() < 2 {
        return None;
    }
    l.tracks.iter().find(|t| tail(&t.path.to_string_lossy()) == wanted).map(track_item)
}

/// A song in the music folders with this title (and artist, if one is given), ignoring case.
pub fn item_for_name(title: &str, artist: &str) -> Option<Item> {
    let l = lib().read().ok()?;
    let (title, artist) = (title.trim().to_lowercase(), artist.trim().to_lowercase());
    if title.is_empty() {
        return None;
    }
    let same_artist = |t: &Track| artist.is_empty() || t.artist.to_lowercase() == artist;
    l.tracks.iter().find(|t| t.title.to_lowercase() == title && same_artist(t)).map(track_item)
}

/// Details of a song from the folders, by its `/t/<code>` address part.
pub fn known_track(key: &str) -> Option<super::memory::Known> {
    let id = key.strip_prefix("/t/")?;
    let l = lib().read().ok()?;
    let t = &l.tracks[*l.by_id.get(id)?];
    let b = base_url().unwrap_or_default();
    Some(super::memory::Known {
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: t.album.clone(),
        art: Some(format!("{b}/a/{}", t.id)),
        duration: t.duration,
        genre: t.genre.clone(),
        year: t.year,
        source: "local".into(),
    })
}

fn track_item(t: &Track) -> Item {
    let b = base_url().unwrap_or_default();
    Item {
        id: format!("LOCAL:T/{}", t.id),
        parent_id: format!("LOCAL:ALBUM/{}", album_key(&t.artist, &t.album)),
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: t.album.clone(),
        class: "object.item.audioItem.musicTrack".into(),
        uri: format!("{b}/t/{}.{}", t.id, t.ext),
        art: Some(format!("{b}/a/{}", t.id)),
        duration: t.duration,
        source: "local".into(),
        genre: t.genre.clone(),
        track_no: t.track_no,
        year: t.year,
        ..Default::default()
    }
}

fn container(id: String, title: &str, class: &str, artist: &str, art_from: Option<&Track>) -> Item {
    let b = base_url().unwrap_or_default();
    Item {
        id,
        title: title.to_string(),
        artist: artist.to_string(),
        album: if class.contains("Album") { title.to_string() } else { String::new() },
        class: class.into(),
        is_container: true,
        art: art_from.map(|t| format!("{b}/a/{}", t.id)),
        source: "local".into(),
        genre: art_from.map(|t| t.genre.clone()).unwrap_or_default(),
        year: if class.contains("Album") { art_from.map(|t| t.year).unwrap_or(0) } else { 0 },
        ..Default::default()
    }
}

fn albums_of<'a>(tracks: impl Iterator<Item = &'a Track>) -> Vec<Item> {
    let mut seen: BTreeMap<(String, String), &Track> = BTreeMap::new();
    for t in tracks {
        seen.entry((t.album.to_lowercase(), t.artist.clone())).or_insert(t);
    }
    seen.values().map(|t| container(format!("LOCAL:ALBUM/{}", album_key(&t.artist, &t.album)), &t.album, "object.container.album.musicAlbum", &t.artist, Some(t))).collect()
}

pub fn browse(id: &str, folders: &[String]) -> Vec<Item> {
    let Ok(l) = lib().read() else { return vec![] };
    let rest = id.trim_start_matches("LOCAL:");
    match rest {
        "ROOT" => vec![
            container("LOCAL:ARTISTS".into(), "Artists", "object.container", "", None),
            container("LOCAL:ALBUMS".into(), "Albums", "object.container", "", None),
            container("LOCAL:TRACKS".into(), "Songs", "object.container", "", None),
            container("LOCAL:GENRES".into(), "Genres", "object.container", "", None),
            container("LOCAL:FOLDERS".into(), "Folders", "object.container", "", None),
        ],
        "ARTISTS" => {
            let names: BTreeSet<&str> = l.tracks.iter().map(|t| t.artist.as_str()).collect();
            names
                .into_iter()
                .map(|n| {
                    let first = l.tracks.iter().find(|t| t.artist == n);
                    let mut c = container(format!("LOCAL:ARTIST/{n}"), n, "object.container.person.musicArtist", "", first);
                    c.art = None;
                    c
                })
                .collect()
        }
        "ALBUMS" => albums_of(l.tracks.iter()),
        "TRACKS" => l.tracks.iter().take(5000).map(track_item).collect(),
        "GENRES" => {
            let names: BTreeSet<&str> = l.tracks.iter().map(|t| t.genre.as_str()).filter(|g| !g.is_empty()).collect();
            names.into_iter().map(|g| container(format!("LOCAL:GENRE/{g}"), g, "object.container.genre.musicGenre", "", None)).collect()
        }
        "FOLDERS" => folders
            .iter()
            .map(|f| {
                let name = Path::new(f).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| f.clone());
                let mut c = container(format!("LOCAL:FOLDER/{f}"), &name, "object.container", "", None);
                c.description = format!("This computer · {f}");
                c
            })
            .collect(),
        other => {
            if let Some(name) = other.strip_prefix("ARTIST/") {
                albums_of(l.tracks.iter().filter(|t| t.artist == name))
            } else if let Some(key) = other.strip_prefix("ALBUM/") {
                let (artist, album) = key.split_once('\u{1f}').unwrap_or(("", key));
                let mut v: Vec<&Track> = l.tracks.iter().filter(|t| t.album == album && (artist.is_empty() || t.artist == artist)).collect();
                v.sort_by_key(|t| (t.track_no, t.title.to_lowercase()));
                v.into_iter().map(track_item).collect()
            } else if let Some(g) = other.strip_prefix("GENRE/") {
                albums_of(l.tracks.iter().filter(|t| t.genre == g))
            } else if let Some(dir) = other.strip_prefix("FOLDER/") {
                folder_listing(&l, Path::new(dir))
            } else if let Some(tid) = other.strip_prefix("T/") {
                l.by_id.get(tid).map(|i| vec![track_item(&l.tracks[*i])]).unwrap_or_default()
            } else {
                vec![]
            }
        }
    }
}

fn folder_listing(l: &Library, dir: &Path) -> Vec<Item> {
    let mut out = vec![];
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut subs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        subs.sort();
        for s in subs {
            let name = s.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
            if name.starts_with('.') {
                continue;
            }
            let has_music = l.tracks.iter().any(|t| t.path.starts_with(&s));
            if has_music {
                let first = l.tracks.iter().find(|t| t.path.starts_with(&s));
                let mut c = container(format!("LOCAL:FOLDER/{}", s.to_string_lossy()), &name, "object.container", "", first);
                c.description = "Folder".into();
                out.push(c);
            }
        }
    }
    let mut files: Vec<&Track> = l.tracks.iter().filter(|t| t.path.parent() == Some(dir)).collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    out.extend(files.into_iter().map(track_item));
    out
}

pub fn search(term: &str) -> Vec<Item> {
    let Ok(l) = lib().read() else { return vec![] };
    search_in(&l, term)
}

fn search_in(l: &Library, term: &str) -> Vec<Item> {
    let t = term.to_lowercase();
    let mut out = vec![];
    // A search that is only a year ("1985", "1980s", "1985-89") lists what came out then.
    if let Some(r) = crate::years::YearRange::parse(term) {
        out.extend(albums_of(l.tracks.iter().filter(|x| r.contains(x.year))).into_iter().take(40));
        out.extend(l.tracks.iter().filter(|x| r.contains(x.year)).take(80).map(track_item));
    }
    let artists: BTreeSet<&str> = l.tracks.iter().map(|x| x.artist.as_str()).filter(|a| a.to_lowercase().contains(&t)).collect();
    for a in artists.into_iter().take(30) {
        out.push(container(format!("LOCAL:ARTIST/{a}"), a, "object.container.person.musicArtist", "", None));
    }
    out.extend(albums_of(l.tracks.iter().filter(|x| x.album.to_lowercase().contains(&t) || x.artist.to_lowercase().contains(&t))).into_iter().take(40));
    out.extend(
        l.tracks.iter().filter(|x| x.title.to_lowercase().contains(&t) || x.artist.to_lowercase().contains(&t) || x.genre.to_lowercase().contains(&t)).take(80).map(track_item),
    );
    out
}

// ---------- sharing with the phone apps ----------

static SHARING: AtomicBool = AtomicBool::new(false);

/// The DNS-SD service type phones look for. Only the port, a short name and a version are
/// advertised: no file names, no counts.
pub const SERVICE_TYPE: &str = "_roomtone._tcp.local.";

/// Is this computer sharing its music folders with the phone apps? (The setting; off until switched on.)
pub fn sharing() -> bool {
    SHARING.load(Ordering::SeqCst)
}

/// Switch sharing with the phone apps on or off. Off: the questions a phone asks (`/hello`,
/// `/share`, and songs or pictures fetched with `?s=1`) are refused and the computer stops
/// advertising itself. On: it advertises (when the music server is running). Speakers are never
/// affected: they fetch songs without `?s=1`.
pub fn set_sharing(on: bool) {
    SHARING.store(on, Ordering::SeqCst);
    advertise(on);
}

/// A short, plain name for this computer, as the phone shows it.
#[allow(dead_code)]
fn computer_name() -> String {
    let raw =
        std::env::var("COMPUTERNAME").ok().or_else(|| std::process::Command::new("hostname").output().ok().and_then(|o| String::from_utf8(o.stdout).ok())).unwrap_or_default();
    let name: String = raw.trim().trim_end_matches(".local").chars().filter(|c| !c.is_control()).take(40).collect();
    if name.is_empty() {
        "Computer".into()
    } else {
        name
    }
}

#[cfg(all(feature = "advertise", not(test)))]
fn advertiser() -> &'static std::sync::Mutex<Option<(mdns_sd::ServiceDaemon, String)>> {
    static A: OnceLock<std::sync::Mutex<Option<(mdns_sd::ServiceDaemon, String)>>> = OnceLock::new();
    A.get_or_init(Default::default)
}

#[cfg(all(feature = "advertise", not(test)))]
fn advertise(on: bool) {
    use mdns_sd::{ServiceDaemon, ServiceInfo};
    let Ok(mut slot) = advertiser().lock() else { return };
    if let Some((daemon, full)) = slot.take() {
        let _ = daemon.unregister(&full);
        let _ = daemon.shutdown();
    }
    let Some(port) = port().get().copied().filter(|_| on) else { return };
    let name = computer_name();
    let host: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let props = [("v", "1"), ("name", name.as_str())];
    let Ok(info) = ServiceInfo::new(SERVICE_TYPE, &name, &format!("{host}.local."), lan_ip(), port, &props[..]) else { return };
    let info = info.enable_addr_auto();
    let full = info.get_fullname().to_string();
    if let Ok(daemon) = ServiceDaemon::new() {
        if daemon.register(info).is_ok() {
            *slot = Some((daemon, full));
        } else {
            let _ = daemon.shutdown();
        }
    }
}

#[cfg(any(not(feature = "advertise"), test))]
fn advertise(_on: bool) {}

/// The plain "sharing is off" answer.
fn sharing_off(stream: &mut TcpStream) -> std::io::Result<()> {
    let body = r#"{"sharing":"off"}"#;
    write!(stream, "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

// ---------- songs on a network share ----------

/// The folders of a `x-file-cifs://<host>/<share>/<folder>/<file>` address, percent-decoded, with the
/// host dropped. The first one is the share's name.
fn share_segments(uri: &str) -> Option<Vec<String>> {
    let rest = uri.trim().strip_prefix("x-file-cifs://")?;
    let (_host, path) = rest.split_once('/')?;
    let segs: Vec<String> = crate::m3u::percent_decode(path).split(['/', '\\']).filter(|s| !s.is_empty()).map(str::to_string).collect();
    (!segs.is_empty()).then_some(segs)
}

/// What the person's phone knows about a song on a share, to find the same song here.
#[derive(Default, Debug, Clone)]
pub struct ShareQuery {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: f32,
}

/// How a share address was matched to a file in the music folders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    /// The file's folders and name end the way the share path does, and only one file does.
    Path,
    /// Title, artist and album are the same, the length agrees, and only one file does.
    Tags,
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// The one indexed file that is the song at this share address, or nothing. Never a guess: two
/// candidates, or none, mean nothing.
///
/// 1. By path: the share's name is dropped (the share may be a parent or a child of an indexed
///    folder), and the rest, at least a folder and a file name, must end the file's path. If
///    several files qualify, the song's title must tell them apart.
/// 2. By tags: title and artist (and album when the phone has one) equal, and, when both lengths are
///    known, within three seconds.
fn match_share<'a>(l: &'a Library, q: &ShareQuery) -> Option<(&'a Track, Match)> {
    if let Some(segs) = share_segments(&q.uri) {
        let want: Vec<String> = segs[1..].iter().map(|s| s.to_lowercase()).collect();
        if want.len() >= 2 {
            let ends = |t: &Track| {
                let have: Vec<String> = t.path.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
                have.len() >= want.len() && have[have.len() - want.len()..] == want[..]
            };
            let found: Vec<&Track> = l.tracks.iter().filter(|t| ends(t)).collect();
            match found.as_slice() {
                [one] => return Some((one, Match::Path)),
                [] => {}
                many => {
                    let titled: Vec<&&Track> = many.iter().filter(|t| !q.title.trim().is_empty() && same(&t.title, &q.title)).collect();
                    if let [one] = titled.as_slice() {
                        return Some((one, Match::Path));
                    }
                    return None;
                }
            }
        }
    }
    if q.title.trim().is_empty() || q.artist.trim().is_empty() {
        return None;
    }
    let found: Vec<&Track> = l
        .tracks
        .iter()
        .filter(|t| same(&t.title, &q.title) && same(&t.artist, &q.artist))
        .filter(|t| q.album.trim().is_empty() || same(&t.album, &q.album))
        .filter(|t| q.duration <= 0.0 || t.duration <= 0.0 || (t.duration - q.duration).abs() <= 3.0)
        .collect();
    match found.as_slice() {
        [one] => Some((one, Match::Tags)),
        _ => None,
    }
}

/// The JSON a phone gets for a song on a share: this server's own paths (never a host), or `null`.
fn share_answer(q: &ShareQuery) -> String {
    let Ok(l) = lib().read() else { return "null".into() };
    match match_share(&l, q) {
        Some((t, how)) => serde_json::json!({
            "path": format!("/t/{}.{}?s=1", t.id, t.ext),
            "art": format!("/a/{}?s=1", t.id),
            "title": t.title,
            "artist": t.artist,
            "album": t.album,
            "duration": t.duration,
            "by": if how == Match::Path { "path" } else { "tags" },
        })
        .to_string(),
        None => "null".into(),
    }
}

fn query_of(path: &str) -> ShareQuery {
    let mut q = ShareQuery::default();
    for pair in path.split_once('?').map(|(_, q)| q).unwrap_or("").split('&') {
        let Some((k, v)) = pair.split_once('=') else { continue };
        let v = crate::m3u::percent_decode(v);
        match k {
            "u" => q.uri = v,
            "title" => q.title = v,
            "artist" => q.artist = v,
            "album" => q.album = v,
            "d" => q.duration = v.parse().unwrap_or(0.0),
            _ => {}
        }
    }
    q
}

/// How many entries one `/library` answer holds.
const LIBRARY_PAGE: usize = 150;

/// The part of an address from its first `/t/` or `/a/` on (the host is never sent to a phone).
fn own_path(uri: &str, kind: &str) -> Option<String> {
    uri.find(kind).map(|i| format!("{}?s=1", &uri[i..]))
}

/// A page of the library for a phone: what `browse` or `search` lists, minus the folder views (which
/// would name places on the disk), as JSON with this server's own paths only.
fn library_answer(path: &str) -> String {
    let (mut id, mut query, mut offset) = (String::new(), None, 0usize);
    for pair in path.split_once('?').map(|(_, q)| q).unwrap_or("").split('&') {
        let Some((k, v)) = pair.split_once('=') else { continue };
        let v = crate::m3u::percent_decode(v);
        match k {
            "id" => id = v,
            "q" => query = Some(v),
            "offset" => offset = v.parse().unwrap_or(0),
            _ => {}
        }
    }
    let all: Vec<Item> = match query.filter(|q| !q.trim().is_empty()) {
        Some(q) => search(q.trim()),
        None => {
            let id = if id.is_empty() { "LOCAL:ROOT".to_string() } else { id };
            if id.contains("FOLDER") || !id.starts_with("LOCAL:") {
                vec![]
            } else {
                browse(&id, &[]).into_iter().filter(|i| !i.id.contains("FOLDER")).collect()
            }
        }
    };
    let total = all.len();
    let items: Vec<serde_json::Value> = all
        .into_iter()
        .skip(offset)
        .take(LIBRARY_PAGE)
        .map(|i| {
            serde_json::json!({
                "id": i.id,
                "title": i.title,
                "artist": i.artist,
                "album": i.album,
                "class": i.class,
                "container": i.is_container,
                "path": own_path(&i.uri, "/t/"),
                "art": i.art.as_deref().and_then(|a| own_path(a, "/a/")),
                "duration": i.duration,
                "year": i.year,
                "track_no": i.track_no,
                "genre": i.genre,
            })
        })
        .collect();
    serde_json::json!({"items": items, "more": offset + LIBRARY_PAGE < total, "total": total}).to_string()
}

fn json_reply(stream: &mut TcpStream, body: &str, head_only: bool) -> std::io::Result<()> {
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len())?;
    if !head_only {
        stream.write_all(body.as_bytes())?;
    }
    Ok(())
}

// ---------- the little web server ----------

fn serve(mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    head_line(&mut reader, &mut request)?;
    let mut range: Option<(u64, Option<u64>)> = None;
    let mut lines = 0;
    loop {
        let mut line = String::new();
        lines += 1;
        if lines > MAX_HEAD_LINES {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "too many header lines"));
        }
        if head_line(&mut reader, &mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(r) = lower.strip_prefix("range: bytes=") {
            let r = r.trim();
            if let Some((a, b)) = r.split_once('-') {
                if let Ok(start) = a.parse::<u64>() {
                    range = Some((start, b.parse::<u64>().ok()));
                }
            }
        }
    }
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    let head_only = method == "HEAD";
    // Questions from the phone apps (see `sources::computer`): is this Roomtone, and which of its
    // songs is this share address? Only what the folders hold is ever named.
    if (path == "/hello" || path.starts_with("/share?") || path.starts_with("/library")) && !sharing() {
        return sharing_off(&mut stream);
    }
    if path == "/hello" {
        let songs = lib().read().map(|l| l.tracks.len()).unwrap_or(0);
        return json_reply(&mut stream, &serde_json::json!({"roomtone": "library", "songs": songs}).to_string(), head_only);
    }
    if path == "/library" || path.starts_with("/library?") {
        return json_reply(&mut stream, &library_answer(path), head_only);
    }
    if path.starts_with("/share?") {
        return json_reply(&mut stream, &share_answer(&query_of(path)), head_only);
    }
    let (kind, rest) = match path.get(1..3) {
        Some("t/") => ("t", &path[3..]),
        Some("a/") => ("a", &path[3..]),
        Some("p/") => return relay(&mut stream, &path[3..], range, head_only),
        _ => return not_found(&mut stream),
    };
    let id = rest.split('.').next().unwrap_or("").split('?').next().unwrap_or("");
    // A phone asks with `?s=1`; only while sharing is on.
    if path.contains("?s=1") && !sharing() {
        return sharing_off(&mut stream);
    }
    let track = lib().read().ok().and_then(|l| l.by_id.get(id).map(|i| l.tracks[*i].clone()));
    let Some(track) = track else { return not_found(&mut stream) };
    if kind == "a" {
        return match art_bytes(&track) {
            Some((bytes, mime)) => {
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: max-age=86400\r\nConnection: close\r\n\r\n", bytes.len())?;
                if !head_only {
                    stream.write_all(&bytes)?;
                }
                Ok(())
            }
            None => not_found(&mut stream),
        };
    }
    let mut file = std::fs::File::open(&track.path)?;
    let len = file.metadata()?.len();
    let mime = match track.ext.as_str() {
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "m4a" | "aac" | "alac" => "audio/mp4",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "aif" | "aiff" => "audio/aiff",
        "wma" => "audio/x-ms-wma",
        _ => "application/octet-stream",
    };
    let (start, end) = match range {
        Some((s, e)) if s < len => (s, e.unwrap_or(len - 1).min(len - 1)),
        _ => (0, len.saturating_sub(1)),
    };
    let count = end + 1 - start;
    if range.is_some() {
        write!(stream, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{len}\r\n")?;
    } else {
        write!(stream, "HTTP/1.1 200 OK\r\n")?;
    }
    write!(stream, "Content-Type: {mime}\r\nContent-Length: {count}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n")?;
    if head_only {
        return Ok(());
    }
    file.seek(SeekFrom::Start(start))?;
    let mut limited = file.take(count);
    std::io::copy(&mut limited, &mut stream)?;
    Ok(())
}

fn relay(stream: &mut TcpStream, id: &str, range: Option<(u64, Option<u64>)>, head_only: bool) -> std::io::Result<()> {
    // The code, without the file ending the address carries or a query.
    let code = id.split(['?', '.']).next().unwrap_or("");
    let url = proxies().lock().ok().and_then(|m| m.get(code).cloned()).or_else(|| super::memory::relay(code));
    let Some(url) = url else { return not_found(stream) };
    let agent = ureq::AgentBuilder::new().timeout_connect(std::time::Duration::from_secs(8)).user_agent(concat!("Roomtone/", env!("CARGO_PKG_VERSION"))).build();
    let mut req = agent.get(&url);
    if let Some((a, b)) = range {
        req = req.set("Range", &format!("bytes={a}-{}", b.map(|x| x.to_string()).unwrap_or_default()));
    }
    let resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(code, _)) => {
            return write!(stream, "HTTP/1.1 {code} Upstream\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
        Err(_) => return not_found(stream),
    };
    write!(stream, "HTTP/1.1 {} {}\r\n", resp.status(), resp.status_text())?;
    for h in ["Content-Type", "Content-Length", "Content-Range", "Accept-Ranges", "icy-name"] {
        if let Some(v) = resp.header(h) {
            write!(stream, "{h}: {v}\r\n")?;
        }
    }
    write!(stream, "Connection: close\r\n\r\n")?;
    if head_only {
        return Ok(());
    }
    let mut body = resp.into_reader();
    std::io::copy(&mut body, stream)?;
    Ok(())
}

fn not_found(stream: &mut TcpStream) -> std::io::Result<()> {
    stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}

fn art_bytes(t: &Track) -> Option<(Vec<u8>, &'static str)> {
    if let Some(dir) = t.path.parent() {
        for name in COVERS {
            let p = dir.join(name);
            if let Ok(b) = std::fs::read(&p) {
                return Some((b, if name.ends_with("png") { "image/png" } else { "image/jpeg" }));
            }
        }
    }
    let f = lofty::read_from_path(&t.path).ok()?;
    let tag = f.primary_tag().or_else(|| f.first_tag())?;
    let pic = tag.pictures().first()?;
    let data = pic.data().to_vec();
    let mime = if data.starts_with(&[0x89, b'P', b'N', b'G']) { "image/png" } else { "image/jpeg" };
    Some((data, mime))
}

#[cfg(test)]
mod tests {
    /// Scan a folder with one small WAV file and fetch it back the way a speaker would.
    #[test]
    fn scans_and_serves_a_folder() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-music/Test Artist");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Test Song.wav");
        let samples = 8000u32;
        let mut wav = vec![];
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + samples * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&8000u32.to_le_bytes());
        wav.extend_from_slice(&16000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(samples * 2).to_le_bytes());
        wav.extend(std::iter::repeat_n(0u8, (samples * 2) as usize));
        std::fs::write(&file, &wav).unwrap();

        let base = super::start_server();
        let root = dir.parent().unwrap().to_string_lossy().to_string();
        super::rescan(std::slice::from_ref(&root), |m| println!("{m}"));
        assert_eq!(super::track_count(), 1);
        let songs = super::browse("LOCAL:TRACKS", &[root]);
        println!("{} -> {}", songs[0].title, songs[0].uri);
        assert!(songs[0].uri.starts_with(&base));
        let local = songs[0].uri.replace(&base, &format!("http://127.0.0.1:{}", base.rsplit(':').next().unwrap()));
        let resp = ureq::get(&local).set("Range", "bytes=0-99").call().unwrap();
        assert_eq!(resp.status(), 206);
        let mut body = vec![];
        std::io::Read::read_to_end(&mut resp.into_reader(), &mut body).unwrap();
        assert_eq!(body.len(), 100);
        assert_eq!(&body[..4], b"RIFF");
        assert!(super::search("test").iter().any(|i| i.title == "Test Song"));

        // A phone asks this server which song a network-share address is (see `sources::computer`).
        let port = base.rsplit(':').next().unwrap();
        // Off until switched on: nothing a phone asks is answered, but speakers still fetch songs.
        super::set_sharing(false);
        assert!(!super::sharing(), "off by default");
        let status = |u: &str| match ureq::get(u).call() {
            Ok(r) => r.status(),
            Err(ureq::Error::Status(c, _)) => c,
            Err(e) => panic!("{e}"),
        };
        assert_eq!(status(&format!("http://127.0.0.1:{port}/hello")), 403);
        assert_eq!(status(&format!("http://127.0.0.1:{port}/share?u=x-file-cifs%3A%2F%2Fh%2FS%2Fa%2Fb.wav")), 403);
        assert_eq!(status(&format!("http://127.0.0.1:{port}/library")), 403, "the library listing is off too");
        assert_eq!(status(&songs[0].uri.replace(&base, &format!("http://127.0.0.1:{port}"))), 200, "a speaker's address works with sharing off");
        assert_eq!(status(&format!("{}?s=1", songs[0].uri.replace(&base, &format!("http://127.0.0.1:{port}")))), 403, "a phone's address does not");
        super::set_sharing(true);
        let hello: serde_json::Value = ureq::get(&format!("http://127.0.0.1:{port}/hello")).call().unwrap().into_json().unwrap();
        assert_eq!(hello["roomtone"], "library");
        let ask = |u: &str| -> serde_json::Value {
            ureq::get(&format!("http://127.0.0.1:{port}/share?u={}", crate::m3u::percent_decode("") + &u.replace(' ', "%20"))).call().unwrap().into_json().unwrap()
        };
        let hit = ask("x-file-cifs://mac.local/Shared/Test%20Artist/Test%20Song.wav");
        assert_eq!(hit["by"], "path", "{hit}");
        assert!(hit["path"].as_str().unwrap().starts_with("/t/"));
        assert!(ask("x-file-cifs://mac.local/Shared/Other%20Artist/Test%20Song.wav").is_null(), "another folder is another song");
        assert!(ask("https://example.com/Test%20Artist/Test%20Song.wav").is_null(), "only share addresses are looked up");
        let found = crate::sources::computer::resolve(
            &crate::model::Item { title: "Test Song".into(), uri: "x-file-cifs://mac.local/Shared/Test%20Artist/Test%20Song.wav".into(), ..Default::default() },
            &format!("127.0.0.1:{port}"),
        )
        .unwrap();
        assert!(found.url.starts_with(&format!("http://127.0.0.1:{port}/t/")), "{}", found.url);
        assert_eq!(crate::sources::computer::check(&format!("127.0.0.1:{port}")).unwrap(), 1);
        assert_eq!(status(&format!("http://127.0.0.1:{port}{}", hit["path"].as_str().unwrap())), 200, "the phone's address plays while sharing is on");
        // The library listing: the top level has no folders; artists, albums and songs rebuild on the chosen computer; a search works.
        let me = format!("127.0.0.1:{port}");
        let top = crate::sources::computer::library(&me, "", "").unwrap();
        let names: Vec<&str> = top.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(names, ["Artists", "Albums", "Songs", "Genres"], "no Folders view: it would name places on the disk");
        let songs_list = crate::sources::computer::library(&me, "LOCAL:TRACKS", "").unwrap();
        assert!(!songs_list.is_empty() && songs_list.iter().all(|i| i.uri.starts_with(&format!("http://{me}/t/")) && i.uri.ends_with("?s=1")), "{songs_list:?}");
        assert!(crate::sources::computer::library(&me, "LOCAL:FOLDERS", "").is_err());
        let found_by_search = crate::sources::computer::library(&me, "", "Test Song").unwrap();
        assert!(found_by_search.iter().any(|i| i.title == "Test Song" && !i.is_container), "{found_by_search:?}");
        assert!(crate::sources::local_address(songs_list.iter().find(|i| !i.is_container).unwrap()).is_ok(), "a listed song plays as it is");
        assert_eq!(status(&format!("http://127.0.0.1:{port}/library?id=LOCAL%3AFOLDERS")), 200);
        let raw: serde_json::Value = ureq::get(&format!("http://127.0.0.1:{port}/library?id=LOCAL%3AFOLDERS")).call().unwrap().into_json().unwrap();
        assert_eq!(raw["items"].as_array().unwrap().len(), 0, "folders are never listed");
        super::set_sharing(false);
        let off = crate::sources::computer::check(&format!("127.0.0.1:{port}")).unwrap_err();
        assert!(off.contains("Sharing is off"), "{off}");
        super::set_sharing(true);

        // A song dropped on the window from outside the music folders: playable, and kept across a rescan.
        let away = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-dropped");
        std::fs::create_dir_all(away.join("album")).unwrap();
        std::fs::write(away.join("Dropped Song.wav"), &wav).unwrap();
        std::fs::write(away.join("album/Inside.wav"), &wav).unwrap();
        std::fs::write(away.join("notes.txt"), b"not music").unwrap();
        let none = super::add_dropped(&[away.join("notes.txt"), away.join("missing.wav")]);
        assert!(none.is_empty(), "only audio files are taken");
        let items = super::add_dropped(&[away.join("Dropped Song.wav"), away.join("album")]);
        assert_eq!(items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["Dropped Song", "Inside"], "a file, then the songs in a folder");
        let fetch = |uri: &str| {
            let local = uri.replace(&base, &format!("http://127.0.0.1:{}", base.rsplit(':').next().unwrap()));
            ureq::get(&local).set("Range", "bytes=0-3").call().map(|r| r.status()).map_err(|e| e.to_string())
        };
        assert_eq!(fetch(&items[0].uri).unwrap(), 206, "a speaker can fetch it");
        assert_eq!(super::add_dropped(&[away.join("Dropped Song.wav")])[0].uri, items[0].uri, "the same song gets the same address");
        super::rescan(&[dir.parent().unwrap().to_string_lossy().to_string()], |_| {});
        assert_eq!(fetch(&items[0].uri).unwrap(), 206, "still playable after the folders are read again");
        assert!(super::path_of_address(&items[1].uri).is_some());
    }
}

#[cfg(test)]
mod server_limits {
    use super::*;

    #[test]
    fn only_local_addresses_are_served() {
        for ok in ["127.0.0.1", "10.1.2.3", "172.16.120.222", "172.31.0.1", "192.168.1.20", "169.254.3.4", "::1", "fd12::1", "fe80::1", "::ffff:192.168.1.5"] {
            assert!(is_local(ok.parse().unwrap()), "{ok} is local");
        }
        for no in ["8.8.8.8", "172.32.0.1", "100.64.0.1", "2001:db8::1", "::ffff:8.8.8.8"] {
            assert!(!is_local(no.parse().unwrap()), "{no} is not local");
        }
    }

    fn pair() -> (TcpStream, TcpStream) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (s, _) = l.accept().unwrap();
        (c, s)
    }

    #[test]
    fn an_endless_request_line_is_refused_not_buffered() {
        let (mut client, server) = pair();
        let t = thread::spawn(move || serve(server));
        client.write_all(&vec![b'A'; MAX_HEAD_LINE * 3]).unwrap();
        let r = t.join().unwrap();
        assert!(r.is_err(), "a line with no end must be refused");
    }

    #[test]
    fn too_many_header_lines_are_refused() {
        let (mut client, server) = pair();
        let t = thread::spawn(move || serve(server));
        let mut req = String::from("GET /x HTTP/1.1\r\n");
        for i in 0..200 {
            req.push_str(&format!("X-{i}: y\r\n"));
        }
        client.write_all(req.as_bytes()).unwrap();
        assert!(t.join().unwrap().is_err());
    }

    #[test]
    fn a_short_ordinary_request_still_gets_an_answer() {
        let (mut client, server) = pair();
        let t = thread::spawn(move || serve(server));
        client.write_all(b"GET /nothing HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut got = String::new();
        client.read_to_string(&mut got).unwrap();
        assert!(got.starts_with("HTTP/1.1 404"), "{got}");
        t.join().unwrap().unwrap();
    }
}

#[cfg(test)]
mod playlist_files {
    use super::*;

    #[test]
    fn songs_are_found_by_address_and_by_path_even_from_another_computer() {
        let id = "m3u-test-0001".to_string();
        {
            let mut l = lib().write().unwrap();
            let t = Track {
                id: id.clone(),
                path: PathBuf::from("/Users/me/Music/Marlow Quartet/Morning Fog.flac"),
                title: "Morning Fog".into(),
                artist: "Marlow Quartet".into(),
                album: "Low Tide".into(),
                genre: String::new(),
                track_no: 1,
                year: 0,
                duration: 200.0,
                ext: "flac".into(),
            };
            let at = l.tracks.len();
            l.tracks.push(t);
            l.by_id.insert(id.clone(), at);
        }
        assert_eq!(path_of_address(&format!("http://192.168.1.5:52880/t/{id}.flac")), Some(PathBuf::from("/Users/me/Music/Marlow Quartet/Morning Fog.flac")));
        assert_eq!(path_of_address("http://x/other.mp3"), None);
        // Another computer's path (a Windows drive) still finds it by the last folder and file name.
        let found = item_for_path(Path::new("D:\\Old Music\\marlow quartet\\MORNING FOG.flac")).expect("matched by folder and file name");
        assert_eq!(found.title, "Morning Fog");
        assert!(found.uri.ends_with(&format!("/t/{id}.flac")));
        assert!(item_for_path(Path::new("/nowhere/Else/song.mp3")).is_none());
        assert!(item_for_path(Path::new("Morning Fog.flac")).is_none(), "a bare file name is too loose to trust");
        assert_eq!(item_for_name("morning fog", "MARLOW QUARTET").map(|i| i.title), Some("Morning Fog".into()));
        assert!(item_for_name("Morning Fog", "Someone Else").is_none() && item_for_name("", "").is_none());
    }
}

#[cfg(test)]
mod years {
    use super::*;

    #[test]
    fn a_search_that_is_only_a_year_lists_what_came_out_then() {
        let mut l = Library::default();
        l.tracks.push(Track {
            id: "year-test-0001".into(),
            path: PathBuf::from("/Users/me/Music/Year Test/Song.mp3"),
            title: "Song From 1961".into(),
            artist: "Year Tester".into(),
            album: "Year Test Album".into(),
            genre: String::new(),
            track_no: 1,
            year: 1961,
            duration: 100.0,
            ext: "mp3".into(),
        });
        let by = |t: &str| search_in(&l, t).into_iter().filter(|i| i.artist == "Year Tester").map(|i| (i.title, i.year)).collect::<Vec<_>>();
        assert!(by("1961").contains(&("Year Test Album".into(), 1961)) && by("1961").contains(&("Song From 1961".into(), 1961)), "{:?}", by("1961"));
        assert!(by("1960s").iter().any(|(t, _)| t == "Year Test Album"));
        assert!(by("1962").is_empty(), "another year finds nothing of it");
        assert!(by("Year Tester").iter().any(|(t, _)| t == "Year Test Album"), "an ordinary search still works");
    }
}

#[cfg(test)]
mod relay_addresses {
    use super::*;

    #[test]
    fn relay_addresses_end_like_audio_files() {
        assert_eq!(relay_extension("https://pdst.fm/e/traffic.megaphone.fm/GLT1544818210.mp3"), "mp3");
        assert_eq!(relay_extension("https://cdn.example/show/ep1.M4A?token=1"), "m4a");
        assert_eq!(relay_extension("https://cdn.example/live/stream"), "mp3", "no ending: the usual one");
        assert_eq!(relay_extension("https://cdn.example/page.html"), "mp3", "not an audio ending");
        assert_eq!(relay_extension("https://cdn.example/a.flac#t=1"), "flac");
    }

    #[test]
    fn a_relayed_address_has_an_ending_and_keeps_its_code() {
        let url = "https://pdst.fm/e/traffic.megaphone.fm/relay-test-0001.mp3";
        let relayed = proxied(url);
        if let Some(rest) = relayed.rsplit_once("/p/") {
            assert!(rest.1.ends_with(".mp3"), "{relayed}");
            let code = rest.1.split(['?', '.']).next().unwrap();
            assert_eq!(code.len(), 16);
            assert_eq!(proxies().lock().unwrap().get(code).map(String::as_str), Some(url), "the code on the address finds the original");
        } else {
            assert_eq!(relayed, url, "without a running server the address is left alone");
        }
    }
}

#[cfg(test)]
mod share_matching {
    use super::*;

    fn track(path: &str, title: &str, artist: &str, album: &str, duration: f32) -> Track {
        Track {
            id: title.into(),
            path: PathBuf::from(path),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            genre: String::new(),
            track_no: 1,
            year: 0,
            duration,
            ext: "mp3".into(),
        }
    }
    fn lib_of(tracks: Vec<Track>) -> Library {
        Library { by_id: tracks.iter().enumerate().map(|(i, t)| (t.id.clone(), i)).collect(), tracks, roots: vec![] }
    }
    fn q(uri: &str) -> ShareQuery {
        ShareQuery { uri: uri.into(), ..Default::default() }
    }

    #[test]
    fn share_paths_are_split_and_decoded() {
        assert_eq!(share_segments("x-file-cifs://mac.local/Music/Wolf%20Alice/My%20Love/01%20Bros.mp3").unwrap(), ["Music", "Wolf Alice", "My Love", "01 Bros.mp3"]);
        assert!(share_segments("http://x/y").is_none());
        assert!(share_segments("x-file-cifs://host").is_none());
    }

    #[test]
    fn a_share_path_finds_the_file_whatever_the_share_root_is() {
        let l = lib_of(vec![
            track("/Users/me/Music/Wolf Alice/My Love/01 Bros.mp3", "Bros", "Wolf Alice", "My Love", 200.0),
            track("/Users/me/Music/Other/My Love/02 Bros.mp3", "Bros", "Other", "My Love", 200.0),
        ]);
        // The share is the Music folder itself, or the home folder above it, or the album folder below.
        for uri in [
            "x-file-cifs://m/Music/Wolf%20Alice/My%20Love/01%20Bros.mp3",
            "x-file-cifs://m/me/Music/Wolf%20Alice/My%20Love/01%20Bros.mp3",
            "x-file-cifs://m/Album/My%20Love/01%20Bros.mp3",
        ] {
            let (t, how) = match_share(&l, &q(uri)).unwrap_or_else(|| panic!("{uri}"));
            assert_eq!((t.path.to_string_lossy().contains("Wolf Alice"), how), (true, Match::Path), "{uri}");
        }
        assert!(match_share(&l, &q("x-file-cifs://m/Music/wolf%20alice/my%20love/01%20bros.MP3")).is_some(), "shares ignore case");
        assert!(match_share(&l, &q("x-file-cifs://m/Music/Wolf%20Alice/My%20Love/09%20Nope.mp3")).is_none());
        assert!(match_share(&l, &q("x-file-cifs://m/Music/01%20Bros.mp3")).is_none(), "a bare file name is too little to go on");
    }

    #[test]
    fn two_candidates_are_never_guessed_between() {
        let l = lib_of(vec![track("/a/Music/X/Same/01.mp3", "One", "X", "Same", 100.0), track("/b/Music/X/Same/01.mp3", "One", "X", "Same", 100.0)]);
        assert!(match_share(&l, &q("x-file-cifs://m/Music/X/Same/01.mp3")).is_none());
        let l = lib_of(vec![track("/a/Music/X/Same/01.mp3", "One", "X", "Same", 100.0), track("/b/Music/X/Same/01.mp3", "Two", "X", "Same", 100.0)]);
        let with_title = ShareQuery { uri: "x-file-cifs://m/Music/X/Same/01.mp3".into(), title: "Two".into(), ..Default::default() };
        assert_eq!(match_share(&l, &with_title).unwrap().0.title, "Two", "the title tells equal paths apart");
    }

    #[test]
    fn tags_are_the_fallback_and_must_agree_on_length() {
        let l = lib_of(vec![track("/Music/x/y.mp3", "Bros", "Wolf Alice", "My Love", 200.0)]);
        let ask =
            |d: f32, album: &str| ShareQuery { uri: "x-file-cifs://m/Elsewhere/Q.mp3".into(), title: "bros".into(), artist: "WOLF ALICE".into(), album: album.into(), duration: d };
        assert_eq!(match_share(&l, &ask(201.0, "")).unwrap().1, Match::Tags);
        assert!(match_share(&l, &ask(240.0, "")).is_none(), "a different length is a different recording");
        assert!(match_share(&l, &ask(200.0, "Another Album")).is_none());
        assert!(
            match_share(&l, &ShareQuery { uri: "x-file-cifs://m/Elsewhere/Q.mp3".into(), title: "Bros".into(), ..Default::default() }).is_none(),
            "a title alone is not enough"
        );
    }
}
