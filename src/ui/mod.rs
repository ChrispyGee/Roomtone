//! The window: sidebar, page area, rooms/queue panel and the now-playing bar.

pub(crate) mod art;
mod layout;
mod lists;
mod pages;
mod popup;

/// The small player's size in points, and where it goes (used by the Windows icon's code).
#[cfg(target_os = "windows")]
pub fn popup_size() -> (f32, f32) {
    (popup::W, popup::H)
}
#[cfg(target_os = "windows")]
pub use popup::place as popup_place;
mod scenes;
pub mod theme;
pub mod widgets;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Align, Color32, Layout, Rect, RichText, Sense, Stroke};

use crate::backend::{Backend, Cmd, Waker};
use crate::model::*;
use crate::net::speaker::PlayHow;
use art::ArtCache;
use theme::*;
use widgets::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum View {
    Home,
    Search,
    Favorites,
    Playlists,
    Library,
    Radio,
    Inputs,
    Alarms,
    Settings,
    NowPlaying,
    Room(String),
    History,
    Scenes,
}

pub struct App {
    backend: Backend,
    art: ArtCache,
    popup: popup::State,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    popup_was_open: bool,
    view: View,
    stack: Vec<Item>,
    search: String,
    searched: String,
    search_edit_at: Option<Instant>,
    right_tab: usize,
    /// The tab open in Settings: 0 is About, and it is About every time the app starts.
    settings_tab: usize,
    /// Arranging the order of the room cards (the up/down buttons are showing).
    arranging: bool,
    window_watcher: crate::window::Watcher,
    group_editor: Option<(String, Vec<String>)>,
    alarm_editor: Option<Alarm>,
    /// The rooms a new alarm is made in (one alarm each).
    alarm_rooms: Vec<String>,
    /// The quick timer's room, minutes and volume.
    timer_room: String,
    timer_minutes: u32,
    timer_volume: u8,
    rename: Option<(String, String)>,
    /// A system being named: its household id and the text so far.
    rename_system: Option<(String, String)>,
    save_queue: Option<(String, String)>,
    manual_ip: String,
    seek_drag: Option<f32>,
    /// Lyrics: the song last asked for, and the line last scrolled to.
    lyrics_ui: (String, Option<usize>),
    local_vol: HashMap<String, (f32, Instant)>,
    /// Group cards whose per-room volume sliders are open.
    rooms_open: std::collections::HashSet<String>,
    asked: HashMap<String, Instant>,
    out: Vec<Cmd>,
    select: Option<String>,
    pick_household: Option<usize>,
    shot: Option<PathBuf>,
    frame: u64,
    /// Picture checks only (ROOMTONE_TEST_DRAG): where each room card is, to drag between them.
    test_cards: Vec<(String, egui::Pos2)>,
    /// The same for the queue's rows (ROOMTONE_TEST_DRAG=queue).
    test_rows: Vec<egui::Pos2>,
    list_filter: String,
    list_sort: usize,
    /// A letter was clicked in the A–Z strip: scroll to this row of the list being drawn.
    jump_to: Option<usize>,
    /// What's typed in the queue's search box.
    queue_filter: String,
    list_genre: Option<String>,
    /// A decade from the list's year menu ("1990s"), or empty.
    list_year: String,
    list_key: String,
    search_sources: std::collections::HashSet<String>,
    search_types: std::collections::HashSet<String>,
    search_sort: usize,
    /// Which part of a streaming artist's page is shown: all, top tracks, albums or radio.
    artist_tab: usize,
    search_genre: Option<String>,
    /// What was typed in the year box: 1985, 1980s, 1985-89.
    search_year: String,
    /// The network range typed for *Scan another network*.
    scan_text: String,
    /// The box that narrows the *More services* list.
    more_filter: String,
    /// Whether Settings › Services lists the services the person hid.
    show_hidden_services: bool,
    /// Albums already sent for a year look-up this run.
    years_asked: std::collections::HashSet<String>,
    /// Albums sent for a year look-up since the last time none were waiting (for the progress bar).
    years_total: usize,
    station_editor: Option<crate::config::Station>,
    radio_tag: String,
    radio_search: String,
    radio_searched: String,
    library_scope: usize,
    subscribed: std::collections::HashSet<String>,
    link_dismissed: bool,
    speakers_open: bool,
    /// The *Can't find your speakers?* window.
    finder_open: bool,
    /// What screen readers were last told is playing.
    announced: String,
    /// A room card the mouse went down on (its group, where), which becomes a drag once it moves.
    press_card: Option<(String, egui::Pos2)>,
    /// The room card being dragged (its group), and the card it is over.
    drag_room: Option<String>,
    drop_over: Option<String>,
    /// A queue row being dragged: (where it was, where it would go).
    queue_drag: Option<(usize, usize)>,
    /// The scene being made or changed: (its name before, the scene).
    scene_editor: Option<(Option<String>, crate::config::Scene)>,
    /// Whether the connection type of every room was asked for since *Your speakers* was opened.
    connections_asked: bool,
    merged_source: usize,
    current_group: Option<String>,
    /// This computer is the place to play (so speaker-only music is dimmed).
    local_target: bool,
    /// A Cast device is the place to play (it reaches the same few sources as This computer).
    cast_target: bool,
    /// Saved favorites this frame: (address, favorite id) on the speakers, and ids kept in the app.
    speaker_favs: Vec<(String, String)>,
    app_favs: std::collections::HashSet<String>,
    /// A named group being created or edited: (old name if editing, the group).
    group_preset: Option<(Option<String>, crate::config::SavedGroup)>,
    /// Short notes to show once the shared state is free again.
    notes: Vec<String>,
    /// The appearance last applied ("auto", "light", "dark").
    applied_theme: String,
    /// Set once the `--screenshot` picture has been saved.
    shot_saved: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// For each group playing along with one in another system: "S1 · Office".
    along: HashMap<String, String>,
    /// A software update waiting for the person to confirm: (household id, system, version).
    update_confirm: Option<(String, System, String, Vec<String>)>,
    /// Forgetting a system that isn't answering, waiting for the person to confirm: (household id, system).
    forget_confirm: Option<(String, System)>,
    /// A change to how speakers are bonded, waiting for the person to confirm: (title, what it does, the command).
    pub(super) layout_confirm: Option<(String, String, Cmd)>,
    /// The choices made so far in the speaker setup card.
    pub(super) layout_form: layout::Form,
    /// Which parts of a backup file to restore (ticked in Settings).
    backup_sections: crate::backup::Sections,
    /// Which systems (household ids) to restore a chosen backup onto; `None` until suggested.
    backup_targets: Option<Vec<String>>,
    /// Keeping systems in step: which systems, which lists, and one way from which (`None`: both ways).
    sync_systems: Option<Vec<String>>,
    sync_sections: crate::backup::Sections,
    sync_from: Option<String>,
}

/// A playlist saved on the speakers (the kind that can be exported).
pub(super) fn is_saved_playlist(item: &Item) -> bool {
    item.parent_id == "SQ:" && item.is_container && item.id.starts_with("SQ:")
}

