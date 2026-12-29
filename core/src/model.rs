//! Everything the window shows, shared between the UI and the background workers.

use std::collections::HashMap;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum System {
    S1,
    S2,
}

impl System {
    pub fn label(self) -> &'static str {
        match self {
            System::S1 => "S1",
            System::S2 => "S2",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct RoomSettings {
    pub bass: i32,
    pub treble: i32,
    pub loudness: bool,
    pub night: Option<bool>,
    pub speech: Option<bool>,
    pub status_light: bool,
    /// Left/right balance of a stereo pair, -100 (all left) to 100 (all right). `None` for a single speaker.
    pub balance: Option<i32>,
    // Home-theatre settings. Each is `None` unless the room has what it needs: a sub or surrounds
    // bonded to it, a soundbar model, a measured room tuning (see `SoundKind`).
    pub sub_enabled: Option<bool>,
    pub sub_level: Option<i32>,
    pub sub_inverted: Option<bool>,
    pub surround_enabled: Option<bool>,
    pub surround_tv: Option<i32>,
    pub surround_music: Option<i32>,
    pub height: Option<i32>,
    pub delay: Option<i32>,
    pub trueplay: Option<bool>,
}

/// The home-theatre settings a room may have, besides bass, treble and the on/off ones.
/// On/off ones carry 0 or 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SoundKind {
    SubEnabled,
    SubLevel,
    SubInverted,
    SurroundEnabled,
    SurroundTv,
    SurroundMusic,
    Height,
    Delay,
    /// A measured room tuning (Trueplay) on or off. Roomtone can't make one.
    Trueplay,
}

impl SoundKind {
    pub const ALL: [SoundKind; 9] = [
        SoundKind::SubEnabled,
        SoundKind::SubLevel,
        SoundKind::SubInverted,
        SoundKind::SurroundEnabled,
        SoundKind::SurroundTv,
        SoundKind::SurroundMusic,
        SoundKind::Height,
        SoundKind::Delay,
        SoundKind::Trueplay,
    ];

    /// The `EQType` the speaker's `GetEQ` and `SetEQ` know it by (not for the room tuning, which has its own action).
    pub fn eq_type(self) -> Option<&'static str> {
        Some(match self {
            SoundKind::SubEnabled => "SubEnabled",
            SoundKind::SubLevel => "SubGain",
            SoundKind::SubInverted => "SubPolarity",
            SoundKind::SurroundEnabled => "SurroundEnabled",
            SoundKind::SurroundTv => "SurroundLevel",
            SoundKind::SurroundMusic => "MusicSurroundLevel",
            SoundKind::Height => "HeightChannelLevel",
            SoundKind::Delay => "AudioDelay",
            SoundKind::Trueplay => return None,
        })
    }

    /// On/off (0 or 1), as opposed to a level.
    pub fn is_toggle(self) -> bool {
        matches!(self, SoundKind::SubEnabled | SoundKind::SubInverted | SoundKind::SurroundEnabled | SoundKind::Trueplay)
    }

    /// The lowest and highest value Roomtone sends. These are the ranges the maker's own app is
    /// known to use; the speakers don't publish them, so a value outside them is refused by the speaker.
    pub fn range(self) -> (i32, i32) {
        match self {
            SoundKind::SubLevel | SoundKind::SurroundTv | SoundKind::SurroundMusic => (-15, 15),
            SoundKind::Height => (-10, 10),
            SoundKind::Delay => (0, 5),
            _ => (0, 1),
        }
    }

    /// The name assistants use for it.
    pub fn key(self) -> &'static str {
        match self {
            SoundKind::SubEnabled => "sub_enabled",
            SoundKind::SubLevel => "sub_level",
            SoundKind::SubInverted => "sub_inverted",
            SoundKind::SurroundEnabled => "surround_enabled",
            SoundKind::SurroundTv => "surround_tv_level",
            SoundKind::SurroundMusic => "surround_music_level",
            SoundKind::Height => "height_level",
            SoundKind::Delay => "audio_delay",
            SoundKind::Trueplay => "trueplay",
        }
    }

    /// What a room needs to have this setting, in words (for an assistant that asks for one it lacks).
    pub fn needs(self) -> &'static str {
        match self {
            SoundKind::SubEnabled | SoundKind::SubLevel | SoundKind::SubInverted => "sub bonded to it",
            SoundKind::SurroundEnabled | SoundKind::SurroundTv | SoundKind::SurroundMusic => "pair of surround speakers bonded to it",
            SoundKind::Height => "height channel (an Arc)",
            SoundKind::Delay => "soundbar",
            SoundKind::Trueplay => "tuning measured in the Sonos app",
        }
    }

    pub fn clamp(self, v: i32) -> i32 {
        let (lo, hi) = self.range();
        v.clamp(lo, hi)
    }
}

impl RoomSettings {
    /// The value of a home-theatre setting, or `None` if this room doesn't have it.
    pub fn get(&self, kind: SoundKind) -> Option<i32> {
        let b = |v: Option<bool>| v.map(i32::from);
        match kind {
            SoundKind::SubEnabled => b(self.sub_enabled),
            SoundKind::SubLevel => self.sub_level,
            SoundKind::SubInverted => b(self.sub_inverted),
            SoundKind::SurroundEnabled => b(self.surround_enabled),
            SoundKind::SurroundTv => self.surround_tv,
            SoundKind::SurroundMusic => self.surround_music,
            SoundKind::Height => self.height,
            SoundKind::Delay => self.delay,
            SoundKind::Trueplay => b(self.trueplay),
        }
    }

    pub fn set(&mut self, kind: SoundKind, v: i32) {
        let v = kind.clamp(v);
        match kind {
            SoundKind::SubEnabled => self.sub_enabled = Some(v != 0),
            SoundKind::SubLevel => self.sub_level = Some(v),
            SoundKind::SubInverted => self.sub_inverted = Some(v != 0),
            SoundKind::SurroundEnabled => self.surround_enabled = Some(v != 0),
            SoundKind::SurroundTv => self.surround_tv = Some(v),
            SoundKind::SurroundMusic => self.surround_music = Some(v),
            SoundKind::Height => self.height = Some(v),
            SoundKind::Delay => self.delay = Some(v),
            SoundKind::Trueplay => self.trueplay = Some(v != 0),
        }
    }

    /// Does the room have any home-theatre setting?
    pub fn has_home_theatre(&self) -> bool {
        SoundKind::ALL.iter().any(|k| self.get(*k).is_some())
    }
}

/// A soundbar (or amp) model name: the ones with TV audio, which have night sound and a lip-sync delay.
pub fn model_is_soundbar(model: &str) -> bool {
    let m = model.to_lowercase();
    ["beam", "arc", "ray", "playbar", "playbase", "amp", "soundbar"].iter().any(|k| m.contains(k))
}

/// The models that have a height channel (Dolby Atmos speakers on top).
pub fn model_has_height(model: &str) -> bool {
    model.to_lowercase().contains("arc")
}

#[derive(Clone, Debug)]
pub struct Room {
    pub uuid: String,
    pub name: String,
    pub ip: String,
    pub model: String,
    pub version: String,
    pub volume: u8,
    pub muted: bool,
    pub settings: Option<RoomSettings>,
    /// Did the speaker answer the last time it was asked? (None: not asked yet.)
    pub online: Option<bool>,
    pub last_seen: Option<Instant>,
    pub problem: String,
}

