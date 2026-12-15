//! Playing on this computer itself (experimental, off until switched on in Settings).
//!
//! While the switch is on, a room called *This computer* appears beside the Sonos rooms. It takes
//! the same Play actions for what is just a web address: internet radio, podcast episodes,
//! Internet Archive files and the songs in this computer's own library. Streaming services and
//! Sonos Radio stay on the speakers (`sources::local_address` says why, in words).
//!
//! The core knows nothing about sound cards. The program that embeds it supplies an [`Output`]
//! (the desktop program's is in `src/local_audio.rs`) and installs it with
//! `Backend::set_local_output`; without one the room never appears. Everything else lives here, so
//! the window, `--headless` and the assistant link behave the same, and the demo system can play
//! through it too.
//!
//! The room is kept in `AppState::local`, outside `households`, so nothing that talks to speakers
//! (polling, events, grouping, backups, saved systems) ever sees it. Roomtone's volume limits and
//! quiet hours are about Sonos rooms and don't apply: the volume here is the computer's own player
//! volume.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::backend::{Backend, Cmd, Waker};
use crate::model::*;
use crate::net::speaker::PlayHow;

/// The id of the one-room system, of its room and of its group.
pub const HOUSEHOLD_ID: &str = "local";
pub const ROOM_ID: &str = "local:computer";
pub const GROUP_ID: &str = "local:computer";

/// The note shown for what only a speaker can play, when there is nothing more specific to say.
pub const SPEAKERS_ONLY: &str = n_!("Plays on Sonos speakers only");

/// Is this the id of the computer's own room (or group)?
pub fn is_local(id: &str) -> bool {
    id == GROUP_ID || id == ROOM_ID
}

/// Is playing on this computer available to this person? Roomtone Pro is meant to gate it.
///
/// The desktop program has no Pro purchase or licence check yet (Pro is described only for the
/// phone apps, where the store sells it), so this says yes. It is the one place to change when
/// the desktop gains one: everything that offers or accepts local play asks here.
pub fn pro_unlocked() -> bool {
    true
}

/// Should the *This computer* room be offered right now?
pub fn enabled(s: &AppState) -> bool {
    s.config.local_play && pro_unlocked()
}

/// What an output says about the sound it is making. The core asks about twice a second while
/// something plays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// Seconds since the current thing started, not counting pauses.
    pub position: f32,
    /// The thing played to its end (a song, an episode) or the station hung up.
    pub ended: bool,
    /// The thing broke off with this problem, in words a person can read.
    pub failed: Option<String>,
    /// The song a radio station says it is playing now (ICY metadata), e.g. "Artist - Title".
    pub stream_title: Option<String>,
}

/// Something that can make sound on this computer. Supplied by the program that embeds the core.
pub trait Output: Send + Sync {
    /// Start playing this web address from its beginning, replacing anything playing. Blocks
    /// until sound is on its way or it failed; the error is in plain words. `percent` is the
    /// player volume, 0 to 100.
    fn open(&self, url: &str, percent: u8) -> Result<(), String>;
    fn pause(&self);
    fn resume(&self);
    fn stop(&self);
    fn set_volume(&self, percent: u8);
    fn status(&self) -> Status;
}

/// What the computer is playing, and the list it works through (kept in memory only).
#[derive(Clone, Debug, Default)]
pub struct Playing {
    pub queue: Vec<Item>,
    /// The place in `queue` of what is playing or was last played.
    pub index: usize,
    /// Counts starts, so a start that was overtaken (a second click while a station was still
    /// connecting) doesn't play over the newer one.
    pub generation: u64,
    /// Where the address being played came from, so *Play* can start a paused station afresh.
    pub url: String,
}

/// The room, as a system of its own. The name follows the language.
pub fn household() -> Household {
    let name = t!("This computer").to_string();
    Household {
        id: HOUSEHOLD_ID.into(),
        system: System::S2,
        rooms: vec![Room {
            uuid: ROOM_ID.into(),
            name,
            ip: String::new(),
            model: String::new(),
            version: String::new(),
            volume: 50,
            muted: false,
            settings: None,
            online: Some(true),
            last_seen: None,
            problem: String::new(),
        }],
        groups: vec![Group { id: GROUP_ID.into(), coordinator: ROOM_ID.into(), members: vec![ROOM_ID.into()], volume: 50, ..Default::default() }],
    }
}

/// Show or hide the room to match the switch and whether there is an output to play through.
pub fn refresh(s: &mut AppState, available: bool) {
    let want = available && enabled(s);
    match (want, s.local.is_some()) {
        (true, false) => s.local = Some(household()),
        (true, true) => {
            let name = t!("This computer").to_string();
            if let Some(r) = s.local.as_mut().and_then(|h| h.rooms.first_mut()) {
                if r.name != name {
                    r.name = name;
                }
            }
        }
        (false, true) => {
            s.local = None;
            s.local_play = Playing::default();
            if s.selected_group.as_deref().is_some_and(is_local) {
                s.selected_group = None;
                s.ensure_selection();
            }
        }
        (false, false) => {}
    }
}