/// A waker that asks this window to draw again.
fn window_waker(ctx: &egui::Context) -> Waker {
    let ctx = ctx.clone();
    Waker::new(move || ctx.request_repaint())
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, shot: Option<PathBuf>, demo: bool, view: Option<&str>) -> App {
        let preset_search = view.and_then(|v| v.strip_prefix("search:")).map(String::from);
        let open_speakers = view == Some("speakers");
        let open_finder = view == Some("finder");
        let open_new_group = view == Some("newgroup");
        // Test hook: "--view open:<list id>" opens that list in the library.
        let open_list = view.and_then(|v| v.strip_prefix("open:")).map(|id| Item {
            id: id.to_string(),
            title: id.rsplit('/').next().unwrap_or(id).trim_start_matches("ALL:").trim_start_matches("ARTIST:").to_string(),
            class: if id.contains("ARTIST/") || id.starts_with("ARTIST:") || id.contains(":artist:") {
                "object.container.person.musicArtist".into()
            } else if id.contains("ALBUM/") {
                "object.container.album.musicAlbum".into()
            } else {
                "object.container".into()
            },
            source: if id.starts_with("LOCAL:") {
                "local".into()
            } else if let Some(n) = id.strip_prefix("SVC:").and_then(|r| r.split('/').next()) {
                format!("svc:{n}")
            } else {
                String::new()
            },
            is_container: true,
            ..Default::default()
        });
        let view = if open_list.is_some() { Some("library") } else { view };
        let view = match view.map(|v| if v.starts_with("search:") { "search" } else { v }).unwrap_or("home") {
            "search" => View::Search,
            "favorites" => View::Favorites,
            "playlists" => View::Playlists,
            "library" => View::Library,
            "radio" => View::Radio,
            "inputs" => View::Inputs,
            "alarms" => View::Alarms,
            "settings" => View::Settings,
            "nowplaying" => View::NowPlaying,
            "services" => View::Settings,
            "history" => View::History,
            "scenes" => View::Scenes,
            "speakers" => View::Home,
            "room" => View::Room(std::env::var("ROOMTONE_TEST_ROOM").unwrap_or_else(|_| "D-LIVING".into())),
            _ => View::Home,
        };
        theme::apply(&cc.egui_ctx);
        let backend = Backend::start(window_waker(&cc.egui_ctx), demo);
        // For pictures of the experimental "This computer" room without changing the saved settings.
        if shot.is_some() && std::env::var_os("ROOMTONE_TEST_LOCAL").is_some() {
            backend.lock().config.local_play = true;
        }
        // The same for the Cast devices (the demo system's pretend ones; nothing leaves the computer).
        if shot.is_some() && demo && std::env::var_os("ROOMTONE_TEST_CAST").is_some() {
            backend.lock().config.cast_play = true;
        }
        #[cfg(feature = "local-audio")]
        if shot.is_some() && std::env::var_os("ROOMTONE_TEST_LOCAL").is_some() {
            // Pictures never make a sound.
            backend.set_local_output(&window_waker(&cc.egui_ctx), std::sync::Arc::new(crate::local_audio::Silent::default()));
        } else {
            crate::local_audio::install(&backend, &window_waker(&cc.egui_ctx));
        }
        // Picture checks mustn't take the assistant link's port from a running copy.
        if shot.is_none() {
            crate::mcp::start_http(crate::mcp::Mcp::new(backend.clone()), window_waker(&cc.egui_ctx));
            crate::frame::start(crate::frame::Frame::new(backend.clone()), window_waker(&cc.egui_ctx));
        }
        App {
            backend,
            art: ArtCache::new(&cc.egui_ctx),
            popup: popup::State::default(),
            popup_was_open: false,
            view,
            stack: open_list.into_iter().collect(),
            search: preset_search.clone().unwrap_or_default(),
            searched: String::new(),
            search_edit_at: preset_search.map(|_| Instant::now() - Duration::from_secs(2)),
            right_tab: 0,
            // Picture checks: ROOMTONE_TEST_SETTINGS_TAB=2 opens Settings on its Services tab.
            settings_tab: std::env::var("ROOMTONE_TEST_SETTINGS_TAB").ok().and_then(|v| v.parse().ok()).unwrap_or(0),
            arranging: false,
            window_watcher: crate::window::Watcher::new(if shot.is_some() { None } else { crate::window::load() }),
            group_editor: None,
            alarm_editor: None,
            alarm_rooms: vec![],
            timer_room: String::new(),
            timer_minutes: 10,
            timer_volume: 40,
            rename: None,
            rename_system: None,
            save_queue: None,
            manual_ip: String::new(),
            seek_drag: None,
            lyrics_ui: Default::default(),
            local_vol: HashMap::new(),
            rooms_open: Default::default(),
            asked: HashMap::new(),
            out: vec![],
            select: None,
            pick_household: None,
            shot,
            frame: 0,
            test_cards: vec![],
            test_rows: vec![],
            list_filter: String::new(),
            list_sort: 0,
            jump_to: None,
            queue_filter: String::new(),
            list_genre: None,
            list_year: String::new(),
            list_key: String::new(),
            search_sources: Default::default(),
            search_types: Default::default(),
            search_sort: 0,
            artist_tab: 0,
            search_genre: None,
            search_year: String::new(),
            scan_text: String::new(),
            more_filter: String::new(),
            show_hidden_services: false,
            years_asked: Default::default(),
            years_total: 0,
            station_editor: None,
            radio_tag: String::from("TOP"),
            radio_search: String::new(),
            radio_searched: String::new(),
            library_scope: 0,
            subscribed: Default::default(),
            link_dismissed: false,
            speakers_open: open_speakers,
            finder_open: open_finder,
            announced: String::new(),
            press_card: None,
            drag_room: None,
            drop_over: None,
            queue_drag: None,
            scene_editor: None,
            connections_asked: false,
            merged_source: 0,
            current_group: None,
            local_target: false,
            cast_target: false,
            speaker_favs: vec![],
            app_favs: Default::default(),
            notes: vec![],
            along: HashMap::new(),
            shot_saved: Default::default(),
            applied_theme: String::new(),
            update_confirm: None,
            forget_confirm: None,
            layout_confirm: None,
            layout_form: Default::default(),
            backup_sections: Default::default(),
            backup_targets: None,
            sync_systems: None,
            sync_sections: crate::backup::Sections { favorites: true, playlists: true, alarms: true, app: false },
            sync_from: None,
            group_preset: open_new_group
                .then(|| (None, crate::config::SavedGroup { name: "Downstairs".into(), household: "demo-s2".into(), rooms: vec!["D-LIVING".into(), "D-KITCHEN".into()] })),
        }
    }

    fn send(&mut self, cmd: Cmd) {
        self.out.push(cmd);
    }

    fn toast_here(&mut self, text: &str) {
        self.notes.push(text.to_string());
    }

    /// Ask the backend for something at most once every `every`.
    fn ask_once(&mut self, key: &str, every: Duration, cmd: Cmd) {
        let due = self.asked.get(key).is_none_or(|t| t.elapsed() > every);
        if due {
            self.asked.insert(key.to_string(), Instant::now());
            self.out.push(cmd);
        }
    }

    fn browse<'a>(&mut self, s: &'a AppState, id: &str) -> Option<&'a Browse> {
        match s.browse.get(id) {
            Some(b) => Some(b),
            None => {
                self.ask_once(&format!("browse:{id}"), Duration::from_secs(3), Cmd::Browse(id.to_string()));
                None
            }
        }
    }

    /// Note the window's size and position, so the next start opens the same way.
    fn remember_the_window(&mut self, ctx: &egui::Context) {
        if self.shot.is_some() {
            return;
        }
        let saved = ctx.input(|i| {
            let v = i.viewport();
            if v.fullscreen == Some(true) {
                return None;
            }
            let size = v.inner_rect?.size();
            let maximized = v.maximized == Some(true);
            let pos = v.outer_rect.map(|r| r.min);
            Some(crate::window::Saved { width: size.x, height: size.y, x: pos.map(|p| p.x), y: pos.map(|p| p.y), maximized })
        });
        // A maximised window's size isn't what to restore; note only that it's maximised.
        let saved = saved.map(|mut s| {
            if s.maximized {
                if let Some(prev) = crate::window::load() {
                    (s.width, s.height, s.x, s.y) = (prev.width, prev.height, prev.x, prev.y);
                }
            }
            s
        });
        self.window_watcher.observe(saved);
    }

    fn go(&mut self, view: View) {
        self.view = view;
        self.stack.clear();
    }

    fn open(&mut self, item: &Item) {
        self.artist_tab = 0;
        self.stack.push(item.clone());
    }

    /// The volume to draw: the person's own drag wins for a moment over polled values.
    fn shown_volume(&mut self, key: &str, actual: u8) -> f32 {
        match self.local_vol.get(key) {
            Some((v, t)) if t.elapsed() < Duration::from_millis(1500) => *v,
            _ => actual as f32 / 100.0,
        }
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot.clone() else { return };
        self.frame += 1;
        // A jump only lasts for the frame it was asked in.
        self.jump_to = None;
        ctx.request_repaint();
        let at = std::env::var("ROOMTONE_SHOT_FRAME").ok().and_then(|v| v.parse().ok()).unwrap_or(if std::env::var_os("ROOMTONE_LIVE").is_some() { 600 } else { 120 });
        // Test hook: group some rooms early in a screenshot run (comma-separated room ids).
        if self.frame == 30 {
            if let Ok(rooms) = std::env::var("ROOMTONE_TEST_GROUP") {
                self.backend.send(Cmd::GroupRooms(rooms.split(',').map(String::from).collect()));
            }
        }
        // Test hook: name the first system (ROOMTONE_TEST_NAME_SYSTEM=Kitchen), and open the naming window (ROOMTONE_TEST_NAME_DIALOG=1).
        if self.frame == 30 {
            let first = self.backend.lock().households.first().map(|h| h.id.clone());
            if let (Some(id), Ok(name)) = (first.clone(), std::env::var("ROOMTONE_TEST_NAME_SYSTEM")) {
                self.backend.send(Cmd::RenameSystem(id, name));
            }
            if let (Some(id), true) = (first, std::env::var_os("ROOMTONE_TEST_NAME_DIALOG").is_some()) {
                self.rename_system = Some((id, String::new()));
            }
        }
        // Test hook: open the group editor for the selected room.
        if self.frame == 20 && std::env::var_os("ROOMTONE_TEST_ARRANGE").is_some() {
            self.arranging = true;
        }
        if self.frame == 10 {
            // Picture checks: open a list of the library, e.g. ROOMTONE_TEST_OPEN=ALL:TRACKS.
            if let Ok(id) = std::env::var("ROOMTONE_TEST_OPEN") {
                self.view = View::Library;
                let parent_id = if id.starts_with("SQ:") { "SQ:".to_string() } else { String::new() };
                let (class, uri) = match id.strip_prefix("SQ:") {
                    Some(n) => ("object.container.playlistContainer".to_string(), format!("demo-pl:{n}")),
                    None => Default::default(),
                };
                self.open(&Item { id: id.clone(), title: id, is_container: true, parent_id, class, uri, ..Default::default() });
            }
        }
        // Test hook: pick This computer and start a station on it (ROOMTONE_TEST_LOCAL=play); it makes no sound.
        if self.frame == 30 && std::env::var("ROOMTONE_TEST_LOCAL").is_ok_and(|v| v == "play") {
            let station = crate::sources::radio::station_item("Jazz Late Night", "http://stream.example.com/jazz.mp3", "", "Jazz", None, "radio");
            self.backend.lock().selected_group = Some(crate::local_play::GROUP_ID.into());
            self.backend.send(Cmd::PlayItem(crate::local_play::GROUP_ID.into(), station, crate::net::speaker::PlayHow::Now));
        }
        // Test hook: pick a demo Cast device and start a station on it (ROOMTONE_TEST_CAST=play); nothing is sent anywhere.
        if self.frame == 30 && std::env::var("ROOMTONE_TEST_CAST").is_ok_and(|v| v == "play") {
            let station = crate::sources::radio::station_item("Jazz Late Night", "http://stream.example.com/jazz.mp3", "", "Jazz", None, "radio");
            let gid = crate::cast_play::room_id("demo-study-speaker");
            self.backend.lock().selected_group = Some(gid.clone());
            self.backend.send(Cmd::PlayItem(gid, station, crate::net::speaker::PlayHow::Now));
        }
        // Test hook: show the queue, with song N playing (ROOMTONE_TEST_QUEUE=4).
        if self.frame == 10 {
            if let Ok(n) = std::env::var("ROOMTONE_TEST_QUEUE") {
                self.right_tab = 1;
                let gid = self.backend.lock().selected_group.clone();
                if let (Some(gid), Ok(n)) = (gid, n.parse::<usize>()) {
                    self.backend.send(Cmd::PlayQueueIndex(gid, n.saturating_sub(1)));
                }
            }
        }
        // Test hook: check, then install, the demo software update of the S2 system.
        if std::env::var_os("ROOMTONE_TEST_UPDATE").is_some() && self.frame >= 10 {
            let (hid, state) = {
                let st = self.backend.lock();
                let hid = st.households.iter().find(|h| h.system == System::S2).map(|h| h.id.clone());
                let state = hid.as_ref().and_then(|h| st.updates.get(h).cloned());
                (hid, state)
            };
            match (hid, state) {
                (Some(hid), None) if self.frame == 10 => {
                    self.backend.send(Cmd::CheckUpdates(hid));
                }
                (Some(hid), Some(UpdateState::Available(_))) => {
                    self.backend.send(Cmd::InstallUpdate(hid));
                }
                _ => {}
            }
        }
        // Test hook: pretend an alarm is ringing in the selected group.
        if self.frame >= 20 && std::env::var_os("ROOMTONE_TEST_ALARM").is_some() {
            let mut st = self.backend.lock();
            if let Some(gid) = st.selected_group.clone() {
                if self.frame == 20 {
                    if let Some(g) = st.group_mut(&gid) {
                        g.alarm_ringing = true;
                    }
                }
            }
        }
        // Test hook for pictures: open the alarm editor on a new alarm ("new") or the first alarm ("edit").
        if self.alarm_editor.is_none() && matches!(self.frame, 2 | 6) {
            let how = std::env::var("ROOMTONE_TEST_ALARM_EDITOR").unwrap_or_default();
            if (how == "new" && self.frame == 2) || (how == "edit" && self.frame == 6) {
                let st = self.backend.lock();
                let existing = if how == "edit" { st.alarms.as_ref().and_then(|l| l.first().cloned()) } else { None };
                let room = st.selected_group.clone().unwrap_or_default();
                drop(st);
                self.open_alarm(existing.unwrap_or(Alarm {
                    hour: 7,
                    duration_min: 60,
                    recurrence: "DAILY".into(),
                    enabled: true,
                    room_uuid: room,
                    volume: 20,
                    fade_min: std::env::var("ROOMTONE_TEST_FADE").ok().and_then(|v| v.parse().ok()).unwrap_or(0),
                    program_name: n_!("Chime").into(),
                    ..Default::default()
                }));
            }
        }
        // Test hook for pictures: a timer already running in the room being used.
        if self.frame == 4 && std::env::var_os("ROOMTONE_TEST_TIMER").is_some() {
            if let Some(room) = self.backend.lock().selected_group.clone() {
                self.out.push(Cmd::StartTimer(room, 12, 40));
            }
        }
        // Test hook: picture a system with no time zone set (its alarms can't ring).
        if self.frame >= 20 && std::env::var_os("ROOMTONE_TEST_ZONE").is_some() {
            self.backend.lock().alarms_zone_unset = true;
        }
        // Test hook: picture a newer Roomtone being out.
        if self.frame >= 20 && std::env::var_os("ROOMTONE_TEST_NEWER").is_some() {
            self.backend.lock().new_version = crate::version::Outcome::Newer(crate::version::Release {
                version: "99.0.0".into(),
                assets: ["macos-arm64.dmg", "windows-x64-setup.exe", "linux-x64.deb", "linux-x64.rpm", "linux-x64.tar.gz"]
                    .iter()
                    .map(|n| {
                        let name = format!("roomtone-v99.0.0-{n}");
                        crate::version::Asset { url: format!("{}/releases/download/v99.0.0/{name}", crate::help::REPO_URL), name, size: 7_700_000 }
                    })
                    .collect(),
                ..Default::default()
            });
        }
        // Test hook: picture a speaker that was never set up (no household).
        if self.frame >= 20 && std::env::var_os("ROOMTONE_TEST_UNSET").is_some() {
            let mut st = self.backend.lock();
            if let Some(h) = st.households.iter_mut().find(|h| h.system == System::S1) {
                h.id = format!("{}demo", crate::model::UNSET_PREFIX);
            }
        }
        // Test hook: picture a system remembered from another network (no room answers).
        // ROOMTONE_TEST_SILENT=ONE instead makes just one room in the S2 system stop answering (its others do).
        if self.frame >= 20 && std::env::var_os("ROOMTONE_TEST_SILENT").is_some() {
            let one = std::env::var("ROOMTONE_TEST_SILENT").is_ok_and(|v| v == "ONE");
            let mut st = self.backend.lock();
            st.phase = crate::model::Phase::Live;
            for h in st.households.iter_mut() {
                for (i, r) in h.rooms.iter_mut().enumerate() {
                    r.online = Some(if one { !(h.system == System::S2 && i == 1) } else { h.system != System::S1 });
                    if one {
                        r.problem.clear(); // the demo room has no address, so its real error text would show
                    }
                }
            }
        }
        if self.frame == 20 && std::env::var_os("ROOMTONE_TEST_S2").is_some() {
            let hid = self.backend.lock().households.iter().find(|h| h.system == System::S1).map(|h| h.id.clone());
            if let Some(hid) = hid {
                self.backend.send(Cmd::CheckS2(hid));
            }
        }
        if self.frame == 20 && std::env::var_os("ROOMTONE_TEST_SCENE").is_some() {
            // Picture check: two made-up scenes in memory (never saved) and the editor open.
            let mut s = self.backend.lock();
            let hid = s.household().map(|h| h.id.clone()).unwrap_or_default();
            use crate::config::{Scene, SceneRoom};
            let room = |n: &str, v: Option<u8>| SceneRoom { room: n.into(), volume: v, ..Default::default() };
            s.config.scenes = vec![
                Scene {
                    name: "Movie night".into(),
                    household: hid.clone(),
                    rooms: vec![SceneRoom { bass: Some(3), treble: Some(-2), ..room("Living Room", Some(22)) }, SceneRoom { night: Some(true), ..room("Kitchen", Some(18)) }],
                    group: true,
                    play: "Dinner Party".into(),
                    shuffle: false,
                    sleep_minutes: 120,
                    layout: None,
                },
                Scene {
                    name: "Good night".into(),
                    household: hid.clone(),
                    rooms: vec![room("Bedroom", Some(8))],
                    group: true,
                    play: String::new(),
                    shuffle: false,
                    sleep_minutes: 30,
                    layout: None,
                },
            ];
            let how = std::env::var("ROOMTONE_TEST_SCENE").unwrap_or_default();
            if how == "layout" || how == "confirm" {
                // Picture checks of speaker layouts in scenes: "Movie night" wants a stereo pair, and
                // "confirm" shows the window that asks first.
                s.config.scenes[0].layout = Some(crate::config::SceneLayout {
                    pairs: vec![crate::config::ScenePair { left: "D-KITCHEN".into(), right: "D-STUDY".into(), name: "Kitchen".into() }],
                    sets: vec![],
                });
                s.config.scenes[0].rooms[0].sub_level = Some(4);
                s.config.scenes[0].rooms[0].delay = Some(2);
            }
            if how == "edit" || how == "layout" {
                self.scene_editor = Some((Some("Movie night".into()), s.config.scenes[0].clone()));
            }
            if how == "confirm" {
                let scene = s.config.scenes[0].clone();
                if let Some(now) = Some(crate::layout::Layout::default()) {
                    let want = scene.layout.clone().unwrap_or_default();
                    let lines: Vec<String> = crate::layout::plan(&now, &want).unwrap_or_default().iter().map(|st| self.step_line(&s, &st.cmd)).collect();
                    self.layout_confirm = Some((t!("Set up the speakers for “{name}”?", name = scene.name), lines.join("\n"), Cmd::ApplySceneLayout(scene.name.clone())));
                }
            }
        }
        if self.frame == 2 && std::env::var_os("ROOMTONE_TEST_LYRICS").is_some() {
            // Picture check: lyrics switched on in memory only (never saved).
            self.backend.lock().config.show_lyrics = true;
        }
        if self.frame == 20 && std::env::var_os("ROOMTONE_TEST_FINDER").is_some() {
            self.backend.send(Cmd::Diagnose);
        }
        if self.frame == 20 && std::env::var_os("ROOMTONE_TEST_EDITOR").is_some() {
            let s = self.backend.lock();
            if let Some((_, g)) = s.selected_group.as_ref().and_then(|g| s.find_group(g)) {
                self.group_editor = Some((g.id.clone(), g.members.clone()));
            }
        }
        // Test hook for pictures: ROOMTONE_TEST_LAYOUT=pair makes a stereo pair on the demo system and picks the
        // soundbar; =confirm also opens the confirmation window.
        if self.frame == 12 {
            if let Ok(how) = std::env::var("ROOMTONE_TEST_LAYOUT") {
                self.backend.send(Cmd::CreatePair("D-KITCHEN".into(), "D-STUDY".into()));
                self.layout_form.set_bar("D-LIVING");
                if how == "confirm" {
                    self.layout_confirm = Some((
                        t!("Add {left} and {right} as the rear speakers of {bar}?", left = "Bedroom", right = "Patio", bar = "Living Room"),
                        t!("They play the surround sounds of {bar} and stop being rooms of their own. Use two identical speakers.", bar = "Living Room").to_string(),
                        Cmd::LoadLayout,
                    ));
                }
            }
        }
        // Test hook: open the macOS About box and save a picture of it beside the screenshot.
        #[cfg(target_os = "macos")]
        if std::env::var_os("ROOMTONE_TEST_ABOUT").is_some() && (self.frame == 40 || self.frame == 100) {
            crate::macos_about::test_snapshot(self.frame == 40, &path.with_extension("about.png"));
        }
        // Test hook: ask for a reconnect part-way through a live screenshot.
        if self.frame == 200 && std::env::var_os("ROOMTONE_TEST_RECONNECT").is_some() {
            self.backend.send(Cmd::Reconnect);
        }
        if self.frame == at {
            let (done, save_to, repaint) = (self.shot_saved.clone(), path.clone(), ctx.clone());
            let callback = egui::ScreenshotCallback::new(move |img| {
                if let Some(dir) = save_to.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let [w, h] = img.resolution();
                match image::save_buffer(&save_to, img.as_raw(), w as u32, h as u32, image::ExtendedColorType::Rgba8) {
                    Ok(()) => eprintln!("Saved screenshot to {}", save_to.display()),
                    Err(e) => eprintln!("Couldn't save screenshot: {e}"),
                }
                done.store(true, std::sync::atomic::Ordering::SeqCst);
                repaint.request_repaint();
            });
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(callback));
        }
        if self.shot_saved.load(std::sync::atomic::Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.frame > at + 900 {
            eprintln!("Screenshot timed out");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn draw(&mut self, root: &mut egui::Ui, s: &AppState) {
        let ctx = &root.ctx().clone();
        let household = s.household();
        let group = s.selected_group.as_ref().and_then(|g| s.find_group(g));

        egui::Panel::left("sidebar")
            .exact_size(232.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(SIDEBAR()).inner_margin(egui::Margin { left: 16, right: 16, top: 22, bottom: 16 }))
            .show(root, |ui| self.sidebar(ui, s));

        egui::Panel::bottom("nowbar")
            .exact_size(92.0)
            .frame(egui::Frame::new().fill(SIDEBAR()).stroke(Stroke::new(1.0_f32, LINE())).inner_margin(egui::Margin { left: 18, right: 22, top: 12, bottom: 12 }))
            .show(root, |ui| self.now_bar(ui, s, group));

        egui::Panel::right("rooms")
            .exact_size(340.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(BG()).inner_margin(egui::Margin { left: 8, right: 18, top: 22, bottom: 12 }))
            .show(root, |ui| self.right_panel(ui, s));

        // An alarm is ringing somewhere: the way to snooze or stop it is always at hand.
        let ringing = s.households.iter().flat_map(|h| h.groups.iter().map(move |g| (h, g))).find(|(_, g)| g.alarm_ringing);
        if let Some((h, g)) = ringing {
            egui::Panel::top("alarm").frame(egui::Frame::new().fill(ACCENT_SOFT()).inner_margin(egui::Margin { left: 30, right: 22, top: 10, bottom: 10 })).show(root, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(t!("Alarm ringing in {room}", room = h.group_name(g))).color(ACCENT()).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill(ui, None, t!("Stop the alarm"), false).clicked() {
                            self.send(Cmd::Pause(g.id.clone()));
                        }
                        if pill(ui, None, &t!("Snooze {n} min", n = 10), true).clicked() {
                            self.send(Cmd::SnoozeAlarm(g.id.clone(), 10));
                        }
                        if pill(ui, None, &t!("Snooze {n} min", n = 5), false).clicked() {
                            self.send(Cmd::SnoozeAlarm(g.id.clone(), 5));
                        }
                    });
                });
            });
        }

        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG()).inner_margin(egui::Margin { left: 30, right: 22, top: 22, bottom: 0 })).show(root, |ui| {
            if household.is_none() {
                self.searching_page(ui, s);
                return;
            }
            let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt(("page", format!("{:?}", self.view), self.stack.len()));
            // Test hook for screenshots of lower parts of a page.
            if let Some(px) = std::env::var("ROOMTONE_SCROLL").ok().and_then(|v| v.parse::<f32>().ok()) {
                area = area.vertical_scroll_offset(px);
            }
            area.show(ui, |ui| {
                ui.set_max_width(ui.available_width());
                self.page(ui, s);
                ui.add_space(30.0);
            });
        });

        self.modals(ctx, s);
        self.station_modal(ctx);
        self.link_modal(ctx, s);
        self.speakers_modal(ctx, s);
        self.finder_modal(ctx, s);
        self.scene_modal(ctx, s);
        self.group_preset_modal(ctx, s);
        self.update_modal(ctx);
        self.forget_modal(ctx);
        self.layout_modal(ctx);
        self.toasts(ctx, s);
        self.drop_hint(ctx, s);
        self.announce_playing(ctx, s);
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, s: &AppState) {
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            let (dot, text) = match s.phase {
                Phase::Searching => (TEXT_DIM(), t!("Looking for speakers…").to_string()),
                Phase::Live if s.reconnecting => (ACCENT(), t!("Reconnecting…").to_string()),
                Phase::Live => {
                    let n: usize = s.households.iter().map(|h| h.rooms.len()).sum();
                    let answering = s.households.iter().flat_map(|h| h.rooms.iter()).filter(|r| r.online != Some(false)).count();
                    if answering == n {
                        (GOOD(), tn!(n, "Connected · 1 speaker", "Connected · {n} speakers"))
                    } else if answering == 0 {
                        (BAD(), t!("Speakers not responding").to_string())
                    } else {
                        (ACCENT(), t!("{answering} of {n} speakers responding", answering = answering, n = n))
                    }
                }
                Phase::Demo => (ACCENT(), t!("Demo system").to_string()),
                Phase::NothingFound => (BAD(), t!("No speakers found").to_string()),
            };
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
            describe(&resp, egui::Role::Button, t!("Show your speakers and their status"));
            focus_ring(ui, &resp, rect, 8.0);
            if resp.hovered() {
                ui.painter().rect_filled(rect, 8.0, SURFACE());
            }
            ui.painter().circle_filled(pos2(rect.min.x + 10.0, rect.center().y), 4.0, dot);
            paint_text(ui, pos2(rect.min.x + 22.0, rect.center().y - 8.0), &text, 12.0, TEXT_DIM(), rect.width() - 40.0);
            paint_icon(ui.painter(), Rect::from_center_size(pos2(rect.max.x - 12.0, rect.center().y), vec2(12.0, 12.0)), Icon::Up, TEXT_FAINT());
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(t!("Show your speakers and their status")).clicked() {
                self.speakers_open = true;
            }
            // Everything above the status line scrolls, so PLACES stays reachable in a short window.
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                egui::ScrollArea::vertical().id_salt("sidebar_scroll").auto_shrink([false, false]).show(ui, |ui| {
                    // Brand mark: a soft gradient orb and the app's name.
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 15.0, ACCENT());
                        ui.painter().circle_filled(r.center() + vec2(4.0, -4.0), 8.0, Color32::from_rgb(255, 196, 140));
                        ui.painter().circle_stroke(r.center(), 15.0, Stroke::new(1.0_f32, Color32::from_white_alpha(40)));
                        ui.add_space(2.0);
                        ui.label(RichText::new(t!("Roomtone")).size(20.0).strong().color(TEXT()));
                    });
                    ui.add_space(22.0);

                    let mut items: Vec<(View, Icon, &str)> = vec![
                        (View::Home, Icon::Home, t!("Home")),
                        (View::Search, Icon::Search, t!("Search")),
                        (View::Favorites, Icon::Star, t!("Favorites")),
                        (View::Playlists, Icon::Playlist, t!("Playlists")),
                        (View::Library, Icon::Library, t!("Music Library")),
                        (View::Radio, Icon::Radio, t!("Radio")),
                        (View::Inputs, Icon::Input, t!("Line-In & TV")),
                        (View::Scenes, Icon::Sliders, t!("Scenes")),
                        (View::Alarms, Icon::Alarm, t!("Alarms")),
                        (View::Settings, Icon::Gear, t!("Settings")),
                    ];
                    // Alarms and Scenes are pages people may not use; Settings can hide them.
                    items.retain(|(v, _, _)| match v {
                        View::Alarms => s.config.alarms_shown(),
                        View::Scenes => s.config.scenes_shown(),
                        _ => true,
                    });
                    for (view, icon, label) in items {
                        let active = self.view == view || (view == View::Settings && matches!(self.view, View::Room(_)));
                        if nav_item(ui, icon, label, active).clicked() {
                            self.go(view);
                        }
                    }

                    ui.add_space(18.0);
                    ui.label(RichText::new(t!("SYSTEMS")).size(11.0).color(TEXT_FAINT()).strong());
                    ui.add_space(4.0);
                    let labels = s.system_labels();
                    for (i, h) in s.households.iter().enumerate() {
                        let label = labels[i].title.clone();
                        let playing = h.groups.iter().filter(|g| g.now.transport == Transport::Playing).count();
                        // Systems of one kind that share a default title are told apart by their rooms.
                        let rooms = if labels[i].hint.is_empty() { tn!(h.rooms.len(), "1 room", "{n} rooms").to_string() } else { labels[i].hint.clone() };
                        let sub = format!("{}{}", rooms, if playing > 0 { format!(" · {}", tn!(playing, "1 playing", "{n} playing")) } else { String::new() });
                        let item = system_item(ui, &label, &sub, h.system, i == s.active);
                        if item.clicked() {
                            self.pick_household = Some(i);
                            self.stack.clear();
                        }
                        item.context_menu(|ui| {
                            if ui.button(t!("Rename this system…")).clicked() {
                                self.rename_system = Some((h.id.clone(), if labels[i].custom { label.clone() } else { String::new() }));
                                ui.close();
                            }
                        });
                    }

                    // Places to play that are not speaker systems (This computer; more kinds can join the list in
                    // `AppState::places`). They stay here whichever system is shown.
                    let places = s.places();
                    if !places.is_empty() {
                        ui.add_space(14.0);
                        ui.label(RichText::new(t!("PLACES")).size(11.0).color(TEXT_FAINT()).strong());
                        ui.add_space(4.0);
                        for p in &places {
                            let active = s.selected_group.as_deref() == Some(p.group_id.as_str());
                            if place_item(ui, p, active).clicked() {
                                self.select = Some(p.group_id.clone());
                            }
                        }
                    }
                });
            });
        });
    }

    fn right_panel(&mut self, ui: &mut egui::Ui, s: &AppState) {
        let Some(h) = s.household() else {
            ui.label(RichText::new(t!("Rooms")).size(19.0).strong().color(TEXT()));
            ui.add_space(8.0);
            spinner_dots(ui, TEXT_DIM());
            return;
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(if self.right_tab == 0 { t!("Rooms") } else { t!("Queue") }).size(19.0).strong().color(TEXT()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(i) = segmented(ui, &[t!("Rooms"), t!("Queue")], self.right_tab, if crate::i18n::current() == "en" { 150.0 } else { 220.0 }) {
                    self.right_tab = i;
                }
            });
        });
        ui.add_space(10.0);
        if self.right_tab == 0 {
            egui::ScrollArea::vertical().id_salt("rooms_scroll").auto_shrink([false, false]).show(ui, |ui| {
                // The picked place (This computer) has the same card as a room, above the rooms, so its
                // volume, mute and play button are at hand. It is not one of this system's rooms.
                if let Some(place) = s.selected_place() {
                    if let Some((ph, pg)) = s.find_group(&place.group_id) {
                        ui.label(RichText::new(t!("PLACES")).size(11.0).color(TEXT_FAINT()).strong());
                        ui.add_space(4.0);
                        self.room_card(ui, s, ph, pg, true, None);
                        ui.add_space(14.0);
                    }
                }
                let shown = h.ordered_groups(&s.config.room_order);
                let last = shown.len().saturating_sub(1);
                for (i, g) in shown.iter().enumerate() {
                    let selected = s.selected_group.as_deref() == Some(g.id.as_str());
                    let arrange = self.arranging.then_some((i > 0, i < last));
                    self.room_card(ui, s, h, g, selected, arrange);
                    ui.add_space(8.0);
                }
                self.rooms_drag(ui, h, &shown);
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if h.groups.len() > 1
                        && pill(ui, Some(Icon::Sliders), if self.arranging { t!("Done") } else { t!("Arrange") }, self.arranging)
                            .on_hover_text(t!("Change the order of the rooms. The order is remembered on this computer."))
                            .clicked()
                    {
                        self.arranging = !self.arranging;
                    }
                    if h.groups.len() > 1 && pill(ui, Some(Icon::Rooms), t!("Group all"), false).clicked() {
                        if let Some(gid) = s.selected_group.clone() {
                            let all = h.rooms.iter().map(|r| r.uuid.clone()).collect();
                            self.send(Cmd::SetGroupMembers(gid, all));
                        }
                    }
                    let playing: Vec<String> = h.groups.iter().filter(|g| g.now.transport == Transport::Playing).map(|g| g.id.clone()).collect();
                    if !playing.is_empty() && pill(ui, Some(Icon::Pause), t!("Pause all"), false).clicked() {
                        for g in playing {
                            self.send(Cmd::Pause(g));
                        }
                    }
                    if h.groups.iter().any(|g| g.members.len() > 1) && pill(ui, None, t!("Ungroup"), false).clicked() {
                        for g in h.groups.iter().filter(|g| g.members.len() > 1) {
                            self.send(Cmd::SetGroupMembers(g.id.clone(), vec![g.id.clone()]));
                        }
                    }
                });
                ui.add_space(14.0);
                self.saved_groups(ui, s, h);
                ui.add_space(6.0);
                ui.label(RichText::new(t!("{system} speakers can only be grouped with rooms in the same system.", system = h.system.label())).size(11.5).color(TEXT_FAINT()));
            });
        } else {
            self.queue_panel(ui, s);
        }
    }

    /// `arrange` is `Some((can_move_up, can_move_down))` while the person is arranging the rooms.
    fn room_card(&mut self, ui: &mut egui::Ui, s: &AppState, h: &Household, g: &Group, selected: bool, arrange: Option<(bool, bool)>) {
        let frame = egui::Frame::new()
            .fill(if selected { SURFACE_HI() } else { SURFACE() })
            .corner_radius(16.0)
            .stroke(if selected { Stroke::new(1.5_f32, ACCENT().gamma_multiply(0.8)) } else { Stroke::NONE })
            .inner_margin(12.0);
        let mut inner_hot = false;
        let is_cast = crate::cast_play::is_cast(&g.id);
        let is_local = crate::local_play::is_local(&g.id) || is_cast;
        let resp = frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(52.0, 52.0), Sense::hover());
                let seed = if g.now.album.is_empty() { g.now.title.clone() } else { g.now.album.clone() };
                if g.now.is_empty() {
                    ui.painter().rect_filled(r, 10.0, SURFACE_HOVER());
                    paint_icon(ui.painter(), Rect::from_center_size(r.center(), vec2(22.0, 22.0)), Icon::Speaker, TEXT_FAINT());
                } else {
                    paint_art(ui, &mut self.art, r, g.now.art.as_deref(), &seed, 10.0);
                }
                ui.vertical(|ui| {
                    // Room for the play button, or for the two arrows while arranging.
                    let w = ui.available_width() - if arrange.is_some() { 84.0 } else { 44.0 };
                    ui.add_space(3.0);
                    clipped_label(ui, &h.group_name(g), 15.0, TEXT(), w, true);
                    let line = if g.now.is_empty() && is_cast {
                        h.room(&g.coordinator).map(|r| r.model.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| t!("Cast device").to_string())
                    } else if g.now.is_empty() && is_local {
                        t!("This computer's speakers").to_string()
                    } else if g.now.is_empty() {
                        t!("Nothing playing").to_string()
                    } else if g.now.artist.is_empty() {
                        g.now.title.clone()
                    } else {
                        format!("{} · {}", g.now.title, g.now.artist)
                    };
                    clipped_label(ui, &line, 12.5, TEXT_DIM(), w, false);
                    if g.members.len() > 1 {
                        let names: Vec<&str> = g.members.iter().filter_map(|m| h.room(m).map(|r| r.name.as_str())).collect();
                        clipped_label(ui, &names.join(", "), 11.5, TEXT_FAINT(), w, false);
                    }
                    if let Some(other) = self.along.get(&g.id) {
                        clipped_label(ui, &t!("Plays along with {room}", room = other), 11.5, ACCENT(), w, false);
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some((up, down)) = arrange {
                        // Arranging: move the card instead of playing.
                        let color = |on: bool| if on { TEXT() } else { TEXT_FAINT() };
                        let d = icon_button(ui, Icon::Down, 20.0, color(down)).on_hover_text(t!("Move down"));
                        if d.clicked() && down {
                            self.send(Cmd::MoveGroup(g.id.clone(), 1));
                        }
                        let u = icon_button(ui, Icon::Up, 20.0, color(up)).on_hover_text(t!("Move up"));
                        if u.clicked() && up {
                            self.send(Cmd::MoveGroup(g.id.clone(), -1));
                        }
                        inner_hot |= d.hovered() || u.hovered();
                        return;
                    }
                    let playing = g.now.transport == Transport::Playing;
                    let b = round_button(
                        ui,
                        if playing { Icon::Pause } else { Icon::Play },
                        34.0,
                        if selected { ACCENT() } else { SURFACE_HOVER() },
                        if selected { Color32::BLACK } else { TEXT() },
                    );
                    inner_hot |= b.hovered();
                    if b.clicked() {
                        self.send(if playing { Cmd::Pause(g.id.clone()) } else { Cmd::Play(g.id.clone()) });
                    }
                });
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let m = icon_button(ui, if g.muted { Icon::Muted } else { Icon::Speaker }, 16.0, if g.muted { BAD() } else { TEXT_DIM() });
                inner_hot |= m.hovered();
                if m.clicked() {
                    self.send(Cmd::GroupMute(g.id.clone(), !g.muted));
                }
                let key = format!("g:{}", g.id);
                let mut v = self.shown_volume(&key, g.volume);
                let w = ui.available_width() - 76.0;
                let said = t!("{n} of 100", n = (v * 100.0).round() as u32);
                let (sr, changed) = slider(ui, &key, t!("Volume"), &mut v, w, if selected { ACCENT() } else { TEXT_DIM() }, &said);
                inner_hot |= sr.hovered() || sr.dragged();
                if changed {
                    self.local_vol.insert(key.clone(), (v, Instant::now()));
                    self.send(Cmd::GroupVolume(g.id.clone(), (v * 100.0).round() as u8));
                }
                ui.label(RichText::new(format!("{}", (v * 100.0).round() as u8)).size(12.0).color(TEXT_DIM()));
                if !is_local {
                    let gb = icon_button(ui, Icon::Rooms, 16.0, TEXT_DIM()).on_hover_text(t!("Group rooms"));
                    inner_hot |= gb.hovered();
                    if gb.clicked() {
                        self.group_editor = Some((g.id.clone(), g.members.clone()));
                    }
                }
                if g.members.len() > 1 {
                    let open = self.rooms_open.contains(&g.id);
                    let tip = if open { t!("Hide room volumes") } else { t!("Show room volumes") };
                    let cb = icon_button(ui, if open { Icon::Up } else { Icon::Down }, 16.0, TEXT_DIM()).on_hover_text(tip);
                    inner_hot |= cb.hovered();
                    if cb.clicked() && !self.rooms_open.remove(&g.id) {
                        self.rooms_open.insert(g.id.clone());
                    }
                }
            });
            if g.members.len() > 1 && self.rooms_open.contains(&g.id) {
                ui.add_space(4.0);
                for m in &g.members {
                    if let Some(r) = h.room(m) {
                        let key = format!("r:{}", r.uuid);
                        ui.horizontal(|ui| {
                            ui.add_space(22.0);
                            let (a, b) = (r.uuid.clone(), r.uuid.clone());
                            let name = r.name.clone();
                            let (volume, muted) = (r.volume, r.muted);
                            ui.allocate_ui_with_layout(vec2(88.0, 20.0), Layout::left_to_right(Align::Center), |ui| {
                                ui.set_width(88.0);
                                ui.add(egui::Label::new(RichText::new(&name).size(12.5).color(TEXT_DIM())).truncate());
                            });
                            let mm = icon_button(ui, if muted { Icon::Muted } else { Icon::Speaker }, 14.0, if muted { BAD() } else { TEXT_DIM() });
                            inner_hot |= mm.hovered();
                            if mm.clicked() {
                                self.send(Cmd::RoomMute(b, !muted));
                            }
                            let mut v = self.shown_volume(&key, volume);
                            let w = ui.available_width() - 40.0;
                            let said = t!("{n} of 100", n = (v * 100.0).round() as u32);
                            let (sr, changed) = slider(ui, &key, &name, &mut v, w, TEXT_DIM(), &said);
                            inner_hot |= sr.hovered() || sr.dragged();
                            if changed {
                                self.local_vol.insert(key.clone(), (v, Instant::now()));
                                self.send(Cmd::RoomVolume(a, (v * 100.0).round() as u8));
                            }
                            ui.label(RichText::new(format!("{}", (v * 100.0).round() as u8)).size(11.5).color(TEXT_DIM()));
                        });
                    }
                }
            }
        });
        let rect = resp.response.rect;
        // Right-click: move what is playing here to another room (any system).
        if !g.now.is_empty() && !is_local {
            let from = g.id.clone();
            resp.response.context_menu(|ui| {
                ui.label(RichText::new(t!("Move the music to…")).color(TEXT_DIM()).size(12.0));
                for oh in &s.households {
                    for og in oh.groups.iter().filter(|x| x.id != from) {
                        if ui.button(oh.group_name(og)).clicked() {
                            self.out.push(Cmd::MovePlayback(from.clone(), og.id.clone()));
                            ui.close();
                        }
                    }
                }
            });
        }
        // Not clickable itself (the buttons inside must get their clicks), but the keyboard can
        // reach it: Tab to the card, Enter or Space picks the room.
        let card = ui.interact(rect, ui.scope_id().with(("card", &g.id)), Sense::hover() | Sense::focusable_noninteractive());
        let name = h.group_name(g);
        let state = if g.now.is_empty() { t!("Nothing playing").to_string() } else { format!("{} — {}", g.now.title, g.now.artist) };
        let label = format!("{name}. {state}");
        card.widget_info(move || egui::WidgetInfo::selected(egui::Role::Button, true, selected, label.clone()));
        focus_ring(ui, &card, rect, 14.0);
        if card.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) || i.consume_key(egui::Modifiers::NONE, egui::Key::Space)) {
            self.select = Some(g.id.clone());
        }
        if !inner_hot && card.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if ui.input(|i| i.pointer.primary_clicked()) {
                self.select = Some(g.id.clone());
            }
        }
        // A press that then moves becomes a drag (see `rooms_drag`); not while arranging. (Not
        // `card.hovered()`: egui says a card isn't hovered while the button is held down, but the
        // pointer is still over it.)
        if !inner_hot && arrange.is_none() && !is_local && card.contains_pointer() && ui.input(|i| i.pointer.primary_pressed()) {
            self.press_card = ui.input(|i| i.pointer.press_origin()).map(|p| (g.id.clone(), p));
        }
        if std::env::var_os("ROOMTONE_TEST_DRAG").is_some() {
            self.test_cards.retain(|(id, _)| id != &g.id);
            self.test_cards.push((g.id.clone(), rect.center()));
        }
        // Dragging another room over this one: it is where that room would join.
        if !is_local && self.drag_room.as_deref().is_some_and(|d| d != g.id) && ui.input(|i| i.pointer.latest_pos()).is_some_and(|p| rect.contains(p)) {
            self.drop_over = Some(g.id.clone());
            ui.painter().rect_stroke(rect, 16.0, Stroke::new(2.5_f32, ACCENT()), egui::StrokeKind::Inside);
        }
    }

    /// Dragging a room card onto another joins the two (the dragged room's group plays what the
    /// other one plays). Mouse only; the *Group rooms* button does the same from the keyboard.
    fn rooms_drag(&mut self, ui: &mut egui::Ui, h: &Household, shown: &[&Group]) {
        let (down, released, pos) = ui.input(|i| (i.pointer.primary_down(), i.pointer.primary_released(), i.pointer.latest_pos()));
        if self.drag_room.is_none() {
            if let Some((gid, origin)) = self.press_card.clone() {
                let moved = pos.is_some_and(|p| p.distance(origin) > 8.0);
                if !down {
                    self.press_card = None;
                } else if moved && ui.ctx().dragged_id().is_none() && !self.arranging {
                    self.drag_room = Some(gid);
                    self.press_card = None;
                }
            }
            return;
        }
        let Some(dragged) = self.drag_room.clone() else { return };
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        let name = shown.iter().find(|g| g.id == dragged).map(|g| h.group_name(g)).unwrap_or_default();
        if let Some(p) = pos {
            egui::Area::new(egui::Id::unique("room_drag_ghost")).order(egui::Order::Tooltip).fixed_pos(p + vec2(14.0, 10.0)).interactable(false).show(ui.ctx(), |ui| {
                egui::Frame::new().fill(SURFACE_HI()).corner_radius(10.0).inner_margin(8.0).stroke(Stroke::new(1.0_f32, ACCENT())).show(ui, |ui| {
                    ui.label(RichText::new(name.clone()).color(TEXT()));
                });
            });
        }
        if released || !down {
            let target = self.drop_over.take();
            self.drag_room = None;
            if let Some(target) = target {
                if let Some(all) = joined_members(shown, &dragged, &target) {
                    let other = shown.iter().find(|g| g.id == target).map(|g| h.group_name(g)).unwrap_or_default();
                    self.notes.push(t!("Joining {room} to {other}", room = name, other = other));
                    self.send(Cmd::SetGroupMembers(target, all));
                }
            }
        } else {
            // Forget last frame's target; the cards under the pointer say again this frame.
            self.drop_over = None;
        }
    }

    fn queue_panel(&mut self, ui: &mut egui::Ui, s: &AppState) {
        let Some(gid) = s.selected_group.clone() else {
            ui.label(RichText::new(t!("Pick a room to see its queue.")).color(TEXT_DIM()));
            return;
        };
        let Some((h, g)) = s.find_group(&gid) else { return };
        if s.phase == Phase::Live {
            self.ask_once(&format!("queue:{gid}"), Duration::from_secs(12), Cmd::LoadQueue(gid.clone()));
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(h.group_name(g)).color(TEXT_DIM()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, Icon::Trash, 16.0, TEXT_DIM()).on_hover_text(t!("Clear queue")).clicked() {
                    self.send(Cmd::ClearQueue(gid.clone()));
                }
                if icon_button(ui, Icon::Save, 16.0, TEXT_DIM()).on_hover_text(t!("Save as playlist")).clicked() {
                    self.save_queue = Some((gid.clone(), String::from(t!("My playlist"))));
                }
            });
        });
        let Some(queue) = &g.queue else {
            spinner_dots(ui, TEXT_DIM());
            return;
        };
        if queue.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                paint_icon(ui.painter(), Rect::from_center_size(ui.cursor().min + vec2(ui.available_width() / 2.0, 20.0), vec2(36.0, 36.0)), Icon::Queue, TEXT_FAINT());
                ui.add_space(48.0);
                ui.label(RichText::new(t!("The queue is empty")).color(TEXT_DIM()));
                ui.label(RichText::new(t!("Add songs, albums or playlists from your music.")).size(12.0).color(TEXT_FAINT()));
            });
            return;
        }
        let current = if g.now.source == "Queue" { g.now.track_no as usize } else { 0 };
        // Songs that have already played sit above the one playing: one tap clears them all.
        if current > 1 && self.queue_filter.is_empty() {
            let played = current - 1;
            let label = tn!(played, "Remove 1 played song", "Remove {n} played songs");
            if ui.add(egui::Button::new(RichText::new(label).size(12.5).color(TEXT_DIM())).frame(false)).clicked() {
                self.send(Cmd::RemoveRangeFromQueue(gid.clone(), 0, played));
            }
        }
        let matching = queue.iter().filter(|it| lists::queue_matches(it, &self.queue_filter)).count();
        if queue.len() > 8 || !self.queue_filter.is_empty() {
            ui.add(egui::TextEdit::singleline(&mut self.queue_filter).hint_text(t!("Search this queue")).desired_width(f32::INFINITY));
        }
        if matching == queue.len() {
            ui.label(RichText::new(tn!(queue.len(), "1 song", "{n} songs")).size(12.0).color(TEXT_FAINT()));
        } else {
            ui.label(RichText::new(t!("Showing {shown} of {total}", shown = matching, total = queue.len())).size(12.0).color(TEXT_FAINT()));
        }
        egui::ScrollArea::vertical().id_salt("queue_scroll").auto_shrink([false, false]).show(ui, |ui| {
            for (i, it) in queue.iter().enumerate() {
                if !lists::queue_matches(it, &self.queue_filter) {
                    continue;
                }
                let is_current = current == i + 1;
                let w = ui.available_width();
                let (rect, resp) = ui.allocate_exact_size(vec2(w, 50.0), Sense::click_and_drag());
                describe(&resp, egui::Role::Button, &format!("{} — {}", it.title, it.artist));
                focus_ring(ui, &resp, rect, 10.0);
                // Drag a row to move it (not while the list is filtered, which hides rows).
                if resp.drag_started() && self.queue_filter.trim().is_empty() {
                    self.queue_drag = Some((i, i));
                }
                if let Some((from, _)) = self.queue_drag {
                    if ui.input(|inp| inp.pointer.latest_pos()).is_some_and(|p| rect.contains(p)) {
                        self.queue_drag = Some((from, i));
                    }
                }
                if std::env::var("ROOMTONE_TEST_DRAG").is_ok_and(|v| v == "queue") {
                    if self.test_rows.len() <= i {
                        self.test_rows.resize(i + 1, egui::Pos2::ZERO);
                    }
                    self.test_rows[i] = rect.center();
                }
                let dragging_this = self.queue_drag.is_some_and(|(from, _)| from == i);
                if (resp.hovered() || is_current) && !dragging_this {
                    ui.painter().rect_filled(rect, 10.0, if is_current { ACCENT_SOFT() } else { SURFACE() });
                }
                if dragging_this {
                    ui.painter().rect_filled(rect, 10.0, overlay(14));
                }
                if let Some((from, to)) = self.queue_drag {
                    if to == i && from != i {
                        let y = if i < from { rect.min.y } else { rect.max.y };
                        ui.painter().line_segment([pos2(rect.min.x + 6.0, y), pos2(rect.max.x - 6.0, y)], Stroke::new(3.0_f32, ACCENT()));
                    }
                }
                let art_r = Rect::from_min_size(rect.min + vec2(6.0, 7.0), vec2(36.0, 36.0));
                let seed = if it.album.is_empty() { &it.title } else { &it.album };
                paint_art(ui, &mut self.art, art_r, it.art.as_deref(), seed, 7.0);
                let tx = art_r.max.x + 10.0;
                let tw = rect.max.x - tx - if resp.hovered() { 92.0 } else { 46.0 };
                paint_text(ui, pos2(tx, rect.min.y + 8.0), &it.title, 13.5, if is_current { ACCENT() } else { TEXT() }, tw);
                paint_text(ui, pos2(tx, rect.min.y + 27.0), &it.artist, 12.0, TEXT_DIM(), tw);
                if resp.hovered() {
                    let mut x = rect.max.x - 30.0;
                    for (icon, action) in [(Icon::Close, 0), (Icon::Down, 1), (Icon::Up, 2)] {
                        let br = Rect::from_center_size(pos2(x, rect.center().y), vec2(26.0, 26.0));
                        let b = ui.interact(br, ui.scope_id().with(("q", i, action)), Sense::click());
                        describe(
                            &b,
                            egui::Role::Button,
                            match action {
                                0 => t!("Remove from queue"),
                                1 => t!("Move down"),
                                _ => t!("Move up"),
                            },
                        );
                        focus_ring(ui, &b, br, 13.0);
                        if b.hovered() {
                            ui.painter().circle_filled(br.center(), 13.0, SURFACE_HOVER());
                        }
                        paint_icon(ui.painter(), br.shrink(6.0), icon, TEXT_DIM());
                        if b.clicked() {
                            match action {
                                0 => self.send(Cmd::RemoveFromQueue(gid.clone(), i)),
                                1 if i + 1 < queue.len() => self.send(Cmd::MoveInQueue(gid.clone(), i, i + 1)),
                                2 if i > 0 => self.send(Cmd::MoveInQueue(gid.clone(), i, i - 1)),
                                _ => {}
                            }
                        }
                        x -= 28.0;
                    }
                } else if it.duration > 0.0 {
                    ui.painter().text(pos2(rect.max.x - 10.0, rect.center().y), egui::Align2::RIGHT_CENTER, fmt_time(it.duration), egui::FontId::proportional(12.0), TEXT_FAINT());
                }
                if resp.clicked() {
                    self.send(Cmd::PlayQueueIndex(gid.clone(), i));
                }
                resp.context_menu(|ui| {
                    if ui.button(t!("▶  Play this")).clicked() {
                        self.out.push(Cmd::PlayQueueIndex(gid.clone(), i));
                        ui.close();
                    }
                    self.favorite_menu_entry(ui, it);
                    if ui.button(t!("Remove from queue")).clicked() {
                        self.out.push(Cmd::RemoveFromQueue(gid.clone(), i));
                        ui.close();
                    }
                });
            }
            // Let go: move the song to where the line was.
            if let Some((from, to)) = self.queue_drag {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                if !ui.input(|i| i.pointer.primary_down()) {
                    self.queue_drag = None;
                    if from != to && to < queue.len() {
                        self.send(Cmd::MoveInQueue(gid.clone(), from, to));
                    }
                }
            }
        });
    }

    fn now_bar(&mut self, ui: &mut egui::Ui, s: &AppState, group: Option<(&Household, &Group)>) {
        let Some((h, g)) = group else {
            ui.centered_and_justified(|ui| ui.label(RichText::new(t!("Pick a room to start listening")).color(TEXT_DIM())));
            return;
        };
        let full = ui.max_rect();
        let gid = g.id.clone();

        // Left: art and titles.
        let left = Rect::from_min_size(full.min, vec2(full.width() * 0.3, full.height()));
        let art_r = Rect::from_min_size(left.min + vec2(0.0, 2.0), vec2(64.0, 64.0));
        let seed = if g.now.album.is_empty() { g.now.title.clone() } else { g.now.album.clone() };
        if g.now.is_empty() {
            ui.painter().rect_filled(art_r, 10.0, SURFACE_HI());
        } else {
            paint_art(ui, &mut self.art, art_r, g.now.art.as_deref(), &seed, 10.0);
        }
        let art_click = ui.interact(art_r, ui.scope_id().with("np_art"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        describe(&art_click, egui::Role::Button, t!("Open Now Playing"));
        if art_click.clicked() {
            self.go(View::NowPlaying);
        }
        let tx = art_r.max.x + 14.0;
        let tw = left.max.x - tx - 10.0;
        let title = if g.now.is_empty() { t!("Nothing playing") } else { g.now.title.as_str() };
        paint_text(ui, pos2(tx, full.min.y + 6.0), title, 15.0, TEXT(), tw);
        paint_text(ui, pos2(tx, full.min.y + 27.0), &g.now.artist, 13.0, TEXT_DIM(), tw);
        let room_line = format!("{}  ·  {}", h.group_name(g), s.system_label_of(&h.id).map(|l| l.short().to_string()).unwrap_or_default());
        paint_text(ui, pos2(tx, full.min.y + 47.0), &room_line, 11.5, ACCENT(), tw);

        // Centre: transport and progress.
        let cw = (full.width() * 0.4).clamp(320.0, 520.0);
        let center = Rect::from_center_size(full.center(), vec2(cw, full.height()));
        let mut cui = ui.new_child(egui::UiBuilder::new().max_rect(center).layout(Layout::top_down(Align::Center)));
        cui.horizontal(|ui| {
            let total = 5.0 * 36.0 + 44.0;
            ui.add_space(((cw - total) / 2.0).max(0.0));
            let sh = icon_button(ui, Icon::Shuffle, 18.0, if g.shuffle { ACCENT() } else { TEXT_DIM() }).on_hover_text(t!("Shuffle"));
            if sh.clicked() {
                self.send(Cmd::SetPlayMode(gid.clone(), !g.shuffle, g.repeat));
            }
            if icon_button(ui, Icon::Prev, 18.0, TEXT()).clicked() {
                self.send(Cmd::Previous(gid.clone()));
            }
            let playing = g.now.transport == Transport::Playing;
            if round_button(ui, if playing { Icon::Pause } else { Icon::Play }, 40.0, TEXT(), ON_TEXT()).clicked() {
                self.send(if playing { Cmd::Pause(gid.clone()) } else { Cmd::Play(gid.clone()) });
            }
            if icon_button(ui, Icon::Next, 18.0, TEXT()).clicked() {
                self.send(Cmd::Next(gid.clone()));
            }
            let rp = icon_button(ui, if g.repeat == Repeat::One { Icon::RepeatOne } else { Icon::Repeat }, 18.0, if g.repeat != Repeat::Off { ACCENT() } else { TEXT_DIM() })
                .on_hover_text(t!("Repeat"));
            if rp.clicked() {
                self.send(Cmd::SetPlayMode(gid.clone(), g.shuffle, g.repeat.next()));
            }
        });
        cui.horizontal(|ui| {
            let pos = g.now.live_position();
            let dur = g.now.duration;
            let label_w = 40.0;
            ui.add_sized([label_w, 16.0], egui::Label::new(RichText::new(fmt_time(self.seek_drag.map(|v| v * dur).unwrap_or(pos))).size(11.5).color(TEXT_FAINT())));
            let mut v = if dur > 0.0 { self.seek_drag.unwrap_or(pos / dur) } else { 0.0 };
            let w = ui.available_width() - label_w - 10.0;
            if dur > 0.0 {
                let said = t!("{pos} of {total}", pos = fmt_time(v * dur), total = fmt_time(dur));
                let (r, changed) = slider(ui, "seek", t!("Playback position"), &mut v, w, TEXT(), &said);
                if changed {
                    self.seek_drag = Some(v);
                }
                if r.drag_stopped() || (r.clicked() && !r.dragged()) {
                    if let Some(v) = self.seek_drag.take() {
                        self.send(Cmd::Seek(gid.clone(), v * dur));
                    }
                }
            } else {
                let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
                let label = if g.now.is_stream { t!("Live") } else { "" };
                ui.painter().rect_filled(Rect::from_center_size(r.center(), vec2(w, 4.0)), 2.0, overlay(18));
                if !label.is_empty() {
                    chip_at(ui, r.center(), label);
                }
            }
            ui.add_sized([label_w, 16.0], egui::Label::new(RichText::new(if dur > 0.0 { fmt_time(dur) } else { String::new() }).size(11.5).color(TEXT_FAINT())));
        });

        // Right: queue, group, volume, expand.
        let right = Rect::from_min_max(pos2(full.max.x - full.width() * 0.28, full.min.y), full.max);
        let mut rui = ui.new_child(egui::UiBuilder::new().max_rect(right).layout(Layout::right_to_left(Align::Center)));
        if icon_button(&mut rui, Icon::Up, 18.0, TEXT_DIM()).on_hover_text(t!("Now playing")).clicked() {
            self.go(if self.view == View::NowPlaying { View::Home } else { View::NowPlaying });
        }
        let key = format!("g:{gid}");
        let mut v = self.shown_volume(&key, g.volume);
        let sw = (right.width() - 150.0).clamp(80.0, 150.0);
        let said = t!("{n} of 100", n = (v * 100.0).round() as u32);
        let (_, changed) = slider(&mut rui, "bar_vol", t!("Volume"), &mut v, sw, TEXT(), &said);
        if changed {
            self.local_vol.insert(key, (v, Instant::now()));
            self.send(Cmd::GroupVolume(gid.clone(), (v * 100.0).round() as u8));
        }
        if icon_button(&mut rui, if g.muted { Icon::Muted } else { Icon::Speaker }, 18.0, if g.muted { BAD() } else { TEXT_DIM() }).clicked() {
            self.send(Cmd::GroupMute(gid.clone(), !g.muted));
        }
        if icon_button(&mut rui, Icon::Rooms, 18.0, TEXT_DIM()).on_hover_text(t!("Group rooms")).clicked() {
            self.group_editor = Some((gid.clone(), g.members.clone()));
        }
        if icon_button(&mut rui, Icon::Queue, 18.0, if self.right_tab == 1 { ACCENT() } else { TEXT_DIM() }).on_hover_text(t!("Queue")).clicked() {
            self.right_tab = 1 - self.right_tab;
        }
        self.now_star(&mut rui, &g.now, 18.0);
        let _ = s;
    }

    fn searching_page(&mut self, ui: &mut egui::Ui, s: &AppState) {
        ui.add_space(ui.available_height() * 0.3);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(t!("Looking for speakers on your network")).size(22.0).color(TEXT()));
            ui.add_space(8.0);
            ui.label(RichText::new(t!("S1 and S2 systems are both found automatically.")).color(TEXT_DIM()));
            ui.add_space(18.0);
            spinner_dots(ui, ACCENT());
            let _ = s;
        });
    }

    fn modals(&mut self, ctx: &egui::Context, s: &AppState) {
        if let Some((gid, mut members)) = self.group_editor.take() {
            let mut keep = true;
            let modal = egui::Modal::new(egui::Id::unique("group_editor")).frame(modal_frame()).show(ctx, |ui| {
                ui.set_width(380.0);
                let Some((h, _)) = s.find_group(&gid) else {
                    keep = false;
                    return;
                };
                ui.label(RichText::new(t!("Group rooms")).size(20.0).strong().color(TEXT()));
                let lead = h.room(&gid).map(|r| r.name.clone()).unwrap_or_default();
                ui.label(RichText::new(t!("Rooms play together with {lead}.", lead = lead)).color(TEXT_DIM()));
                ui.add_space(10.0);
                for r in &h.rooms {
                    let is_lead = r.uuid == gid;
                    let mut on = members.contains(&r.uuid);
                    ui.horizontal(|ui| {
                        ui.set_height(40.0);
                        paint_icon(ui.painter(), Rect::from_min_size(ui.cursor().min + vec2(0.0, 10.0), vec2(20.0, 20.0)), Icon::Speaker, TEXT_DIM());
                        ui.add_space(30.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&r.name).color(TEXT()));
                            let sub = if is_lead { t!("Playing source").to_string() } else { r.model.clone() };
                            ui.label(RichText::new(sub).size(11.5).color(TEXT_FAINT()));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if is_lead {
                                paint_icon(ui.painter(), Rect::from_min_size(ui.cursor().min + vec2(-26.0, 10.0), vec2(20.0, 20.0)), Icon::Check, ACCENT());
                                ui.add_space(30.0);
                            } else if toggle(ui, &mut on, &r.name).changed() {
                                if on {
                                    members.push(r.uuid.clone());
                                } else {
                                    members.retain(|m| m != &r.uuid);
                                }
                            }
                        });
                    });
                }
                // S1 and S2 can't group; offer to play along instead.
                let others: Vec<&Household> = s.households.iter().filter(|o| o.id != h.id).collect();
                if !others.is_empty() {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(t!("Play along from your other system")).color(TEXT()).strong());
                        chip(ui, t!("Experimental"), TEXT_DIM());
                    });
                    ui.label(
                        RichText::new(t!(
                            "S1 and S2 speakers can't join one group, so these play the same music started at the same moment. They can drift up to a second or two apart."
                        ))
                        .size(11.5)
                        .color(TEXT_FAINT()),
                    );
                    ui.add_space(4.0);
                    for o in others {
                        for og in &o.groups {
                            let mut on = s.links.iter().any(|(l, f)| l == &gid && f == &og.id);
                            let taken = !on && s.linked_with(&og.id).is_some();
                            ui.horizontal(|ui| {
                                ui.set_height(36.0);
                                chip(ui, s.system_label_of(&o.id).as_ref().map_or(o.system.label(), |l| l.short()), system_tint(o.system));
                                ui.add_space(4.0);
                                ui.label(RichText::new(o.group_name(og)).color(if taken { TEXT_FAINT() } else { TEXT() }));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if !taken && toggle(ui, &mut on, &o.group_name(og)).changed() {
                                        self.out.push(if on { Cmd::LinkGroups(gid.clone(), og.id.clone()) } else { Cmd::Unlink(og.id.clone()) });
                                    }
                                });
                            });
                        }
                    }
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if pill(ui, None, t!("Select all"), false).clicked() {
                        members = h.rooms.iter().map(|r| r.uuid.clone()).collect();
                    }
                    if pill(ui, None, t!("Clear"), false).clicked() {
                        members = vec![gid.clone()];
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill(ui, None, t!("Done"), true).clicked() {
                            self.out.push(Cmd::SetGroupMembers(gid.clone(), members.clone()));
                            keep = false;
                        }
                        if members.len() > 1 && pill(ui, Some(Icon::Save), t!("Save as group"), false).on_hover_text(t!("Keep these rooms as a named group")).clicked() {
                            self.out.push(Cmd::SetGroupMembers(gid.clone(), members.clone()));
                            self.group_preset = Some((None, crate::config::SavedGroup { name: String::new(), household: h.id.clone(), rooms: members.clone() }));
                            keep = false;
                        }
                        if pill(ui, None, t!("Cancel"), false).clicked() {
                            keep = false;
                        }
                    });
                });
            });
            if modal.should_close() {
                keep = false;
            }
            if keep {
                self.group_editor = Some((gid, members));
            }
        }

        if let Some(mut alarm) = self.alarm_editor.take() {
            let mut keep = true;
            let modal = egui::Modal::new(egui::Id::unique("alarm_editor")).frame(modal_frame()).show(ctx, |ui| {
                ui.set_width(420.0);
                keep = self.alarm_form(ui, s, &mut alarm);
            });
            if modal.should_close() {
                keep = false;
            }
            if keep {
                self.alarm_editor = Some(alarm);
            }
        }

        if let Some((hid, mut name)) = self.rename_system.take() {
            let mut keep = true;
            let modal = egui::Modal::new(egui::Id::unique("rename_system")).frame(modal_frame()).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(RichText::new(t!("Name this system")).size(20.0).strong().color(TEXT()));
                ui.add_space(6.0);
                ui.label(RichText::new(t!("Only you see this name, on this device. Nothing is changed on the speakers. Leave it empty to go back to S1 or S2.")).color(TEXT_DIM()));
                ui.add_space(8.0);
                let edit = ui.add(egui::TextEdit::singleline(&mut name).char_limit(crate::model::SYSTEM_NAME_MAX).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0)));
                edit.request_focus();
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill(ui, None, t!("Save"), true).clicked() {
                            self.out.push(Cmd::RenameSystem(hid.clone(), name.trim().to_string()));
                            keep = false;
                        }
                        if pill(ui, None, t!("Cancel"), false).clicked() {
                            keep = false;
                        }
                    });
                });
            });
            if modal.should_close() {
                keep = false;
            }
            if keep {
                self.rename_system = Some((hid, name));
            }
        }

        if let Some((uuid, mut name)) = self.rename.take() {
            let mut keep = true;
            let modal = egui::Modal::new(egui::Id::unique("rename")).frame(modal_frame()).show(ctx, |ui| {
                ui.set_width(340.0);
                ui.label(RichText::new(t!("Rename room")).size(20.0).strong().color(TEXT()));
                ui.add_space(8.0);
                ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0)));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill(ui, None, t!("Save"), true).clicked() && !name.trim().is_empty() {
                            self.out.push(Cmd::Rename(uuid.clone(), name.trim().to_string()));
                            keep = false;
                        }
                        if pill(ui, None, t!("Cancel"), false).clicked() {
                            keep = false;
                        }
                    });
                });
            });
            if modal.should_close() {
                keep = false;
            }
            if keep {
                self.rename = Some((uuid, name));
            }
        }

        if let Some((gid, mut name)) = self.save_queue.take() {
            let mut keep = true;
            let modal = egui::Modal::new(egui::Id::unique("save_queue")).frame(modal_frame()).show(ctx, |ui| {
                ui.set_width(340.0);
                ui.label(RichText::new(t!("Save queue as playlist")).size(20.0).strong().color(TEXT()));
                ui.add_space(8.0);
                ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0)));
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if pill(ui, None, t!("Save"), true).clicked() && !name.trim().is_empty() {
                        self.out.push(Cmd::SaveQueue(gid.clone(), name.trim().to_string()));
                        keep = false;
                    }
                    if pill(ui, None, t!("Cancel"), false).clicked() {
                        keep = false;
                    }
                });
            });
            if modal.should_close() {
                keep = false;
            }
            if keep {
                self.save_queue = Some((gid, name));
            }
        }
    }

    /// Signing in to a streaming service: its web page, the code to type there, and progress.
    fn link_modal(&mut self, ctx: &egui::Context, s: &AppState) {
        let Some(link) = s.link.clone() else { return };
        if self.link_dismissed {
            return;
        }
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("link_modal")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(t!("Connect {service}", service = link.name)).size(20.0).strong().color(TEXT()));
            ui.add_space(6.0);
            if !link.url.is_empty() && !link.done {
                ui.label(RichText::new(t!("1. Open the sign-in page and log in to your account.")).color(TEXT()));
                ui.add_space(4.0);
                if pill(ui, Some(Icon::Up), t!("Open sign-in page"), true).clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab(link.url.clone()));
                }
                if !link.code.is_empty() {
                    ui.add_space(10.0);
                    ui.label(RichText::new(t!("2. If the page asks for a code, enter:")).color(TEXT()));
                    ui.label(RichText::new(&link.code).size(28.0).strong().color(ACCENT()));
                }
                ui.add_space(10.0);
                ui.label(RichText::new(&link.url).size(11.0).color(TEXT_FAINT()));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if !link.done && !link.failed {
                    spinner_dots(ui, TEXT_DIM());
                }
                ui.label(RichText::new(&link.status).size(13.0).color(if link.failed {
                    BAD()
                } else if link.done {
                    GOOD()
                } else {
                    TEXT_DIM()
                }));
            });
            ui.add_space(14.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if pill(ui, None, if link.done || link.failed { t!("Close") } else { t!("Cancel") }, link.done).clicked() {
                    close = true;
                }
            });
        });
        if modal.should_close() {
            close = true;
        }
        if close {
            self.link_dismissed = true;
            self.out.push(Cmd::CancelLink);
        }
    }

    /// The named groups for this system: group them with one click, edit or add more.
    fn saved_groups(&mut self, ui: &mut egui::Ui, s: &AppState, h: &Household) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(t!("Groups")).size(16.0).strong().color(TEXT()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if h.rooms.len() > 1 && pill(ui, Some(Icon::Plus), t!("New group"), false).clicked() {
                    self.group_preset = Some((None, crate::config::SavedGroup { name: String::new(), household: h.id.clone(), rooms: vec![] }));
                }
            });
        });
        let mine: Vec<&crate::config::SavedGroup> = s.config.groups.iter().filter(|g| g.household == h.id).collect();
        if mine.is_empty() {
            ui.label(RichText::new(t!("Save sets of rooms you often play together, like “Downstairs” or “Party”.")).size(12.0).color(TEXT_FAINT()));
            return;
        }
        for g in mine {
            let rooms: Vec<String> = g.rooms.iter().filter(|r| h.room(r).is_some()).cloned().collect();
            let names: Vec<&str> = rooms.iter().filter_map(|r| h.room(r).map(|x| x.name.as_str())).collect();
            let mut wanted = rooms.clone();
            wanted.sort();
            let active = h.groups.iter().any(|lg| {
                let mut m = lg.members.clone();
                m.sort();
                m == wanted
            });
            egui::Frame::new()
                .fill(if active { SURFACE_HI() } else { SURFACE() })
                .corner_radius(14.0)
                .stroke(if active { Stroke::new(1.0_f32, GOOD().gamma_multiply(0.6)) } else { Stroke::NONE })
                .inner_margin(egui::Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                        paint_icon(ui.painter(), r, Icon::Rooms, if active { GOOD() } else { TEXT_DIM() });
                        ui.vertical(|ui| {
                            let w = ui.available_width() - 120.0;
                            clipped_label(ui, &g.name, 14.5, TEXT(), w, true);
                            clipped_label(ui, &names.join(", "), 11.5, TEXT_FAINT(), w, false);
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(ui, Icon::Sliders, 14.0, TEXT_DIM()).on_hover_text(t!("Edit group")).clicked() {
                                self.group_preset = Some((Some(g.name.clone()), g.clone()));
                            }
                            if active {
                                chip(ui, t!("Grouped"), GOOD());
                            } else if rooms.len() > 1 && pill(ui, None, t!("Group"), true).on_hover_text(t!("Group these rooms now")).clicked() {
                                self.send(Cmd::GroupRooms(rooms.clone()));
                            }
                        });
                    });
                });
            ui.add_space(6.0);
        }
    }

    /// Create or edit a named group: its name and rooms.
    fn group_preset_modal(&mut self, ctx: &egui::Context, s: &AppState) {
        let Some((old, mut g)) = self.group_preset.take() else { return };
        let Some(h) = s.households.iter().find(|h| h.id == g.household).or(s.household()) else { return };
        let mut keep = true;
        let modal = egui::Modal::new(egui::Id::unique("group_preset")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new(if old.is_some() { t!("Edit group") } else { t!("New group") }).size(20.0).strong().color(TEXT()));
            ui.label(RichText::new(t!("Pick the rooms that play together, and give them a name.")).size(12.5).color(TEXT_DIM()));
            ui.add_space(10.0);
            ui.add(egui::TextEdit::singleline(&mut g.name).hint_text(t!("e.g. Downstairs")).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0)));
            ui.add_space(8.0);
            for r in &h.rooms {
                let mut on = g.rooms.contains(&r.uuid);
                ui.horizontal(|ui| {
                    ui.set_height(34.0);
                    let (ir, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                    paint_icon(ui.painter(), ir, Icon::Speaker, TEXT_DIM());
                    ui.label(RichText::new(&r.name).color(TEXT()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if toggle(ui, &mut on, &r.name).changed() {
                            if on {
                                g.rooms.push(r.uuid.clone());
                            } else {
                                g.rooms.retain(|x| x != &r.uuid);
                            }
                        }
                    });
                });
            }
            ui.add_space(12.0);
            let name_taken = s.config.groups.iter().any(|x| x.name.eq_ignore_ascii_case(g.name.trim()) && Some(&x.name) != old.as_ref());
            let valid = !g.name.trim().is_empty() && g.rooms.len() > 1 && !name_taken;
            if name_taken {
                ui.label(RichText::new(t!("There's already a group with that name.")).size(12.0).color(BAD()));
            } else if g.rooms.len() < 2 {
                ui.label(RichText::new(t!("Choose at least two rooms.")).size(12.0).color(TEXT_FAINT()));
            }
            ui.horizontal(|ui| {
                if let Some(name) = &old {
                    if pill(ui, Some(Icon::Trash), t!("Delete"), false).clicked() {
                        self.out.push(Cmd::DeleteGroup(name.clone()));
                        keep = false;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let save = ui.add_enabled_ui(valid, |ui| pill(ui, None, t!("Save"), true)).inner;
                    if save.clicked() && valid {
                        g.name = g.name.trim().to_string();
                        g.household = h.id.clone();
                        self.out.push(Cmd::SaveGroup(old.clone(), g.clone()));
                        keep = false;
                    }
                    let save_group = ui.add_enabled_ui(valid, |ui| pill(ui, Some(Icon::Rooms), t!("Save & group now"), false)).inner;
                    if save_group.clicked() && valid {
                        g.name = g.name.trim().to_string();
                        g.household = h.id.clone();
                        self.out.push(Cmd::SaveGroup(old.clone(), g.clone()));
                        self.out.push(Cmd::GroupRooms(g.rooms.clone()));
                        keep = false;
                    }
                    if pill(ui, None, t!("Cancel"), false).clicked() {
                        keep = false;
                    }
                });
            });
        });
        if modal.should_close() {
            keep = false;
        }
        if keep {
            self.group_preset = Some((old, g));
        }
    }

    /// Every speaker with whether it's answering, plus ways to reconnect.
    fn speakers_modal(&mut self, ctx: &egui::Context, s: &AppState) {
        if !self.speakers_open {
            self.connections_asked = false;
            return;
        }
        if !self.connections_asked {
            // Ask each speaker how it's connected, once each time this window is opened.
            self.connections_asked = true;
            self.out.push(Cmd::CheckConnections);
        }
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("speakers_modal")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new(t!("Your speakers")).size(20.0).strong().color(TEXT()));
            let summary = match s.phase {
                Phase::Demo => t!("These are made-up demo rooms; no speakers answered on this network.").to_string(),
                Phase::Searching => t!("Looking for speakers on your network…").to_string(),
                _ if s.reconnecting => t!("Reconnecting to your speakers…").to_string(),
                _ => t!("Speakers are checked every few seconds while the app is open.").to_string(),
            };
            ui.label(RichText::new(summary).size(12.5).color(TEXT_DIM()));
            ui.add_space(10.0);
            let health = crate::status::health(s);
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for (hi, h) in s.households.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(s.system_title(&h.id)).size(15.0).strong().color(TEXT()));
                        chip(ui, &tn!(h.rooms.len(), "1 room", "{n} rooms"), system_tint(h.system));
                    });
                    if s.phase != Phase::Demo {
                        for note in health.get(hi).map(|x| x.notes.as_slice()).unwrap_or_default() {
                            ui.add(egui::Label::new(RichText::new(note).size(12.0).color(BAD())).wrap());
                            ui.add_space(4.0);
                        }
                    }
                    for (ri, r) in h.rooms.iter().enumerate() {
                        let (color, state) = match (s.phase, r.online) {
                            (Phase::Demo, _) => (ACCENT(), t!("Demo").to_string()),
                            (_, Some(true)) => (
                                GOOD(),
                                match r.last_seen {
                                    Some(t) if t.elapsed().as_secs() < 5 => t!("Responding").to_string(),
                                    Some(t) => t!("Responding · last reply {n} s ago", n = t.elapsed().as_secs()),
                                    None => t!("Responding").to_string(),
                                },
                            ),
                            (_, Some(false)) => (BAD(), t!("Not responding").to_string()),
                            (_, None) => (TEXT_FAINT(), t!("Not checked yet").to_string()),
                        };
                        card_frame().show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (d, _) = ui.allocate_exact_size(vec2(12.0, 36.0), Sense::hover());
                                ui.painter().circle_filled(d.center(), 5.0, color);
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(&r.name).size(14.5).color(TEXT()));
                                    let mut info = vec![];
                                    if !r.model.is_empty() {
                                        info.push(r.model.clone());
                                    }
                                    if !r.version.is_empty() {
                                        info.push(t!("version {version}", version = r.version));
                                    }
                                    if !r.ip.is_empty() {
                                        info.push(r.ip.clone());
                                    }
                                    ui.label(RichText::new(info.join(" · ")).size(12.0).color(TEXT_DIM()));
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(&state).size(12.0).color(color));
                                        match s.connections.get(&r.uuid) {
                                            Some(crate::status::Connection::Wired) => {
                                                chip(ui, t!("Wired"), TEXT_DIM()).on_hover_text(t!("How this speaker reaches your network, from its own network counters"));
                                            }
                                            Some(crate::status::Connection::Wireless) => {
                                                chip(ui, t!("Wireless"), TEXT_DIM()).on_hover_text(t!("How this speaker reaches your network, from its own network counters"));
                                            }
                                            _ => {}
                                        }
                                    });
                                    if r.online == Some(false) && !r.problem.is_empty() {
                                        ui.add(egui::Label::new(RichText::new(&r.problem).size(11.0).color(TEXT_FAINT())).wrap());
                                    }
                                    if s.phase != Phase::Demo {
                                        for tip in health.get(hi).and_then(|x| x.rooms.get(ri)).map(|x| x.tips.as_slice()).unwrap_or_default() {
                                            ui.add(egui::Label::new(RichText::new(tip).size(11.5).color(TEXT_DIM())).wrap());
                                        }
                                    }
                                });
                            });
                        });
                        ui.add_space(6.0);
                    }
                    ui.add_space(6.0);
                }
                if s.households.is_empty() {
                    ui.label(RichText::new(t!("No speakers yet.")).color(TEXT_DIM()));
                }
            });
            if let Some(addr) = crate::sources::local::base_url() {
                ui.add_space(4.0);
                ui.label(RichText::new(t!("This computer plays your folders to the speakers from {address}", address = addr)).size(11.0).color(TEXT_FAINT()));
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if s.phase == Phase::Live && pill(ui, Some(Icon::Refresh), if s.reconnecting { t!("Reconnecting…") } else { t!("Reconnect") }, true).clicked() && !s.reconnecting
                {
                    self.out.push(Cmd::Reconnect);
                }
                if pill(ui, Some(Icon::Search), t!("Search network again"), false).clicked() {
                    self.out.push(Cmd::Discover);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if pill(ui, None, t!("Close"), false).clicked() {
                        close = true;
                    }
                });
            });
            // On its own line: with longer languages the buttons don't all fit in one row.
            ui.add_space(6.0);
            if pill(ui, None, t!("Can't find your speakers?"), false).clicked() {
                self.finder_open = true;
                close = true;
            }
        });
        if modal.should_close() || close {
            self.speakers_open = false;
        }
    }

    /// A guided look at why speakers might not be found, with a report that can be pasted into
    /// a bug report (no names or addresses in it).
    fn finder_modal(&mut self, ctx: &egui::Context, s: &AppState) {
        use crate::diagnose::Advice;
        if !self.finder_open {
            return;
        }
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("finder_modal")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(500.0);
            ui.label(RichText::new(t!("Can't find your speakers?")).size(20.0).strong().color(TEXT()));
            ui.label(RichText::new(t!("This checks the usual reasons. It only looks; nothing on your speakers is changed.")).size(12.5).color(TEXT_DIM()));
            ui.add_space(10.0);
            egui::ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
                match &s.diagnosis {
                    None => {
                        if pill(ui, Some(Icon::Search), t!("Run the check"), true).clicked() {
                            self.out.push(Cmd::Diagnose);
                        }
                    }
                    Some(DiagState::Running) => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new());
                            ui.label(RichText::new(t!("Checking…")).color(TEXT_DIM()));
                        });
                    }
                    Some(DiagState::Done(d)) => {
                        let answered = if d.search_answers == 0 { t!("No speaker answered the search").to_string() } else { tn!(d.search_answers, "1 speaker answered the search", "{n} speakers answered the search") };
                        ui.label(RichText::new(answered).color(if d.search_answers == 0 { BAD() } else { GOOD() }));
                        ui.add_space(4.0);
                        for p in &d.probes {
                            ui.horizontal(|ui| {
                                let name = [p.model.as_str(), p.version.as_str()].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(" · ");
                                ui.label(RichText::new(if name.is_empty() { t!("A speaker").to_string() } else { name }).color(TEXT()));
                                if p.reachable {
                                    chip(ui, t!("Answers"), GOOD());
                                } else {
                                    chip(ui, t!("Doesn't answer"), BAD());
                                }
                                if p.same_network == Some(false) {
                                    chip(ui, t!("Different network"), BAD());
                                }
                            });
                        }
                        ui.add_space(6.0);
                        for a in crate::diagnose::advice(d) {
                            let (color, text) = match a {
                                Advice::NoNetwork => (BAD(), t!("This computer doesn't seem to be on a home network. Connect to the same Wi-Fi or cable network as your speakers.")),
                                Advice::NothingAnswered => (
                                    BAD(),
                                    t!("Nothing answered. Check that the speakers are plugged in and on the same Wi-Fi or cable network as this computer (not a guest network), and that no VPN is running."),
                                ),
                                Advice::SearchBlocked => (
                                    BAD(),
                                    t!("Your speakers answer when asked directly, but the search for them didn't get through. Some routers and Wi-Fi extenders block it. Adding a speaker by its address below works around that."),
                                ),
                                Advice::DifferentNetwork => (
                                    BAD(),
                                    t!("A speaker is on a different network from this computer (for example a guest network or another router). Put both on the same network."),
                                ),
                                Advice::SomeSilent => (BAD(), t!("Some speakers that were known don't answer. They may be off, restarting or out of Wi-Fi range.")),
                                Advice::AllGood => (GOOD(), t!("Everything that was tried answers. If a room is still missing, try Search network again, or add it by its address.")),
                            };
                            ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
                            ui.add_space(4.0);
                        }
                    }
                }
                ui.add_space(8.0);
                ui.label(RichText::new(t!("Things to check")).color(TEXT()).strong());
                let os_tip = if cfg!(target_os = "macos") {
                    t!("macOS: open System Settings › Privacy & Security › Local Network and switch Roomtone on.")
                } else if cfg!(target_os = "windows") {
                    t!("Windows: when asked, allow Roomtone on private networks (Windows Defender Firewall › Allow an app).")
                } else {
                    t!("Linux: allow Roomtone through the firewall (UDP 1900 for the search, TCP 1400 to the speakers).")
                };
                for tip in [t!("Speakers and this computer on the same Wi-Fi or cable network, not a guest network."), t!("Turn off any VPN while using Roomtone."), os_tip] {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("•").color(ACCENT()));
                        ui.label(RichText::new(tip).size(12.5).color(TEXT_DIM()));
                    });
                }
                ui.add_space(8.0);
                ui.label(RichText::new(t!("Add a speaker by address")).color(TEXT()).strong());
                ui.label(RichText::new(t!("If your network blocks discovery, type a speaker's IP address (find it in your router).")).size(12.0).color(TEXT_DIM()));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.manual_ip).hint_text("192.168.1.20").desired_width(200.0).margin(vec2(10.0, 7.0)));
                    if pill(ui, Some(Icon::Plus), t!("Add"), false).clicked() {
                        let ip = self.manual_ip.trim().to_string();
                        if ip.parse::<std::net::Ipv4Addr>().is_ok() {
                            self.out.push(Cmd::AddManual(ip));
                            self.manual_ip.clear();
                        }
                    }
                });
                ui.add_space(8.0);
                self.scan_section(ui, s);
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let running = matches!(s.diagnosis, Some(DiagState::Running));
                if matches!(s.diagnosis, Some(DiagState::Done(_))) && pill(ui, Some(Icon::Refresh), t!("Check again"), false).clicked() && !running {
                    self.out.push(Cmd::Diagnose);
                }
                if let Some(DiagState::Done(d)) = &s.diagnosis {
                    if pill(ui, None, t!("Copy report"), false)
                        .on_hover_text(t!("A short summary with no room names or addresses, to paste into a bug report"))
                        .clicked()
                    {
                        ui.ctx().copy_text(crate::diagnose::report(d, crate::help::platform(), &roomtone_core::version::full()));
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if pill(ui, None, t!("Close"), false).clicked() {
                        close = true;
                    }
                    if pill(ui, None, t!("Report a problem"), false).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(format!("{}/issues/new/choose", crate::help::REPO_URL)));
                    }
                });
            });
        });
        if modal.should_close() || close {
            self.finder_open = false;
        }
    }

    fn station_modal(&mut self, ctx: &egui::Context) {
        let Some(mut st) = self.station_editor.take() else { return };
        let mut keep = true;
        let modal = egui::Modal::new(egui::Id::unique("station_editor")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(t!("Add a station or stream")).size(20.0).strong().color(TEXT()));
            ui.label(RichText::new(t!("Paste the stream's web address. Playlist links (.pls, .m3u) are followed automatically.")).size(12.5).color(TEXT_DIM()));
            ui.add_space(10.0);
            egui::Grid::new("station_grid").num_columns(2).spacing([14.0, 10.0]).show(ui, |ui| {
                ui.label(RichText::new(t!("Name")).color(TEXT_DIM()));
                ui.add(egui::TextEdit::singleline(&mut st.name).hint_text(t!("My favourite station")).desired_width(280.0).margin(vec2(10.0, 7.0)));
                ui.end_row();
                ui.label(RichText::new(t!("Address")).color(TEXT_DIM()));
                ui.add(egui::TextEdit::singleline(&mut st.url).hint_text(t!("http://stream.example.com/live.mp3")).desired_width(280.0).margin(vec2(10.0, 7.0)));
                ui.end_row();
                ui.label(RichText::new(t!("Genre")).color(TEXT_DIM()));
                ui.add(egui::TextEdit::singleline(&mut st.genre).hint_text(t!("Optional, e.g. Jazz")).desired_width(280.0).margin(vec2(10.0, 7.0)));
                ui.end_row();
            });
            ui.add_space(14.0);
            let valid = st.url.trim().starts_with("http://") || st.url.trim().starts_with("https://");
            ui.horizontal(|ui| {
                if !valid && !st.url.trim().is_empty() {
                    ui.label(RichText::new(t!("The address should start with http:// or https://")).size(12.0).color(BAD()));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if pill(ui, None, t!("Save"), true).clicked() && valid {
                        self.out.push(Cmd::AddStation(st.clone()));
                        keep = false;
                    }
                    if pill(ui, None, t!("Cancel"), false).clicked() {
                        keep = false;
                    }
                });
            });
        });
        if modal.should_close() {
            keep = false;
        }
        if keep {
            self.station_editor = Some(st);
        }
    }

    /// "Forget this system?" before a system that isn't answering is taken off the list.
    fn forget_modal(&mut self, ctx: &egui::Context) {
        let Some((hid, system)) = self.forget_confirm.clone() else { return };
        let mut keep = true;
        let modal = egui::Modal::new(egui::Id::unique("forget_confirm")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(t!("Forget this {system} system?", system = system.label())).size(20.0).strong().color(TEXT()));
            ui.add_space(6.0);
            ui.label(RichText::new(t!("It's taken off this list. If it's on this network, searching for speakers adds it back.")).color(TEXT_DIM()));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if pill(ui, None, t!("Forget"), true).clicked() {
                        self.out.push(Cmd::ForgetSystem(hid.clone()));
                        keep = false;
                    }
                    if pill(ui, None, t!("Cancel"), false).clicked() {
                        keep = false;
                    }
                });
            });
        });
        if modal.should_close() || !keep {
            self.forget_confirm = None;
        }
    }

    /// "Update all speakers?" before anything is installed.
    fn update_modal(&mut self, ctx: &egui::Context) {
        let Some((hid, system, version, behind)) = self.update_confirm.clone() else { return };
        let mut keep = true;
        let modal = egui::Modal::new(egui::Id::unique("update_confirm")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(t!("Update your {system} system?", system = system.label())).size(20.0).strong().color(TEXT()));
            ui.add_space(6.0);
            let text = if behind.is_empty() {
                t!(
                    "Every speaker in this system downloads version {version} and restarts. Music stops for a few minutes. Keep the speakers plugged in until they're back.",
                    version = version
                )
            } else {
                t!(
                    "These speakers download version {version} and restart: {rooms}. The others already have it and aren't touched. Music stops for a few minutes. Keep the speakers plugged in until they're back.",
                    version = version,
                    rooms = behind.join(", ")
                )
            };
            ui.label(RichText::new(text).color(TEXT_DIM()));
            if system == System::S1 {
                ui.add_space(4.0);
                ui.label(RichText::new(t!("This is an S1 update, so your speakers stay on S1.")).size(12.5).color(TEXT_FAINT()));
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if pill(ui, None, t!("Update now"), true).clicked() {
                        self.out.push(Cmd::InstallUpdate(hid.clone()));
                        keep = false;
                    }
                    if pill(ui, None, t!("Cancel"), false).clicked() {
                        keep = false;
                    }
                });
            });
        });
        if modal.should_close() || !keep {
            self.update_confirm = None;
        }
    }

    /// A one-pixel, invisible note that screen readers read out when the selected room's song
    /// changes (a "live region"): "Now playing: title by artist in room".
    /// While files are held over the window: say what dropping them will do.
    fn drop_hint(&mut self, ctx: &egui::Context, s: &AppState) {
        // ROOMTONE_TEST_DROPHINT=1 shows it for picture checks.
        if ctx.input(|i| i.raw.hovered_files.is_empty()) && std::env::var("ROOMTONE_TEST_DROPHINT").is_err() {
            return;
        }
        let text = match s.selected_group.as_ref().and_then(|g| s.find_group(g)) {
            Some((h, g)) => t!("Drop songs to play them in {room}", room = h.group_name(g)),
            None => t!("Pick a room first, then drop the songs on the window").to_string(),
        };
        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::unique("drop_hint")).order(egui::Order::Foreground).fixed_pos(screen.min).interactable(false).show(ctx, |ui| {
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(150));
            let inner = screen.shrink(24.0);
            ui.painter().rect_stroke(inner, 18.0, Stroke::new(3.0_f32, ACCENT()), egui::StrokeKind::Inside);
            // The words sit on a dark plate, so they read over any picture.
            let galley = ui.painter().layout_no_wrap(text, egui::FontId::proportional(24.0), Color32::WHITE);
            let at = Rect::from_center_size(screen.center(), galley.size());
            ui.painter().rect_filled(at.expand2(vec2(22.0, 14.0)), 16.0, Color32::from_black_alpha(190));
            ui.painter().galley(at.min, galley, Color32::WHITE);
        });
    }

    fn announce_playing(&mut self, ctx: &egui::Context, s: &AppState) {
        let text = match s.selected_group.as_ref().and_then(|g| s.find_group(g)) {
            Some((h, g)) if !g.now.is_empty() && g.now.transport == Transport::Playing => {
                if g.now.artist.is_empty() {
                    t!("Now playing: {title} in {room}", title = g.now.title, room = h.group_name(g))
                } else {
                    t!("Now playing: {title} by {artist} in {room}", title = g.now.title, artist = g.now.artist, room = h.group_name(g))
                }
            }
            _ => String::new(),
        };
        // Only a change of song says something new; pausing or the position ticking doesn't.
        if text != self.announced && !text.is_empty() {
            self.announced = text;
        }
        let shown = self.announced.clone();
        egui::Area::new(egui::Id::unique("announce_playing")).fixed_pos(pos2(0.0, 0.0)).order(egui::Order::Background).show(ctx, |ui| {
            announce(ui, &shown, false);
        });
    }

    fn toasts(&mut self, ctx: &egui::Context, s: &AppState) {
        if s.toasts.is_empty() {
            return;
        }
        egui::Area::new(egui::Id::unique("toasts")).anchor(egui::Align2::RIGHT_BOTTOM, vec2(-360.0, -108.0)).order(egui::Order::Foreground).interactable(false).show(ctx, |ui| {
            for t in &s.toasts {
                egui::Frame::new()
                    .fill(SURFACE_HI())
                    .corner_radius(12.0)
                    .stroke(Stroke::new(1.0_f32, if t.error { BAD().gamma_multiply(0.6) } else { LINE() }))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .shadow(egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(110) })
                    .show(ui, |ui| {
                        ui.set_max_width(340.0);
                        let label = ui.label(RichText::new(&t.text).size(13.0).color(TEXT()));
                        // Read out when it appears: errors at once, the rest when the reader is free.
                        let live = if t.error { egui::accesskit::Live::Assertive } else { egui::accesskit::Live::Polite };
                        ui.ctx().accesskit_node_builder(label.id, |n| n.set_live(live));
                    });
                ui.add_space(6.0);
            }
        });
    }

    /// Play now / next / later menu shared by tiles and rows.
    /// Ask where to save a playlist and in which file type, then export it.
    pub(super) fn export_playlist(&mut self, item: &Item) {
        let name: String = item.title.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
        let file = rfd::FileDialog::new()
            .set_title(t!("Export playlist…"))
            .set_file_name(format!("{}.m3u8", name.trim()))
            .add_filter("M3U playlist (.m3u8)", &["m3u8", "m3u"])
            .add_filter("PLS playlist (.pls)", &["pls"])
            .add_filter("XSPF playlist (.xspf)", &["xspf"])
            .add_filter("CSV spreadsheet (.csv)", &["csv"])
            .add_filter("Roomtone backup (.json)", &["json"])
            .save_file();
        if let Some(path) = file {
            self.out.push(Cmd::ExportPlaylist(item.clone(), crate::backup::playlist_export_path(path)));
        }
    }

    fn item_menu(&mut self, ui: &mut egui::Ui, item: &Item, gid: Option<&str>) {
        let Some(gid) = gid else {
            ui.label(t!("Pick a room first"));
            return;
        };
        let stream = item.is_stream();
        if ui.button(t!("▶  Play now")).clicked() {
            self.out.push(Cmd::PlayItem(gid.to_string(), item.clone(), PlayHow::Now));
            ui.close();
        }
        if !stream {
            if ui.button(t!("Play next")).clicked() {
                self.out.push(Cmd::PlayItem(gid.to_string(), item.clone(), PlayHow::Next));
                ui.close();
            }
            if ui.button(t!("Add to end of queue")).clicked() {
                self.out.push(Cmd::PlayItem(gid.to_string(), item.clone(), PlayHow::End));
                ui.close();
            }
            if ui.button(t!("Replace queue")).clicked() {
                self.out.push(Cmd::PlayItem(gid.to_string(), item.clone(), PlayHow::Replace));
                ui.close();
            }
        }
        if item.browsable() && ui.button(t!("Open")).clicked() {
            self.open(item);
            ui.close();
        }
        self.source_menu(ui, item);
    }

    /// Extra actions that depend on where an item came from.
    /// The saved favorite matching this item, if any (on the speakers or kept in the app).
    pub(super) fn favorite_of(&self, item: &Item) -> Option<String> {
        if item.is_favorite() || self.app_favs.contains(&item.id) && !item.id.is_empty() {
            return Some(item.id.clone());
        }
        if item.uri.is_empty() {
            return None;
        }
        self.speaker_favs.iter().find(|(u, _)| *u == item.uri).map(|(_, id)| id.clone())
    }

    /// Add or remove, whichever applies.
    pub(super) fn toggle_favorite(&mut self, item: &Item) {
        match self.favorite_of(item) {
            Some(id) => self.out.push(Cmd::RemoveFavorite(id, item.title.clone())),
            None if item.can_be_favorite() => self.out.push(Cmd::AddFavorite(self.current_group.clone(), item.clone())),
            None => {}
        }
    }

    /// The Favorites line of a menu.
    pub(super) fn favorite_menu_entry(&mut self, ui: &mut egui::Ui, item: &Item) {
        if self.favorite_of(item).is_some() {
            if ui.button(t!("★  Remove from Favorites")).clicked() {
                self.toggle_favorite(item);
                ui.close();
            }
        } else if item.can_be_favorite() && ui.button(t!("☆  Add to Favorites")).clicked() {
            self.toggle_favorite(item);
            ui.close();
        }
    }

    /// A star button for whatever is playing (hidden when it can't be a favorite).
    pub(super) fn now_star(&mut self, ui: &mut egui::Ui, now: &NowPlaying, size: f32) {
        let Some(item) = now.as_item() else { return };
        let saved = self.favorite_of(&item).is_some();
        let r =
            icon_button(ui, Icon::Star, size, if saved { ACCENT() } else { TEXT_DIM() }).on_hover_text(if saved { t!("Remove from Favorites") } else { t!("Add to Favorites") });
        if r.clicked() {
            self.toggle_favorite(&item);
        }
    }

    fn source_menu(&mut self, ui: &mut egui::Ui, item: &Item) {
        self.favorite_menu_entry(ui, item);
        if item.is_stream() && item.source != "mystations" && item.album.starts_with("http") && ui.button(t!("Save to My stations")).clicked() {
            self.out.push(Cmd::AddStation(crate::config::Station { name: item.title.clone(), url: item.album.clone(), genre: item.genre.clone() }));
            ui.close();
        }
        if item.source == "mystations" {
            if ui.button(t!("Edit station")).clicked() {
                self.station_editor = Some(crate::config::Station { name: item.title.clone(), url: item.album.clone(), genre: item.genre.clone() });
                ui.close();
            }
            if ui.button(t!("Remove from My stations")).clicked() {
                self.out.push(Cmd::RemoveStation(item.album.clone()));
                ui.close();
            }
        }
        if crate::sources::progress::is_episode(item) {
            let played = crate::sources::progress::status(&item.uri) == crate::sources::progress::Status::Played;
            let label = if played { t!("Mark as not played") } else { t!("Mark as played") };
            if ui.button(label).clicked() {
                self.out.push(Cmd::MarkEpisode(item.clone(), !played));
                ui.close();
            }
        }
        if is_saved_playlist(item)
            && ui
                .button(t!("Export playlist…"))
                .on_hover_text(t!("Choose the file type when you pick the name: M3U, PLS or XSPF playlist, CSV spreadsheet or Roomtone backup (.json)"))
                .clicked()
        {
            self.export_playlist(item);
            ui.close();
        }
        if let Some(p) = crate::sources::podcasts::podcast_of(item) {
            let subscribed = self.subscribed.contains(&p.feed);
            if !subscribed && ui.button(t!("Subscribe")).clicked() {
                self.out.push(Cmd::Subscribe(p));
                ui.close();
            } else if subscribed && ui.button(t!("Unsubscribe")).clicked() {
                self.out.push(Cmd::Unsubscribe(p.feed));
                ui.close();
            }
        }
    }
}