impl Room {
    /// Best guess from the model name; the speaker refuses the input if it has none.
    pub fn has_line_in(&self) -> bool {
        let m = self.model.to_lowercase();
        ["port", "connect", "amp", "five", "play:5", "era", "zp", "line"].iter().any(|k| m.contains(k))
    }
    pub fn has_tv(&self) -> bool {
        let m = self.model.to_lowercase();
        ["beam", "arc", "ray", "playbar", "playbase", "amp", "soundbar"].iter().any(|k| m.contains(k))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transport {
    #[default]
    Stopped,
    Playing,
    Paused,
    Transitioning,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub fn next(self) -> Repeat {
        match self {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        }
    }
}

pub fn play_mode(shuffle: bool, repeat: Repeat) -> &'static str {
    match (shuffle, repeat) {
        (false, Repeat::Off) => "NORMAL",
        (false, Repeat::All) => "REPEAT_ALL",
        (false, Repeat::One) => "REPEAT_ONE",
        (true, Repeat::Off) => "SHUFFLE_NOREPEAT",
        (true, Repeat::All) => "SHUFFLE",
        (true, Repeat::One) => "SHUFFLE_REPEAT_ONE",
    }
}

pub fn parse_play_mode(mode: &str) -> (bool, Repeat) {
    match mode {
        "REPEAT_ALL" => (false, Repeat::All),
        "REPEAT_ONE" => (false, Repeat::One),
        "SHUFFLE_NOREPEAT" => (true, Repeat::Off),
        "SHUFFLE" => (true, Repeat::All),
        "SHUFFLE_REPEAT_ONE" => (true, Repeat::One),
        _ => (false, Repeat::Off),
    }
}

/// Bookkeeping for one play-along link: who was last used, and whether the two have drifted apart.
#[derive(Clone, Debug, Default)]
pub struct LinkSync {
    /// The group the person last used and when: the one the other follows if they drift.
    pub acted: Option<(String, Instant)>,
    /// Since when the two have been on different songs or in different states.
    pub drift_since: Option<Instant>,
    /// When the follower was last brought back in step.
    pub resynced: Option<Instant>,
}

#[derive(Clone, Debug, Default)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art: Option<String>,
    pub duration: f32,
    pub position: f32,
    pub stamp: Option<Instant>,
    pub track_no: u32,
    pub transport: Transport,
    pub source: String,
    pub is_stream: bool,
    /// The address of the song itself.
    pub uri: String,
    /// What the room was asked to play (station, queue...) and the details the speaker reports.
    pub media_uri: String,
    pub media_meta: String,
    pub track_meta: String,
}

impl NowPlaying {
    /// What's playing, as something that can be saved to Favorites.
    pub fn as_item(&self) -> Option<Item> {
        if self.is_empty() {
            return None;
        }
        let item = if self.is_stream {
            let u = &self.media_uri;
            if u.is_empty() || ["x-rincon-stream:", "x-sonos-htastream:", "x-rincon:", "x-rincon-queue:"].iter().any(|p| u.starts_with(p)) {
                return None;
            }
            let name = if !self.source.is_empty() && self.source != "Radio" { self.source.clone() } else { self.title.clone() };
            Item {
                title: name,
                uri: u.clone(),
                meta: self.media_meta.clone(),
                class: "object.item.audioItem.audioBroadcast".into(),
                art: self.art.clone(),
                description: "Station".into(),
                ..Default::default()
            }
        } else {
            if self.uri.is_empty() || self.uri.starts_with("x-rincon") {
                return None;
            }
            Item {
                title: self.title.clone(),
                artist: self.artist.clone(),
                album: self.album.clone(),
                art: self.art.clone(),
                uri: self.uri.clone(),
                meta: if self.uri.starts_with("http") { String::new() } else { self.track_meta.clone() },
                class: "object.item.audioItem.musicTrack".into(),
                duration: self.duration,
                ..Default::default()
            }
        };
        Some(item)
    }
}

impl NowPlaying {
    pub fn live_position(&self) -> f32 {
        let mut p = self.position;
        if self.transport == Transport::Playing {
            if let Some(s) = self.stamp {
                p += s.elapsed().as_secs_f32();
            }
        }
        if self.duration > 0.0 {
            p.min(self.duration)
        } else {
            p
        }
    }
    pub fn is_empty(&self) -> bool {
        self.title.is_empty() && self.source.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Group {
    pub id: String,
    pub coordinator: String,
    pub members: Vec<String>,
    pub now: NowPlaying,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub crossfade: bool,
    pub volume: u8,
    pub muted: bool,
    pub sleep_left: Option<u32>,
    /// An alarm is ringing here: it can be snoozed or stopped.
    pub alarm_ringing: bool,
    pub queue: Option<Vec<Item>>,
    /// The podcast episode playing here (its audio address), and since when we've known so.
    pub episode: Option<(String, Instant)>,
}

#[derive(Clone, Debug)]
pub struct Household {
    pub id: String,
    pub system: System,
    pub rooms: Vec<Room>,
    pub groups: Vec<Group>,
}

/// The id given to a speaker that reports no household (it was never set up in the Sonos app).
pub const UNSET_PREFIX: &str = "unset-";

impl Household {
    /// Add what another speaker's view of the same system has and this one lacks. Speakers don't
    /// always agree (a speaker added recently can be missing from an older one's list), so what
    /// one lists is not the whole system. Only adds: rooms already here and groups that overlap
    /// ones already here are left as they are, and a room last seen not answering isn't added.
    /// Returns how many rooms were added.
    pub fn absorb(&mut self, other: Household) -> usize {
        let mut added = 0;
        for r in &other.rooms {
            if self.room(&r.uuid).is_none() && r.online != Some(false) {
                self.rooms.push(r.clone());
                added += 1;
            }
        }
        for g in other.groups {
            let overlaps = self.groups.iter().any(|x| x.id == g.id || x.members.iter().any(|m| g.members.contains(m)));
            if !overlaps && g.members.iter().all(|m| self.room(m).is_some()) {
                self.groups.push(g);
            }
        }
        // A room the other view grouped with a room we already had is on its own here.
        let ungrouped: Vec<String> = self.rooms.iter().filter(|r| !self.groups.iter().any(|g| g.members.contains(&r.uuid))).map(|r| r.uuid.clone()).collect();
        for uuid in ungrouped {
            self.groups.push(Group { id: uuid.clone(), coordinator: uuid.clone(), members: vec![uuid], ..Default::default() });
        }
        self.rooms.sort_by_key(|a| a.name.to_lowercase());
        let rooms = &self.rooms;
        self.groups.sort_by_key(|g| rooms.iter().position(|r| r.uuid == g.coordinator).unwrap_or(usize::MAX));
        added
    }
    /// False for a speaker that belongs to no system yet: its household id is empty.
    pub fn is_set_up(&self) -> bool {
        !self.id.is_empty() && !self.id.starts_with(UNSET_PREFIX)
    }
    pub fn room(&self, uuid: &str) -> Option<&Room> {
        self.rooms.iter().find(|r| r.uuid == uuid)
    }
    pub fn room_mut(&mut self, uuid: &str) -> Option<&mut Room> {
        self.rooms.iter_mut().find(|r| r.uuid == uuid)
    }
    /// The groups in the order the person arranged their rooms: a group goes where its
    /// earliest-listed room is. Rooms not in `order` keep the speakers' order, after the others.
    pub fn ordered_groups(&self, order: &[String]) -> Vec<&Group> {
        let rank = |g: &Group| g.members.iter().filter_map(|m| order.iter().position(|o| o == m)).min().unwrap_or(usize::MAX);
        let mut v: Vec<&Group> = self.groups.iter().collect();
        v.sort_by_key(|g| rank(g));
        v
    }

    /// `order` after moving one group up (`-1`) or down (`1`) in what's shown. Rooms of other
    /// systems keep their place in the list. `None` if it can't move that way.
    pub fn order_after_move(&self, order: &[String], group_id: &str, delta: i32) -> Option<Vec<String>> {
        let shown = self.ordered_groups(order);
        let at = shown.iter().position(|g| g.id == group_id)?;
        let to = at as i32 + delta;
        if to < 0 || to as usize >= shown.len() {
            return None;
        }
        let mut ids: Vec<&Group> = shown;
        ids.swap(at, to as usize);
        // The whole order of this system, spelled out so nothing depends on the speakers' order.
        let mine: Vec<String> = ids.iter().flat_map(|g| g.members.iter().cloned()).collect();
        let mut out: Vec<String> = order.iter().filter(|o| !self.rooms.iter().any(|r| &r.uuid == *o)).cloned().collect();
        out.extend(mine);
        Some(out)
    }

    pub fn group_name(&self, g: &Group) -> String {
        let names: Vec<&str> = g.members.iter().filter_map(|m| self.room(m).map(|r| r.name.as_str())).collect();
        match names.len() {
            0 => t!("Unknown room").into(),
            1 => names[0].to_string(),
            n => {
                let first = self.room(&g.coordinator).map(|r| r.name.as_str()).unwrap_or(names[0]);
                format!("{first} + {}", n - 1)
            }
        }
    }
}

/// A scan of a network range for speakers that the search can't reach.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScanState {
    /// What the person typed.
    pub range: String,
    pub total: usize,
    pub done: usize,
    /// Addresses where a speaker answered.
    pub found: Vec<String>,
    pub finished: bool,
    /// Why it didn't start (a range that can't be read, or is too big).
    pub error: Option<String>,
}

/// One entry from the speakers' content directory (favourite, playlist, track, album...).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: String,
    pub parent_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub class: String,
    pub uri: String,
    pub meta: String,
    pub art: Option<String>,
    pub description: String,
    pub is_container: bool,
    pub duration: f32,
    /// Where it came from: library, favorites, playlists, local, mystations, radio, podcasts, archive.
    pub source: String,
    pub genre: String,
    pub track_no: u32,
    /// The year it came out, when the source says (0: unknown).
    pub year: u32,
}