/// Switch playing on this computer on or off (the caller saves the settings).
pub fn set_switch(b: &Backend, on: bool) {
    let out = output(b);
    {
        let mut s = b.lock();
        s.config.local_play = on && pro_unlocked();
        refresh(&mut s, out.is_some());
    }
    if !on {
        if let Some(out) = out {
            out.stop();
        }
    }
}

/// The web addresses to try for `url`, in order. A plain `http://` stream is tried as `https://`
/// first, because many stations serve both and the encrypted one can't be tampered with on the
/// way; if that fails the original is tried once. Addresses on the home network (a song served
/// from a computer's library) are never upgraded: they have no certificate to check.
pub fn candidate_urls(url: &str) -> Vec<String> {
    let Some(rest) = url.strip_prefix("http://") else { return vec![url.to_string()] };
    if is_private_host(host_of(rest)) {
        return vec![url.to_string()];
    }
    vec![format!("https://{rest}"), url.to_string()]
}

/// The host in what follows `scheme://` (without user, port or path).
fn host_of(rest: &str) -> &str {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or("");
    if let Some(v6) = authority.strip_prefix('[') {
        return v6.split(']').next().unwrap_or("");
    }
    authority.split(':').next().unwrap_or("")
}

/// Is this host on a private network or this computer: a home-network address, `localhost`, a
/// `.local` name, or a bare name with no dots?
pub fn is_private_host(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_lowercase();
    if h.is_empty() || h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local") || h.ends_with(".lan") || h.ends_with(".home.arpa") || h.ends_with(".internal") {
        return true;
    }
    if let Ok(ip) = h.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.is_unspecified(),
            std::net::IpAddr::V6(v6) => {
                let first = v6.segments()[0];
                v6.is_loopback() || v6.is_unspecified() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
            }
        };
    }
    !h.contains('.')
}

/// Does this command name the computer's room?
pub fn targets_local(cmd: &Cmd) -> bool {
    match cmd {
        Cmd::Play(g)
        | Cmd::Pause(g)
        | Cmd::Next(g)
        | Cmd::Previous(g)
        | Cmd::Seek(g, _)
        | Cmd::SetPlayMode(g, ..)
        | Cmd::SetCrossfade(g, _)
        | Cmd::GroupVolume(g, _)
        | Cmd::GroupMute(g, _)
        | Cmd::RoomVolume(g, _)
        | Cmd::RoomMute(g, _)
        | Cmd::PlayItem(g, ..)
        | Cmd::PlayItems(g, ..)
        | Cmd::PlayFiles(g, _)
        | Cmd::LoadQueue(g)
        | Cmd::PlayQueueIndex(g, _)
        | Cmd::RemoveFromQueue(g, _)
        | Cmd::RemoveRangeFromQueue(g, ..)
        | Cmd::MoveInQueue(g, ..)
        | Cmd::ClearQueue(g)
        | Cmd::SaveQueue(g, _)
        | Cmd::SleepTimer(g, _)
        | Cmd::SnoozeAlarm(g, _)
        | Cmd::StartTimer(g, ..)
        | Cmd::LineIn(g, _)
        | Cmd::Tv(g, _)
        | Cmd::SetGroupMembers(g, _)
        | Cmd::LoadRoomSettings(g)
        | Cmd::Identify(g) => is_local(g),
        Cmd::MovePlayback(from, to) | Cmd::LinkGroups(from, to) => is_local(from) || is_local(to),
        Cmd::GroupRooms(rooms) => rooms.iter().any(|r| is_local(r)),
        _ => false,
    }
}

/// Should the worker give this command to [`run`] straight away? Not the ones that first have to
/// be turned into a list of songs (a folder, an album, an artist, a dropped file): the usual code
/// does that and hands the list back as `PlayItems`.
pub fn wants(cmd: &Cmd) -> bool {
    targets_local(cmd)
        && match cmd {
            Cmd::PlayFiles(..) => false,
            Cmd::PlayItem(_, item, _) => !(item.is_container && (crate::sources::is_source_id(&item.id))),
            _ => true,
        }
}

