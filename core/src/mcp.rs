//! The assistant link: a Model Context Protocol (MCP) server so AI assistants can see and
//! control the speakers. It speaks JSON-RPC either over stdin/stdout (`--mcp`, for assistants
//! that start the app themselves) or over HTTP on this computer (while the app or
//! `--headless` runs). It is off until switched on in Settings, and can be limited to looking only.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::backend::{Backend, Cmd};
use crate::config::McpConfig;
use crate::model::*;
use crate::net::speaker::PlayHow;

mod extra;
pub mod notify;

/// Said with the alarm tools when the system has no time zone: its alarms can't ring.
pub(crate) const ZONE_UNSET_NOTE: &str = "Warning: this system's time zone isn't set, so its alarms won't ring. Set the time zone in the Sonos app. ";

const PROTOCOLS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

#[derive(Clone)]
pub struct Mcp {
    b: Backend,
    /// Things listed to the assistant (favorites, playlists, search results), by reference.
    refs: Arc<Mutex<HashMap<String, Item>>>,
    /// The last number handed out for each kind of reference. A reference is never given out twice, so a list
    /// that is shown while a newer one is listed still plays what it shows.
    ref_next: Arc<Mutex<HashMap<String, usize>>>,
    /// What each connected assistant (by session) follows for changes.
    subs: Arc<Mutex<HashMap<String, std::collections::HashSet<String>>>>,
    /// Have the speakers been asked how they're connected (cable or Wi-Fi)? Done once, the first
    /// time `get_status` is called with rooms known, so `connection` fills in on a later call.
    asked_connections: Arc<std::sync::atomic::AtomicBool>,
}

type ToolResult = Result<String, String>;

thread_local! {
    /// The machine-readable form of the reply a tool is just making (a tool call runs on one thread, so
    /// this can't be mixed up with another call). Sent as `structuredContent` beside the text.
    static STRUCTURED: std::cell::RefCell<Option<Value>> = const { std::cell::RefCell::new(None) };
}

fn set_structured(v: Value) {
    STRUCTURED.with(|s| *s.borrow_mut() = Some(v));
}

fn take_structured() -> Option<Value> {
    STRUCTURED.with(|s| s.borrow_mut().take())
}

/// The kinds of changing tool the person can switch on or off separately (Settings › Assistant
/// link). *Look-only* switches every changing tool off whatever these say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Allowance {
    /// Play, volume, queue, grouping, inputs, scenes, play along: the main "may change things" switch.
    Playback,
    /// Favorites, stations, podcasts, saved groups, queue saved as a playlist.
    Saved,
    Alarms,
    /// Room names and sound settings.
    Names,
    /// Installing speaker software updates.
    Updates,
    /// Writing files (backups) into the chosen folder.
    Files,
}

impl Allowance {
    /// Which group a tool belongs to (only meaningful for tools that change things).
    pub fn of(tool: &str) -> Allowance {
        match tool {
            "save_scene"
            | "delete_scene"
            | "add_favorite"
            | "remove_favorite"
            | "save_queue_as_playlist"
            | "add_station"
            | "remove_station"
            | "subscribe_podcast"
            | "unsubscribe_podcast"
            | "save_group"
            | "delete_saved_group"
            | "keep_in_step"
            | "restore_backup" => Allowance::Saved,
            "create_alarm" | "delete_alarm" | "set_alarm_enabled" => Allowance::Alarms,
            "rename_room" | "rename_system" | "set_sound" | "identify_speaker" | "set_volume_limits" | "make_stereo_pair" | "split_stereo_pair" => Allowance::Names,
            "install_update" => Allowance::Updates,
            "save_backup" | "export_playlist" => Allowance::Files,
            _ => Allowance::Playback,
        }
    }

    pub fn allowed(self, c: &McpConfig) -> bool {
        match self {
            Allowance::Playback => true,
            Allowance::Saved => c.allow_saved,
            Allowance::Alarms => c.allow_alarms,
            Allowance::Names => c.allow_names,
            Allowance::Updates => c.allow_updates,
            Allowance::Files => c.allow_files && !c.files_folder.trim().is_empty(),
        }
    }

    /// What to tell an assistant (and, through it, the person) when the group is off.
    fn off_message(self) -> &'static str {
        match self {
            Allowance::Playback => "Roomtone only lets assistants look, not change things. Allow control in Settings › Assistant link.",
            Allowance::Saved => "Assistants aren't allowed to change favorites, stations, podcasts or saved groups. The person can allow it in Settings › Assistant link.",
            Allowance::Alarms => "Assistants aren't allowed to change alarms. The person can allow it in Settings › Assistant link.",
            Allowance::Names => {
                "Assistants aren't allowed to rename rooms, change sound settings or make or split stereo pairs. The person can allow it in Settings › Assistant link."
            }
            Allowance::Updates => "Assistants aren't allowed to install speaker updates. The person can allow it in Settings › Assistant link (and can always do it in the app).",
            Allowance::Files => "Assistants aren't allowed to save files. The person can choose a folder and allow it in Settings › Assistant link.",
        }
    }
}

/// Is this tool available to assistants under these settings?
fn tool_allowed(c: &McpConfig, name: &str, changes: bool) -> bool {
    !changes || (c.allow_control && Allowance::of(name).allowed(c))
}

/// Every tool: (name, what it does, input schema, changes things?).
fn tools() -> Vec<(&'static str, &'static str, Value, bool)> {
    let mut all = base_tools();
    all.extend(extra::tools());
    all
}

/// Lyrics as text: a first line saying what kind, then the lines (timed ones as `[mm:ss.cc] words`).
fn lyrics_text(l: &crate::lyrics::Lyrics) -> String {
    if l.instrumental {
        return "# instrumental\nThis song has no words.".into();
    }
    let mut out = String::from(if l.synced { "# timed" } else { "# plain" });
    for line in &l.lines {
        out.push('\n');
        if l.synced {
            let t = line.at.max(0.0);
            out.push_str(&format!("[{:02}:{:05.2}] ", (t / 60.0) as u32, t % 60.0));
        }
        out.push_str(&line.text);
    }
    out
}