/// What identifies an item in a saved order: its title and address.
pub fn item_key(i: &Item) -> String {
    format!("{}\u{1f}{}", i.title, i.uri)
}

/// `items` in the order the person arranged them; anything not in `order` follows, as it came.
pub fn apply_item_order(order: &[String], items: Vec<Item>) -> Vec<Item> {
    if order.is_empty() {
        return items;
    }
    let mut keyed: Vec<(usize, usize, Item)> = items.into_iter().enumerate().map(|(n, i)| (order.iter().position(|k| *k == item_key(&i)).unwrap_or(usize::MAX), n, i)).collect();
    keyed.sort_by_key(|(rank, n, _)| (*rank, *n));
    keyed.into_iter().map(|(_, _, i)| i).collect()
}

/// The saved order after moving the item at `from` to `to` in `shown` (the list as it is now shown).
pub fn order_after_item_move(shown: &[Item], from: usize, to: usize) -> Option<Vec<String>> {
    if from >= shown.len() || to >= shown.len() || from == to {
        return None;
    }
    let mut keys: Vec<String> = shown.iter().map(item_key).collect();
    let k = keys.remove(from);
    keys.insert(to, k);
    Some(keys)
}

impl Item {
    pub fn subtitle(&self) -> String {
        if !self.description.is_empty() {
            return self.description.clone();
        }
        let mut parts = vec![];
        if !self.artist.is_empty() {
            parts.push(self.artist.clone());
        }
        if !self.album.is_empty() && self.album != self.title {
            parts.push(self.album.clone());
        }
        if self.year > 0 && !parts.is_empty() {
            parts.push(self.year.to_string());
        }
        if parts.is_empty() {
            kind_label(&self.class).to_string()
        } else {
            parts.join(" · ")
        }
    }

    /// Streams and inputs replace what's playing; everything else goes through the queue.
    pub fn is_stream(&self) -> bool {
        let u = self.uri.as_str();
        [
            "x-sonosapi-stream:",
            "x-sonosapi-radio:",
            "x-rincon-mp3radio:",
            "x-sonosapi-hls:",
            "x-sonosapi-hls-static:",
            "hls-radio:",
            "aac:",
            "x-rincon-stream:",
            "x-sonos-htastream:",
            "x-sonos-vli:",
            "demo-radio:",
        ]
        .iter()
        .any(|p| u.starts_with(p))
            || self.class.contains("audioBroadcast")
    }

    /// Can this be saved to the system's Favorites? Anything the speakers can play from a
    /// single address can; folders, podcast shows and archive albums can't.
    pub fn can_favorite(&self) -> bool {
        !self.uri.is_empty() && !self.id.starts_with("FV:") && !["x-rincon-queue:", "x-rincon-stream:", "x-sonos-htastream:", "x-rincon:"].iter().any(|p| self.uri.starts_with(p))
    }

    /// Albums, artists, folders and shows the speakers can't store as a favorite
    /// (no single address) are kept as favorites in this app instead.
    pub fn can_keep_in_app(&self) -> bool {
        self.is_container
            && !self.can_favorite()
            && (self.id.contains('/') || self.id.starts_with("ARTIST:"))
            && !self.id.starts_with("ALL:")
            && self.id != "R:0/0"
            && !self.is_favorite()
    }

    pub fn can_be_favorite(&self) -> bool {
        self.can_favorite() || self.can_keep_in_app()
    }

    /// Is this one of the system's Favorites (so it can be removed)?
    pub fn is_favorite(&self) -> bool {
        self.id.starts_with("FV:2/")
    }

    /// Can this be opened to show what's inside (artist, album, folder)?
    pub fn browsable(&self) -> bool {
        self.is_container && crate::sources::is_source_id(&self.id)
            || self.is_container && !self.id.starts_with("SQ:") && self.uri.is_empty()
            || self.id.starts_with("A:") && self.is_container
            || self.id.starts_with("S:") && self.is_container
            || self.id.starts_with("SQ:") && self.is_container
    }
}

/// The kind of thing an item is, for grouping and filtering search results.
pub fn item_type(item: &Item) -> &'static str {
    let c = item.class.as_str();
    if item.source == "podcasts" {
        return if item.is_container { "Podcasts" } else { "Episodes" };
    }
    if c.contains("musicArtist") || c.contains("person") {
        "Artists"
    } else if c.contains("musicAlbum") {
        "Albums"
    } else if c.contains("musicTrack") {
        "Songs"
    } else if c.contains("playlist") {
        "Playlists"
    } else if c.contains("audioBroadcast") || item.is_stream() {
        "Stations"
    } else if c.contains("genre") {
        "Genres"
    } else if item.is_container {
        "Folders"
    } else {
        "Other"
    }
}

pub const ITEM_TYPES: &[&str] =
    &[n_!("Artists"), n_!("Albums"), n_!("Songs"), n_!("Playlists"), n_!("Stations"), n_!("Podcasts"), n_!("Episodes"), n_!("Folders"), n_!("Genres"), n_!("Other")];

pub fn kind_label(class: &str) -> &'static str {
    if class.contains("musicTrack") {
        crate::i18n::tr(n_!("Song"))
    } else if class.contains("musicAlbum") {
        crate::i18n::tr(n_!("Album"))
    } else if class.contains("musicArtist") || class.contains("person") {
        crate::i18n::tr(n_!("Artist"))
    } else if class.contains("playlist") {
        crate::i18n::tr(n_!("Playlist"))
    } else if class.contains("audioBroadcast") {
        crate::i18n::tr(n_!("Station"))
    } else if class.contains("genre") {
        crate::i18n::tr(n_!("Genre"))
    } else if class.contains("container") {
        crate::i18n::tr(n_!("Folder"))
    } else {
        crate::i18n::tr(n_!("Item"))
    }
}

/// Stable, untranslated kind of an item (for apps that group or style results).
pub fn kind_type(class: &str) -> &'static str {
    if class.contains("musicTrack") {
        "track"
    } else if class.contains("musicAlbum") {
        "album"
    } else if class.contains("musicArtist") || class.contains("person") {
        "artist"
    } else if class.contains("playlist") {
        "playlist"
    } else if class.contains("audioBroadcast") {
        "station"
    } else if class.contains("genre") {
        "genre"
    } else if class.contains("container") {
        "folder"
    } else {
        "item"
    }
}

