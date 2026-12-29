//! The actions this app performs on a speaker. Same calls for S1 and S2 systems.

use std::time::Instant;

use super::soap::{call, ALARM_CLOCK, AV_TRANSPORT, CONTENT_DIRECTORY, DEVICE_PROPS, GROUP_RENDERING, RENDERING};
use super::{didl, soap};
use crate::model::{model_has_height, model_is_soundbar, parse_play_mode, Alarm, Item, NowPlaying, Repeat, RoomSettings, SoundKind, System, Transport};

type R<T> = Result<T, String>;

fn base(ip: &str) -> String {
    format!("http://{ip}:1400")
}

fn avt(ip: &str, action: &str, extra: &[(&str, &str)]) -> R<std::collections::HashMap<String, String>> {
    let mut args = vec![("InstanceID", "0")];
    args.extend_from_slice(extra);
    call(ip, AV_TRANSPORT, action, &args)
}

pub struct GroupPoll {
    pub now: NowPlaying,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub crossfade: Option<bool>,
    pub volume: Option<u8>,
    pub muted: Option<bool>,
    pub sleep_left: Option<u32>,
    /// An alarm is ringing in this group (`None`: not asked this time).
    pub alarm_ringing: Option<bool>,
}

pub fn poll_group(ip: &str, full: bool) -> R<GroupPoll> {
    let t = avt(ip, "GetTransportInfo", &[])?;
    let transport = match t.get("CurrentTransportState").map(String::as_str) {
        Some("PLAYING") => Transport::Playing,
        Some("PAUSED_PLAYBACK") => Transport::Paused,
        Some("TRANSITIONING") => Transport::Transitioning,
        _ => Transport::Stopped,
    };
    let p = avt(ip, "GetPositionInfo", &[])?;
    let m = avt(ip, "GetMediaInfo", &[]).unwrap_or_default();
    let b = base(ip);
    let track = p.get("TrackMetaData").and_then(|x| didl::parse_one(x, &b));
    let media = m.get("CurrentURIMetaData").and_then(|x| didl::parse_one(x, &b));
    let current_uri = m.get("CurrentURI").cloned().unwrap_or_default();
    let track_uri = p.get("TrackURI").cloned().unwrap_or_default();

    let mut now = NowPlaying {
        transport,
        duration: p.get("TrackDuration").map(|d| didl::parse_time(d)).unwrap_or(0.0),
        position: p.get("RelTime").map(|d| didl::parse_time(d)).unwrap_or(0.0),
        stamp: Some(Instant::now()),
        track_no: p.get("Track").and_then(|x| x.parse().ok()).unwrap_or(0),
        ..Default::default()
    };
    if let Some(tr) = &track {
        now.title = tr.title.clone();
        now.artist = tr.artist.clone();
        now.album = tr.album.clone();
        now.art = tr.art.clone();
    }
    let uri = if current_uri.is_empty() { track_uri.clone() } else { current_uri.clone() };
    now.source = if uri.starts_with("x-rincon-queue:") {
        "Queue".into()
    } else if uri.starts_with("x-rincon-stream:") {
        "Line-In".into()
    } else if uri.starts_with("x-sonos-htastream:") {
        "TV".into()
    } else if uri.is_empty() {
        String::new()
    } else {
        media.as_ref().map(|x| x.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| "Radio".into())
    };
    now.is_stream = !uri.starts_with("x-rincon-queue:") && !uri.is_empty();
    now.uri = track_uri.clone();
    now.media_uri = current_uri.clone();
    now.media_meta = m.get("CurrentURIMetaData").cloned().filter(|x| x != "NOT_IMPLEMENTED").unwrap_or_default();
    now.track_meta = p.get("TrackMetaData").cloned().filter(|x| x != "NOT_IMPLEMENTED").unwrap_or_default();
    if now.is_stream && now.title.is_empty() {
        now.title = now.source.clone();
    }
    if now.art.is_none() {
        now.art = media.as_ref().and_then(|x| x.art.clone());
    }
    if now.title.starts_with("x-sonosapi") || now.title.starts_with("ZPSTR_") || (now.is_stream && looks_like_stream_id(&now.title)) {
        now.title = now.source.clone();
    }
    // Stations sometimes report their internal address as the album; show the station instead.
    let looks_like_address = |s: &str| s.starts_with("x-") || s.contains("://") || s.contains("~~") || (s.contains(':') && !s.contains(' '));
    if looks_like_address(&now.album) {
        now.album = media.as_ref().map(|m| m.title.clone()).filter(|t| !t.is_empty() && !looks_like_address(t)).unwrap_or_default();
    }

    let s = avt(ip, "GetTransportSettings", &[]).unwrap_or_default();
    let (shuffle, repeat) = parse_play_mode(s.get("PlayMode").map(String::as_str).unwrap_or("NORMAL"));
    let mut out = GroupPoll { now, shuffle, repeat, crossfade: None, volume: None, muted: None, sleep_left: None, alarm_ringing: None };
    if full {
        out.crossfade = avt(ip, "GetCrossfadeMode", &[]).ok().and_then(|c| c.get("CrossfadeMode").map(|v| v == "1"));
        out.volume = call(ip, GROUP_RENDERING, "GetGroupVolume", &[("InstanceID", "0")]).ok().and_then(|v| v.get("CurrentVolume").and_then(|x| x.parse().ok()));
        out.muted = call(ip, GROUP_RENDERING, "GetGroupMute", &[("InstanceID", "0")]).ok().and_then(|v| v.get("CurrentMute").map(|x| x == "1"));
        out.sleep_left = avt(ip, "GetRemainingSleepTimerDuration", &[])
            .ok()
            .and_then(|v| v.get("RemainingSleepTimerDuration").cloned())
            .filter(|v| !v.is_empty())
            .map(|v| didl::parse_time(&v) as u32);
    }
    // Every poll asks, full or not: the *Snooze* strip must appear for a room nobody is looking at.
    // An alarm can only be ringing while the group plays, so the extra request is made only then.
    out.alarm_ringing = Some(may_be_ringing(&out.now.transport) && alarm_is_ringing(ip));
    Ok(out)
}

/// A station's internal name such as `bbc_radio_fourfm` or `bbc_radio_fourfm-audio=320000.norewind`:
/// lower-case letters, digits and `_ - . =` with an underscore or an equals sign in it, and no
/// spaces. Real titles don't look like that, so a stream that reports one is shown under its
/// station name instead.
pub(crate) fn looks_like_stream_id(s: &str) -> bool {
    s.len() >= 6 && (s.contains('_') || s.contains('=')) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-.=".contains(c))
}

/// Whether an alarm is ringing: the speaker answers with the alarm's id; with none ringing it
/// answers with an error (800, seen on real S1 and S2 speakers).
/// An alarm can only be ringing while the group is playing (or just starting to).
pub(crate) fn may_be_ringing(t: &Transport) -> bool {
    matches!(t, Transport::Playing | Transport::Transitioning)
}

pub fn alarm_is_ringing(ip: &str) -> bool {
    avt(ip, "GetRunningAlarmProperties", &[]).ok().and_then(|r| r.get("AlarmID").cloned()).is_some_and(|id| !id.trim().is_empty())
}

/// `00:10:00` for ten minutes: how the speaker wants a snooze length.
pub(crate) fn snooze_length(minutes: u32) -> String {
    format!("{:02}:{:02}:00", minutes / 60, minutes % 60)
}

/// Silence the ringing alarm and have it ring again after `minutes`.
pub fn snooze_alarm(ip: &str, minutes: u32) -> R<()> {
    avt(ip, "SnoozeAlarm", &[("Duration", &snooze_length(minutes))]).map(|_| ())
}