fn output(b: &Backend) -> Option<Arc<dyn Output>> {
    b.local_out.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The volume to hand the output: 0 while muted.
fn effective_volume(s: &AppState) -> u8 {
    match s.local.as_ref().and_then(|h| h.groups.first()) {
        Some(g) if !g.muted => g.volume,
        _ => 0,
    }
}

/// Carry out a command for the computer's room.
pub fn run(b: &Backend, ctx: &Waker, cmd: Cmd) -> Result<(), String> {
    let Some(out) = output(b) else { return Err(t!("This computer can't play sound right now.").to_string()) };
    if b.lock().local.is_none() {
        return Err(t!("Playing on this computer is switched off. Turn it on in Settings.").to_string());
    }
    match cmd {
        Cmd::Play(_) => play(b, ctx, &out),
        Cmd::Pause(_) => {
            pause(b, &out);
            Ok(())
        }
        Cmd::GroupVolume(_, v) | Cmd::RoomVolume(_, v) => {
            {
                let mut s = b.lock();
                if let Some(h) = s.local.as_mut() {
                    for r in h.rooms.iter_mut() {
                        r.volume = v;
                    }
                    for g in h.groups.iter_mut() {
                        g.volume = v;
                    }
                }
            }
            let v = effective_volume(&b.lock());
            out.set_volume(v);
            Ok(())
        }
        Cmd::GroupMute(_, m) | Cmd::RoomMute(_, m) => {
            {
                let mut s = b.lock();
                if let Some(h) = s.local.as_mut() {
                    for r in h.rooms.iter_mut() {
                        r.muted = m;
                    }
                    for g in h.groups.iter_mut() {
                        g.muted = m;
                    }
                }
            }
            let v = effective_volume(&b.lock());
            out.set_volume(v);
            Ok(())
        }
        Cmd::PlayItem(_, item, how) => queue_up(b, ctx, &out, vec![item], how),
        Cmd::PlayItems(_, items, how, _) => queue_up(b, ctx, &out, items, how),
        Cmd::PlayQueueIndex(_, i) => {
            if i >= b.lock().local_play.queue.len() {
                return Err(t!("That song isn't in the list any more.").to_string());
            }
            start(b, ctx, &out, i);
            Ok(())
        }
        Cmd::Next(_) => step(b, ctx, &out, 1),
        Cmd::Previous(_) => step(b, ctx, &out, -1),
        Cmd::RemoveFromQueue(_, i) => remove(b, &out, i, 1),
        Cmd::RemoveRangeFromQueue(_, i, n) => remove(b, &out, i, n),
        Cmd::ClearQueue(_) => {
            out.stop();
            let mut s = b.lock();
            s.local_play = Playing { generation: s.local_play.generation + 1, ..Default::default() };
            if let Some(g) = s.group_mut(GROUP_ID) {
                g.now = NowPlaying::default();
                g.queue = Some(vec![]);
            }
            Ok(())
        }
        Cmd::LoadQueue(_) => {
            let mut s = b.lock();
            let q = s.local_play.queue.clone();
            if let Some(g) = s.group_mut(GROUP_ID) {
                g.queue = Some(q);
            }
            Ok(())
        }
        Cmd::Seek(..) => Err(t!("This computer can't skip around inside a song or episode yet.").to_string()),
        Cmd::SetPlayMode(..) | Cmd::SetCrossfade(..) => {
            // The buttons reacted at once; put them back.
            if let Some(g) = b.lock().group_mut(GROUP_ID) {
                g.shuffle = false;
                g.repeat = Repeat::Off;
                g.crossfade = false;
            }
            Err(t!("This computer plays one thing after another, in order. Shuffle and repeat are for Sonos rooms.").to_string())
        }
        Cmd::MovePlayback(..) | Cmd::LinkGroups(..) => Err(t!("Music can't be moved to or from this computer yet.").to_string()),
        Cmd::SleepTimer(..) => Err(t!("There is no sleep timer for this computer yet.").to_string()),
        _ => Err(t!("This computer can't do that. It plays radio, podcasts, Internet Archive and the songs in your library.").to_string()),
    }
}

fn play(b: &Backend, ctx: &Waker, out: &Arc<dyn Output>) -> Result<(), String> {
    let (transport, is_stream, queue_len, index) = {
        let s = b.lock();
        let g = s.local.as_ref().and_then(|h| h.groups.first());
        (g.map(|g| g.now.transport).unwrap_or_default(), g.is_some_and(|g| g.now.is_stream), s.local_play.queue.len(), s.local_play.index)
    };
    match transport {
        Transport::Playing => Ok(()),
        // A station that was paused has moved on without us: join it live, from its start.
        Transport::Paused if is_stream => {
            start(b, ctx, out, index);
            Ok(())
        }
        Transport::Paused => {
            out.resume();
            let mut s = b.lock();
            if let Some(g) = s.group_mut(GROUP_ID) {
                g.now.stamp = Some(Instant::now());
                g.now.transport = Transport::Playing;
            }
            Ok(())
        }
        _ if index < queue_len => {
            start(b, ctx, out, index);
            Ok(())
        }
        _ => Err(t!("Pick something to play on this computer first.").to_string()),
    }
}

fn pause(b: &Backend, out: &Arc<dyn Output>) {
    let is_stream = {
        let mut s = b.lock();
        let Some(g) = s.group_mut(GROUP_ID) else { return };
        if g.now.transport != Transport::Playing {
            return;
        }
        g.now.position = g.now.live_position();
        g.now.stamp = Some(Instant::now());
        g.now.transport = Transport::Paused;
        g.now.is_stream
    };
    // A live station can't be held: stop listening, and join it again on Play.
    if is_stream {
        out.stop();
    } else {
        out.pause();
    }
}

fn queue_up(b: &Backend, ctx: &Waker, out: &Arc<dyn Output>, items: Vec<Item>, how: PlayHow) -> Result<(), String> {
    // Say so, in words, when nothing here can play on this computer.
    let mut playable = vec![];
    let mut first_reason = None;
    let mut skipped = 0;
    for it in items {
        match crate::sources::local_address(&it) {
            Ok(_) => playable.push(it),
            Err(e) => {
                skipped += 1;
                first_reason.get_or_insert(e);
            }
        }
    }
    if playable.is_empty() {
        return Err(first_reason.unwrap_or_else(|| t!("Nothing to play.").to_string()));
    }
    if skipped > 0 {
        b.lock().toast(t!("{n} of these can only play on Sonos speakers and were left out.", n = skipped), false);
    }
    let start_at = {
        let mut s = b.lock();
        let idle = s.local.as_ref().and_then(|h| h.groups.first()).is_none_or(|g| g.now.transport == Transport::Stopped);
        match how {
            PlayHow::Now | PlayHow::Replace => {
                s.local_play.queue = playable;
                Some(0)
            }
            PlayHow::Next => {
                let at = (s.local_play.index + 1).min(s.local_play.queue.len());
                for (n, it) in playable.into_iter().enumerate() {
                    s.local_play.queue.insert(at + n, it);
                }
                idle.then_some(at)
            }
            PlayHow::End => {
                let at = s.local_play.queue.len();
                s.local_play.queue.extend(playable);
                idle.then_some(at)
            }
        }
    };
    match start_at {
        Some(i) => start(b, ctx, out, i),
        None => {
            let mut s = b.lock();
            let q = s.local_play.queue.clone();
            if let Some(g) = s.group_mut(GROUP_ID) {
                g.queue = Some(q);
            }
        }
    }
    Ok(())
}

fn step(b: &Backend, ctx: &Waker, out: &Arc<dyn Output>, by: i32) -> Result<(), String> {
    let (index, len) = {
        let s = b.lock();
        (s.local_play.index, s.local_play.queue.len())
    };
    let to = index as i64 + by as i64;
    if to < 0 || to >= len as i64 {
        return Err(if by > 0 { t!("That was the last one in the list.").to_string() } else { t!("That is the first one in the list.").to_string() });
    }
    start(b, ctx, out, to as usize);
    Ok(())
}

fn remove(b: &Backend, out: &Arc<dyn Output>, at: usize, n: usize) -> Result<(), String> {
    let mut s = b.lock();
    let len = s.local_play.queue.len();
    if at >= len {
        return Ok(());
    }
    let end = (at + n.max(1)).min(len);
    let playing_gone = (at..end).contains(&s.local_play.index) && s.local.as_ref().and_then(|h| h.groups.first()).is_some_and(|g| g.now.transport != Transport::Stopped);
    s.local_play.queue.drain(at..end);
    if s.local_play.index >= end {
        s.local_play.index -= end - at;
    } else if s.local_play.index >= at {
        s.local_play.index = at.min(s.local_play.queue.len().saturating_sub(1));
    }
    if playing_gone {
        s.local_play.generation += 1;
        out.stop();
        if let Some(g) = s.group_mut(GROUP_ID) {
            g.now.transport = Transport::Stopped;
        }
    }
    let q = s.local_play.queue.clone();
    if let Some(g) = s.group_mut(GROUP_ID) {
        g.queue = Some(q);
    }
    Ok(())
}

/// Start the item at `index` of the list. Returns at once; the station or file is opened on
/// another thread (it can take several seconds), and what is shown follows when it is playing.
fn start(b: &Backend, ctx: &Waker, out: &Arc<dyn Output>, index: usize) {
    let (item, generation) = {
        let mut s = b.lock();
        let Some(item) = s.local_play.queue.get(index).cloned() else { return };
        s.local_play.index = index;
        s.local_play.generation += 1;
        let generation = s.local_play.generation;
        let queue = s.local_play.queue.clone();
        let is_stream = item.is_stream();
        if let Some(g) = s.group_mut(GROUP_ID) {
            g.queue = Some(queue);
            g.now = NowPlaying {
                title: item.title.clone(),
                artist: item.artist.clone(),
                album: if is_stream { String::new() } else { item.album.clone() },
                art: item.art.clone(),
                duration: if is_stream { 0.0 } else { item.duration },
                position: 0.0,
                stamp: Some(Instant::now()),
                track_no: index as u32 + 1,
                transport: Transport::Playing,
                source: if is_stream { item.title.clone() } else { String::new() },
                is_stream,
                uri: item.uri.clone(),
                media_uri: item.uri.clone(),
                media_meta: item.meta.clone(),
                track_meta: String::new(),
            };
        }
        (item, generation)
    };
    ctx.request_repaint();
    let (b, ctx, out) = (b.clone(), ctx.clone(), out.clone());
    thread::spawn(move || {
        // One start at a time: a start that was overtaken while waiting its turn does nothing.
        let _turn = b.local_turn.lock().unwrap_or_else(|e| e.into_inner());
        let current = |b: &Backend| b.lock().local_play.generation == generation;
        if !current(&b) {
            return;
        }
        let opened = open_item(&b, &out, &item);
        if !current(&b) {
            // Overtaken while connecting: whoever overtook it starts its own.
            return;
        }
        let mut s = b.lock();
        match opened {
            Ok(url) => {
                s.local_play.url = url;
                if let Some(g) = s.group_mut(GROUP_ID) {
                    g.now.position = 0.0;
                    g.now.stamp = Some(Instant::now());
                    g.now.transport = Transport::Playing;
                }
            }
            Err(e) => {
                if let Some(g) = s.group_mut(GROUP_ID) {
                    g.now.transport = Transport::Stopped;
                }
                s.toast(e, true);
            }
        }
        drop(s);
        ctx.request_repaint();
    });
}

/// Turn the item into an address and open it, trying the safer `https://` first. Returns the
/// address that worked.
fn open_item(b: &Backend, out: &Arc<dyn Output>, item: &Item) -> Result<String, String> {
    let addr = crate::sources::local_address(item)?;
    let url = if addr.is_stream { crate::sources::radio::resolve_stream(&addr.url) } else { addr.url.clone() };
    if url.to_lowercase().split('?').next().unwrap_or("").ends_with(".m3u8") {
        return Err(t!("“{title}” uses a kind of stream (HLS) that this computer can't play yet. Try another station.", title = addr.title).to_string());
    }
    let volume = effective_volume(&b.lock());
    let mut last = String::new();
    for candidate in candidate_urls(&url) {
        match out.open(&candidate, volume) {
            Ok(()) => return Ok(candidate),
            Err(e) => last = e,
        }
    }
    Err(t!("Couldn't play “{title}” on this computer: {error}", title = addr.title, error = last).to_string())
}

/// Keep what is shown in step with the sound: the position, a radio station's current song, the
/// end of a song (on to the next one in the list) and a stream that broke off. Runs for the life
/// of the program; it does nothing unless this computer is playing.
pub fn spawn_monitor(b: &Backend, ctx: &Waker) {
    let (b, ctx) = (b.clone(), ctx.clone());
    thread::spawn(move || loop {
        thread::sleep(Duration::from_millis(500));
        tick(&b, &ctx);
    });
}

/// One look at the output (the monitor calls this twice a second; tests call it directly).
pub fn tick(b: &Backend, ctx: &Waker) {
    let out = output(b);
    let changed = {
        let mut s = b.lock();
        let before = s.local.is_some();
        refresh(&mut s, out.is_some());
        before != s.local.is_some()
    };
    let Some(out) = out else {
        if changed {
            ctx.request_repaint();
        }
        return;
    };
    let playing = b.lock().local.as_ref().and_then(|h| h.groups.first()).is_some_and(|g| g.now.transport == Transport::Playing);
    if !playing {
        return;
    }
    let (generation, starting) = {
        let s = b.lock();
        let g = s.local.as_ref().and_then(|h| h.groups.first());
        // Still connecting: the output isn't playing this yet.
        (s.local_play.generation, g.is_some_and(|g| g.now.stamp.is_some()) && b.local_turn.try_lock().is_err())
    };
    if starting {
        return;
    }
    let st = out.status();
    let mut next = None;
    {
        let mut s = b.lock();
        if s.local_play.generation != generation {
            return;
        }
        let mut stopped = None;
        if let Some(g) = s.group_mut(GROUP_ID) {
            if g.now.transport != Transport::Playing {
                return;
            }
            g.now.position = st.position;
            g.now.stamp = Some(Instant::now());
            if let Some(title) = st.stream_title.as_deref().filter(|_| g.now.is_stream) {
                let (artist, song) = split_stream_title(title);
                g.now.title = song;
                g.now.artist = artist;
            }
            if let Some(why) = &st.failed {
                g.now.transport = Transport::Stopped;
                stopped = Some(why.clone());
            } else if st.ended {
                g.now.transport = Transport::Stopped;
                g.now.position = 0.0;
                next = Some(g.now.is_stream);
            }
        }
        if let Some(why) = stopped {
            s.toast(why, true);
        }
    }
    if let Some(was_stream) = next {
        let (index, len) = {
            let s = b.lock();
            (s.local_play.index, s.local_play.queue.len())
        };
        if was_stream {
            b.lock().toast(t!("The station stopped sending sound. Press play to join it again."), true);
        } else if index + 1 < len {
            start(b, &ctx.clone(), &out, index + 1);
        }
    }
    ctx.request_repaint();
}

/// "Artist - Title" as radio stations send it, as (artist, title). Without a dash it's all title.
pub fn split_stream_title(raw: &str) -> (String, String) {
    let raw = raw.trim();
    match raw.split_once(" - ") {
        Some((a, t)) if !a.trim().is_empty() && !t.trim().is_empty() => (a.trim().to_string(), t.trim().to_string()),
        _ => (String::new(), raw.to_string()),
    }
}

impl Backend {
    /// Install the thing that makes sound on this computer. Until one is installed the *This
    /// computer* room is never offered.
    pub fn set_local_output(&self, ctx: &Waker, out: Arc<dyn Output>) {
        *self.local_out.lock().unwrap_or_else(|e| e.into_inner()) = Some(out);
        {
            let mut s = self.lock();
            s.local_available = true;
            refresh(&mut s, true);
        }
        spawn_monitor(self, ctx);
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod unit {
    use super::*;
    use crate::test_support::{demo_backend, wait_for};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Mutex;

    /// A pretend sound card: records what it was asked, and can refuse some addresses.
    #[derive(Default)]
    struct Fake {
        log: Mutex<Vec<String>>,
        refuse: Mutex<Vec<String>>,
        volume: AtomicU32,
        status: Mutex<Status>,
    }
    impl Output for Fake {
        fn open(&self, url: &str, percent: u8) -> Result<(), String> {
            self.log.lock().unwrap().push(format!("open {url} {percent}"));
            if self.refuse.lock().unwrap().iter().any(|r| url.starts_with(r.as_str())) {
                return Err("refused".into());
            }
            Ok(())
        }
        fn pause(&self) {
            self.log.lock().unwrap().push("pause".into());
        }
        fn resume(&self) {
            self.log.lock().unwrap().push("resume".into());
        }
        fn stop(&self) {
            self.log.lock().unwrap().push("stop".into());
        }
        fn set_volume(&self, percent: u8) {
            self.volume.store(percent as u32, Ordering::SeqCst);
        }
        fn status(&self) -> Status {
            self.status.lock().unwrap().clone()
        }
    }

    fn station(url: &str) -> Item {
        crate::sources::radio::station_item("Test FM", url, "", "", None, "radio")
    }

    fn ready() -> (Backend, Arc<Fake>) {
        let b = demo_backend();
        let fake = Arc::new(Fake::default());
        b.lock().config.local_play = true;
        b.set_local_output(&Waker::none(), fake.clone());
        assert!(b.lock().local.is_some());
        (b, fake)
    }

    fn state(b: &Backend) -> Transport {
        b.lock().find_group(GROUP_ID).map(|(_, g)| g.now.transport).unwrap_or_default()
    }

    #[test]
    fn https_is_tried_first_and_the_original_once_after() {
        assert_eq!(candidate_urls("http://radio.example/live.mp3"), vec!["https://radio.example/live.mp3", "http://radio.example/live.mp3"]);
        assert_eq!(candidate_urls("https://radio.example/live"), vec!["https://radio.example/live"]);
        assert_eq!(candidate_urls("http://radio.example:8000/a?b=c@d"), vec!["https://radio.example:8000/a?b=c@d", "http://radio.example:8000/a?b=c@d"]);
    }

    #[test]
    fn private_addresses_are_not_upgraded() {
        for u in [
            "http://192.168.1.5:52880/t/abc.flac",
            "http://10.0.0.2/a.mp3",
            "http://172.20.1.1/a.mp3",
            "http://169.254.3.4/a.mp3",
            "http://127.0.0.1:8000/a",
            "http://localhost:9/a",
            "http://[::1]:80/a",
            "http://[fd12::1]/a",
            "http://[fe80::1]/a",
            "http://nas.local/a.mp3",
            "http://nas/a.mp3",
            "http://user:pw@192.168.0.9/a",
        ] {
            assert_eq!(candidate_urls(u), vec![u.to_string()], "{u}");
        }
        assert_eq!(candidate_urls("http://172.32.0.1/a").len(), 2, "172.32 is not a private address");
        assert_eq!(candidate_urls("http://8.8.8.8/a").len(), 2);
    }

    #[test]
    fn a_station_reads_its_song_as_artist_and_title() {
        assert_eq!(split_stream_title("Miles Davis - So What"), ("Miles Davis".into(), "So What".into()));
        assert_eq!(split_stream_title("Just a jingle"), (String::new(), "Just a jingle".into()));
        assert_eq!(split_stream_title(" - "), (String::new(), "-".into()));
    }

    #[test]
    fn the_room_only_appears_when_switched_on_and_there_is_something_to_play_through() {
        let b = demo_backend();
        assert!(b.lock().local.is_none(), "off by default");
        b.lock().config.local_play = true;
        tick(&b, &Waker::none());
        assert!(b.lock().local.is_none(), "no output, no room");
        let fake = Arc::new(Fake::default());
        b.set_local_output(&Waker::none(), fake);
        assert_eq!(b.lock().local.as_ref().map(|h| h.rooms[0].name.clone()).as_deref(), Some("This computer"));
        set_switch(&b, false);
        assert!(b.lock().local.is_none());
        assert!(!b.lock().config.local_play);
    }

    #[test]
    fn the_room_is_not_a_speaker_system() {
        let (b, _) = ready();
        let s = b.lock();
        assert!(s.households.iter().all(|h| h.id != HOUSEHOLD_ID), "kept out of the systems the speakers are polled for");
        assert!(s.find_group(GROUP_ID).is_some() && s.find_room(ROOM_ID).is_some());
    }

    #[test]
    fn a_station_plays_over_https_then_falls_back_once() {
        let (b, fake) = ready();
        fake.refuse.lock().unwrap().push("https://".into());
        b.send(Cmd::PlayItem(GROUP_ID.into(), station("http://radio.example/live.mp3"), PlayHow::Now));
        assert!(wait_for(5, || fake.log.lock().unwrap().len() >= 2));
        assert!(wait_for(5, || b.lock().local_play.url == "http://radio.example/live.mp3"));
        assert_eq!(*fake.log.lock().unwrap(), vec!["open https://radio.example/live.mp3 50", "open http://radio.example/live.mp3 50"]);
        assert_eq!(state(&b), Transport::Playing);
        let s = b.lock();
        let (_, g) = s.find_group(GROUP_ID).unwrap();
        assert!(g.now.is_stream && g.now.title == "Test FM");
    }

    #[test]
    fn a_library_song_from_this_computer_stays_on_http() {
        let (b, fake) = ready();
        let song = Item {
            uri: "http://192.168.1.5:52880/t/abc.flac".into(),
            title: "Song".into(),
            class: "object.item.audioItem.musicTrack".into(),
            duration: 200.0,
            ..Default::default()
        };
        b.send(Cmd::PlayItem(GROUP_ID.into(), song, PlayHow::Now));
        assert!(wait_for(5, || !fake.log.lock().unwrap().is_empty()));
        assert_eq!(*fake.log.lock().unwrap(), vec!["open http://192.168.1.5:52880/t/abc.flac 50"]);
    }

    #[test]
    fn what_only_a_speaker_can_play_is_refused_in_words() {
        let (b, fake) = ready();
        let spotify = Item { uri: "x-sonos-spotify:spotify%3atrack%3a1?sid=9&flags=8232&sn=1".into(), title: "A song".into(), ..Default::default() };
        let seq = b.send(Cmd::PlayItem(GROUP_ID.into(), spotify, PlayHow::Now));
        assert!(wait_for(5, || b.lock().done_seq >= seq));
        let errors = b.lock().errors.clone();
        assert!(errors.iter().any(|(n, e)| *n == seq && e.contains("Sonos speakers")), "{errors:?}");
        assert!(fake.log.lock().unwrap().is_empty(), "nothing was sent to the sound card");
        assert_eq!(state(&b), Transport::Stopped);
    }

    #[test]
    fn pausing_a_song_holds_it_and_pausing_a_station_lets_go() {
        let (b, fake) = ready();
        let ep = Item { uri: "https://cdn.example/ep1.mp3".into(), title: "Episode".into(), duration: 600.0, ..Default::default() };
        b.send(Cmd::PlayItem(GROUP_ID.into(), ep, PlayHow::Now));
        assert!(wait_for(5, || state(&b) == Transport::Playing && !fake.log.lock().unwrap().is_empty()));
        b.send(Cmd::Pause(GROUP_ID.into()));
        assert!(wait_for(5, || state(&b) == Transport::Paused));
        b.send(Cmd::Play(GROUP_ID.into()));
        assert!(wait_for(5, || state(&b) == Transport::Playing));
        assert!(fake.log.lock().unwrap().iter().any(|l| l == "pause") && fake.log.lock().unwrap().iter().any(|l| l == "resume"));

        fake.log.lock().unwrap().clear();
        b.send(Cmd::PlayItem(GROUP_ID.into(), station("https://radio.example/live"), PlayHow::Now));
        assert!(wait_for(5, || fake.log.lock().unwrap().iter().any(|l| l.starts_with("open"))));
        b.send(Cmd::Pause(GROUP_ID.into()));
        assert!(wait_for(5, || fake.log.lock().unwrap().iter().any(|l| l == "stop")));
        b.send(Cmd::Play(GROUP_ID.into()));
        assert!(wait_for(5, || fake.log.lock().unwrap().iter().filter(|l| l.starts_with("open")).count() == 2), "joins the station live again");
    }

    #[test]
    fn volume_is_the_players_own_and_ignores_sonos_limits() {
        let (b, fake) = ready();
        {
            let mut s = b.lock();
            s.config.volume_limits.quiet.enabled = true;
            s.config.volume_limits.quiet.max = 10;
            s.config.volume_limits.quiet.from = 0;
            s.config.volume_limits.quiet.to = 24 * 60 - 1;
        }
        let seq = b.send(Cmd::GroupVolume(GROUP_ID.into(), 80));
        assert!(wait_for(5, || b.lock().done_seq >= seq));
        assert_eq!(fake.volume.load(Ordering::SeqCst), 80);
        assert_eq!(b.lock().find_group(GROUP_ID).unwrap().1.volume, 80);
        let seq = b.send(Cmd::GroupMute(GROUP_ID.into(), true));
        assert!(wait_for(5, || b.lock().done_seq >= seq));
        assert_eq!(fake.volume.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_list_moves_on_when_a_song_ends_and_a_station_that_hangs_up_is_said_so() {
        let (b, fake) = ready();
        let song = |n: u32| Item { uri: format!("https://cdn.example/{n}.mp3"), title: format!("Song {n}"), duration: 100.0, ..Default::default() };
        b.send(Cmd::PlayItems(GROUP_ID.into(), vec![song(1), song(2)], PlayHow::Now, "Two".into()));
        assert!(wait_for(5, || fake.log.lock().unwrap().len() == 1 && state(&b) == Transport::Playing));
        *fake.status.lock().unwrap() = Status { ended: true, ..Default::default() };
        tick(&b, &Waker::none());
        assert!(wait_for(5, || fake.log.lock().unwrap().len() == 2));
        assert_eq!(b.lock().local_play.index, 1);
        *fake.status.lock().unwrap() = Status { failed: Some("The connection dropped.".into()), ..Default::default() };
        tick(&b, &Waker::none());
        assert_eq!(state(&b), Transport::Stopped);
        assert!(b.lock().toasts.iter().any(|t| t.text.contains("connection dropped")));
    }

    #[test]
    fn a_radio_stations_song_title_shows() {
        let (b, fake) = ready();
        b.send(Cmd::PlayItem(GROUP_ID.into(), station("https://radio.example/live"), PlayHow::Now));
        assert!(wait_for(5, || fake.log.lock().unwrap().len() == 1 && state(&b) == Transport::Playing));
        std::thread::sleep(Duration::from_millis(100));
        *fake.status.lock().unwrap() = Status { stream_title: Some("Nina Simone - Feeling Good".into()), position: 12.0, ..Default::default() };
        tick(&b, &Waker::none());
        let s = b.lock();
        let (_, g) = s.find_group(GROUP_ID).unwrap();
        assert_eq!((g.now.title.as_str(), g.now.artist.as_str(), g.now.source.as_str()), ("Feeling Good", "Nina Simone", "Test FM"));
    }

    #[test]
    fn commands_that_make_no_sense_here_say_so() {
        let (b, _) = ready();
        for cmd in [Cmd::Seek(GROUP_ID.into(), 5.0), Cmd::SetGroupMembers(GROUP_ID.into(), vec![]), Cmd::MovePlayback("D-LIVING".into(), GROUP_ID.into())] {
            let seq = b.send(cmd);
            assert!(wait_for(5, || b.lock().done_seq >= seq));
            assert!(b.lock().errors.iter().any(|(n, _)| *n == seq));
        }
    }

    #[test]
    fn speakers_are_unaffected() {
        let (b, fake) = ready();
        let g = b.lock().households[0].groups[0].id.clone();
        let seq = b.send(Cmd::Pause(g));
        assert!(wait_for(5, || b.lock().done_seq >= seq));
        assert!(fake.log.lock().unwrap().is_empty());
    }
}