#[derive(Clone, Debug)]
pub enum Browse {
    Loading,
    Ready(Vec<Item>),
    Failed(String),
}

#[derive(Clone, Debug, Default)]
pub struct Alarm {
    pub id: String,
    pub hour: u32,
    pub minute: u32,
    pub duration_min: u32,
    pub recurrence: String,
    pub enabled: bool,
    pub room_uuid: String,
    pub program_uri: String,
    pub program_meta: String,
    pub program_name: String,
    pub play_mode: String,
    pub volume: u8,
    pub include_linked: bool,
    /// Minutes to take to rise from quiet to `volume` once it rings; 0 is off. The speakers have
    /// no such setting, so Roomtone keeps it and does the raising (see `alarm_fader`).
    pub fade_min: u32,
}

/// How long a fade-in can take, in minutes (the first, 0, is off).
pub const FADE_CHOICES: [u32; 7] = [0, 1, 2, 5, 10, 15, 30];

/// The volume a fading alarm starts at (or its own volume, if that's lower).
pub const FADE_START: u8 = 5;

/// The volume a fading alarm is saved on the speaker with, so it starts quietly.
pub fn fade_start(target: u8) -> u8 {
    target.min(FADE_START)
}

/// Does this alarm fade in? (One that is no louder than where it starts has nothing to fade.)
pub fn fades(a: &Alarm) -> bool {
    a.fade_min > 0 && a.volume > FADE_START
}

/// The volume `elapsed` seconds into a fade from `from` up to `to` over `total` seconds.
pub fn fade_volume(from: u8, to: u8, elapsed: u64, total: u64) -> u8 {
    if total == 0 || elapsed >= total || to <= from {
        return to;
    }
    (from as u64 + (to - from) as u64 * elapsed / total) as u8
}

pub fn recurrence_label(r: &str) -> String {
    match r {
        "DAILY" => t!("Every day").into(),
        "WEEKDAYS" => t!("Weekdays").into(),
        "WEEKENDS" => t!("Weekends").into(),
        "ONCE" => t!("Once").into(),
        other if other.starts_with("ON_") => {
            let names = [t!("Sun"), t!("Mon"), t!("Tue"), t!("Wed"), t!("Thu"), t!("Fri"), t!("Sat")];
            other[3..].chars().filter_map(|c| c.to_digit(10)).filter_map(|d| names.get(d as usize)).copied().collect::<Vec<_>>().join(", ")
        }
        other => other.to_string(),
    }
}

/// The state of the *Can't find my speakers?* check.
#[derive(Clone, Debug, PartialEq)]
pub enum DiagState {
    Running,
    Done(crate::diagnose::Diagnosis),
}

/// The state of the S2 compatibility look for one system.
#[derive(Clone, Debug, PartialEq)]
pub enum S2State {
    Checking,
    Done(Vec<crate::s2::RoomReport>),
    Failed(String),
}

/// What the last backup action did.
#[derive(Clone, Debug, PartialEq)]
pub enum BackupResult {
    Saved {
        file: String,
        counts: crate::backup::Counts,
        notes: Vec<String>,
    },
    Restored(crate::backup::Report),
    /// Restored onto several systems: what happened on each, by the system's name.
    RestoredEach(Vec<(String, crate::backup::Report)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Searching,
    Live,
    Demo,
    /// Shown when a search finds nothing; today the demo system appears instead.
    #[allow(dead_code)]
    NothingFound,
}

pub struct Toast {
    pub text: String,
    pub at: Instant,
    pub error: bool,
}

/// What kind of place it is (drawn differently in the sidebar).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceKind {
    /// This computer's own speakers (see `local_play`).
    Computer,
    /// A Google Cast device on the home network (see `cast_play`).
    Cast,
}

/// A place to play that is not a speaker system: one position, one queue, whichever system is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub kind: PlaceKind,
    /// The group id picked to play there (`AppState::selected_group` holds it while it is the target).
    pub group_id: String,
    pub name: String,
    /// One short line: what is playing, or what the place is.
    pub line: String,
    pub playing: bool,
}

pub struct AppState {
    pub phase: Phase,
    pub households: Vec<Household>,
    pub active: usize,
    pub selected_group: Option<String>,
    /// "This computer" as a one-room system of its own, while the experimental *Play on this
    /// computer* switch is on and something can play (see `local_play`). It is not in `households`,
    /// so nothing that talks to speakers ever tries to reach it.
    pub local: Option<Household>,
    /// The program has a way to make sound on this computer (so the switch is worth showing).
    pub local_available: bool,
    /// What the computer is playing and the list it is working through (see `local_play`).
    pub local_play: crate::local_play::Playing,
    /// Google Cast devices found on the home network, as a pseudo-system of one room each, while
    /// the experimental *Play on Cast devices* switch is on (see `cast_play`). Not in `households`.
    pub cast: Option<Household>,
    /// The program has a way to talk to Cast devices (so the switch is worth showing).
    pub cast_available: bool,
    /// The Cast devices last found (what `cast` is built from).
    pub cast_devices: Vec<crate::cast::Device>,
    /// What each Cast device is playing and the list it works through, by room id.
    pub cast_play: HashMap<String, crate::local_play::Playing>,
    pub browse: HashMap<String, Browse>,
    pub alarms: Option<Vec<Alarm>>,
    /// The system's alarms can't ring because it has no time zone set (read when alarms load).
    pub alarms_zone_unset: bool,
    /// How the speakers are bonded (read when the speaker setup is opened).
    pub layout: Option<crate::layout::Layout>,
    /// The same for the systems that are not the active one, by system id (read-only in the app).
    pub other_layouts: std::collections::HashMap<String, crate::layout::Layout>,
    /// Demo system only: rooms that are bonded into another (hidden until split off again).
    pub parked_rooms: Vec<Room>,
    pub toasts: Vec<Toast>,
    pub manual_ips: Vec<String>,
    pub recent: Vec<Item>,
    pub config: crate::config::Config,
    pub local_status: String,
    /// Streaming services the speakers say they support.
    pub music_services: Vec<crate::sources::smapi::MusicService>,
    /// What each system offers, by household id: the list differs between systems (and the same service can have another number).
    pub catalogues: HashMap<String, Vec<crate::sources::smapi::MusicService>>,
    pub link: Option<LinkState>,
    pub reconnecting: bool,
    /// Polls of the selected room that failed in a row.
    pub failures: u32,
    /// The last command the worker finished, and recent failures by command number
    /// (so the assistant link can tell whether what it asked for worked).
    pub done_seq: u64,
    pub errors: Vec<(u64, String)>,
    /// Is the assistant link (MCP) listening right now, and where.
    pub mcp_status: String,
    /// Is the now-playing display listening: `ok:PORT`, `err:WHY` or empty when it's off.
    pub frame_status: String,
    /// The speakers' clock: the seconds since midnight (local time) it showed, and when we read it.
    pub clock: Option<(Instant, u32)>,
    /// When the last "limited to" note was shown, so dragging a slider doesn't repeat it.
    pub limit_note_at: Option<Instant>,
    /// A backup file the person chose to restore, shown for them to look over.
    pub backup_preview: Option<(std::path::PathBuf, crate::backup::Summary)>,
    /// What the last save or restore did.
    pub backup_result: Option<BackupResult>,
    /// The settings file couldn't be read at start-up (it was kept aside); shown in Settings.
    pub config_problem: Option<crate::config::Problem>,
    /// How speaker events are going (empty when switched off); see `net::events::Summary`.
    pub events: crate::net::events::Summary,
    /// What the last look for a newer Roomtone found.
    pub new_version: crate::version::Outcome,
    pub version_checking: bool,
    /// Lyrics looked up this run, by `lyrics::key` (kept in memory only).
    pub lyrics: HashMap<String, crate::lyrics::State>,
    /// What internet streams said about their sound this run, by address (kept in memory only).
    pub probes: HashMap<String, crate::stream_probe::State>,
    /// What keeping the systems in step would add, by target system (a preview), and what it did.
    pub sync_preview: Option<Vec<(String, crate::backup::Report)>>,
    pub sync_result: Option<Vec<(String, crate::backup::Report)>>,
    /// A check was asked for (*Check now*) and hasn't run yet.
    pub version_check_asked: bool,
    /// The installer being fetched for a newer Roomtone.
    pub update_download: crate::update::Download,
    /// Looks that failed in a row, and when the last one did (kept in memory only).
    pub version_failures: u32,
    pub version_failed_at: u64,
    /// Results of "Check" on the Music Services page, by service number (empty: checking).
    pub service_checks: HashMap<u32, String>,
    /// Groups in different systems playing the same thing: (leading group, following group).
    /// S1 and S2 speakers can't truly group, so the app starts the same music on both and
    /// passes on play, pause, skips and seeks.
    pub links: Vec<(String, String)>,
    /// How each link is getting on, by the leading group's id (see `LinkSync`).
    pub link_sync: HashMap<String, LinkSync>,
    /// Software update status by system (household id).
    pub updates: HashMap<String, UpdateState>,
    /// Which rooms of a system the last update check found behind the offered software (names), by system.
    pub update_behind: HashMap<String, Vec<String>>,
    /// The latest *Scan another network* (addresses tried, speakers found).
    pub scan: Option<ScanState>,
    /// Years looked up for albums with none (experimental), by `yearlookup::key`.
    pub year_lookups: HashMap<String, u32>,
    /// How many albums are still being looked up.
    pub year_lookups_left: usize,
    /// The speakers (by address) an update was sent to, by system: only these are followed and counted.
    pub update_targets: HashMap<String, Vec<String>>,
    /// For each of those speakers, the software build an update is expected to take it to.
    pub update_goals: HashMap<String, Vec<String>>,
    /// What the *Can it move to S2?* look found, by system.
    pub s2: HashMap<String, S2State>,
    /// The latest *Can't find my speakers?* check.
    pub diagnosis: Option<DiagState>,
    /// How each room is connected (by room id), once asked in the *Your speakers* window.
    pub connections: HashMap<String, crate::status::Connection>,
}

