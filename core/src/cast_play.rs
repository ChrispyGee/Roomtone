//! Playing on Google Cast devices (experimental, off until switched on in Settings).
//!
//! While the switch is on, every Cast device found on the home network (Chromecast, Google Home
//! and Nest speakers, Cast-enabled speakers) appears as a room of its own in a pseudo-system
//! (`AppState::cast`), beside the Sonos systems and *This computer*. A device takes the same Play
//! actions for what is just a web address, by the same rule as `local_play`: internet radio,
//! podcast episodes, Internet Archive files and the songs in a computer's library. What only a
//! Sonos speaker can decode is refused in words (`sources::local_address`).
//!
//! A Cast device fetches the address itself. So an address on a computer's library must be
//! reachable from the device (the music server already serves on the home network).
//!
//! The protocol is in `cast`; this file is what a person sees: rooms, a list per device, the
//! buttons, and keeping the display in step with the device. The core talks to a device through a
//! [`CastLink`]; the program installs the real one (`cast::session::NetLink`), the demo system
//! installs a pretend one, and the tests install their own.
//!
//! Safety: nothing is sent to a device until a person picks it and presses play (or changes its
//! volume). The device's own volume is never changed by connecting or by starting a song; the room
//! shows what the device reported. Roomtone's Sonos volume limits and quiet hours don't apply.

use std::collections::HashMap;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::backend::{Backend, Cmd, Waker};
use crate::cast::Device;
use crate::model::*;
use crate::net::speaker::PlayHow;

pub use crate::local_play::Playing;

pub const HOUSEHOLD_ID: &str = "cast";
const PREFIX: &str = "cast:";

/// The id of a device's room (and of its group).
pub fn room_id(device_id: &str) -> String {
    format!("{PREFIX}{device_id}")
}

/// Is this the id of a Cast device's room (or group)?
pub fn is_cast(id: &str) -> bool {
    id.starts_with(PREFIX)
}

/// What a device's player is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Player {
    #[default]
    Idle,
    Buffering,
    Playing,
    Paused,
}

/// What a session says about the device right now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionStatus {
    pub player: Player,
    pub position: f32,
    pub duration: f32,
    /// The thing played to its end.
    pub ended: bool,
    /// The connection or the playing broke, in words a person can read.
    pub failed: Option<String>,
    /// The device's volume (0 to 1) and whether it is muted, as last reported.
    pub volume: Option<(f32, bool)>,
    /// What the device says it is playing (its title), if anything.
    pub title: String,
    /// It is a live stream.
    pub live: bool,
}

/// One connection to one device.
pub trait CastSession: Send + Sync {
    /// Start this address from its beginning, replacing anything playing. Blocks until the device
    /// has taken it or said no.
    fn load(&self, url: &str, content_type: &str, title: &str, artist: &str, art: &str, live: bool) -> Result<(), String>;
    fn play(&self) -> Result<(), String>;
    fn pause(&self) -> Result<(), String>;
    fn seek(&self, secs: f32) -> Result<(), String>;
    /// Stop playing what was loaded.
    fn stop(&self);
    fn set_volume(&self, level: f32, muted: bool) -> Result<(), String>;
    fn status(&self) -> SessionStatus;
    /// Let go of the device (it goes back to idle) and end the connection.
    fn close(&self);
}

/// Opens connections to devices.
pub trait CastLink: Send + Sync {
    fn connect(&self, dev: &Device) -> Result<Arc<dyn CastSession>, String>;
}

/// The note shown for what only a speaker can play.
pub const SPEAKERS_ONLY: &str = n_!("Plays on Sonos speakers only");

/// Should the Cast devices be offered right now?
pub fn enabled(s: &AppState) -> bool {
    s.config.cast_play && s.cast_available
}

/// Build the rooms to match the switch and the devices found. Keeps what each device is playing.
pub fn refresh(s: &mut AppState) {
    if !enabled(s) {
        if s.cast.take().is_some() {
            s.cast_play.clear();
            if s.selected_group.as_deref().is_some_and(is_cast) {
                s.selected_group = None;
                s.ensure_selection();
            }
        }
        return;
    }
    if s.phase == Phase::Demo && s.cast_devices.is_empty() {
        s.cast_devices = demo_devices();
    }
    let old = s.cast.take();
    let (mut rooms, mut groups) = (vec![], vec![]);
    let mut seen = vec![];
    for d in &s.cast_devices {
        let id = room_id(&d.id);
        seen.push(id.clone());
        let before = old.as_ref().and_then(|h| h.groups.iter().find(|g| g.id == id));
        let volume = before.map_or(30, |g| g.volume);
        let muted = before.is_some_and(|g| g.muted);
        let mut room = new_room(&id, d);
        room.volume = volume;
        room.muted = muted;
        rooms.push(room);
        let mut g = Group { id: id.clone(), coordinator: id.clone(), members: vec![id.clone()], volume, muted, ..Default::default() };
        if let Some(b) = before {
            g.now = b.now.clone();
            g.queue = b.queue.clone();
        }
        groups.push(g);
    }
    // A device that stopped announcing itself stays while it is still playing.
    if let Some(h) = &old {
        for g in h.groups.iter().filter(|g| !seen.contains(&g.id) && g.now.transport != Transport::Stopped) {
            if let Some(r) = h.rooms.iter().find(|r| r.uuid == g.id) {
                let mut r = r.clone();
                r.online = Some(false);
                rooms.push(r);
                groups.push(g.clone());
            }
        }
    }
    s.cast_play.retain(|k, _| groups.iter().any(|g| &g.id == k));
    s.cast = (!rooms.is_empty()).then_some(Household { id: HOUSEHOLD_ID.into(), system: System::S2, rooms, groups });
    if s.selected_group.as_deref().is_some_and(|g| is_cast(g) && s.find_group(g).is_none()) {
        s.selected_group = None;
        s.ensure_selection();
    }
}

fn new_room(id: &str, d: &Device) -> Room {
    Room {
        uuid: id.into(),
        name: d.name.clone(),
        ip: d.ip.to_string(),
        model: d.model.clone(),
        version: String::new(),
        volume: 30,
        muted: false,
        settings: None,
        online: Some(true),
        last_seen: None,
        problem: String::new(),
    }
}