/// The rooms of group `target` plus those of group `dragged`, or nothing if either isn't shown.
fn joined_members(shown: &[&Group], dragged: &str, target: &str) -> Option<Vec<String>> {
    let members = |id: &str| shown.iter().find(|g| g.id == id).map(|g| g.members.clone());
    let mut all = members(target)?;
    for m in members(dragged)? {
        if !all.contains(&m) {
            all.push(m);
        }
    }
    Some(all)
}

impl eframe::App for App {
    /// Picture checks only: ROOMTONE_TEST_DRAG makes the mouse drag the second room card onto the first,
    /// as a person would, and says on stderr what happened (so the drag can be tried without a hand).
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        let Ok(mode) = std::env::var("ROOMTONE_TEST_DRAG") else { return };
        if let Some(path) = mode.strip_prefix("files:") {
            // A song file dropped on the window, as the file manager would do it.
            #[derive(Debug)]
            struct Dropped(std::path::PathBuf);
            impl egui::DroppedFile for Dropped {
                fn path(&self) -> &std::path::Path {
                    &self.0
                }
                fn bytes(&self) -> Result<Vec<u8>, String> {
                    std::fs::read(&self.0).map_err(|e| e.to_string())
                }
            }
            if self.frame == 40 {
                raw.dropped_files.push(std::sync::Arc::new(Dropped(std::path::PathBuf::from(path))));
            }
            if self.frame == 90 {
                let s = self.backend.lock();
                let titles: Vec<String> = s
                    .selected_group
                    .as_ref()
                    .and_then(|g| s.find_group(g))
                    .and_then(|(_, g)| g.queue.as_ref().map(|q| q.iter().take(3).map(|i| i.title.clone()).collect()))
                    .unwrap_or_default();
                eprintln!("DRAG-TEST frame 90: queue starts {titles:?}");
            }
            return;
        }
        let queue = mode == "queue";
        if (queue && self.test_rows.len() < 3) || (!queue && self.test_cards.len() < 2) {
            return;
        }
        let (from, to) = if queue { (self.test_rows[0], self.test_rows[2]) } else { (self.test_cards[1].1, self.test_cards[0].1) };
        let at = |f: u64| from + (to - from) * ((f.saturating_sub(44)) as f32 / 10.0).clamp(0.0, 1.0);
        let button = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        match self.frame {
            40 => raw.events.push(egui::Event::PointerMoved(from)),
            42 => raw.events.push(button(from, true)),
            44..=54 => raw.events.push(egui::Event::PointerMoved(at(self.frame))),
            56 => raw.events.push(button(to, false)),
            _ => {}
        }
        if queue && matches!(self.frame, 46 | 70) {
            let s = self.backend.lock();
            let titles: Vec<String> = s
                .selected_group
                .as_ref()
                .and_then(|g| s.find_group(g))
                .and_then(|(_, g)| g.queue.as_ref().map(|q| q.iter().take(4).map(|i| i.title.clone()).collect()))
                .unwrap_or_default();
            eprintln!("DRAG-TEST frame {}: queue_drag={:?} first four={titles:?}", self.frame, self.queue_drag);
        } else if matches!(self.frame, 46 | 70) {
            let s = self.backend.lock();
            let together = s
                .households
                .iter()
                .flat_map(|h| h.groups.iter())
                .any(|g| g.members.len() >= 2 && g.members.contains(&self.test_cards[0].0) && g.members.contains(&self.test_cards[1].0));
            eprintln!("DRAG-TEST frame {}: dragging={:?} joined={together}", self.frame, self.drag_room);
        }
    }

    fn ui(&mut self, root: &mut egui::Ui, frame: &mut eframe::Frame) {
        #[cfg(not(target_os = "windows"))]
        let _ = &frame;
        let ctx = &root.ctx().clone();
        // Appearance: the person's setting, or a one-off --theme; Automatic follows the computer.
        let wanted = std::env::var("ROOMTONE_THEME").ok().unwrap_or_else(|| self.backend.lock().config.theme.clone());
        if wanted != self.applied_theme {
            theme::set_appearance(ctx, &wanted);
            self.applied_theme = wanted;
        }
        // High contrast: the person's setting, or a one-off ROOMTONE_CONTRAST=1 for picture checks.
        let contrast = std::env::var("ROOMTONE_CONTRAST").map(|v| v == "1").unwrap_or_else(|_| self.backend.lock().config.high_contrast);
        theme::set_contrast(ctx, contrast);
        theme::sync(ctx);
        self.handle_screenshot(ctx);
        #[cfg(target_os = "macos")]
        {
            crate::macos_about::install();
            // The menu bar icon (not in picture-taking runs). With it on, closing the window can
            // leave Roomtone running there: hide the app rather than let it close.
            let (on, keep) = {
                let s = self.backend.lock();
                (s.config.menu_bar && self.shot.is_none(), s.config.menu_bar_keep)
            };
            crate::macos_menubar::install(&self.backend, on);
            if on && keep && ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                crate::macos_menubar::hide_app();
            }
        }
        #[cfg(target_os = "windows")]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = frame.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    crate::windows_tray::set_window(w.hwnd.get());
                }
            }
            // The notification-area icon (not in picture-taking runs). With it on, closing the
            // window can leave Roomtone running there: hide the window rather than let it close.
            let (on, keep) = {
                let s = self.backend.lock();
                (s.config.menu_bar && self.shot.is_none(), s.config.menu_bar_keep)
            };
            crate::windows_tray::install(&self.backend, on);
            crate::windows_tray::set_context(ctx);
            // The small player beside the icon, while it is open.
            let open = crate::windows_tray::popup_open();
            if open {
                if !self.popup_was_open {
                    self.popup.reset();
                }
                if !popup::show(ctx, &self.backend, &mut self.art, &mut self.popup, crate::windows_tray::popup_at(), &crate::windows_tray::open_app) {
                    crate::windows_tray::close_popup();
                }
            }
            self.popup_was_open = open;
            if on && keep && !crate::windows_tray::quitting() && ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                crate::windows_tray::hide_window();
            }
        }
        // A picture check: open the small player beside the window, as on Windows (ROOMTONE_TEST_POPUP=1).
        if self.shot.is_none() && std::env::var_os("ROOMTONE_TEST_POPUP").is_some() {
            popup::show(ctx, &self.backend, &mut self.art, &mut self.popup, pos2(60.0, 80.0), &|| {});
        }
        self.remember_the_window(ctx);
        let backend = self.backend.clone();
        {
            let s = backend.lock();
            // Space plays or pauses, unless a text box is being typed in or a button has the keyboard focus (then Space presses that button).
            if !ctx.egui_wants_keyboard_input() && ctx.memory(|m| m.focused().is_none()) && ctx.input(|i| i.key_pressed(egui::Key::Space)) {
                if let Some((_, g)) = s.selected_group.as_ref().and_then(|g| s.find_group(g)) {
                    let cmd = if g.now.transport == Transport::Playing { Cmd::Pause(g.id.clone()) } else { Cmd::Play(g.id.clone()) };
                    self.out.push(cmd);
                }
            }
            // Songs (or folders) dropped on the window play in the room being used.
            let dropped: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
            if !dropped.is_empty() {
                match s.selected_group.clone() {
                    Some(g) => self.out.push(Cmd::PlayFiles(g, dropped)),
                    None => self.notes.push(t!("Pick a room first, then drop the songs on the window").to_string()),
                }
            }
            // Ctrl (Cmd on a Mac) with the arrow keys: right and left for next and previous song,
            // up and down for the volume. Not while typing in a text box.
            if !ctx.egui_wants_keyboard_input() {
                use egui::{Key, Modifiers};
                let (next, prev, up, down) = ctx.input_mut(|i| {
                    (
                        i.consume_key(Modifiers::COMMAND, Key::ArrowRight),
                        i.consume_key(Modifiers::COMMAND, Key::ArrowLeft),
                        i.consume_key(Modifiers::COMMAND, Key::ArrowUp),
                        i.consume_key(Modifiers::COMMAND, Key::ArrowDown),
                    )
                });
                // Ctrl (Cmd on a Mac) with 1 to 9 picks that room card, so a keyboard or screen-reader
                // user needn't Tab through the whole panel. It says which room it picked.
                let number = ctx.input_mut(|i| {
                    [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9].iter().position(|k| i.consume_key(Modifiers::COMMAND, *k))
                });
                if let (Some(n), Some(h)) = (number, s.households.get(s.active)) {
                    if let Some(g) = h.ordered_groups(&s.config.room_order).get(n) {
                        self.select = Some(g.id.clone());
                        self.notes.push(t!("Controlling {room}", room = h.group_name(g)));
                    }
                }
                if let Some((_, g)) = s.selected_group.as_ref().and_then(|g| s.find_group(g)) {
                    if next {
                        self.out.push(Cmd::Next(g.id.clone()));
                    }
                    if prev {
                        self.out.push(Cmd::Previous(g.id.clone()));
                    }
                    if up || down {
                        let step = s.config.volume_step.clamp(1, 10) as i32;
                        let v = (g.volume as i32 + if up { step } else { -step }).clamp(0, 100) as u8;
                        self.out.push(Cmd::GroupVolume(g.id.clone(), v));
                    }
                }
            }
            self.subscribed = s.config.podcasts.iter().map(|p| p.feed.clone()).collect();
            self.current_group = s.selected_group.clone();
            self.local_target = s.local_target();
            self.cast_target = s.cast_target();
            self.speaker_favs = match s.browse.get("FV:2") {
                Some(Browse::Ready(v)) => v.iter().filter(|f| !f.uri.is_empty()).map(|f| (f.uri.clone(), f.id.clone())).collect(),
                _ => vec![],
            };
            self.app_favs = s.config.favorites.iter().map(|f| f.id.clone()).collect();
            self.along = s
                .households
                .iter()
                .flat_map(|h| h.groups.iter())
                .filter_map(|g| {
                    let other = s.linked_with(&g.id)?;
                    let (oh, og) = s.find_group(other)?;
                    Some((g.id.clone(), format!("{} · {}", s.system_label_of(&oh.id).map(|l| l.short().to_string()).unwrap_or_default(), oh.group_name(og))))
                })
                .collect();
            self.draw(root, &s);
        }
        for cmd in std::mem::take(&mut self.out) {
            backend.send(cmd);
        }
        for note in std::mem::take(&mut self.notes) {
            backend.lock().toast(note, false);
        }
        if let Some(g) = self.select.take() {
            backend.lock().selected_group = Some(g);
        }
        if let Some(h) = self.pick_household.take() {
            let mut s = backend.lock();
            if s.active != h {
                s.active = h;
                s.selected_group = None;
                s.ensure_selection();
                if s.phase == Phase::Live {
                    s.browse.clear();
                    s.alarms = None;
                    self.asked.clear();
                }
            }
        }
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}