pub fn volume(ip: &str) -> R<(u8, bool)> {
    let v = call(ip, RENDERING, "GetVolume", &[("InstanceID", "0"), ("Channel", "Master")])?;
    let m = call(ip, RENDERING, "GetMute", &[("InstanceID", "0"), ("Channel", "Master")])?;
    Ok((v.get("CurrentVolume").and_then(|x| x.parse().ok()).unwrap_or(0), m.get("CurrentMute").is_some_and(|x| x == "1")))
}

pub fn play(ip: &str) -> R<()> {
    avt(ip, "Play", &[("Speed", "1")]).map(|_| ())
}
pub fn pause(ip: &str) -> R<()> {
    avt(ip, "Pause", &[]).or_else(|_| avt(ip, "Stop", &[])).map(|_| ())
}
pub fn next(ip: &str) -> R<()> {
    avt(ip, "Next", &[]).map(|_| ())
}
pub fn previous(ip: &str) -> R<()> {
    avt(ip, "Previous", &[]).map(|_| ())
}
pub fn seek(ip: &str, secs: f32) -> R<()> {
    avt(ip, "Seek", &[("Unit", "REL_TIME"), ("Target", &didl::format_hms(secs))]).map(|_| ())
}
pub fn set_play_mode(ip: &str, mode: &str) -> R<()> {
    avt(ip, "SetPlayMode", &[("NewPlayMode", mode)]).map(|_| ())
}
pub fn set_crossfade(ip: &str, on: bool) -> R<()> {
    avt(ip, "SetCrossfadeMode", &[("CrossfadeMode", if on { "1" } else { "0" })]).map(|_| ())
}
pub fn set_group_volume(ip: &str, v: u8) -> R<()> {
    let _ = call(ip, GROUP_RENDERING, "SnapshotGroupVolume", &[("InstanceID", "0")]);
    call(ip, GROUP_RENDERING, "SetGroupVolume", &[("InstanceID", "0"), ("DesiredVolume", &v.to_string())]).map(|_| ())
}
pub fn set_group_mute(ip: &str, m: bool) -> R<()> {
    call(ip, GROUP_RENDERING, "SetGroupMute", &[("InstanceID", "0"), ("DesiredMute", if m { "1" } else { "0" })]).map(|_| ())
}
pub fn set_volume(ip: &str, v: u8) -> R<()> {
    call(ip, RENDERING, "SetVolume", &[("InstanceID", "0"), ("Channel", "Master"), ("DesiredVolume", &v.to_string())]).map(|_| ())
}
pub fn set_mute(ip: &str, m: bool) -> R<()> {
    call(ip, RENDERING, "SetMute", &[("InstanceID", "0"), ("Channel", "Master"), ("DesiredMute", if m { "1" } else { "0" })]).map(|_| ())
}

pub fn browse(ip: &str, object_id: &str) -> R<Vec<Item>> {
    let b = base(ip);
    let mut items = vec![];
    let mut start = 0usize;
    loop {
        let reply = call(
            ip,
            CONTENT_DIRECTORY,
            "Browse",
            &[
                ("ObjectID", object_id),
                ("BrowseFlag", "BrowseDirectChildren"),
                ("Filter", "*"),
                ("StartingIndex", &start.to_string()),
                ("RequestedCount", "200"),
                ("SortCriteria", ""),
            ],
        )?;
        let page = didl::parse(reply.get("Result").map(String::as_str).unwrap_or(""), &b);
        let returned: usize = reply.get("NumberReturned").and_then(|x| x.parse().ok()).unwrap_or(page.len());
        let total: usize = reply.get("TotalMatches").and_then(|x| x.parse().ok()).unwrap_or(0);
        items.extend(page);
        start += returned;
        if returned == 0 || start >= total || start >= 1000 {
            break;
        }
    }
    Ok(items)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayHow {
    Now,
    Next,
    End,
    Replace,
}

fn queue_uri(coordinator: &str) -> String {
    format!("x-rincon-queue:{coordinator}#0")
}

pub fn play_item(ip: &str, coordinator: &str, item: &Item, how: PlayHow) -> R<()> {
    let meta = didl::metadata_for(item);
    if item.is_stream() {
        avt(ip, "SetAVTransportURI", &[("CurrentURI", &item.uri), ("CurrentURIMetaData", &meta)])?;
        return play(ip);
    }
    if item.uri.is_empty() {
        return Err(format!("“{}” can't be played directly", item.title));
    }
    let current_track: u32 = avt(ip, "GetPositionInfo", &[]).ok().and_then(|p| p.get("Track").and_then(|x| x.parse().ok())).unwrap_or(0);
    if how == PlayHow::Replace {
        avt(ip, "RemoveAllTracksFromQueue", &[])?;
    }
    let (position, as_next) = match how {
        PlayHow::Now | PlayHow::Next => ((current_track + 1).to_string(), "1"),
        PlayHow::End | PlayHow::Replace => ("0".to_string(), "0"),
    };
    let reply =
        avt(ip, "AddURIToQueue", &[("EnqueuedURI", &item.uri), ("EnqueuedURIMetaData", &meta), ("DesiredFirstTrackNumberEnqueued", &position), ("EnqueueAsNext", as_next)])?;
    if matches!(how, PlayHow::Now | PlayHow::Replace) {
        let first: u32 = reply.get("FirstTrackNumberEnqueued").and_then(|x| x.parse().ok()).unwrap_or(1);
        avt(ip, "SetAVTransportURI", &[("CurrentURI", &queue_uri(coordinator)), ("CurrentURIMetaData", "")])?;
        avt(ip, "Seek", &[("Unit", "TRACK_NR"), ("Target", &first.max(1).to_string())])?;
        play(ip)?;
    }
    Ok(())
}

/// Put several songs from another source into the queue in one go.
pub fn enqueue_many(ip: &str, coordinator: &str, items: &[Item], how: PlayHow) -> R<()> {
    if items.is_empty() {
        return Err("Nothing to play".into());
    }
    if items.len() == 1 && items[0].is_stream() {
        return play_item(ip, coordinator, &items[0], PlayHow::Now);
    }
    let current_track: u32 = avt(ip, "GetPositionInfo", &[]).ok().and_then(|p| p.get("Track").and_then(|x| x.parse().ok())).unwrap_or(0);
    if how == PlayHow::Replace {
        avt(ip, "RemoveAllTracksFromQueue", &[])?;
    }
    let mut position = match how {
        PlayHow::Now | PlayHow::Next => current_track + 1,
        PlayHow::End | PlayHow::Replace => 0,
    };
    let mut first: Option<u32> = None;
    let queueable: Vec<&Item> = items.iter().filter(|i| !i.uri.is_empty() && !i.is_stream()).collect();
    for run in queue_runs(&queueable) {
        let one_by_one = |songs: &[&Item], position: &mut u32, first: &mut Option<u32>| -> R<()> {
            for item in songs {
                let reply = add_to_queue(ip, item, *position)?;
                first.get_or_insert(reply);
                if *position > 0 {
                    *position += 1;
                }
            }
            Ok(())
        };
        match run {
            Run::Single(item) => one_by_one(&[item], &mut position, &mut first)?,
            Run::Batch(songs) => match add_many_to_queue(ip, &songs, position) {
                Ok((n, added)) => {
                    first.get_or_insert(n);
                    if position > 0 {
                        position += added;
                    }
                }
                // A speaker that doesn't take the batch: the same songs, one at a time.
                Err(_) => one_by_one(&songs, &mut position, &mut first)?,
            },
        }
    }
    if matches!(how, PlayHow::Now | PlayHow::Replace) {
        avt(ip, "SetAVTransportURI", &[("CurrentURI", &queue_uri(coordinator)), ("CurrentURIMetaData", "")])?;
        avt(ip, "Seek", &[("Unit", "TRACK_NR"), ("Target", &first.unwrap_or(1).max(1).to_string())])?;
        play(ip)?;
    }
    Ok(())
}

/// The most songs sent to the speaker in one go.
const BATCH: usize = 16;

/// How to send some songs: several at once, or one alone.
#[derive(Debug, PartialEq)]
pub(crate) enum Run<'a> {
    Batch(Vec<&'a Item>),
    Single(&'a Item),
}

/// Group songs, in order, into runs of up to `BATCH`. A song whose address has a space in it
/// can't ride in a batch (the addresses are separated by spaces), so it goes alone.
pub(crate) fn queue_runs<'a>(songs: &[&'a Item]) -> Vec<Run<'a>> {
    let mut runs: Vec<Run> = vec![];
    let mut batch: Vec<&Item> = vec![];
    fn flush<'a>(runs: &mut Vec<Run<'a>>, batch: &mut Vec<&'a Item>) {
        match batch.len() {
            0 => {}
            1 => runs.push(Run::Single(batch[0])),
            _ => runs.push(Run::Batch(std::mem::take(batch))),
        }
        batch.clear();
    }
    for &song in songs {
        if song.uri.contains(char::is_whitespace) {
            flush(&mut runs, &mut batch);
            runs.push(Run::Single(song));
            continue;
        }
        batch.push(song);
        if batch.len() == BATCH {
            flush(&mut runs, &mut batch);
        }
    }
    flush(&mut runs, &mut batch);
    runs
}