/// The devices of the demo system: made up, nothing on the network.
pub fn demo_devices() -> Vec<Device> {
    let dev = |id: &str, name: &str, model: &str, ip: &str, group, audio_only| Device {
        id: id.into(),
        name: name.into(),
        model: model.into(),
        ip: ip.parse().unwrap(),
        port: crate::cast::PORT,
        group,
        audio_only,
    };
    vec![
        dev("demo-kitchen-display", t!("Kitchen display"), "Nest Hub", "192.0.2.11", false, false),
        dev("demo-study-speaker", t!("Study speaker"), "Google Nest Mini", "192.0.2.12", false, true),
        dev("demo-all-downstairs", t!("Downstairs speakers"), "Speaker group", "192.0.2.13", true, true),
    ]
}

/// Switch playing on Cast devices on or off (the caller saves the settings).
pub fn set_switch(b: &Backend, ctx: &Waker, on: bool) {
    let live = {
        let mut s = b.lock();
        s.config.cast_play = on;
        refresh(&mut s);
        s.phase != Phase::Demo
    };
    if on {
        if live && b.cast_link.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            start_discovery(b, ctx);
        }
    } else {
        #[cfg(feature = "cast")]
        crate::cast::stop_browsing();
        close_all(b);
    }
}

#[cfg(feature = "cast")]
fn start_discovery(b: &Backend, ctx: &Waker) {
    let (b2, ctx) = (b.clone(), ctx.clone());
    let r = crate::cast::start_browsing(move |devices| {
        let mut s = b2.lock();
        s.cast_devices = devices;
        refresh(&mut s);
        drop(s);
        ctx.request_repaint();
    });
    if let Err(e) = r {
        b.lock().toast(t!("Couldn't look for Cast devices: {error}", error = e), true);
    }
}

#[cfg(not(feature = "cast"))]
fn start_discovery(_b: &Backend, _ctx: &Waker) {}

/// End every connection (the devices go back to idle).
pub fn close_all(b: &Backend) {
    let all: Vec<_> = b.cast_sessions.lock().unwrap_or_else(|e| e.into_inner()).drain().collect();
    for (_, s) in all {
        s.close();
    }
    let mut st = b.lock();
    st.cast_play.clear();
}

// ---------- commands ----------

/// The Cast device a command names, if any.
fn target(cmd: &Cmd) -> Option<&str> {
    fn one(g: &str) -> Option<&str> {
        is_cast(g).then_some(g)
    }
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
        | Cmd::Identify(g) => one(g),
        Cmd::MovePlayback(a, b) | Cmd::LinkGroups(a, b) => one(a).or_else(|| one(b)),
        Cmd::GroupRooms(rooms) => rooms.iter().find_map(|r| one(r)),
        _ => None,
    }
}

/// Does this command name a Cast device's room?
pub fn targets_cast(cmd: &Cmd) -> bool {
    target(cmd).is_some()
}

/// Should the worker give this command to [`run`] straight away? (As `local_play::wants`: not the
/// ones that must first be turned into a list of songs.)
pub fn wants(cmd: &Cmd) -> bool {
    targets_cast(cmd)
        && match cmd {
            Cmd::PlayFiles(..) => false,
            Cmd::PlayItem(_, item, _) => !(item.is_container && crate::sources::is_source_id(&item.id)),
            _ => true,
        }
}