/// Where a system's software update stands.
#[derive(Clone, Debug, PartialEq)]
pub enum UpdateState {
    Checking,
    UpToDate,
    Available(crate::net::speaker::UpdateOffer),
    /// Sending the update to the speakers: how many have been told so far, of how many.
    Installing(usize, usize),
    /// The speakers are downloading and restarting; how far they have got.
    Progress(UpdateProgress),
    /// Every speaker reports the new software.
    Finished(String),
    /// Still not all on the new software after a long wait.
    Unfinished(UpdateProgress),
    Failed(String),
}

/// How far a software update has got, from what each room itself reports.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateProgress {
    pub version: String,
    pub total: usize,
    /// Rooms that report the new software.
    pub done: usize,
    /// Rooms that aren't answering just now (most likely restarting).
    pub restarting: usize,
    /// Rooms that were sent the update but haven't started it: still answering on the old software
    /// and never seen restarting after a few minutes (a speaker that isn't registered can ignore it).
    pub stuck: Vec<String>,
    /// Rooms that restarted after being sent the update and came back on the software they had
    /// before, a few minutes ago: they took the request but didn't install it (the release may not
    /// be one they can run).
    pub declined: Vec<String>,
    /// Each followed room and where its own update stands, in the order the rooms were sent it.
    pub steps: Vec<(String, UpdateStep)>,
    /// Seconds since the update was sent.
    pub waited: u64,
}

/// Where one room's update stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateStep {
    /// Sent the update and still answering on the old software (downloading, or about to restart).
    Waiting,
    /// Not answering just now: most likely restarting.
    Restarting,
    /// Reports the new software.
    Done,
    /// Never seen starting the update.
    NotStarted,
    /// Restarted and came back on the old software.
    Declined,
}

/// A rough upper bound, in minutes, for updating `speakers` rooms: speakers download and restart
/// one after another more often than not, and one took about 2 minutes while five took about 30
/// (reports from the speakers' owners). Never under 10, the figure the app has always quoted.
pub fn update_minutes(speakers: usize) -> usize {
    (speakers * 6).max(10)
}

/// A sign-in to a streaming service in progress.
#[derive(Clone, Debug)]
pub struct LinkState {
    pub sid: u32,
    pub name: String,
    pub url: String,
    pub code: String,
    pub status: String,
    pub done: bool,
    pub failed: bool,
}

impl Default for AppState {
    fn default() -> Self {
        AppState {
            phase: Phase::Searching,
            households: vec![],
            active: 0,
            selected_group: None,
            local: None,
            local_available: false,
            local_play: Default::default(),
            cast: None,
            cast_available: false,
            cast_devices: vec![],
            cast_play: Default::default(),
            browse: HashMap::new(),
            alarms: None,
            alarms_zone_unset: false,
            layout: None,
            other_layouts: Default::default(),
            parked_rooms: vec![],
            toasts: vec![],
            manual_ips: vec![],
            recent: vec![],
            config: crate::config::Config::default(),
            local_status: String::new(),
            music_services: vec![],
            catalogues: HashMap::new(),
            link: None,
            reconnecting: false,
            failures: 0,
            done_seq: 0,
            errors: vec![],
            mcp_status: String::new(),
            frame_status: String::new(),
            clock: None,
            limit_note_at: None,
            backup_preview: None,
            backup_result: None,
            config_problem: None,
            events: Default::default(),
            new_version: Default::default(),
            version_checking: false,
            lyrics: HashMap::new(),
            probes: HashMap::new(),
            sync_preview: None,
            sync_result: None,
            version_check_asked: false,
            update_download: Default::default(),
            version_failures: 0,
            version_failed_at: 0,
            service_checks: HashMap::new(),
            links: vec![],
            link_sync: HashMap::new(),
            updates: HashMap::new(),
            update_behind: HashMap::new(),
            scan: None,
            year_lookups: HashMap::new(),
            year_lookups_left: 0,
            update_targets: HashMap::new(),
            update_goals: HashMap::new(),
            s2: HashMap::new(),
            diagnosis: None,
            connections: HashMap::new(),
        }
    }
}

/// The longest a system's own name may be.
pub const SYSTEM_NAME_MAX: usize = 40;

/// A name typed for a system: trimmed, runs of spaces made one, cut to `SYSTEM_NAME_MAX` characters.
pub fn clean_system_name(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(SYSTEM_NAME_MAX).collect::<String>().trim().to_string()
}

impl SystemLabel {
    /// A short form for crowded places: the person's own name, or just "S1" / "S2".
    pub fn short(&self) -> &str {
        if self.custom {
            &self.title
        } else {
            self.kind
        }
    }
}

/// How a system is shown: its name, and a line that helps tell it from the others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemLabel {
    /// The person's own name for it, or "S2 system" (and "S2 system 2", "S2 system 3" when several are the same kind).
    pub title: String,
    /// True when the person named it.
    pub custom: bool,
    /// The kind alone, "S1" or "S2".
    pub kind: &'static str,
    /// The rooms in it, when the title doesn't say them: a default title shared by several systems of one kind.
    pub hint: String,
}