/// Add one song to the queue at `position` (0: the end). Returns the number it was given.
fn add_to_queue(ip: &str, item: &Item, position: u32) -> R<u32> {
    let meta = didl::metadata_for(item);
    let reply = avt(
        ip,
        "AddURIToQueue",
        &[
            ("EnqueuedURI", &item.uri),
            ("EnqueuedURIMetaData", &meta),
            ("DesiredFirstTrackNumberEnqueued", &position.to_string()),
            ("EnqueueAsNext", if position > 0 { "1" } else { "0" }),
        ],
    )?;
    Ok(reply.get("FirstTrackNumberEnqueued").and_then(|x| x.parse().ok()).unwrap_or(1))
}

/// Add several songs in one request. Returns the number the first was given and how many were added.
fn add_many_to_queue(ip: &str, songs: &[&Item], position: u32) -> R<(u32, u32)> {
    let uris = songs.iter().map(|s| s.uri.as_str()).collect::<Vec<_>>().join(" ");
    let metas = songs.iter().map(|s| didl::metadata_for(s)).collect::<Vec<_>>().join(" ");
    let reply = avt(
        ip,
        "AddMultipleURIsToQueue",
        &[
            ("UpdateID", "0"),
            ("NumberOfURIs", &songs.len().to_string()),
            ("EnqueuedURIs", &uris),
            ("EnqueuedURIsMetaData", &metas),
            ("ContainerURI", ""),
            ("ContainerMetaData", ""),
            ("DesiredFirstTrackNumberEnqueued", &position.to_string()),
            ("EnqueueAsNext", if position > 0 { "1" } else { "0" }),
        ],
    )?;
    let first = reply.get("FirstTrackNumberEnqueued").and_then(|x| x.parse().ok()).unwrap_or(1);
    let added = reply.get("NumTracksAdded").and_then(|x| x.parse().ok()).unwrap_or(songs.len() as u32);
    Ok((first, added))
}

/// Take `count` songs out of the queue in one request, starting at `index` (0-based). A
/// speaker that doesn't take the range gets them removed one at a time, last first, so the
/// numbers of the others don't shift under us.
pub fn remove_range_from_queue(ip: &str, index: usize, count: usize) -> R<()> {
    if count == 0 {
        return Ok(());
    }
    if count == 1 {
        return remove_from_queue(ip, index);
    }
    let range = avt(ip, "RemoveTrackRangeFromQueue", &[("UpdateID", "0"), ("StartingIndex", &(index + 1).to_string()), ("NumberOfTracks", &count.to_string())]);
    if range.is_ok() {
        return Ok(());
    }
    for i in (index..index + count).rev() {
        remove_from_queue(ip, i)?;
    }
    Ok(())
}

pub fn queue(ip: &str) -> R<Vec<Item>> {
    browse(ip, "Q:0")
}

pub fn play_queue_index(ip: &str, coordinator: &str, index: usize) -> R<()> {
    avt(ip, "SetAVTransportURI", &[("CurrentURI", &queue_uri(coordinator)), ("CurrentURIMetaData", "")])?;
    avt(ip, "Seek", &[("Unit", "TRACK_NR"), ("Target", &(index + 1).to_string())])?;
    play(ip)
}

pub fn remove_from_queue(ip: &str, index: usize) -> R<()> {
    avt(ip, "RemoveTrackFromQueue", &[("ObjectID", &format!("Q:0/{}", index + 1)), ("UpdateID", "0")]).map(|_| ())
}

pub fn move_in_queue(ip: &str, from: usize, to: usize) -> R<()> {
    let insert_before = if to > from { to + 2 } else { to + 1 };
    avt(ip, "ReorderTracksInQueue", &[("StartingIndex", &(from + 1).to_string()), ("NumberOfTracks", "1"), ("InsertBefore", &insert_before.to_string()), ("UpdateID", "0")])
        .map(|_| ())
}

pub fn clear_queue(ip: &str) -> R<()> {
    avt(ip, "RemoveAllTracksFromQueue", &[]).map(|_| ())
}

/// Save an item to the system's Favorites (kept on the speakers, shared with every controller).
pub fn add_favorite(ip: &str, item: &Item) -> R<()> {
    use super::soap::escape;
    if item.uri.is_empty() {
        return Err(format!("“{}” can't be a favorite", item.title));
    }
    let scheme = item.uri.split(':').next().unwrap_or("http");
    let protocol = if item.uri.starts_with("http") { "http-get:*:*:*".to_string() } else { format!("{scheme}:*:*:*") };
    let description = if item.description.is_empty() { item.subtitle() } else { item.description.clone() };
    let art = item.art.as_ref().filter(|a| a.starts_with("http")).map(|a| format!("<upnp:albumArtURI>{}</upnp:albumArtURI>", escape(a))).unwrap_or_default();
    let elements = format!(
        "<DIDL-Lite xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\" \
xmlns:r=\"urn:schemas-rinconnetworks-com:metadata-1-0/\" xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\">\
<item id=\"\" parentID=\"FV:2\" restricted=\"false\"><dc:title>{}</dc:title><upnp:class>object.itemobject.item.sonos-favorite</upnp:class>\
<r:ordinal>0</r:ordinal><res protocolInfo=\"{protocol}\">{}</res>{art}<r:type>instantPlay</r:type><r:description>{}</r:description>\
<r:resMD>{}</r:resMD></item></DIDL-Lite>",
        escape(&item.title),
        escape(&item.uri),
        escape(&description),
        escape(&didl::metadata_for(item))
    );
    call(ip, CONTENT_DIRECTORY, "CreateObject", &[("ContainerID", "FV:2"), ("Elements", &elements)]).map(|_| ())
}

pub fn remove_favorite(ip: &str, id: &str) -> R<()> {
    call(ip, CONTENT_DIRECTORY, "DestroyObject", &[("ObjectID", id)]).map(|_| ())
}

/// Every saved playlist with its songs (for a backup). Songs past the first 1000 aren't read.
pub fn playlists_with_tracks(ip: &str) -> R<Vec<crate::backup::PlaylistBackup>> {
    let mut out = vec![];
    for p in browse(ip, "SQ:")? {
        let mut tracks = browse(ip, &p.id)?;
        // Songs from a computer's music folders reach the speakers with only an address; give them
        // back the titles and artists this app remembers, as the Playlists page does.
        crate::sources::memory::enrich(&mut tracks);
        out.push(crate::backup::PlaylistBackup { title: p.title, tracks });
    }
    Ok(out)
}