pub(super) fn modal_frame() -> egui::Frame {
    egui::Frame::new().fill(SURFACE()).corner_radius(18.0).inner_margin(22.0).stroke(Stroke::new(1.0_f32, LINE()))
}

fn nav_item(ui: &mut egui::Ui, icon: Icon, label: &str, active: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    let name = label.to_string();
    resp.widget_info(move || egui::WidgetInfo::selected(egui::Role::Button, true, active, name.clone()));
    focus_ring(ui, &resp, rect, 10.0);
    if active {
        ui.painter().rect_filled(rect, 10.0, SURFACE_HI());
        ui.painter().rect_filled(Rect::from_min_size(rect.min + vec2(0.0, 10.0), vec2(3.0, 18.0)), 2.0, ACCENT());
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 10.0, SURFACE());
    }
    let color = if active { TEXT() } else { TEXT_DIM() };
    paint_icon(ui.painter(), Rect::from_min_size(rect.min + vec2(14.0, 10.0), vec2(18.0, 18.0)), icon, if active { ACCENT() } else { color });
    ui.painter().text(pos2(rect.min.x + 44.0, rect.center().y), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(14.5), color);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A sidebar entry for a place to play (not a speaker system): a badge, its name, and what it is doing.
fn place_item(ui: &mut egui::Ui, place: &Place, active: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
    let name = format!("{}. {}", place.name, place.line);
    resp.widget_info(move || egui::WidgetInfo::selected(egui::Role::Button, true, active, name.clone()));
    focus_ring(ui, &resp, rect, 10.0);
    if active {
        ui.painter().rect_filled(rect, 10.0, SURFACE_HI());
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 10.0, SURFACE());
    }
    let badge = Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(28.0, 28.0));
    ui.painter().rect_filled(badge, 8.0, ACCENT().gamma_multiply(if active { 0.9 } else { 0.25 }));
    let icon = match place.kind {
        PlaceKind::Computer => Icon::Speaker,
        PlaceKind::Cast => Icon::Cast,
    };
    paint_icon(ui.painter(), Rect::from_center_size(badge.center(), vec2(16.0, 16.0)), icon, if active { Color32::BLACK } else { ACCENT() });
    let w = rect.width() - 48.0 - 22.0;
    paint_text(ui, pos2(rect.min.x + 48.0, rect.min.y + 8.0), &place.name, 14.0, if active { TEXT() } else { TEXT_DIM() }, w);
    paint_text(ui, pos2(rect.min.x + 48.0, rect.min.y + 26.0), &place.line, 11.5, TEXT_FAINT(), w);
    if place.playing {
        ui.painter().circle_filled(pos2(rect.max.x - 12.0, rect.center().y), 3.5, GOOD());
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn system_item(ui: &mut egui::Ui, label: &str, sub: &str, system: System, active: bool) -> egui::Response {
    let tint = system_tint(system);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
    let name = format!("{label} {sub}");
    resp.widget_info(move || egui::WidgetInfo::selected(egui::Role::Button, true, active, name.clone()));
    focus_ring(ui, &resp, rect, 10.0);
    if active {
        ui.painter().rect_filled(rect, 10.0, SURFACE_HI());
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 10.0, SURFACE());
    }
    let badge = Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(28.0, 28.0));
    ui.painter().rect_filled(badge, 8.0, tint.gamma_multiply(if active { 0.9 } else { 0.25 }));
    // From the system itself, not the translated name (French says "Système S1", not "S1 system").
    let short = system.label();
    ui.painter().text(badge.center(), egui::Align2::CENTER_CENTER, short, egui::FontId::proportional(11.5), if active { Color32::BLACK } else { tint });
    ui.painter().text(pos2(rect.min.x + 48.0, rect.min.y + 16.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), if active { TEXT() } else { TEXT_DIM() });
    ui.painter().text(pos2(rect.min.x + 48.0, rect.min.y + 33.0), egui::Align2::LEFT_CENTER, sub, egui::FontId::proportional(11.5), TEXT_FAINT());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Paint one line of text at `pos`, cut with an ellipsis at `width`.