fn link(b: &Backend) -> Option<Arc<dyn CastLink>> {
    b.cast_link.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn existing(b: &Backend, gid: &str) -> Option<Arc<dyn CastSession>> {
    b.cast_sessions.lock().unwrap_or_else(|e| e.into_inner()).get(gid).cloned()
}

fn forget(b: &Backend, gid: &str) {
    let gone = b.cast_sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(gid);
    if let Some(s) = gone {
        s.close();
    }
}

fn device(b: &Backend, gid: &str) -> Option<Device> {
    let s = b.lock();
    s.cast_devices.iter().find(|d| room_id(&d.id) == gid).cloned()
}

/// The open connection to a device, or a new one. A connection that broke is replaced. Blocks
/// while connecting (up to a few seconds), so never call this on the window's thread. A new
/// connection reads the device's own volume into the room, and changes nothing on the device.
fn session(b: &Backend, gid: &str) -> Result<Arc<dyn CastSession>, String> {
    if let Some(s) = existing(b, gid) {
        if s.status().failed.is_none() {
            return Ok(s);
        }
        forget(b, gid);
    }
    let Some(link) = link(b) else { return Err(t!("Playing on Cast devices isn't available in this version of Roomtone.").to_string()) };
    let Some(dev) = device(b, gid) else { return Err(t!("That Cast device isn't on the network right now.").to_string()) };
    let s = link.connect(&dev)?;
    if let Some((level, muted)) = s.status().volume {
        let v = (level * 100.0).round().clamp(0.0, 100.0) as u8;
        let mut st = b.lock();
        if let Some(r) = st.room_mut(gid) {
            r.volume = v;
            r.muted = muted;
        }
        if let Some(g) = st.group_mut(gid) {
            g.volume = v;
            g.muted = muted;
        }
    }
    adopt(b, gid, &s.status());
    b.cast_sessions.lock().unwrap_or_else(|e| e.into_inner()).insert(gid.to_string(), s.clone());
    Ok(s)
}

/// The device may already be playing something Roomtone didn't start (an earlier run, the Google
/// Home app, a phone). Show it in the room, so that pause, play and volume work on it.
fn adopt(b: &Backend, gid: &str, st: &SessionStatus) {
    if st.player == Player::Idle || st.failed.is_some() {
        return;
    }
    let mut s = b.lock();
    if s.find_group(gid).is_none_or(|(_, g)| g.now.transport != Transport::Stopped) {
        return;
    }
    let p = s.cast_play.entry(gid.to_string()).or_default();
    p.generation += 1;
    let title = if st.title.is_empty() { t!("Playing from another app").to_string() } else { st.title.clone() };
    if let Some(g) = s.group_mut(gid) {
        g.now = NowPlaying {
            title,
            duration: st.duration,
            position: st.position,
            stamp: Some(Instant::now()),
            transport: if st.player == Player::Paused { Transport::Paused } else { Transport::Playing },
            ..Default::default()
        };
        g.queue = Some(vec![]);
    }
}

/// Carry out a command for a Cast device's room.
pub fn run(b: &Backend, ctx: &Waker, cmd: Cmd) -> Result<(), String> {
    let Some(gid) = target(&cmd).map(str::to_string) else { return Ok(()) };
    if !enabled(&b.lock()) || b.lock().find_group(&gid).is_none() {
        return Err(t!("Playing on Cast devices is switched off, or that device isn't on the network right now.").to_string());
    }
    // Look at what the device is doing before pausing or playing: it may be playing something
    // that Roomtone didn't start.
    if matches!(cmd, Cmd::Play(_) | Cmd::Pause(_)) && existing(b, &gid).is_none() {
        session(b, &gid)?;
    }
    match cmd {
        Cmd::Play(_) => play(b, ctx, &gid),
        Cmd::Pause(_) => pause(b, &gid),
        Cmd::GroupVolume(_, v) | Cmd::RoomVolume(_, v) => set_volume(b, ctx, &gid, Some(v), None),
        Cmd::GroupMute(_, m) | Cmd::RoomMute(_, m) => set_volume(b, ctx, &gid, None, Some(m)),
        Cmd::PlayItem(_, item, how) => queue_up(b, ctx, &gid, vec![item], how),
        Cmd::PlayItems(_, items, how, _) => queue_up(b, ctx, &gid, items, how),
        Cmd::PlayQueueIndex(_, i) => {
            if i >= b.lock().cast_play.get(&gid).map_or(0, |p| p.queue.len()) {
                return Err(t!("That song isn't in the list any more.").to_string());
            }
            start(b, ctx, &gid, i);
            Ok(())
        }
        Cmd::Next(_) => step(b, ctx, &gid, 1),
        Cmd::Previous(_) => step(b, ctx, &gid, -1),
        Cmd::RemoveFromQueue(_, i) => remove(b, &gid, i, 1),
        Cmd::RemoveRangeFromQueue(_, i, n) => remove(b, &gid, i, n),
        Cmd::ClearQueue(_) => {
            forget(b, &gid);
            let mut s = b.lock();
            let generation = s.cast_play.get(&gid).map_or(0, |p| p.generation) + 1;
            s.cast_play.insert(gid.clone(), Playing { generation, ..Default::default() });
            if let Some(g) = s.group_mut(&gid) {
                g.now = NowPlaying::default();
                g.queue = Some(vec![]);
            }
            Ok(())
        }
        Cmd::LoadQueue(_) => {
            let mut s = b.lock();
            let q = s.cast_play.get(&gid).map(|p| p.queue.clone()).unwrap_or_default();
            if let Some(g) = s.group_mut(&gid) {
                g.queue = Some(q);
            }
            Ok(())
        }
        Cmd::Seek(_, secs) => seek(b, &gid, secs),
        Cmd::SetPlayMode(..) | Cmd::SetCrossfade(..) => {
            if let Some(g) = b.lock().group_mut(&gid) {
                g.shuffle = false;
                g.repeat = Repeat::Off;
                g.crossfade = false;
            }
            Err(t!("A Cast device plays one thing after another, in order. Shuffle and repeat are for Sonos rooms.").to_string())
        }
        Cmd::MovePlayback(..) | Cmd::LinkGroups(..) => Err(t!("Music can't be moved to or from a Cast device yet.").to_string()),
        Cmd::SleepTimer(..) => Err(t!("There is no sleep timer for Cast devices yet.").to_string()),
        _ => Err(t!("A Cast device can't do that. It plays radio, podcasts, Internet Archive and the songs in your library.").to_string()),
    }
}

fn transport_of(b: &Backend, gid: &str) -> (Transport, bool) {
    let s = b.lock();
    s.find_group(gid).map(|(_, g)| (g.now.transport, g.now.is_stream)).unwrap_or_default()
}

fn play(b: &Backend, ctx: &Waker, gid: &str) -> Result<(), String> {
    let (transport, is_stream) = transport_of(b, gid);
    let (queue_len, index) = b.lock().cast_play.get(gid).map_or((0, 0), |p| (p.queue.len(), p.index));
    match transport {
        Transport::Playing => Ok(()),
        // A station that was paused has moved on without us: join it live, from its start.
        Transport::Paused if is_stream => {
            start(b, ctx, gid, index);
            Ok(())
        }
        Transport::Paused => {
            let Some(s) = existing(b, gid) else {
                start(b, ctx, gid, index);
                return Ok(());
            };
            s.play()?;
            let mut st = b.lock();
            if let Some(g) = st.group_mut(gid) {
                g.now.stamp = Some(Instant::now());
                g.now.transport = Transport::Playing;
            }
            Ok(())
        }
        _ if index < queue_len => {
            start(b, ctx, gid, index);
            Ok(())
        }
        _ => Err(t!("Pick something to play on this device first.").to_string()),
    }
}

fn pause(b: &Backend, gid: &str) -> Result<(), String> {
    let is_stream = {
        let mut s = b.lock();
        let Some(g) = s.group_mut(gid) else { return Ok(()) };
        if g.now.transport != Transport::Playing {
            return Ok(());
        }
        g.now.position = g.now.live_position();
        g.now.stamp = Some(Instant::now());
        g.now.transport = Transport::Paused;
        g.now.is_stream
    };
    if let Some(s) = existing(b, gid) {
        // A live station can't be held: stop listening, and join it again on Play.
        if is_stream {
            s.stop();
        } else {
            s.pause()?;
        }
    }
    Ok(())
}

fn seek(b: &Backend, gid: &str, secs: f32) -> Result<(), String> {
    let (transport, is_stream) = transport_of(b, gid);
    if transport == Transport::Stopped || is_stream {
        return Err(t!("Can't skip around in that.").to_string());
    }
    let Some(s) = existing(b, gid) else { return Err(t!("Start something on this device first.").to_string()) };
    s.seek(secs)?;
    let mut st = b.lock();
    if let Some(g) = st.group_mut(gid) {
        g.now.position = secs;
        g.now.stamp = Some(Instant::now());
    }
    Ok(())
}

/// Change the volume or the mute of a device. Connects first if need be (on a thread of its own),
/// because this is something the person asked for.
fn set_volume(b: &Backend, ctx: &Waker, gid: &str, volume: Option<u8>, muted: Option<bool>) -> Result<(), String> {
    let (v, m) = {
        let mut s = b.lock();
        if let Some(h) = s.cast.as_mut() {
            for r in h.rooms.iter_mut().filter(|r| r.uuid == gid) {
                r.volume = volume.unwrap_or(r.volume);
                r.muted = muted.unwrap_or(r.muted);
            }
            for g in h.groups.iter_mut().filter(|g| g.id == gid) {
                g.volume = volume.unwrap_or(g.volume);
                g.muted = muted.unwrap_or(g.muted);
            }
        }
        s.find_group(gid).map(|(_, g)| (g.volume, g.muted)).unwrap_or((30, false))
    };
    let level = v as f32 / 100.0;
    if let Some(s) = existing(b, gid) {
        return s.set_volume(level, m);
    }
    let (b, ctx, gid) = (b.clone(), ctx.clone(), gid.to_string());
    thread::spawn(move || {
        let _turn = b.cast_turn.lock().unwrap_or_else(|e| e.into_inner());
        let r = match existing(&b, &gid) {
            Some(s) => Ok(s),
            None => session(&b, &gid),
        };
        match r.and_then(|s| s.set_volume(level, m)) {
            Ok(()) => {
                // Put back the volume the person chose (connecting read the device's own).
                let mut st = b.lock();
                if let Some(h) = st.cast.as_mut() {
                    for r in h.rooms.iter_mut().filter(|r| r.uuid == gid) {
                        r.volume = v;
                        r.muted = m;
                    }
                    for g in h.groups.iter_mut().filter(|g| g.id == gid) {
                        g.volume = v;
                        g.muted = m;
                    }
                }
            }
            Err(e) => b.lock().toast(e, true),
        }
        ctx.request_repaint();
    });
    Ok(())
}

fn queue_up(b: &Backend, ctx: &Waker, gid: &str, items: Vec<Item>, how: PlayHow) -> Result<(), String> {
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
        let idle = s.find_group(gid).is_none_or(|(_, g)| g.now.transport == Transport::Stopped);
        let p = s.cast_play.entry(gid.to_string()).or_default();
        match how {
            PlayHow::Now | PlayHow::Replace => {
                p.queue = playable;
                Some(0)
            }
            PlayHow::Next => {
                let at = (p.index + 1).min(p.queue.len());
                for (n, it) in playable.into_iter().enumerate() {
                    p.queue.insert(at + n, it);
                }
                idle.then_some(at)
            }
            PlayHow::End => {
                let at = p.queue.len();
                p.queue.extend(playable);
                idle.then_some(at)
            }
        }
    };
    match start_at {
        Some(i) => start(b, ctx, gid, i),
        None => {
            let mut s = b.lock();
            let q = s.cast_play.get(gid).map(|p| p.queue.clone()).unwrap_or_default();
            if let Some(g) = s.group_mut(gid) {
                g.queue = Some(q);
            }
        }
    }
    Ok(())
}