/// Make a new saved playlist from `tracks` without touching what's playing: create it with the
/// first song, then add the rest. (Action names as in the speakers' AVTransport service;
/// not yet tried against real speakers.)
pub fn create_playlist(ip: &str, title: &str, tracks: &[Item]) -> R<()> {
    let Some(first) = tracks.first() else { return Err("a playlist needs at least one song".into()) };
    let made = avt(ip, "CreateSavedQueue", &[("Title", title), ("EnqueuedURI", &first.uri), ("EnqueuedURIMetaData", &didl::metadata_for(first))])?;
    let id = made.get("AssignedObjectID").cloned().filter(|i| !i.is_empty()).ok_or("the speaker didn't say where the playlist went")?;
    let mut update: u64 = made.get("NewUpdateID").and_then(|u| u.parse().ok()).unwrap_or(0);
    for t in &tracks[1..] {
        let r = avt(
            ip,
            "AddURIToSavedQueue",
            &[("ObjectID", &id), ("UpdateID", &update.to_string()), ("EnqueuedURI", &t.uri), ("EnqueuedURIMetaData", &didl::metadata_for(t)), ("AddAtIndex", "4294967295")],
        )?;
        update = r.get("NewUpdateID").and_then(|u| u.parse().ok()).unwrap_or(update);
    }
    Ok(())
}

pub fn save_queue(ip: &str, title: &str) -> R<()> {
    avt(ip, "SaveQueue", &[("Title", title), ("ObjectID", "")]).map(|_| ())
}

pub fn join(member_ip: &str, coordinator: &str) -> R<()> {
    avt(member_ip, "SetAVTransportURI", &[("CurrentURI", &format!("x-rincon:{coordinator}")), ("CurrentURIMetaData", "")]).map(|_| ())
}

pub fn leave(member_ip: &str) -> R<()> {
    avt(member_ip, "BecomeCoordinatorOfStandaloneGroup", &[]).map(|_| ())
}

pub fn play_line_in(ip: &str, source_uuid: &str) -> R<()> {
    avt(ip, "SetAVTransportURI", &[("CurrentURI", &format!("x-rincon-stream:{source_uuid}")), ("CurrentURIMetaData", "")])?;
    play(ip)
}

pub fn play_tv(ip: &str, source_uuid: &str) -> R<()> {
    avt(ip, "SetAVTransportURI", &[("CurrentURI", &format!("x-sonos-htastream:{source_uuid}:spdif")), ("CurrentURIMetaData", "")])?;
    play(ip)
}

pub fn sleep_timer(ip: &str, minutes: Option<u32>) -> R<()> {
    let value = minutes.map(|m| didl::format_hms(m as f32 * 60.0)).unwrap_or_default();
    avt(ip, "ConfigureSleepTimer", &[("NewSleepTimerDuration", &value)]).map(|_| ())
}

/// What is bonded to a room: a sub, rear surrounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bonded {
    pub sub: bool,
    pub surrounds: bool,
    /// One of a stereo pair (the room has a left and a right speaker, so it has a balance).
    pub pair: bool,
}

/// What the room `uuid` has bonded to it, read from its entry in a `GetZoneGroupState` reply. A
/// home-theatre room lists its satellites in `HTSatChanMapSet`, like
/// `RINCON_A:LF,RF;RINCON_B:SW;RINCON_C:LR;RINCON_D:RR` (a sub is `SW`, the rear speakers `LR` and `RR`).
pub fn parse_bonded(state: &str, uuid: &str) -> Bonded {
    let Ok(doc) = roxmltree::Document::parse(state) else { return Bonded::default() };
    let Some(member) = doc.descendants().find(|n| n.tag_name().name() == "ZoneGroupMember" && n.attribute("UUID") == Some(uuid)) else { return Bonded::default() };
    let map = member.attribute("HTSatChanMapSet").unwrap_or_default();
    let channels: Vec<&str> = map.split(';').filter_map(|part| part.split_once(':').map(|(_, c)| c)).flat_map(|c| c.split(',')).collect();
    let pair = member.attribute("ChannelMapSet").is_some_and(|m| m.contains(":LF,LF") && m.contains(":RF,RF"));
    Bonded { sub: channels.contains(&"SW"), surrounds: channels.contains(&"LR") && channels.contains(&"RR"), pair }
}

fn bonded(ip: &str, uuid: &str) -> Bonded {
    call(ip, soap::ZONE_TOPOLOGY, "GetZoneGroupState", &[]).ok().and_then(|r| r.get("ZoneGroupState").cloned()).map(|state| parse_bonded(&state, uuid)).unwrap_or_default()
}

/// How the speakers are bonded now (stereo pairs and home-theatre sets), read from any one of them.
pub fn read_layout(ip: &str) -> R<crate::layout::Layout> {
    let state = call(ip, soap::ZONE_TOPOLOGY, "GetZoneGroupState", &[])?.get("ZoneGroupState").cloned().ok_or("The speaker gave no layout")?;
    let mut layout = crate::layout::parse(&state);
    // A bonded speaker has no room of its own to read a model from, so ask it.
    for set in &mut layout.sets {
        for sat in set.satellites.iter_mut().filter(|s| !s.ip.is_empty()) {
            sat.model = model_of(&sat.ip).unwrap_or_default();
        }
    }
    Ok(layout)
}

/// A speaker's model as it names itself, without the "Sonos " in front.
fn model_of(ip: &str) -> Option<String> {
    let text = soap::get_text(&format!("http://{ip}:1400/xml/device_description.xml")).ok()?;
    let name = crate::s2::parse_description(&text)?.model_name;
    Some(name.strip_prefix("Sonos ").unwrap_or(&name).to_string())
}

/// Make two identical speakers a stereo pair. Asked of the left one.
pub fn create_pair(left_ip: &str, left: &str, right: &str) -> R<()> {
    call(left_ip, DEVICE_PROPS, "CreateStereoPair", &[("ChannelMapSet", &crate::layout::pair_map(left, right))]).map(|_| ())
}

/// Split a stereo pair back into two rooms. Asked of the left one, with the pair's own channel map.
pub fn split_pair(left_ip: &str, map: &str) -> R<()> {
    call(left_ip, DEVICE_PROPS, "SeparateStereoPair", &[("ChannelMapSet", map)]).map(|_| ())
}

/// Bond speakers to a soundbar. `map` is the whole set's channel map (see `layout::set_map`).
pub fn add_satellites(bar_ip: &str, map: &str) -> R<()> {
    call(bar_ip, DEVICE_PROPS, "AddHTSatellite", &[("HTSatChanMapSet", map)]).map(|_| ())
}

/// Take one satellite off a soundbar.
pub fn remove_satellite(bar_ip: &str, satellite: &str) -> R<()> {
    call(bar_ip, DEVICE_PROPS, "RemoveHTSatellite", &[("SatRoomUUID", satellite)]).map(|_| ())
}

/// A level from `GetEQ` (the speaker answers `402` for settings it doesn't have).
fn eq_number(ip: &str, kind: &str) -> Option<i32> {
    call(ip, RENDERING, "GetEQ", &[("InstanceID", "0"), ("EQType", kind)]).ok().and_then(|m| m.get("CurrentValue").and_then(|x| x.parse().ok()))
}

/// The measured room tuning (Trueplay): `Some(on)` if the room has one, `None` if it doesn't.
fn room_calibration(ip: &str) -> Option<bool> {
    let m = call(ip, RENDERING, "GetRoomCalibrationStatus", &[("InstanceID", "0")]).ok()?;
    (m.get("RoomCalibrationAvailable").map(String::as_str) == Some("1")).then(|| m.get("RoomCalibrationEnabled").map(String::as_str) == Some("1"))
}