impl AppState {
    /// The label of every system, in the order of `households`.
    pub fn system_labels(&self) -> Vec<SystemLabel> {
        let mut seen: HashMap<System, usize> = HashMap::new();
        let totals: HashMap<System, usize> = self.households.iter().fold(HashMap::new(), |mut m, h| {
            *m.entry(h.system).or_insert(0) += 1;
            m
        });
        self.households
            .iter()
            .map(|h| {
                let n = seen.entry(h.system).or_insert(0);
                *n += 1;
                let named = self.config.system_names.get(&h.id).map(|s| clean_system_name(s)).filter(|s| !s.is_empty());
                let hint = if named.is_none() && totals[&h.system] > 1 { h.rooms.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", ") } else { String::new() };
                let custom = named.is_some();
                let title = named.unwrap_or_else(|| {
                    if *n > 1 {
                        crate::t!("{system} system {n}", system = h.system.label(), n = *n).to_string()
                    } else {
                        crate::t!("{system} system", system = h.system.label()).to_string()
                    }
                });
                SystemLabel { title, custom, kind: h.system.label(), hint }
            })
            .collect()
    }

    /// The label of one system by household id.
    pub fn system_label_of(&self, household: &str) -> Option<SystemLabel> {
        let i = self.households.iter().position(|h| h.id == household)?;
        self.system_labels().into_iter().nth(i)
    }

    /// The title of one system by household id ("S2 system" when it has no name and no sibling of its kind).
    pub fn system_title(&self, household: &str) -> String {
        self.system_label_of(household).map(|l| l.title).unwrap_or_default()
    }

    pub fn household(&self) -> Option<&Household> {
        self.households.get(self.active)
    }
    pub fn find_group(&self, gid: &str) -> Option<(&Household, &Group)> {
        self.households.iter().chain(self.local.as_ref()).chain(self.cast.as_ref()).find_map(|h| h.groups.iter().find(|g| g.id == gid).map(|g| (h, g)))
    }
    pub fn group_mut(&mut self, gid: &str) -> Option<&mut Group> {
        self.households.iter_mut().chain(self.local.as_mut()).chain(self.cast.as_mut()).find_map(|h| h.groups.iter_mut().find(|g| g.id == gid))
    }
    pub fn find_room(&self, uuid: &str) -> Option<(&Household, &Room)> {
        self.households.iter().chain(self.local.as_ref()).chain(self.cast.as_ref()).find_map(|h| h.room(uuid).map(|r| (h, r)))
    }
    pub fn room_mut(&mut self, uuid: &str) -> Option<&mut Room> {
        self.households.iter_mut().chain(self.local.as_mut()).chain(self.cast.as_mut()).find_map(|h| h.room_mut(uuid))
    }
    /// The group in another system that follows this one, or the one it follows.
    pub fn linked_with(&self, gid: &str) -> Option<&str> {
        self.links.iter().find_map(|(l, f)| {
            if l == gid {
                Some(f.as_str())
            } else if f == gid {
                Some(l.as_str())
            } else {
                None
            }
        })
    }
    pub fn coordinator_ip(&self, gid: &str) -> Option<String> {
        let (h, g) = self.find_group(gid)?;
        h.room(&g.coordinator).map(|r| r.ip.clone()).filter(|ip| !ip.is_empty())
    }
    pub fn room_ip(&self, uuid: &str) -> Option<String> {
        self.find_room(uuid).map(|(_, r)| r.ip.clone())
    }
    /// Any speaker of the active system, for library and alarm calls.
    /// Every room's address in the active system, the first room's first.
    pub fn room_ips(&self) -> Vec<String> {
        self.household().map(|h| h.rooms.iter().map(|r| r.ip.clone()).filter(|ip| !ip.is_empty()).collect()).unwrap_or_default()
    }
    /// What the shown system offers (its own list once known, else the one list from before).
    pub fn active_catalogue(&self) -> &[crate::sources::smapi::MusicService] {
        self.household().map(|h| self.catalogue_of(&h.id)).unwrap_or(&self.music_services)
    }
    /// What one system offers (the list from before while it hasn't been asked).
    pub fn catalogue_of(&self, household: &str) -> &[crate::sources::smapi::MusicService] {
        self.catalogues.get(household).map(|v| v.as_slice()).unwrap_or(&self.music_services)
    }
    /// Whether the system a song would play on can use a service.
    pub fn service_state(&self, sid: u32) -> crate::sources::ServiceState {
        match self.target_household() {
            Some(h) => crate::sources::service_state(&self.config, self.catalogue_of(&h.id), &h.id, sid),
            None => crate::sources::ServiceState::Here,
        }
    }
    /// The system the selected room is in, else the shown one: where a song from Search or Browse would play.
    pub fn target_household(&self) -> Option<&Household> {
        self.selected_group.as_ref().and_then(|g| self.find_group(g)).map(|(h, _)| h).or_else(|| self.household())
    }
    /// Is the computer's own room the one picked to play on?
    pub fn local_target(&self) -> bool {
        self.local.is_some() && self.selected_group.as_deref().is_some_and(crate::local_play::is_local)
    }
    /// Is the place picked to play This computer or a Cast device? Both play only what
    /// `sources::local_address` accepts, so lists can leave out the rest (see `playable_only`).
    pub fn limited_target(&self) -> bool {
        self.local_target() || self.cast.is_some() && self.selected_group.as_deref().is_some_and(crate::cast_play::is_cast)
    }
    /// Should lists and searches show only what can play on the picked place? Yes on This computer
    /// or a Cast device unless *Show everything* is on; never with a Sonos room picked.
    pub fn playable_only(&self) -> bool {
        self.limited_target() && !self.config.show_everything
    }
    /// The places to play that are not part of any speaker system, in the order the sidebar lists
    /// them below the systems. Add a new kind of place (another `PlaceKind`) by pushing it here.
    pub fn places(&self) -> Vec<Place> {
        let mut out = vec![];
        if let Some(h) = &self.local {
            for g in &h.groups {
                let line = if g.now.is_empty() {
                    crate::t!("This computer's speakers").to_string()
                } else if g.now.artist.is_empty() {
                    g.now.title.clone()
                } else {
                    format!("{} · {}", g.now.title, g.now.artist)
                };
                out.push(Place { kind: PlaceKind::Computer, group_id: g.id.clone(), name: h.group_name(g), line, playing: g.now.transport == Transport::Playing });
            }
        }
        if let Some(h) = &self.cast {
            for g in &h.groups {
                let line = if g.now.is_empty() {
                    h.room(&g.coordinator).map(|r| r.model.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| crate::t!("Cast device").to_string())
                } else if g.now.artist.is_empty() {
                    g.now.title.clone()
                } else {
                    format!("{} · {}", g.now.title, g.now.artist)
                };
                out.push(Place { kind: PlaceKind::Cast, group_id: g.id.clone(), name: h.group_name(g), line, playing: g.now.transport == Transport::Playing });
            }
        }
        out
    }
    /// Is a Cast device the one picked to play on?
    pub fn cast_target(&self) -> bool {
        self.cast.is_some() && self.selected_group.as_deref().is_some_and(crate::cast_play::is_cast)
    }
    /// Is the selected room one of the places (not a room of a speaker system)?
    pub fn selected_place(&self) -> Option<Place> {
        let sel = self.selected_group.as_deref()?;
        self.places().into_iter().find(|p| p.group_id == sel)
    }
    pub fn any_ip(&self) -> Option<String> {
        self.household().and_then(|h| h.rooms.first()).map(|r| r.ip.clone())
    }
    /// The minute of the day (0 to 1439) by the speakers' clock, which is the home's local time;
    /// the demo system uses this computer's clock (UTC). `None` until the clock has been read.
    pub fn local_minute(&self) -> Option<u32> {
        if self.phase == Phase::Demo {
            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            return Some((secs % 86_400 / 60) as u32);
        }
        let (at, secs) = self.clock?;
        Some(((secs as u64 + at.elapsed().as_secs()) % 86_400 / 60) as u32)
    }

    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        let text = text.into();
        // The same note again (a double click) replaces the one showing instead of stacking up.
        self.toasts.retain(|t| t.text != text);
        self.toasts.push(Toast { text, at: Instant::now(), error });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }
    pub fn ensure_selection(&mut self) {
        // A place (This computer) stays picked whichever system is shown, even with none found.
        if self.selected_place().is_some() {
            return;
        }
        let Some(h) = self.households.get(self.active) else {
            self.selected_group = None;
            return;
        };
        let valid = self.selected_group.as_ref().is_some_and(|s| h.groups.iter().any(|g| &g.id == s));
        if !valid {
            let pick = h.groups.iter().find(|g| g.now.transport == Transport::Playing).or(h.groups.first());
            self.selected_group = pick.map(|g| g.id.clone());
        }
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    fn room(uuid: &str, name: &str, model: &str) -> Room {
        Room {
            uuid: uuid.into(),
            name: name.into(),
            ip: format!("10.0.0.{}", uuid.len()),
            model: model.into(),
            version: String::new(),
            volume: 20,
            muted: false,
            settings: None,
            online: None,
            last_seen: None,
            problem: String::new(),
        }
    }

    fn home() -> Household {
        Household {
            id: "H1".into(),
            system: System::S2,
            rooms: vec![room("A", "Kitchen", "Port"), room("BB", "Lounge", "Beam"), room("CCC", "Study", "One")],
            groups: vec![
                Group { id: "A".into(), coordinator: "A".into(), members: vec!["A".into(), "BB".into()], ..Default::default() },
                Group { id: "CCC".into(), coordinator: "CCC".into(), members: vec!["CCC".into()], ..Default::default() },
            ],
        }
    }

    #[test]
    fn a_speaker_with_no_household_is_not_set_up() {
        let mut h = home();
        assert!(h.is_set_up());
        h.id = String::new();
        assert!(!h.is_set_up());
        h.id = format!("{UNSET_PREFIX}10.0.0.5");
        assert!(!h.is_set_up());
    }

    #[test]
    fn play_modes_round_trip() {
        for shuffle in [false, true] {
            for repeat in [Repeat::Off, Repeat::All, Repeat::One] {
                assert_eq!(parse_play_mode(play_mode(shuffle, repeat)), (shuffle, repeat));
            }
        }
        assert_eq!(parse_play_mode("SOMETHING_NEW"), (false, Repeat::Off));
        assert_eq!(play_mode(true, Repeat::All), "SHUFFLE");
    }

    #[test]
    fn repeat_cycles_off_all_one() {
        assert_eq!(Repeat::Off.next(), Repeat::All);
        assert_eq!(Repeat::All.next(), Repeat::One);
        assert_eq!(Repeat::One.next(), Repeat::Off);
    }

    #[test]
    fn alarm_days_read_naturally() {
        crate::test_support::isolate();
        assert_eq!(recurrence_label("DAILY"), "Every day");
        assert_eq!(recurrence_label("WEEKDAYS"), "Weekdays");
        assert_eq!(recurrence_label("ON_135"), "Mon, Wed, Fri");
        assert_eq!(recurrence_label("ON_06"), "Sun, Sat");
        assert_eq!(recurrence_label("ODD"), "ODD");
    }

    #[test]
    fn kinds_of_items() {
        crate::test_support::isolate();
        let it = |class: &str| Item { class: class.into(), ..Default::default() };
        assert_eq!(item_type(&it("object.container.person.musicArtist")), "Artists");
        assert_eq!(item_type(&it("object.container.album.musicAlbum")), "Albums");
        assert_eq!(item_type(&it("object.item.audioItem.musicTrack")), "Songs");
        assert_eq!(item_type(&it("object.container.playlistContainer")), "Playlists");
        assert_eq!(item_type(&it("object.item.audioItem.audioBroadcast")), "Stations");
        let show = Item { source: "podcasts".into(), is_container: true, ..Default::default() };
        assert_eq!(item_type(&show), "Podcasts");
        let episode = Item { source: "podcasts".into(), ..Default::default() };
        assert_eq!(item_type(&episode), "Episodes");
        assert_eq!(kind_label("object.item.audioItem.musicTrack"), "Song");
        assert_eq!(kind_label("object.container"), "Folder");
        assert!(ITEM_TYPES.contains(&"Other"));
    }

    #[test]
    fn streams_and_favorites() {
        let radio = Item { uri: "x-sonosapi-stream:s123?sid=254".into(), ..Default::default() };
        assert!(radio.is_stream());
        let song = Item { uri: "x-file-cifs://nas/music/a.flac".into(), class: "object.item.audioItem.musicTrack".into(), ..Default::default() };
        assert!(!song.is_stream());
        assert!(song.can_favorite());
        let queue = Item { uri: "x-rincon-queue:RINCON_1#0".into(), ..Default::default() };
        assert!(!queue.can_favorite());
        let fav = Item { id: "FV:2/7".into(), uri: "x-sonosapi-radio:x".into(), ..Default::default() };
        assert!(fav.is_favorite());
        assert!(!fav.can_favorite(), "already a favorite");
        let local_album = Item { id: "LOCAL:ALBUM/x".into(), is_container: true, ..Default::default() };
        assert!(local_album.can_keep_in_app());
        assert!(local_album.can_be_favorite());
        assert!(local_album.browsable());
    }

    #[test]
    fn subtitles() {
        crate::test_support::isolate();
        let a = Item { artist: "Nova".into(), album: "Moon".into(), title: "Song".into(), ..Default::default() };
        assert_eq!(a.subtitle(), "Nova · Moon");
        let b = Item { description: "Radio · Jazz".into(), ..Default::default() };
        assert_eq!(b.subtitle(), "Radio · Jazz");
        let c = Item { class: "object.container.album.musicAlbum".into(), ..Default::default() };
        assert_eq!(c.subtitle(), "Album");
    }

    #[test]
    fn live_position_runs_while_playing_and_stops_at_the_end() {
        let mut n = NowPlaying {
            title: "x".into(),
            position: 10.0,
            duration: 200.0,
            transport: Transport::Paused,
            stamp: Some(Instant::now() - std::time::Duration::from_secs(5)),
            ..Default::default()
        };
        assert_eq!(n.live_position(), 10.0);
        n.transport = Transport::Playing;
        assert!(n.live_position() >= 14.9);
        n.duration = 12.0;
        assert_eq!(n.live_position(), 12.0);
        assert!(!n.is_empty());
        assert!(NowPlaying::default().is_empty());
    }

    #[test]
    fn what_is_playing_as_a_favorite() {
        let stream = NowPlaying { title: "Live".into(), source: "Jazz FM".into(), is_stream: true, media_uri: "x-sonosapi-stream:s1?sid=254".into(), ..Default::default() };
        let item = stream.as_item().expect("a station can be saved");
        assert_eq!(item.title, "Jazz FM");
        assert!(item.class.contains("audioBroadcast"));
        let line_in = NowPlaying { title: "Line-In".into(), is_stream: true, media_uri: "x-rincon-stream:RINCON_1".into(), ..Default::default() };
        assert!(line_in.as_item().is_none());
        let track = NowPlaying { title: "Song".into(), artist: "A".into(), uri: "x-file-cifs://nas/a.mp3".into(), duration: 100.0, ..Default::default() };
        assert_eq!(track.as_item().map(|i| i.title), Some("Song".to_string()));
        assert!(NowPlaying::default().as_item().is_none());
    }

    #[test]
    fn group_names() {
        crate::test_support::isolate();
        let h = home();
        assert_eq!(h.group_name(&h.groups[0]), "Kitchen + 1");
        assert_eq!(h.group_name(&h.groups[1]), "Study");
        let ghost = Group { members: vec!["nobody".into()], ..Default::default() };
        assert_eq!(h.group_name(&ghost), "Unknown room");
    }

    #[test]
    fn inputs_guessed_from_model() {
        let h = home();
        assert!(h.room("A").unwrap().has_line_in());
        assert!(h.room("BB").unwrap().has_tv());
        assert!(!h.room("CCC").unwrap().has_tv());
    }

    #[test]
    fn app_state_lookups() {
        let mut s = AppState { households: vec![home()], ..Default::default() };
        assert_eq!(s.find_group("A").map(|(_, g)| g.members.len()), Some(2));
        assert_eq!(s.find_room("BB").map(|(_, r)| r.name.clone()), Some("Lounge".into()));
        assert_eq!(s.coordinator_ip("A"), Some("10.0.0.1".into()));
        assert_eq!(s.room_ip("CCC"), Some("10.0.0.3".into()));
        assert!(s.any_ip().is_some());
        s.links.push(("A".into(), "Z".into()));
        assert_eq!(s.linked_with("A"), Some("Z"));
        assert_eq!(s.linked_with("Z"), Some("A"));
        assert_eq!(s.linked_with("CCC"), None);
    }

    #[test]
    fn cast_devices_are_places_and_stay_picked_whichever_system_is_shown() {
        let mut s = AppState::default();
        s.config.cast_play = true;
        s.cast_available = true;
        s.phase = Phase::Demo;
        crate::cast_play::refresh(&mut s);
        let places = s.places();
        assert_eq!(places.len(), 3);
        assert!(places.iter().all(|p| p.kind == PlaceKind::Cast && crate::cast_play::is_cast(&p.group_id)));
        assert_eq!(places[1].line, "Google Nest Mini");
        assert!(!s.cast_target());
        s.selected_group = Some(places[1].group_id.clone());
        assert!(s.cast_target() && !s.local_target());
        assert_eq!(s.selected_place().map(|p| p.kind), Some(PlaceKind::Cast));
        s.ensure_selection();
        assert_eq!(s.selected_group.as_deref(), Some(places[1].group_id.as_str()), "kept with no system shown");
    }

    #[test]
    fn a_place_stays_picked_whichever_system_is_shown() {
        let mut other = home();
        other.id = "HH2".into();
        let mut s = AppState { households: vec![home(), other], local: Some(crate::local_play::household()), ..Default::default() };
        assert_eq!(s.places().len(), 1);
        assert!(s.selected_place().is_none());
        s.selected_group = Some(crate::local_play::GROUP_ID.into());
        assert!(s.local_target());
        assert_eq!(s.selected_place().map(|p| p.kind), Some(PlaceKind::Computer));
        for active in [0, 1] {
            s.active = active;
            s.ensure_selection();
            assert!(s.selected_place().is_some(), "system {active} must not drop the place");
        }
        // Lists leave out what the picked place can't play, unless told to show everything.
        assert!(s.limited_target() && s.playable_only());
        s.config.show_everything = true;
        assert!(s.limited_target() && !s.playable_only());
        s.config.show_everything = false;
        // Switching the experiment off puts a room back.
        s.local = None;
        s.ensure_selection();
        assert!(s.selected_place().is_none());
        assert_eq!(s.selected_group.as_deref(), Some("A"));
        // With no system found the place is still usable.
        let mut alone = AppState { local: Some(crate::local_play::household()), selected_group: Some(crate::local_play::GROUP_ID.into()), ..Default::default() };
        alone.ensure_selection();
        assert!(alone.local_target());
    }

    #[test]
    fn selection_prefers_a_playing_group() {
        let mut h = home();
        h.groups[1].now.transport = Transport::Playing;
        let mut s = AppState { households: vec![h], ..Default::default() };
        s.ensure_selection();
        assert_eq!(s.selected_group.as_deref(), Some("CCC"));
        s.selected_group = Some("gone".into());
        s.ensure_selection();
        assert_eq!(s.selected_group.as_deref(), Some("CCC"));
        let mut empty = AppState::default();
        empty.ensure_selection();
        assert!(empty.selected_group.is_none());
    }

    #[test]
    fn the_same_toast_twice_shows_once() {
        let mut s = AppState::default();
        s.toast("same", true);
        s.toast("other", false);
        s.toast("same", true);
        assert_eq!(s.toasts.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["other", "same"]);
    }

    #[test]
    fn toasts_keep_the_latest_four() {
        let mut s = AppState::default();
        for i in 0..6 {
            s.toast(format!("note {i}"), false);
        }
        assert_eq!(s.toasts.len(), 4);
        assert_eq!(s.toasts.last().map(|t| t.text.as_str()), Some("note 5"));
    }
}