fn step(b: &Backend, ctx: &Waker, gid: &str, by: i32) -> Result<(), String> {
    let (index, len) = b.lock().cast_play.get(gid).map_or((0, 0), |p| (p.index, p.queue.len()));
    let to = index as i64 + by as i64;
    if to < 0 || to >= len as i64 {
        return Err(if by > 0 { t!("That was the last one in the list.").to_string() } else { t!("That is the first one in the list.").to_string() });
    }
    start(b, ctx, gid, to as usize);
    Ok(())
}

fn remove(b: &Backend, gid: &str, at: usize, n: usize) -> Result<(), String> {
    let mut stop = false;
    {
        let mut s = b.lock();
        let Some(p) = s.cast_play.get(gid) else { return Ok(()) };
        let len = p.queue.len();
        if at >= len {
            return Ok(());
        }
        let end = (at + n.max(1)).min(len);
        let transport = s.find_group(gid).map(|(_, g)| g.now.transport).unwrap_or_default();
        let p = s.cast_play.get_mut(gid).unwrap();
        let playing_gone = (at..end).contains(&p.index) && transport != Transport::Stopped;
        p.queue.drain(at..end);
        if p.index >= end {
            p.index -= end - at;
        } else if p.index >= at {
            p.index = at.min(p.queue.len().saturating_sub(1));
        }
        if playing_gone {
            p.generation += 1;
            stop = true;
        }
        let q = p.queue.clone();
        if let Some(g) = s.group_mut(gid) {
            if stop {
                g.now.transport = Transport::Stopped;
            }
            g.queue = Some(q);
        }
    }
    if stop {
        if let Some(s) = existing(b, gid) {
            s.stop();
        }
    }
    Ok(())
}