/// Set one of the home-theatre settings. The value is kept inside the range the maker's app uses.
pub fn set_sound(ip: &str, kind: SoundKind, value: i32) -> R<()> {
    let v = kind.clamp(value);
    match kind.eq_type() {
        None => call(ip, RENDERING, "SetRoomCalibrationStatus", &[("InstanceID", "0"), ("RoomCalibrationEnabled", if v != 0 { "1" } else { "0" })]).map(|_| ()),
        Some(eq) => call(ip, RENDERING, "SetEQ", &[("InstanceID", "0"), ("EQType", eq), ("DesiredValue", &v.to_string())]).map(|_| ()),
    }
}

/// Make the speaker findable: blink its status light a few times, then put it back as it was.
pub fn identify(ip: &str) -> R<()> {
    let was = call(ip, DEVICE_PROPS, "GetLEDState", &[])?.get("CurrentLEDState").map(|x| x == "On").unwrap_or(true);
    let result = (|| {
        for i in 0..6 {
            set_led(ip, (i % 2 == 0) != was)?;
            std::thread::sleep(std::time::Duration::from_millis(350));
        }
        Ok(())
    })();
    // Whatever happened, leave the light as it was found.
    let _ = set_led(ip, was);
    result
}

pub fn room_settings(ip: &str, uuid: &str, model: &str) -> R<RoomSettings> {
    let num = |action: &str, key: &str| -> i32 { call(ip, RENDERING, action, &[("InstanceID", "0")]).ok().and_then(|m| m.get(key).and_then(|x| x.parse().ok())).unwrap_or(0) };
    let eq = |kind: &str| -> Option<bool> { call(ip, RENDERING, "GetEQ", &[("InstanceID", "0"), ("EQType", kind)]).ok().and_then(|m| m.get("CurrentValue").map(|x| x == "1")) };
    let loudness = call(ip, RENDERING, "GetLoudness", &[("InstanceID", "0"), ("Channel", "Master")]).ok().and_then(|m| m.get("CurrentLoudness").map(|x| x == "1")).unwrap_or(false);
    let led = call(ip, DEVICE_PROPS, "GetLEDState", &[]).ok().and_then(|m| m.get("CurrentLEDState").map(|x| x == "On")).unwrap_or(true);
    // The speakers answer many of these questions with "0" even when they have nothing to tune, so
    // each one is only offered where the room has what it needs.
    let bonded = bonded(ip, uuid);
    let flag = |kind: &str| eq(kind);
    let (sub, surrounds) = (bonded.sub, bonded.surrounds);
    let soundbar = model_is_soundbar(model);
    Ok(RoomSettings {
        bass: num("GetBass", "CurrentBass"),
        treble: num("GetTreble", "CurrentTreble"),
        loudness,
        night: eq("NightMode"),
        speech: eq("DialogLevel"),
        status_light: led,
        balance: if bonded.pair { read_balance(ip) } else { None },
        sub_enabled: if sub { flag("SubEnabled") } else { None },
        sub_level: if sub { eq_number(ip, "SubGain") } else { None },
        sub_inverted: if sub { flag("SubPolarity") } else { None },
        surround_enabled: if surrounds { flag("SurroundEnabled") } else { None },
        surround_tv: if surrounds { eq_number(ip, "SurroundLevel") } else { None },
        surround_music: if surrounds { eq_number(ip, "MusicSurroundLevel") } else { None },
        height: if model_has_height(model) { eq_number(ip, "HeightChannelLevel") } else { None },
        delay: if soundbar { eq_number(ip, "AudioDelay") } else { None },
        trueplay: room_calibration(ip),
    })
}

/// The balance of a stereo pair from its left and right channel volumes (each 0 to 100):
/// -100 is all left, 100 is all right, 0 is centred. The louder side stays at 100.
pub fn balance_from_channels(left: i32, right: i32) -> i32 {
    let (l, r) = (left.clamp(0, 100), right.clamp(0, 100));
    if l == r {
        0
    } else if r > l {
        100 * (r - l) / r
    } else {
        -(100 * (l - r) / l)
    }
}

/// The left and right channel volumes that give a balance (the louder side stays at 100).
pub fn channels_for_balance(balance: i32) -> (i32, i32) {
    let b = balance.clamp(-100, 100);
    if b >= 0 {
        (100 - b, 100)
    } else {
        (100, 100 + b)
    }
}

fn channel_volume(ip: &str, channel: &str) -> Option<i32> {
    call(ip, RENDERING, "GetVolume", &[("InstanceID", "0"), ("Channel", channel)]).ok().and_then(|m| m.get("CurrentVolume").and_then(|x| x.parse().ok()))
}

fn read_balance(ip: &str) -> Option<i32> {
    Some(balance_from_channels(channel_volume(ip, "LF")?, channel_volume(ip, "RF")?))
}

/// Set a stereo pair's balance (asked of the left speaker, which is the room).
pub fn set_balance(ip: &str, balance: i32) -> R<()> {
    let (l, r) = channels_for_balance(balance);
    call(ip, RENDERING, "SetVolume", &[("InstanceID", "0"), ("Channel", "LF"), ("DesiredVolume", &l.to_string())])?;
    call(ip, RENDERING, "SetVolume", &[("InstanceID", "0"), ("Channel", "RF"), ("DesiredVolume", &r.to_string())]).map(|_| ())
}

pub fn set_bass(ip: &str, v: i32) -> R<()> {
    call(ip, RENDERING, "SetBass", &[("InstanceID", "0"), ("DesiredBass", &v.to_string())]).map(|_| ())
}
pub fn set_treble(ip: &str, v: i32) -> R<()> {
    call(ip, RENDERING, "SetTreble", &[("InstanceID", "0"), ("DesiredTreble", &v.to_string())]).map(|_| ())
}
pub fn set_loudness(ip: &str, on: bool) -> R<()> {
    call(ip, RENDERING, "SetLoudness", &[("InstanceID", "0"), ("Channel", "Master"), ("DesiredLoudness", if on { "1" } else { "0" })]).map(|_| ())
}
pub fn set_eq(ip: &str, kind: &str, on: bool) -> R<()> {
    call(ip, RENDERING, "SetEQ", &[("InstanceID", "0"), ("EQType", kind), ("DesiredValue", if on { "1" } else { "0" })]).map(|_| ())
}
pub fn set_led(ip: &str, on: bool) -> R<()> {
    call(ip, DEVICE_PROPS, "SetLEDState", &[("DesiredLEDState", if on { "On" } else { "Off" })]).map(|_| ())
}
pub fn rename(ip: &str, name: &str) -> R<()> {
    let cur = call(ip, DEVICE_PROPS, "GetZoneAttributes", &[])?;
    call(
        ip,
        DEVICE_PROPS,
        "SetZoneAttributes",
        &[
            ("DesiredZoneName", name),
            ("DesiredIcon", cur.get("CurrentIcon").map(String::as_str).unwrap_or("")),
            ("DesiredConfiguration", cur.get("CurrentConfiguration").map(String::as_str).unwrap_or("")),
        ],
    )
    .map(|_| ())
}

/// Whether a time zone is set, from the speaker's `CurrentTimeZone` (all zeros when it isn't).
/// A system with no time zone can't say when "07:00" is, so its alarms never ring.
pub fn zone_is_set(zone: &str) -> bool {
    zone.chars().any(|c| c != '0')
}

/// `Some(false)` when the system has no time zone set; `None` if it couldn't be read.
pub fn time_zone_is_set(ip: &str) -> Option<bool> {
    let reply = call(ip, ALARM_CLOCK, "GetTimeNow", &[]).ok()?;
    reply.get("CurrentTimeZone").map(|z| zone_is_set(z))
}

/// The speaker's own clock, as (hour, minute, second) in its local time. Alarms ring by this clock.
pub fn local_time_now(ip: &str) -> Option<(u32, u32, u32)> {
    let reply = call(ip, ALARM_CLOCK, "GetTimeNow", &[]).ok()?;
    parse_local_time(reply.get("CurrentLocalTime")?)
}