#[cfg(test)]
mod sound_tests {
    use super::*;

    #[test]
    fn every_home_theatre_setting_has_a_name_a_range_and_survives_set_and_get() {
        let mut keys = std::collections::HashSet::new();
        for k in SoundKind::ALL {
            assert!(keys.insert(k.key()), "names are unique: {}", k.key());
            let (lo, hi) = k.range();
            assert!(lo < hi);
            assert_eq!(k.eq_type().is_none(), k == SoundKind::Trueplay, "only the room tuning has its own action");
            assert_eq!(k.is_toggle(), (lo, hi) == (0, 1));
            assert!(!k.needs().is_empty());
            let mut s = RoomSettings::default();
            assert_eq!(s.get(k), None, "nothing until the room says it has it");
            s.set(k, hi + 100);
            assert_eq!(s.get(k), Some(hi), "{k:?} is kept inside its range");
            s.set(k, lo - 100);
            assert_eq!(s.get(k), Some(lo));
            assert!(s.has_home_theatre());
        }
        assert!(!RoomSettings::default().has_home_theatre());
    }

    #[test]
    fn models_with_tv_audio_and_a_height_channel() {
        assert!(model_is_soundbar("Beam") && model_is_soundbar("Arc") && model_is_soundbar("Playbar") && model_is_soundbar("Playbase"));
        assert!(!model_is_soundbar("Play:3") && !model_is_soundbar("One SL"));
        assert!(model_has_height("Arc") && model_has_height("Arc Ultra") && !model_has_height("Beam"));
    }