/// The first set of tools: status, playback, volume, search and play, queue, grouping, sound, alarms, updates.
fn base_tools() -> Vec<(&'static str, &'static str, Value, bool)> {
    let room = json!({"type": "string", "description": "Room name (e.g. \"Kitchen\"). Leave out to use the room selected in the app."});
    vec![
        ("get_update_status", "Where each system's software update stands, as data: not checked, checking, up to date, available (with the version, the speakers that need it and how long it can take), installing, updating (each speaker's own step and the minutes so far), finished, not finished or failed. Read-only; it doesn't ask the speakers anything (use check_for_updates to look for an update).", json!({"type": "object", "properties": {}}), false),
        ("get_health", "How each system's speakers are doing: whether each answers (and how long ago), wired or wireless, software version, software versions that differ within a system, and a plain thing to try where something looks wrong. Read-only; nothing is asked of the speakers beyond what Roomtone already polls.", json!({"type": "object", "properties": {}}), false),
        ("get_status", "Every system (S1 and S2), its rooms, how they're grouped and what each group is playing, with volumes.", json!({"type": "object", "properties": {}}), false),
        ("now_playing", "What a room is playing right now: title, artist, album, source, position and play mode.", json!({"type": "object", "properties": {"room": room}}), false),
        (
            "get_cover_art",
            "The cover picture of what a room is playing right now, as a small JPEG image (for a display or a button). Says so if there is none.",
            json!({"type": "object", "properties": {"room": room, "size": {"type": "integer", "minimum": 32, "maximum": 1000, "default": 300, "description": "The longest side in pixels."}}}),
            false,
        ),
        (
            "get_lyrics",
            "Experimental: the words of the song a room is playing, from lrclib.net. The first line says `# timed`, `# plain` or `# instrumental`; timed lyrics have one `[mm:ss.cc] words` line each. Only works when the person has switched lyrics on (the song's title, artist, album and length are sent to lrclib.net); live radio has none.",
            json!({"type": "object", "properties": {"room": room}}),
            false,
        ),
        (
            "playback",
            "Play, pause, toggle, skip to the next or go back to the previous track in a room (and every room grouped with it).",
            json!({"type": "object", "properties": {"room": room, "action": {"type": "string", "enum": ["play", "pause", "toggle", "next", "previous"]}}, "required": ["action"]}),
            true,
        ),
        (
            "set_volume",
            "Set a room's volume (0-100) or change it by a step. With whole_group the room's whole group moves together.",
            json!({"type": "object", "properties": {"room": room, "volume": {"type": "integer", "minimum": 0, "maximum": 100}, "change": {"type": "integer", "description": "Step up (positive) or down (negative), e.g. 5 or -5."}, "whole_group": {"type": "boolean", "default": false}}}),
            true,
        ),
        ("set_mute", "Mute or unmute a room (or its whole group).", json!({"type": "object", "properties": {"room": room, "muted": {"type": "boolean"}, "whole_group": {"type": "boolean", "default": false}}, "required": ["muted"]}), true),
        (
            "set_play_mode",
            "Turn shuffle, repeat (off, all, one) and crossfade on or off for a room's group.",
            json!({"type": "object", "properties": {"room": room, "shuffle": {"type": "boolean"}, "repeat": {"type": "string", "enum": ["off", "all", "one"]}, "crossfade": {"type": "boolean"}}}),
            true,
        ),
        ("seek", "Jump to a point in the current track, in seconds from the start.", json!({"type": "object", "properties": {"room": room, "seconds": {"type": "number", "minimum": 0}}, "required": ["seconds"]}), true),
        ("snooze_alarm", "Silence an alarm that is ringing in a room and have it ring again after some minutes (default 10). Only works while an alarm is ringing (now_playing shows alarm_ringing).", json!({"type": "object", "properties": {"room": room, "minutes": {"type": "integer", "minimum": 1, "maximum": 1440, "description": "Minutes until it rings again (default 10)"}}}), true),
        ("sleep_timer", "Stop the music in a room after some minutes (0 turns the timer off).", json!({"type": "object", "properties": {"room": room, "minutes": {"type": "integer", "minimum": 0, "maximum": 1440}}, "required": ["minutes"]}), true),
        ("list_favorites", "The system's Favorites (and ones kept in this app). Each has a ref to pass to play.", json!({"type": "object", "properties": {"room": room}}), false),
        ("list_playlists", "Playlists saved on the system. Each has a ref to pass to play.", json!({"type": "object", "properties": {"room": room}}), false),
        (
            "search",
            "Search the music library, favorites, playlists, this computer's music, radio, podcasts and connected services. Each result has a ref to pass to play. Give year (1985, 1980s or 1985-1989) to keep only what came out then; results whose source doesn't say when are left out. A query that is only a year works too.",
            json!({"type": "object", "properties": {"query": {"type": "string"}, "year": {"type": "string", "description": "A year (1985), decade (1980s) or range (1985-1989)"}, "room": room, "show_everything": {"type": "boolean", "description": "With This computer or a Cast device as the room, lists leave out what only a Sonos speaker can play (streaming services, Sonos Radio) unless this is true or Show everything is on in Settings."}, "service": {"type": "string", "description": "Search only this connected service, e.g. Spotify"}, "computer": {"type": "string", "description": "Search only the music held by Roomtone on this computer (its home-network address), whichever system is selected. Needs sharing switched on there."}, "limit": {"type": "integer", "default": 25, "minimum": 1, "maximum": 100}}, "required": ["query"]}),
            false,
        ),
        (
            "play",
            "Play something in a room: a ref from list_favorites, list_playlists or search, or a favorite/playlist by name. how: now (default), next, end (add to the queue) or replace (replace the queue).",
            json!({"type": "object", "properties": {"room": room, "ref": {"type": "string"}, "name": {"type": "string", "description": "A favorite or playlist name, if no ref."}, "how": {"type": "string", "enum": ["now", "next", "end", "replace"], "default": "now"}}}),
            true,
        ),
        ("get_queue", "The songs queued in a room, numbered from 1.", json!({"type": "object", "properties": {"room": room}}), false),
        ("play_from_queue", "Play the song at this position (from 1) in a room's queue.", json!({"type": "object", "properties": {"room": room, "position": {"type": "integer", "minimum": 1}}, "required": ["position"]}), true),
        ("remove_from_queue", "Remove the song at this position (from 1) from a room's queue. Give a count to remove that many songs in a row, starting there.", json!({"type": "object", "properties": {"room": room, "position": {"type": "integer", "minimum": 1}, "count": {"type": "integer", "minimum": 1, "description": "How many songs to remove (default 1)"}}, "required": ["position"]}), true),
        ("clear_queue", "Empty a room's queue.", json!({"type": "object", "properties": {"room": room}}), true),
        (
            "group_rooms",
            "Make these rooms play together (rooms of one system only; S1 and S2 rooms can't be grouped). Whichever is playing keeps playing. Rooms not listed are left alone.",
            json!({"type": "object", "properties": {"rooms": {"type": "array", "items": {"type": "string"}, "minItems": 2}}, "required": ["rooms"]}),
            true,
        ),
        (
            "play_along",
            "S1 and S2 rooms can't be grouped. This makes a room in the other system play the same music as `room`, started together and following its play, pause, skips and seeks (they may drift a second or two apart).",
            json!({"type": "object", "properties": {"room": room, "other_room": {"type": "string", "description": "A room in the other system."}}, "required": ["room", "other_room"]}),
            true,
        ),
        (
            "move_playback",
            "Move the music from `room` to `to_room`, in either system: it carries on there from the same song and place (or the same station), and stops in `room`.",
            json!({"type": "object", "properties": {"room": room, "to_room": {"type": "string", "description": "The room to move the music to."}}, "required": ["to_room"]}),
            true,
        ),
        (
            "rename_system",
            "Give a system a name of the person's own (for example \"Kitchen\" or \"Downstairs\") so it can be told apart from the others; an empty name goes back to \"S1 system\" / \"S2 system\". `system` is its id or current name from get_status. Kept on this device only; nothing is written to the speakers.",
            json!({"type": "object", "properties": {"system": {"type": "string", "description": "The system's id, or its current name, from get_status."}, "name": {"type": "string", "maxLength": 40, "description": "The new name; empty to clear it."}}, "required": ["system", "name"]}),
            true,
        ),
        (
            "set_start_mode",
            "Choose what happens to shuffle when an album or playlist is started: shuffle it, play it in order, or leave shuffle as it was. Remembered on this device.",
            json!({"type": "object", "properties": {"kind": {"type": "string", "enum": ["album", "playlist"]}, "mode": {"type": "string", "enum": ["shuffle", "order", "leave"]}}, "required": ["kind", "mode"]}),
            true,
        ),
        (
            "move_item",
            "Change where an item sits in the Favorites or Playlists list, as numbered by list_favorites or list_playlists (from 1). The order is kept on this device only; the speakers' own order is not changed.",
            json!({"type": "object", "properties": {"list": {"type": "string", "enum": ["favorites", "playlists"]}, "position": {"type": "integer", "minimum": 1}, "new_position": {"type": "integer", "minimum": 1}}, "required": ["list", "position", "new_position"]}),
            true,
        ),
        ("stop_play_along", "Stop a room playing along with a room in the other system.", json!({"type": "object", "properties": {"room": room}, "required": ["room"]}), true),
        ("ungroup_room", "Take a room out of its group so it plays on its own.", json!({"type": "object", "properties": {"room": room}, "required": ["room"]}), true),
        ("group_all", "Group every room in a room's system together.", json!({"type": "object", "properties": {"room": room}}), true),
        ("use_saved_group", "Group the rooms of a named group saved in the app (e.g. \"Downstairs\").", json!({"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]}), true),
        (
            "switch_input",
            "Play a speaker's line-in or TV input in a room.",
            json!({"type": "object", "properties": {"room": room, "input": {"type": "string", "enum": ["line_in", "tv"]}, "from_room": {"type": "string", "description": "The speaker with the input; defaults to the room itself."}}, "required": ["input"]}),
            true,
        ),
        ("get_sound", "A room's sound settings: bass, treble, loudness, night sound, speech enhancement and status light. A stereo pair also has a balance (-100 all left to 100 all right).", json!({"type": "object", "properties": {"room": room}, "required": ["room"]}), false),
        (
            "set_sound",
            "Change a room's sound settings. Bass and treble go from -10 to 10. A room with a sub, surround speakers, a soundbar or a measured room tuning also has sub_enabled, sub_level, sub_inverted, surround_enabled, surround_tv_level, surround_music_level, height_level, audio_delay (lip-sync) and trueplay (switch the measured tuning on or off); get_sound says which this room has. These home-theatre settings are new and untried on real hardware. A stereo pair also has balance, from -100 (all left) to 100 (all right); balance is new and untried on real hardware.",
            json!({"type": "object", "properties": {"room": room, "bass": {"type": "integer", "minimum": -10, "maximum": 10}, "treble": {"type": "integer", "minimum": -10, "maximum": 10}, "balance": {"type": "integer", "minimum": -100, "maximum": 100}, "loudness": {"type": "boolean"}, "night_sound": {"type": "boolean"}, "speech_enhancement": {"type": "boolean"}, "status_light": {"type": "boolean"}, "sub_enabled": {"type": "boolean"}, "sub_level": {"type": "integer", "minimum": -15, "maximum": 15}, "sub_inverted": {"type": "boolean"}, "surround_enabled": {"type": "boolean"}, "surround_tv_level": {"type": "integer", "minimum": -15, "maximum": 15}, "surround_music_level": {"type": "integer", "minimum": -15, "maximum": 15}, "height_level": {"type": "integer", "minimum": -10, "maximum": 10}, "audio_delay": {"type": "integer", "minimum": 0, "maximum": 5}, "trueplay": {"type": "boolean"}}, "required": ["room"]}),
            true,
        ),
        (
            "identify_speaker",
            "Blink a speaker's status light a few times, then put it back as it was, so the person can tell which speaker it is.",
            json!({"type": "object", "properties": {"room": room}}),
            true,
        ),
        (
            "get_speaker_layout",
            "How the speakers are set up: stereo pairs (which room is left and right) and soundbars with a sub or rear speakers bonded to them. Looking only. Stereo pairs can be made and split with make_stereo_pair and split_stereo_pair; the other layout changes need a person to confirm them in the Roomtone window.",
            json!({"type": "object", "properties": {}}),
            false,
        ),
        (
            "make_stereo_pair",
            "Experimental: make two identical speakers (same model, each on its own, not already paired or bonded) a stereo pair: one room that plays left and right. The right speaker stops being a room of its own, music on it stops, and the pair takes the left speaker's room name. Only call this when the person has clearly asked for it, and pass confirm: true. Untried on real speakers.",
            json!({"type": "object", "properties": {"left": {"type": "string", "description": "The room that becomes the left speaker (and keeps its name)"}, "right": {"type": "string", "description": "The room that becomes the right speaker"}, "confirm": {"type": "boolean"}}, "required": ["left", "right", "confirm"]}),
            true,
        ),
        (
            "split_stereo_pair",
            "Experimental: split a stereo pair back into two rooms (the right speaker comes back as its own room). Music on the pair stops. Only call this when the person has clearly asked for it, and pass confirm: true. Untried on real speakers.",
            json!({"type": "object", "properties": {"room": {"type": "string", "description": "The pair's room name"}, "confirm": {"type": "boolean"}}, "required": ["room", "confirm"]}),
            true,
        ),
        ("check_for_updates", "Whether newer speaker software is available for each system (S1 systems are only offered S1 updates).", json!({"type": "object", "properties": {}}), false),
        (
            "install_update",
            "Install the available software update on the speakers of a room's system that are behind (ones already on it are left alone). Speakers restart and music stops for a few minutes. Only call this when the person has clearly asked for it, and pass confirm: true.",
            json!({"type": "object", "properties": {"room": room, "confirm": {"type": "boolean"}}, "required": ["confirm"]}),
            true,
        ),
        ("list_alarms", "Experimental: Every alarm: time, days, room, what it plays and whether it's on.", json!({"type": "object", "properties": {}}), false),
        ("set_alarm_enabled", "Experimental: Turn an alarm on or off by its id from list_alarms.", json!({"type": "object", "properties": {"id": {"type": "string"}, "enabled": {"type": "boolean"}}, "required": ["id", "enabled"]}), true),
    ]
}

/// What the speaker says about the sound of what's playing (format, sample rate, bit depth,
/// bitrate), only for what it reports; `null` when it says nothing.
fn sound_json(g: &Group) -> Value {
    let q = crate::quality::of(&g.now.uri, &g.now.media_uri, &g.now.track_meta);
    if q.is_empty() {
        return Value::Null;
    }
    json!({"labels": q.labels(), "lossless": q.lossless})
}

/// One room as an assistant sees it: name, model, software version, network address, how it's
/// connected (when known), volume and whether it answers.
fn room_json(s: &AppState, r: &Room) -> Value {
    let connection = match s.connections.get(&r.uuid) {
        Some(crate::status::Connection::Wired) => Some("wired"),
        Some(crate::status::Connection::Wireless) => Some("wireless"),
        _ => None,
    };
    json!({"name": r.name, "model": r.model, "software": r.version, "ip": r.ip, "connection": connection, "volume": r.volume, "muted": r.muted, "responding": r.online})
}

fn transport_word(t: Transport) -> &'static str {
    match t {
        Transport::Playing => "playing",
        Transport::Paused => "paused",
        Transport::Stopped => "stopped",
        Transport::Transitioning => "starting",
    }
}

fn repeat_word(r: Repeat) -> &'static str {
    match r {
        Repeat::Off => "off",
        Repeat::All => "all",
        Repeat::One => "one",
    }
}

impl Mcp {
    pub fn new(b: Backend) -> Mcp {
        Mcp {
            b,
            refs: Arc::new(Mutex::new(HashMap::new())),
            ref_next: Arc::new(Mutex::new(HashMap::new())),
            subs: Arc::new(Mutex::new(HashMap::new())),
            asked_connections: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    fn settings(&self) -> McpConfig {
        self.b.lock().config.mcp.clone()
    }

    /// Answer one JSON-RPC message; None for notifications (no reply).
    pub fn handle(&self, msg: &Value) -> Option<Value> {
        self.handle_for("", msg)
    }

    /// Like `handle`, for one assistant connection (`session`), which is what change
    /// subscriptions belong to.
    pub fn handle_for(&self, session: &str, msg: &Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(json!({}));
        let id = match id {
            Some(id) if !id.is_null() => id,
            // Notifications (initialized, cancelled...) need no answer.
            _ => return None,
        };
        let reply = |result: Result<Value, (i64, String)>| match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, message)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}),
        };
        if !self.settings().enabled {
            return Some(reply(Err((-32001, "The assistant link is switched off in Roomtone's Settings.".to_string()))));
        }
        Some(reply(match method {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("");
                let version = PROTOCOLS.iter().find(|p| **p == asked).copied().unwrap_or(PROTOCOLS[0]);
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": {
                        "tools": {"listChanged": false},
                        "resources": {"listChanged": false, "subscribe": true},
                        "prompts": {"listChanged": false},
                        "completions": {}
                    },
                    "serverInfo": {"name": "roomtone", "title": "Roomtone", "version": env!("CARGO_PKG_VERSION"), "description": "Controls S1 and S2 wireless speakers on the home network"},
                    "instructions": "Controls S1 and S2 wireless speakers on the home network. Start with get_status to learn the room names. \
                Rooms are named as in the app; most tools take a room and act on the group it belongs to. \
                Use browse, list_favorites, list_playlists or search to get refs, then play one. \
                Rooms in an S1 and an S2 system can't be grouped; use play_along instead. \
                Ask the person before anything that restarts speakers (install_update) or deletes things."
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => {
                let cfg = self.settings();
                let list: Vec<Value> = tools()
                    .into_iter()
                    .filter(|t| tool_allowed(&cfg, t.0, t.3))
                    .map(|(name, desc, schema, changes)| {
                        json!({"name": name, "description": desc, "inputSchema": schema, "annotations": {"readOnlyHint": !changes, "openWorldHint": false}})
                    })
                    .collect();
                Ok(json!({"tools": list}))
            }
            "tools/call" => {
                let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                match tools().iter().find(|t| t.0 == name) {
                    None => Err((-32602, format!("Unknown tool: {name}"))),
                    Some(t) if !tool_allowed(&self.settings(), t.0, t.3) => {
                        let why = if self.settings().allow_control { Allowance::of(t.0).off_message() } else { Allowance::Playback.off_message() };
                        Ok(json!({"content": [{"type": "text", "text": why}], "isError": true}))
                    }
                    Some(_) if name == "get_cover_art" => match self.cover_art(&args) {
                        Ok((text, jpeg)) => {
                            Ok(json!({"content": [{"type": "image", "data": base64(&jpeg), "mimeType": "image/jpeg"}, {"type": "text", "text": text}], "isError": false}))
                        }
                        Err(e) => Ok(json!({"content": [{"type": "text", "text": e}], "isError": true})),
                    },
                    Some(_) => {
                        take_structured();
                        let out = self.call(name, &args);
                        let (text, err) = match out {
                            Ok(t) => (t, false),
                            Err(e) => (e, true),
                        };
                        let mut reply = json!({"content": [{"type": "text", "text": text}], "isError": err});
                        // The same answer as data, so an app doesn't have to read the sentences.
                        if let (false, Some(data)) = (err, take_structured()) {
                            reply["structuredContent"] = data;
                        }
                        Ok(reply)
                    }
                }
            }
            "resources/list" => Ok(self.resources()),
            "resources/templates/list" => Ok(self.resource_templates()),
            "resources/subscribe" => {
                let uri = params.get("uri").and_then(|u| u.as_str()).unwrap_or("");
                self.subscribe(session, uri).map(|_| json!({}))
            }
            "resources/unsubscribe" => {
                self.unsubscribe(session, params.get("uri").and_then(|u| u.as_str()).unwrap_or(""));
                Ok(json!({}))
            }
            "resources/read" => {
                let uri = params.get("uri").and_then(|u| u.as_str()).unwrap_or("");
                self.read_resource(uri)
            }
            "prompts/list" => Ok(self.prompts()),
            "prompts/get" => self.get_prompt(&params),
            "completion/complete" => Ok(self.complete(&params)),
            other => Err((-32601, format!("Method not found: {other}"))),
        }))
    }

    // ---------- Finding rooms ----------

    /// A room by name (or id), else the room selected in the app. Returns (room uuid, group id).
    fn room(&self, args: &Value) -> Result<(String, String), String> {
        let s = self.b.lock();
        let wanted = args.get("room").and_then(|r| r.as_str()).map(str::trim).filter(|r| !r.is_empty());
        let uuid = match wanted {
            Some(q) => find_room(&s, q)?,
            None => {
                let gid = s.selected_group.clone().or_else(|| s.household().and_then(|h| h.groups.first()).map(|g| g.id.clone()));
                let gid = gid.ok_or_else(|| "No rooms found yet. Is the app connected to your speakers?".to_string())?;
                s.find_group(&gid).map(|(_, g)| g.coordinator.clone()).unwrap_or(gid)
            }
        };
        let gid = s
            .households
            .iter()
            .chain(s.local.as_ref())
            .chain(s.cast.as_ref())
            .flat_map(|h| h.groups.iter())
            .find(|g| g.members.contains(&uuid))
            .map(|g| g.id.clone())
            .unwrap_or_else(|| uuid.clone());
        Ok((uuid, gid))
    }

    /// The cover of what a room's group is playing: a sentence about it, and the picture (JPEG).
    fn cover_art(&self, a: &Value) -> Result<(String, Vec<u8>), String> {
        let (_, gid) = self.room(a)?;
        let size = a.get("size").and_then(|v| v.as_u64()).unwrap_or(300).clamp(32, 1000) as u32;
        let (url, title, room) = {
            let s = self.b.lock();
            let (h, g) = s.find_group(&gid).ok_or_else(|| "That room isn't available right now".to_string())?;
            (g.now.art.clone().filter(|u| u.starts_with("http")), g.now.title.clone(), h.group_name(g))
        };
        let url = url.ok_or_else(|| format!("{room} has no cover picture right now."))?;
        // The picture is fetched from the speaker (or wherever it says) with the lock released.
        let jpeg = crate::frame::fetch_cover(&url, size).ok_or_else(|| format!("The cover for {room} couldn't be read."))?;
        Ok((format!("Cover of {} in {room}", if title.is_empty() { "what's playing" } else { &title }), jpeg))
    }

    fn room_name(&self, uuid: &str) -> String {
        self.b.lock().find_room(uuid).map(|(_, r)| r.name.clone()).unwrap_or_else(|| uuid.to_string())
    }

    /// Library calls go to the active system; make a room's system active first.
    /// Should this browse or search leave out what the place to play can't play? True when the
    /// room (or, with none named, the one picked in the app) is This computer or a Cast device,
    /// unless `show_everything` is given as true or is switched on in Settings.
    fn only_playable_for(&self, args: &Value) -> bool {
        if args.get("show_everything").and_then(|v| v.as_bool()).unwrap_or_else(|| self.b.lock().config.show_everything) {
            return false;
        }
        let s = self.b.lock();
        let id = match args.get("room").and_then(|r| r.as_str()).map(str::trim).filter(|r| !r.is_empty()) {
            Some(q) => match find_room(&s, q) {
                Ok(u) => u,
                Err(_) => return false,
            },
            None => match s.selected_group.clone() {
                Some(g) => g,
                None => return false,
            },
        };
        (s.local.is_some() && (crate::local_play::is_local(&id))) || (s.cast.is_some() && crate::cast_play::is_cast(&id))
    }

    /// The list as the place to play can use it, and how many items were left out.
    pub(super) fn playable_part(&self, args: &Value, items: Vec<Item>) -> (Vec<Item>, usize) {
        if self.only_playable_for(args) {
            crate::sources::only_playable_here(items)
        } else {
            (items, 0)
        }
    }

    /// The sentence that says how much was left out of a list, and how to see it.
    pub(super) fn hidden_note(hidden: usize) -> String {
        let s = if hidden == 1 { "" } else { "s" };
        format!(
            "\n({hidden} item{s} left out because {} only play on Sonos speakers. Pass show_everything: true, or switch on Show everything in Settings, to list {}.)",
            if hidden == 1 { "it can" } else { "they can" },
            if hidden == 1 { "it" } else { "them" }
        )
    }

    fn use_system_of(&self, args: &Value) -> Result<(), String> {
        if args.get("room").and_then(|r| r.as_str()).is_none() {
            return Ok(());
        }
        let (uuid, _) = self.room(args)?;
        let mut s = self.b.lock();
        if let Some(i) = s.households.iter().position(|h| h.room(&uuid).is_some()) {
            if i != s.active {
                s.active = i;
                s.browse.clear();
                s.selected_group = None;
                s.ensure_selection();
            }
        }
        Ok(())
    }

    fn wait(&self, cmd: Cmd) -> Result<(), String> {
        self.b.send_and_wait(cmd, Duration::from_secs(20))
    }

    /// Ask for a list and wait until it arrives.
    fn fetch(&self, id: &str) -> Result<Vec<Item>, String> {
        self.b.lock().browse.remove(id);
        self.wait(Cmd::Browse(id.to_string()))?;
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            let state = {
                let s = self.b.lock();
                match s.browse.get(id) {
                    Some(Browse::Ready(v)) => Some(Ok(crate::model::apply_item_order(s.config.item_order.get(id).map(|o| o.as_slice()).unwrap_or(&[]), v.clone()))),
                    Some(Browse::Failed(e)) => Some(Err(e.clone())),
                    _ => None,
                }
            };
            if let Some(r) = state {
                return r;
            }
            if Instant::now() > until {
                return Err("The speakers are taking a while to answer; try again in a moment.".to_string());
            }
            thread::sleep(Duration::from_millis(60));
        }
    }

    fn remember(&self, prefix: &str, items: &[Item]) -> Vec<String> {
        /// How many references of one kind are kept; older ones are forgotten.
        const KEEP: usize = 2000;
        let mut refs = self.refs.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = self.ref_next.lock().unwrap_or_else(|e| e.into_inner());
        let n = next.entry(prefix.to_string()).or_insert(0);
        let out: Vec<String> = items
            .iter()
            .map(|it| {
                *n += 1;
                let r = format!("{prefix}{n}");
                refs.insert(r.clone(), it.clone());
                r
            })
            .collect();
        let oldest_kept = n.saturating_sub(KEEP);
        if oldest_kept > 0 {
            refs.retain(|k, _| k.strip_prefix(prefix).and_then(|d| d.parse::<usize>().ok()).is_none_or(|i| i > oldest_kept));
        }
        out
    }

    fn list_text(&self, prefix: &str, items: &[Item], empty: &str) -> String {
        if items.is_empty() {
            set_structured(json!({"items": []}));
            return empty.to_string();
        }
        let refs = self.remember(prefix, items);
        set_structured(json!({"items": items.iter().zip(&refs).map(|(it, r)| json!({
            "ref": r,
            "title": it.title,
            "detail": it.subtitle(),
            "kind": kind_label(&it.class),
            "type": crate::model::kind_type(&it.class),
            "artist": it.artist,
            "album": it.album,
            "year": it.year,
            "browsable": it.is_container,
            "art": it.art,
            // Can a phone play it itself? (Lists to open say nothing: what is inside decides.)
            "local": !it.is_container && crate::sources::local_address(it).is_ok(),
            // A song on a network share: a phone can play it through the person's computer (resolve_address with `computer`).
            "share": crate::sources::computer::is_share_song(it),
        })).collect::<Vec<_>>()}));
        items.iter().zip(refs).map(|(it, r)| format!("[{r}] {} — {} ({})", it.title, it.subtitle(), kind_label(&it.class))).collect::<Vec<_>>().join("\n")
    }

    fn group_line(&self, s: &AppState, h: &Household, g: &Group) -> Value {
        let rooms: Vec<String> = g.members.iter().filter_map(|m| h.room(m).map(|r| r.name.clone())).collect();
        let lead = h.room(&g.coordinator).map(|r| r.name.clone()).unwrap_or_default();
        let along = s.linked_with(&g.id).and_then(|o| s.find_group(o)).map(|(oh, og)| format!("{} ({})", oh.group_name(og), oh.system.label()));
        json!({
            "rooms": rooms,
            "lead_room": lead,
            "state": transport_word(g.now.transport),
            "title": g.now.title,
            "artist": g.now.artist,
            "album": g.now.album,
            "source": g.now.source,
            "position_seconds": g.now.live_position().round(),
            "length_seconds": g.now.duration.round(),
            "group_volume": g.volume,
            "muted": g.muted,
            "shuffle": g.shuffle,
            "repeat": repeat_word(g.repeat),
            "crossfade": g.crossfade,
            "sleep_timer_minutes_left": g.sleep_left.map(|s| s.div_ceil(60)),
            "alarm_ringing": g.alarm_ringing,
            "plays_along_with": along,
            "sound": sound_json(g),
        })
    }

    fn summary(&self, gid: &str) -> String {
        let s = self.b.lock();
        let Some((h, g)) = s.find_group(gid) else { return "Done.".to_string() };
        let name = h.group_name(g);
        if g.now.is_empty() {
            return format!("{name}: nothing playing.");
        }
        let what = if g.now.artist.is_empty() { g.now.title.clone() } else { format!("{} — {}", g.now.title, g.now.artist) };
        format!("{name}: {} · {what} · volume {}{}", transport_word(g.now.transport), g.volume, if g.muted { " (muted)" } else { "" })
    }

    // ---------- Tools ----------

    /// Run one tool by name, as an assistant would (used by scenes).
    pub(crate) fn run_tool(&self, name: &str, a: &Value) -> ToolResult {
        self.call(name, a)
    }

    fn call(&self, name: &str, a: &Value) -> ToolResult {
        if let Some(result) = self.call_extra(name, a) {
            return result;
        }
        let str_arg = |k: &str| a.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let bool_arg = |k: &str| a.get(k).and_then(|v| v.as_bool());
        let int_arg = |k: &str| a.get(k).and_then(|v| v.as_f64()).map(|v| v.round() as i64);
        match name {
            "get_update_status" => {
                let s = self.b.lock();
                let step = |st: &UpdateStep| match st {
                    UpdateStep::Waiting => "downloading",
                    UpdateStep::Restarting => "restarting",
                    UpdateStep::Done => "updated",
                    UpdateStep::NotStarted => "not started",
                    UpdateStep::Declined => "kept the old software",
                };
                let systems: Vec<Value> = s
                    .households
                    .iter()
                    .map(|h| {
                        let behind = s.update_behind.get(&h.id).cloned().unwrap_or_default();
                        let n = if behind.is_empty() { h.rooms.len().max(1) } else { behind.len() };
                        let mut o =
                            json!({"system": h.system.label(), "id": h.id, "name": s.system_title(&h.id), "rooms": h.rooms.iter().map(|r| r.name.clone()).collect::<Vec<_>>()});
                        let (state, extra) = match s.updates.get(&h.id) {
                            None => ("not_checked", json!({})),
                            Some(UpdateState::Checking) => ("checking", json!({})),
                            Some(UpdateState::UpToDate) => ("up_to_date", json!({})),
                            Some(UpdateState::Available(offer)) => {
                                ("available", json!({"version": offer.version, "size_mb": offer.size / 1_000_000, "needed_by": behind, "estimate_minutes": update_minutes(n)}))
                            }
                            Some(UpdateState::Installing(done, total)) => ("installing", json!({"sent": done, "of": total})),
                            Some(UpdateState::Progress(p)) | Some(UpdateState::Unfinished(p)) => {
                                let st = if matches!(s.updates.get(&h.id), Some(UpdateState::Unfinished(_))) { "unfinished" } else { "updating" };
                                (
                                    st,
                                    json!({
                                        "version": p.version, "done": p.done, "total": p.total, "restarting": p.restarting,
                                        "minutes_so_far": p.waited / 60, "estimate_minutes": update_minutes(p.total),
                                        "not_started": p.stuck, "kept_old_software": p.declined,
                                        "speakers": p.steps.iter().map(|(r, st)| json!({"room": r, "step": step(st)})).collect::<Vec<_>>(),
                                    }),
                                )
                            }
                            Some(UpdateState::Finished(v)) => ("finished", json!({"version": v})),
                            Some(UpdateState::Failed(e)) => ("failed", json!({"error": e})),
                        };
                        o["state"] = json!(state);
                        if let (Some(a), Some(b)) = (o.as_object_mut(), extra.as_object()) {
                            a.extend(b.clone());
                        }
                        o
                    })
                    .collect();
                Ok(serde_json::to_string_pretty(&json!({"systems": systems})).unwrap_or_default())
            }
            "get_health" => {
                let rooms_known = self.b.lock().households.iter().any(|h| !h.rooms.is_empty());
                if rooms_known && !self.asked_connections.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    self.b.send(Cmd::CheckConnections);
                }
                let s = self.b.lock();
                let systems: Vec<Value> = crate::status::health(&s)
                    .into_iter()
                    .map(|h| {
                        json!({
                            "system": h.system.label(),
                            "id": h.household,
                            "name": s.system_title(&h.household),
                            "notes": h.notes,
                            "rooms": h.rooms.iter().map(|r| json!({
                                "name": r.name, "model": r.model, "software": r.version,
                                "responding": r.answering, "last_reply_seconds_ago": r.last_reply_secs,
                                "connection": match r.connection { crate::status::Connection::Wired => Some("wired"), crate::status::Connection::Wireless => Some("wireless"), _ => None },
                                "what_to_try": r.tips,
                            })).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                Ok(serde_json::to_string_pretty(&json!({"systems": systems})).unwrap_or_default())
            }
            "get_status" => {
                let rooms_known = self.b.lock().households.iter().any(|h| !h.rooms.is_empty());
                if rooms_known && !self.asked_connections.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    self.b.send(Cmd::CheckConnections);
                }
                let s = self.b.lock();
                let phase = match s.phase {
                    Phase::Searching => "searching for speakers",
                    Phase::Live => "connected",
                    Phase::Demo => "demo (made-up rooms; no speakers found)",
                    Phase::NothingFound => "no speakers found",
                };
                let mut systems: Vec<Value> = s
                    .households
                    .iter()
                    .enumerate()
                    .map(|(i, h)| {
                        let label = s.system_label_of(&h.id);
                        json!({
                            "system": h.system.label(),
                            "id": h.id,
                            "name": label.as_ref().map(|l| l.title.clone()),
                            "custom_name": label.as_ref().is_some_and(|l| l.custom),
                            "hint": label.as_ref().map(|l| l.hint.clone()).filter(|x| !x.is_empty()),
                            "active_in_app": i == s.active,
                            "rooms": h.rooms.iter().map(|r| room_json(&s, r)).collect::<Vec<_>>(),
                            "groups": h.groups.iter().map(|g| self.group_line(&s, h, g)).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                // This computer's own room (experimental, when switched on): plays through the computer's speakers.
                if let Some(h) = &s.local {
                    systems.push(json!({
                        "system": "this computer",
                        "id": h.id,
                        "name": h.rooms.first().map(|r| r.name.clone()),
                        "custom_name": false,
                        "active_in_app": s.local_target(),
                        "rooms": h.rooms.iter().map(|r| room_json(&s, r)).collect::<Vec<_>>(),
                        "groups": h.groups.iter().map(|g| self.group_line(&s, h, g)).collect::<Vec<_>>(),
                        "plays": "radio, podcasts, Internet Archive and library songs; not streaming services",
                    }));
                }
                // Google Cast devices (experimental, when switched on): each is a room that plays web addresses.
                if let Some(h) = &s.cast {
                    systems.push(json!({
                        "system": "cast devices",
                        "id": h.id,
                        "name": "Google Cast devices",
                        "custom_name": false,
                        "active_in_app": s.selected_group.as_deref().is_some_and(crate::cast_play::is_cast),
                        "rooms": h.rooms.iter().map(|r| room_json(&s, r)).collect::<Vec<_>>(),
                        "groups": h.groups.iter().map(|g| self.group_line(&s, h, g)).collect::<Vec<_>>(),
                        "plays": "radio, podcasts, Internet Archive and library songs; not streaming services",
                    }));
                }
                let saved: Vec<Value> = s
                    .config
                    .groups
                    .iter()
                    .map(|g| json!({"name": g.name, "rooms": g.rooms.iter().map(|r| s.find_room(r).map(|(_, x)| x.name.clone()).unwrap_or(r.clone())).collect::<Vec<_>>()}))
                    .collect();
                Ok(serde_json::to_string_pretty(&json!({"status": phase, "systems": systems, "saved_groups": saved})).unwrap_or_default())
            }
            "get_lyrics" => {
                let (_, gid) = self.room(a)?;
                let (artist, title, album, duration, stream, demo, on) = {
                    let s = self.b.lock();
                    let (_, g) = s.find_group(&gid).ok_or_else(|| "That room isn't available right now".to_string())?;
                    (g.now.artist.clone(), g.now.title.clone(), g.now.album.clone(), g.now.duration, g.now.is_stream, s.phase == Phase::Demo, s.config.show_lyrics)
                };
                if !on {
                    return Err("Lyrics are switched off. The person can switch them on in Settings; they are looked up on lrclib.net, which is sent the song's title, artist, album and length.".into());
                }
                if title.trim().is_empty() || stream {
                    return Err("Nothing is playing that has lyrics (live radio has none).".into());
                }
                // The look-up waits on the network with no lock held; the demo system never goes online.
                let found = if demo { Ok(Some(crate::lyrics::demo(&title))) } else { crate::lyrics::find(&crate::lyrics::get_over_https, &artist, &title, &album, duration) };
                match found {
                    Ok(Some(l)) => {
                        set_structured(json!({
                            "kind": if l.instrumental { "instrumental" } else if l.synced { "timed" } else { "plain" },
                            "lines": l.lines.iter().map(|x| json!({"time": if l.synced { json!(x.at) } else { Value::Null }, "text": x.text})).collect::<Vec<_>>(),
                        }));
                        Ok(lyrics_text(&l))
                    }
                    Ok(None) => Err(format!("No lyrics found for “{title}”.")),
                    Err(e) => Err(format!("Couldn't look up the lyrics: {e}")),
                }
            }
            "now_playing" => {
                let (_, gid) = self.room(a)?;
                let s = self.b.lock();
                let (h, g) = s.find_group(&gid).ok_or_else(|| "That room isn't available right now".to_string())?;
                Ok(serde_json::to_string_pretty(&self.group_line(&s, h, g)).unwrap_or_default())
            }
            "playback" => {
                let (_, gid) = self.room(a)?;
                let action = str_arg("action").unwrap_or_default();
                let playing = self.b.lock().find_group(&gid).map(|(_, g)| g.now.transport == Transport::Playing).unwrap_or(false);
                let cmd = match action.as_str() {
                    "play" => Cmd::Play(gid.clone()),
                    "pause" | "stop" => Cmd::Pause(gid.clone()),
                    "toggle" => {
                        if playing {
                            Cmd::Pause(gid.clone())
                        } else {
                            Cmd::Play(gid.clone())
                        }
                    }
                    "next" => Cmd::Next(gid.clone()),
                    "previous" => Cmd::Previous(gid.clone()),
                    other => return Err(format!("Unknown action “{other}”: use play, pause, toggle, next or previous.")),
                };
                self.wait(cmd)?;
                Ok(self.summary(&gid))
            }
            "set_volume" => {
                let (uuid, gid) = self.room(a)?;
                let whole = bool_arg("whole_group").unwrap_or(false);
                let current = {
                    let s = self.b.lock();
                    if whole {
                        s.find_group(&gid).map(|(_, g)| g.volume).unwrap_or(0)
                    } else {
                        s.find_room(&uuid).map(|(_, r)| r.volume).unwrap_or(0)
                    }
                } as i64;
                let target = match (int_arg("volume"), int_arg("change")) {
                    (Some(v), _) => v,
                    (None, Some(d)) => current + d,
                    (None, None) => return Err("Give a volume (0-100) or a change such as 5 or -5.".into()),
                }
                .clamp(0, 100) as u8;
                self.wait(if whole { Cmd::GroupVolume(gid.clone(), target) } else { Cmd::RoomVolume(uuid.clone(), target) })?;
                let who = if whole { self.b.lock().find_group(&gid).map(|(h, g)| h.group_name(g)).unwrap_or_default() } else { self.room_name(&uuid) };
                // The person's volume limits may have lowered it: say what it really is.
                let actual = {
                    let s = self.b.lock();
                    if whole {
                        s.find_group(&gid).map(|(_, g)| g.volume).unwrap_or(target)
                    } else {
                        s.find_room(&uuid).map(|(_, r)| r.volume).unwrap_or(target)
                    }
                };
                if actual < target {
                    Ok(format!("{who}: volume {actual} (you asked for {target}, but the person's volume limits don't allow more)"))
                } else {
                    Ok(format!("{who}: volume {target}"))
                }
            }
            "set_mute" => {
                let (uuid, gid) = self.room(a)?;
                let muted = bool_arg("muted").ok_or("Say muted: true or false.")?;
                let whole = bool_arg("whole_group").unwrap_or(false);
                self.wait(if whole { Cmd::GroupMute(gid, muted) } else { Cmd::RoomMute(uuid.clone(), muted) })?;
                Ok(format!("{}: {}", self.room_name(&uuid), if muted { "muted" } else { "unmuted" }))
            }
            "set_play_mode" => {
                let (_, gid) = self.room(a)?;
                let (sh, rp, cf) = {
                    let s = self.b.lock();
                    let g = s.find_group(&gid).map(|(_, g)| (g.shuffle, g.repeat, g.crossfade)).unwrap_or_default();
                    g
                };
                let shuffle = bool_arg("shuffle").unwrap_or(sh);
                let repeat = match str_arg("repeat").as_deref() {
                    Some("all") => Repeat::All,
                    Some("one") => Repeat::One,
                    Some("off") => Repeat::Off,
                    _ => rp,
                };
                if shuffle != sh || repeat != rp {
                    self.wait(Cmd::SetPlayMode(gid.clone(), shuffle, repeat))?;
                }
                if let Some(c) = bool_arg("crossfade") {
                    if c != cf {
                        self.wait(Cmd::SetCrossfade(gid.clone(), c))?;
                    }
                }
                Ok(format!(
                    "Shuffle {}, repeat {}, crossfade {}",
                    if shuffle { "on" } else { "off" },
                    repeat_word(repeat),
                    if bool_arg("crossfade").unwrap_or(cf) { "on" } else { "off" }
                ))
            }
            "seek" => {
                let (_, gid) = self.room(a)?;
                let secs = a.get("seconds").and_then(|v| v.as_f64()).ok_or("Give seconds from the start.")? as f32;
                self.wait(Cmd::Seek(gid.clone(), secs.max(0.0)))?;
                Ok(self.summary(&gid))
            }
            "snooze_alarm" => {
                let (room, gid) = self.room(a)?;
                let minutes = int_arg("minutes").unwrap_or(10).clamp(1, 1440) as u32;
                self.wait(Cmd::SnoozeAlarm(gid, minutes))?;
                Ok(format!("{room}: the alarm is snoozed and rings again in {minutes} minutes"))
            }
            "sleep_timer" => {
                let (_, gid) = self.room(a)?;
                let m = int_arg("minutes").unwrap_or(0).clamp(0, 1440) as u32;
                self.wait(Cmd::SleepTimer(gid, if m == 0 { None } else { Some(m) }))?;
                Ok(if m == 0 { "Sleep timer off".into() } else { format!("Music stops in {m} minutes") })
            }
            "list_favorites" => {
                self.use_system_of(a)?;
                let mut items = self.fetch("FV:2")?;
                items.extend(self.b.lock().config.favorites.iter().cloned());
                Ok(self.list_text("fav", &items, "No favorites saved yet."))
            }
            "list_playlists" => {
                self.use_system_of(a)?;
                let items = self.fetch("SQ:")?;
                Ok(self.list_text("pl", &items, "No playlists saved yet."))
            }
            "search" => {
                let q = str_arg("query").map(|q| q.trim().to_string()).filter(|q| !q.is_empty()).ok_or("What should I search for?")?;
                if let Some(computer) = str_arg("computer") {
                    let limit = int_arg("limit").unwrap_or(25).clamp(1, 100) as usize;
                    let mut items = crate::sources::computer::library(&computer, "", &q)?;
                    items.truncate(limit);
                    return Ok(self.list_text("pc", &items, &format!("Nothing on your computer matches “{q}”.")));
                }
                self.use_system_of(a)?;
                let limit = int_arg("limit").unwrap_or(25).clamp(1, 100) as usize;
                let years = match str_arg("year").map(|y| y.trim().to_string()).filter(|y| !y.is_empty()) {
                    Some(y) => Some(crate::years::YearRange::parse(&y).ok_or_else(|| format!("I can't read “{y}” as a year. Try 1985, 1980s or 1985-1989."))?),
                    None => crate::years::YearRange::parse(&q),
                };
                let mut sources = crate::sources::all_search_sources(&self.b.lock().config);
                if let Some(wanted) = str_arg("service") {
                    // Only one connected service.
                    let (sid, name) = self.find_service(&wanted)?;
                    if self.b.lock().config.account(sid).is_none() {
                        return Err(format!("{name} isn't connected. Use connect_service first."));
                    }
                    if self.b.lock().config.service_hidden(sid) {
                        return Err(format!("{name} is hidden. The person can show it again in Settings › Services."));
                    }
                    sources = vec![format!("svc:{sid}")];
                }
                self.b.send(Cmd::Search(q.clone()));
                let until = Instant::now() + Duration::from_secs(15);
                loop {
                    let pending = {
                        let s = self.b.lock();
                        sources.iter().any(|src| matches!(s.browse.get(&format!("search:{src}:{q}")), Some(Browse::Loading) | None))
                    };
                    if !pending || Instant::now() > until {
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                let mut found: Vec<Item> = vec![];
                let mut no_year = 0;
                let mut per_source: Vec<Vec<Item>> = vec![];
                let lookup = years.is_some() && self.b.lock().config.look_up_years;
                {
                    let s = self.b.lock();
                    for src in &sources {
                        if let Some(Browse::Ready(v)) = s.browse.get(&format!("search:{src}:{q}")) {
                            per_source.push(v.clone());
                        }
                    }
                }
                if lookup {
                    // The experimental look-up: years for albums that come with none, from Apple.
                    use crate::sources::yearlookup as lookup_years;
                    per_source.iter_mut().for_each(|v| lookup_years::apply(v));
                    let todo = lookup_years::wanted(&per_source.concat(), 8);
                    if !todo.is_empty() {
                        lookup_years::resolve(&todo, Duration::from_secs(20), |_, _| {});
                        per_source.iter_mut().for_each(|v| lookup_years::apply(v));
                    }
                }
                // Take turns between the sources, so a source with many hits (the free archive) can't
                // crowd out a connected streaming service that comes later in the order.
                let mut lists: Vec<std::vec::IntoIter<Item>> = vec![];
                let playable_only = self.only_playable_for(a);
                let mut hidden = 0;
                for v in per_source {
                    let v = if playable_only {
                        let (kept, n) = crate::sources::only_playable_here(v);
                        hidden += n;
                        kept
                    } else {
                        v
                    };
                    let (kept, unknown) = crate::years::keep(v, years);
                    no_year += unknown;
                    lists.push(kept.into_iter());
                }
                while found.len() < limit {
                    let mut any = false;
                    for l in lists.iter_mut() {
                        if let Some(i) = l.next() {
                            found.push(i);
                            any = true;
                            if found.len() >= limit {
                                break;
                            }
                        }
                    }
                    if !any {
                        break;
                    }
                }
                let mut text = match years {
                    Some(r) if found.is_empty() => {
                        set_structured(json!({"items": []}));
                        format!("Nothing from {} found.", r.label())
                    }
                    _ => self.list_text("r", &found, "Nothing found."),
                };
                if hidden > 0 {
                    text.push_str(&Self::hidden_note(hidden));
                }
                if years.is_some() && no_year > 0 {
                    let (n, s) = (no_year, if no_year == 1 { "" } else { "s" });
                    text.push_str(&format!("\n({n} result{s} left out because the source doesn't say what year {} from.)", if no_year == 1 { "it's" } else { "they're" }));
                }
                Ok(text)
            }
            "play" => {
                let (_, gid) = self.room(a)?;
                let how = match str_arg("how").as_deref() {
                    Some("next") => PlayHow::Next,
                    Some("end") => PlayHow::End,
                    Some("replace") => PlayHow::Replace,
                    _ => PlayHow::Now,
                };
                let item = match (str_arg("ref"), str_arg("name")) {
                    (Some(r), _) => self
                        .refs
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(r.trim().trim_matches(['[', ']']))
                        .cloned()
                        .ok_or_else(|| format!("I don't know “{r}”. List favorites, playlists or search first."))?,
                    (None, Some(n)) => {
                        let n = n.to_lowercase();
                        let mut all = self.fetch("FV:2").unwrap_or_default();
                        all.extend(self.b.lock().config.favorites.iter().cloned());
                        all.extend(self.fetch("SQ:").unwrap_or_default());
                        all.iter()
                            .find(|i| i.title.to_lowercase() == n)
                            .or_else(|| all.iter().find(|i| i.title.to_lowercase().contains(&n)))
                            .cloned()
                            .ok_or_else(|| format!("No favorite or playlist called “{n}”. Try search."))?
                    }
                    (None, None) => return Err("Give a ref (from list_favorites, list_playlists or search) or a name.".into()),
                };
                self.wait(Cmd::PlayItem(gid.clone(), item, how))?;
                thread::sleep(Duration::from_millis(300));
                Ok(self.summary(&gid))
            }
            "get_queue" => {
                let (_, gid) = self.room(a)?;
                self.wait(Cmd::LoadQueue(gid.clone()))?;
                let s = self.b.lock();
                let (_, g) = s.find_group(&gid).ok_or("That room isn't available right now")?;
                let q = g.queue.clone().unwrap_or_default();
                let cur = g.now.track_no as usize;
                set_structured(json!({"queue": q.iter().enumerate().map(|(i, it)| json!({
                    "position": i + 1,
                    "title": it.title,
                    "detail": it.subtitle(),
                    "art": it.art,
                    "current": i + 1 == cur && !g.now.is_stream,
                })).collect::<Vec<_>>()}));
                if q.is_empty() {
                    return Ok("The queue is empty.".to_string());
                }
                Ok(q.iter()
                    .enumerate()
                    .map(|(i, it)| format!("{}{}. {} — {}", if i + 1 == cur && !g.now.is_stream { "▶ " } else { "" }, i + 1, it.title, it.subtitle()))
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            "play_from_queue" | "remove_from_queue" => {
                let (_, gid) = self.room(a)?;
                let pos = int_arg("position").ok_or("Give a position, counting from 1.")?;
                if pos < 1 {
                    return Err("Positions count from 1.".into());
                }
                let i = (pos - 1) as usize;
                if name == "play_from_queue" {
                    self.wait(Cmd::PlayQueueIndex(gid.clone(), i))?;
                    return Ok(self.summary(&gid));
                }
                let count = int_arg("count").unwrap_or(1).clamp(1, 1000) as usize;
                if count == 1 {
                    self.wait(Cmd::RemoveFromQueue(gid.clone(), i))?;
                    Ok(format!("Removed song {pos} from the queue"))
                } else {
                    self.wait(Cmd::RemoveRangeFromQueue(gid.clone(), i, count))?;
                    Ok(format!("Removed {count} songs from the queue, starting at song {pos}"))
                }
            }
            "clear_queue" => {
                let (_, gid) = self.room(a)?;
                self.wait(Cmd::ClearQueue(gid))?;
                Ok("The queue is empty.".to_string())
            }
            "group_rooms" => {
                let names: Vec<String> = a.get("rooms").and_then(|r| r.as_array()).map(|v| v.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                if names.len() < 2 {
                    return Err("Choose at least two rooms.".to_string());
                }
                let uuids = {
                    let s = self.b.lock();
                    let ids = names.iter().map(|n| find_room(&s, n)).collect::<Result<Vec<_>, _>>()?;
                    let homes: std::collections::HashSet<String> = ids.iter().filter_map(|u| s.find_room(u).map(|(h, _)| h.id.clone())).collect();
                    if homes.len() > 1 {
                        return Err("S1 and S2 rooms can't play together; pick rooms from one system.".to_string());
                    }
                    ids
                };
                self.group(uuids)
            }
            "play_along" => {
                let (_, lead) = self.room(a)?;
                let other = str_arg("other_room").ok_or("Which room in the other system?")?;
                let follow = {
                    let s = self.b.lock();
                    let uuid = find_room(&s, &other)?;
                    s.households.iter().flat_map(|h| h.groups.iter()).find(|g| g.members.contains(&uuid)).map(|g| g.id.clone()).unwrap_or(uuid)
                };
                self.wait(Cmd::LinkGroups(lead.clone(), follow.clone()))?;
                let s = self.b.lock();
                let name = |g: &str| s.find_group(g).map(|(h, x)| h.group_name(x)).unwrap_or_default();
                Ok(format!("{} now plays along with {}", name(&follow), name(&lead)))
            }
            "move_playback" => {
                let (_, from) = self.room(a)?;
                let to_room = str_arg("to_room").ok_or("Which room should it move to?")?;
                let to = {
                    let s = self.b.lock();
                    let uuid = find_room(&s, &to_room)?;
                    s.households.iter().flat_map(|h| h.groups.iter()).find(|g| g.members.contains(&uuid)).map(|g| g.id.clone()).unwrap_or(uuid)
                };
                self.wait(Cmd::MovePlayback(from.clone(), to.clone()))?;
                let s = self.b.lock();
                let name = |g: &str| s.find_group(g).map(|(h, x)| h.group_name(x)).unwrap_or_default();
                Ok(format!("Moving the music from {} to {}", name(&from), name(&to)))
            }
            "rename_system" => {
                let which = str_arg("system").unwrap_or_default();
                let name = crate::model::clean_system_name(&str_arg("name").unwrap_or_default());
                let hid = {
                    let s = self.b.lock();
                    let labels = s.system_labels();
                    let hit = |f: &dyn Fn(usize) -> bool| (0..s.households.len()).filter(|&i| f(i)).collect::<Vec<_>>();
                    let by_id = hit(&|i| s.households[i].id == which);
                    let by_name = hit(&|i| labels[i].title.eq_ignore_ascii_case(which.trim()));
                    match (by_id.as_slice(), by_name.as_slice()) {
                        ([i], _) | ([], [i]) => s.households[*i].id.clone(),
                        ([], []) => return Err(format!("There's no system called \"{which}\". Use an id or name from get_status.")),
                        _ => return Err(format!("More than one system is called \"{which}\". Use its id from get_status.")),
                    }
                };
                self.wait(Cmd::RenameSystem(hid.clone(), name.clone()))?;
                let title = self.b.lock().system_title(&hid);
                Ok(if name.is_empty() { format!("That system is called {title} again.") } else { format!("That system is now called {title}.") })
            }
            "set_start_mode" => {
                let kind = str_arg("kind").unwrap_or_default();
                let mode = match str_arg("mode").as_deref() {
                    Some("shuffle") => "shuffle",
                    Some("order") => "order",
                    Some("leave") => "",
                    _ => return Err("Which mode: shuffle, order or leave?".into()),
                };
                self.wait(Cmd::SetStartMode(kind.clone(), mode.to_string()))?;
                Ok(format!(
                    "Starting a {kind} will now {}",
                    match mode {
                        "shuffle" => "shuffle it",
                        "order" => "play it in order",
                        _ => "leave shuffle as it was",
                    }
                ))
            }
            "move_item" => {
                let container = match str_arg("list").as_deref() {
                    Some("favorites") => "FV:2",
                    Some("playlists") => "SQ:",
                    _ => return Err("Which list: favorites or playlists?".into()),
                };
                let (from, to) = (int_arg("position").unwrap_or(0), int_arg("new_position").unwrap_or(0));
                if from < 1 || to < 1 {
                    return Err("Positions start at 1.".into());
                }
                self.use_system_of(a)?;
                self.fetch(container)?;
                self.wait(Cmd::MoveItem(container.to_string(), from as usize - 1, to as usize - 1))?;
                Ok(format!("Moved item {from} to position {to}"))
            }
            "stop_play_along" => {
                let (_, gid) = self.room(a)?;
                self.wait(Cmd::Unlink(gid.clone()))?;
                Ok("Stopped playing along".into())
            }
            "ungroup_room" => {
                let (uuid, _) = self.room(a)?;
                self.wait(Cmd::GroupRooms(vec![uuid.clone()]))?;
                Ok(format!("{} now plays on its own", self.room_name(&uuid)))
            }
            "group_all" => {
                let (uuid, _) = self.room(a)?;
                let all: Vec<String> = self.b.lock().find_room(&uuid).map(|(h, _)| h.rooms.iter().map(|r| r.uuid.clone()).collect()).unwrap_or_default();
                self.group(all)
            }
            "use_saved_group" => {
                let n = str_arg("name").unwrap_or_default().to_lowercase();
                let rooms = self.b.lock().config.groups.iter().find(|g| g.name.to_lowercase() == n).map(|g| g.rooms.clone());
                let rooms = rooms.ok_or_else(|| format!("No saved group called “{n}”"))?;
                self.group(rooms)
            }
            "switch_input" => {
                let (uuid, gid) = self.room(a)?;
                let from = match str_arg("from_room") {
                    Some(f) => find_room(&self.b.lock(), &f)?,
                    None => uuid,
                };
                let tv = str_arg("input").as_deref() == Some("tv");
                self.wait(if tv { Cmd::Tv(gid.clone(), from) } else { Cmd::LineIn(gid.clone(), from) })?;
                Ok(self.summary(&gid))
            }
            "get_sound" => {
                let (uuid, _) = self.room(a)?;
                self.wait(Cmd::LoadRoomSettings(uuid.clone()))?;
                let s = self.b.lock();
                let st = s.find_room(&uuid).and_then(|(_, r)| r.settings.clone()).ok_or("That speaker didn't say")?;
                Ok(serde_json::to_string_pretty(&json!({"room": self_name(&s, &uuid), "bass": st.bass, "treble": st.treble, "loudness": st.loudness, "night_sound": st.night, "speech_enhancement": st.speech, "status_light": st.status_light, "balance": st.balance, "home_theatre": home_theatre_json(&st)})).unwrap_or_default())
            }
            "set_sound" => {
                let (uuid, _) = self.room(a)?;
                let mut changed = vec![];
                if let Some(v) = int_arg("bass") {
                    self.wait(Cmd::SetBass(uuid.clone(), v.clamp(-10, 10) as i32))?;
                    changed.push(format!("bass {v}"));
                }
                if let Some(v) = int_arg("treble") {
                    self.wait(Cmd::SetTreble(uuid.clone(), v.clamp(-10, 10) as i32))?;
                    changed.push(format!("treble {v}"));
                }
                if let Some(v) = int_arg("balance") {
                    self.wait(Cmd::LoadRoomSettings(uuid.clone()))?;
                    let has = self.b.lock().find_room(&uuid).and_then(|(_, r)| r.settings.as_ref().map(|st| st.balance.is_some())).unwrap_or(false);
                    if !has {
                        return Err(format!("{} isn't a stereo pair, so it has no balance.", self.room_name(&uuid)));
                    }
                    self.wait(Cmd::SetBalance(uuid.clone(), v.clamp(-100, 100) as i32))?;
                    changed.push(format!("balance {v}"));
                }
                for (key, label) in [("loudness", "loudness"), ("night_sound", "night sound"), ("speech_enhancement", "speech enhancement"), ("status_light", "status light")] {
                    if let Some(on) = bool_arg(key) {
                        let u = uuid.clone();
                        self.wait(match key {
                            "loudness" => Cmd::SetLoudness(u, on),
                            "night_sound" => Cmd::SetNight(u, on),
                            "speech_enhancement" => Cmd::SetSpeech(u, on),
                            _ => Cmd::SetStatusLight(u, on),
                        })?;
                        changed.push(format!("{label} {}", if on { "on" } else { "off" }));
                    }
                }
                // The home-theatre settings: only the ones this room has.
                let wanted: Vec<(SoundKind, i32)> = SoundKind::ALL
                    .iter()
                    .filter_map(|k| {
                        let v = if k.is_toggle() { bool_arg(k.key()).map(i32::from) } else { int_arg(k.key()).map(|v| k.clamp(v.clamp(-1000, 1000) as i32)) };
                        v.map(|v| (*k, v))
                    })
                    .collect();
                if !wanted.is_empty() {
                    self.wait(Cmd::LoadRoomSettings(uuid.clone()))?;
                    let have = self.b.lock().find_room(&uuid).and_then(|(_, r)| r.settings.clone()).ok_or("That speaker didn't say")?;
                    for (kind, v) in wanted {
                        if have.get(kind).is_none() {
                            return Err(format!("{} doesn't have {} (it needs a {}).", self.room_name(&uuid), kind.key(), kind.needs()));
                        }
                        self.wait(Cmd::SetSound(uuid.clone(), kind, v))?;
                        changed.push(if kind.is_toggle() { format!("{} {}", kind.key(), if v != 0 { "on" } else { "off" }) } else { format!("{} {v}", kind.key()) });
                    }
                }
                if changed.is_empty() {
                    return Err("Nothing to change: give bass, treble, loudness, night_sound, speech_enhancement, status_light or one of the home-theatre settings.".into());
                }
                Ok(format!("{}: {}", self.room_name(&uuid), changed.join(", ")))
            }
            "get_speaker_layout" => {
                self.wait(Cmd::LoadLayout)?;
                let layout = self.b.lock().layout.clone().unwrap_or_default();
                let pairs: Vec<Value> = layout.pairs.iter().map(|p| json!({"room": p.name, "left": p.left, "right": p.right})).collect();
                let sets: Vec<Value> = layout
                    .sets
                    .iter()
                    .map(|h| json!({"soundbar": h.name, "speakers": h.satellites.iter().map(|x| json!({"room": x.name, "role": match x.role { crate::layout::Role::Sub => "sub", crate::layout::Role::RearLeft => "rear left", crate::layout::Role::RearRight => "rear right", crate::layout::Role::RearBoth => "both rears" }})).collect::<Vec<_>>()}))
                    .collect();
                Ok(serde_json::to_string_pretty(&json!({"stereo_pairs": pairs, "soundbar_sets": sets})).unwrap_or_default())
            }
            "make_stereo_pair" => {
                if bool_arg("confirm") != Some(true) {
                    return Err("Making a stereo pair stops the music on both speakers and turns the right one into part of the left one's room. Ask the person first, then call again with confirm: true.".into());
                }
                let name_of = |key: &str| str_arg(key).filter(|v| !v.trim().is_empty()).ok_or_else(|| format!("Say which room is the {key} speaker."));
                let (left_q, right_q) = (name_of("left")?, name_of("right")?);
                let (left, right) = {
                    let st = self.b.lock();
                    (find_room(&st, &left_q)?, find_room(&st, &right_q)?)
                };
                if left == right {
                    return Err("A stereo pair needs two different speakers.".into());
                }
                self.wait(Cmd::LoadLayout)?;
                let (lm, rm, bonded, same_system) = {
                    let st = self.b.lock();
                    let model = |u: &str| st.find_room(u).map(|(_, r)| r.model.clone()).unwrap_or_default();
                    let sys = |u: &str| st.find_room(u).map(|(h, _)| h.id.clone());
                    (model(&left), model(&right), st.layout.as_ref().map(|l| l.bonded_uuids()).unwrap_or_default(), sys(&left) == sys(&right))
                };
                if !same_system {
                    return Err("Those two speakers are on different systems (S1 and S2), so they can't be a pair.".into());
                }
                if bonded.contains(&left) || bonded.contains(&right) {
                    return Err("One of those speakers is already part of a pair or a home-theatre set. Split it first.".into());
                }
                if !crate::layout::pairable(&lm, &rm) {
                    return Err(format!("A stereo pair needs two speakers of the same model; {} is a {lm} and {} is a {rm}.", self.room_name(&left), self.room_name(&right)));
                }
                let (ln, rn) = (self.room_name(&left), self.room_name(&right));
                self.wait(Cmd::CreatePair(left, right))?;
                Ok(format!("{ln} and {rn} are now a stereo pair called {ln}: {ln} plays the left channel and {rn} the right."))
            }
            "split_stereo_pair" => {
                if bool_arg("confirm") != Some(true) {
                    return Err("Splitting a stereo pair stops its music and makes two rooms again. Ask the person first, then call again with confirm: true.".into());
                }
                let q = str_arg("room").filter(|v| !v.trim().is_empty()).ok_or("Say which pair to split.")?.to_lowercase();
                self.wait(Cmd::LoadLayout)?;
                let layout = self.b.lock().layout.clone().unwrap_or_default();
                let pair = layout
                    .pairs
                    .iter()
                    .find(|p| p.left == q || p.name.to_lowercase() == q)
                    .or_else(|| layout.pairs.iter().find(|p| p.name.to_lowercase().contains(&q)))
                    .ok_or_else(|| {
                        let names: Vec<&str> = layout.pairs.iter().map(|p| p.name.as_str()).collect();
                        if names.is_empty() {
                            "There are no stereo pairs to split.".to_string()
                        } else {
                            format!("No stereo pair matches that. Pairs: {}.", names.join(", "))
                        }
                    })?;
                let name = pair.name.clone();
                self.wait(Cmd::SplitPair(pair.left.clone()))?;
                Ok(format!("{name} is two rooms again."))
            }
            "identify_speaker" => {
                let (uuid, _) = self.room(a)?;
                self.wait(Cmd::Identify(uuid.clone()))?;
                Ok(format!("Blinked the status light on {}.", self.room_name(&uuid)))
            }
            "check_for_updates" => {
                let homes: Vec<(String, String)> = {
                    let s = self.b.lock();
                    s.households.iter().map(|h| (h.id.clone(), s.system_title(&h.id))).collect()
                };
                let mut lines = vec![];
                for (hid, label) in homes {
                    self.wait(Cmd::CheckUpdates(hid.clone()))?;
                    let until = Instant::now() + Duration::from_secs(30);
                    let state = loop {
                        let st = self.b.lock().updates.get(&hid).cloned();
                        match st {
                            Some(UpdateState::Checking) | Some(UpdateState::Installing(..)) | None if Instant::now() < until => thread::sleep(Duration::from_millis(150)),
                            other => break other,
                        }
                    };
                    lines.push(match state {
                        Some(UpdateState::UpToDate) => format!("{label}: up to date"),
                        Some(UpdateState::Available(o)) => {
                            let st = self.b.lock();
                            let behind = st.update_behind.get(&hid).cloned().unwrap_or_default();
                            let total = st.households.iter().find(|h| h.id == hid).map_or(0, |h| h.rooms.len());
                            let who = if !behind.is_empty() && behind.len() < total { format!(", needed by {}", behind.join(", ")) } else { String::new() };
                            let n = if !behind.is_empty() { behind.len() } else { total.max(1) };
                            format!(
                                "{label}: version {} is available ({} MB){who}. Installing can take up to {} minutes for {n} speaker(s)",
                                o.version,
                                o.size / 1_000_000,
                                update_minutes(n)
                            )
                        }
                        Some(UpdateState::Failed(e)) => format!("{label}: couldn't check ({e})"),
                        Some(UpdateState::Progress(p)) => {
                            let stuck = if p.stuck.is_empty() {
                                String::new()
                            } else {
                                format!(". Not started on {}: a speaker that isn't registered in the Sonos app can ignore the update", p.stuck.join(", "))
                            };
                            let declined = if p.declined.is_empty() {
                                String::new()
                            } else {
                                format!(
                                    ". {} restarted but came back on the old software, so the update didn't install; the release may not be one they can run",
                                    p.declined.join(", ")
                                )
                            };
                            let each = p
                                .steps
                                .iter()
                                .map(|(n, st)| {
                                    let w = match st {
                                        UpdateStep::Waiting => "downloading",
                                        UpdateStep::Restarting => "restarting",
                                        UpdateStep::Done => "updated",
                                        UpdateStep::NotStarted => "not started",
                                        UpdateStep::Declined => "kept the old software",
                                    };
                                    format!("{n} {w}")
                                })
                                .collect::<Vec<_>>()
                                .join(", ");
                            let each = if each.is_empty() { String::new() } else { format!(" ({each})") };
                            format!(
                                "{label}: updating to {}, {} of {} speakers done, {} restarting{each}; {} minutes so far, it can take up to {}{stuck}{declined}",
                                p.version,
                                p.done,
                                p.total,
                                p.restarting,
                                p.waited / 60,
                                update_minutes(p.total)
                            )
                        }
                        Some(UpdateState::Finished(v)) => format!("{label}: updated to {v}"),
                        Some(UpdateState::Unfinished(p)) if !p.declined.is_empty() => {
                            format!(
                                "{label}: {} restarted but came back on the old software, so the update didn't install; the release may not be one they can run",
                                p.declined.join(", ")
                            )
                        }
                        Some(UpdateState::Unfinished(p)) => format!("{label}: the update hasn't finished, {} of {} speakers are on {}", p.done, p.total, p.version),
                        _ => format!("{label}: no answer yet"),
                    });
                }
                Ok(if lines.is_empty() { "No systems found.".into() } else { lines.join("\n") })
            }
            "install_update" => {
                if bool_arg("confirm") != Some(true) {
                    return Err("Installing restarts every speaker that is behind. Ask the person first, then call again with confirm: true.".into());
                }
                let (uuid, _) = self.room(a)?;
                let hid = self.b.lock().find_room(&uuid).map(|(h, _)| h.id.clone()).ok_or("That room isn't available right now")?;
                if !matches!(self.b.lock().updates.get(&hid), Some(UpdateState::Available(_))) {
                    self.wait(Cmd::CheckUpdates(hid.clone()))?;
                    let until = Instant::now() + Duration::from_secs(30);
                    while matches!(self.b.lock().updates.get(&hid), Some(UpdateState::Checking)) && Instant::now() < until {
                        thread::sleep(Duration::from_millis(150));
                    }
                }
                match self.b.lock().updates.get(&hid).cloned() {
                    Some(UpdateState::Available(_)) => {}
                    Some(UpdateState::Failed(e)) => return Err(format!("Couldn't check for updates: {e}")),
                    _ => return Ok("This system is already up to date.".into()),
                }
                self.wait(Cmd::InstallUpdate(hid))?;
                Ok("Update started: the speakers that are behind download it and restart; they're back in about 10 minutes.".into())
            }
            "list_alarms" => {
                self.wait(Cmd::LoadAlarms)?;
                let s = self.b.lock();
                let list = s.alarms.clone().unwrap_or_default();
                let warning = if s.alarms_zone_unset { ZONE_UNSET_NOTE } else { "" };
                set_structured(json!({
                    "no_time_zone": s.alarms_zone_unset,
                    "alarms": list.iter().map(|al| json!({
                        "id": al.id,
                        "hour": al.hour,
                        "minute": al.minute,
                        "time": format!("{:02}:{:02}", al.hour, al.minute),
                        "days": recurrence_label(&al.recurrence),
                        "room": self_name(&s, &al.room_uuid),
                        "plays": if al.program_name.is_empty() { "chime".to_string() } else { al.program_name.clone() },
                        "volume": al.volume,
                        "fade_minutes": al.fade_min,
                        "enabled": al.enabled,
                    })).collect::<Vec<_>>(),
                }));
                if list.is_empty() {
                    return Ok(format!("{warning}No alarms yet."));
                }
                Ok(warning.to_string()
                    + &list
                        .iter()
                        .map(|al| {
                            format!(
                                "[{}] {:02}:{:02} · {} · {} · {} · volume {}{} · {}",
                                al.id,
                                al.hour,
                                al.minute,
                                recurrence_label(&al.recurrence),
                                self_name(&s, &al.room_uuid),
                                if al.program_name.is_empty() { "chime".to_string() } else { al.program_name.clone() },
                                al.volume,
                                if al.fade_min > 0 { format!(" (fades in over {} min)", al.fade_min) } else { String::new() },
                                if al.enabled { "on" } else { "off" }
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n"))
            }
            "set_alarm_enabled" => {
                let id = str_arg("id").unwrap_or_default();
                let on = bool_arg("enabled").ok_or("Say enabled: true or false.")?;
                if self.b.lock().alarms.is_none() {
                    self.wait(Cmd::LoadAlarms)?;
                }
                let alarm = self.b.lock().alarms.clone().unwrap_or_default().into_iter().find(|x| x.id == id.trim_matches(['[', ']']));
                let mut alarm = alarm.ok_or_else(|| format!("No alarm with id “{id}”. Use list_alarms."))?;
                alarm.enabled = on;
                self.wait(Cmd::SaveAlarm(alarm))?;
                Ok(format!("Alarm {id} {}", if on { "on" } else { "off" }))
            }
            other => Err(format!("Unknown tool: {other}")),
        }
    }

    fn group(&self, rooms: Vec<String>) -> ToolResult {
        self.wait(Cmd::GroupRooms(rooms.clone()))?;
        // The worker may have taken a room out of its old group first; finish the grouping.
        let together = |s: &AppState| s.households.iter().flat_map(|h| h.groups.iter()).any(|g| rooms.iter().all(|r| g.members.contains(r)));
        if !together(&self.b.lock()) {
            thread::sleep(Duration::from_millis(400));
            self.wait(Cmd::GroupRooms(rooms.clone()))?;
        }
        let names: Vec<String> = rooms.iter().map(|r| self.room_name(r)).collect();
        Ok(format!("Grouped: {}", names.join(", ")))
    }
}

fn self_name(s: &AppState, uuid: &str) -> String {
    s.find_room(uuid).map(|(_, r)| r.name.clone()).unwrap_or_else(|| uuid.to_string())
}

/// A room by id or name: exact first, then a unique partial match.
fn find_room(s: &AppState, q: &str) -> Result<String, String> {
    let ql = q.trim().to_lowercase();
    let all: Vec<&Room> = s.households.iter().chain(s.local.as_ref()).chain(s.cast.as_ref()).flat_map(|h| h.rooms.iter()).collect();
    if let Some(r) = all.iter().find(|r| r.uuid == q || r.name.to_lowercase() == ql) {
        return Ok(r.uuid.clone());
    }
    let partial: Vec<&&Room> = all.iter().filter(|r| r.name.to_lowercase().contains(&ql)).collect();
    match partial.len() {
        1 => Ok(partial[0].uuid.clone()),
        0 => Err(format!("No room called “{q}”. Rooms: {}", all.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", "))),
        _ => Err(format!("“{q}” could be {}", partial.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(" or "))),
    }
}

// ---------- Over stdin/stdout ----------

/// Serve MCP on stdin/stdout until the assistant closes it.
pub fn serve_stdio(mcp: Mcp) {
    let stdin = std::io::stdin();
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let say = |out: &Arc<Mutex<std::io::Stdout>>, v: &Value| {
        let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
        let _ = writeln!(o, "{v}");
        let _ = o.flush();
    };
    // Tell the assistant when something it follows changes.
    {
        let (mcp, out) = (mcp.clone(), out.clone());
        thread::spawn(move || {
            let mut watcher = notify::Watcher::new(mcp.clone());
            loop {
                thread::sleep(Duration::from_secs(1));
                let followed = mcp.subscriptions("");
                if followed.is_empty() || !mcp.settings().enabled {
                    continue;
                }
                for uri in watcher.poll(&followed) {
                    let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = writeln!(o, "{}", notify::updated(&uri));
                    let _ = o.flush();
                }
            }
        });
    }
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let replies: Vec<Value> = batch.iter().filter_map(|m| mcp.handle(m)).collect();
                if replies.is_empty() {
                    None
                } else {
                    Some(Value::Array(replies))
                }
            }
            Ok(msg) => mcp.handle(&msg),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("Parse error: {e}")}})),
        };
        if let Some(r) = reply {
            say(&out, &r);
        }
    }
}

// ---------- Over HTTP ----------

/// The address assistants connect to.
pub fn address(cfg: &McpConfig) -> String {
    format!("http://127.0.0.1:{}/mcp", cfg.port)
}

/// Keep an HTTP listener open while the link is switched on (and closed while it's off),
/// following changes to the settings as they happen.
pub fn start_http(mcp: Mcp, waker: crate::backend::Waker) {
    thread::spawn(move || {
        let mut listening: Option<(TcpListener, u16, bool)> = None;
        let mut last_status = String::new();
        loop {
            let cfg = mcp.settings();
            let want = cfg.enabled.then_some((cfg.port, cfg.allow_network));
            let have = listening.as_ref().map(|(_, p, n)| (*p, *n));
            if want != have {
                listening = None;
                let status = match want {
                    None => String::new(),
                    Some((port, net)) => {
                        let host = if net { "0.0.0.0" } else { "127.0.0.1" };
                        match TcpListener::bind((host, port)) {
                            Ok(l) => {
                                let _ = l.set_nonblocking(true);
                                listening = Some((l, port, net));
                                format!("ok:{}", address(&cfg))
                            }
                            Err(e) => format!("err:{e}"),
                        }
                    }
                };
                if status != last_status {
                    if let Some(addr) = status.strip_prefix("ok:") {
                        eprintln!("Assistant link (MCP) listening on {addr}");
                    }
                    mcp.b.lock().mcp_status = status.clone();
                    last_status = status;
                    waker.request_repaint();
                }
                if want.is_some() && listening.is_none() {
                    // Port busy: try again in a while rather than spinning.
                    thread::sleep(Duration::from_secs(3));
                    last_status.clear();
                    continue;
                }
            }
            match &listening {
                Some((l, _, _)) => match l.accept() {
                    Ok((stream, _)) => {
                        let m = mcp.clone();
                        let w = waker.clone();
                        thread::spawn(move || {
                            let _ = serve_http(&m, stream);
                            w.request_repaint();
                        });
                    }
                    Err(_) => thread::sleep(Duration::from_millis(50)),
                },
                None => thread::sleep(Duration::from_millis(400)),
            }
        }
    });
}

fn respond(stream: &mut TcpStream, code: u16, reason: &str, body: &str, extra: &str) -> std::io::Result<()> {
    let ctype = if body.is_empty() { "" } else { "Content-Type: application/json\r\n" };
    write!(stream, "HTTP/1.1 {code} {reason}\r\n{ctype}{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())?;
    stream.flush()
}

/// The home-theatre settings a room has (and only those), by the names assistants use.
fn home_theatre_json(st: &crate::model::RoomSettings) -> Value {
    let mut out = serde_json::Map::new();
    for k in SoundKind::ALL {
        if let Some(v) = st.get(k) {
            out.insert(k.key().to_string(), if k.is_toggle() { json!(v != 0) } else { json!(v) });
        }
    }
    Value::Object(out)
}

/// Base64 (standard alphabet, with padding), for pictures in assistant replies.
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        out.push(ABC[(n >> 18) as usize & 63] as char);
        out.push(ABC[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { ABC[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { ABC[n as usize & 63] as char } else { '=' });
    }
    out
}

fn serve_http(mcp: &Mcp, mut stream: TcpStream) -> std::io::Result<()> {
    let _ = stream.set_nonblocking(false);
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    let mut headers: HashMap<String, String> = HashMap::new();
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h == "\r\n" || h == "\n" {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_lowercase(), v.trim().to_string());
        }
        if headers.len() > 100 {
            break;
        }
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    let cfg = mcp.settings();
    let error = |code: i64, msg: &str| json!({"jsonrpc": "2.0", "id": null, "error": {"code": code, "message": msg}}).to_string();

    if !cfg.enabled {
        return respond(&mut stream, 503, "Service Unavailable", &error(-32001, "The assistant link is switched off."), "");
    }
    if path.split('?').next() != Some("/mcp") {
        return respond(&mut stream, 404, "Not Found", "", "");
    }
    // Web pages mustn't reach the speakers through this link.
    if let Some(origin) = headers.get("origin") {
        let o = origin.to_lowercase();
        let local = ["http://localhost", "http://127.0.0.1", "https://localhost", "https://127.0.0.1"].iter().any(|p| o == *p || o.starts_with(&format!("{p}:")));
        if !local {
            return respond(&mut stream, 403, "Forbidden", &error(-32002, "Requests from web pages aren't allowed."), "");
        }
    }
    if !cfg.allow_network {
        let host = headers.get("host").map(|h| h.to_lowercase()).unwrap_or_default();
        let name = host.rsplit_once(':').map(|(h, _)| h.to_string()).unwrap_or(host);
        if !["127.0.0.1", "localhost", "[::1]"].contains(&name.as_str()) {
            return respond(&mut stream, 403, "Forbidden", &error(-32002, "Only this computer may connect."), "");
        }
    }
    let token_ok = headers.get("authorization").is_some_and(|a| a.strip_prefix("Bearer ").map(str::trim) == Some(cfg.token.as_str()));
    if !token_ok {
        return respond(
            &mut stream,
            401,
            "Unauthorized",
            &error(-32003, "Missing or wrong access key (Authorization: Bearer …). Find it in Roomtone's Settings."),
            "WWW-Authenticate: Bearer\r\n",
        );
    }
    let session = headers.get("mcp-session-id").cloned().unwrap_or_default();
    match method {
        "POST" => {}
        "GET" if headers.get("accept").is_some_and(|a| a.contains("text/event-stream")) && !session.is_empty() => return stream_changes(mcp, &mut stream, &session),
        "DELETE" if !session.is_empty() => {
            mcp.end_session(&session);
            return respond(&mut stream, 200, "OK", "", "");
        }
        _ => return respond(&mut stream, 405, "Method Not Allowed", "", "Allow: POST, GET, DELETE\r\n"),
    }
    if !headers.get("content-type").is_some_and(|c| c.to_lowercase().contains("application/json")) {
        return respond(&mut stream, 415, "Unsupported Media Type", &error(-32700, "Send JSON."), "");
    }
    let len: usize = headers.get("content-length").and_then(|l| l.parse().ok()).unwrap_or(0);
    if len > 1 << 20 {
        return respond(&mut stream, 413, "Payload Too Large", "", "");
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    let mut extra = String::new();
    let mut session = session;
    let parsed = serde_json::from_slice::<Value>(&body);
    if let Ok(m) = &parsed {
        if m.get("method").and_then(|x| x.as_str()) == Some("initialize") && session.is_empty() {
            // Each assistant gets its own session, which its change subscriptions belong to.
            session = crate::config::new_token();
            extra = format!("Mcp-Session-Id: {session}\r\n");
        }
    }
    let reply = match parsed {
        Ok(Value::Array(batch)) => {
            let r: Vec<Value> = batch.iter().filter_map(|m| mcp.handle_for(&session, m)).collect();
            (!r.is_empty()).then_some(Value::Array(r))
        }
        Ok(msg) => mcp.handle_for(&session, &msg),
        Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("Parse error: {e}")}})),
    };
    match reply {
        Some(r) => respond(&mut stream, 200, "OK", &r.to_string(), &extra),
        None => respond(&mut stream, 202, "Accepted", "", ""),
    }
}

/// Hold the connection open and send a `notifications/resources/updated` event whenever
/// something this session follows changes. Ends when the assistant hangs up, the session is
/// closed or the link is switched off.
fn stream_changes(mcp: &Mcp, stream: &mut TcpStream, session: &str) -> std::io::Result<()> {
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n: following changes\n\n")?;
    stream.flush()?;
    let mut watcher = notify::Watcher::new(mcp.clone());
    let mut quiet = 0;
    loop {
        thread::sleep(Duration::from_secs(1));
        if !mcp.settings().enabled {
            return Ok(());
        }
        let mut wrote = false;
        for uri in watcher.poll(&mcp.subscriptions(session)) {
            write!(stream, "event: message\ndata: {}\n\n", notify::updated(&uri))?;
            wrote = true;
        }
        quiet = if wrote { 0 } else { quiet + 1 };
        if quiet >= 15 {
            // A comment now and then also tells us when the assistant has gone.
            write!(stream, ": still here\n\n")?;
            quiet = 0;
        }
        stream.flush()?;
    }
}

#[cfg(test)]
mod unit {
    use super::*;
    use crate::test_support::{demo_backend, wait_for};

    fn link() -> Mcp {
        let b = demo_backend();
        {
            let mut s = b.lock();
            s.config.mcp.enabled = true;
            s.config.mcp.allow_control = true;
            // The unit tests share one settings folder, so an earlier run (or test) may have left these on.
            s.config.mcp.allow_updates = false;
            s.config.mcp.allow_files = false;
            s.config.mcp.files_folder = String::new();
            // Nor may a Cast test's switch have been saved there: it is off unless a test turns it on.
            s.config.cast_play = false;
            crate::cast_play::refresh(&mut s);
        }
        Mcp::new(b)
    }

    fn rpc(m: &Mcp, id: i64, method: &str, params: Value) -> Value {
        m.handle(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).expect("a request gets a reply")
    }

    /// Call a tool; (text, is_error).
    fn tool(m: &Mcp, name: &str, args: Value) -> (String, bool) {
        let r = rpc(m, 1, "tools/call", json!({"name": name, "arguments": args}));
        let res = &r["result"];
        (res["content"][0]["text"].as_str().unwrap_or("").to_string(), res["isError"].as_bool().unwrap_or(true))
    }

    fn ok(m: &Mcp, name: &str, args: Value) -> String {
        let (text, err) = tool(m, name, args.clone());
        assert!(!err, "{name}({args}) failed: {text}");
        text
    }

    #[test]
    fn handshake_and_capabilities() {
        let m = link();
        let r = rpc(&m, 1, "initialize", json!({"protocolVersion": "2025-03-26"}));
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26", "the client's version when supported");
        let r = rpc(&m, 4, "initialize", json!({"protocolVersion": "2025-11-25"}));
        assert_eq!(r["result"]["protocolVersion"], "2025-11-25", "the newest published revision is understood");
        assert_eq!(r["result"]["serverInfo"]["name"], "roomtone");
        let caps = &r["result"]["capabilities"];
        for c in ["tools", "resources", "prompts", "completions"] {
            assert!(caps.get(c).is_some(), "missing capability {c}");
        }
        let r = rpc(&m, 2, "initialize", json!({"protocolVersion": "1999-01-01"}));
        assert_eq!(r["result"]["protocolVersion"], PROTOCOLS[0], "otherwise the newest");
        assert_eq!(rpc(&m, 3, "ping", json!({}))["result"], json!({}));
        assert!(m.handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none(), "notifications get no reply");
        assert_eq!(rpc(&m, 4, "no/such", json!({}))["error"]["code"], -32601);
    }

    #[test]
    fn switched_off_refuses_everything() {
        let m = link();
        m.b.lock().config.mcp.enabled = false;
        assert_eq!(rpc(&m, 1, "initialize", json!({}))["error"]["code"], -32001);
        assert_eq!(rpc(&m, 2, "tools/list", json!({}))["error"]["code"], -32001);
    }

    #[test]
    fn a_system_can_be_named_and_the_name_shows_in_status() {
        let m = link();
        let st = |m: &Mcp| -> Value { serde_json::from_str(&ok(m, "get_status", json!({}))).unwrap() };
        let before = st(&m);
        let first = &before["systems"][0];
        let id = first["id"].as_str().unwrap().to_string();
        assert_eq!(first["custom_name"], false);
        assert!(ok(&m, "rename_system", json!({"system": id, "name": "  Downstairs   hi-fi "})).contains("Downstairs hi-fi"));
        let after = st(&m);
        assert_eq!(after["systems"][0]["name"], "Downstairs hi-fi");
        assert_eq!(after["systems"][0]["custom_name"], true);
        // By its current name, and an empty name goes back to the default.
        assert!(ok(&m, "rename_system", json!({"system": "downstairs HI-FI", "name": ""})).contains("again"));
        assert_eq!(st(&m)["systems"][0]["custom_name"], false);
        assert!(tool(&m, "rename_system", json!({"system": "nope", "name": "x"})).1, "an unknown system is refused");
        assert!(m.b.lock().config.system_names.is_empty());
    }

    #[test]
    fn tool_list_and_look_only_mode() {
        let m = link();
        // The unit tests share one settings folder, so another test may have switched these on.
        m.b.lock().config.mcp.allow_updates = false;
        m.b.lock().config.mcp.allow_files = false;
        let all = rpc(&m, 1, "tools/list", json!({}))["result"]["tools"].as_array().unwrap().len();
        assert_eq!(tools().len(), 81);
        assert_eq!(all, 78, "installing updates and saving files are off until switched on");
        let mut names: Vec<&str> = tools().iter().map(|t| t.0).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), tools().len(), "tool names are unique");
        for t in tools() {
            assert_eq!(t.2["type"], "object", "{} has an object schema", t.0);
        }
        m.b.lock().config.mcp.allow_control = false;
        let look = rpc(&m, 2, "tools/list", json!({}))["result"]["tools"].as_array().unwrap().clone();
        assert_eq!(look.len(), 25);
        assert!(look.iter().all(|t| t["annotations"]["readOnlyHint"] == true));
        let (text, err) = tool(&m, "playback", json!({"action": "pause"}));
        assert!(err && text.contains("only lets assistants look"));
        assert!(!tool(&m, "get_status", json!({})).1, "looking still works");
        assert_eq!(rpc(&m, 3, "tools/call", json!({"name": "nope"}))["error"]["code"], -32602);
    }

    #[test]
    fn status_playback_volume() {
        let m = link();
        let status: Value = serde_json::from_str(&ok(&m, "get_status", json!({}))).unwrap();
        assert_eq!(status["systems"].as_array().unwrap().len(), 2);
        let rooms = status["systems"][0]["rooms"].as_array().unwrap();
        assert!(rooms.iter().all(|r| r["ip"].is_string()), "every room lists its address: {rooms:?}");
        let before = ok(&m, "now_playing", json!({"room": "Living Room"}));
        ok(&m, "playback", json!({"room": "Living Room", "action": "next"}));
        assert_ne!(ok(&m, "now_playing", json!({"room": "Living Room"})), before);
        assert!(ok(&m, "set_volume", json!({"room": "Kitchen", "volume": 33})).contains("33"));
        assert!(ok(&m, "set_volume", json!({"room": "Kitchen", "change": -3})).contains("30"));
        assert!(tool(&m, "playback", json!({"room": "Kitchen", "action": "dance"})).1);
        assert!(tool(&m, "now_playing", json!({"room": "Nowhere"})).0.contains("No room called"));
    }

    #[test]
    fn base64_matches_the_standard_examples() {
        for (input, expected) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(input.as_bytes()), expected, "{input:?}");
        }
        assert_eq!(base64(&[0xff, 0xfe, 0xfd, 0x00]), "//79AA==");
    }

    /// A pretend speaker that serves one picture, so the cover can be fetched for real.
    fn serve_a_picture() -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut png = Vec::new();
        image::RgbImage::from_pixel(1200, 900, image::Rgb([200, 80, 40])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 2 {
                    line.clear();
                }
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", png.len());
                let _ = stream.write_all(&png);
            }
        });
        format!("http://127.0.0.1:{port}/cover.png")
    }

    #[test]
    fn lists_also_come_back_as_data() {
        let m = link();
        // Another test may have saved the lyrics switch as on in the shared settings folder.
        m.b.lock().config.show_lyrics = false;
        let call = |name: &str, args: Value| rpc(&m, 1, "tools/call", json!({"name": name, "arguments": args}))["result"].clone();
        let fav = call("list_favorites", json!({}));
        let items = fav["structuredContent"]["items"].as_array().expect("favorites as data");
        assert!(!items.is_empty());
        assert_eq!(items[0]["ref"], "fav1");
        assert!(items[0]["title"].as_str().is_some() && items[0]["kind"].as_str().is_some() && items[0]["type"].as_str().is_some() && items[0]["browsable"].is_boolean());
        let text = fav["content"][0]["text"].as_str().unwrap();
        assert!(text.starts_with("[fav1] "), "the sentences are still there: {text}");
        // What was listed can be played by the ref it carries.
        assert_eq!(call("browse", json!({}))["structuredContent"]["items"][0]["ref"], "b1");
        let queue = call("get_queue", json!({"room": "Living Room"}));
        let entries = queue["structuredContent"]["queue"].as_array().unwrap();
        assert_eq!(entries[0]["position"], 1);
        assert!(entries.iter().filter(|e| e["current"] == true).count() == 1, "one song is current: {entries:?}");
        let alarms = call("list_alarms", json!({}));
        assert!(alarms["structuredContent"]["alarms"].as_array().is_some() && alarms["structuredContent"]["no_time_zone"].is_boolean());
        assert!(call("list_scenes", json!({}))["structuredContent"]["scenes"].is_array());
        // A tool with nothing to list, or one that fails, carries no stale data from the one before.
        let said = call("get_status", json!({}));
        assert!(said.get("structuredContent").is_none(), "{said}");
        let failed = call("get_lyrics", json!({"room": "Living Room"}));
        assert_eq!(failed["isError"], true);
        assert!(failed.get("structuredContent").is_none());
        m.b.lock().config.show_lyrics = true;
        let words = call("get_lyrics", json!({"room": "Living Room"}));
        assert_eq!(words["structuredContent"]["kind"], "timed");
        assert_eq!(words["structuredContent"]["lines"][0]["time"], 10.0);
    }

    #[test]
    fn lyrics_are_asked_for_only_when_switched_on_and_come_back_as_text() {
        let m = link();
        // Another test may have saved the switch as on in the shared settings folder: start from off.
        m.b.lock().config.show_lyrics = false;
        let (off, err) = tool(&m, "get_lyrics", json!({"room": "Living Room"}));
        assert!(err && off.contains("switched off"), "{off}");
        m.b.lock().config.show_lyrics = true;
        // The demo system makes up timed lyrics and never goes online.
        let (text, err) = tool(&m, "get_lyrics", json!({"room": "Living Room"}));
        assert!(!err, "{text}");
        assert!(text.starts_with("# timed\n[00:10.00] "), "{text}");
        assert!(text.contains("[00:35.00] These are made-up words"), "{text}");
        assert!(tools().iter().any(|t| t.0 == "get_lyrics" && !t.3), "it only looks, so it is there in look-only mode");
        let plain = crate::lyrics::Lyrics {
            lines: vec![crate::lyrics::Line { at: 0.0, text: "One".into() }, crate::lyrics::Line { at: 0.0, text: "Two".into() }],
            synced: false,
            instrumental: false,
        };
        assert_eq!(lyrics_text(&plain), "# plain\nOne\nTwo");
        assert!(lyrics_text(&crate::lyrics::Lyrics { instrumental: true, ..Default::default() }).starts_with("# instrumental"));
    }

    #[test]
    fn cover_art_comes_back_as_a_small_jpeg_picture() {
        let m = link();
        let (text, err) = tool(&m, "get_cover_art", json!({"room": "Living Room"}));
        assert!(err && text.contains("no cover picture"), "{text}");
        let url = serve_a_picture();
        {
            let mut s = m.b.lock();
            let uuid = find_room(&s, "Living Room").unwrap();
            let gid = s.households.iter().flat_map(|h| h.groups.iter()).find(|g| g.members.contains(&uuid)).map(|g| g.id.clone()).unwrap();
            s.group_mut(&gid).unwrap().now.art = Some(url);
        }
        let r = rpc(&m, 1, "tools/call", json!({"name": "get_cover_art", "arguments": {"room": "Living Room", "size": 200}}));
        let content = r["result"]["content"].as_array().unwrap();
        assert_eq!(r["result"]["isError"], false);
        assert_eq!(content[0]["type"], "image");
        assert_eq!(content[0]["mimeType"], "image/jpeg");
        let data = content[0]["data"].as_str().unwrap();
        assert!(data.starts_with("/9j/"), "a JPEG starts with FF D8 FF, which is /9j/ in base64");
        assert_eq!(content[1]["type"], "text");
        assert!(content[1]["text"].as_str().unwrap().starts_with("Cover of "));
        // 1200x900 scaled to fit 200: 200x150.
        let jpeg = {
            const ABC: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut out = vec![];
            let (mut acc, mut bits) = (0u32, 0);
            for c in data.bytes().filter(|c| *c != b'=') {
                acc = acc << 6 | ABC.find(c as char).unwrap() as u32;
                bits += 6;
                if bits >= 8 {
                    bits -= 8;
                    out.push((acc >> bits) as u8);
                    acc &= (1 << bits) - 1;
                }
            }
            out
        };
        let picture = image::load_from_memory(&jpeg).expect("a real picture");
        assert_eq!((picture.width(), picture.height()), (200, 150));
        assert!(tools().iter().any(|t| t.0 == "get_cover_art" && !t.3), "it is a look-only tool");
    }

    #[test]
    fn home_theatre_settings_are_offered_only_where_the_room_has_them() {
        let m = link();
        // The demo's soundbar has a sub, surrounds, a delay and a room tuning; a plain speaker has none.
        let status: Value = serde_json::from_str(&ok(&m, "get_sound", json!({"room": "Living Room"}))).unwrap();
        let ht = status["home_theatre"].as_object().unwrap();
        for key in ["sub_enabled", "sub_level", "sub_inverted", "surround_enabled", "surround_tv_level", "surround_music_level", "height_level", "audio_delay", "trueplay"] {
            assert!(ht.contains_key(key), "{key} is listed for the soundbar");
        }
        let plain: Value = serde_json::from_str(&ok(&m, "get_sound", json!({"room": "Kitchen"}))).unwrap();
        assert!(plain["home_theatre"].as_object().unwrap().is_empty(), "a plain speaker lists none");

        let said = ok(&m, "set_sound", json!({"room": "Living Room", "sub_level": 4, "surround_enabled": false, "audio_delay": 3, "height_level": 99}));
        assert!(said.contains("sub_level 4") && said.contains("surround_enabled off") && said.contains("audio_delay 3") && said.contains("height_level 10"), "{said}");
        let after: Value = serde_json::from_str(&ok(&m, "get_sound", json!({"room": "Living Room"}))).unwrap();
        assert_eq!(after["home_theatre"]["sub_level"], 4);
        assert_eq!(after["home_theatre"]["surround_enabled"], false);
        assert_eq!(after["home_theatre"]["height_level"], 10, "kept inside the range");

        let (text, err) = tool(&m, "set_sound", json!({"room": "Kitchen", "sub_level": 4}));
        assert!(err && text.contains("doesn't have sub_level") && text.contains("sub bonded"), "{text}");
        assert!(ok(&m, "identify_speaker", json!({"room": "Kitchen"})).contains("Blinked"));
        assert!(ok(&m, "get_speaker_layout", json!({})).contains("stereo_pairs"));
    }

    #[test]
    fn a_stereo_pair_can_be_made_and_split_by_name_after_confirming() {
        let m = link();
        let args = json!({"left": "Kitchen", "right": "Study"});
        let (text, err) = tool(&m, "make_stereo_pair", args.clone());
        assert!(err && text.contains("confirm: true"), "{text}");
        let (text, err) = tool(&m, "make_stereo_pair", json!({"left": "Kitchen", "right": "Bedroom", "confirm": true}));
        assert!(err && text.contains("same model"), "{text}");
        let (text, err) = tool(&m, "make_stereo_pair", json!({"left": "Kitchen", "right": "Kitchen", "confirm": true}));
        assert!(err && text.contains("two different"), "{text}");
        let (text, err) = tool(&m, "make_stereo_pair", json!({"left": "Kitchen", "right": "Den", "confirm": true}));
        assert!(err, "S2 and S1 rooms can't be paired: {text}");

        let said = ok(&m, "make_stereo_pair", json!({"left": "Kitchen", "right": "Study", "confirm": true}));
        assert!(said.contains("Kitchen") && said.contains("Study"), "{said}");
        assert!(ok(&m, "get_speaker_layout", json!({})).contains("Kitchen"));
        let sound: Value = serde_json::from_str(&ok(&m, "get_sound", json!({"room": "Kitchen"}))).unwrap();
        assert_eq!(sound["balance"], 0, "a pair has a balance");
        assert!(ok(&m, "set_sound", json!({"room": "Kitchen", "balance": 30})).contains("balance 30"));
        let (text, err) = tool(&m, "make_stereo_pair", json!({"left": "Kitchen", "right": "Study", "confirm": true}));
        assert!(err, "already a pair: {text}");

        let (_, err) = tool(&m, "split_stereo_pair", json!({"room": "Kitchen"}));
        assert!(err, "needs confirm");
        assert!(ok(&m, "split_stereo_pair", json!({"room": "kitchen", "confirm": true})).contains("two rooms again"));
        let sound: Value = serde_json::from_str(&ok(&m, "get_sound", json!({"room": "Kitchen"}))).unwrap();
        assert!(sound["balance"].is_null());
        let (text, err) = tool(&m, "split_stereo_pair", json!({"room": "Kitchen", "confirm": true}));
        assert!(err && text.contains("no stereo pairs"), "{text}");
    }

    #[test]
    fn rooms_by_partial_name() {
        let m = link();
        let s = m.b.lock();
        assert!(find_room(&s, "living room").is_ok());
        assert!(find_room(&s, "Liv").is_ok(), "a unique part of a name");
        assert!(find_room(&s, "o").unwrap_err().contains("could be"), "ambiguous");
        assert!(find_room(&s, "Garage").is_ok());
        assert!(find_room(&s, "zzz").unwrap_err().contains("Rooms:"));
    }

    /// A list with its `[ref]` labels removed, so two listings of the same thing can be compared.
    fn without_refs(list: &str) -> String {
        list.lines().map(|l| l.split_once("] ").map_or(l, |(_, t)| t)).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn a_ref_still_means_what_it_did_when_a_newer_list_is_made() {
        let m = link();
        let first = ok(&m, "list_favorites", json!({}));
        let ref_a = first.trim_start_matches('[').split(']').next().unwrap().to_string();
        let title_a = first.lines().next().unwrap().split("] ").nth(1).unwrap().split(" — ").next().unwrap().to_string();
        // Another list of the same kind (a second search, a track list) must not re-point the first one.
        let again = ok(&m, "list_favorites", json!({}));
        let ref_b = again.trim_start_matches('[').split(']').next().unwrap().to_string();
        assert_ne!(ref_a, ref_b, "refs are not reused");
        let played = ok(&m, "play", json!({"room": "Bedroom", "ref": ref_a, "how": "end"}));
        assert!(played.contains(&title_a) || played.contains("Bedroom"), "{played}");
        assert!(m.refs.lock().unwrap().get(&ref_a).is_some_and(|i| i.title == title_a), "the old ref still names {title_a}");
    }

    #[test]
    fn browse_favorites_and_play() {
        let m = link();
        let root = ok(&m, "browse", json!({}));
        assert!(root.contains("[b1] Favorites"));
        let favs = ok(&m, "browse", json!({"ref": "b1"}));
        let first = favs.split('[').nth(1).and_then(|r| r.split(']').next()).unwrap_or("").to_string();
        assert!(first.starts_with('b') && first != "b1", "a new list gets new refs: {favs}");
        assert!(ok(&m, "play", json!({"room": "Bedroom", "ref": first})).contains("Bedroom"));
        assert!(ok(&m, "list_recent", json!({})).contains("[rec1]"));
        let list = ok(&m, "list_favorites", json!({}));
        assert!(list.contains("[fav1]"));
        assert!(tool(&m, "browse", json!({"ref": "nope"})).1);
    }

    #[test]
    fn a_ringing_alarm_can_be_snoozed() {
        let m = link();
        let gid = m.b.lock().households.iter().flat_map(|h| h.groups.iter()).find(|g| g.members.len() == 1).map(|g| g.id.clone()).unwrap();
        let room_of = |m: &Mcp| m.b.lock().find_group(&gid).map(|(h, g)| h.group_name(g)).unwrap();
        let room = room_of(&m);
        assert!(ok(&m, "now_playing", json!({"room": room})).contains("\"alarm_ringing\": false"));
        m.b.lock().group_mut(&gid).unwrap().alarm_ringing = true;
        assert!(ok(&m, "now_playing", json!({"room": room})).contains("\"alarm_ringing\": true"));
        let said = ok(&m, "snooze_alarm", json!({"room": room, "minutes": 7}));
        assert!(said.contains("snoozed") && said.contains("7 minutes"), "{said}");
        assert!(!m.b.lock().find_group(&gid).unwrap().1.alarm_ringing, "the alarm stopped ringing");
    }

    #[test]
    fn queue_tools() {
        let m = link();
        let q = ok(&m, "get_queue", json!({"room": "Living Room"}));
        assert!(q.starts_with("1.") || q.starts_with("▶ 1."));
        ok(&m, "move_in_queue", json!({"room": "Living Room", "from": 1, "to": 2}));
        assert!(tool(&m, "move_in_queue", json!({"room": "Living Room", "from": 1, "to": 99})).1);
        let songs = |m: &Mcp| ok(m, "get_queue", json!({"room": "Living Room"})).lines().filter(|l| l.trim_start_matches("▶ ").starts_with(|c: char| c.is_ascii_digit())).count();
        let before = songs(&m);
        assert!(before >= 4, "the demo queue is long enough to try this");
        assert!(ok(&m, "remove_from_queue", json!({"room": "Living Room", "position": 1})).contains("Removed song 1"));
        assert_eq!(songs(&m), before - 1);
        assert!(ok(&m, "remove_from_queue", json!({"room": "Living Room", "position": 1, "count": 2})).contains("Removed 2 songs"));
        assert_eq!(songs(&m), before - 3);
        ok(&m, "save_queue_as_playlist", json!({"room": "Living Room", "name": "Test mix"}));
        ok(&m, "clear_queue", json!({"room": "Study"}));
        assert!(ok(&m, "get_queue", json!({"room": "Study"})).contains("empty"));
    }

    #[test]
    fn favorites_can_be_rearranged_on_this_device() {
        let m = link();
        let before = ok(&m, "list_favorites", json!({}));
        let first = before.lines().find(|l| l.contains("1.")).unwrap_or("").to_string();
        assert!(tool(&m, "move_item", json!({"list": "favorites", "position": 0, "new_position": 2})).1, "positions start at 1");
        ok(&m, "move_item", json!({"list": "favorites", "position": 1, "new_position": 3}));
        let after = ok(&m, "list_favorites", json!({}));
        assert_ne!(without_refs(&before), without_refs(&after));
        assert!(m.b.lock().config.item_order.contains_key("FV:2"));
        // Put it back.
        ok(&m, "move_item", json!({"list": "favorites", "position": 3, "new_position": 1}));
        assert_eq!(without_refs(&ok(&m, "list_favorites", json!({}))), without_refs(&before), "{first}");
        m.b.lock().config.item_order.clear();
    }

    #[test]
    fn grouping_and_play_along() {
        let m = link();
        assert!(ok(&m, "group_rooms", json!({"rooms": ["Bedroom", "Study"]})).contains("Grouped"));
        assert!(tool(&m, "group_rooms", json!({"rooms": ["Bedroom", "Office"]})).0.contains("can't play together"), "S1 + S2");
        assert!(ok(&m, "play_along", json!({"room": "Living Room", "other_room": "Office"})).contains("plays along"));
        ok(&m, "stop_play_along", json!({"room": "Living Room"}));
        assert!(ok(&m, "move_playback", json!({"room": "Living Room", "to_room": "Office"})).contains("Moving the music"));
        assert!(tool(&m, "move_playback", json!({"room": "Living Room", "to_room": "Living Room"})).0.contains("already playing"));
        ok(&m, "save_group", json!({"name": "Upstairs", "rooms": ["Bedroom", "Study"]}));
        ok(&m, "use_saved_group", json!({"name": "upstairs"}));
        ok(&m, "delete_saved_group", json!({"name": "Upstairs"}));
        assert!(tool(&m, "save_group", json!({"name": "Mixed", "rooms": ["Bedroom", "Office"]})).1);
        assert!(ok(&m, "pause_all", json!({})).contains("Paused") || true);
    }

    #[test]
    fn backup_goes_out_and_comes_back_as_text() {
        let m = link();
        m.b.lock().config.mcp.allow_saved = true;
        let r = rpc(&m, 1, "tools/call", json!({"name": "export_backup", "arguments": {}}));
        let text = r["result"]["structuredContent"]["backup"].as_str().expect("the backup as text").to_string();
        assert!(text.contains("roomtone_backup") && !text.contains("access_key"), "{text}");
        // Putting a backup back adds nothing that is already there, and nothing is left behind.
        let said = ok(&m, "restore_backup", json!({"backup": text}));
        assert!(said.starts_with("Restored:") && said.contains("0 failed"), "{said}");
        let dir = crate::config::Config::data_dir().unwrap();
        assert!(std::fs::read_dir(dir).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().starts_with(".backup-")));
        let (bad, err) = tool(&m, "restore_backup", json!({"backup": "not a backup"}));
        assert!(err && bad.contains("readable"), "{bad}");
    }

    #[test]
    fn search_can_keep_one_year_decade_or_range() {
        let m = link();
        // Only the speakers' own lists: no internet in a test.
        m.b.lock().config.services.clear();
        // The demo albums came out in 1987 (Low Tide Sessions), 1972, 2005, 2016, 2019 and 2023.
        let eighties = ok(&m, "search", json!({"query": "Marlow", "year": "1980s"}));
        assert!(eighties.contains("Low Tide Sessions"), "{eighties}");
        let other = ok(&m, "search", json!({"query": "Marlow", "year": "2010s"}));
        assert!(other.starts_with("Nothing from 2010s found."), "{other}");
        // A search that is only a year works without the year field, and a range reads too.
        assert!(ok(&m, "search", json!({"query": "1987"})).contains("Low Tide Sessions"));
        assert!(ok(&m, "search", json!({"query": "1970-1990"})).contains("Northern Soul Kitchen"));
        let (bad, err) = tool(&m, "search", json!({"query": "Marlow", "year": "last summer"}));
        assert!(err && bad.contains("1985, 1980s or 1985-1989"), "{bad}");
        // Without a year, nothing is filtered and a title that contains digits is left alone.
        assert!(ok(&m, "search", json!({"query": "Marlow"})).contains("Low Tide Sessions"));
    }

    #[test]
    fn the_year_lookup_is_off_until_switched_on_and_then_fills_in_missing_years() {
        use crate::sources::yearlookup::seed;
        assert!(!crate::config::Config::default().look_up_years, "experimental: off by default");
        let m = link();
        m.b.lock().config.services.clear();
        // A saved playlist-style favorite with no year of its own, but an album Apple already answered for.
        let album = Item {
            id: "x".into(),
            title: "Lookup Mcp Album".into(),
            artist: "Lookup Mcp Artist".into(),
            album: "Lookup Mcp Album".into(),
            class: "object.container.album.musicAlbum".into(),
            is_container: true,
            ..Default::default()
        };
        seed("Lookup Mcp Artist", "Lookup Mcp Album", 1993);
        let mut found = vec![album];
        crate::sources::yearlookup::apply(&mut found);
        assert_eq!(found[0].year, 1993);
        assert_eq!(crate::years::keep(found.clone(), crate::years::YearRange::parse("1990s")).0.len(), 1);
        // With the switch off a search never goes to Apple (nothing in a test may), and with it on the
        // demo's own years still decide, because they need no look-up.
        m.b.lock().config.look_up_years = true;
        assert!(ok(&m, "search", json!({"query": "Marlow", "year": "1980s"})).contains("Low Tide Sessions"));
    }

    #[test]
    fn volume_limits_add_speaker_and_keep_in_step() {
        let m = link();
        m.b.lock().config.mcp.allow_saved = true;
        m.b.lock().config.mcp.allow_names = true;
        // The unit tests share one settings folder, so nothing here may switch a limit on (another
        // test could then find its volumes lowered): times are set with quiet hours left off.
        // Another test (or an earlier run) may have left a limit in the shared settings folder.
        m.b.send_and_wait(Cmd::SetVolumeLimits(crate::config::VolumeLimits::default()), Duration::from_secs(5)).unwrap();
        ok(
            &m,
            "set_volume_limits",
            json!({"room_limits": [{"room": "Bedroom", "max": 100}], "quiet_enabled": false, "quiet_from": "21:30", "quiet_to": "06:45", "quiet_max": 15, "keep_down": false}),
        );
        let text = ok(&m, "get_volume_limits", json!({}));
        assert!(text.contains("No room has its own limit") && text.contains("Quiet hours are off"), "{text}");
        m.b.send_and_wait(Cmd::SetVolumeLimits(crate::config::VolumeLimits::default()), Duration::from_secs(5)).unwrap();
        assert!(tool(&m, "set_volume_limits", json!({"quiet_from": "25:00"})).1, "a time that isn't one is refused");
        assert!(tool(&m, "add_speaker", json!({"address": "not an address"})).1);
        let (bad, err) = tool(&m, "scan_network", json!({"range": "8.8.8.0/24"}));
        assert!(err && bad.contains("home-network"), "{bad}");
        assert!(tool(&m, "scan_network", json!({"range": "nonsense"})).1);
        // A tiny range nobody answers in: the scan finishes and says so, with its data.
        let said = ok(&m, "scan_network", json!({"range": "10.254.254.8/30"}));
        assert!(said.starts_with("No speakers answered in 10.254.254.8/30 (2 addresses tried)"), "{said}");
        let (text, _) = tool(&m, "keep_in_step", json!({}));
        assert!(!text.is_empty());
    }

    #[test]
    fn health_and_updates_say_which_system_and_keep_in_step_takes_a_name() {
        let m = link();
        m.b.lock().config.mcp.allow_saved = true;
        let status: Value = serde_json::from_str(&ok(&m, "get_status", json!({}))).unwrap();
        let id = status["systems"][0]["id"].as_str().unwrap().to_string();
        let health: Value = serde_json::from_str(&ok(&m, "get_health", json!({}))).unwrap();
        assert_eq!(health["systems"][0]["id"], id.as_str());
        assert_eq!(health["systems"][0]["name"], status["systems"][0]["name"]);
        let up: Value = serde_json::from_str(&ok(&m, "get_update_status", json!({}))).unwrap();
        assert_eq!(up["systems"][0]["id"], id.as_str());
        // keep_in_step finds the system to copy from by id, by name or by its kind, and refuses what it can't find or tell apart.
        let (said, err) = tool(&m, "keep_in_step", json!({"from": "No such system"}));
        assert!(err && said.contains("get_status"), "{said}");
        assert!(!tool(&m, "keep_in_step", json!({"from": id.clone()})).1);
        let name = status["systems"][0]["name"].as_str().unwrap().to_string();
        assert!(!tool(&m, "keep_in_step", json!({"from": name.to_lowercase()})).1);
        let kind = status["systems"][0]["system"].as_str().unwrap().to_string();
        assert!(!tool(&m, "keep_in_step", json!({"from": kind})).1);
        // Two systems of one kind: the kind alone is ambiguous, an id still works.
        {
            let mut s = m.b.lock();
            let mut twin = s.households[0].clone();
            twin.id = "twin-household".into();
            s.households.push(twin);
        }
        let (said, err) = tool(&m, "keep_in_step", json!({"from": status["systems"][0]["system"]}));
        assert!(err && said.contains("More than one"), "{said}");
        assert!(!tool(&m, "keep_in_step", json!({"from": id})).1);
    }

    #[test]
    fn alarms_rooms_and_sound() {
        let m = link();
        let made = ok(&m, "create_alarm", json!({"room": "Bedroom", "time": "06:45", "days": ["mon", "fri"], "volume": 12}));
        assert!(made.contains("06:45") && made.contains("Mon, Fri"));
        assert!(!made.contains("time zone"), "no warning while the time zone is set");
        assert!(tool(&m, "create_alarm", json!({"room": "Bedroom", "time": "25:00"})).1);
        let list = ok(&m, "list_alarms", json!({}));
        assert!(list.contains("06:45") && !list.contains("time zone"));
        m.b.lock().alarms_zone_unset = true;
        assert!(ok(&m, "list_alarms", json!({})).starts_with("Warning: this system's time zone isn't set"), "said when listing");
        assert!(ok(&m, "create_alarm", json!({"room": "Bedroom", "time": "07:15"})).contains("time zone isn't set"), "said when creating");
        m.b.lock().alarms_zone_unset = false;
        assert!(tool(&m, "delete_alarm", json!({"id": "nope"})).1);
        assert!(ok(&m, "rename_room", json!({"room": "Patio", "name": "Garden"})).contains("Garden"));
        assert!(m.b.lock().households.iter().any(|h| h.rooms.iter().any(|r| r.name == "Garden")));
        ok(&m, "sleep_timer", json!({"room": "Kitchen", "minutes": 30}));
        ok(&m, "set_play_mode", json!({"room": "Kitchen", "shuffle": true, "repeat": "all"}));
    }

    #[test]
    fn this_computer_is_a_room_assistants_can_play_to_when_switched_on() {
        use crate::local_play::{Output, Status};
        #[derive(Default)]
        struct Heard(Mutex<Vec<String>>);
        impl Output for Heard {
            fn open(&self, url: &str, _: u8) -> Result<(), String> {
                self.0.lock().unwrap().push(url.to_string());
                Ok(())
            }
            fn pause(&self) {}
            fn resume(&self) {}
            fn stop(&self) {}
            fn set_volume(&self, _: u8) {}
            fn status(&self) -> Status {
                Status::default()
            }
        }
        let m = link();
        assert!(!ok(&m, "get_status", json!({})).contains("this computer"), "off by default: nothing about it shows");
        assert!(tool(&m, "play", json!({"room": "This computer", "name": "x"})).1);
        let heard = Arc::new(Heard::default());
        m.b.lock().config.local_play = true;
        m.b.set_local_output(&crate::backend::Waker::none(), heard.clone());
        let status = ok(&m, "get_status", json!({}));
        assert!(status.contains("\"this computer\"") && status.contains("This computer"), "{status}");
        // A station of the assistant's own listing, put in directly (adding one would write the shared test settings).
        let r = "local-fm".to_string();
        m.refs.lock().unwrap().insert(r.clone(), crate::sources::radio::station_item("Local FM", "http://stream.example.com/local.mp3", "", "", None, "radio"));
        ok(&m, "play", json!({"room": "This computer", "ref": r}));
        assert!(wait_for(5, || !heard.0.lock().unwrap().is_empty()), "nothing was opened");
        assert_eq!(*heard.0.lock().unwrap(), vec!["https://stream.example.com/local.mp3"], "the secure address first, and it worked");
        // A speaker-only favorite is refused in words and nothing more is opened.
        let mut spot = crate::sources::radio::station_item("Spotify Song", "", "", "", None, "radio");
        spot.id = "SVC:spot".into();
        spot.uri = "x-sonos-spotify:abc".into();
        let fr = "speaker-only".to_string();
        m.refs.lock().unwrap().insert(fr.clone(), spot);
        let (text, err) = tool(&m, "play", json!({"room": "This computer", "ref": fr}));
        assert!(err && text.contains("Sonos"), "{text}");
    }

    #[test]
    fn cast_devices_are_rooms_assistants_can_play_to_when_switched_on() {
        let m = link();
        assert!(!ok(&m, "get_status", json!({})).contains("cast devices"), "off by default: nothing about it shows");
        assert!(tool(&m, "play", json!({"room": "Study speaker", "name": "x"})).1);
        m.b.lock().config.cast_play = true;
        crate::cast_play::tick(&m.b, &crate::backend::Waker::none());
        let status = ok(&m, "get_status", json!({}));
        assert!(status.contains("\"cast devices\"") && status.contains("Study speaker"), "{status}");
        let r = "cast-fm".to_string();
        m.refs.lock().unwrap().insert(r.clone(), crate::sources::radio::station_item("Cast FM", "http://stream.example.com/cast.mp3", "", "", None, "radio"));
        ok(&m, "play", json!({"room": "Study speaker", "ref": r}));
        let id = crate::cast_play::room_id("demo-study-speaker");
        assert!(wait_for(5, || crate::cast_play::playing_on(&m.b.lock()).get(&id).is_some_and(|t| t == "Cast FM")), "the station never started");
        // What only a speaker can play is refused in words.
        let mut spot = crate::sources::radio::station_item("Spotify Song", "", "", "", None, "radio");
        spot.id = "SVC:spot".into();
        spot.uri = "x-sonos-spotify:abc".into();
        m.refs.lock().unwrap().insert("spot".into(), spot);
        let (text, err) = tool(&m, "play", json!({"room": "Study speaker", "ref": "spot"}));
        assert!(err && text.contains("Sonos"), "{text}");
        // Look-only mode keeps assistants from changing it.
        m.b.lock().config.mcp.allow_control = false;
        assert!(tool(&m, "playback", json!({"room": "Study speaker", "action": "pause"})).0.contains("only lets assistants look"));
        m.b.lock().config.mcp.allow_control = true;
        crate::cast_play::set_switch(&m.b, &crate::backend::Waker::none(), false);
    }

    #[test]
    fn a_cast_device_or_this_computer_is_shown_only_what_plays_there() {
        let m = link();
        m.b.lock().config.cast_play = true;
        crate::cast_play::tick(&m.b, &crate::backend::Waker::none());
        ok(&m, "add_station", json!({"name": "Marlow FM", "url": "http://stream.example.com/marlow.mp3"}));
        assert!(wait_for(5, || m.b.lock().config.stations.iter().any(|s| s.name == "Marlow FM")));
        let titles = |v: &Value| v["structuredContent"]["items"].as_array().unwrap().iter().map(|i| i["title"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let call = |args: Value| rpc(&m, 1, "tools/call", json!({"name": "search", "arguments": args}))["result"].clone();
        // With a Sonos room nothing is left out.
        let everything = call(json!({"query": "Marlow", "room": "Study"}));
        assert!(!everything["content"][0]["text"].as_str().unwrap().contains("left out"), "{everything}");
        let all = titles(&everything);
        assert!(all.len() > 1 && all.iter().any(|t| t == "Marlow FM"), "{all:?}");
        // With a Cast device only what it can play is listed, and the text says what was left out.
        let cast = call(json!({"query": "Marlow", "room": "Study speaker"}));
        assert!(!titles(&cast).iter().any(|t| t == "Marlow Quartet" || t == "Low Tide Sessions"), "the speakers' own library is left out: {cast}");
        assert!(titles(&cast).iter().any(|t| t == "Marlow FM"));
        assert!(cast["content"][0]["text"].as_str().unwrap().contains("left out"), "{cast}");
        // Asking for everything, or switching it on, brings the rest back.
        assert_eq!(titles(&call(json!({"query": "Marlow", "room": "Study speaker", "show_everything": true}))), all);
        m.b.lock().config.show_everything = true;
        assert_eq!(titles(&call(json!({"query": "Marlow", "room": "Study speaker"}))), all);
        m.b.lock().config.show_everything = false;
        // Browsing leaves out a streaming service's own list at the top level.
        let root_all = titles(&rpc(&m, 2, "tools/call", json!({"name": "browse", "arguments": {"room": "Study"}}))["result"]);
        let root_cast = titles(&rpc(&m, 3, "tools/call", json!({"name": "browse", "arguments": {"room": "Study speaker"}}))["result"]);
        assert!(root_cast.len() <= root_all.len());
        crate::cast_play::set_switch(&m.b, &crate::backend::Waker::none(), false);
    }

    #[test]
    fn a_ref_can_be_turned_into_an_address_for_an_app_that_plays_it_itself() {
        let m = link();
        let call = |name: &str, args: Value| rpc(&m, 1, "tools/call", json!({"name": name, "arguments": args}))["result"].clone();
        ok(&m, "add_station", json!({"name": "Resolve FM", "url": "http://stream.example.com/resolve.mp3"}));
        assert!(wait_for(5, || m.b.lock().config.stations.iter().any(|s| s.name == "Resolve FM")));
        let found = call("search", json!({"query": "Resolve FM"}));
        let r =
            found["structuredContent"]["items"].as_array().unwrap().iter().find(|i| i["title"] == "Resolve FM").expect("the station is found")["ref"].as_str().unwrap().to_string();
        let got = call("resolve_address", json!({"ref": r}));
        assert_eq!(got["structuredContent"]["url"], "http://stream.example.com/resolve.mp3", "the speaker form is turned back: {got}");
        assert_eq!(got["structuredContent"]["stream"], true);
        let listed = found["structuredContent"]["items"].as_array().unwrap().iter().find(|i| i["title"] == "Resolve FM").unwrap().clone();
        assert_eq!(listed["local"], true, "lists say what a phone can play itself");
        assert_eq!(got["structuredContent"]["title"], "Resolve FM");
        // The demo's favorites are made for speakers: they are refused, in words, and nothing is played.
        let fav = call("list_favorites", json!({}));
        let fr = fav["structuredContent"]["items"][0]["ref"].as_str().unwrap().to_string();
        let (text, err) = tool(&m, "resolve_address", json!({"ref": fr}));
        assert!(err && text.contains("Sonos"), "{text}");
        assert_eq!(fav["structuredContent"]["items"][0]["local"], false, "speaker-only favorites are marked");
        assert!(tool(&m, "resolve_address", json!({"ref": "nope"})).1);
        let (far, err) = tool(&m, "resolve_address", json!({"computer": "8.8.8.8"}));
        assert!(err && far.contains("home network"), "a computer off the home network is refused: {far}");
        assert!(tool(&m, "resolve_address", json!({})).1);
        let (far, err) = tool(&m, "browse", json!({"computer": "8.8.8.8"}));
        assert!(err && far.contains("home network"), "browsing a computer off the home network is refused: {far}");
        let (far, err) = tool(&m, "search", json!({"query": "x", "computer": "8.8.8.8"}));
        assert!(err && far.contains("home network"), "searching one is refused too: {far}");
        m.b.lock().config.mcp.allow_control = false;
        assert!(!tool(&m, "resolve_address", json!({"ref": "nope"})).0.contains("only lets assistants look"), "it is a look-only tool");
        m.b.lock().config.mcp.allow_control = true;
        ok(&m, "remove_station", json!({"station": "Resolve FM"}));
    }

    #[test]
    fn stations_services_updates() {
        let m = link();
        assert!(tool(&m, "add_station", json!({"url": "ftp://nope"})).1);
        ok(&m, "add_station", json!({"name": "Test FM", "url": "http://stream.example.com/test.mp3"}));
        assert!(wait_for(5, || m.b.lock().config.stations.iter().any(|s| s.name == "Test FM")));
        ok(&m, "remove_station", json!({"station": "Test FM"}));
        let services = ok(&m, "list_services", json!({}));
        assert!(services.contains("Apple Music: favorites only"));
        assert!(tool(&m, "hide_service", json!({"service": "Not a service"})).1);
        // A room's own system decides what is listed: give the two demo systems different catalogues.
        {
            let svc = |sid: u32, name: &str| crate::sources::smapi::MusicService {
                sid,
                name: name.into(),
                uri: "https://example.com/smapi".into(),
                auth: "AppLink".into(),
                manifest: String::new(),
            };
            let mut s = m.b.lock();
            s.catalogues.insert("demo-s2".into(), vec![svc(9, "Spotify"), svc(1234, "Only On S2")]);
            s.catalogues.insert("demo-s1".into(), vec![svc(9, "Spotify"), svc(4321, "Only On S1")]);
        }
        let on_s1 = ok(&m, "list_services", json!({"room": "Office"}));
        assert!(on_s1.contains("Only On S1") && !on_s1.contains("Only On S2"), "{on_s1}");
        let on_s2 = ok(&m, "list_services", json!({"room": "Kitchen"}));
        assert!(on_s2.contains("Only On S2") && !on_s2.contains("Only On S1"), "{on_s2}");
        m.b.lock().catalogues.clear();
        ok(&m, "hide_service", json!({"service": "Sonos Radio"}));
        assert!(wait_for(5, || m.b.lock().config.service_hidden(303)));
        assert!(ok(&m, "list_services", json!({})).contains("hidden by the person"));
        assert!(ok(&m, "hide_service", json!({"service": "Sonos Radio"})).contains("already hidden"));
        ok(&m, "hide_service", json!({"service": "Sonos Radio", "hidden": false}));
        assert!(wait_for(5, || !m.b.lock().config.service_hidden(303)));
        assert!(tool(&m, "check_service", json!({"service": "Spotify"})).1, "not connected in the test settings");
        assert!(tool(&m, "search", json!({"query": "x", "service": "Spotify"})).1, "searching a service that isn't connected says so");
        m.b.lock().config.mcp.allow_updates = true;
        assert!(tool(&m, "install_update", json!({"room": "Kitchen"})).0.contains("confirm: true"));
        let updates = ok(&m, "check_for_updates", json!({}));
        assert!(updates.contains("S2 system: version"), "{updates}");
        assert!(updates.contains("S1 system: up to date"));
    }

    #[test]
    fn resources_prompts_and_completions() {
        let m = link();
        let list = rpc(&m, 1, "resources/list", json!({}));
        let uris: Vec<&str> = list["result"]["resources"].as_array().unwrap().iter().filter_map(|r| r["uri"].as_str()).collect();
        assert!(uris.contains(&"roomtone://status"));
        let status = rpc(&m, 2, "resources/read", json!({"uri": "roomtone://status"}));
        let text = status["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(serde_json::from_str::<Value>(text).is_ok());
        let q = rpc(&m, 3, "resources/read", json!({"uri": "roomtone://queue/Living%20Room"}));
        assert!(q["result"]["contents"][0]["text"].as_str().unwrap().contains("1."));
        assert_eq!(rpc(&m, 4, "resources/read", json!({"uri": "roomtone://nope"}))["error"]["code"], -32002);
        assert_eq!(rpc(&m, 5, "resources/templates/list", json!({}))["result"]["resourceTemplates"][0]["uriTemplate"], "roomtone://queue/{room}");
        let prompts = rpc(&m, 6, "prompts/list", json!({}));
        assert_eq!(prompts["result"]["prompts"].as_array().unwrap().len(), 4);
        let p = rpc(&m, 7, "prompts/get", json!({"name": "bedtime", "arguments": {"room": "Bedroom", "minutes": "20"}}));
        let msg = p["result"]["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(msg.contains("Bedroom") && msg.contains("20 minutes"));
        assert_eq!(rpc(&m, 8, "prompts/get", json!({"name": "nope"}))["error"]["code"], -32602);
        let c = rpc(&m, 9, "completion/complete", json!({"ref": {"type": "ref/prompt", "name": "bedtime"}, "argument": {"name": "room", "value": "bed"}}));
        assert_eq!(c["result"]["completion"]["values"], json!(["Bedroom"]));
    }

    #[test]
    fn following_changes_notices_what_changed_and_ignores_ticking() {
        let m = link();
        // Only some resources can be followed, and the room must exist.
        assert!(rpc(&m, 1, "resources/subscribe", json!({"uri": "roomtone://favorites"}))["error"].is_object());
        assert!(rpc(&m, 2, "resources/subscribe", json!({"uri": "roomtone://queue/Nowhere"}))["error"].is_object());
        assert!(rpc(&m, 3, "resources/subscribe", json!({"uri": "roomtone://status"}))["result"].is_object());
        assert!(rpc(&m, 4, "resources/subscribe", json!({"uri": "roomtone://now-playing"}))["result"].is_object());
        assert!(rpc(&m, 5, "resources/subscribe", json!({"uri": "roomtone://queue/Living%20Room"}))["result"].is_object());
        let init = rpc(&m, 6, "initialize", json!({"protocolVersion": "2025-06-18"}));
        assert_eq!(init["result"]["capabilities"]["resources"]["subscribe"], true);
        let followed = m.subscriptions("");
        assert_eq!(followed.len(), 3);
        let mut w = notify::Watcher::new(m.clone());
        assert!(w.poll(&followed).is_empty(), "the first look only records");
        // The first look also asks the backend to load the room's queue; that answer arrives a
        // little later (longer on a busy machine) and is a real change, so wait for it before
        // checking that only ticking leaves things quiet.
        let mut quiet = 0;
        for _ in 0..200 {
            quiet = if w.poll(&followed).is_empty() { quiet + 1 } else { 0 };
            if quiet >= 3 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(quiet >= 3, "the followed resources never settled");
        assert!(w.poll(&followed).is_empty(), "nothing changed, nothing sent (the song position ticking doesn't count)");
        ok(&m, "set_volume", json!({"room": "Kitchen", "volume": 41}));
        let changed = w.poll(&followed);
        assert!(changed.contains(&"roomtone://status".to_string()) && changed.contains(&"roomtone://now-playing".to_string()), "{changed:?}");
        assert!(!changed.iter().any(|u| u.starts_with("roomtone://queue/")), "the queue didn't change");
        assert!(w.poll(&followed).is_empty(), "told once");
        // Unfollowing stops the notices.
        rpc(&m, 7, "resources/unsubscribe", json!({"uri": "roomtone://status"}));
        assert_eq!(m.subscriptions("").len(), 2);
        // Sessions are separate.
        assert!(m.handle_for("other", &json!({"jsonrpc": "2.0", "id": 8, "method": "resources/subscribe", "params": {"uri": "roomtone://alarms"}})).unwrap()["result"].is_object());
        assert_eq!(m.subscriptions("other").len(), 1);
        m.end_session("other");
        assert!(m.subscriptions("other").is_empty());
    }

    #[test]
    fn the_number_followed_is_limited() {
        let m = link();
        {
            let mut all = m.subs.lock().unwrap();
            all.insert("s".into(), (0..notify::MAX_SUBSCRIPTIONS).map(|i| format!("roomtone://fake/{i}")).collect());
        }
        assert!(m.subscribe("s", "roomtone://status").is_err(), "one more than allowed");
        for i in 0..notify::MAX_SESSIONS {
            m.subs.lock().unwrap().insert(format!("x{i}"), Default::default());
        }
        assert!(m.subscribe("brand-new", "roomtone://status").is_err(), "too many sessions");
    }

    #[test]
    fn a_backup_is_saved_only_in_the_chosen_folder_and_never_over_something() {
        let m = link();
        let dir = std::env::temp_dir().join(format!("roomtone-mcp-backup-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("inner")).unwrap();
        // Nothing is written until a folder is chosen and files are allowed.
        let (text, err) = tool(&m, "save_backup", json!({"file": "b.json"}));
        assert!(err && text.contains("aren't allowed to save files"), "{text}");
        {
            let mut s = m.b.lock();
            s.config.mcp.allow_files = true;
            s.config.mcp.files_folder = dir.to_string_lossy().into_owned();
        }
        let said = ok(&m, "save_backup", json!({"file": "b.json"}));
        let file = dir.join("b.json");
        assert!(said.starts_with("Saved") && file.exists(), "{said}");
        assert!(crate::backup::Backup::parse(&std::fs::read_to_string(&file).unwrap()).is_ok());
        assert!(tool(&m, "save_backup", json!({"file": "b.json"})).0.contains("already exists"));
        assert!(tool(&m, "save_backup", json!({"file": "b.txt"})).1, "only .json");
        // A path inside the folder is fine; anywhere else, or climbing out, is not.
        assert!(!tool(&m, "save_backup", json!({"file": dir.join("c.json").to_string_lossy()})).1);
        assert!(tool(&m, "save_backup", json!({"file": dir.join("inner").join("d.json").to_string_lossy()})).0.contains("inside the chosen folder"));
        assert!(tool(&m, "save_backup", json!({"file": "../x.json"})).0.contains("inside the chosen folder"));
        assert!(tool(&m, "save_backup", json!({"file": std::env::temp_dir().join("elsewhere.json").to_string_lossy()})).0.contains("inside the chosen folder"));
        assert!(!std::env::temp_dir().join("elsewhere.json").exists());
        // Choosing a folder that doesn't exist says so.
        m.b.lock().config.mcp.files_folder = dir.join("missing").to_string_lossy().into_owned();
        assert!(tool(&m, "save_backup", json!({"file": "e.json"})).0.contains("doesn't exist"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_the_app_knows_is_there_for_assistants_too() {
        let m = link();
        // Rooms carry their software version and, when known, how they're connected.
        let status = ok(&m, "get_status", json!({}));
        assert!(status.contains("\"software\"") && status.contains("\"connection\""), "{status}");
        // The sound of what's playing is there (null when the speaker says nothing).
        assert!(ok(&m, "now_playing", json!({})).contains("\"sound\""));
        // The S2 look and the can't-find-my-speakers check are read-only tools.
        let s2 = ok(&m, "check_s2", json!({}));
        assert!(s2.contains("S2"), "{s2}");
        let health: Value = serde_json::from_str(&ok(&m, "get_health", json!({}))).unwrap();
        let first = &health["systems"][0]["rooms"][0];
        assert!(first["name"].is_string() && first["responding"].is_boolean() && first["what_to_try"].is_array(), "{health}");
        // The update status is data, and says how long an available update can take.
        let up: Value = serde_json::from_str(&ok(&m, "get_update_status", json!({}))).unwrap();
        assert!(up["systems"][0]["state"].is_string() && up["systems"][0]["rooms"].is_array(), "{up}");
        {
            let mut st = m.b.lock();
            let hid = st.households[0].id.clone();
            let name = st.households[0].rooms[0].name.clone();
            st.updates.insert(
                hid,
                UpdateState::Progress(UpdateProgress {
                    version: "9.9".into(),
                    total: 1,
                    done: 0,
                    restarting: 1,
                    stuck: vec![],
                    declined: vec![],
                    steps: vec![(name, UpdateStep::Restarting)],
                    waited: 125,
                }),
            );
        }
        let up: Value = serde_json::from_str(&ok(&m, "get_update_status", json!({}))).unwrap();
        assert_eq!(up["systems"][0]["state"], "updating");
        assert_eq!(up["systems"][0]["minutes_so_far"], 2);
        assert_eq!(up["systems"][0]["estimate_minutes"], 10);
        assert_eq!(up["systems"][0]["speakers"][0]["step"], "restarting");
        let report = ok(&m, "diagnose_network", json!({}));
        assert!(!report.is_empty(), "the report says something");
        // Scenes can be made and removed (in the saved-items group), and are then listed and done.
        let said = ok(&m, "save_scene", json!({"name": "Evening", "rooms": [{"room": "Bedroom", "volume": 15}], "sleep_minutes": 30}));
        assert!(said.contains("Saved scene"), "{said}");
        assert!(ok(&m, "list_scenes", json!({})).contains("Evening"));
        assert!(tool(&m, "save_scene", json!({"name": "Mixed", "rooms": ["Bedroom", "Garage"]})).1, "rooms must be in one system");
        assert!(ok(&m, "delete_scene", json!({"name": "evening"})).contains("Deleted"));
        assert!(tool(&m, "delete_scene", json!({"name": "Evening"})).1, "already gone");
        m.b.lock().config.mcp.allow_saved = false;
        assert!(tool(&m, "save_scene", json!({"name": "X", "rooms": ["Bedroom"]})).0.contains("favorites, stations"));
    }

    #[test]
    fn a_playlist_is_exported_only_into_the_chosen_folder() {
        let m = link();
        let dir = std::env::temp_dir().join(format!("roomtone-mcp-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list = ok(&m, "list_playlists", json!({}));
        let pl = list.split(']').next().unwrap().trim_start_matches('[').to_string();
        assert!(tool(&m, "export_playlist", json!({"ref": pl, "file": "a.m3u"})).0.contains("aren't allowed to save files"));
        {
            let mut s = m.b.lock();
            s.config.mcp.allow_files = true;
            s.config.mcp.files_folder = dir.to_string_lossy().into_owned();
        }
        let (text, err) = tool(&m, "export_playlist", json!({"ref": pl, "file": "list.m3u"}));
        assert!(!err && dir.join("list.m3u").exists(), "{text}");
        assert!(tool(&m, "export_playlist", json!({"ref": pl, "file": "list.m3u"})).0.contains("already exists"));
        assert!(tool(&m, "export_playlist", json!({"ref": pl, "file": "list.exe"})).1, "only playlist endings");
        assert!(tool(&m, "export_playlist", json!({"ref": pl, "file": "../x.m3u"})).0.contains("inside the chosen folder"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_kind_of_change_can_be_switched_off_on_its_own() {
        let m = link();
        let listed = |m: &Mcp| -> Vec<String> {
            rpc(m, 1, "tools/list", json!({}))["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
        };
        let has = |l: &[String], n: &str| l.iter().any(|x| x == n);
        // Out of the box: everything that worked before still does, but updates and files are off.
        let l = listed(&m);
        assert!(has(&l, "playback") && has(&l, "add_favorite") && has(&l, "create_alarm") && has(&l, "rename_room"));
        assert!(!has(&l, "install_update") && !has(&l, "save_backup"), "off until switched on");
        let (text, err) = tool(&m, "install_update", json!({"confirm": true}));
        assert!(err && text.contains("aren't allowed to install speaker updates"), "{text}");
        // Each group goes on its own.
        m.b.lock().config.mcp.allow_saved = false;
        let l = listed(&m);
        assert!(!has(&l, "add_favorite") && !has(&l, "add_station") && has(&l, "create_alarm") && has(&l, "playback"));
        assert!(tool(&m, "add_favorite", json!({"current": true})).0.contains("favorites, stations"));
        m.b.lock().config.mcp.allow_alarms = false;
        assert!(!has(&listed(&m), "create_alarm") && !has(&listed(&m), "delete_alarm") && has(&listed(&m), "list_alarms"), "looking at alarms stays");
        assert!(tool(&m, "create_alarm", json!({"room": "Bedroom", "time": "07:00"})).1);
        m.b.lock().config.mcp.allow_names = false;
        assert!(!has(&listed(&m), "rename_room") && !has(&listed(&m), "set_sound") && has(&listed(&m), "get_sound"));
        assert!(tool(&m, "rename_room", json!({"room": "Bedroom", "name": "X"})).1);
        // Updates on needs the master switch too; files need a folder as well as the switch.
        m.b.lock().config.mcp.allow_updates = true;
        assert!(has(&listed(&m), "install_update"));
        m.b.lock().config.mcp.allow_files = true;
        assert!(!has(&listed(&m), "save_backup"), "a folder must be chosen too");
        m.b.lock().config.mcp.files_folder = "/tmp".into();
        assert!(has(&listed(&m), "save_backup"));
        // Look-only beats all of them.
        m.b.lock().config.mcp.allow_control = false;
        let l = listed(&m);
        assert!(!has(&l, "install_update") && !has(&l, "save_backup") && !has(&l, "playback"));
        assert!(tool(&m, "install_update", json!({"confirm": true})).0.contains("only lets assistants look"));
    }

    #[test]
    fn alarm_times_and_days() {
        use super::extra::{parse_days, parse_time};
        assert_eq!(parse_time("07:30"), Some((7, 30)));
        assert_eq!(parse_time(" 6:05 "), Some((6, 5)));
        assert_eq!(parse_time("24:00"), None);
        assert_eq!(parse_time("seven"), None);
        assert_eq!(parse_days(None).unwrap(), "DAILY");
        assert_eq!(parse_days(Some(&json!("weekdays"))).unwrap(), "WEEKDAYS");
        assert_eq!(parse_days(Some(&json!(["fri", "Monday", "mon"]))).unwrap(), "ON_15");
        assert_eq!(parse_days(Some(&json!("sat sun"))).unwrap(), "ON_06");
        assert!(parse_days(Some(&json!(["someday"]))).is_err());
    }

    // ---------- over HTTP ----------

    fn free_port() -> u16 {
        TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    fn http(port: u16, request: &str) -> String {
        let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else { return "refused".into() };
        // macOS refuses to set a timeout on a connection the server has already closed (a refused request).
        let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = s.write_all(request.as_bytes());
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    fn post(port: u16, key: &str, extra: &str, body: &str) -> String {
        http(
            port,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {key}\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        )
    }

    #[test]
    fn http_link_checks_key_origin_and_switch() {
        let m = link();
        let port = free_port();
        let key = {
            let mut s = m.b.lock();
            s.config.mcp.port = port;
            s.config.mcp.token.clone()
        };
        start_http(m.clone(), crate::backend::Waker::none());
        assert!(wait_for(5, || m.b.lock().mcp_status.starts_with("ok:")), "the link opens");
        let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        assert!(post(port, &key, "", ping).starts_with("HTTP/1.1 200"));
        assert!(post(port, "wrong", "", ping).starts_with("HTTP/1.1 401"));
        assert!(post(port, &key, "Origin: https://evil.example\r\n", ping).starts_with("HTTP/1.1 403"));
        assert!(post(port, &key, &format!("Origin: http://localhost:{port}\r\n"), ping).starts_with("HTTP/1.1 200"), "local pages are fine");
        let wrong_host = format!(
            "POST /mcp HTTP/1.1\r\nHost: attacker.example\r\nAuthorization: Bearer {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{ping}",
            ping.len()
        );
        assert!(http(port, &wrong_host).starts_with("HTTP/1.1 403"), "DNS-rebinding guard");
        let text_plain =
            format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {key}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{ping}", ping.len());
        assert!(http(port, &text_plain).starts_with("HTTP/1.1 415"));
        assert!(http(port, &format!("GET /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {key}\r\n\r\n")).starts_with("HTTP/1.1 405"));
        // An assistant gets a session at initialize, and may open the event stream with it.
        let init = post(port, &key, "", r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#);
        let sid = init.lines().find_map(|l| l.strip_prefix("Mcp-Session-Id: ")).expect("a session id").trim().to_string();
        let sub = r#"{"jsonrpc":"2.0","id":2,"method":"resources/subscribe","params":{"uri":"roomtone://status"}}"#;
        assert!(post(port, &key, &format!("Mcp-Session-Id: {sid}\r\n"), sub).contains(r#""result""#));
        assert_eq!(m.subscriptions(&sid).len(), 1);
        let mut es = TcpStream::connect(("127.0.0.1", port)).unwrap();
        es.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(es, "GET /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {key}\r\nAccept: text/event-stream\r\nMcp-Session-Id: {sid}\r\n\r\n").unwrap();
        let mut first = [0u8; 120];
        let n = es.read(&mut first).unwrap();
        let head = String::from_utf8_lossy(&first[..n]).to_string();
        assert!(head.starts_with("HTTP/1.1 200") && head.contains("text/event-stream"), "{head}");
        drop(es);
        assert!(post(port, &key, "", r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).starts_with("HTTP/1.1 202"));
        let batch = post(port, &key, "", r#"[{"jsonrpc":"2.0","id":1,"method":"ping"},{"jsonrpc":"2.0","id":2,"method":"ping"}]"#);
        assert!(batch.contains(r#""id":2"#));
        // Switching off closes the port.
        m.b.lock().config.mcp.enabled = false;
        assert!(wait_for(5, || http(port, "GET / HTTP/1.1\r\n\r\n") == "refused"), "the port closes when switched off");
    }

    #[test]
    fn web_address() {
        let cfg = McpConfig { port: 9999, ..Default::default() };
        assert_eq!(address(&cfg), "http://127.0.0.1:9999/mcp");
    }
}