/// `2026-11-22 12:18:52` to (12, 18, 52).
fn parse_local_time(t: &str) -> Option<(u32, u32, u32)> {
    let time = t.split_whitespace().nth(1)?;
    let mut p = time.split(':').map(|x| x.parse::<u32>().ok());
    let (h, m, s) = (p.next()??, p.next()??, p.next().flatten().unwrap_or(0));
    (h < 24 && m < 60 && s < 60).then_some((h, m, s))
}

pub fn alarms(ip: &str) -> R<Vec<Alarm>> {
    let reply = call(ip, ALARM_CLOCK, "ListAlarms", &[])?;
    let list = reply.get("CurrentAlarmList").cloned().unwrap_or_default();
    let doc = roxmltree::Document::parse(&list).map_err(|e| format!("alarms: {e}"))?;
    let b = base(ip);
    let mut out = vec![];
    for a in doc.descendants().filter(|n| n.tag_name().name() == "Alarm") {
        let attr = |k: &str| a.attribute(k).unwrap_or_default().to_string();
        let start = attr("StartTime");
        let mut hm = start.split(':').map(|x| x.parse::<u32>().unwrap_or(0));
        let meta = attr("ProgramMetaData");
        let uri = attr("ProgramURI");
        let name = if uri.starts_with("x-rincon-buzzer") { "Chime".to_string() } else { didl::parse_one(&meta, &b).map(|i| i.title).unwrap_or_else(|| "Music".into()) };
        out.push(Alarm {
            id: attr("ID"),
            hour: hm.next().unwrap_or(7),
            minute: hm.next().unwrap_or(0),
            duration_min: (didl::parse_time(&attr("Duration")) / 60.0) as u32,
            recurrence: attr("Recurrence"),
            enabled: attr("Enabled") == "1",
            room_uuid: attr("RoomUUID"),
            program_uri: uri,
            program_meta: meta,
            program_name: name,
            play_mode: attr("PlayMode"),
            volume: attr("Volume").parse().unwrap_or(20),
            include_linked: attr("IncludeLinkedZones") == "1",
            fade_min: 0,
        });
    }
    out.sort_by_key(|a| a.hour * 60 + a.minute);
    Ok(out)
}

/// Make or change an alarm; returns its id (for a new one, the id the speaker gave it).
pub fn save_alarm(ip: &str, a: &Alarm) -> R<String> {
    let start = format!("{:02}:{:02}:00", a.hour, a.minute);
    let duration = didl::format_hms(a.duration_min.max(1) as f32 * 60.0);
    let duration = format!("{:0>8}", duration);
    let uri = if a.program_uri.is_empty() { "x-rincon-buzzer:0".to_string() } else { a.program_uri.clone() };
    let volume = a.volume.to_string();
    let mode = if a.play_mode.is_empty() { "NORMAL".to_string() } else { a.play_mode.clone() };
    let mut args: Vec<(&str, &str)> = vec![];
    if !a.id.is_empty() {
        args.push(("ID", &a.id));
    }
    args.extend_from_slice(&[
        ("StartLocalTime", start.as_str()),
        ("Duration", duration.as_str()),
        ("Recurrence", a.recurrence.as_str()),
        ("Enabled", if a.enabled { "1" } else { "0" }),
        ("RoomUUID", a.room_uuid.as_str()),
        ("ProgramURI", uri.as_str()),
        ("ProgramMetaData", a.program_meta.as_str()),
        ("PlayMode", mode.as_str()),
        ("Volume", volume.as_str()),
        ("IncludeLinkedZones", if a.include_linked { "1" } else { "0" }),
    ]);
    let action = if a.id.is_empty() { "CreateAlarm" } else { "UpdateAlarm" };
    let reply = call(ip, ALARM_CLOCK, action, &args)?;
    Ok(if a.id.is_empty() { reply.get("AssignedID").cloned().unwrap_or_default() } else { a.id.clone() })
}

pub fn delete_alarm(ip: &str, id: &str) -> R<()> {
    call(ip, ALARM_CLOCK, "DestroyAlarm", &[("ID", id)]).map(|_| ())
}

/// The streaming services this system can play (same list on S1 and S2).
pub fn music_services(ip: &str) -> R<Vec<crate::sources::smapi::MusicService>> {
    let reply = call(ip, ("/MusicServices/Control", "urn:schemas-upnp-org:service:MusicServices:1"), "ListAvailableServices", &[])?;
    let list = reply.get("AvailableServiceDescriptorList").cloned().unwrap_or_default();
    let doc = roxmltree::Document::parse(&list).map_err(|e| format!("services: {e}"))?;
    let mut out = vec![];
    for svc in doc.descendants().filter(|n| n.tag_name().name() == "Service") {
        let sid: u32 = svc.attribute("Id").and_then(|x| x.parse().ok()).unwrap_or(0);
        let auth = svc.descendants().find(|n| n.tag_name().name() == "Policy").and_then(|n| n.attribute("Auth")).unwrap_or("").to_string();
        let manifest = svc.descendants().find(|n| n.tag_name().name() == "Manifest").and_then(|n| n.attribute("Uri")).unwrap_or("").to_string();
        out.push(crate::sources::smapi::MusicService {
            sid,
            name: svc.attribute("Name").unwrap_or("").to_string(),
            uri: svc.attribute("SecureUri").or(svc.attribute("Uri")).unwrap_or("").to_string(),
            auth,
            manifest,
        });
    }
    Ok(out)
}

/// The identity services expect from a device on this system.
pub fn device_id(ip: &str) -> Option<String> {
    call(ip, ("/SystemProperties/Control", "urn:schemas-upnp-org:service:SystemProperties:1"), "GetString", &[("VariableName", "R_TrialZPSerial")])
        .ok()
        .and_then(|m| m.get("StringValue").cloned())
        .filter(|v| !v.is_empty())
}

/// Which of the speakers' accounts plays a service, guessed from saved favorites and the queue.
/// The number in `sn=` of an address from this service, if there is one.
fn sn_in(text: &str, sid: u32) -> Option<u32> {
    let needle = format!("sid={sid}&");
    let at = text.find(&needle)?;
    text[at..].split("sn=").nth(1).and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()).and_then(|n| n.parse().ok())
}

/// Which of the system's accounts for a service plays its music: read from what this speaker
/// is playing now, then from favorites, the queue and saved playlists.
pub fn account_number(ip: &str, sid: u32) -> Option<u32> {
    let now = [avt(ip, "GetMediaInfo", &[]).ok().and_then(|m| m.get("CurrentURI").cloned()), avt(ip, "GetPositionInfo", &[]).ok().and_then(|p| p.get("TrackURI").cloned())];
    if let Some(sn) = now.iter().flatten().find_map(|u| sn_in(&u.replace("&amp;", "&"), sid)) {
        return Some(sn);
    }
    let needle = format!("sid={sid}&");
    for list in ["FV:2", "Q:0", "SQ:"] {
        let Ok(items) = browse(ip, list) else { continue };
        for it in items {
            let sources = [it.uri.clone(), it.meta.clone()];
            for u in sources.iter().filter(|u| u.contains(&needle)) {
                if let Some(sn) = u.split("sn=").nth(1).and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()).and_then(|n| n.parse().ok()) {
                    return Some(sn);
                }
            }
        }
    }
    None
}

/// A newer software version the speakers' update service offers.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateOffer {
    /// The update manifest: which version each model is taken to (the offer's own version is the
    /// system's newest and isn't what an older model ends on).
    pub manifest: String,
    /// The build number, e.g. "57.19-41110" (S1) or "86.3-61160" (S2).
    pub version: String,
    pub url: String,
    pub size: u64,
}

impl UpdateOffer {
    /// Which generation the update is for: S1 builds stop at 57, S2 builds start at 58.
    pub fn system(&self) -> System {
        crate::net::discovery::system_from("", &self.version)
    }
}