pub fn paint_text(ui: &egui::Ui, pos: egui::Pos2, text: &str, size: f32, color: Color32, width: f32) {
    if text.is_empty() || width <= 4.0 {
        return;
    }
    let mut job = egui::text::LayoutJob::single_section(text.to_string(), egui::TextFormat { font_id: egui::FontId::proportional(size), color, ..Default::default() });
    job.wrap = egui::text::TextWrapping { max_width: width, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(pos, galley, color);
}

fn chip_at(ui: &egui::Ui, center: egui::Pos2, text: &str) {
    let galley = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(10.5), Color32::BLACK);
    let r = Rect::from_center_size(center, galley.size() + vec2(12.0, 4.0));
    ui.painter().rect_filled(r, 8.0, ACCENT());
    ui.painter().galley(r.min + vec2(6.0, 2.0), galley, Color32::BLACK);
}

#[cfg(test)]
mod drag_tests {
    use super::*;

    fn group(id: &str, members: &[&str]) -> Group {
        Group { id: id.into(), coordinator: members[0].into(), members: members.iter().map(|m| m.to_string()).collect(), ..Default::default() }
    }

    #[test]
    fn dropping_a_room_on_another_joins_its_rooms_to_the_other_group() {
        let (a, b, c) = (group("a", &["A"]), group("b", &["B1", "B2"]), group("c", &["C"]));
        let shown = [&a, &b, &c];
        assert_eq!(joined_members(&shown, "a", "b"), Some(vec!["B1".into(), "B2".into(), "A".into()]), "the target's rooms first, so it keeps leading");
        assert_eq!(joined_members(&shown, "b", "c"), Some(vec!["C".into(), "B1".into(), "B2".into()]), "a whole group moves together");
        assert_eq!(joined_members(&shown, "b", "b"), Some(vec!["B1".into(), "B2".into()]), "nothing is added twice");
        assert_eq!(joined_members(&shown, "a", "gone"), None);
        assert_eq!(joined_members(&shown, "gone", "a"), None);
    }
}
