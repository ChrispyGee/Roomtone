//! More of the assistant link: browsing, favorites, queue editing, rooms, alarms, saved groups,
//! services, stations and podcasts, plus MCP resources (live status), prompts and completions.

use super::*;
use crate::config::{Podcast, SavedGroup, Station};

/// The extra tools: (name, what it does, input schema, changes things?).
pub(super) fn tools() -> Vec<(&'static str, &'static str, Value, bool)> {
    let room = json!({"type": "string", "description": "Room name. Leave out to use the room selected in the app."});
    let reff = json!({"type": "string", "description": "A ref from browse, search, list_favorites, list_playlists or list_recent."});
    vec![
        (
            "browse",
            "Open the music sources step by step. Without a ref, lists the top level (favorites, playlists, the system's library, this computer's music, radio, podcasts, Internet Archive, connected services). Pass a ref from a previous browse to open it; play a ref with play.",
            json!({"type": "object", "properties": {"ref": reff, "room": room, "show_everything": {"type": "boolean", "description": "With This computer or a Cast device as the room, lists leave out what only a Sonos speaker can play (streaming services, Sonos Radio) unless this is true or Show everything is on in Settings."}, "computer": {"type": "string", "description": "Browse the music held by Roomtone on this computer (its home-network address) instead, whichever system is selected. Needs sharing switched on there. Songs it lists can be played with resolve_address and the same computer."}}}),
            false,
        ),
        ("list_scenes", "The scenes saved in the app (each is a one-click set-up: rooms, volumes, what to play, a sleep timer).", json!({"type": "object", "properties": {}}), false),
        (
            "apply_scene",
            "Do a saved scene: group its rooms, set their volumes, start what it plays and set its sleep timer. This changes what's playing and how loud it is.",
            json!({"type": "object", "properties": {"name": {"type": "string", "description": "The scene's name, as in list_scenes."}}, "required": ["name"]}),
            true,
        ),
        (
            "save_backup",
            "Save a backup file (.json) on this computer with the system's favorites, playlists and alarms and Roomtone's own lists and settings. Reads the speakers and writes only that file; restoring is done in the app.",
            json!({"type": "object", "properties": {"file": {"type": "string", "description": "A file name ending in .json, e.g. roomtone-backup.json. It is saved in the folder the person chose in Settings; an existing file is not overwritten."}}, "required": ["file"]}),
            true,
        ),
        (
            "export_backup",
            "Give a backup of the system's favorites, playlists and alarms and Roomtone's own lists and settings as text (the same JSON a saved backup file holds), for an app to keep or share. Reads the speakers; writes nothing. Never includes sign-ins.",
            json!({"type": "object", "properties": {}}),
            false,
        ),
        (
            "restore_backup",
            "Add what a backup holds (its text, as from export_backup or a saved backup file) to the system and the app. Only adds: nothing existing is changed or removed, duplicates are skipped.",
            json!({"type": "object", "properties": {"backup": {"type": "string", "description": "The backup's text."}}, "required": ["backup"]}),
            true,
        ),
        (
            "resolve_address",
            "For an app that plays music itself (a phone, say): the web address, title, artist, album, picture and length of a ref, when it is plain web audio (radio, podcast episode, Internet Archive file, a song served from this computer's library). A song on a network share (listed with share: true) is found on the person's own computer when `computer` (its home-network address, like 192.168.1.20 or 192.168.1.20:52880) is given and Roomtone is open there; with `computer` and no ref it checks that computer and says how many songs it holds. Otherwise says why it can only play on Sonos speakers. Plays nothing and touches no speaker.",
            json!({"type": "object", "properties": {"ref": reff, "computer": {"type": "string", "description": "The address of the computer where Roomtone is open, on the same home network."}}}),
            false,
        ),
        ("list_recent", "What was played recently from this app, with refs to play again.", json!({"type": "object", "properties": {}}), false),
        (
            "add_favorite",
            "Save something to Favorites: a ref, or what's playing in a room now (current: true).",
            json!({"type": "object", "properties": {"ref": reff, "current": {"type": "boolean"}, "room": room}}),
            true,
        ),
        ("remove_favorite", "Remove a favorite, by its ref from list_favorites.", json!({"type": "object", "properties": {"ref": reff}, "required": ["ref"]}), true),
        ("save_queue_as_playlist", "Save a room's queue as a playlist on the system.", json!({"type": "object", "properties": {"room": room, "name": {"type": "string"}}, "required": ["name"]}), true),
        (
            "move_in_queue",
            "Move a song in a room's queue from one position to another (both counted from 1).",
            json!({"type": "object", "properties": {"room": room, "from": {"type": "integer", "minimum": 1}, "to": {"type": "integer", "minimum": 1}}, "required": ["from", "to"]}),
            true,
        ),
        ("pause_all", "Pause every room that's playing, in every system (or only the system of a given room).", json!({"type": "object", "properties": {"room": room}}), true),
        ("rename_room", "Give a room a new name.", json!({"type": "object", "properties": {"room": room, "name": {"type": "string"}}, "required": ["room", "name"]}), true),
        (
            "create_alarm",
            "Experimental: make a new alarm. time is \"HH:MM\" (24-hour). days: daily, weekdays, weekends, once, or a list such as [\"mon\", \"wed\"]. Plays the chime unless a ref (a favorite or station) is given.",
            json!({"type": "object", "properties": {
                "room": room, "time": {"type": "string"},
                "days": {"description": "daily, weekdays, weekends, once, or a list of day names"},
                "volume": {"type": "integer", "minimum": 0, "maximum": 100, "default": 20},
                "minutes": {"type": "integer", "minimum": 1, "maximum": 180, "default": 60},
                "ref": reff
            }, "required": ["room", "time"]}),
            true,
        ),
        ("delete_alarm", "Experimental: delete an alarm by its id from list_alarms.", json!({"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]}), true),
        (
            "save_group",
            "Save a named group of rooms (from one system) to use later with use_saved_group. Replaces a saved group of the same name.",
            json!({"type": "object", "properties": {"name": {"type": "string"}, "rooms": {"type": "array", "items": {"type": "string"}, "minItems": 2}}, "required": ["name", "rooms"]}),
            true,
        ),
        ("delete_saved_group", "Delete a saved group by name.", json!({"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]}), true),
        (
            "connect_service",
            "Start signing in to a streaming service (Spotify, BBC Sounds, Audible...). Returns a web address and a code for the person to open and approve; then call service_sign_in until it says connected. Services with no sign-in are just switched on.",
            json!({"type": "object", "properties": {"service": {"type": "string", "description": "e.g. Spotify"}}, "required": ["service"]}),
            true,
        ),
        ("service_sign_in", "Where the current service sign-in stands: waiting for approval, connected or failed. Pass cancel to give up on it.", json!({"type": "object", "properties": {"cancel": {"type": "boolean", "default": false}}}), true),
        (
            "disconnect_service",
            "Sign Roomtone out of a connected streaming service. This does not touch the speakers' own sign-in.",
            json!({"type": "object", "properties": {"service": {"type": "string", "description": "e.g. Spotify"}}, "required": ["service"]}),
            true,
        ),
        (
            "hide_service",
            "Hide a streaming service or free source from Roomtone's lists and search, or show it again. Does not sign out of it or touch the speakers.",
            json!({"type": "object", "properties": {"service": {"type": "string", "description": "e.g. Sonos Radio"}, "hidden": {"type": "boolean", "default": true}}, "required": ["service"]}),
            true,
        ),
        ("list_services", "The streaming services and free sources, and whether each is connected, ready to connect, favorites only or switched on. Give a room to see the services of the system that room is in.", json!({"type": "object", "properties": {"room": room}}), false),
        (
            "check_service",
            "Check a connected streaming service end to end without playing anything: browsing, search and which of the system's accounts plays it.",
            json!({"type": "object", "properties": {"service": {"type": "string", "description": "e.g. Spotify"}}, "required": ["service"]}),
            false,
        ),
        (
            "check_s2",
            "For a system: which speakers could move to S2 (Already on S2, Can, Can't, or Check), from each speaker's own description. Read-only.",
            json!({"type": "object", "properties": {"room": room}}),
            false,
        ),
        ("diagnose_network", "Run the can't-find-my-speakers check: this computer's network, whether the speaker search is answered, and plain advice. Read-only; the report has no names or addresses.", json!({"type": "object", "properties": {}}), false),
        (
            "save_scene",
            "Make or replace a scene (a one-click set-up): rooms with optional volumes, whether to group them, a favorite or playlist to start by name, and a sleep timer. Rooms must be in one system.",
            json!({"type": "object", "properties": {
                "name": {"type": "string"},
                "rooms": {"type": "array", "items": {"type": "object", "properties": {"room": {"type": "string"}, "volume": {"type": "integer", "minimum": 0, "maximum": 100}}, "required": ["room"]}, "minItems": 1},
                "group": {"type": "boolean", "default": true},
                "play": {"type": "string", "description": "A favorite or playlist name; leave out to keep what's playing."},
                "shuffle": {"type": "boolean", "default": false, "description": "Turn shuffle on for what plays (false leaves the shuffle setting alone)."},
                "sleep_minutes": {"type": "integer", "minimum": 0, "maximum": 720}
            }, "required": ["name", "rooms"]}),
            true,
        ),
        ("delete_scene", "Delete a scene by name.", json!({"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]}), true),
        (
            "export_playlist",
            "Save a playlist (by its ref from list_playlists) as a file in the folder the person chose for assistants: a name ending in .m3u, .m3u8, .pls, .xspf, .csv or .json. Never overwrites.",
            json!({"type": "object", "properties": {"ref": reff, "file": {"type": "string"}}, "required": ["ref", "file"]}),
            true,
        ),
        (
            "get_volume_limits",
            "The volume safeguards: each room's highest volume, quiet hours (when every room is held lower) and whether Roomtone turns a room back down.",
            json!({"type": "object", "properties": {}}),
            false,
        ),
        (
            "set_volume_limits",
            "Change the volume safeguards. Give any of: room_limits (a list of {room, max}; max 100 removes a room's limit; rooms not listed keep theirs), quiet_enabled, quiet_from and quiet_to (HH:MM), quiet_max (0 to 100), keep_down.",
            json!({"type": "object", "properties": {
                "room_limits": {"type": "array", "items": {"type": "object", "properties": {"room": {"type": "string"}, "max": {"type": "integer", "minimum": 0, "maximum": 100}}, "required": ["room", "max"]}},
                "quiet_enabled": {"type": "boolean"},
                "quiet_from": {"type": "string", "description": "HH:MM"},
                "quiet_to": {"type": "string", "description": "HH:MM"},
                "quiet_max": {"type": "integer", "minimum": 0, "maximum": 100},
                "keep_down": {"type": "boolean"}
            }}),
            true,
        ),
        (
            "add_speaker",
            "Add a speaker by its network address (for example 192.168.1.20) when it isn't found on its own.",
            json!({"type": "object", "properties": {"address": {"type": "string"}}, "required": ["address"]}),
            true,
        ),
        (
            "scan_network",
            "Look for speakers on another network (an IoT or guest network the normal search can't reach) by trying every address of a range, like 192.168.20.0/24 (at most 1,024 home-network addresses). Speakers found are added. Only works if the router lets this computer reach them.",
            json!({"type": "object", "properties": {"range": {"type": "string", "description": "192.168.20.0/24, 192.168.20 (a whole network) or 192.168.20.10-50"}}, "required": ["range"]}),
            true,
        ),
        (
            "keep_in_step",
            "Copy favorites, playlists and alarms between systems (an S1 and an S2 system can't share them, so this keeps them alike). With apply false it only says what would be added. from names the system to copy from (its id or name from get_status, or S1 or S2 when only one is of that kind); leave it out to copy both ways.",
            json!({"type": "object", "properties": {
                "apply": {"type": "boolean", "default": false},
                "from": {"type": "string", "description": "A system's id or name from get_status, or S1 / S2 when only one system is of that kind."},
                "favorites": {"type": "boolean", "default": true},
                "playlists": {"type": "boolean", "default": true},
                "alarms": {"type": "boolean", "default": true}
            }}),
            true,
        ),
        ("find_speakers", "Search the network for speakers again (after adding or moving one).", json!({"type": "object", "properties": {}}), false),
        (
            "add_station",
            "Add an internet radio station to My stations by its stream address (.pls and .m3u links are followed).",
            json!({"type": "object", "properties": {"name": {"type": "string"}, "url": {"type": "string"}, "genre": {"type": "string"}}, "required": ["url"]}),
            true,
        ),
        ("remove_station", "Remove a station from My stations, by name or stream address.", json!({"type": "object", "properties": {"station": {"type": "string"}}, "required": ["station"]}), true),
        ("subscribe_podcast", "Subscribe to a podcast show, by its ref from search.", json!({"type": "object", "properties": {"ref": reff}, "required": ["ref"]}), true),
        ("unsubscribe_podcast", "Unsubscribe from a podcast show, by name.", json!({"type": "object", "properties": {"show": {"type": "string"}}, "required": ["show"]}), true),
    ]
}

/// "07:30" → (7, 30).
pub(crate) fn parse_time(t: &str) -> Option<(u32, u32)> {
    let (h, m) = t.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.trim().parse().ok()?, m.trim().get(..2).unwrap_or(m.trim()).parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

/// The speakers' repeat code for an alarm: DAILY, WEEKDAYS, WEEKENDS, ONCE or ON_<days, Sunday = 0>.
pub(crate) fn parse_days(v: Option<&Value>) -> Result<String, String> {
    let names = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
    match v {
        None => Ok("DAILY".into()),
        Some(Value::String(s)) => match s.trim().to_lowercase().as_str() {
            "" | "daily" | "every day" | "everyday" => Ok("DAILY".into()),
            "weekdays" => Ok("WEEKDAYS".into()),
            "weekends" => Ok("WEEKENDS".into()),
            "once" => Ok("ONCE".into()),
            other => parse_days(Some(&Value::Array(other.split([',', ' ']).filter(|x| !x.is_empty()).map(|x| Value::String(x.into())).collect()))),
        },
        Some(Value::Array(list)) => {
            let mut digits: Vec<usize> = vec![];
            for d in list {
                let d = d.as_str().unwrap_or("").trim().to_lowercase();
                let i = names.iter().position(|n| d.starts_with(n)).ok_or_else(|| format!("I don't know the day “{d}”"))?;
                if !digits.contains(&i) {
                    digits.push(i);
                }
            }
            if digits.is_empty() {
                return Err("Give at least one day".into());
            }
            digits.sort();
            Ok(format!("ON_{}", digits.iter().map(|d| d.to_string()).collect::<String>()))
        }
        Some(_) => Err("days should be a word such as weekdays, or a list of day names".into()),
    }
}

impl Mcp {
    fn item_by_ref(&self, r: &str) -> Result<Item, String> {
        let key = r.trim().trim_matches(['[', ']']);
        self.refs.lock().unwrap_or_else(|e| e.into_inner()).get(key).cloned().ok_or_else(|| format!("I don't know “{r}”. List or search first."))
    }

    /// The top level of browse: one entry per source.
    fn browse_root(&self) -> Vec<Item> {
        let s = self.b.lock();
        let cat = |id: &str, title: &str, description: &str| Item {
            id: id.into(),
            title: title.into(),
            description: description.into(),
            class: "object.container".into(),
            is_container: true,
            ..Default::default()
        };
        let mut out = vec![
            cat("FV:2", "Favorites", "Saved on the system"),
            cat("SQ:", "Playlists", "Saved on the system"),
            cat("A:ARTIST", "Artists", "The system's music library"),
            cat("A:ALBUM", "Albums", "The system's music library"),
            cat("A:GENRE", "Genres", "The system's music library"),
            cat("S:", "Folders", "Shared folders on the network"),
        ];
        if s.config.service_on("local") {
            out.push(cat("LOCAL:ARTISTS", "This computer: artists", "Music folders on this computer"));
            out.push(cat("LOCAL:ALBUMS", "This computer: albums", "Music folders on this computer"));
        }
        out.push(cat("RADIO:MINE", "My stations", "Radio stations added in the app"));
        if s.config.service_on("radio") {
            out.push(cat("RADIO:TOP", "Popular radio", "The free radio directory"));
        }
        if s.config.service_on("podcasts") {
            out.push(cat("POD:SUBS", "Your podcasts", "Subscribed shows"));
        }
        if s.config.service_on("archive") {
            out.push(cat("IA:FEATURED", "Internet Archive", "Free concerts and recordings"));
        }
        for a in s.config.accounts.iter().filter(|a| !s.config.service_hidden(a.sid)) {
            out.push(cat(&format!("SVC:{}/", a.sid), &a.name, "Connected streaming service"));
        }
        out
    }

    /// Match a service the system offers by name (exact first, then a part of it).
    pub(super) fn find_service(&self, wanted: &str) -> Result<(u32, String), String> {
        let s = self.b.lock();
        let w = wanted.trim().to_lowercase();
        let cat = s.active_catalogue();
        let svc = cat.iter().find(|m| m.name.to_lowercase() == w).or_else(|| cat.iter().find(|m| !w.is_empty() && m.name.to_lowercase().contains(&w)));
        match svc {
            Some(m) => Ok((m.sid, m.name.clone())),
            None => Err(format!("“{wanted}” isn't one of the services this system offers. See list_services.")),
        }
    }

    fn service_status(&self) -> String {
        let s = self.b.lock();
        let live = s.phase == Phase::Live;
        crate::sources::SERVICES
            .iter()
            .map(|svc| {
                let state = if svc.sid == 0 {
                    if s.config.service_on(svc.id) {
                        "switched on"
                    } else {
                        "switched off"
                    }
                } else if s.config.account(svc.sid).is_some() && s.service_state(svc.sid) == crate::sources::ServiceState::ElsewhereOnly {
                    "connected on your other system only (not yet used on this one)"
                } else if s.config.account(svc.sid).is_some() {
                    "connected (browse, search and play)"
                } else if !svc.note.is_empty() {
                    "favorites only (sign-in only works in the speaker maker's app)"
                } else if live && !s.active_catalogue().iter().any(|m| m.sid == svc.sid) {
                    "not offered on this system"
                } else {
                    "ready to connect (sign in from Roomtone's Settings › Services)"
                };
                let hidden = if svc.sid != 0 && s.config.service_hidden(svc.sid) { " (hidden from lists and search)" } else { "" };
                format!("{}: {state}{hidden}", svc.name)
            })
            .collect::<Vec<_>>()
            .join("\n")
            + &self.more_services_status(&s)
    }

    /// The other services the system offers (BBC Sounds, Audible, TuneIn...), which can be connected
    /// from Roomtone's Settings › Services.
    fn more_services_status(&self, s: &AppState) -> String {
        let all_extras = crate::sources::extra_services(s.active_catalogue());
        let hidden: Vec<&str> = all_extras.iter().filter(|m| s.config.service_hidden(m.sid)).map(|m| m.name.as_str()).collect();
        let extras: Vec<_> = all_extras.into_iter().filter(|m| !s.config.service_hidden(m.sid)).collect();
        if extras.is_empty() && hidden.is_empty() {
            return String::new();
        }
        let (signed_in, off): (Vec<&&crate::sources::smapi::MusicService>, Vec<_>) = extras.iter().partition(|m| s.config.account(m.sid).is_some());
        let (on, elsewhere): (Vec<_>, Vec<_>) = signed_in.into_iter().partition(|m| s.service_state(m.sid) != crate::sources::ServiceState::ElsewhereOnly);
        let names = |v: &[&&crate::sources::smapi::MusicService]| {
            v.iter().map(|m| if m.auth == "Anonymous" { format!("{} (no sign-in)", m.name) } else { m.name.clone() }).collect::<Vec<_>>().join(", ")
        };
        let mut out = String::from("\nMore services this system offers:");
        if !on.is_empty() {
            out.push_str(&format!("\n  connected: {}", names(&on)));
        }
        if !elsewhere.is_empty() {
            out.push_str(&format!("\n  connected on your other system only (not yet used on this one): {}", names(&elsewhere)));
        }
        out.push_str(&format!("\n  not connected (connect from Roomtone's Settings › Services; a service may not allow apps other than the speaker maker's): {}", names(&off)));
        if !hidden.is_empty() {
            out.push_str(&format!("\n  hidden by the person (Settings › Services › Show hidden services): {}", hidden.join(", ")));
        }
        out
    }

    /// Run one of the extra tools; `None` if `name` isn't one of them.
    pub(super) fn call_extra(&self, name: &str, a: &Value) -> Option<ToolResult> {
        let str_arg = |k: &str| a.get(k).and_then(|v| v.as_str()).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let bool_arg = |k: &str| a.get(k).and_then(|v| v.as_bool());
        let int_arg = |k: &str| a.get(k).and_then(|v| v.as_f64()).map(|v| v.round() as i64);
        if !name_is_extra(name) {
            return None;
        }
        let result: ToolResult = (|| match name {
            "browse" if str_arg("computer").is_some() => {
                let computer = str_arg("computer").unwrap_or_default();
                let (id, title) = match str_arg("ref") {
                    None => (String::new(), "Your computer".to_string()),
                    Some(r) => {
                        let item = self.item_by_ref(&r)?;
                        if !item.is_container {
                            return Ok(format!("“{}” is something to play, not a folder. Use play or resolve_address with ref {r}.", item.title));
                        }
                        (item.id, item.title)
                    }
                };
                let items = crate::sources::computer::library(&computer, &id, "")?;
                Ok(format!("{title}:\n{}", self.list_text("pc", &items, "Nothing here.")))
            }
            "browse" => match str_arg("ref") {
                None => {
                    self.use_system_of(a)?;
                    let (root, hidden) = self.playable_part(a, self.browse_root());
                    Ok(format!("{}{}", self.list_text("b", &root, "Nothing to browse yet."), if hidden > 0 { Self::hidden_note(hidden) } else { String::new() }))
                }
                Some(r) => {
                    let item = self.item_by_ref(&r)?;
                    if !item.is_container {
                        return Ok(format!("“{}” is something to play, not a folder. Use play with ref {r}.", item.title));
                    }
                    self.use_system_of(a)?;
                    let (items, hidden) = self.playable_part(a, self.fetch(&item.id)?);
                    Ok(format!("{}:\n{}{}", item.title, self.list_text("b", &items, "Nothing here."), if hidden > 0 { Self::hidden_note(hidden) } else { String::new() }))
                }
            },
            "list_scenes" => {
                let scenes = self.b.lock().config.scenes.clone();
                set_structured(json!({"scenes": scenes.iter().map(|s| json!({
                    "name": s.name,
                    "rooms": s.rooms.iter().map(|r| json!({"room": r.room, "volume": r.volume})).collect::<Vec<_>>(),
                    "group": s.group,
                    "play": s.play,
                    "shuffle": s.shuffle,
                    "sleep_minutes": s.sleep_minutes,
                })).collect::<Vec<_>>()}));
                if scenes.is_empty() {
                    return Ok("No scenes saved yet. Make one in the app's Scenes page.".into());
                }
                Ok(scenes
                    .iter()
                    .map(|s| {
                        let rooms: Vec<String> = s
                            .rooms
                            .iter()
                            .map(|r| match r.volume {
                                Some(v) => format!("{} at {v}", r.room),
                                None => r.room.clone(),
                            })
                            .collect();
                        let mut line = format!("{}: {}", s.name, rooms.join(", "));
                        if !s.play.is_empty() {
                            line.push_str(&format!("; plays {}", s.play));
                        }
                        if s.shuffle {
                            line.push_str(", shuffled");
                        }
                        if s.sleep_minutes > 0 {
                            line.push_str(&format!("; stops after {} minutes", s.sleep_minutes));
                        }
                        line
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            "apply_scene" => {
                let name = str_arg("name").ok_or("Say which scene (name)")?;
                let scene = self.b.lock().config.scenes.iter().find(|s| s.name.eq_ignore_ascii_case(&name)).cloned();
                let scene = scene
                    .ok_or_else(|| format!("No scene called “{name}”. Scenes: {}", self.b.lock().config.scenes.iter().map(|s| s.name.clone()).collect::<Vec<_>>().join(", ")))?;
                crate::scene::apply(&self.b, &scene, false).map(|steps| format!("Scene “{}” is on. {}", scene.name, steps.join(" ")))
            }
            "save_backup" => {
                let file = str_arg("file").ok_or("Say what to call it (file)")?;
                let folder = self.b.lock().config.mcp.files_folder.clone();
                let file = backup_path(&folder, &file)?;
                self.b.lock().backup_result = None;
                self.wait(Cmd::SaveBackup(file.clone(), crate::backup::Sections::default()))?;
                match self.b.lock().backup_result.clone() {
                    Some(BackupResult::Saved { counts, notes, .. }) => Ok(format!(
                        "Saved {} ({} favorites, {} playlists, {} alarms, {} of Roomtone's own).{}",
                        file.display(),
                        counts.favorites,
                        counts.playlists,
                        counts.alarms,
                        counts.app,
                        if notes.is_empty() { String::new() } else { format!(" Not included: {}", notes.join("; ")) }
                    )),
                    _ => Err("The backup didn't finish".into()),
                }
            }
            "export_backup" => {
                let file = scratch_file("export")?;
                let result = self.wait(Cmd::SaveBackup(file.clone(), crate::backup::Sections::default())).and_then(|_| std::fs::read_to_string(&file).map_err(|e| e.to_string()));
                let _ = std::fs::remove_file(&file);
                let text = result?;
                let counts = match self.b.lock().backup_result.clone() {
                    Some(BackupResult::Saved { counts, .. }) => counts,
                    _ => Default::default(),
                };
                set_structured(json!({
                    "backup": text,
                    "favorites": counts.favorites, "playlists": counts.playlists, "alarms": counts.alarms, "app": counts.app
                }));
                Ok(format!("Backup made: {} favorites, {} playlists, {} alarms, {} of Roomtone's own.", counts.favorites, counts.playlists, counts.alarms, counts.app))
            }
            "restore_backup" => {
                let text = str_arg("backup").ok_or("Give the backup's text (backup)")?;
                crate::backup::Backup::parse(&text)?;
                let file = scratch_file("restore")?;
                std::fs::write(&file, text).map_err(|e| e.to_string())?;
                self.b.lock().backup_result = None;
                let done = self.wait(Cmd::RestoreBackup(file.clone(), crate::backup::Sections::default()));
                let _ = std::fs::remove_file(&file);
                done?;
                match self.b.lock().backup_result.clone() {
                    Some(BackupResult::Restored(r)) => {
                        set_structured(json!({
                            "added": {"favorites": r.added.favorites, "playlists": r.added.playlists, "alarms": r.added.alarms, "app": r.added.app},
                            "skipped": {"favorites": r.skipped.favorites, "playlists": r.skipped.playlists, "alarms": r.skipped.alarms, "app": r.skipped.app},
                            "failed": {"favorites": r.failed.favorites, "playlists": r.failed.playlists, "alarms": r.failed.alarms, "app": r.failed.app},
                            "notes": r.notes
                        }));
                        Ok(format!(
                            "Restored: added {} favorites, {} playlists, {} alarms, {} of Roomtone's own; skipped {} already there; {} failed.{}",
                            r.added.favorites,
                            r.added.playlists,
                            r.added.alarms,
                            r.added.app,
                            r.skipped.favorites + r.skipped.playlists + r.skipped.alarms + r.skipped.app,
                            r.failed.favorites + r.failed.playlists + r.failed.alarms + r.failed.app,
                            if r.notes.is_empty() { String::new() } else { format!(" {}", r.notes.join(" ")) }
                        ))
                    }
                    _ => Err("The restore didn't finish".into()),
                }
            }
            "resolve_address" => {
                let computer = str_arg("computer").unwrap_or_default();
                if str_arg("ref").is_none() && !computer.trim().is_empty() {
                    let songs = crate::sources::computer::check(&computer)?;
                    set_structured(json!({"songs": songs}));
                    return Ok(format!("Roomtone is open on that computer and holds {songs} songs."));
                }
                let item = self.item_by_ref(&str_arg("ref").ok_or("Give a ref from browse, search, list_favorites or list_recent.")?)?;
                let mut found = if crate::sources::computer::is_share_song(&item) && !computer.trim().is_empty() {
                    crate::sources::computer::resolve(&item, &computer)?
                } else {
                    crate::sources::local_address(&item)?
                };
                if found.is_stream {
                    found.url = crate::sources::radio::resolve_stream(&found.url);
                }
                set_structured(json!({
                    "url": found.url,
                    "title": found.title,
                    "artist": found.artist,
                    "album": found.album,
                    "art": found.art,
                    "duration": found.duration,
                    "stream": found.is_stream,
                }));
                Ok(format!("{} — {}", found.title, found.url))
            }
            "list_recent" => {
                let recent = self.b.lock().recent.clone();
                Ok(self.list_text("rec", &recent, "Nothing played from this app yet."))
            }
            "add_favorite" => {
                let (gid, item) = if bool_arg("current") == Some(true) || str_arg("ref").is_none() {
                    let (_, gid) = self.room(a)?;
                    let now = self.b.lock().find_group(&gid).and_then(|(_, g)| g.now.as_item());
                    (Some(gid), now.ok_or("Nothing that can be saved is playing there (line-in, TV and the queue itself can't be favorites).")?)
                } else {
                    let gid = self.room(a).ok().map(|(_, g)| g);
                    (gid, self.item_by_ref(&str_arg("ref").unwrap_or_default())?)
                };
                if !item.can_be_favorite() {
                    return Err(format!("“{}” can't be a favorite.", item.title));
                }
                let title = item.title.clone();
                self.wait(Cmd::AddFavorite(gid, item))?;
                Ok(format!("Added “{title}” to Favorites"))
            }
            "remove_favorite" => {
                let item = self.item_by_ref(&str_arg("ref").unwrap_or_default())?;
                let kept = self.b.lock().config.favorites.iter().any(|f| f.id == item.id);
                if !item.is_favorite() && !kept {
                    return Err(format!("“{}” isn't a favorite. Use a ref from list_favorites.", item.title));
                }
                let title = item.title.clone();
                self.wait(Cmd::RemoveFavorite(item.id, item.title))?;
                Ok(format!("Removed “{title}” from Favorites"))
            }
            "save_queue_as_playlist" => {
                let (_, gid) = self.room(a)?;
                let name = str_arg("name").ok_or("Give the playlist a name.")?;
                self.wait(Cmd::SaveQueue(gid, name.clone()))?;
                Ok(format!("Saved the queue as “{name}”"))
            }
            "move_in_queue" => {
                let (_, gid) = self.room(a)?;
                let (from, to) = (int_arg("from").unwrap_or(0), int_arg("to").unwrap_or(0));
                if from < 1 || to < 1 {
                    return Err("Positions count from 1.".into());
                }
                self.wait(Cmd::LoadQueue(gid.clone()))?;
                let len = self.b.lock().find_group(&gid).and_then(|(_, g)| g.queue.as_ref().map(|q| q.len())).unwrap_or(0) as i64;
                if from > len || to > len {
                    return Err(format!("The queue has {len} songs."));
                }
                self.wait(Cmd::MoveInQueue(gid, (from - 1) as usize, (to - 1) as usize))?;
                Ok(format!("Moved song {from} to position {to}"))
            }
            "pause_all" => {
                let only = match str_arg("room") {
                    Some(_) => {
                        let (uuid, _) = self.room(a)?;
                        self.b.lock().find_room(&uuid).map(|(h, _)| h.id.clone())
                    }
                    None => None,
                };
                let playing: Vec<String> = {
                    let s = self.b.lock();
                    s.households
                        .iter()
                        .filter(|h| only.as_ref().is_none_or(|o| &h.id == o))
                        .flat_map(|h| h.groups.iter())
                        .filter(|g| g.now.transport == Transport::Playing)
                        .map(|g| g.id.clone())
                        .collect()
                };
                for g in &playing {
                    self.wait(Cmd::Pause(g.clone()))?;
                }
                Ok(if playing.is_empty() { "Nothing was playing.".into() } else { format!("Paused {} group(s)", playing.len()) })
            }
            "rename_room" => {
                let (uuid, _) = self.room(a)?;
                let name = str_arg("name").ok_or("Give the new name.")?;
                if name.chars().count() > 40 {
                    return Err("Room names can be up to 40 characters.".into());
                }
                let old = self.room_name(&uuid);
                self.wait(Cmd::Rename(uuid, name.clone()))?;
                Ok(format!("Renamed “{old}” to “{name}”"))
            }
            "create_alarm" => {
                let (uuid, _) = self.room(a)?;
                let (hour, minute) = parse_time(&str_arg("time").unwrap_or_default()).ok_or("Give the time as HH:MM, for example 07:30.")?;
                let recurrence = parse_days(a.get("days"))?;
                let mut alarm = Alarm {
                    hour,
                    minute,
                    duration_min: int_arg("minutes").unwrap_or(60).clamp(1, 180) as u32,
                    recurrence,
                    enabled: true,
                    room_uuid: uuid,
                    program_uri: "x-rincon-buzzer:0".into(),
                    program_name: "Chime".into(),
                    play_mode: "NORMAL".into(),
                    volume: int_arg("volume").unwrap_or(20).clamp(0, 100) as u8,
                    ..Default::default()
                };
                if let Some(r) = str_arg("ref") {
                    let item = self.item_by_ref(&r)?;
                    if item.uri.is_empty() {
                        return Err(format!("“{}” can't be played by an alarm; pick a favorite or a station.", item.title));
                    }
                    alarm.program_meta = crate::net::didl::metadata_for(&item);
                    alarm.program_uri = item.uri;
                    alarm.program_name = item.title;
                }
                let summary = format!("{:02}:{:02} · {} · {}", alarm.hour, alarm.minute, recurrence_label(&alarm.recurrence), alarm.program_name);
                self.wait(Cmd::SaveAlarm(alarm))?;
                let note = if self.b.lock().alarms_zone_unset { super::ZONE_UNSET_NOTE } else { "" };
                Ok(format!("{note}New alarm: {summary}"))
            }
            "delete_alarm" => {
                let id = str_arg("id").unwrap_or_default().trim_matches(['[', ']']).to_string();
                if self.b.lock().alarms.is_none() {
                    self.wait(Cmd::LoadAlarms)?;
                }
                if !self.b.lock().alarms.clone().unwrap_or_default().iter().any(|x| x.id == id) {
                    return Err(format!("No alarm with id “{id}”. Use list_alarms."));
                }
                self.wait(Cmd::DeleteAlarm(id.clone()))?;
                Ok(format!("Deleted alarm {id}"))
            }
            "check_s2" => {
                let (uuid, _) = self.room(a)?;
                let hid = self.b.lock().find_room(&uuid).map(|(h, _)| h.id.clone()).ok_or("That room isn't available right now")?;
                self.wait(Cmd::CheckS2(hid.clone()))?;
                let until = Instant::now() + Duration::from_secs(30);
                let state = loop {
                    let st = self.b.lock().s2.get(&hid).cloned();
                    match st {
                        Some(crate::model::S2State::Checking) | None if Instant::now() < until => thread::sleep(Duration::from_millis(150)),
                        other => break other,
                    }
                };
                match state {
                    Some(crate::model::S2State::Done(reports)) => Ok(reports
                        .iter()
                        .map(|r| {
                            let verdict = match r.verdict {
                                crate::s2::Verdict::AlreadyS2 => "already on S2",
                                crate::s2::Verdict::Can => "can move to S2",
                                crate::s2::Verdict::Cannot => "can't run S2",
                                crate::s2::Verdict::Check => "check: this model has a first generation that can't run S2",
                            };
                            format!("{} ({}): {verdict}", r.room, r.details.model_name)
                        })
                        .collect::<Vec<_>>()
                        .join("\n")),
                    Some(crate::model::S2State::Failed(e)) => Err(e),
                    _ => Err("No answer yet; try again in a moment.".into()),
                }
            }
            "diagnose_network" => {
                self.wait(Cmd::Diagnose)?;
                let until = Instant::now() + Duration::from_secs(40);
                loop {
                    let st = self.b.lock().diagnosis.clone();
                    match st {
                        Some(crate::model::DiagState::Done(d)) => return Ok(crate::diagnose::report(&d, crate::help::platform(), env!("CARGO_PKG_VERSION"))),
                        _ if Instant::now() < until => thread::sleep(Duration::from_millis(200)),
                        _ => return Err("The check hasn't finished; try again in a moment.".into()),
                    }
                }
            }
            "save_scene" => {
                use crate::config::{Scene, SceneRoom};
                let name = str_arg("name").ok_or("Give the scene a name.")?;
                let wanted = a.get("rooms").and_then(|r| r.as_array()).cloned().unwrap_or_default();
                if wanted.is_empty() {
                    return Err("Choose at least one room.".into());
                }
                let (household, rooms) = {
                    let s = self.b.lock();
                    let mut rooms = vec![];
                    let mut homes = std::collections::HashSet::new();
                    for w in &wanted {
                        let q = w.get("room").and_then(|r| r.as_str()).or_else(|| w.as_str()).ok_or("Each room needs a name.")?;
                        let uuid = find_room(&s, q)?;
                        let (h, r) = s.find_room(&uuid).ok_or("That room isn't available right now")?;
                        homes.insert(h.id.clone());
                        let volume = w.get("volume").and_then(|v| v.as_f64()).map(|v| v.round().clamp(0.0, 100.0) as u8);
                        rooms.push(SceneRoom { room: r.name.clone(), volume, ..Default::default() });
                    }
                    if homes.len() != 1 {
                        return Err("A scene's rooms must all be in one system.".into());
                    }
                    (homes.into_iter().next().unwrap_or_default(), rooms)
                };
                let scene = Scene {
                    name: name.clone(),
                    household,
                    rooms,
                    group: bool_arg("group").unwrap_or(true),
                    play: str_arg("play").unwrap_or_default(),
                    shuffle: bool_arg("shuffle").unwrap_or(false),
                    sleep_minutes: int_arg("sleep_minutes").unwrap_or(0).clamp(0, 720) as u32,
                    // An assistant can't set a speaker layout (that needs a person's confirmation), but
                    // saving a scene again must not throw away the one a person gave it.
                    layout: self.b.lock().config.scenes.iter().find(|x| x.name.eq_ignore_ascii_case(&name)).and_then(|x| x.layout.clone()),
                };
                self.wait(Cmd::SaveScene(None, scene))?;
                Ok(format!("Saved scene “{name}”"))
            }
            "delete_scene" => {
                let name = str_arg("name").ok_or("Which scene?")?;
                if !self.b.lock().config.scenes.iter().any(|x| x.name.eq_ignore_ascii_case(&name)) {
                    return Err(format!("There's no scene called “{name}”."));
                }
                let exact = self.b.lock().config.scenes.iter().find(|x| x.name.eq_ignore_ascii_case(&name)).map(|x| x.name.clone()).unwrap_or(name);
                self.wait(Cmd::DeleteScene(exact.clone()))?;
                Ok(format!("Deleted scene “{exact}”"))
            }
            "export_playlist" => {
                let item = self.item_by_ref(&str_arg("ref").ok_or("Which playlist? Give its ref from list_playlists.")?)?;
                let folder = self.b.lock().config.mcp.files_folder.clone();
                let file = file_in_folder(&folder, &str_arg("file").ok_or("Say what to call it (file)")?, &["m3u", "m3u8", "pls", "xspf", "csv", "json"])?;
                self.use_system_of(a)?;
                self.wait(Cmd::ExportPlaylist(item.clone(), file.clone()))?;
                if file.exists() {
                    Ok(format!("Saved “{}” as {}", item.title, file.display()))
                } else {
                    Err("The playlist wasn't saved".into())
                }
            }
            "save_group" => {
                let name = str_arg("name").ok_or("Give the group a name.")?;
                let names: Vec<String> = a.get("rooms").and_then(|r| r.as_array()).map(|v| v.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                if names.len() < 2 {
                    return Err("Choose at least two rooms.".into());
                }
                let (household, rooms) = {
                    let s = self.b.lock();
                    let ids = names.iter().map(|n| find_room(&s, n)).collect::<Result<Vec<_>, _>>()?;
                    let homes: std::collections::HashSet<String> = ids.iter().filter_map(|u| s.find_room(u).map(|(h, _)| h.id.clone())).collect();
                    if homes.len() != 1 {
                        return Err("A saved group's rooms must all be in one system.".into());
                    }
                    (homes.into_iter().next().unwrap_or_default(), ids)
                };
                self.wait(Cmd::SaveGroup(None, SavedGroup { name: name.clone(), household, rooms }))?;
                Ok(format!("Saved group “{name}”"))
            }
            "delete_saved_group" => {
                let name = str_arg("name").unwrap_or_default();
                let real = self.b.lock().config.groups.iter().find(|g| g.name.eq_ignore_ascii_case(&name)).map(|g| g.name.clone());
                let real = real.ok_or_else(|| format!("No saved group called “{name}”"))?;
                self.wait(Cmd::DeleteGroup(real.clone()))?;
                Ok(format!("Deleted group “{real}”"))
            }
            "list_services" => {
                self.use_system_of(a)?;
                Ok(self.service_status())
            }
            "connect_service" => {
                let wanted = str_arg("service").unwrap_or_default();
                let (sid, name) = self.find_service(&wanted)?;
                if self.b.lock().config.account(sid).is_some() {
                    return Ok(format!("{name} is already connected."));
                }
                self.b.lock().link = None;
                self.wait(Cmd::ConnectService(sid))?;
                let until = Instant::now() + Duration::from_secs(25);
                loop {
                    {
                        let s = self.b.lock();
                        if s.config.account(sid).is_some() {
                            return Ok(format!("{name} is connected."));
                        }
                        if let Some(l) = s.link.as_ref().filter(|l| l.sid == sid) {
                            if l.failed {
                                return Err(l.status.clone());
                            }
                            if !l.url.is_empty() || !l.code.is_empty() {
                                let mut out = format!("To connect {name}, open this page and approve:\n{}", l.url);
                                if !l.code.is_empty() {
                                    out.push_str(&format!("\nCode: {}", l.code));
                                }
                                out.push_str("\nThen call service_sign_in to see when it's done (it waits up to 6 minutes).");
                                return Ok(out);
                            }
                        }
                    }
                    if Instant::now() > until {
                        return Err(format!("{name} is taking a while to answer; try again."));
                    }
                    thread::sleep(Duration::from_millis(150));
                }
            }
            "service_sign_in" => {
                if bool_arg("cancel") == Some(true) {
                    self.wait(Cmd::CancelLink)?;
                    return Ok("Sign-in cancelled.".into());
                }
                let s = self.b.lock();
                match s.link.as_ref() {
                    None => Ok("No sign-in is in progress.".into()),
                    Some(l) if l.failed => Err(l.status.clone()),
                    Some(l) if l.done => Ok(format!("{} is connected.", l.name)),
                    Some(l) => Ok(format!("Waiting for approval for {}. {}\n{}", l.name, l.url, if l.code.is_empty() { String::new() } else { format!("Code: {}", l.code) })),
                }
            }
            "hide_service" => {
                let wanted = str_arg("service").unwrap_or_default();
                let (sid, name) = self.find_service(&wanted)?;
                let hidden = bool_arg("hidden").unwrap_or(true);
                if self.b.lock().config.service_hidden(sid) == hidden {
                    return Ok(format!("{name} is already {}.", if hidden { "hidden" } else { "shown" }));
                }
                self.wait(Cmd::HideService(sid, hidden))?;
                Ok(format!("{name} is now {}.", if hidden { "hidden from lists and search" } else { "shown again" }))
            }
            "disconnect_service" => {
                let wanted = str_arg("service").unwrap_or_default();
                let (sid, name) = self.find_service(&wanted)?;
                if self.b.lock().config.account(sid).is_none() {
                    return Ok(format!("{name} isn't connected."));
                }
                self.wait(Cmd::DisconnectService(sid))?;
                Ok(format!("Signed Roomtone out of {name}."))
            }
            "check_service" => {
                let wanted = str_arg("service").unwrap_or_default().to_lowercase();
                let acc = self.b.lock().config.accounts.iter().find(|x| x.name.to_lowercase().contains(&wanted)).cloned();
                let acc = acc.ok_or_else(|| format!("“{wanted}” isn't connected. See list_services."))?;
                self.b.lock().service_checks.remove(&acc.sid);
                self.wait(Cmd::CheckService(acc.sid))?;
                let until = Instant::now() + Duration::from_secs(45);
                loop {
                    if let Some(r) = self.b.lock().service_checks.get(&acc.sid).filter(|r| !r.is_empty()) {
                        let failed = r.starts_with('!');
                        let text = format!("{}: {}", acc.name, r.trim_start_matches('!'));
                        return if failed { Err(text) } else { Ok(text) };
                    }
                    if Instant::now() > until {
                        return Err(format!("{} is taking a while to answer; try again.", acc.name));
                    }
                    thread::sleep(Duration::from_millis(150));
                }
            }
            "get_volume_limits" => {
                let (l, rooms) = {
                    let st = self.b.lock();
                    let names: Vec<(String, String)> = st.households.iter().flat_map(|h| h.rooms.iter()).map(|r| (r.uuid.clone(), r.name.clone())).collect();
                    (st.config.volume_limits.clone(), names)
                };
                let name_of = |id: &str| rooms.iter().find(|(u, _)| u == id).map(|(_, n)| n.clone()).unwrap_or_else(|| id.to_string());
                let hm = |m: u16| format!("{:02}:{:02}", m / 60, m % 60);
                let mut out = String::new();
                for r in &l.rooms {
                    out.push_str(&format!("{} is limited to {}\n", name_of(&r.room), r.max));
                }
                if l.rooms.is_empty() {
                    out.push_str("No room has its own limit.\n");
                }
                out.push_str(&if l.quiet.enabled {
                    format!("Quiet hours {}–{}, no louder than {}\n", hm(l.quiet.from), hm(l.quiet.to), l.quiet.max)
                } else {
                    "Quiet hours are off.\n".to_string()
                });
                out.push_str(if l.keep_down {
                    "Roomtone reduces the volume if a room exceeds its limit."
                } else {
                    "Roomtone doesn't reduce the volume of rooms that exceed their limit."
                });
                set_structured(json!({
                    "rooms": l.rooms.iter().map(|r| json!({"room": name_of(&r.room), "max": r.max})).collect::<Vec<_>>(),
                    "quiet": {"enabled": l.quiet.enabled, "from": hm(l.quiet.from), "to": hm(l.quiet.to), "max": l.quiet.max},
                    "keep_down": l.keep_down
                }));
                Ok(out)
            }
            "set_volume_limits" => {
                let parse_hm = |k: &str| -> Result<Option<u16>, String> {
                    match str_arg(k) {
                        None => Ok(None),
                        Some(t) => {
                            let (h, m) = t.split_once(':').ok_or(format!("{k} should look like 22:00"))?;
                            let (h, m): (u16, u16) =
                                (h.trim().parse().map_err(|_| format!("{k} should look like 22:00"))?, m.trim().parse().map_err(|_| format!("{k} should look like 22:00"))?);
                            if h > 23 || m > 59 {
                                return Err(format!("{k} should look like 22:00"));
                            }
                            Ok(Some(h * 60 + m))
                        }
                    }
                };
                let mut l = self.b.lock().config.volume_limits.clone();
                if let Some(list) = a.get("room_limits").and_then(|v| v.as_array()) {
                    for e in list {
                        let name = e.get("room").and_then(|v| v.as_str()).ok_or("Each limit needs a room")?;
                        let max = e.get("max").and_then(|v| v.as_f64()).ok_or("Each limit needs a max")?.round().clamp(0.0, 100.0) as u8;
                        let id = find_room(&self.b.lock(), name)?;
                        l.rooms.retain(|r| r.room != id);
                        if max < 100 {
                            l.rooms.push(crate::config::RoomLimit { room: id, max });
                        }
                    }
                }
                if let Some(v) = bool_arg("quiet_enabled") {
                    l.quiet.enabled = v;
                }
                if let Some(v) = parse_hm("quiet_from")? {
                    l.quiet.from = v;
                }
                if let Some(v) = parse_hm("quiet_to")? {
                    l.quiet.to = v;
                }
                if let Some(v) = int_arg("quiet_max") {
                    l.quiet.max = v.clamp(0, 100) as u8;
                }
                if let Some(v) = bool_arg("keep_down") {
                    l.keep_down = v;
                }
                self.wait(Cmd::SetVolumeLimits(l))?;
                Ok("Saved the volume limits".into())
            }
            "add_speaker" => {
                let addr = str_arg("address").ok_or("Give the speaker's address, like 192.168.1.20")?;
                let ok = !addr.is_empty() && addr.split('.').count() == 4 && addr.split('.').all(|p| p.parse::<u8>().is_ok());
                if !ok {
                    return Err("That doesn't look like an address. It should be four numbers with dots, like 192.168.1.20".into());
                }
                let before: usize = self.b.lock().households.iter().map(|h| h.rooms.len()).sum();
                self.wait(Cmd::AddManual(addr.clone()))?;
                thread::sleep(Duration::from_secs(4));
                let after: usize = self.b.lock().households.iter().map(|h| h.rooms.len()).sum();
                if after > before {
                    Ok(format!("Added {addr}: {} new room(s)", after - before))
                } else {
                    Ok(format!("Asked {addr}, but no new room appeared. Check the address and that the speaker is on."))
                }
            }
            "scan_network" => {
                let range = str_arg("range").ok_or("Give the range to scan, like 192.168.20.0/24")?;
                crate::net::discovery::parse_range(&range)?;
                let before: usize = self.b.lock().households.iter().map(|h| h.rooms.len()).sum();
                self.b.lock().scan = None;
                self.b.send(Cmd::ScanRange(range.clone()));
                let until = Instant::now() + Duration::from_secs(90);
                while !self.b.lock().scan.as_ref().is_some_and(|s| s.finished) && Instant::now() < until {
                    thread::sleep(Duration::from_millis(200));
                }
                let scan = self.b.lock().scan.clone().unwrap_or_default();
                // The addresses are also given as data, so an app can remember them.
                set_structured(json!({"found": scan.found, "tried": scan.done, "total": scan.total, "finished": scan.finished}));
                if !scan.finished {
                    return Ok(format!("Still scanning {range}: tried {} of {} addresses so far. Ask again in a moment.", scan.done, scan.total));
                }
                if scan.found.is_empty() {
                    return Ok(format!(
                        "No speakers answered in {range} ({} addresses tried). Check the range, and that the router lets this computer reach port 1400 there.",
                        scan.total
                    ));
                }
                thread::sleep(Duration::from_secs(5));
                let after: usize = self.b.lock().households.iter().map(|h| h.rooms.len()).sum();
                Ok(format!("Found speakers at {} ({} addresses tried). {} new room(s) appeared.", scan.found.join(", "), scan.total, after.saturating_sub(before)))
            }
            "keep_in_step" => {
                let ids: Vec<String> = self.b.lock().households.iter().filter(|h| h.is_set_up()).map(|h| h.id.clone()).collect();
                if ids.len() < 2 {
                    return Err("Keeping systems in step needs two systems. Only one was found.".into());
                }
                let from = match str_arg("from") {
                    None => None,
                    Some(g) => {
                        let s = self.b.lock();
                        let labels = s.system_labels();
                        let named = |f: &dyn Fn(usize) -> bool| (0..s.households.len()).filter(|&i| s.households[i].is_set_up() && f(i)).collect::<Vec<_>>();
                        let mut hits = named(&|i| s.households[i].id == g);
                        if hits.is_empty() {
                            hits = named(&|i| labels[i].title.eq_ignore_ascii_case(g.trim()));
                        }
                        if hits.is_empty() {
                            hits = named(&|i| s.households[i].system.label().eq_ignore_ascii_case(g.trim()));
                        }
                        match hits.as_slice() {
                            [i] => Some(s.households[*i].id.clone()),
                            [] => return Err(format!("There's no system called \"{g}\" here. Use an id or name from get_status.")),
                            _ => return Err(format!("More than one system matches \"{g}\". Use an id or name from get_status.")),
                        }
                    }
                };
                let sections = crate::backup::Sections {
                    favorites: bool_arg("favorites").unwrap_or(true),
                    playlists: bool_arg("playlists").unwrap_or(true),
                    alarms: bool_arg("alarms").unwrap_or(true),
                    app: false,
                };
                let apply = bool_arg("apply").unwrap_or(false);
                self.wait(if apply { Cmd::ApplySync(ids, sections, from) } else { Cmd::PreviewSync(ids, sections, from) })?;
                let st = self.b.lock();
                let list = if apply { st.sync_result.clone() } else { st.sync_preview.clone() };
                let Some(list) = list else { return Err("Nothing came back. Try again in a moment.".into()) };
                let mut out = String::new();
                for (name, r) in &list {
                    if apply {
                        out.push_str(&format!(
                            "{name}: added {} favorites, {} playlists, {} alarms; {} already there; {} failed\n",
                            r.added.favorites,
                            r.added.playlists,
                            r.added.alarms,
                            r.skipped.favorites + r.skipped.playlists + r.skipped.alarms,
                            r.failed.favorites + r.failed.playlists + r.failed.alarms
                        ));
                        for n in &r.notes {
                            out.push_str(&format!("  {n}\n"));
                        }
                    } else if r.would.is_empty() {
                        out.push_str(&format!("{name}: already in step\n"));
                    } else {
                        out.push_str(&format!("{name} would get:\n"));
                        for w in &r.would {
                            out.push_str(&format!("  {w}\n"));
                        }
                    }
                }
                if !apply {
                    out.push_str("Nothing was changed. Run again with apply true to do it.");
                }
                Ok(out)
            }
            "find_speakers" => {
                self.wait(Cmd::Discover)?;
                thread::sleep(Duration::from_secs(4));
                let s = self.b.lock();
                let rooms: usize = s.households.iter().map(|h| h.rooms.len()).sum();
                Ok(format!("{} system(s), {rooms} room(s) found", s.households.len()))
            }
            "add_station" => {
                let url = str_arg("url").ok_or("Give the stream's web address.")?;
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    return Err("The address should start with http:// or https://".into());
                }
                let station = Station { name: str_arg("name").unwrap_or_default(), url, genre: str_arg("genre").unwrap_or_default() };
                self.wait(Cmd::AddStation(station))?;
                Ok("Added to My stations".into())
            }
            "remove_station" => {
                let q = str_arg("station").unwrap_or_default().to_lowercase();
                let found = self.b.lock().config.stations.iter().find(|x| x.url.to_lowercase() == q || x.name.to_lowercase() == q).cloned();
                let found = found.ok_or_else(|| format!("No station “{q}” in My stations"))?;
                self.wait(Cmd::RemoveStation(found.url.clone()))?;
                Ok(format!("Removed “{}” from My stations", found.name))
            }
            "subscribe_podcast" => {
                let item = self.item_by_ref(&str_arg("ref").unwrap_or_default())?;
                let show: Podcast =
                    crate::sources::podcasts::podcast_of(&item).ok_or_else(|| format!("“{}” isn't a podcast show. Search for the show and use its ref.", item.title))?;
                let title = show.title.clone();
                self.wait(Cmd::Subscribe(show))?;
                Ok(format!("Subscribed to “{title}”"))
            }
            "unsubscribe_podcast" => {
                let q = str_arg("show").unwrap_or_default().to_lowercase();
                let found = self.b.lock().config.podcasts.iter().find(|p| p.title.to_lowercase().contains(&q)).cloned();
                let found = found.ok_or_else(|| format!("You're not subscribed to “{q}”"))?;
                self.wait(Cmd::Unsubscribe(found.feed.clone()))?;
                Ok(format!("Unsubscribed from “{}”", found.title))
            }
            _ => Err(String::new()),
        })();
        Some(result)
    }

    // ---------- Resources ----------

    pub(super) fn resources(&self) -> Value {
        json!({"resources": [
            {"uri": "roomtone://status", "name": "status", "title": "Systems, rooms and what's playing", "mimeType": "application/json"},
            {"uri": "roomtone://now-playing", "name": "now-playing", "title": "What every group is playing", "mimeType": "application/json"},
            {"uri": "roomtone://favorites", "name": "favorites", "title": "The system's favorites", "mimeType": "text/plain"},
            {"uri": "roomtone://alarms", "name": "alarms", "title": "Every alarm", "mimeType": "text/plain"},
        ]})
    }

    pub(super) fn resource_templates(&self) -> Value {
        json!({"resourceTemplates": [
            {"uriTemplate": "roomtone://queue/{room}", "name": "queue", "title": "A room's queue", "mimeType": "text/plain"},
        ]})
    }

    pub(super) fn read_resource(&self, uri: &str) -> Result<Value, (i64, String)> {
        let text = |mime: &str, t: ToolResult| match t {
            Ok(t) => Ok(json!({"contents": [{"uri": uri, "mimeType": mime, "text": t}]})),
            Err(e) => Err((-32603, e)),
        };
        if let Some(room) = uri.strip_prefix("roomtone://queue/") {
            let room = percent_decode(room);
            return text("text/plain", self.call("get_queue", &json!({"room": room})));
        }
        match uri {
            "roomtone://status" => text("application/json", self.call("get_status", &json!({}))),
            "roomtone://now-playing" => {
                let s = self.b.lock();
                let groups: Vec<Value> = s.households.iter().flat_map(|h| h.groups.iter().map(|g| self.group_line(&s, h, g))).collect();
                text("application/json", Ok(serde_json::to_string_pretty(&groups).unwrap_or_default()))
            }
            "roomtone://favorites" => text("text/plain", self.call("list_favorites", &json!({}))),
            "roomtone://alarms" => text("text/plain", self.call("list_alarms", &json!({}))),
            _ => Err((-32002, format!("Resource not found: {uri}"))),
        }
    }

    // ---------- Prompts ----------

    pub(super) fn prompts(&self) -> Value {
        json!({"prompts": [
            {"name": "play_for_mood", "title": "Play music for a mood", "description": "Find and play something that fits a mood or activity.",
             "arguments": [{"name": "mood", "description": "e.g. relaxed dinner, focus, party", "required": true}, {"name": "room", "description": "Where to play it", "required": false}]},
            {"name": "bedtime", "title": "Wind down a room", "description": "Lower the volume gently and set a sleep timer.",
             "arguments": [{"name": "room", "required": true}, {"name": "minutes", "description": "Sleep timer length (default 30)", "required": false}]},
            {"name": "whole_home", "title": "Play everywhere", "description": "Group the rooms of a system and play something in all of them.",
             "arguments": [{"name": "what", "description": "What to play", "required": true}]},
            {"name": "morning_alarm", "title": "Set a wake-up alarm", "description": "Create an alarm that plays a favorite.",
             "arguments": [{"name": "room", "required": true}, {"name": "time", "description": "HH:MM", "required": true}]},
        ]})
    }

    pub(super) fn get_prompt(&self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or(json!({}));
        let arg = |k: &str, d: &str| args.get(k).and_then(|v| v.as_str()).filter(|v| !v.is_empty()).unwrap_or(d).to_string();
        let text = match name {
            "play_for_mood" => format!(
                "Play music for this mood in {}: \"{}\". First call get_status. Look through list_favorites and list_playlists for something that fits; if nothing does, use search. Then call play with the best ref and tell me what you picked.",
                arg("room", "the room selected in the app"),
                arg("mood", "relaxed")
            ),
            "bedtime" => format!(
                "Wind down {}: call now_playing, lower the volume to about two-thirds of its current level with set_volume (never above 25), then set sleep_timer to {} minutes. Tell me what you changed.",
                arg("room", "the room"),
                arg("minutes", "30")
            ),
            "whole_home" => format!(
                "Play \"{}\" in every room of the main system: call get_status, then group_all, then find it with list_favorites, list_playlists or search and play it in the lead room. Rooms of the other system can follow with play_along.",
                arg("what", "my favorites")
            ),
            "morning_alarm" => format!(
                "Set a wake-up alarm in {} at {} on weekdays: pick a calm favorite from list_favorites and call create_alarm with its ref, volume 15 and 45 minutes. Confirm the alarm afterwards with list_alarms.",
                arg("room", "the bedroom"),
                arg("time", "07:00")
            ),
            other => return Err((-32602, format!("Unknown prompt: {other}"))),
        };
        Ok(json!({"description": name, "messages": [{"role": "user", "content": {"type": "text", "text": text}}]}))
    }

    // ---------- Completions ----------

    /// Suggest room names (and saved groups, days) while an assistant fills in an argument.
    pub(super) fn complete(&self, params: &Value) -> Value {
        let arg = params.get("argument").cloned().unwrap_or(json!({}));
        let name = arg.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let typed = arg.get("value").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
        let s = self.b.lock();
        let options: Vec<String> = match name {
            "room" | "rooms" | "other_room" | "from_room" => s.households.iter().flat_map(|h| h.rooms.iter().map(|r| r.name.clone())).collect(),
            "name" => s.config.groups.iter().map(|g| g.name.clone()).collect(),
            "days" => ["daily", "weekdays", "weekends", "once"].iter().map(|x| x.to_string()).collect(),
            "mood" => ["relaxed", "focus", "dinner", "party", "workout", "sleep"].iter().map(|x| x.to_string()).collect(),
            _ => vec![],
        };
        let mut values: Vec<String> = options.into_iter().filter(|o| o.to_lowercase().starts_with(&typed) || o.to_lowercase().contains(&typed)).collect();
        values.sort();
        values.dedup();
        let total = values.len();
        values.truncate(100);
        json!({"completion": {"values": values, "total": total, "hasMore": total > 100}})
    }
}

fn name_is_extra(name: &str) -> bool {
    tools().iter().any(|t| t.0 == name)
}

/// "Living%20Room" → "Living Room".
pub(super) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Where a backup may be written: always inside the folder the person chose. A bare file name goes
/// there; a longer path must already point into it. The name must end in `.json`, nothing already
/// there is overwritten, and the folder must exist.
pub(super) fn backup_path(folder: &str, file: &str) -> Result<std::path::PathBuf, String> {
    file_in_folder(folder, file, &["json"])
}

/// The same rules for any file an assistant may write: inside the chosen folder, one of the
/// allowed endings, never over something that exists.
pub(super) fn file_in_folder(folder: &str, file: &str, endings: &[&str]) -> Result<std::path::PathBuf, String> {
    use std::path::{Component, Path, PathBuf};
    let folder = folder.trim();
    if folder.is_empty() {
        return Err("No folder has been chosen for assistants' files. The person can choose one in Settings › Assistant link.".into());
    }
    let home = || std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).ok_or("Can't find the home folder");
    let expand = |p: &str| -> Result<PathBuf, String> {
        match p.strip_prefix("~/") {
            Some(rest) => Ok(home()?.join(rest)),
            None => Ok(PathBuf::from(p)),
        }
    };
    let folder = std::fs::canonicalize(expand(folder)?).map_err(|_| "The folder chosen for assistants' files doesn't exist".to_string())?;
    let given = expand(file.trim())?;
    if given.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("The file must be inside the chosen folder".into());
    }
    let target = if given.parent().is_none_or(|p| p.as_os_str().is_empty()) {
        folder.join(&given)
    } else {
        let dir = std::fs::canonicalize(given.parent().unwrap_or(Path::new(""))).map_err(|_| "That folder doesn't exist".to_string())?;
        if dir != folder {
            return Err("The file must be inside the chosen folder".into());
        }
        dir.join(given.file_name().ok_or("Say what to call it (file)")?)
    };
    if !target.extension().is_some_and(|e| endings.iter().any(|x| e.eq_ignore_ascii_case(x))) {
        return Err(format!("The file name must end in {}", endings.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join(", ")));
    }
    if target.exists() {
        return Err(format!("{} already exists; choose a new name so nothing is overwritten.", target.display()));
    }
    Ok(target)
}

/// A fresh file name in the app's own data folder for handing a backup across (the apps keep the
/// text; the file lives only for the length of the call).
fn scratch_file(what: &str) -> Result<std::path::PathBuf, String> {
    let dir = crate::config::Config::data_dir().unwrap_or_else(std::env::temp_dir);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    Ok(dir.join(format!(".backup-{what}-{nanos}.json")))
}