/// Ask a speaker whether its system has newer software (`None`: up to date).
pub fn check_for_update(ip: &str) -> R<Option<UpdateOffer>> {
    let reply = soap::call(ip, soap::ZONE_TOPOLOGY, "CheckForUpdate", &[("UpdateType", "All"), ("CachedOnly", "0"), ("Version", "")])?;
    parse_update_item(&reply.get("UpdateItem").cloned().unwrap_or_default())
}

/// Read the `UpdateItem` of a `CheckForUpdate` reply (`None`: nothing newer).
pub(crate) fn parse_update_item(xml: &str) -> R<Option<UpdateOffer>> {
    if xml.trim().is_empty() {
        return Ok(None);
    }
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("CheckForUpdate: unexpected reply ({e})"))?;
    let n = doc.root_element();
    let version = n.attribute("Version").unwrap_or("").to_string();
    let url = n.attribute("UpdateURL").unwrap_or("").to_string();
    if version.is_empty() || url.is_empty() {
        return Ok(None);
    }
    Ok(Some(UpdateOffer {
        manifest: n.attribute("ManifestURL").unwrap_or("").to_string(),
        version,
        url,
        size: n.attribute("DownloadSize").and_then(|x| x.parse().ok()).unwrap_or(0),
    }))
}

/// What a speaker says about itself (model, hardware version, software generation).
pub fn device_details(ip: &str) -> Option<crate::s2::Details> {
    let text = soap::get_text(&format!("http://{ip}:1400/xml/device_description.xml")).ok()?;
    crate::s2::parse_description(&text)
}

/// How a speaker is connected (cable or wireless), from its own network counters; when those
/// can't tell, from what its system reports about it (read-only).
pub fn connection(ip: &str) -> Option<crate::status::Connection> {
    use crate::status::Connection;
    let text = soap::get_text(&format!("http://{ip}:1400/status/ifconfig")).ok()?;
    let counted = crate::status::from_ifconfig(&text);
    if counted != Connection::Unknown {
        return Some(counted);
    }
    let reported = soap::call(ip, soap::ZONE_TOPOLOGY, "GetZoneGroupState", &[]).ok().and_then(|r| r.get("ZoneGroupState").cloned());
    Some(reported.map(|state| crate::status::from_topology(&state, ip)).unwrap_or(Connection::Unknown))
}

/// The speaker's build number ("softwareVersion" in its description).
pub fn software_version(ip: &str) -> Option<String> {
    let text = soap::get_text(&format!("http://{ip}:1400/xml/device_description.xml")).ok()?;
    let doc = roxmltree::Document::parse(&text).ok()?;
    doc.descendants().find(|n| n.tag_name().name() == "softwareVersion").and_then(|n| n.text()).map(|t| t.trim().to_string())
}

/// Tell a speaker to download and install an update. It restarts when done.
pub fn begin_update(ip: &str, url: &str) -> R<()> {
    soap::call(ip, soap::ZONE_TOPOLOGY, "BeginSoftwareUpdate", &[("UpdateURL", url), ("Flags", "0"), ("ExtraOptions", "")]).map(|_| ())
}

#[cfg(test)]
mod unit {
    #[test]
    fn a_stations_internal_name_is_not_a_title() {
        use super::looks_like_stream_id as id;
        assert!(id("bbc_radio_fourfm"));
        assert!(id("bbc_6music"));
        assert!(id("bbc_radio_fourfm-audio=320000.norewind"));
        assert!(!id("Radio 4"));
        assert!(!id("Hey Jealousy"));
        assert!(!id("jealousy"));
        assert!(!id("a_b"));
    }

    #[test]
    fn balance_is_worked_out_from_the_two_channel_volumes_and_back() {
        use super::{balance_from_channels as from, channels_for_balance as to};
        assert_eq!(from(100, 100), 0);
        assert_eq!(from(50, 100), 50, "left quieter: leans right");
        assert_eq!(from(100, 25), -75);
        assert_eq!(from(0, 0), 0);
        assert_eq!(to(0), (100, 100));
        assert_eq!(to(50), (50, 100));
        assert_eq!(to(-75), (100, 25));
        assert_eq!(to(900), (0, 100), "kept in range");
        for b in -100..=100 {
            let (l, r) = to(b);
            assert_eq!(from(l, r), b, "{b}");
        }
    }

    #[test]
    fn a_stereo_pair_is_spotted_from_its_channel_map() {
        let state = r#"<ZoneGroupState><ZoneGroups><ZoneGroup Coordinator="RINCON_L" ID="x:1">
<ZoneGroupMember UUID="RINCON_L" ZoneName="Study" ChannelMapSet="RINCON_L:LF,LF;RINCON_R:RF,RF"/>
<ZoneGroupMember UUID="RINCON_R" ZoneName="Study" Invisible="1" ChannelMapSet="RINCON_L:LF,LF;RINCON_R:RF,RF"/>
</ZoneGroup></ZoneGroups></ZoneGroupState>"#;
        assert!(super::parse_bonded(state, "RINCON_L").pair);
        assert!(!super::parse_bonded("<ZoneGroupState><ZoneGroups><ZoneGroup><ZoneGroupMember UUID=\"A\"/></ZoneGroup></ZoneGroups></ZoneGroupState>", "A").pair);
    }

    #[test]
    fn a_room_lists_its_bonded_sub_and_surrounds() {
        let state = r#"<ZoneGroupState><ZoneGroups><ZoneGroup Coordinator="RINCON_BAR" ID="RINCON_BAR:1">
<ZoneGroupMember UUID="RINCON_BAR" ZoneName="Living Room" HTSatChanMapSet="RINCON_BAR:LF,RF;RINCON_SUB:SW;RINCON_L:LR;RINCON_R:RR"/>
<ZoneGroupMember UUID="RINCON_SUB" ZoneName="Living Room" Invisible="1"/>
</ZoneGroup><ZoneGroup Coordinator="RINCON_BEAM" ID="RINCON_BEAM:2">
<ZoneGroupMember UUID="RINCON_BEAM" ZoneName="Bedroom" HTSatChanMapSet="RINCON_BEAM:LF,RF;RINCON_SUB2:SW"/>
</ZoneGroup><ZoneGroup Coordinator="RINCON_ONE" ID="RINCON_ONE:3">
<ZoneGroupMember UUID="RINCON_ONE" ZoneName="Kitchen"/>
</ZoneGroup><ZoneGroup Coordinator="RINCON_REAR" ID="RINCON_REAR:4">
<ZoneGroupMember UUID="RINCON_REAR" ZoneName="Den" HTSatChanMapSet="RINCON_REAR:LF,RF;RINCON_L2:LR"/>
</ZoneGroup></ZoneGroups></ZoneGroupState>"#;
        use super::{parse_bonded, Bonded};
        assert_eq!(parse_bonded(state, "RINCON_BAR"), Bonded { sub: true, surrounds: true, pair: false });
        assert_eq!(parse_bonded(state, "RINCON_BEAM"), Bonded { sub: true, surrounds: false, pair: false });
        assert_eq!(parse_bonded(state, "RINCON_ONE"), Bonded::default(), "a speaker with nothing bonded");
        assert_eq!(parse_bonded(state, "RINCON_REAR"), Bonded { sub: false, surrounds: false, pair: false }, "one rear speaker is not a pair");
        assert_eq!(parse_bonded(state, "RINCON_NOBODY"), Bonded::default());
        assert_eq!(parse_bonded("not xml", "RINCON_BAR"), Bonded::default());
    }

    #[test]
    fn the_speakers_clock_is_read_from_its_local_time() {
        assert_eq!(super::parse_local_time("2026-11-22 12:18:52"), Some((12, 18, 52)));
        assert_eq!(super::parse_local_time("2026-01-01 00:00:00"), Some((0, 0, 0)));
        assert_eq!(super::parse_local_time("2026-11-22 12:18"), Some((12, 18, 0)));
        assert_eq!(super::parse_local_time("2026-11-22 25:00:00"), None);
        assert_eq!(super::parse_local_time("nonsense"), None);
        assert_eq!(super::parse_local_time(""), None);
    }