/// Start the item at `index` of the device's list. Returns at once; connecting and loading happen
/// on another thread (they can take several seconds), and what is shown follows.
fn start(b: &Backend, ctx: &Waker, gid: &str, index: usize) {
    let (item, generation) = {
        let mut s = b.lock();
        let Some(item) = s.cast_play.get(gid).and_then(|p| p.queue.get(index)).cloned() else { return };
        let p = s.cast_play.entry(gid.to_string()).or_default();
        p.index = index;
        p.generation += 1;
        let (generation, queue) = (p.generation, p.queue.clone());
        let is_stream = item.is_stream();
        if let Some(g) = s.group_mut(gid) {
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
    let (b, ctx, gid) = (b.clone(), ctx.clone(), gid.to_string());
    thread::spawn(move || {
        // One start at a time: a start that was overtaken while waiting its turn does nothing.
        let _turn = b.cast_turn.lock().unwrap_or_else(|e| e.into_inner());
        let current = |b: &Backend| b.lock().cast_play.get(&gid).is_some_and(|p| p.generation == generation);
        if !current(&b) {
            return;
        }
        let opened = open_item(&b, &gid, &item);
        if !current(&b) {
            return;
        }
        let mut s = b.lock();
        match opened {
            Ok(url) => {
                if let Some(p) = s.cast_play.get_mut(&gid) {
                    p.url = url;
                }
                if let Some(g) = s.group_mut(&gid) {
                    g.now.position = 0.0;
                    g.now.stamp = Some(Instant::now());
                    g.now.transport = Transport::Playing;
                }
            }
            Err(e) => {
                if let Some(g) = s.group_mut(&gid) {
                    g.now.transport = Transport::Stopped;
                }
                s.toast(e, true);
            }
        }
        drop(s);
        ctx.request_repaint();
    });
}

/// The address's file type, as the Cast player wants to be told.
pub fn content_type(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or("").to_lowercase();
    match path.rsplit('.').next().filter(|e| !e.contains('/')).unwrap_or("") {
        "mp3" => "audio/mpeg",
        "m4a" | "mp4" | "m4b" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" | "wave" => "audio/wav",
        "m3u8" => "application/x-mpegURL",
        // Most radio stations and many downloads have no file ending; most are MP3.
        _ => "audio/mpeg",
    }
}

/// Is this host the computer Roomtone runs on, so a Cast device can never fetch from it?
fn only_here(url: &str) -> bool {
    let rest = url.split("://").nth(1).unwrap_or("");
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("").rsplit('@').next().unwrap_or("");
    let host = if let Some(v6) = authority.strip_prefix('[') { v6.split(']').next().unwrap_or("") } else { authority.split(':').next().unwrap_or("") };
    let h = host.to_lowercase();
    h == "localhost" || h.ends_with(".localhost") || h.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified())
}

/// Turn the item into an address and have the device open it, trying the safer `https://` first.
fn open_item(b: &Backend, gid: &str, item: &Item) -> Result<String, String> {
    let addr = crate::sources::local_address(item)?;
    let url = if addr.is_stream { crate::sources::radio::resolve_stream(&addr.url) } else { addr.url.clone() };
    if only_here(&url) {
        return Err(t!("“{title}” is only reachable from this computer, so a Cast device can't fetch it.", title = addr.title).to_string());
    }
    let sess = session(b, gid)?;
    let mut last = String::new();
    for candidate in crate::local_play::candidate_urls(&url) {
        match sess.load(&candidate, content_type(&candidate), &addr.title, &addr.artist, addr.art.as_deref().unwrap_or(""), addr.is_stream) {
            Ok(()) => return Ok(candidate),
            Err(e) => last = e,
        }
    }
    Err(t!("Couldn't play “{title}” on that device: {error}", title = addr.title, error = last).to_string())
}

// ---------- keeping the display in step ----------

/// One look at every device that is playing (the monitor calls this twice a second; tests call it
/// directly): the position, a song that ended (on to the next), a device that was paused or taken
/// over from elsewhere, and a connection that broke.
pub fn tick(b: &Backend, ctx: &Waker) {
    let changed = {
        let mut s = b.lock();
        let before = s.cast.as_ref().map(|h| h.rooms.len());
        refresh(&mut s);
        before != s.cast.as_ref().map(|h| h.rooms.len())
    };
    let busy: Vec<(String, u64)> = {
        let s = b.lock();
        s.cast
            .as_ref()
            .map(|h| h.groups.iter().filter(|g| g.now.transport != Transport::Stopped).map(|g| (g.id.clone(), s.cast_play.get(&g.id).map_or(0, |p| p.generation))).collect())
            .unwrap_or_default()
    };
    if changed {
        ctx.request_repaint();
    }
    for (gid, generation) in busy {
        // Still connecting: the device isn't playing this yet.
        if b.cast_turn.try_lock().is_err() {
            continue;
        }
        let Some(sess) = existing(b, &gid) else { continue };
        let st = sess.status();
        let mut next = None;
        let mut why = None;
        {
            let mut s = b.lock();
            if s.cast_play.get(&gid).map_or(0, |p| p.generation) != generation {
                continue;
            }
            let Some(g) = s.group_mut(&gid) else { continue };
            if g.now.transport == Transport::Stopped {
                continue;
            }
            if st.player != Player::Buffering {
                g.now.position = st.position;
                g.now.stamp = Some(Instant::now());
            }
            if st.duration > 0.0 && !g.now.is_stream {
                g.now.duration = st.duration;
            }
            if let Some(f) = &st.failed {
                g.now.transport = Transport::Stopped;
                why = Some(f.clone());
            } else if st.ended {
                g.now.transport = Transport::Stopped;
                g.now.position = 0.0;
                next = Some(g.now.is_stream);
            } else if st.player == Player::Paused && g.now.transport == Transport::Playing {
                // Paused from the device's own remote or the Google Home app.
                g.now.transport = Transport::Paused;
            } else if st.player == Player::Playing && g.now.transport == Transport::Paused {
                g.now.transport = Transport::Playing;
            }
        }
        if let Some(w) = why {
            forget(b, &gid);
            b.lock().toast(w, true);
        }
        if let Some(was_stream) = next {
            let (index, len) = b.lock().cast_play.get(&gid).map_or((0, 0), |p| (p.index, p.queue.len()));
            if was_stream {
                forget(b, &gid);
                b.lock().toast(t!("The station stopped sending sound. Press play to join it again."), true);
            } else if index + 1 < len {
                start(b, &ctx.clone(), &gid, index + 1);
            } else {
                // The list is done: let the device go back to idle.
                forget(b, &gid);
            }
        }
        ctx.request_repaint();
    }
}

fn spawn_monitor(b: &Backend, ctx: &Waker) {
    let (b, ctx) = (b.clone(), ctx.clone());
    thread::spawn(move || loop {
        thread::sleep(Duration::from_millis(500));
        tick(&b, &ctx);
    });
}

impl Backend {
    /// Install the thing that talks to Cast devices. Until one is installed the Cast switch isn't
    /// worth showing and no device is ever offered.
    pub fn set_cast_link(&self, ctx: &Waker, link: Arc<dyn CastLink>) {
        *self.cast_link.lock().unwrap_or_else(|e| e.into_inner()) = Some(link);
        let first = {
            let mut s = self.lock();
            let first = !s.cast_available;
            s.cast_available = true;
            refresh(&mut s);
            first
        };
        if first {
            spawn_monitor(self, ctx);
        }
        ctx.request_repaint();
    }
}

/// Install the link a program normally gets: the real sender (a phone build without the `cast`
/// feature gets none), or the pretend one for the demo system.
pub(crate) fn install_default(b: &Backend, ctx: &Waker, demo: bool) {
    if demo {
        b.set_cast_link(ctx, Arc::new(DemoLink::default()));
        return;
    }
    #[cfg(feature = "cast")]
    {
        b.set_cast_link(ctx, Arc::new(crate::cast::session::NetLink));
        // Switched on in an earlier run: look for the devices again.
        if b.lock().config.cast_play {
            start_discovery(b, ctx);
        }
    }
    #[cfg(not(feature = "cast"))]
    let _ = (b, ctx);
}

// ---------- the demo system ----------

/// Pretend Cast devices: they take anything, and time passes as it would.
#[derive(Default)]
pub struct DemoLink {
    pub log: Arc<std::sync::Mutex<Vec<String>>>,
}

impl CastLink for DemoLink {
    fn connect(&self, dev: &Device) -> Result<Arc<dyn CastSession>, String> {
        self.log.lock().unwrap().push(format!("connect {}", dev.name));
        Ok(Arc::new(DemoSession { name: dev.name.clone(), log: self.log.clone(), inner: Default::default() }))
    }
}

#[derive(Default)]
struct DemoInner {
    player: Player,
    position: f32,
    at: Option<Instant>,
    volume: f32,
    muted: bool,
}

struct DemoSession {
    name: String,
    log: Arc<std::sync::Mutex<Vec<String>>>,
    inner: std::sync::Mutex<DemoInner>,
}

impl DemoSession {
    fn note(&self, what: String) {
        self.log.lock().unwrap().push(format!("{} {}", self.name, what));
    }
    fn pos(i: &DemoInner) -> f32 {
        i.position + if i.player == Player::Playing { i.at.map_or(0.0, |a| a.elapsed().as_secs_f32()) } else { 0.0 }
    }
}

impl CastSession for DemoSession {
    fn load(&self, url: &str, content_type: &str, _: &str, _: &str, _: &str, _: bool) -> Result<(), String> {
        self.note(format!("load {url} {content_type}"));
        let mut i = self.inner.lock().unwrap();
        *i = DemoInner { player: Player::Playing, position: 0.0, at: Some(Instant::now()), volume: i.volume, muted: i.muted };
        Ok(())
    }
    fn play(&self) -> Result<(), String> {
        self.note("play".into());
        let mut i = self.inner.lock().unwrap();
        if i.player == Player::Paused {
            i.player = Player::Playing;
            i.at = Some(Instant::now());
        }
        Ok(())
    }
    fn pause(&self) -> Result<(), String> {
        self.note("pause".into());
        let mut i = self.inner.lock().unwrap();
        if i.player == Player::Playing {
            i.position = Self::pos(&i);
            i.player = Player::Paused;
        }
        Ok(())
    }
    fn seek(&self, secs: f32) -> Result<(), String> {
        self.note(format!("seek {secs}"));
        let mut i = self.inner.lock().unwrap();
        i.position = secs;
        i.at = Some(Instant::now());
        Ok(())
    }
    fn stop(&self) {
        self.note("stop".into());
        self.inner.lock().unwrap().player = Player::Idle;
    }
    fn set_volume(&self, level: f32, muted: bool) -> Result<(), String> {
        self.note(format!("volume {level:.2} {muted}"));
        let mut i = self.inner.lock().unwrap();
        i.volume = level;
        i.muted = muted;
        Ok(())
    }
    fn status(&self) -> SessionStatus {
        let i = self.inner.lock().unwrap();
        SessionStatus { player: i.player, position: Self::pos(&i), volume: Some((if i.volume == 0.0 && !i.muted { 0.3 } else { i.volume }, i.muted)), ..Default::default() }
    }
    fn close(&self) {
        self.note("close".into());
    }
}

/// The devices and what they are playing, for tests and the assistant link.
pub fn playing_on(s: &AppState) -> HashMap<String, String> {
    s.cast.iter().flat_map(|h| h.groups.iter()).filter(|g| g.now.transport != Transport::Stopped).map(|g| (g.id.clone(), g.now.title.clone())).collect()
}

#[cfg(test)]
mod unit {
    use super::*;
    use crate::test_support::{demo_backend, wait_for};
    use std::sync::Mutex;

    /// A pretend Cast device that records what it was asked and can be told what to say.
    #[derive(Default)]
    struct Fake {
        log: Mutex<Vec<String>>,
        refuse: Mutex<Vec<String>>,
        status: Mutex<SessionStatus>,
        connects: Mutex<Vec<String>>,
        refuse_connect: Mutex<bool>,
    }
    struct FakeSession(Arc<Fake>);
    impl CastLink for Arc<Fake> {
        fn connect(&self, dev: &Device) -> Result<Arc<dyn CastSession>, String> {
            self.connects.lock().unwrap().push(dev.name.clone());
            if *self.refuse_connect.lock().unwrap() {
                return Err(format!("Couldn't reach {}: nobody home", dev.name));
            }
            Ok(Arc::new(FakeSession(self.clone())))
        }
    }
    impl CastSession for FakeSession {
        fn load(&self, url: &str, ct: &str, title: &str, _: &str, _: &str, live: bool) -> Result<(), String> {
            self.0.log.lock().unwrap().push(format!("load {url} {ct} {title} {}", if live { "live" } else { "file" }));
            if self.0.refuse.lock().unwrap().iter().any(|r| url.starts_with(r.as_str())) {
                return Err("refused".into());
            }
            Ok(())
        }
        fn play(&self) -> Result<(), String> {
            self.0.log.lock().unwrap().push("play".into());
            Ok(())
        }
        fn pause(&self) -> Result<(), String> {
            self.0.log.lock().unwrap().push("pause".into());
            Ok(())
        }
        fn seek(&self, secs: f32) -> Result<(), String> {
            self.0.log.lock().unwrap().push(format!("seek {secs}"));
            Ok(())
        }
        fn stop(&self) {
            self.0.log.lock().unwrap().push("stop".into());
        }
        fn set_volume(&self, level: f32, muted: bool) -> Result<(), String> {
            self.0.log.lock().unwrap().push(format!("volume {level:.2} {muted}"));
            Ok(())
        }
        fn status(&self) -> SessionStatus {
            self.0.status.lock().unwrap().clone()
        }
        fn close(&self) {
            self.0.log.lock().unwrap().push("close".into());
        }
    }

    fn kitchen() -> String {
        room_id("demo-kitchen-display")
    }
    fn study() -> String {
        room_id("demo-study-speaker")
    }

    fn ready() -> (Backend, Arc<Fake>) {
        let b = demo_backend();
        let fake = Arc::new(Fake::default());
        *fake.status.lock().unwrap() = SessionStatus { volume: Some((0.35, false)), ..Default::default() };
        b.lock().config.cast_play = true;
        b.set_cast_link(&Waker::none(), Arc::new(fake.clone()));
        assert!(b.lock().cast.is_some());
        (b, fake)
    }

    fn state(b: &Backend, gid: &str) -> Transport {
        b.lock().find_group(gid).map(|(_, g)| g.now.transport).unwrap_or_default()
    }
    fn station(url: &str) -> Item {
        crate::sources::radio::station_item("Test FM", url, "", "", None, "radio")
    }
    fn song(url: &str, title: &str) -> Item {
        Item { uri: url.into(), title: title.into(), class: "object.item.audioItem.musicTrack".into(), duration: 200.0, ..Default::default() }
    }

    #[test]
    fn nothing_is_offered_until_switched_on_and_no_device_is_contacted() {
        let b = demo_backend();
        let fake = Arc::new(Fake::default());
        b.set_cast_link(&Waker::none(), Arc::new(fake.clone()));
        assert!(b.lock().cast.is_none(), "off by default");
        tick(&b, &Waker::none());
        assert!(fake.connects.lock().unwrap().is_empty() && fake.log.lock().unwrap().is_empty());
        b.lock().config.cast_play = true;
        tick(&b, &Waker::none());
        let s = b.lock();
        let names: Vec<_> = s.cast.as_ref().unwrap().rooms.iter().map(|r| r.name.clone()).collect();
        assert_eq!(names, ["Kitchen display", "Study speaker", "Downstairs speakers"]);
        drop(s);
        assert!(fake.connects.lock().unwrap().is_empty(), "showing the devices connects to none of them");
    }

    #[test]
    fn devices_are_rooms_outside_the_speaker_systems() {
        let (b, _) = ready();
        let s = b.lock();
        assert!(s.households.iter().all(|h| h.id != HOUSEHOLD_ID));
        assert!(s.find_group(&kitchen()).is_some() && s.find_room(&study()).is_some());
        assert!(!s.cast_devices.iter().any(|d| d.ip.to_string().starts_with("192.168")), "the demo devices use documentation addresses");
    }

    #[test]
    fn a_station_plays_over_https_then_falls_back_once_and_the_device_volume_is_left_alone() {
        let (b, fake) = ready();
        fake.refuse.lock().unwrap().push("https://".into());
        b.send(Cmd::PlayItem(study(), station("http://radio.example/live.mp3"), PlayHow::Now));
        assert!(wait_for(5, || fake.log.lock().unwrap().len() >= 2 && state(&b, &study()) == Transport::Playing));
        assert_eq!(*fake.log.lock().unwrap(), vec!["load https://radio.example/live.mp3 audio/mpeg Test FM live", "load http://radio.example/live.mp3 audio/mpeg Test FM live"]);
        assert_eq!(fake.connects.lock().unwrap().as_slice(), ["Study speaker"], "only the device that was picked is contacted");
        assert!(!fake.log.lock().unwrap().iter().any(|l| l.starts_with("volume")), "starting never changes the device's volume");
        // Connecting read the device's own volume into the room.
        assert_eq!(b.lock().find_room(&study()).unwrap().1.volume, 35);
        let s = b.lock();
        let (_, g) = s.find_group(&study()).unwrap();
        assert!(g.now.is_stream && g.now.title == "Test FM");
        assert_eq!(playing_on(&s).len(), 1);
    }

    #[test]
    fn a_library_song_stays_on_http_and_gets_its_type_from_its_ending() {
        let (b, fake) = ready();
        b.send(Cmd::PlayItem(kitchen(), song("http://192.168.1.5:52880/t/abc.flac", "Song"), PlayHow::Now));
        assert!(wait_for(5, || !fake.log.lock().unwrap().is_empty()));
        assert_eq!(*fake.log.lock().unwrap(), vec!["load http://192.168.1.5:52880/t/abc.flac audio/flac Song file"]);
        assert_eq!(content_type("https://x.example/a.MP3?t=1"), "audio/mpeg");
        assert_eq!(content_type("https://x.example/a.m4a"), "audio/mp4");
        assert_eq!(content_type("https://x.example/a.ogg"), "audio/ogg");
        assert_eq!(content_type("https://x.example/stream"), "audio/mpeg");
        assert_eq!(content_type("https://x.example/v/live.m3u8"), "application/x-mpegURL");
    }

    #[test]
    fn an_address_only_this_computer_can_reach_is_refused_in_words() {
        let (b, fake) = ready();
        for u in ["http://127.0.0.1:52880/t/a.mp3", "http://localhost/a.mp3", "http://[::1]:80/a.mp3"] {
            let seq = b.send(Cmd::PlayItem(study(), song(u, "Mine"), PlayHow::Now));
            assert!(wait_for(5, || b.lock().toasts.iter().any(|t| t.text.contains("only reachable from this computer"))), "{u}");
            assert!(wait_for(5, || b.lock().done_seq >= seq));
            b.lock().toasts.clear();
        }
        assert!(fake.log.lock().unwrap().is_empty());
        assert_eq!(state(&b, &study()), Transport::Stopped);
    }

    #[test]
    fn what_only_a_sonos_speaker_can_play_is_refused_before_any_device_is_contacted() {
        let (b, fake) = ready();
        let spotify = Item { uri: "x-sonos-spotify:spotify%3atrack%3a1?sid=9&flags=8232&sn=1".into(), title: "A song".into(), ..Default::default() };
        let seq = b.send(Cmd::PlayItem(study(), spotify, PlayHow::Now));
        assert!(wait_for(5, || b.lock().done_seq >= seq));
        assert!(b.lock().errors.iter().any(|(n, e)| *n == seq && e.contains("Sonos speakers")));
        assert!(fake.log.lock().unwrap().is_empty() && fake.connects.lock().unwrap().is_empty());
    }

    #[test]
    fn a_device_that_cant_be_reached_says_so_and_stays_stopped() {
        let (b, fake) = ready();
        *fake.refuse_connect.lock().unwrap() = true;
        b.send(Cmd::PlayItem(study(), station("https://radio.example/live"), PlayHow::Now));
        assert!(wait_for(5, || b.lock().toasts.iter().any(|t| t.text.contains("Couldn't reach Study speaker"))));
        assert_eq!(state(&b, &study()), Transport::Stopped);
    }

    #[test]
    fn pause_play_and_seek_reach_the_device_and_a_station_lets_go_when_paused() {
        let (b, fake) = ready();
        b.send(Cmd::PlayItem(study(), song("https://cdn.example/ep1.mp3", "Episode"), PlayHow::Now));
        assert!(wait_for(5, || state(&b, &study()) == Transport::Playing && !fake.log.lock().unwrap().is_empty()));
        b.send(Cmd::Pause(study()));
        assert!(wait_for(5, || state(&b, &study()) == Transport::Paused));
        b.send(Cmd::Play(study()));
        assert!(wait_for(5, || state(&b, &study()) == Transport::Playing));
        let seq = b.send(Cmd::Seek(study(), 61.0));
        assert!(wait_for(5, || b.lock().done_seq >= seq));
        let log = fake.log.lock().unwrap().clone();
        assert!(log.iter().any(|l| l == "pause") && log.iter().any(|l| l == "play") && log.iter().any(|l| l == "seek 61"), "{log:?}");

        fake.log.lock().unwrap().clear();
        b.send(Cmd::PlayItem(study(), station("https://radio.example/live"), PlayHow::Now));
        assert!(wait_for(5, || fake.log.lock().unwrap().iter().any(|l| l.starts_with("load"))));
        b.send(Cmd::Pause(study()));
        assert!(wait_for(5, || fake.log.lock().unwrap().iter().any(|l| l == "stop")));
        b.send(Cmd::Play(study()));
        assert!(wait_for(5, || fake.log.lock().unwrap().iter().filter(|l| l.starts_with("load")).count() == 2), "joins the station live again");
    }

    #[test]
    fn volume_is_the_devices_own_and_ignores_sonos_limits() {
        let (b, fake) = ready();
        {
            let mut s = b.lock();
            s.config.volume_limits.quiet.enabled = true;
            s.config.volume_limits.quiet.max = 10;
            s.config.volume_limits.quiet.from = 0;
            s.config.volume_limits.quiet.to = 24 * 60 - 1;
        }
        // No connection yet: asking for a volume connects, then sets exactly what was asked.
        let seq = b.send(Cmd::GroupVolume(study(), 80));
        assert!(wait_for(5, || b.lock().done_seq >= seq));
        assert!(wait_for(5, || fake.log.lock().unwrap().iter().any(|l| l == "volume 0.80 false")), "{:?}", fake.log.lock().unwrap());
        assert!(wait_for(5, || b.lock().find_group(&study()).unwrap().1.volume == 80));
        let seq = b.send(Cmd::GroupMute(study(), true));
        assert!(wait_for(5, || b.lock().done_seq >= seq));
        assert!(fake.log.lock().unwrap().iter().any(|l| l == "volume 0.80 true"));
    }

    #[test]
    fn each_device_has_its_own_list_and_the_list_moves_on_when_a_song_ends() {
        let (b, fake) = ready();
        let s1 = song("https://cdn.example/1.mp3", "Song 1");
        let s2 = song("https://cdn.example/2.mp3", "Song 2");
        b.send(Cmd::PlayItems(study(), vec![s1, s2], PlayHow::Now, "Two".into()));
        b.send(Cmd::PlayItem(kitchen(), station("https://radio.example/live"), PlayHow::Now));
        assert!(wait_for(5, || fake.log.lock().unwrap().len() == 2 && state(&b, &study()) == Transport::Playing && state(&b, &kitchen()) == Transport::Playing));
        assert_eq!(b.lock().cast_play[&study()].queue.len(), 2);
        assert_eq!(b.lock().cast_play[&kitchen()].queue.len(), 1);

        // The device says the song finished: on to the next one on that device only.
        fake.log.lock().unwrap().clear();
        *fake.status.lock().unwrap() = SessionStatus { ended: true, ..Default::default() };
        tick(&b, &Waker::none());
        assert!(wait_for(5, || fake.log.lock().unwrap().iter().any(|l| l.contains("Song 2"))), "{:?}", fake.log.lock().unwrap());
        assert_eq!(b.lock().cast_play[&study()].index, 1);
    }

    #[test]
    fn a_broken_connection_or_a_takeover_is_said_and_stops_the_display() {
        let (b, fake) = ready();
        b.send(Cmd::PlayItem(study(), song("https://cdn.example/1.mp3", "Song 1"), PlayHow::Now));
        assert!(wait_for(5, || state(&b, &study()) == Transport::Playing && !fake.log.lock().unwrap().is_empty()));
        std::thread::sleep(Duration::from_millis(100));
        *fake.status.lock().unwrap() = SessionStatus { failed: Some("The connection to Study speaker was lost.".into()), ..Default::default() };
        tick(&b, &Waker::none());
        assert_eq!(state(&b, &study()), Transport::Stopped);
        assert!(b.lock().toasts.iter().any(|t| t.text.contains("connection to Study speaker was lost")));
    }

    #[test]
    fn something_already_playing_on_the_device_shows_and_can_be_paused() {
        let (b, fake) = ready();
        // An earlier run, or another app, left something playing.
        *fake.status.lock().unwrap() = SessionStatus { player: Player::Playing, title: "Groove Salad".into(), live: true, volume: Some((0.1, false)), ..Default::default() };
        assert_eq!(state(&b, &study()), Transport::Stopped);
        b.send(Cmd::Pause(study()));
        assert!(wait_for(5, || state(&b, &study()) == Transport::Paused), "pause on a room that looked stopped reaches the device");
        assert!(fake.log.lock().unwrap().contains(&"pause".to_string()), "{:?}", fake.log.lock().unwrap());
        let g = b.lock().find_group(&study()).unwrap().1.now.clone();
        assert_eq!(g.title, "Groove Salad");
        assert_eq!(b.lock().find_group(&study()).unwrap().1.volume, 10, "the room shows the device's own volume");
        // Nothing was loaded or launched, and the volume was left alone.
        assert!(!fake.log.lock().unwrap().iter().any(|l| l.starts_with("load") || l.starts_with("volume")));
    }

    #[test]
    fn an_idle_device_stays_stopped_when_pause_is_pressed() {
        let (b, fake) = ready();
        b.send(Cmd::Pause(study()));
        assert!(wait_for(5, || !fake.connects.lock().unwrap().is_empty()));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(state(&b, &study()), Transport::Stopped);
        assert!(fake.log.lock().unwrap().is_empty());
    }

    #[test]
    fn pausing_on_the_device_itself_shows_here() {
        let (b, fake) = ready();
        b.send(Cmd::PlayItem(study(), song("https://cdn.example/1.mp3", "Song 1"), PlayHow::Now));
        assert!(wait_for(5, || state(&b, &study()) == Transport::Playing && !fake.log.lock().unwrap().is_empty()));
        std::thread::sleep(Duration::from_millis(100));
        *fake.status.lock().unwrap() = SessionStatus { player: Player::Paused, position: 12.0, ..Default::default() };
        tick(&b, &Waker::none());
        assert_eq!(state(&b, &study()), Transport::Paused);
        assert_eq!(b.lock().find_group(&study()).unwrap().1.now.position, 12.0);
    }

    #[test]
    fn commands_that_make_no_sense_here_say_so() {
        let (b, _) = ready();
        for cmd in
            [Cmd::SetGroupMembers(study(), vec![]), Cmd::MovePlayback("D-LIVING".into(), study()), Cmd::SleepTimer(study(), Some(10)), Cmd::SetPlayMode(study(), true, Repeat::All)]
        {
            let seq = b.send(cmd);
            assert!(wait_for(5, || b.lock().done_seq >= seq));
            assert!(b.lock().errors.iter().any(|(n, _)| *n == seq));
        }
    }

    #[test]
    fn switching_off_lets_every_device_go_and_removes_the_rooms() {
        let (b, fake) = ready();
        b.send(Cmd::PlayItem(study(), station("https://radio.example/live"), PlayHow::Now));
        assert!(wait_for(5, || state(&b, &study()) == Transport::Playing && !fake.log.lock().unwrap().is_empty()));
        b.lock().selected_group = Some(study());
        set_switch(&b, &Waker::none(), false);
        assert!(b.lock().cast.is_none() && !b.lock().config.cast_play);
        assert!(fake.log.lock().unwrap().iter().any(|l| l == "close"));
        assert!(b.lock().selected_group.as_deref().is_none_or(|g| !is_cast(g)));
    }

    #[test]
    fn speakers_are_unaffected() {
        let (b, fake) = ready();
        let g = b.lock().households[0].groups[0].id.clone();
        let seq = b.send(Cmd::Pause(g));
        assert!(wait_for(5, || b.lock().done_seq >= seq));
        assert!(fake.log.lock().unwrap().is_empty() && fake.connects.lock().unwrap().is_empty());
    }
}