    fn home(id: &str, system: System, rooms: &[&str]) -> Household {
        Household {
            id: id.into(),
            system,
            rooms: rooms
                .iter()
                .map(|n| Room {
                    uuid: format!("RINCON_{n}"),
                    name: n.to_string(),
                    ip: String::new(),
                    model: "One".into(),
                    version: String::new(),
                    volume: 0,
                    muted: false,
                    settings: None,
                    online: None,
                    last_seen: None,
                    problem: String::new(),
                })
                .collect(),
            groups: vec![],
        }
    }

    #[test]
    fn system_names_default_hint_and_custom() {
        let mut s =
            AppState { households: vec![home("a", System::S2, &["Den"]), home("b", System::S2, &["Office"]), home("c", System::S1, &["Kitchen", "Hall"])], ..Default::default() };
        let l = s.system_labels();
        assert_eq!(l[0].title, "S2 system");
        assert_eq!(l[1].title, "S2 system 2", "today's numbering stays");
        assert_eq!(l[2].title, "S1 system");
        assert_eq!((l[0].hint.as_str(), l[1].hint.as_str(), l[2].hint.as_str()), ("Den", "Office", ""), "only systems sharing a kind get the rooms as a hint");
        assert_eq!(l[0].short(), "S2");

        s.config.system_names.insert("b".into(), "  Garage   studio ".into());
        let l = s.system_labels();
        assert_eq!((l[1].title.as_str(), l[1].custom, l[1].hint.as_str()), ("Garage studio", true, ""));
        assert_eq!(l[1].short(), "Garage studio");
        assert_eq!(l[0].title, "S2 system", "the other keeps its label");
        assert_eq!(s.system_title("b"), "Garage studio");
        assert_eq!(s.system_title("gone"), "");

        s.config.system_names.insert("a".into(), "   ".into());
        assert!(!s.system_labels()[0].custom, "a blank name is no name");
        assert_eq!(clean_system_name(&"x".repeat(100)).chars().count(), SYSTEM_NAME_MAX);
    }
}