    #[test]
    fn an_alarm_is_only_looked_for_while_the_group_plays() {
        use crate::model::Transport::*;
        assert!(super::may_be_ringing(&Playing) && super::may_be_ringing(&Transitioning));
        assert!(!super::may_be_ringing(&Paused) && !super::may_be_ringing(&Stopped));
    }

    #[test]
    fn a_time_zone_of_all_zeros_is_not_set() {
        assert!(!super::zone_is_set("0000000000000000000000000000"));
        assert!(!super::zone_is_set(""));
        assert!(super::zone_is_set("00000a000502000003000501ffc4"));
    }

    use super::*;

    fn song(uri: &str) -> Item {
        Item { uri: uri.into(), title: "t".into(), ..Default::default() }
    }

    /// Changes a real room's queue (no sound): adds made-up songs to the end, checks them, takes
    /// some out in ranges, then clears the queue. Only runs when the queue is empty to begin with.
    /// `ROOMTONE_SPEAKER=<ip of a quiet room> cargo test real_queue_batches -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_queue_batches() {
        let Ok(ip) = std::env::var("ROOMTONE_SPEAKER") else {
            eprintln!("Set ROOMTONE_SPEAKER=<ip> to run this.");
            return;
        };
        assert!(queue(&ip).unwrap().is_empty(), "this changes the queue: pick a room whose queue is empty");
        struct Clear(String);
        impl Drop for Clear {
            fn drop(&mut self) {
                let _ = clear_queue(&self.0);
            }
        }
        let _clear = Clear(ip.clone());
        // The speaker has no real song behind these, so it lists them by file name.
        let name = |n: usize| if n == 19 { "my song.mp3".to_string() } else { format!("{n}.mp3") };
        let songs: Vec<Item> = (0..22)
            .map(|n| Item { uri: format!("http://roomtone-test.invalid/{}", name(n)), title: format!("Roomtone test {n}"), artist: "Roomtone".into(), ..Default::default() })
            .collect();
        let listed = |ip: &str| queue(ip).unwrap().iter().map(|i| i.title.replace("%20", " ")).collect::<Vec<_>>();
        let expect = |ns: &[usize]| ns.iter().map(|&n| name(n)).collect::<Vec<_>>();
        // One batch of 16, sent directly, so a refusal can't hide behind the fall-back.
        let first: Vec<&Item> = songs[..16].iter().collect();
        let (at, added) = add_many_to_queue(&ip, &first, 0).expect("the speaker refused a batch of 16");
        eprintln!("batch of 16: first at {at}, {added} added");
        assert_eq!((at, added), (1, 16));
        assert_eq!(listed(&ip), expect(&(0..16).collect::<Vec<_>>()), "order was lost");
        // The rest through the normal path: a batch of 3, the song with a space alone, a batch of 2.
        enqueue_many(&ip, "", &songs[16..], PlayHow::End).unwrap();
        assert_eq!(listed(&ip), expect(&(0..22).collect::<Vec<_>>()));
        // Ranges, sent directly, so a refusal can't hide behind the fall-back.
        avt(&ip, "RemoveTrackRangeFromQueue", &[("UpdateID", "0"), ("StartingIndex", "1"), ("NumberOfTracks", "3")]).expect("the speaker refused a range");
        assert_eq!(listed(&ip), expect(&(3..22).collect::<Vec<_>>()));
        remove_range_from_queue(&ip, 5, 4).unwrap();
        let rest: Vec<usize> = (3..22).filter(|n| !(8..12).contains(n)).collect();
        assert_eq!(listed(&ip), expect(&rest));
        // Played songs: everything above the fourth.
        remove_range_from_queue(&ip, 0, 3).unwrap();
        assert_eq!(listed(&ip).len(), rest.len() - 3);
    }

    #[test]
    fn a_snooze_length_is_written_as_hours_minutes_seconds() {
        assert_eq!(snooze_length(10), "00:10:00");
        assert_eq!(snooze_length(5), "00:05:00");
        assert_eq!(snooze_length(75), "01:15:00");
    }

    #[test]
    fn songs_are_sent_in_batches_in_order() {
        let items: Vec<Item> = (0..40).map(|n| song(&format!("x-file-cifs://nas/music/{n}.mp3"))).collect();
        let refs: Vec<&Item> = items.iter().collect();
        let runs = queue_runs(&refs);
        let sizes: Vec<usize> = runs.iter().map(|r| if let Run::Batch(b) = r { b.len() } else { 1 }).collect();
        assert_eq!(sizes, [16, 16, 8]);
        let order: Vec<&str> = runs.iter().flat_map(|r| if let Run::Batch(b) = r { b.iter().map(|i| i.uri.as_str()).collect() } else { vec![] }).collect();
        assert_eq!(order[0], "x-file-cifs://nas/music/0.mp3");
        assert_eq!(order[39], "x-file-cifs://nas/music/39.mp3");
    }

    #[test]
    fn a_song_with_a_space_in_its_address_goes_alone_and_keeps_its_place() {
        let items = [song("a://1"), song("a://2"), song("a://my song.mp3"), song("a://4"), song("a://5")];
        let refs: Vec<&Item> = items.iter().collect();
        let runs = queue_runs(&refs);
        assert_eq!(runs.len(), 3);
        assert!(matches!(&runs[0], Run::Batch(b) if b.len() == 2));
        assert!(matches!(&runs[1], Run::Single(i) if i.uri == "a://my song.mp3"));
        assert!(matches!(&runs[2], Run::Batch(b) if b.len() == 2));
    }

    #[test]
    fn one_song_is_not_a_batch() {
        let items = [song("a://1")];
        let refs: Vec<&Item> = items.iter().collect();
        assert!(matches!(queue_runs(&refs).as_slice(), [Run::Single(_)]));
        assert!(queue_runs(&[]).is_empty());
    }

    #[test]
    fn update_offers() {
        assert_eq!(parse_update_item("").unwrap(), None);
        assert_eq!(parse_update_item("   ").unwrap(), None);
        let s2 = parse_update_item(r#"<UpdateItem xmlns="urn:schemas-rinconnetworks-com:update-1-0" Type="Software" Version="86.4-62010" UpdateURL="https://update.example/86.4.upd" DownloadSize="190000000"/>"#).unwrap().unwrap();
        assert_eq!(s2.version, "86.4-62010");
        assert_eq!(s2.url, "https://update.example/86.4.upd");
        assert_eq!(s2.size, 190_000_000);
        assert_eq!(s2.system(), System::S2);
        let s1 = parse_update_item(r#"<UpdateItem Version="57.19-41110" UpdateURL="https://update.example/57.upd"/>"#).unwrap().unwrap();
        assert_eq!(s1.system(), System::S1);
        assert_eq!(parse_update_item(r#"<UpdateItem Version="" UpdateURL=""/>"#).unwrap(), None, "an empty offer means up to date");
        assert!(parse_update_item("<broken").is_err());
    }

    #[test]
    fn account_numbers_in_addresses() {
        assert_eq!(sn_in("x-sonos-spotify:abc?sid=9&flags=8224&sn=3", 9), Some(3));
        assert_eq!(sn_in("x-sonos-spotify:abc?sid=9&flags=8224&sn=3", 2), None);
        assert_eq!(sn_in("x-sonosapi-radio:abc?sid=204&flags=1&sn=12", 204), Some(12));
        assert_eq!(sn_in("x-file-cifs://nas/a.mp3", 9), None);
    }

    #[test]
    fn queue_address() {
        assert_eq!(queue_uri("RINCON_1"), "x-rincon-queue:RINCON_1#0");
    }
}
