//! Background work: discovery, polling and carrying out what the person asks for,
//! so the window never waits on the network.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use crate::demo;
use crate::model::*;
use crate::net::discovery;
use crate::net::events::{self, Kind};
use crate::net::speaker::{self, PlayHow};

#[derive(Clone, Debug)]
pub enum Cmd {
    Discover,
    /// Start with the speakers from last time, then keep looking in the background.
    QuickStart,
    AddManual(String),
    /// Try every address of a network range ("192.168.20.0/24") for speakers the search can't reach.
    ScanRange(String),
    UseDemo,
    Play(String),
    Pause(String),
    Next(String),
    Previous(String),
    Seek(String, f32),
    SetPlayMode(String, bool, Repeat),
    SetCrossfade(String, bool),
    GroupVolume(String, u8),
    GroupMute(String, bool),
    RoomVolume(String, u8),
    RoomMute(String, bool),
    Browse(String),
    Search(String),
    PlayItem(String, Item, PlayHow),
    LoadQueue(String),
    PlayQueueIndex(String, usize),
    /// Silence the ringing alarm in this group and have it ring again after this many minutes.
    SnoozeAlarm(String, u32),
    /// A one-off timer in a room: (room, minutes, volume). Made as a one-time chime alarm.
    StartTimer(String, u32, u8),
    /// Cancel a timer made by `StartTimer` (its alarm's id).
    CancelTimer(String),
    RemoveFromQueue(String, usize),
    /// Take this many songs out of the queue in one go, starting at this place (from 0).
    RemoveRangeFromQueue(String, usize, usize),
    MoveInQueue(String, usize, usize),
    ClearQueue(String),
    SaveQueue(String, String),
    /// Save to Favorites; the room decides how https addresses are played (S1 speakers need help).
    AddFavorite(Option<String>, Item),
    RemoveFavorite(String, String),
    SetGroupMembers(String, Vec<String>),
    /// Group exactly these rooms, whichever is playing leading (rooms outside are left alone).
    GroupRooms(Vec<String>),
    /// Save (or replace, by the old name) a named group; delete one by name.
    SaveGroup(Option<String>, crate::config::SavedGroup),
    DeleteGroup(String),
    /// Save (or replace, by the old name) a scene; delete one by name; do one.
    SaveScene(Option<String>, crate::config::Scene),
    DeleteScene(String),
    ApplyScene(String),
    /// The same, and also make the scene's speaker layout (the window sends this after the person confirmed it).
    ApplySceneLayout(String),
    LineIn(String, String),
    Tv(String, String),
    SleepTimer(String, Option<u32>),
    LoadRoomSettings(String),
    SetBass(String, i32),
    SetBalance(String, i32),
    SetTreble(String, i32),
    SetLoudness(String, bool),
    SetNight(String, bool),
    SetSpeech(String, bool),
    SetStatusLight(String, bool),
    /// A home-theatre setting of a room (see `SoundKind`); on/off ones carry 0 or 1.
    SetSound(String, crate::model::SoundKind, i32),
    /// Blink a speaker's status light so it can be found.
    Identify(String),
    /// Read how the speakers are bonded (stereo pairs, home-theatre sets).
    LoadLayout,
    /// Make a stereo pair of two identical rooms: (left, right).
    CreatePair(String, String),
    /// Split the stereo pair whose left speaker is this room.
    SplitPair(String),
    /// Bond rooms to a soundbar: (the bar, the rooms and what each is).
    AddSatellites(String, Vec<(String, crate::layout::Role)>),
    /// Take rooms off a soundbar: (the bar, the rooms).
    RemoveSatellites(String, Vec<String>),
    Rename(String, String),
    LoadAlarms,
    SaveAlarm(Alarm),
    DeleteAlarm(String),
    PlayItems(String, Vec<Item>, PlayHow, String),
    /// Songs (or folders of songs) dropped on the window, to play in this group.
    PlayFiles(String, Vec<std::path::PathBuf>),
    AddFolder(String),
    RemoveFolder(String),
    Rescan,
    AddStation(crate::config::Station),
    RemoveStation(String),
    Subscribe(crate::config::Podcast),
    Unsubscribe(String),
    SetService(String, bool),
    /// Hide a streaming service (by number) from the lists, or show it again.
    HideService(u32, bool),
    ConnectService(u32),
    Reconnect,
    CancelLink,
    DisconnectService(u32),
    SetAccountNumber(u32, u32),
    /// Play the same thing on a group in another system (S1 with S2), following the first.
    LinkGroups(String, String),
    /// Stop a group following (or being followed by) a group in another system.
    Unlink(String),
    /// Move an item in Favorites ("FV:2") or Playlists ("SQ:") from one place to another in the list as shown; the order is kept on this device.
    MoveItem(String, usize, usize),
    /// Choose what happens to shuffle when an album ("album") or playlist ("playlist") is started: "shuffle", "order" or "" (leave as it is).
    SetStartMode(String, String),
    /// Give a system (by household id) a name of the person's own, or "" to go back to "S1 system" / "S2 system". Kept on this device.
    RenameSystem(String, String),
    /// Move what a group is playing to another group (any system): it starts there, and stops here.
    MovePlayback(String, String),
    /// Ask the speakers of a system (by household id) whether newer software is available.
    CheckUpdates(String),
    /// Install the offered update on every speaker of a system (asked for after a confirmation).
    InstallUpdate(String),
    /// Try a connected streaming service without playing anything.
    CheckService(u32),
    /// Switch the appearance: "auto", "light" or "dark".
    SetTheme(String),
    SetContrast(bool),
    /// Show Roomtone in the menu bar (Mac), and whether closing the window keeps it running there.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    SetMenuBar(bool, bool),
    /// Switch speaker events (instant updates instead of polling) on or off.
    SetEvents(bool),
    /// Ask each speaker of a system whether it could move to S2 (read-only).
    CheckS2(String),
    /// Look for reasons the speakers can't be found (read-only).
    Diagnose,
    /// Ask every room how it is connected (cable or wireless); read-only.
    CheckConnections,
    /// Switch lyrics (experimental) on or off.
    SetLyrics(bool),
    /// Share the music folders with the phone apps (and advertise this computer to them).
    SetShareMusic(bool),
    /// Switch the year look-up (experimental) on or off.
    SetLookUpYears(bool),
    /// Look up the years of these albums (artist, album) from Apple, slowly, in the background.
    LookUpYears(Vec<(String, String)>),
    /// Switch the stream look-up (bitrate and rate from the stream's own headers) on or off.
    SetProbeStreams(bool),
    /// Switch playing on this computer (experimental) on or off.
    SetLocalPlay(bool),
    /// Switch playing on Google Cast devices (experimental) on or off.
    SetCastPlay(bool),
    /// Show music that can't play on This computer or a Cast device as well (see `show_everything`).
    SetShowEverything(bool),
    /// Ask a stream's address what it says about its sound.
    ProbeStream(String),
    SetVolumeStep(u8),
    /// Show or hide a page or feature (alarms, scenes, the update-install buttons).
    SetFeature(crate::config::Feature, bool),
    /// Forget a system that isn't answering (by household id).
    ForgetSystem(String),
    /// Look up lyrics for a song: artist, title, album, length in seconds.
    LoadLyrics(String, String, String, f32),
    /// Switch the once-a-day look for a newer Roomtone on or off.
    SetVersionCheck(bool),
    /// Look for a newer Roomtone now.
    CheckVersionNow,
    /// Download the installer for this computer from the newer release and check it.
    DownloadUpdate,
    /// Switch listening history on or off (what's already kept stays until cleared).
    SetHistory(bool),
    /// Forget everything in the listening history.
    ClearHistory,
    /// Mark a podcast episode as played or not played.
    MarkEpisode(Item, bool),
    /// Move a room card up (-1) or down (1) in the Rooms panel; the order is remembered.
    MoveGroup(String, i32),
    /// Save a backup file (favorites, playlists, alarms, Roomtone's own lists and settings).
    SaveBackup(std::path::PathBuf, crate::backup::Sections),
    /// Read a backup file and show what's in it, ready to restore.
    ReadBackup(std::path::PathBuf),
    /// Add what's in a backup file to this system and to Roomtone's settings.
    #[cfg_attr(not(test), allow(dead_code))] // the window uses `RestoreBackupTo`; tests use this
    RestoreBackup(std::path::PathBuf, crate::backup::Sections),
    /// The same, onto the chosen systems (by household id), one after another.
    RestoreBackupTo(std::path::PathBuf, crate::backup::Sections, Vec<String>),
    /// Work out what keeping these systems in step would add (nothing is written): the systems
    /// (household ids), which lists, and `Some(source)` to copy one way from that system.
    PreviewSync(Vec<String>, crate::backup::Sections, Option<String>),
    /// Do it: add what's missing to each system, after the person has seen the preview.
    ApplySync(Vec<String>, crate::backup::Sections, Option<String>),
    /// Forget a preview or result.
    DismissSync,
    /// Save one playlist (with its songs) to its own file; it restores like any backup.
    ExportPlaylist(Item, std::path::PathBuf),
    /// Close the backup panel.
    DismissBackup,
    /// Switch the app's language ("auto" follows the computer).
    SetLanguage(String),
    /// Change the assistant link (MCP) settings.
    SetMcp(crate::config::McpConfig),
    SetFrame(crate::config::FrameConfig),
    SetVolumeLimits(crate::config::VolumeLimits),
}

impl Cmd {
    /// Repeated commands of the same kind and target collapse into the latest one (volume drags).
    fn coalesce_key(&self) -> Option<String> {
        match self {
            Cmd::GroupVolume(g, _) => Some(format!("gv{g}")),
            Cmd::RoomVolume(r, _) => Some(format!("rv{r}")),
            Cmd::Seek(g, _) => Some(format!("sk{g}")),
            Cmd::SetBass(r, _) => Some(format!("ba{r}")),
            Cmd::SetBalance(r, _) => Some(format!("bl{r}")),
            Cmd::SetTreble(r, _) => Some(format!("tr{r}")),
            _ => None,
        }
    }
}

/// Tells whoever is showing the state (a window, a phone screen) that it changed and should be
/// drawn again. The backend knows nothing about how: the caller supplies a function.
#[derive(Clone, Default)]
pub struct Waker(Option<Arc<dyn Fn() + Send + Sync>>);

impl Waker {
    /// Call `f` (from any thread) whenever the shared state has changed.
    pub fn new(f: impl Fn() + Send + Sync + 'static) -> Waker {
        Waker(Some(Arc::new(f)))
    }
    /// For running without anything to wake (headless, tests).
    pub fn none() -> Waker {
        Waker(None)
    }
    pub fn request_repaint(&self) {
        if let Some(f) = &self.0 {
            f();
        }
    }
}

#[derive(Clone)]
pub struct Backend {
    pub state: Arc<Mutex<AppState>>,
    tx: Sender<(u64, Cmd)>,
    seq: Arc<AtomicU64>,
    /// What makes sound on this computer, once the program has installed one (see `local_play`).
    pub(crate) local_out: Arc<Mutex<Option<Arc<dyn crate::local_play::Output>>>>,
    /// Held while a start on this computer opens its address, so starts don't overlap.
    pub(crate) local_turn: Arc<Mutex<()>>,
    /// What talks to Cast devices, once the program has installed one (see `cast_play`).
    pub(crate) cast_link: Arc<Mutex<Option<Arc<dyn crate::cast_play::CastLink>>>>,
    /// The open connection to each Cast device that is in use, by room id.
    pub(crate) cast_sessions: Arc<Mutex<std::collections::HashMap<String, Arc<dyn crate::cast_play::CastSession>>>>,
    /// Held while a start on a Cast device connects and loads, so starts don't overlap.
    pub(crate) cast_turn: Arc<Mutex<()>>,
}

/// What a program embedding the core wants it to do on its own. The desktop program wants all of it;
/// a phone app finds speakers with the phone's own discovery (and gives their addresses with
/// `Cmd::AddManual`) and doesn't serve music files from the phone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// Serve this computer's music folders to the speakers, and scan them.
    pub serve_local_music: bool,
    /// Look for speakers by listening and asking on the network (multicast), and reconnect that way.
    pub search_network: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { serve_local_music: true, search_network: true }
    }
}

impl Backend {
    pub fn start(ctx: Waker, demo_only: bool) -> Backend {
        Backend::start_with(ctx, demo_only, Options::default())
    }

    pub fn start_with(ctx: Waker, demo_only: bool, options: Options) -> Backend {
        let (config, config_problem) = crate::config::Config::load();
        let mut first = AppState { config, config_problem, ..Default::default() };
        if first.config.remember_history {
            first.recent = crate::history::recent(12);
        }
        crate::i18n::set_language(&first.config.language);
        let state = Arc::new(Mutex::new(first));
        let (tx, rx) = channel();
        let backend = Backend {
            state: state.clone(),
            tx,
            seq: Arc::new(AtomicU64::new(0)),
            local_out: Default::default(),
            local_turn: Default::default(),
            cast_link: Default::default(),
            cast_sessions: Default::default(),
            cast_turn: Default::default(),
        };
        {
            let b = backend.clone();
            let ctx = ctx.clone();
            thread::spawn(move || worker(b, rx, ctx));
        }
        {
            let (b, ctx) = (backend.clone(), ctx.clone());
            thread::spawn(move || poller(b, ctx));
        }
        {
            let (b, ctx) = (backend.clone(), ctx.clone());
            thread::spawn(move || events_manager(b, ctx));
        }
        if !demo_only && options.search_network {
            watch_announcements(&backend, &ctx);
        }
        if demo_only || options.search_network {
            crate::cast_play::install_default(&backend, &ctx, demo_only);
        }
        {
            let b = backend.clone();
            thread::spawn(move || version_checker(b, ctx));
        }
        {
            let b = backend.clone();
            thread::spawn(move || clock_keeper(b));
        }
        {
            let b = backend.clone();
            thread::spawn(move || volume_guard(b));
        }
        {
            let b = backend.clone();
            thread::spawn(move || alarm_fader(b));
        }
        if options.serve_local_music {
            crate::sources::local::start_server();
            let share = backend.lock().config.share_music;
            crate::sources::local::set_sharing(share);
            backend.send(Cmd::Rescan);
        }
        if demo_only {
            backend.send(Cmd::UseDemo);
        } else if options.search_network {
            backend.send(Cmd::QuickStart);
        }
        backend
    }

    /// Hand a command to the background worker; returns its ticket number.
    pub fn send(&self, cmd: Cmd) -> u64 {
        // Volume safeguards come first, so a slider shows the volume it really got.
        let cmd = {
            let mut s = self.lock();
            let (cmd, note) = crate::limits::limit(&s, cmd);
            if let Some(note) = note {
                if s.limit_note_at.is_none_or(|t| t.elapsed() > Duration::from_secs(4)) {
                    s.limit_note_at = Some(Instant::now());
                    s.toast(note, false);
                }
            }
            cmd
        };
        // Optimistic updates so sliders and buttons react at once.
        {
            let mut s = self.lock();
            optimistic(&mut s, &cmd);
        }
        let follow = {
            let mut s = self.lock();
            let out = mirror(&s, &cmd);
            if let (Some(g), false) = (mirrored_group(&cmd), out.is_empty()) {
                if let Some((lead, _)) = link_of(&s, g) {
                    s.link_sync.entry(lead).or_default().acted = Some((g.clone(), Instant::now()));
                }
            }
            out
        };
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send((seq, cmd));
        // Linked groups in the other system do the same, just after.
        for c in follow {
            let n = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
            {
                let mut s = self.lock();
                optimistic(&mut s, &c);
            }
            let _ = self.tx.send((n, c));
        }
        seq
    }

    /// Hand a command to the worker without passing it on to a linked group (for the copy that
    /// brings a linked group back in step, which must not bounce back).
    fn send_alone(&self, cmd: Cmd) {
        {
            let mut s = self.lock();
            optimistic(&mut s, &cmd);
        }
        let n = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send((n, cmd));
    }

    /// Send a command and wait (up to `timeout`) for the worker to finish it.
    /// Returns the error it ran into, if any.
    pub fn send_and_wait(&self, cmd: Cmd, timeout: Duration) -> Result<(), String> {
        let seq = self.send(cmd);
        let until = Instant::now() + timeout;
        loop {
            {
                let s = self.lock();
                if let Some((_, e)) = s.errors.iter().find(|(n, _)| *n == seq) {
                    return Err(e.clone());
                }
                if s.done_seq >= seq {
                    return Ok(());
                }
            }
            if Instant::now() > until {
                return Err(crate::t!("The speakers are taking a while to answer; try again in a moment.").to_string());
            }
            thread::sleep(Duration::from_millis(40));
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, AppState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A speaker with no song to skip to (the last song of a queue for *Next*, the first for *Previous*,
/// or a stream) refuses with UPnP code 711 (or 701, "transition not available"). That isn't a
/// fault: with *Play along* the two systems can be on different songs, and the one that has
/// nothing to skip to must not report an error while the other skips.
fn nothing_to_skip_to(r: Result<(), String>) -> Result<(), String> {
    match r {
        Err(e) if e.contains("code 711") || e.contains("code 701") => Ok(()),
        other => other,
    }
}

/// The group a command is for, when the command is one that play along passes on.
fn mirrored_group(cmd: &Cmd) -> Option<&String> {
    match cmd {
        Cmd::Play(g)
        | Cmd::Pause(g)
        | Cmd::Next(g)
        | Cmd::Previous(g)
        | Cmd::Seek(g, _)
        | Cmd::SetPlayMode(g, ..)
        | Cmd::PlayItem(g, ..)
        | Cmd::PlayItems(g, ..)
        | Cmd::PlayQueueIndex(g, _)
        | Cmd::RemoveFromQueue(g, _)
        | Cmd::RemoveRangeFromQueue(g, ..)
        | Cmd::MoveInQueue(g, ..)
        | Cmd::ClearQueue(g)
        | Cmd::SleepTimer(g, _) => Some(g),
        _ => None,
    }
}

/// The same command, for another group.
fn retarget(cmd: &Cmd, f: &str) -> Cmd {
    let f = f.to_string();
    match cmd.clone() {
        Cmd::Play(_) => Cmd::Play(f),
        Cmd::Pause(_) => Cmd::Pause(f),
        Cmd::Next(_) => Cmd::Next(f),
        Cmd::Previous(_) => Cmd::Previous(f),
        Cmd::Seek(_, p) => Cmd::Seek(f, p),
        Cmd::SetPlayMode(_, a, r) => Cmd::SetPlayMode(f, a, r),
        Cmd::PlayItem(_, i, h) => Cmd::PlayItem(f, i, h),
        Cmd::PlayItems(_, i, h, t) => Cmd::PlayItems(f, i, h, t),
        Cmd::PlayQueueIndex(_, i) => Cmd::PlayQueueIndex(f, i),
        Cmd::RemoveFromQueue(_, i) => Cmd::RemoveFromQueue(f, i),
        Cmd::RemoveRangeFromQueue(_, i, n) => Cmd::RemoveRangeFromQueue(f, i, n),
        Cmd::MoveInQueue(_, a, b) => Cmd::MoveInQueue(f, a, b),
        Cmd::ClearQueue(_) => Cmd::ClearQueue(f),
        Cmd::SleepTimer(_, m) => Cmd::SleepTimer(f, m),
        other => other,
    }
}

/// The link a group is part of, as (leading group, following group).
fn link_of(s: &AppState, gid: &str) -> Option<(String, String)> {
    s.links.iter().find(|(l, f)| (l == gid || f == gid) && s.find_group(l).is_some() && s.find_group(f).is_some()).cloned()
}

/// What the other group of a play-along link should do when this one gets `cmd`. It works from
/// either side: use the follower and the leader follows.
fn mirror(s: &AppState, cmd: &Cmd) -> Vec<Cmd> {
    let Some(gid) = mirrored_group(cmd) else { return vec![] };
    let Some((lead, follow)) = link_of(s, gid) else { return vec![] };
    let other = if &lead == gid { follow } else { lead };
    vec![retarget(cmd, &other)]
}

/// Whether two linked groups are doing different things: other songs, or one playing while
/// the other isn't. A moment's difference at the end of a song doesn't count; see `keep_links_in_step`.
fn drifted(a: &NowPlaying, b: &NowPlaying) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let same_song = a.title == b.title && (a.is_stream || b.is_stream || a.track_no == b.track_no);
    let playing = |n: &NowPlaying| n.transport == Transport::Playing;
    !same_song || playing(a) != playing(b)
}

/// How long two linked groups may differ before the one the person used last is copied over
/// the other (songs change a moment apart on two systems, so a short difference is normal).
const DRIFT_GRACE: Duration = Duration::from_secs(12);
/// Don't copy again sooner than this, and not right after the person used either group.
const RESYNC_GAP: Duration = Duration::from_secs(30);
const QUIET_AFTER_USE: Duration = Duration::from_secs(10);

/// Put `to` on the song and in the play state `from` is in. The queues are left alone: copying a
/// queue between an S1 and an S2 system loses the songs one of them can't take (a real test went
/// from 76 songs to 71 over two copies), so only linking copies one. Two queues of different
/// length are not touched; the person is told to link them again.
fn realign(b: &Backend, from: &str, to: &str) {
    let _ = load_queue(b, from);
    let _ = load_queue(b, to);
    let (a, c, names) = {
        let s = b.lock();
        let (Some((hf, gf)), Some((ht, gt))) = (s.find_group(from), s.find_group(to)) else { return };
        ((gf.now.clone(), gf.queue.as_ref().map(|q| q.len())), (gt.now.clone(), gt.queue.as_ref().map(|q| q.len())), (hf.group_name(gf), ht.group_name(gt)))
    };
    let streams = a.0.is_stream || c.0.is_stream;
    if !streams && a.1 != c.1 {
        b.lock().toast(crate::t!("{a} and {b} have different queues, so they can't be kept in step. Link them again to copy one onto the other.", a = names.0, b = names.1), true);
        return;
    }
    let src = a.0;
    if !streams && src.track_no != c.0.track_no && src.track_no > 0 {
        b.send_alone(Cmd::PlayQueueIndex(to.to_string(), (src.track_no - 1) as usize));
        b.send_alone(Cmd::Seek(to.to_string(), src.live_position() + 1.0));
    }
    b.send_alone(if src.transport == Transport::Playing { Cmd::Play(to.to_string()) } else { Cmd::Pause(to.to_string()) });
}

/// Bring linked groups back in step when they've drifted apart for long enough (a command that
/// one of them refused, a change made in the speaker maker's app): the song and play state of the
/// group the person used last are copied to the other; with no one having used either, the leading
/// group's.
fn keep_links_in_step(b: &Backend) {
    let links: Vec<(String, String)> = b.lock().links.clone();
    for (lead, follow) in links {
        let todo = {
            let mut s = b.lock();
            let (Some(l), Some(f)) = (s.find_group(&lead).map(|(_, g)| g.now.clone()), s.find_group(&follow).map(|(_, g)| g.now.clone())) else { continue };
            let apart = drifted(&l, &f);
            let st = s.link_sync.entry(lead.clone()).or_default();
            if !apart {
                st.drift_since = None;
                continue;
            }
            let since = *st.drift_since.get_or_insert_with(Instant::now);
            let used_lately = st.acted.as_ref().is_some_and(|(_, t)| t.elapsed() < QUIET_AFTER_USE);
            let copied_lately = st.resynced.is_some_and(|t| t.elapsed() < RESYNC_GAP);
            if since.elapsed() < DRIFT_GRACE || used_lately || copied_lately {
                continue;
            }
            st.resynced = Some(Instant::now());
            st.drift_since = None;
            let from = match &st.acted {
                Some((g, _)) if g == &follow => follow.clone(),
                _ => lead.clone(),
            };
            let to = if from == lead { follow.clone() } else { lead.clone() };
            (from, to)
        };
        let b2 = b.clone();
        thread::spawn(move || realign(&b2, &todo.0, &todo.1));
    }
}

/// Ask one speaker of the system for an update, and only accept one for the same generation:
/// an S1 system must never be offered S2 software here (that change can't be undone).
fn check_updates(b: &Backend, hid: &str) -> UpdateState {
    let (system, ips, names, demo_mode, demo_current) = {
        let s = b.lock();
        let Some(h) = s.households.iter().find(|h| h.id == hid) else { return UpdateState::Failed(crate::t!("That system isn't available right now").into()) };
        if !h.is_set_up() {
            return UpdateState::Failed(crate::t!("Not set up yet. Set this speaker up in the Sonos app, then check again.").into());
        }
        let ips: Vec<String> = h.rooms.iter().map(|r| r.ip.clone()).filter(|i| !i.is_empty()).collect();
        let names: Vec<String> = h.rooms.iter().filter(|r| !r.ip.is_empty()).map(|r| r.name.clone()).collect();
        (h.system, ips, names, s.phase == Phase::Demo, h.rooms.iter().all(|r| r.version == "16.5"))
    };
    if demo_mode {
        thread::sleep(Duration::from_millis(900));
        let behind: Vec<String> =
            b.lock().households.iter().find(|h| h.id == hid).map(|h| h.rooms.iter().filter(|r| r.version != "16.5").map(|r| r.name.clone()).collect()).unwrap_or_default();
        b.lock().update_behind.insert(hid.to_string(), if system == System::S2 { behind } else { vec![] });
        return match system {
            System::S2 if !demo_current => {
                UpdateState::Available(speaker::UpdateOffer { manifest: String::new(), version: "86.4-62010".into(), url: "demo://update".into(), size: 190_000_000 })
            }
            _ => UpdateState::UpToDate,
        };
    }
    if ips.is_empty() {
        return UpdateState::Failed(crate::t!("That system isn't available right now").into());
    }
    // Every speaker is asked: one that has already been updated says nothing about one that hasn't.
    // The build an older model is taken to can be earlier than the offer's: the manifest says which.
    let mut manifests: HashMap<String, String> = HashMap::new();
    let mut looks: Vec<UpdateLook> = vec![];
    for ip in &ips {
        let offer = speaker::check_for_update(ip);
        let build = speaker::software_version(ip);
        let goal = match (&offer, &build) {
            (Ok(Some(o)), Some(have)) if !o.manifest.is_empty() => {
                let text = manifests.entry(o.manifest.clone()).or_insert_with(|| crate::net::soap::get_text(&o.manifest).unwrap_or_default());
                Some(goal_from_manifest(text, have, &o.version, system).0)
            }
            _ => None,
        };
        looks.push(UpdateLook { offer, build, goal });
    }
    let (state, behind) = decide_update(system, looks);
    b.lock().update_behind.insert(hid.to_string(), behind.into_iter().filter_map(|i| names.get(i).cloned()).collect());
    state
}

/// What one speaker said about updates, and which software build it is on.
struct UpdateLook {
    offer: Result<Option<speaker::UpdateOffer>, String>,
    build: Option<String>,
    /// The build the manifest takes this speaker to, when it could be worked out.
    goal: Option<String>,
}

/// From what every speaker of a system said: an update is available when any speaker was offered a
/// build for the same generation that it hasn't reached yet (an S1 system is never offered S2
/// software here: that change can't be undone). If none could be asked, say why.
fn decide_update(system: System, looks: Vec<UpdateLook>) -> (UpdateState, Vec<usize>) {
    let mut first_error = None;
    let mut asked = 0;
    let mut offer_for_all = None;
    let mut behind = vec![];
    for (i, look) in looks.into_iter().enumerate() {
        match look.offer {
            Err(e) => {
                first_error.get_or_insert(e);
            }
            Ok(None) => asked += 1,
            Ok(Some(offer)) => {
                asked += 1;
                let target = look.goal.as_deref().unwrap_or(&offer.version);
                if offer.system() != system || look.build.as_deref().is_some_and(|v| build_reached(v, target)) {
                    continue;
                }
                behind.push(i);
                offer_for_all.get_or_insert(offer);
            }
        }
    }
    match (offer_for_all, first_error) {
        (Some(offer), _) => (UpdateState::Available(offer), behind),
        (None, Some(e)) if asked == 0 => (UpdateState::Failed(e), behind),
        _ => (UpdateState::UpToDate, behind),
    }
}

/// Tell every speaker of the system to install the update. They download it and restart.
fn install_update(b: &Backend, ctx: &Waker, hid: &str, offer: &speaker::UpdateOffer) -> UpdateState {
    let (system, all_rooms, demo_mode) = {
        let s = b.lock();
        let Some(h) = s.households.iter().find(|h| h.id == hid) else { return UpdateState::Failed(crate::t!("That system isn't available right now").into()) };
        (h.system, h.rooms.iter().map(|r| (r.uuid.clone(), r.ip.clone(), r.name.clone(), r.version.clone())).collect::<Vec<_>>(), s.phase == Phase::Demo)
    };
    // The same guard again, right before anything changes.
    if offer.system() != system {
        return UpdateState::Failed(crate::t!("That update is for the other kind of system, so it wasn't installed.").into());
    }
    // Only speakers that are behind are told: each is asked for its software right now (one that
    // doesn't say is told too, and reported if it can't take it).
    let rooms: Vec<(String, String, String)> = all_rooms
        .iter()
        .filter(|(_, ip, _, version)| if demo_mode { version != "16.5" } else { !speaker::software_version(ip).is_some_and(|v| build_reached(&v, &offer.version)) })
        .map(|(u, ip, n, _)| (u.clone(), ip.clone(), n.clone()))
        .collect();
    if rooms.is_empty() {
        return UpdateState::UpToDate;
    }
    let total = rooms.len();
    b.lock().update_targets.insert(hid.to_string(), rooms.iter().map(|(_, ip, _)| ip.clone()).collect());
    // Where each speaker should end up, from the manifest and the build it is on right now.
    let manifest = if demo_mode || offer.manifest.is_empty() { String::new() } else { crate::net::soap::get_text(&offer.manifest).unwrap_or_default() };
    let picked: Vec<(String, String)> = rooms
        .iter()
        .map(|(_, ip, _)| {
            let own = (offer.version.clone(), offer.url.clone());
            if demo_mode {
                return own;
            }
            match speaker::software_version(ip).map(|start| goal_from_manifest(&manifest, &start, &offer.version, system)) {
                Some((version, Some(url))) => (version, url),
                Some((version, None)) => (version, offer.url.clone()),
                None => own,
            }
        })
        .collect();
    b.lock().update_goals.insert(hid.to_string(), picked.iter().map(|(v, _)| v.clone()).collect());
    let mut failed = vec![];
    for (i, (uuid, ip, name)) in rooms.iter().enumerate() {
        b.lock().updates.insert(hid.to_string(), UpdateState::Installing(i, total));
        ctx.request_repaint();
        if demo_mode {
            thread::sleep(Duration::from_millis(500));
            if let Some(r) = b.lock().room_mut(uuid) {
                r.version = "16.5".into();
            }
        } else if let Err(e) = speaker::begin_update(ip, &picked[i].1) {
            failed.push(format!("{name} ({e})"));
        }
        thread::sleep(Duration::from_millis(300));
    }
    if failed.len() == total {
        return UpdateState::Failed(failed.join("; "));
    }
    let mut s = b.lock();
    if !failed.is_empty() {
        s.toast(crate::t!("Some speakers didn't take the update: {rooms}", rooms = failed.join("; ")), true);
    }
    s.toast(crate::t!("Update started. Speakers download it and restart one by one; they're back in about 10 minutes."), false);
    UpdateState::Progress(UpdateProgress {
        version: offer.version.clone(),
        total,
        done: 0,
        restarting: 0,
        stuck: vec![],
        declined: vec![],
        steps: rooms.iter().map(|(_, _, n)| (n.clone(), UpdateStep::Waiting)).collect(),
        waited: 0,
    })
}

/// The build id of a build such as "98.0-82170" (`None`: not in that form). Only the id after
/// the dash is compared: a speaker running "86.11-82170" is on the same release the update
/// service calls "98.0-82170" (seen on a real speaker), and ids grow with each release.
fn build_id(build: &str) -> Option<u64> {
    let (head, id) = build.trim().split_once('-')?;
    head.split('.').all(|p| p.parse::<u64>().is_ok()).then(|| id.parse().ok())?
}

/// Whether a room's build is the offered one or newer. A speaker can be taken further than the
/// build we were offered (another controller's update, or a newer build published meanwhile).
fn build_reached(build: &str, target: &str) -> bool {
    match (build_id(build), build_id(target)) {
        (Some(have), Some(want)) => have >= want,
        _ => build == target,
    }
}

/// A version as it is ordered by the update service: major, minor, then the build id.
fn version_key(v: &str) -> Option<(u64, u64, u64)> {
    let (head, id) = v.trim().split_once('-')?;
    let mut parts = head.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, id.parse().ok()?))
}

/// The build an update should take a speaker that is on `start` to. The offer names the system's
/// newest build (`header`), but the manifest lists, per model, the build each model is taken to,
/// and an older model can end on an earlier one (seen: an offer of 98.1-83231 while the images for
/// older models stop at 86.12-83150). Without the speaker's model id, the images that apply are the
/// ones whose *from* range holds `start` and whose build is newer (by id) than `start`; the goal is
/// the lowest of those and the offer's own build, with that image's download address (the offer's own
/// address is for the system's newest build, and did nothing on speakers that image doesn't cover).
/// That is an estimate: from some starting builds an
/// image meant for another model also matches, and the goal then comes out lower than the speaker's
/// real one (a speaker is shown as finished a step early; its real version is read again afterwards).
/// Falls back to the offer's build.
fn goal_from_manifest(manifest: &str, start: &str, header: &str, system: System) -> (String, Option<String>) {
    let fallback = || (header.to_string(), None);
    let (Some(start_key), Some(start_id)) = (version_key(start), build_id(start)) else { return fallback() };
    let Ok(doc) = roxmltree::Document::parse(manifest) else { return fallback() };
    let mut best = (build_id(header), header.to_string(), None::<String>);
    // Whether some image that fits this speaker ends on its own build, and whether any fits that is newer. A speaker on the last
    // build the manifest gives its kind (a Play:3 on 86.12-83150 while the system's newest is 98.1-83231) is at its goal.
    let (mut ends_here, mut newer_fits) = (false, false);
    for image in doc.descendants().filter(|n| n.tag_name().name() == "image") {
        let Some(version) = image.attribute("version") else { continue };
        if image.attribute("is_store").is_some() || image.text().is_none_or(|t| t.trim().is_empty()) {
            continue;
        }
        let from_ok = image.attribute("fromver_min").and_then(version_key).is_none_or(|min| start_key >= min)
            && image.attribute("fromver_max").and_then(version_key).is_none_or(|max| start_key <= max);
        let Some(id) = build_id(version) else { continue };
        // Never a build of the other generation (S1 and S2 software must not be mixed).
        let same_generation = crate::net::discovery::system_from("", version) == system;
        if from_ok && same_generation {
            ends_here |= id == start_id;
            newer_fits |= id > start_id;
        }
        if from_ok && same_generation && id > start_id && best.0.is_none_or(|b| id < b) {
            best = (Some(id), version.to_string(), image.text().map(|t| t.trim().to_string()).filter(|u| update_url_ok(u)));
        }
    }
    if ends_here && !newer_fits {
        return (start.to_string(), None);
    }
    (best.1, best.2)
}

/// An address the speakers may be told to download from: the maker's own update server only.
fn update_url_ok(url: &str) -> bool {
    url.starts_with("http://update-firmware.sonos.com/") || url.starts_with("https://update-firmware.sonos.com/")
}

/// Follow an update the speakers were told to install: look at each room's own software build
/// every few seconds, show how many are on the new one and how many are restarting, and end
/// when all are (or after `give_up`). The speakers offer no progress figure of their own.
/// How often to look at an update, when to give up on it and when to say a speaker hasn't started it.
#[derive(Clone, Copy)]
struct Timing {
    every: Duration,
    give_up: Duration,
    stall_after: Duration,
}

fn track_update(b: &Backend, ctx: &Waker, hid: &str, version: &str, probe: &(dyn Fn(usize, usize, &str) -> Option<String> + Sync), timing: Timing) -> UpdateState {
    track_update_to(b, ctx, hid, version, &[], probe, timing)
}

/// Like `track_update`, with the build each room is expected to reach (a room with none listed is
/// expected to reach `version`).
fn track_update_to(
    b: &Backend,
    ctx: &Waker,
    hid: &str,
    version: &str,
    goals: &[String],
    probe: &(dyn Fn(usize, usize, &str) -> Option<String> + Sync),
    timing: Timing,
) -> UpdateState {
    let Timing { every, give_up, stall_after } = timing;
    let goal = |i: usize| goals.get(i).map_or(version, String::as_str);
    let (rooms, names): (Vec<String>, Vec<String>) = {
        let s = b.lock();
        match s.households.iter().find(|h| h.id == hid) {
            // Only the speakers the update was sent to are followed and counted (the others were already on it).
            Some(h) => match s.update_targets.get(hid) {
                // Rooms that share an address (the demo's have none) are matched in order, so each keeps its own name.
                Some(t) if !t.is_empty() => (
                    t.clone(),
                    t.iter()
                        .enumerate()
                        .map(|(i, ip)| {
                            let earlier = t[..i].iter().filter(|x| *x == ip).count();
                            h.rooms.iter().filter(|r| &r.ip == ip).nth(earlier).map_or(ip.clone(), |r| r.name.clone())
                        })
                        .collect(),
                ),
                _ => (h.rooms.iter().map(|r| r.ip.clone()).collect(), h.rooms.iter().map(|r| r.name.clone()).collect()),
            },
            None => return UpdateState::Failed(crate::t!("That system isn't available right now").into()),
        }
    };
    let total = rooms.len();
    let start = Instant::now();
    let mut seen_down = vec![false; total];
    // The software each room had when following began, and when each room last came back after being down.
    let mut first_build: Vec<Option<String>> = vec![None; total];
    let mut back_at: Vec<Option<Instant>> = vec![None; total];
    let mut was_down = vec![false; total];
    for round in 0.. {
        let builds: Vec<Option<String>> = thread::scope(|scope| {
            let looks: Vec<_> = rooms.iter().enumerate().map(|(i, ip)| scope.spawn(move || probe(round, i, ip))).collect();
            looks.into_iter().map(|l| l.join().unwrap_or(None)).collect()
        });
        let done = builds.iter().enumerate().filter(|(i, b)| b.as_deref().is_some_and(|b| build_reached(b, goal(*i)))).count();
        let restarting = builds.iter().filter(|b| b.is_none()).count();
        // A speaker that answers on the old software and has never been seen restarting, a few
        // minutes after being sent the update, hasn't started it.
        for (i, build) in builds.iter().enumerate() {
            if build.is_none() {
                seen_down[i] = true;
            }
        }
        let stuck: Vec<String> = if start.elapsed() >= stall_after {
            builds.iter().enumerate().filter(|(i, b)| !seen_down[*i] && b.as_deref().is_some_and(|v| !build_reached(v, goal(*i)))).map(|(i, _)| names[i].clone()).collect()
        } else {
            vec![]
        };
        for (i, build) in builds.iter().enumerate() {
            match build {
                None => {
                    was_down[i] = true;
                    back_at[i] = None;
                }
                Some(v) => {
                    if first_build[i].is_none() {
                        first_build[i] = Some(v.clone());
                    }
                    if was_down[i] {
                        was_down[i] = false;
                        back_at[i] = Some(Instant::now());
                    }
                }
            }
        }
        // A room that restarted and, a few minutes later, is back on exactly the software it began
        // with took the request but didn't install it.
        let declined_ix: Vec<usize> = (0..total)
            .filter(|&i| match (&builds[i], &first_build[i], back_at[i]) {
                (Some(now), Some(first), Some(at)) => now == first && !build_reached(now, goal(i)) && at.elapsed() >= stall_after,
                _ => false,
            })
            .collect();
        let declined: Vec<String> = declined_ix.iter().map(|&i| names[i].clone()).collect();
        let steps: Vec<(String, UpdateStep)> = (0..total)
            .map(|i| {
                let step = match &builds[i] {
                    Some(v) if build_reached(v, goal(i)) => UpdateStep::Done,
                    _ if declined_ix.contains(&i) => UpdateStep::Declined,
                    None => UpdateStep::Restarting,
                    Some(_) if stuck.contains(&names[i]) => UpdateStep::NotStarted,
                    Some(_) => UpdateStep::Waiting,
                };
                (names[i].clone(), step)
            })
            .collect();
        let progress = UpdateProgress { version: version.to_string(), total, done, restarting, stuck, declined, steps, waited: start.elapsed().as_secs() };
        if done == total {
            return UpdateState::Finished(version.to_string());
        }
        // Nothing left that could still finish: every room is either on the new software or has declined it.
        if done + declined_ix.len() == total && !declined_ix.is_empty() {
            return UpdateState::Unfinished(progress);
        }
        if start.elapsed() >= give_up {
            return UpdateState::Unfinished(progress);
        }
        b.lock().updates.insert(hid.to_string(), UpdateState::Progress(progress));
        ctx.request_repaint();
        thread::sleep(every);
    }
    unreachable!()
}

/// Follow an update to its end, then bring the rooms' versions up to date and say so.
fn follow_update(b: &Backend, ctx: &Waker, hid: &str, version: &str) -> UpdateState {
    let demo_mode = b.lock().phase == Phase::Demo;
    let state = if demo_mode {
        // Pretend: each room restarts in turn, then reports the new build.
        let v = version.to_string();
        let demo = move |round: usize, i: usize, _ip: &str| -> Option<String> {
            let at = 1 + i * 2;
            match round {
                r if r < at => Some("old".into()),
                r if r == at => None,
                _ => Some(v.clone()),
            }
        };
        track_update(b, ctx, hid, version, &demo, Timing { every: Duration::from_millis(400), give_up: Duration::from_secs(60), stall_after: Duration::from_secs(3600) })
    } else {
        let real = |_round: usize, _i: usize, ip: &str| speaker::software_version(ip);
        let goals = b.lock().update_goals.get(hid).cloned().unwrap_or_default();
        // What to say it reached: the one build all the speakers are going to, else the offer's.
        let shown = match goals.first() {
            Some(first) if goals.iter().all(|g| g == first) => first.clone(),
            _ => version.to_string(),
        };
        track_update_to(
            b,
            ctx,
            hid,
            &shown,
            &goals,
            &real,
            Timing { every: Duration::from_secs(5), give_up: Duration::from_secs(45 * 60), stall_after: Duration::from_secs(3 * 60) },
        )
    };
    if let UpdateState::Finished(v) = &state {
        if demo_mode {
            let mut s = b.lock();
            if let Some(h) = s.households.iter_mut().find(|h| h.id == hid) {
                for r in h.rooms.iter_mut() {
                    r.version = "16.5".into();
                }
            }
        } else {
            let _ = refresh_topology(b);
        }
        b.lock().toast(crate::t!("Update finished: every speaker is now on {version}.", version = v), false);
    }
    state
}

/// What both groups of a new link should have for shuffle and repeat: the leader's repeat, and
/// shuffle off. Two systems can't shuffle the same way (each picks its own random next song), so
/// with shuffle on they drift apart on the first skip. `None` when both already are that way.
fn link_play_mode(lead: (bool, Repeat), follow: (bool, Repeat)) -> Option<(bool, Repeat)> {
    let want = (false, lead.1);
    (lead != want || follow != want).then_some(want)
}

/// Start on the following group whatever the leading group plays now.
fn sync_link(b: &Backend, lead: &str, follow: &str) {
    // Same repeat on both, and no shuffle, before anything plays.
    let modes = {
        let s = b.lock();
        match (s.find_group(lead), s.find_group(follow)) {
            (Some((h, l)), Some((_, f))) => Some(((l.shuffle, l.repeat), (f.shuffle, f.repeat), h.group_name(l), l.shuffle)),
            _ => None,
        }
    };
    if let Some((lm, fm, lead_name, was_shuffled)) = modes {
        if let Some((shuffle, repeat)) = link_play_mode(lm, fm) {
            // Sent to the leader; the link passes it on to the follower.
            b.send(Cmd::SetPlayMode(lead.to_string(), shuffle, repeat));
            if was_shuffled {
                b.lock().toast(crate::t!("Shuffle is off while {room} plays along, because two systems can't shuffle the same way.", room = lead_name), false);
            }
        }
    }
    copy_playback(b, lead, follow);
}

/// Start on `follow` what `lead` is playing (its queue at the same track and place, or its stream), paused if `lead` is paused.
fn copy_playback(b: &Backend, lead: &str, follow: &str) {
    let demo_mode = b.lock().phase == Phase::Demo;
    if !demo_mode {
        let _ = load_queue(b, lead);
    }
    let (now, queue) = {
        let s = b.lock();
        match s.find_group(lead) {
            Some((_, g)) => (g.now.clone(), g.queue.clone().unwrap_or_default()),
            None => return,
        }
    };
    if now.is_empty() {
        return;
    }
    let paused = now.transport != Transport::Playing;
    if now.is_stream || queue.is_empty() {
        if let Some(item) = now.as_item() {
            b.send(Cmd::PlayItem(follow.to_string(), item, PlayHow::Now));
        }
    } else {
        let at = (now.track_no.max(1) - 1) as usize;
        b.send(Cmd::PlayItems(follow.to_string(), queue, PlayHow::Replace, now.title.clone()));
        b.send(Cmd::PlayQueueIndex(follow.to_string(), at));
        // Starting takes a moment; aim a little ahead.
        b.send(Cmd::Seek(follow.to_string(), now.live_position() + 1.0));
    }
    if paused {
        b.send(Cmd::Pause(follow.to_string()));
    }
}

fn optimistic(s: &mut AppState, cmd: &Cmd) {
    // On this computer the worker changes what is shown itself, as it does it (the buttons that
    // would only be guessed at here, such as play and pause, are answered at once there).
    if (crate::local_play::targets_local(cmd) || crate::cast_play::targets_cast(cmd))
        && matches!(cmd, Cmd::Play(_) | Cmd::Pause(_) | Cmd::Seek(..) | Cmd::SetPlayMode(..) | Cmd::SetCrossfade(..) | Cmd::SleepTimer(..))
    {
        return;
    }
    match cmd {
        Cmd::GroupVolume(g, v) => {
            let ids = s.find_group(g).map(|(_, g)| g.members.clone()).unwrap_or_default();
            let old = s.find_group(g).map(|(_, g)| g.volume).unwrap_or(0);
            if let Some(gr) = s.group_mut(g) {
                gr.volume = *v;
            }
            // Members follow proportionally, as the speakers do.
            for id in ids {
                if let Some(r) = s.room_mut(&id) {
                    r.volume = scale_volume(r.volume, old, *v);
                }
            }
        }
        Cmd::GroupMute(g, m) => {
            if let Some(gr) = s.group_mut(g) {
                gr.muted = *m;
            }
        }
        Cmd::RoomVolume(r, v) => {
            if let Some(room) = s.room_mut(r) {
                room.volume = *v;
            }
            recompute_group_volume(s, r);
        }
        Cmd::RoomMute(r, m) => {
            if let Some(room) = s.room_mut(r) {
                room.muted = *m;
            }
        }
        Cmd::Play(g) => set_transport(s, g, Transport::Playing),
        Cmd::Pause(g) => set_transport(s, g, Transport::Paused),
        Cmd::Seek(g, pos) => {
            if let Some(gr) = s.group_mut(g) {
                gr.now.position = *pos;
                gr.now.stamp = Some(Instant::now());
            }
        }
        Cmd::SetPlayMode(g, sh, rp) => {
            if let Some(gr) = s.group_mut(g) {
                gr.shuffle = *sh;
                gr.repeat = *rp;
            }
        }
        Cmd::SetCrossfade(g, on) => {
            if let Some(gr) = s.group_mut(g) {
                gr.crossfade = *on;
            }
        }
        Cmd::Browse(id) => {
            // A failed try is asked again (the Try again button); anything else keeps what it has.
            if !matches!(s.browse.get(id), Some(Browse::Ready(_) | Browse::Loading)) {
                s.browse.insert(id.clone(), Browse::Loading);
            }
        }
        Cmd::Search(t) => {
            for src in crate::sources::SEARCH_SOURCES {
                s.browse.insert(format!("search:{src}:{t}"), Browse::Loading);
            }
        }
        Cmd::PlayItem(_, item, _) => {
            s.recent.retain(|r| r.uri != item.uri || r.title != item.title);
            s.recent.insert(0, item.clone());
            s.recent.truncate(12);
        }
        Cmd::SetBass(r, v) => edit_settings(s, r, |st| st.bass = *v),
        Cmd::SetBalance(r, v) => edit_settings(s, r, |st| st.balance = Some(*v)),
        Cmd::SetTreble(r, v) => edit_settings(s, r, |st| st.treble = *v),
        Cmd::SetLoudness(r, v) => edit_settings(s, r, |st| st.loudness = *v),
        Cmd::SetNight(r, v) => edit_settings(s, r, |st| st.night = Some(*v)),
        Cmd::SetSpeech(r, v) => edit_settings(s, r, |st| st.speech = Some(*v)),
        Cmd::SetStatusLight(r, v) => edit_settings(s, r, |st| st.status_light = *v),
        Cmd::SetSound(r, kind, v) => edit_settings(s, r, |st| st.set(*kind, *v)),
        Cmd::SleepTimer(g, m) => {
            if let Some(gr) = s.group_mut(g) {
                gr.sleep_left = m.map(|m| m * 60);
            }
        }
        _ => {}
    }
}

fn edit_settings(s: &mut AppState, uuid: &str, f: impl FnOnce(&mut RoomSettings)) {
    if let Some(r) = s.room_mut(uuid) {
        f(r.settings.get_or_insert_with(RoomSettings::default));
    }
}

fn set_transport(s: &mut AppState, gid: &str, t: Transport) {
    if let Some(g) = s.group_mut(gid) {
        g.now.position = g.now.live_position();
        g.now.stamp = Some(Instant::now());
        g.now.transport = t;
    }
}

pub fn scale_volume(room: u8, old_group: u8, new_group: u8) -> u8 {
    if old_group == 0 {
        return new_group;
    }
    let v = room as f32 * new_group as f32 / old_group as f32;
    v.round().clamp(0.0, 100.0) as u8
}

fn recompute_group_volume(s: &mut AppState, room: &str) {
    for h in s.households.iter_mut() {
        let vols: HashMap<String, u8> = h.rooms.iter().map(|r| (r.uuid.clone(), r.volume)).collect();
        for g in h.groups.iter_mut().filter(|g| g.members.iter().any(|m| m == room)) {
            let sum: u32 = g.members.iter().filter_map(|m| vols.get(m)).map(|v| *v as u32).sum();
            g.volume = (sum / g.members.len().max(1) as u32) as u8;
        }
    }
}

fn worker(b: Backend, rx: Receiver<(u64, Cmd)>, ctx: Waker) {
    while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        while let Ok(c) = rx.try_recv() {
            batch.push(c);
        }
        let mut seen = HashSet::new();
        let mut keep = vec![];
        let last_seq = batch.last().map(|(n, _)| *n).unwrap_or(0);
        for (seq, cmd) in batch.into_iter().rev() {
            if let Some(k) = cmd.coalesce_key() {
                if !seen.insert(k) {
                    continue;
                }
            }
            keep.push((seq, cmd));
        }
        keep.reverse();
        for (seq, cmd) in keep {
            let failed = |b: &Backend, e: String| {
                let mut s = b.lock();
                s.errors.push((seq, e.clone()));
                if s.errors.len() > 32 {
                    s.errors.remove(0);
                }
                s.toast(e, true);
            };
            // The computer's own room is looked after here, never by the speaker code below.
            if crate::local_play::wants(&cmd) {
                if let Err(e) = crate::local_play::run(&b, &ctx, cmd) {
                    failed(&b, e);
                }
                b.lock().done_seq = seq;
                ctx.request_repaint();
                continue;
            }
            if crate::cast_play::wants(&cmd) {
                if let Err(e) = crate::cast_play::run(&b, &ctx, cmd) {
                    failed(&b, e);
                }
                b.lock().done_seq = seq;
                ctx.request_repaint();
                continue;
            }
            let cmd = match run_common(&b, &ctx, cmd) {
                Ok(Some(c)) if crate::cast_play::targets_cast(&c) => {
                    if let Err(e) = crate::cast_play::run(&b, &ctx, c) {
                        failed(&b, e);
                    }
                    b.lock().done_seq = seq;
                    ctx.request_repaint();
                    continue;
                }
                Ok(Some(c)) if crate::local_play::targets_local(&c) => {
                    // A folder, album or dropped file that run_common turned into a list of songs.
                    if let Err(e) = crate::local_play::run(&b, &ctx, c) {
                        failed(&b, e);
                    }
                    b.lock().done_seq = seq;
                    ctx.request_repaint();
                    continue;
                }
                Ok(Some(c)) => c,
                Ok(None) => {
                    b.lock().done_seq = seq;
                    ctx.request_repaint();
                    continue;
                }
                Err(e) => {
                    failed(&b, e);
                    b.lock().done_seq = seq;
                    ctx.request_repaint();
                    continue;
                }
            };
            let demo_mode = matches!(b.lock().phase, Phase::Demo);
            if demo_mode && !matches!(cmd, Cmd::Discover | Cmd::QuickStart | Cmd::AddManual(_) | Cmd::ScanRange(_)) {
                let mut s = b.lock();
                demo::apply(&mut s, &cmd);
            } else if let Err(e) = run_live(&b, &ctx, cmd) {
                let lost = looks_like_lost_contact(&e);
                failed(&b, if lost { crate::t!("Lost contact with your speakers. Reconnecting…").to_string() } else { e });
                if lost {
                    let (b2, ctx2) = (b.clone(), ctx.clone());
                    thread::spawn(move || reconnect(&b2, &ctx2, false));
                }
            }
            b.lock().done_seq = seq;
            ctx.request_repaint();
        }
        // Commands folded into a later one count as done too.
        let mut s = b.lock();
        s.done_seq = s.done_seq.max(last_seq);
    }
}

/// The service number in an address such as `x-sonos-spotify:…?sid=9&…`.
/// A speaker answers code 402 (invalid arguments) to a favorite from a music service that isn't
/// set up on its system: it carries the account numbers of the system it was saved on. Say that
/// in plain words instead of showing the code.
fn explain_refusal(b: &Backend, item: &Item, err: String) -> String {
    // Code 714 (illegal MIME type) on an internet radio station: the address answered with a web
    // page or a format the speakers can't play, which is what a station that has gone off the air does.
    if err.contains("code 714") && is_web_radio(&item.uri) {
        return crate::t!(
            "“{title}” isn't broadcasting right now, or it isn't a kind of stream your speakers can play. Try another station. ({error})",
            title = item.title,
            error = err
        )
        .to_string();
    }
    if !err.contains("code 402") {
        return err;
    }
    let Some(sid) = service_of(&item.uri) else { return err };
    let service = b.lock().active_catalogue().iter().find(|s| s.sid == sid).map(|s| s.name.clone());
    match service {
        Some(service) => crate::t!(
            "“{title}” comes from {service}, which isn't set up on this system yet. Add {service} in the Sonos app, then try again.",
            title = item.title,
            service = service
        )
        .to_string(),
        None => crate::t!("“{title}” comes from a music service that isn't set up on this system yet. Add it in the Sonos app, then try again.", title = item.title).to_string(),
    }
}

fn is_web_radio(uri: &str) -> bool {
    ["x-rincon-mp3radio:", "aac:", "http://", "https://"].iter().any(|p| uri.starts_with(p))
}

fn service_of(uri: &str) -> Option<u32> {
    let rest = uri.split("sid=").nth(1)?;
    rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

fn with_account_number(uri: &str, sn: u32) -> String {
    match uri.find("sn=") {
        Some(at) => {
            let end = uri[at + 3..].find(|c: char| !c.is_ascii_digit()).map(|e| at + 3 + e).unwrap_or(uri.len());
            format!("{}sn={sn}{}", &uri[..at], &uri[end..])
        }
        None => format!("{uri}&sn={sn}"),
    }
}

/// Play something from a streaming service. If the speakers refuse it, try the system's
/// other accounts for that service and keep the one that works. After starting, check
/// that it really plays and say what to try if it doesn't.
fn play_from_service(b: &Backend, ip: &str, gid: &str, item: Item, how: PlayHow, sid: u32) -> Result<(), String> {
    let (name, current, other_system) = {
        let s = b.lock();
        let a = s.config.account(sid);
        let here = s.find_group(gid).map(|(h, _)| h.id.clone());
        (a.map(|a| a.name.clone()).unwrap_or_default(), a.map(|a| a.number()).unwrap_or(1), a.is_some_and(|a| is_other_system(&a.household, here.as_deref())))
    };
    let mut tries = vec![current];
    // A service with no sign-in starts with account 0, then the others are tried as usual.
    tries.extend((1..=6).filter(|n| *n != current));
    let mut first_error = None;
    for sn in tries {
        let mut attempt = item.clone();
        attempt.uri = with_account_number(&item.uri, sn);
        match speaker::play_item(ip, gid, &attempt, how) {
            Ok(()) => {
                if sn != current {
                    {
                        let mut s = b.lock();
                        if let Some(a) = s.config.accounts.iter_mut().find(|a| a.sid == sid) {
                            a.sn = sn;
                        }
                        s.toast(crate::t!("{service} plays with account {n} on this system; saved.", service = name, n = sn), false);
                    }
                    let cfg = b.lock().config.clone();
                    let _ = cfg.save();
                }
                if matches!(how, PlayHow::Now | PlayHow::Replace) {
                    let (b2, ip2, name2) = (b.clone(), ip.to_string(), name.clone());
                    thread::spawn(move || {
                        thread::sleep(Duration::from_secs(5));
                        if let Ok(p) = speaker::poll_group(&ip2, false) {
                            let ours = service_of(&p.now.uri).or_else(|| service_of(&p.now.media_uri)) == Some(sid);
                            if ours && p.now.transport == Transport::Stopped {
                                b2.lock().toast(crate::t!("{service} didn't start. In Settings › Services, try another account number (now {n}).", service = name2, n = sn), true);
                            }
                        }
                    });
                }
                return Ok(());
            }
            Err(e) => {
                if looks_like_lost_contact(&e) {
                    return Err(e);
                }
                first_error.get_or_insert(e);
            }
        }
    }
    let error = first_error.unwrap_or_default();
    Err(if other_system {
        crate::t!(
            "{service} isn't added to this system yet: Roomtone's {service} sign-in belongs to your other system. Add {service} to this system in the speaker maker's app, then try again. ({error})",
            service = name,
            error = error
        )
    } else {
        crate::t!("{service} wouldn't play this ({error}). Check the account is added to your system in the speaker maker's app.", service = name, error = error)
    })
}

/// Whether a service sign-in was made for a different system than the one playing: an account
/// is added to one system at a time, so the other system's speakers don't know it.
fn is_other_system(account_household: &str, playing_household: Option<&str>) -> bool {
    !account_household.is_empty() && playing_household.is_some_and(|h| !h.is_empty() && h != account_household)
}

/// Try a connected service end to end without playing anything: home, a search and the account number.
fn check_service(b: &Backend, sid: u32) -> String {
    let (acc, ips) = {
        let s = b.lock();
        (s.config.account(sid).cloned(), s.household().map(|h| h.rooms.iter().map(|r| r.ip.clone()).collect::<Vec<_>>()).unwrap_or_default())
    };
    let Some(acc) = acc else { return crate::t!("Not connected").to_string() };
    let mut parts = vec![];
    let mut failed = false;
    match crate::sources::smapi::browse(&acc, "root") {
        Ok(v) => parts.push(crate::tn!(v.len(), "Browsing works (1 section)", "Browsing works ({n} sections)")),
        Err(e) => {
            failed = true;
            parts.push(crate::t!("Browsing failed: {error}", error = e));
        }
    }
    match crate::sources::smapi::search(&acc, "love") {
        Ok(v) => parts.push(crate::tn!(v.len(), "search works (1 result)", "search works ({n} results)")),
        Err(e) => {
            failed = true;
            parts.push(crate::t!("search failed: {error}", error = e));
        }
    }
    match ips.iter().find_map(|ip| speaker::account_number(ip, sid)) {
        Some(sn) => {
            parts.push(crate::t!("plays with account {n} (found on your system)", n = sn));
            let mut s = b.lock();
            if let Some(a) = s.config.accounts.iter_mut().find(|a| a.sid == sid) {
                a.sn = sn;
            }
        }
        None => parts.push(crate::t!("account {n} (a guess: save one of its songs or playlists to Favorites in the speaker maker's app to confirm)", n = acc.sn.max(1))),
    }
    save_renewed(b);
    let cfg = b.lock().config.clone();
    let _ = cfg.save();
    // A leading "!" tells the page to show it as a problem.
    format!("{}{}", if failed { "!" } else { "" }, parts.join(" · "))
}

/// The note shown after starting something.
pub fn played(how: PlayHow, title: &str) -> String {
    match how {
        PlayHow::Now | PlayHow::Replace => crate::t!("Playing {title}", title = title),
        PlayHow::Next => crate::t!("Playing next: {title}", title = title),
        PlayHow::End => crate::t!("Added to queue: {title}", title = title),
    }
}

fn need(o: Option<String>, what: &str) -> Result<String, String> {
    o.ok_or_else(|| crate::t!("{what} isn't available right now", what = crate::i18n::tr(what)))
}

/// Browse the speakers' library, asking the next room if one doesn't answer (up to four rooms).
fn browse_any(ips: &[String], id: &str) -> Result<Vec<crate::model::Item>, String> {
    let mut last = String::new();
    for ip in ips.iter().take(4) {
        match speaker::browse(ip, id) {
            Ok(items) => return Ok(items),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn run_live(b: &Backend, ctx: &Waker, cmd: Cmd) -> Result<(), String> {
    let coord = |g: &str| need(b.lock().coordinator_ip(g), n_!("That room"));
    let room_ip = |r: &str| need(b.lock().room_ip(r), n_!("That speaker"));
    match cmd {
        // Finding speakers can take a while; do it beside the worker so browsing isn't held up.
        Cmd::Discover => {
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || {
                if let Err(e) = discover(&b2, &ctx2) {
                    b2.lock().toast(e, true);
                }
                ctx2.request_repaint();
            });
            Ok(())
        }
        Cmd::QuickStart => {
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || {
                if let Err(e) = quick_start(&b2, &ctx2) {
                    b2.lock().toast(e, true);
                }
                ctx2.request_repaint();
            });
            Ok(())
        }
        Cmd::AddManual(ip) => {
            {
                let mut s = b.lock();
                if !s.manual_ips.contains(&ip) {
                    s.manual_ips.push(ip);
                }
            }
            discover(b, ctx)
        }
        Cmd::UseDemo => {
            let mut s = b.lock();
            demo::load(&mut s);
            // The demo's pretend Cast devices, if they are switched on.
            crate::cast_play::refresh(&mut s);
            Ok(())
        }
        Cmd::Play(g) => speaker::play(&coord(&g)?).and_then(|_| refresh_group(b, &g)),
        Cmd::Pause(g) => speaker::pause(&coord(&g)?).and_then(|_| refresh_group(b, &g)),
        Cmd::Next(g) => nothing_to_skip_to(speaker::next(&coord(&g)?)).and_then(|_| refresh_group(b, &g)),
        Cmd::Previous(g) => nothing_to_skip_to(speaker::previous(&coord(&g)?)).and_then(|_| refresh_group(b, &g)),
        Cmd::Seek(g, p) => speaker::seek(&coord(&g)?, p),
        Cmd::SetPlayMode(g, sh, rp) => speaker::set_play_mode(&coord(&g)?, play_mode(sh, rp)),
        Cmd::SetCrossfade(g, on) => speaker::set_crossfade(&coord(&g)?, on),
        Cmd::GroupVolume(g, v) => speaker::set_group_volume(&coord(&g)?, v),
        Cmd::GroupMute(g, m) => speaker::set_group_mute(&coord(&g)?, m),
        Cmd::RoomVolume(r, v) => speaker::set_volume(&room_ip(&r)?, v),
        Cmd::RoomMute(r, m) => speaker::set_mute(&room_ip(&r)?, m),
        Cmd::Browse(id) => {
            let ips = b.lock().room_ips();
            need(ips.first().cloned(), n_!("Your music library"))?;
            let b2 = b.clone();
            let ctx = ctx.clone();
            thread::spawn(move || {
                let result = match browse_any(&ips, &id) {
                    Ok(mut items) => {
                        crate::sources::memory::enrich(&mut items);
                        Browse::Ready(items)
                    }
                    Err(e) => Browse::Failed(e),
                };
                b2.lock().browse.insert(id, result);
                ctx.request_repaint();
            });
            Ok(())
        }
        Cmd::Search(_) => Ok(()),
        Cmd::PlayItems(g, items, how, title) => {
            let ip = coord(&g)?;
            let items: Vec<Item> = items.into_iter().map(|i| adapt_for_system(b, &g, i)).collect();
            crate::sources::memory::remember(&items);
            speaker::enqueue_many(&ip, &g, &items, how)?;
            b.lock().toast(played(how, &title), false);
            refresh_group(b, &g)?;
            load_queue(b, &g)
        }
        Cmd::AddFolder(_)
        | Cmd::RemoveFolder(_)
        | Cmd::Rescan
        | Cmd::AddStation(_)
        | Cmd::RemoveStation(_)
        | Cmd::Subscribe(_)
        | Cmd::Unsubscribe(_)
        | Cmd::SetService(..)
        | Cmd::HideService(..)
        | Cmd::ConnectService(_)
        | Cmd::Reconnect
        | Cmd::GroupRooms(_)
        | Cmd::SaveGroup(..)
        | Cmd::DeleteGroup(_)
        | Cmd::SaveScene(..)
        | Cmd::DeleteScene(_)
        | Cmd::ApplyScene(_)
        | Cmd::ApplySceneLayout(_)
        | Cmd::CancelLink
        | Cmd::DisconnectService(_)
        | Cmd::SetAccountNumber(..)
        | Cmd::SetLanguage(_)
        | Cmd::SetMcp(_)
        | Cmd::SetFrame(_)
        | Cmd::SetVolumeLimits(_)
        | Cmd::PlayFiles(..)
        | Cmd::CheckService(_)
        | Cmd::LinkGroups(..)
        | Cmd::MovePlayback(..)
        | Cmd::MoveItem(..)
        | Cmd::SetStartMode(..)
        | Cmd::RenameSystem(..)
        | Cmd::Unlink(_)
        | Cmd::CheckUpdates(_)
        | Cmd::InstallUpdate(_)
        | Cmd::SetTheme(_)
        | Cmd::SetContrast(_)
        | Cmd::SetMenuBar(..)
        | Cmd::SetEvents(_)
        | Cmd::CheckS2(_)
        | Cmd::Diagnose
        | Cmd::CheckConnections
        | Cmd::SetVersionCheck(_)
        | Cmd::SetLyrics(_)
        | Cmd::SetShareMusic(_)
        | Cmd::ScanRange(_)
        | Cmd::SetLookUpYears(_)
        | Cmd::LookUpYears(_)
        | Cmd::SetProbeStreams(_)
        | Cmd::SetLocalPlay(_)
        | Cmd::SetCastPlay(_)
        | Cmd::SetShowEverything(_)
        | Cmd::ProbeStream(_)
        | Cmd::SetVolumeStep(_)
        | Cmd::SetFeature(..)
        | Cmd::ForgetSystem(_)
        | Cmd::LoadLyrics(..)
        | Cmd::CheckVersionNow
        | Cmd::DownloadUpdate
        | Cmd::SetHistory(_)
        | Cmd::ClearHistory
        | Cmd::MarkEpisode(..)
        | Cmd::MoveGroup(..)
        | Cmd::SaveBackup(..)
        | Cmd::ReadBackup(_)
        | Cmd::RestoreBackup(..)
        | Cmd::RestoreBackupTo(..)
        | Cmd::PreviewSync(..)
        | Cmd::ApplySync(..)
        | Cmd::DismissSync
        | Cmd::ExportPlaylist(..)
        | Cmd::DismissBackup => Ok(()),
        Cmd::PlayItem(g, item, how) => {
            let ip = coord(&g)?;
            let episode = crate::sources::progress::is_episode(&item).then(|| item.clone());
            let item = adapt_for_system(b, &g, item);
            crate::sources::memory::remember(std::slice::from_ref(&item));
            match service_of(&item.uri) {
                Some(sid) if b.lock().config.account(sid).is_some() => play_from_service(b, &ip, &g, item.clone(), how, sid)?,
                _ => speaker::play_item(&ip, &g, &item, how).map_err(|e| explain_refusal(b, &item, e))?,
            }
            if let Some(sid) = service_of(&item.uri) {
                record_service_play(b, &g, sid);
            }
            b.lock().toast(played(how, &item.title), false);
            if let Some(ep) = episode {
                episode_started(b, &g, &ip, &ep);
            }
            refresh_group(b, &g)?;
            load_queue(b, &g)
        }
        Cmd::LoadQueue(g) => load_queue(b, &g),
        Cmd::PlayQueueIndex(g, i) => {
            speaker::play_queue_index(&coord(&g)?, &g, i)?;
            refresh_group(b, &g)
        }
        Cmd::RemoveFromQueue(g, i) => {
            speaker::remove_from_queue(&coord(&g)?, i)?;
            load_queue(b, &g)
        }
        Cmd::RemoveRangeFromQueue(g, i, n) => {
            speaker::remove_range_from_queue(&coord(&g)?, i, n)?;
            load_queue(b, &g)
        }
        Cmd::MoveInQueue(g, from, to) => {
            speaker::move_in_queue(&coord(&g)?, from, to)?;
            load_queue(b, &g)
        }
        Cmd::ClearQueue(g) => {
            speaker::clear_queue(&coord(&g)?)?;
            load_queue(b, &g)?;
            refresh_group(b, &g)
        }
        Cmd::AddFavorite(g, item) => {
            let ip = need(b.lock().any_ip(), n_!("Favorites"))?;
            let item = match &g {
                Some(g) => adapt_for_system(b, g, item),
                None => item,
            };
            crate::sources::memory::remember(std::slice::from_ref(&item));
            speaker::add_favorite(&ip, &item)?;
            {
                let mut s = b.lock();
                s.browse.remove("FV:2");
                s.toast(crate::t!("Added “{title}” to Favorites", title = item.title), false);
            }
            Ok(())
        }
        Cmd::RemoveFavorite(id, title) => {
            let ip = need(b.lock().any_ip(), n_!("Favorites"))?;
            speaker::remove_favorite(&ip, &id)?;
            let mut s = b.lock();
            s.browse.remove("FV:2");
            s.toast(crate::t!("Removed “{title}” from Favorites", title = title), false);
            Ok(())
        }
        Cmd::SaveQueue(g, title) => {
            speaker::save_queue(&coord(&g)?, &title)?;
            b.lock().browse.remove("SQ:");
            b.lock().toast(crate::t!("Saved playlist “{title}”", title = title), false);
            Ok(())
        }
        Cmd::SetGroupMembers(g, wanted) => {
            let current = b.lock().find_group(&g).map(|(_, gr)| gr.members.clone()).unwrap_or_default();
            for m in wanted.iter().filter(|m| !current.contains(m)) {
                speaker::join(&room_ip(m)?, &g)?;
            }
            for m in current.iter().filter(|m| !wanted.contains(m) && **m != g) {
                speaker::leave(&room_ip(m)?)?;
            }
            thread::sleep(Duration::from_millis(600));
            refresh_topology(b)
        }
        Cmd::LineIn(g, src) => speaker::play_line_in(&coord(&g)?, &src).and_then(|_| refresh_group(b, &g)),
        Cmd::Tv(g, src) => speaker::play_tv(&coord(&g)?, &src).and_then(|_| refresh_group(b, &g)),
        Cmd::SleepTimer(g, m) => speaker::sleep_timer(&coord(&g)?, m),
        Cmd::SnoozeAlarm(g, m) => {
            let ip = coord(&g)?;
            if !speaker::alarm_is_ringing(&ip) {
                return Err(crate::t!("No alarm is ringing in that room right now").into());
            }
            speaker::snooze_alarm(&ip, m)?;
            if let Some(gr) = b.lock().group_mut(&g) {
                gr.alarm_ringing = false;
            }
            refresh_group(b, &g)
        }
        Cmd::LoadRoomSettings(r) => {
            let model = b.lock().find_room(&r).map(|(_, room)| room.model.clone()).unwrap_or_default();
            let st = speaker::room_settings(&room_ip(&r)?, &r, &model)?;
            if let Some(room) = b.lock().room_mut(&r) {
                room.settings = Some(st);
            }
            Ok(())
        }
        Cmd::SetBass(r, v) => speaker::set_bass(&room_ip(&r)?, v),
        Cmd::SetBalance(r, v) => speaker::set_balance(&room_ip(&r)?, v),
        Cmd::SetTreble(r, v) => speaker::set_treble(&room_ip(&r)?, v),
        Cmd::SetLoudness(r, v) => speaker::set_loudness(&room_ip(&r)?, v),
        Cmd::SetNight(r, v) => speaker::set_eq(&room_ip(&r)?, "NightMode", v),
        Cmd::SetSpeech(r, v) => speaker::set_eq(&room_ip(&r)?, "DialogLevel", v),
        Cmd::SetStatusLight(r, v) => speaker::set_led(&room_ip(&r)?, v),
        Cmd::SetSound(r, kind, v) => speaker::set_sound(&room_ip(&r)?, kind, v),
        Cmd::Identify(r) => speaker::identify(&room_ip(&r)?),
        Cmd::LoadLayout => {
            let ip = need(b.lock().household().and_then(|h| h.rooms.first().map(|r| r.ip.clone())), n_!("Speaker setup"))?;
            let layout = speaker::read_layout(&ip)?;
            b.lock().layout = Some(layout);
            // The other systems too, so Settings can show how each is set up. A system that doesn't answer is skipped.
            let others: Vec<(String, String)> = {
                let s = b.lock();
                s.households.iter().enumerate().filter(|(i, _)| *i != s.active).filter_map(|(_, h)| h.rooms.first().map(|r| (h.id.clone(), r.ip.clone()))).collect()
            };
            for (id, ip) in others {
                if let Ok(l) = speaker::read_layout(&ip) {
                    b.lock().other_layouts.insert(id, l);
                }
            }
            Ok(())
        }
        Cmd::CreatePair(left, right) => {
            let ip = room_ip(&left)?;
            settle_then(|| speaker::create_pair(&ip, &left, &right))?;
            after_layout_change(b)
        }
        Cmd::SplitPair(left) => {
            let ip = room_ip(&left)?;
            let map = need(b.lock().layout.as_ref().and_then(|l| l.pairs.iter().find(|p| p.left == left).map(|p| p.map.clone())), n_!("That stereo pair"))?;
            settle_then(|| speaker::split_pair(&ip, &map))?;
            after_layout_change(b)
        }
        Cmd::AddSatellites(bar, add) => {
            let ip = room_ip(&bar)?;
            let current = b.lock().layout.as_ref().and_then(|l| l.set_for(&bar).map(|h| h.map.clone())).unwrap_or_default();
            let map = crate::layout::set_map(&bar, &current, &add);
            settle_then(|| speaker::add_satellites(&ip, &map))?;
            after_layout_change(b)
        }
        Cmd::RemoveSatellites(bar, rooms) => {
            let ip = room_ip(&bar)?;
            for r in &rooms {
                settle_then(|| speaker::remove_satellite(&ip, r))?;
            }
            after_layout_change(b)
        }
        Cmd::Rename(r, name) => {
            speaker::rename(&room_ip(&r)?, &name)?;
            if let Some(room) = b.lock().room_mut(&r) {
                room.name = name;
            }
            Ok(())
        }
        Cmd::LoadAlarms => {
            let ip = need(b.lock().any_ip(), n_!("Alarms"))?;
            load_alarms(b, &ip)
        }
        Cmd::SaveAlarm(a) => {
            let ip = need(b.lock().any_ip(), n_!("Alarms"))?;
            // A fading alarm is kept on the speaker at its quiet starting volume; Roomtone
            // remembers the volume it should reach and raises it when it rings.
            let mut on_speaker = a.clone();
            if crate::model::fades(&a) {
                on_speaker.volume = crate::model::fade_start(a.volume);
            }
            let id = speaker::save_alarm(&ip, &on_speaker)?;
            remember_fade(b, &id, &a);
            load_alarms(b, &ip)
        }
        Cmd::StartTimer(room, minutes, volume) => {
            let ip = need(b.lock().any_ip(), n_!("Alarms"))?;
            // Alarms ring by the speaker's own clock, so count from that, not from this computer's.
            let now = speaker::local_time_now(&ip).ok_or_else(|| crate::t!("Couldn't read the time from the speakers"))?;
            let alarm = timer_alarm(now, minutes, &room, volume);
            let id = speaker::save_alarm(&ip, &alarm)?;
            if !id.is_empty() {
                let mut s = b.lock();
                let household = s.household().map(|h| h.id.clone()).unwrap_or_default();
                s.config.alarm_timers.push(crate::config::AlarmTimer { household, id, due: unix_now() + minutes as u64 * 60 });
                let cfg = s.config.clone();
                drop(s);
                let _ = cfg.save();
            }
            load_alarms(b, &ip)
        }
        Cmd::CancelTimer(id) => {
            let ip = need(b.lock().any_ip(), n_!("Alarms"))?;
            speaker::delete_alarm(&ip, &id)?;
            forget_timer(b, &id);
            load_alarms(b, &ip)
        }
        Cmd::DeleteAlarm(id) => {
            let ip = need(b.lock().any_ip(), n_!("Alarms"))?;
            speaker::delete_alarm(&ip, &id)?;
            forget_fade(b, &id);
            load_alarms(b, &ip)
        }
    }
}

/// Note that alarm `id` (just saved as `alarm`) fades in, or that it no longer does.
fn remember_fade(b: &Backend, id: &str, alarm: &Alarm) {
    if id.is_empty() {
        return;
    }
    let mut s = b.lock();
    let household = s.household().map(|h| h.id.clone()).unwrap_or_default();
    s.config.alarm_fades.retain(|f| !(f.household == household && f.id == id));
    if crate::model::fades(alarm) {
        s.config.alarm_fades.push(crate::config::AlarmFade { household, id: id.to_string(), minutes: alarm.fade_min, volume: alarm.volume });
    }
    let cfg = s.config.clone();
    drop(s);
    let _ = cfg.save();
}

/// Forget that alarm `id` fades in (it is gone).
fn forget_fade(b: &Backend, id: &str) {
    let mut s = b.lock();
    let household = s.household().map(|h| h.id.clone()).unwrap_or_default();
    let before = s.config.alarm_fades.len();
    s.config.alarm_fades.retain(|f| !(f.household == household && f.id == id));
    if s.config.alarm_fades.len() != before {
        let cfg = s.config.clone();
        drop(s);
        let _ = cfg.save();
    }
}

/// Put what Roomtone remembers about fading back onto the alarms read from the speakers: the
/// volume they rise to, and how long it takes. An alarm whose volume was changed somewhere else
/// since (so it no longer sits at the quiet start) is taken at its word and stops fading.
fn apply_fades(b: &Backend, list: &mut [Alarm]) {
    let mut s = b.lock();
    let household = s.household().map(|h| h.id.clone()).unwrap_or_default();
    let before = s.config.alarm_fades.len();
    s.config.alarm_fades.retain(|f| f.household != household || list.iter().any(|a| a.id == f.id && a.volume == crate::model::fade_start(f.volume)));
    for a in list.iter_mut() {
        if let Some(f) = s.config.alarm_fades.iter().find(|f| f.household == household && f.id == a.id) {
            a.fade_min = f.minutes;
            a.volume = f.volume;
        }
    }
    if s.config.alarm_fades.len() != before {
        let cfg = s.config.clone();
        drop(s);
        let _ = cfg.save();
    }
}

/// After the speakers have been bonded or split: look at the rooms and the layout again.
/// A speaker that has just changed how it is set up refuses the next change for a while (seen on a
/// Beam, 2026-12-22: adding a rear speaker 8 s after removing one got HTTP 500, code 800; 20 s later
/// the same request worked). Try again every few seconds for about half a minute before giving up.
const SETTLE_TRIES: u32 = 8;
const SETTLE_PAUSE: Duration = Duration::from_secs(4);

fn settle_then(act: impl FnMut() -> Result<(), String>) -> Result<(), String> {
    retry_while_settling(SETTLE_TRIES, SETTLE_PAUSE, act)
}

/// Run `act`, asking again after `pause` while the speaker answers HTTP 500 (up to `tries` times in
/// all). Any other error, or the last one, is returned as it came.
fn retry_while_settling(tries: u32, pause: Duration, mut act: impl FnMut() -> Result<(), String>) -> Result<(), String> {
    let mut n = 1;
    loop {
        match act() {
            Err(e) if n < tries && e.contains("HTTP 500") => {
                n += 1;
                thread::sleep(pause);
            }
            other => return other,
        }
    }
}

fn after_layout_change(b: &Backend) -> Result<(), String> {
    thread::sleep(Duration::from_millis(1500));
    refresh_topology(b)?;
    let ip = b.lock().household().and_then(|h| h.rooms.first().map(|r| r.ip.clone()));
    if let Some(ip) = ip {
        let layout = speaker::read_layout(&ip)?;
        b.lock().layout = Some(layout);
    }
    Ok(())
}

/// Start a scene on its own thread: it is a run of ordinary commands that each wait for the
/// speakers, so it can't run on the worker itself. `with_layout` also makes the scene's speaker
/// layout, which the window asks for only after the person has confirmed it.
fn apply_scene_in_background(b: &Backend, ctx: &Waker, name: String, with_layout: bool) -> Result<Option<Cmd>, String> {
    let scene = b.lock().config.scenes.iter().find(|x| x.name.eq_ignore_ascii_case(&name)).cloned();
    let Some(scene) = scene else { return Err(crate::t!("There's no scene called “{name}”", name = name).to_string()) };
    let (b2, ctx2) = (b.clone(), ctx.clone());
    thread::spawn(move || {
        let result = crate::scene::apply(&b2, &scene, with_layout);
        let mut s = b2.lock();
        match result {
            Ok(_) => s.toast(crate::t!("Scene “{name}” is on", name = scene.name), false),
            Err(e) => s.toast(crate::t!("Scene “{name}” stopped: {error}", name = scene.name, error = e), true),
        }
        drop(s);
        ctx2.request_repaint();
    });
    Ok(None)
}

/// Seconds since 1970 by this computer's clock.
fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// How long after a timer was due it is left on the speaker before Roomtone removes it.
const TIMER_GRACE_SECS: u64 = 300;

/// The one-time chime alarm for a timer of `minutes` in `room`, given the speaker's clock `now`
/// (hour, minute, second). Alarms ring on a whole minute, so it rings at the nearest minute to
/// `minutes` away, and never less than 20 seconds from now.
pub fn timer_alarm(now: (u32, u32, u32), minutes: u32, room: &str, volume: u8) -> Alarm {
    let now_secs = now.0 * 3600 + now.1 * 60 + now.2;
    let mut target = (now_secs + minutes.max(1) * 60 + 30) / 60;
    if target * 60 < now_secs + 20 {
        target += 1;
    }
    let target = target % (24 * 60);
    Alarm {
        hour: target / 60,
        minute: target % 60,
        duration_min: 1,
        recurrence: "ONCE".into(),
        enabled: true,
        room_uuid: room.to_string(),
        program_uri: "x-rincon-buzzer:0".into(),
        program_name: n_!("Chime").into(),
        play_mode: "NORMAL".into(),
        volume,
        ..Default::default()
    }
}

/// Forget a timer (it was cancelled or is gone).
fn forget_timer(b: &Backend, id: &str) {
    let mut s = b.lock();
    let household = s.household().map(|h| h.id.clone()).unwrap_or_default();
    let before = s.config.alarm_timers.len();
    s.config.alarm_timers.retain(|t| !(t.household == household && t.id == id));
    if s.config.alarm_timers.len() != before {
        let cfg = s.config.clone();
        drop(s);
        let _ = cfg.save();
    }
}

/// What to do about a timer: forget it (its alarm is gone, or was turned into a normal one), or
/// delete its alarm from the speaker and then forget it (it was due a while ago).
#[derive(Debug, PartialEq)]
enum TimerStep {
    Forget(String),
    Delete(String),
}

/// Decide, for the timers of one system, which to tidy away given the alarms it has now.
fn timer_steps(timers: &[crate::config::AlarmTimer], alarms: &[Alarm], now: u64) -> Vec<TimerStep> {
    let mut steps = vec![];
    for t in timers {
        match alarms.iter().find(|a| a.id == t.id) {
            None => steps.push(TimerStep::Forget(t.id.clone())),
            Some(a) if now > t.due + TIMER_GRACE_SECS => {
                // Only a one-time alarm is ever deleted; one that was changed into a normal alarm is left alone.
                steps.push(if a.recurrence == "ONCE" { TimerStep::Delete(t.id.clone()) } else { TimerStep::Forget(t.id.clone()) });
            }
            Some(_) => {}
        }
    }
    steps
}

/// Timers whose alarm has gone, or that were due a while ago, are tidied away.
fn tidy_timers(b: &Backend, ip: &str, list: &mut Vec<Alarm>) {
    let mine: Vec<crate::config::AlarmTimer> = {
        let s = b.lock();
        let h = s.household().map(|h| h.id.clone()).unwrap_or_default();
        s.config.alarm_timers.iter().filter(|t| t.household == h).cloned().collect()
    };
    for step in timer_steps(&mine, list, unix_now()) {
        match step {
            TimerStep::Forget(id) => forget_timer(b, &id),
            TimerStep::Delete(id) => {
                if speaker::delete_alarm(ip, &id).is_ok() {
                    list.retain(|a| a.id != id);
                    forget_timer(b, &id);
                }
            }
        }
    }
}

/// Read the system's alarms, and whether it has a time zone (without one they never ring).
fn load_alarms(b: &Backend, ip: &str) -> Result<(), String> {
    let mut list = speaker::alarms(ip)?;
    tidy_timers(b, ip, &mut list);
    apply_fades(b, &mut list);
    let unset = speaker::time_zone_is_set(ip) == Some(false);
    let mut s = b.lock();
    s.alarms = Some(list);
    s.alarms_zone_unset = unset;
    Ok(())
}

/// Work that doesn't depend on the speakers: settings, other music sources and search.
/// Returns the command to pass on to the speakers (or demo), if any.
/// The play-mode change the person asked for when this kind of thing is started, if it isn't already so.
fn start_mode_for(b: &Backend, group: &str, item: &Item) -> Option<Cmd> {
    let s = b.lock();
    let (_, g) = s.find_group(group)?;
    play_mode_for_start(&s.config.start_modes, item, g.shuffle, g.repeat).map(|(sh, rp)| Cmd::SetPlayMode(group.to_string(), sh, rp))
}

/// The shuffle and repeat to set before starting `item`, when the person chose one for its kind and the room isn't already so.
fn play_mode_for_start(modes: &std::collections::HashMap<String, String>, item: &Item, shuffle: bool, repeat: Repeat) -> Option<(bool, Repeat)> {
    let kind = if item.class.contains("playlist") {
        "playlist"
    } else if item.class.contains("musicAlbum") {
        "album"
    } else {
        return None;
    };
    let want = modes.get(kind)?;
    let wanted = want == "shuffle";
    (shuffle != wanted).then_some((wanted, repeat))
}

fn run_common(b: &Backend, ctx: &Waker, cmd: Cmd) -> Result<Option<Cmd>, String> {
    let save = |b: &Backend| {
        let cfg = b.lock().config.clone();
        if let Err(e) = cfg.save() {
            b.lock().toast(crate::t!("Couldn't save settings: {error}", error = e), true);
        }
    };
    match cmd {
        Cmd::PlayFiles(g, paths) => {
            // The music server must be running for the speakers to fetch the songs.
            crate::sources::local::start_server();
            let items = crate::sources::local::add_dropped(&paths);
            if items.is_empty() {
                b.lock().toast(crate::t!("There were no songs to play in what you dropped"), true);
                return Ok(None);
            }
            let title = if items.len() == 1 { items[0].title.clone() } else { crate::t!("{n} songs", n = items.len()) };
            Ok(Some(Cmd::PlayItems(g, items, PlayHow::Now, title)))
        }
        Cmd::MoveGroup(gid, delta) => {
            {
                let mut s = b.lock();
                let Some(h) = s.households.iter().find(|h| h.groups.iter().any(|g| g.id == gid)) else { return Ok(None) };
                if let Some(new_order) = h.order_after_move(&s.config.room_order, &gid, delta) {
                    s.config.room_order = new_order;
                } else {
                    return Ok(None);
                }
            }
            save(b);
            Ok(None)
        }
        Cmd::DismissBackup => {
            let mut s = b.lock();
            s.backup_preview = None;
            s.backup_result = None;
            Ok(None)
        }
        Cmd::SaveBackup(path, sections) => {
            let system = active_system(b);
            let cfg = b.lock().config.clone();
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let (backup, notes) = crate::backup::Backup::build(system.as_ref().map(|s| s as &dyn crate::backup::SystemAccess), &cfg, sections, now);
            let json = backup.to_json()?;
            std::fs::write(&path, json).map_err(|e| crate::t!("Couldn't save the backup: {error}", error = e))?;
            let file = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let counts = backup.summary().counts;
            let mut s = b.lock();
            s.backup_preview = None;
            s.backup_result = Some(BackupResult::Saved { file, counts, notes });
            Ok(None)
        }
        Cmd::ExportPlaylist(playlist, path) => {
            let system = active_system(b).ok_or_else(|| crate::t!("Connect to your speakers first").to_string())?;
            let tracks = system.playlist_tracks(&playlist)?;
            if tracks.is_empty() {
                return Err(crate::t!("“{title}” has no songs to export", title = playlist.title).to_string());
            }
            if crate::csv::is_csv(&path) {
                let text = crate::csv::write(&tracks, &crate::sources::local::path_of_address);
                std::fs::write(&path, text).map_err(|e| crate::t!("Couldn't save the backup: {error}", error = e))?;
                let file = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                b.lock().toast(crate::t!("Saved playlist “{title}” as {file}", title = playlist.title, file = file), false);
                return Ok(None);
            }
            let text = if crate::pls_xspf::is_pls(&path) {
                Some(crate::pls_xspf::write_pls(&tracks, &crate::sources::local::path_of_address))
            } else if crate::pls_xspf::is_xspf(&path) {
                Some(crate::pls_xspf::write_xspf(&playlist.title, &tracks, &crate::sources::local::path_of_address))
            } else if crate::m3u::is_m3u(&path) {
                Some(crate::m3u::write(&playlist.title, &tracks, &crate::sources::local::path_of_address))
            } else {
                None
            };
            if let Some(text) = text {
                std::fs::write(&path, text).map_err(|e| crate::t!("Couldn't save the backup: {error}", error = e))?;
                let file = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                b.lock().toast(crate::t!("Saved playlist “{title}” as {file}", title = playlist.title, file = file), false);
                return Ok(None);
            }
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let backup = crate::backup::Backup {
                roomtone_backup: crate::backup::FORMAT,
                created: now,
                app_version: crate::version::full(),
                system: crate::backup::SystemInfo { generation: crate::backup::SystemAccess::generation(&system), rooms: vec![] },
                sonos_playlists: vec![crate::backup::PlaylistBackup { title: playlist.title.clone(), tracks }],
                ..Default::default()
            };
            std::fs::write(&path, backup.to_json()?).map_err(|e| crate::t!("Couldn't save the backup: {error}", error = e))?;
            let file = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let mut s = b.lock();
            s.toast(crate::t!("Saved playlist “{title}” as {file}", title = playlist.title, file = file), false);
            Ok(None)
        }
        Cmd::ReadBackup(path) => {
            let backup = load_backup_file(&path)?;
            let mut s = b.lock();
            s.backup_result = None;
            s.backup_preview = Some((path, backup.summary()));
            Ok(None)
        }
        Cmd::RestoreBackup(path, sections) => {
            let active = b.lock().household().map(|h| h.id.clone()).unwrap_or_default();
            restore_onto(b, &path, sections, &[active])
        }
        Cmd::RestoreBackupTo(path, sections, targets) => restore_onto(b, &path, sections, &targets),
        Cmd::PreviewSync(ids, sections, from) => sync_systems(b, &ids, sections, from.as_deref(), true),
        Cmd::ApplySync(ids, sections, from) => sync_systems(b, &ids, sections, from.as_deref(), false),
        Cmd::DismissSync => {
            let mut s = b.lock();
            s.sync_preview = None;
            s.sync_result = None;
            Ok(None)
        }
        Cmd::MarkEpisode(item, played) => {
            crate::sources::progress::mark(&item, played);
            let text = if played { crate::t!("Marked “{title}” as played", title = item.title) } else { crate::t!("Marked “{title}” as not played", title = item.title) };
            b.lock().toast(text, false);
            Ok(None)
        }
        Cmd::Browse(id) if id.starts_with("ARTIST:") => {
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || {
                let name = id.trim_start_matches("ARTIST:").to_string();
                let items = artist_everywhere(&b2, &name);
                let state = if items.is_empty() { Browse::Ready(vec![]) } else { Browse::Ready(items) };
                b2.lock().browse.insert(id, state);
                ctx2.request_repaint();
            });
            Ok(None)
        }
        Cmd::PlayItem(g, item, how) if item.id.starts_with("ARTIST:") => {
            let name = item.id.trim_start_matches("ARTIST:").to_string();
            let (cfg, demo_mode) = {
                let s = b.lock();
                (s.config.clone(), s.phase == Phase::Demo)
            };
            let mut tracks = vec![];
            for it in artist_everywhere(b, &name) {
                if demo_mode && it.uri.starts_with("demo-") && it.is_container {
                    tracks.extend(demo::tracks_for(&it));
                } else if !it.uri.is_empty() {
                    tracks.push(it);
                } else if let Ok(more) = crate::sources::tracks_for(&it, &cfg) {
                    tracks.extend(more);
                }
            }
            if tracks.is_empty() {
                return Err(crate::t!("Nothing to play by {artist}", artist = name));
            }
            Ok(Some(Cmd::PlayItems(g, tracks, how, item.title)))
        }
        Cmd::Browse(id) if id.starts_with("FVSVC:") => {
            let sid: u32 = id.trim_start_matches("FVSVC:").parse().unwrap_or(0);
            let (demo_mode, ip) = {
                let s = b.lock();
                (s.phase == Phase::Demo, s.any_ip())
            };
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || {
                let all = if demo_mode {
                    Ok(demo::browse("FV:2"))
                } else {
                    match &ip {
                        Some(ip) => speaker::browse(ip, "FV:2"),
                        None => Ok(vec![]),
                    }
                };
                let result = match all {
                    Ok(v) => Browse::Ready(v.into_iter().filter(|i| crate::sources::from_service(i, sid)).collect()),
                    Err(e) => Browse::Failed(e),
                };
                b2.lock().browse.insert(id, result);
                ctx2.request_repaint();
            });
            Ok(None)
        }
        Cmd::Browse(id) if crate::sources::is_source_id(&id) => {
            let cfg = b.lock().config.clone();
            let b2 = b.clone();
            let ctx = ctx.clone();
            thread::spawn(move || {
                let result = match crate::sources::browse(&id, &cfg) {
                    Ok(items) => Browse::Ready(items),
                    Err(e) => Browse::Failed(e),
                };
                save_renewed(&b2);
                b2.lock().browse.insert(id, result);
                ctx.request_repaint();
            });
            Ok(None)
        }
        Cmd::Search(term) => {
            search_everywhere(b, ctx, term);
            Ok(None)
        }
        Cmd::PlayItem(g, item, how) if crate::sources::is_source_id(&item.id) && item.is_container && !(item.id.starts_with("SVC:") && !item.uri.is_empty()) => {
            let cfg = b.lock().config.clone();
            let tracks = crate::sources::tracks_for(&item, &cfg)?;
            if tracks.is_empty() {
                return Err(crate::t!("“{title}” has nothing playable", title = item.title));
            }
            Ok(Some(Cmd::PlayItems(g, tracks, how, item.title)))
        }
        Cmd::AddFolder(path) => {
            {
                let mut s = b.lock();
                if s.config.folders.contains(&path) {
                    return Ok(None);
                }
                s.config.folders.push(path);
                if !s.config.service_on("local") {
                    s.config.services.push("local".into());
                }
            }
            save(b);
            rescan(b, ctx);
            Ok(None)
        }
        Cmd::RemoveFolder(path) => {
            b.lock().config.folders.retain(|f| f != &path);
            save(b);
            rescan(b, ctx);
            Ok(None)
        }
        Cmd::Rescan => {
            rescan(b, ctx);
            Ok(None)
        }
        Cmd::AddStation(mut st) => {
            st.url = crate::sources::radio::resolve_stream(st.url.trim());
            if st.name.trim().is_empty() {
                st.name = st.url.trim_start_matches("https://").trim_start_matches("http://").split('/').next().unwrap_or("Station").to_string();
            }
            {
                let mut s = b.lock();
                s.config.stations.retain(|x| x.url != st.url);
                let name = st.name.clone();
                s.config.stations.push(st);
                s.browse.remove("RADIO:MINE");
                s.toast(crate::t!("Added “{title}” to My stations", title = name), false);
            }
            save(b);
            Ok(None)
        }
        Cmd::RemoveStation(url) => {
            {
                let mut s = b.lock();
                s.config.stations.retain(|x| x.url != url);
                s.browse.remove("RADIO:MINE");
            }
            save(b);
            Ok(None)
        }
        Cmd::Subscribe(p) => {
            {
                let mut s = b.lock();
                if !s.config.podcasts.iter().any(|x| x.feed == p.feed) {
                    s.toast(crate::t!("Subscribed to “{title}”", title = p.title), false);
                    s.config.podcasts.push(p);
                }
                s.browse.remove("POD:SUBS");
            }
            save(b);
            Ok(None)
        }
        Cmd::Unsubscribe(feed) => {
            {
                let mut s = b.lock();
                s.config.podcasts.retain(|x| x.feed != feed);
                s.browse.remove("POD:SUBS");
            }
            save(b);
            Ok(None)
        }
        Cmd::ConnectService(sid) => {
            connect_service(b, ctx, sid)?;
            Ok(None)
        }
        Cmd::AddFavorite(_, item) if !item.can_favorite() => {
            if !item.can_keep_in_app() {
                return Err(crate::t!("“{title}” can't be a favorite", title = item.title));
            }
            {
                let mut s = b.lock();
                if !s.config.favorites.iter().any(|f| f.id == item.id) {
                    let mut fav = item.clone();
                    if fav.description.is_empty() {
                        fav.description = crate::t!("{kind} · kept in this app", kind = kind_label(&fav.class));
                    }
                    s.config.favorites.push(fav);
                }
                s.toast(crate::t!("Added “{title}” to Favorites", title = item.title), false);
            }
            save(b);
            Ok(None)
        }
        Cmd::RemoveFavorite(id, title) if !id.starts_with("FV:2/") => {
            {
                let mut s = b.lock();
                s.config.favorites.retain(|f| f.id != id);
                s.toast(crate::t!("Removed “{title}” from Favorites", title = title), false);
            }
            save(b);
            Ok(None)
        }
        Cmd::SaveGroup(old, group) => {
            {
                let mut s = b.lock();
                let replace = old.unwrap_or_else(|| group.name.clone());
                s.config.groups.retain(|g| g.name != replace && g.name != group.name);
                s.toast(crate::t!("Saved group “{name}”", name = group.name), false);
                s.config.groups.push(group);
                s.config.groups.sort_by_key(|g| g.name.to_lowercase());
            }
            save(b);
            Ok(None)
        }
        Cmd::DeleteGroup(name) => {
            {
                let mut s = b.lock();
                s.config.groups.retain(|g| g.name != name);
                s.toast(crate::t!("Deleted group “{name}”", name = name), false);
            }
            save(b);
            Ok(None)
        }
        Cmd::SaveScene(old, scene) => {
            {
                let mut s = b.lock();
                let replace = old.unwrap_or_else(|| scene.name.clone());
                s.config.scenes.retain(|x| x.name != replace && x.name != scene.name);
                s.toast(crate::t!("Saved scene “{name}”", name = scene.name), false);
                s.config.scenes.push(scene);
                s.config.scenes.sort_by_key(|x| x.name.to_lowercase());
            }
            save(b);
            Ok(None)
        }
        Cmd::DeleteScene(name) => {
            {
                let mut s = b.lock();
                s.config.scenes.retain(|x| x.name != name);
                s.toast(crate::t!("Deleted scene “{name}”", name = name), false);
            }
            save(b);
            Ok(None)
        }
        Cmd::ApplyScene(name) => apply_scene_in_background(b, ctx, name, false),
        Cmd::ApplySceneLayout(name) => apply_scene_in_background(b, ctx, name, true),
        Cmd::GroupRooms(rooms) => {
            // Lead with a room that already leads a group, preferring one that's playing.
            let lead = {
                let s = b.lock();
                let leads: Vec<&Group> = s.households.iter().flat_map(|h| h.groups.iter()).filter(|g| rooms.contains(&g.coordinator)).collect();
                leads.iter().find(|g| g.now.transport == Transport::Playing).or(leads.first()).map(|g| g.coordinator.clone())
            };
            let lead = match lead {
                Some(l) => l,
                None => {
                    // None of these rooms leads a group yet: take the first out of its group.
                    let first = rooms.first().cloned().ok_or(crate::t!("No rooms in that group"))?;
                    let mut out = Ok(Some(Cmd::SetGroupMembers(first.clone(), rooms.clone())));
                    let current = b.lock().households.iter().flat_map(|h| h.groups.iter()).find(|g| g.members.contains(&first)).map(|g| (g.id.clone(), g.members.clone()));
                    if let Some((gid, members)) = current {
                        let rest: Vec<String> = members.into_iter().filter(|m| m != &first).collect();
                        let demo_mode = b.lock().phase == Phase::Demo;
                        // Take the address first; the shared state mustn't stay locked while we wait.
                        let first_ip = b.lock().room_ip(&first);
                        if demo_mode {
                            let mut s = b.lock();
                            demo::apply(&mut s, &Cmd::SetGroupMembers(gid, rest));
                        } else if let Some(ip) = first_ip {
                            if let Err(e) = speaker::leave(&ip) {
                                out = Err(e);
                            } else {
                                thread::sleep(Duration::from_millis(600));
                                let _ = refresh_topology(b);
                            }
                        }
                    }
                    return out;
                }
            };
            Ok(Some(Cmd::SetGroupMembers(lead, rooms)))
        }
        Cmd::Reconnect => {
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || reconnect(&b2, &ctx2, true));
            Ok(None)
        }
        Cmd::CancelLink => {
            b.lock().link = None;
            Ok(None)
        }
        Cmd::DisconnectService(sid) => {
            {
                let mut s = b.lock();
                s.config.accounts.retain(|a| a.sid != sid);
                s.browse.retain(|k, _| !k.starts_with(&format!("SVC:{sid}/")) && !k.starts_with(&format!("search:svc:{sid}:")));
            }
            save(b);
            Ok(None)
        }
        Cmd::SetAccountNumber(sid, sn) => {
            {
                let mut s = b.lock();
                if let Some(a) = s.config.accounts.iter_mut().find(|a| a.sid == sid) {
                    a.sn = sn.max(1);
                }
                s.browse.retain(|k, _| !k.starts_with(&format!("SVC:{sid}/")) && !k.starts_with(&format!("search:svc:{sid}:")));
            }
            save(b);
            Ok(None)
        }
        Cmd::CheckUpdates(hid) => {
            {
                let mut s = b.lock();
                // Not while an update is being sent out.
                if matches!(s.updates.get(&hid), Some(UpdateState::Installing(..) | UpdateState::Progress(_))) {
                    return Ok(None);
                }
                s.updates.insert(hid.clone(), UpdateState::Checking);
            }
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || {
                let state = check_updates(&b2, &hid);
                b2.lock().updates.insert(hid, state);
                ctx2.request_repaint();
            });
            Ok(None)
        }
        Cmd::InstallUpdate(hid) => {
            let offer = match b.lock().updates.get(&hid) {
                Some(UpdateState::Available(o)) => o.clone(),
                _ => return Err(crate::t!("Check for updates first.").into()),
            };
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || {
                let state = install_update(&b2, &ctx2, &hid, &offer);
                let following = matches!(state, UpdateState::Progress(_));
                b2.lock().updates.insert(hid.clone(), state);
                ctx2.request_repaint();
                if following {
                    let end = follow_update(&b2, &ctx2, &hid, &offer.version);
                    b2.lock().updates.insert(hid, end);
                    ctx2.request_repaint();
                }
            });
            Ok(None)
        }
        Cmd::LinkGroups(lead, follow) => {
            {
                let mut s = b.lock();
                let home = |g: &str| s.find_group(g).map(|(h, _)| h.id.clone());
                let (hl, hf) = (home(&lead), home(&follow));
                if hl.is_none() || hf.is_none() {
                    return Err(crate::t!("That room isn't available right now").into());
                }
                if hl == hf {
                    return Err(crate::t!("Those rooms are in the same system; group them instead.").into());
                }
                // One link per group, and no chains.
                s.links.retain(|(l, f)| l != &lead && f != &lead && l != &follow && f != &follow);
                s.links.push((lead.clone(), follow.clone()));
                let names = (s.find_group(&lead).map(|(h, g)| h.group_name(g)).unwrap_or_default(), s.find_group(&follow).map(|(h, g)| h.group_name(g)).unwrap_or_default());
                s.toast(crate::t!("{room} now plays along with {lead}", room = names.1, lead = names.0), false);
            }
            let (b2, l2, f2) = (b.clone(), lead.clone(), follow.clone());
            thread::spawn(move || sync_link(&b2, &l2, &f2));
            Ok(None)
        }
        Cmd::RenameSystem(household, name) => {
            let name = crate::model::clean_system_name(&name);
            {
                let mut s = b.lock();
                if !s.households.iter().any(|h| h.id == household) {
                    return Err(crate::t!("That system isn't here any more.").into());
                }
                if name.is_empty() {
                    s.config.system_names.remove(&household);
                } else {
                    s.config.system_names.insert(household, name);
                }
            }
            save(b);
            Ok(None)
        }
        Cmd::SetStartMode(kind, mode) => {
            if kind != "album" && kind != "playlist" || !["shuffle", "order", ""].contains(&mode.as_str()) {
                return Err(crate::t!("That isn't a choice I know.").into());
            }
            {
                let mut s = b.lock();
                if mode.is_empty() {
                    s.config.start_modes.remove(&kind);
                } else {
                    s.config.start_modes.insert(kind, mode);
                }
            }
            save(b);
            Ok(None)
        }
        // Starting an album or playlist with a chosen shuffle: set it first (it stays with the room).
        Cmd::PlayItem(g, item, how) if matches!(how, PlayHow::Now | PlayHow::Replace) && start_mode_for(b, &g, &item).is_some() => {
            if let Some(m) = start_mode_for(b, &g, &item) {
                b.send(m);
            }
            Ok(Some(Cmd::PlayItem(g, item, how)))
        }
        Cmd::MoveItem(container, from, to) => {
            if container != "FV:2" && container != "SQ:" {
                return Err(crate::t!("Only Favorites and Playlists can be arranged.").into());
            }
            {
                let mut s = b.lock();
                let items = match s.browse.get(&container) {
                    Some(Browse::Ready(v)) => crate::model::apply_item_order(s.config.item_order.get(&container).map(|o| o.as_slice()).unwrap_or(&[]), v.clone()),
                    _ => return Err(crate::t!("Open the list first, then arrange it.").into()),
                };
                let Some(order) = crate::model::order_after_item_move(&items, from, to) else {
                    return Err(crate::t!("That place isn't in the list.").into());
                };
                s.config.item_order.insert(container, order);
            }
            save(b);
            Ok(None)
        }
        Cmd::MovePlayback(from, to) => {
            let names = {
                let s = b.lock();
                let (Some((_, f)), Some((_, t))) = (s.find_group(&from), s.find_group(&to)) else {
                    return Err(crate::t!("That room isn't available right now").into());
                };
                if from == to {
                    return Err(crate::t!("That's the room it is already playing in.").into());
                }
                if f.now.is_empty() {
                    return Err(crate::t!("Nothing is playing there to move.").into());
                }
                let n = |g: &Group| s.households.iter().find_map(|h| h.groups.iter().find(|x| x.id == g.id).map(|x| h.group_name(x))).unwrap_or_default();
                (n(f), n(t))
            };
            // A link on either group would pull the music straight back.
            b.lock().links.retain(|(l, f)| l != &from && f != &from && l != &to && f != &to);
            let (b2, f2, t2) = (b.clone(), from.clone(), to.clone());
            b.lock().toast(crate::t!("Moving the music from {from} to {to}", from = names.0, to = names.1), false);
            thread::spawn(move || {
                // Same play mode on the new room, then the music itself.
                let mode = b2.lock().find_group(&f2).map(|(_, g)| (g.shuffle, g.repeat));
                if let Some((sh, rp)) = mode {
                    b2.send(Cmd::SetPlayMode(t2.clone(), sh, rp));
                }
                copy_playback(&b2, &f2, &t2);
                b2.send(Cmd::Pause(f2));
            });
            Ok(None)
        }
        Cmd::Unlink(gid) => {
            {
                let mut s = b.lock();
                s.links.retain(|(l, f)| l != &gid && f != &gid);
                let live: Vec<String> = s.links.iter().map(|(l, _)| l.clone()).collect();
                s.link_sync.retain(|k, _| live.contains(k));
            }
            Ok(None)
        }
        Cmd::CheckService(sid) => {
            b.lock().service_checks.insert(sid, String::new());
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || {
                let result = check_service(&b2, sid);
                b2.lock().service_checks.insert(sid, result);
                ctx2.request_repaint();
            });
            Ok(None)
        }
        Cmd::SetContrast(on) => {
            b.lock().config.high_contrast = on;
            save(b);
            Ok(None)
        }
        Cmd::SetMenuBar(on, keep) => {
            {
                let mut s = b.lock();
                s.config.menu_bar = on;
                s.config.menu_bar_keep = keep;
            }
            save(b);
            Ok(None)
        }
        Cmd::SetTheme(code) => {
            b.lock().config.theme = if ["auto", "light", "dark"].contains(&code.as_str()) { code } else { "auto".into() };
            save(b);
            Ok(None)
        }
        Cmd::SetLanguage(code) => {
            crate::i18n::set_language(&code);
            b.lock().config.language = code;
            save(b);
            Ok(None)
        }
        Cmd::SetMcp(m) => {
            b.lock().config.mcp = m;
            save(b);
            Ok(None)
        }
        Cmd::SetFrame(mut f) => {
            if f.token.trim().is_empty() {
                f.token = crate::config::new_token();
            }
            f.port = f.port.clamp(1024, 65535);
            b.lock().config.frame = f;
            save(b);
            Ok(None)
        }
        Cmd::SetVolumeLimits(mut l) => {
            // Tidy what was asked for: no limits of 100 (that's none), none twice, quiet hours inside a day.
            let mut seen = std::collections::HashSet::new();
            l.rooms.retain(|r| r.max < 100 && !r.room.is_empty() && seen.insert(r.room.clone()));
            l.quiet.from %= 1440;
            l.quiet.to %= 1440;
            l.quiet.max = l.quiet.max.min(100);
            b.lock().config.volume_limits = l;
            save(b);
            Ok(None)
        }
        Cmd::SetHistory(on) => {
            b.lock().config.remember_history = on;
            save(b);
            Ok(None)
        }
        Cmd::ClearHistory => {
            crate::history::clear();
            let mut s = b.lock();
            s.recent.clear();
            s.toast(crate::t!("History cleared"), false);
            Ok(None)
        }
        Cmd::CheckConnections => {
            let (rooms, demo) = {
                let s = b.lock();
                (s.households.iter().flat_map(|h| h.rooms.iter().map(|r| (r.uuid.clone(), r.ip.clone()))).collect::<Vec<_>>(), s.phase == Phase::Demo)
            };
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || {
                use crate::status::Connection;
                let handles: Vec<_> = rooms
                    .into_iter()
                    .enumerate()
                    .map(|(i, (uuid, ip))| {
                        thread::spawn(move || {
                            // The demo's rooms are made up: alternate so both kinds show.
                            let c = if demo { Some(if i % 3 == 2 { Connection::Wireless } else { Connection::Wired }) } else { speaker::connection(&ip) };
                            (uuid, c)
                        })
                    })
                    .collect();
                let found: Vec<_> = handles.into_iter().filter_map(|h| h.join().ok()).collect();
                {
                    let mut s = b2.lock();
                    for (uuid, c) in found {
                        match c {
                            Some(c) => s.connections.insert(uuid, c),
                            None => s.connections.remove(&uuid),
                        };
                    }
                }
                ctx2.request_repaint();
            });
            Ok(None)
        }
        Cmd::Diagnose => {
            let (known, demo) = {
                let mut s = b.lock();
                s.diagnosis = Some(DiagState::Running);
                let mut known: Vec<String> = s.households.iter().flat_map(|h| h.rooms.iter().map(|r| r.ip.clone())).filter(|ip| !ip.is_empty()).collect();
                known.extend(s.manual_ips.iter().cloned());
                (known, s.phase == Phase::Demo)
            };
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || {
                let d = if demo {
                    // Made-up, so the demo shows what the check looks like without touching the network.
                    let probe = |model: &str, version: &str| crate::diagnose::Probe {
                        via_search: true,
                        reachable: true,
                        same_network: Some(true),
                        model: model.into(),
                        version: version.into(),
                    };
                    crate::diagnose::Diagnosis { private_network: true, search_answers: 2, probes: vec![probe("Play:1", "11.14"), probe("Connect:Amp", "11.14")] }
                } else {
                    crate::diagnose::run(&known)
                };
                b2.lock().diagnosis = Some(DiagState::Done(d));
                ctx2.request_repaint();
            });
            Ok(None)
        }
        Cmd::CheckS2(hid) => {
            let (rooms, demo) = {
                let mut s = b.lock();
                let Some(h) = s.households.iter().find(|h| h.id == hid) else { return Err(crate::t!("That system isn't available right now").to_string()) };
                let rooms: Vec<(String, String, String)> = h.rooms.iter().map(|r| (r.name.clone(), r.ip.clone(), r.model.clone())).collect();
                s.s2.insert(hid.clone(), S2State::Checking);
                (rooms, s.phase == Phase::Demo)
            };
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || {
                let reports = s2_reports(&rooms, demo);
                let state = if reports.is_empty() { S2State::Failed(crate::t!("No speaker answered").to_string()) } else { S2State::Done(reports) };
                b2.lock().s2.insert(hid, state);
                ctx2.request_repaint();
            });
            Ok(None)
        }
        Cmd::ForgetSystem(hid) => {
            {
                let mut s = b.lock();
                let Some(i) = s.households.iter().position(|h| h.id == hid) else { return Ok(None) };
                if s.households.len() < 2 || s.households[i].rooms.iter().any(|r| r.online == Some(true)) {
                    return Err(crate::t!("That system is answering, or it's the only one, so it can't be forgotten.").to_string());
                }
                s.households.remove(i);
                if s.active == i {
                    s.active = 0;
                    s.selected_group = None;
                    s.browse.clear();
                    s.alarms = None;
                } else if s.active > i {
                    s.active -= 1;
                }
                s.ensure_selection();
            }
            remember_speakers(b);
            Ok(None)
        }
        Cmd::SetFeature(feature, on) => {
            {
                use crate::config::Feature;
                let mut s = b.lock();
                match feature {
                    Feature::Alarms => s.config.show_alarms = Some(on),
                    Feature::Scenes => s.config.show_scenes = Some(on),
                    Feature::UpdateInstall => s.config.allow_update_install = on,
                    Feature::Layout => s.config.allow_layout = on,
                    Feature::MenuBarTitle => s.config.menu_bar_title = on,
                    Feature::MenuBarPlayer => s.config.menu_bar_player = on,
                }
            }
            save(b);
            Ok(None)
        }
        Cmd::SetVolumeStep(n) => {
            b.lock().config.volume_step = if [1, 2, 5, 10].contains(&n) { n } else { 5 };
            save(b);
            Ok(None)
        }
        Cmd::SetLyrics(on) => {
            b.lock().config.show_lyrics = on;
            save(b);
            Ok(None)
        }
        Cmd::SetShareMusic(on) => {
            b.lock().config.share_music = on;
            save(b);
            if on {
                crate::sources::local::start_server();
            }
            crate::sources::local::set_sharing(on);
            Ok(None)
        }
        Cmd::ScanRange(text) => {
            if b.lock().scan.as_ref().is_some_and(|s| !s.finished) {
                return Ok(None);
            }
            let text = text.trim().to_string();
            match crate::net::discovery::parse_range(&text) {
                Err(e) => b.lock().scan = Some(ScanState { range: text, finished: true, error: Some(e), ..Default::default() }),
                Ok(addrs) => {
                    b.lock().scan = Some(ScanState { range: text, total: addrs.len(), ..Default::default() });
                    let (b2, ctx2) = (b.clone(), ctx.clone());
                    thread::spawn(move || {
                        crate::net::discovery::scan(&addrs, |ip, hit| {
                            let mut s = b2.lock();
                            if let Some(st) = s.scan.as_mut() {
                                st.done += 1;
                                if hit {
                                    st.found.push(ip.to_string());
                                }
                                if st.done % 8 == 0 || hit {
                                    ctx2.request_repaint();
                                }
                            }
                        });
                        let found = {
                            let mut s = b2.lock();
                            s.scan.as_mut().map(|st| {
                                st.finished = true;
                                st.found.sort();
                                st.found.clone()
                            })
                        };
                        // Each speaker found is added the way a typed address is.
                        for ip in found.unwrap_or_default() {
                            b2.send(Cmd::AddManual(ip));
                        }
                        ctx2.request_repaint();
                    });
                }
            }
            ctx.request_repaint();
            Ok(None)
        }
        Cmd::SetLookUpYears(on) => {
            b.lock().config.look_up_years = on;
            save(b);
            Ok(None)
        }
        Cmd::LookUpYears(pairs) => {
            let pairs: Vec<(String, String)> = pairs.into_iter().take(40).collect();
            b.lock().year_lookups_left += pairs.len();
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || {
                crate::sources::yearlookup::resolve(&pairs, Duration::from_secs(150), |k, y| {
                    b2.lock().year_lookups.insert(k.to_string(), y);
                    ctx2.request_repaint();
                });
                let mut s = b2.lock();
                s.year_lookups_left = s.year_lookups_left.saturating_sub(pairs.len());
                drop(s);
                ctx2.request_repaint();
            });
            Ok(None)
        }
        Cmd::SetProbeStreams(on) => {
            b.lock().config.probe_streams = on;
            save(b);
            Ok(None)
        }
        Cmd::SetLocalPlay(on) => {
            crate::local_play::set_switch(b, on);
            save(b);
            Ok(None)
        }
        Cmd::SetCastPlay(on) => {
            crate::cast_play::set_switch(b, ctx, on);
            save(b);
            Ok(None)
        }
        Cmd::SetShowEverything(on) => {
            b.lock().config.show_everything = on;
            save(b);
            Ok(None)
        }
        Cmd::ProbeStream(url) => {
            let demo = {
                let mut s = b.lock();
                // A stream that couldn't be asked is tried again the next time it plays.
                let settled = matches!(s.probes.get(&url), Some(st) if !matches!(st, crate::stream_probe::State::Failed(_)));
                if !s.config.probe_streams || settled || !(url.starts_with("http://") || url.starts_with("https://")) {
                    return Ok(None);
                }
                if s.probes.len() >= 100 {
                    s.probes.clear();
                }
                s.probes.insert(url.clone(), crate::stream_probe::State::Loading);
                s.phase == Phase::Demo
            };
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || {
                let state = if demo {
                    crate::stream_probe::State::Found(crate::stream_probe::demo())
                } else {
                    match crate::stream_probe::probe_over_http(&url) {
                        Ok(p) => crate::stream_probe::State::Found(p),
                        Err(e) => crate::stream_probe::State::Failed(e),
                    }
                };
                b2.lock().probes.insert(url, state);
                ctx2.request_repaint();
            });
            Ok(None)
        }
        Cmd::LoadLyrics(artist, title, album, duration) => {
            let key = crate::lyrics::key(&artist, &title);
            let demo = {
                let mut s = b.lock();
                // A song that couldn't be asked about (offline, service busy) is tried again when it next plays.
                let settled = matches!(s.lyrics.get(&key), Some(st) if !matches!(st, crate::lyrics::State::Failed(_)));
                if !s.config.show_lyrics || title.trim().is_empty() || settled {
                    return Ok(None);
                }
                if s.lyrics.len() >= 100 {
                    s.lyrics.clear();
                }
                s.lyrics.insert(key.clone(), crate::lyrics::State::Loading);
                s.phase == Phase::Demo
            };
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || {
                let state = if demo {
                    crate::lyrics::State::Found(crate::lyrics::demo(&title))
                } else {
                    match crate::lyrics::find(&crate::lyrics::get_over_https, &artist, &title, &album, duration) {
                        Ok(Some(l)) => crate::lyrics::State::Found(l),
                        Ok(None) => crate::lyrics::State::Missing,
                        Err(e) => crate::lyrics::State::Failed(e),
                    }
                };
                b2.lock().lyrics.insert(key, state);
                ctx2.request_repaint();
            });
            Ok(None)
        }
        Cmd::SetVersionCheck(on) => {
            b.lock().config.check_new_versions = on;
            save(b);
            Ok(None)
        }
        Cmd::CheckVersionNow => {
            b.lock().version_check_asked = true;
            Ok(None)
        }
        Cmd::DownloadUpdate => {
            start_update_download(b, ctx);
            Ok(None)
        }
        Cmd::SetEvents(on) => {
            b.lock().config.speaker_events = on;
            save(b);
            Ok(None)
        }
        Cmd::SetService(id, on) => {
            {
                let mut s = b.lock();
                s.config.services.retain(|x| x != &id);
                if on {
                    s.config.services.push(id);
                }
            }
            save(b);
            Ok(None)
        }
        Cmd::HideService(sid, hidden) => {
            {
                let mut s = b.lock();
                s.config.hidden_services.retain(|x| *x != sid);
                if hidden {
                    s.config.hidden_services.push(sid);
                }
            }
            save(b);
            Ok(None)
        }
        other => Ok(Some(other)),
    }
}

/// Services sometimes renew a sign-in mid-request; keep the new one.
fn save_renewed(b: &Backend) {
    let renewed = crate::sources::smapi::take_renewed();
    if renewed.is_empty() {
        return;
    }
    let cfg = {
        let mut s = b.lock();
        for (sid, t, k) in renewed {
            if let Some(a) = s.config.accounts.iter_mut().find(|a| a.sid == sid) {
                a.token = t;
                a.key = k;
            }
        }
        s.config.clone()
    };
    let _ = cfg.save();
}

/// Sign in to a streaming service: show its web page and code, then wait for approval.
fn connect_service(b: &Backend, ctx: &Waker, sid: u32) -> Result<(), String> {
    let (svc, ip, household) = {
        let s = b.lock();
        if s.phase != Phase::Live {
            return Err(crate::t!("Connecting a service needs your speakers on the network").into());
        }
        let svc = s.active_catalogue().iter().find(|m| m.sid == sid).cloned().ok_or(crate::t!("Your speakers don't offer that service"))?;
        let h = s.household().ok_or("No system")?;
        let ip = h.rooms.first().map(|r| r.ip.clone()).ok_or("No speaker")?;
        (svc, ip, h.id.clone())
    };
    if svc.auth == "Anonymous" {
        // Nothing to sign in to: the service is simply switched on.
        let device_id = speaker::device_id(&ip).unwrap_or_else(|| format!("Roomtone-{:x}", crate::sources::hash(&household)));
        let account = crate::config::Account {
            sid,
            name: svc.name.clone(),
            uri: svc.uri.clone(),
            manifest: svc.manifest.clone(),
            household,
            device_id,
            sn: 0,
            auth: svc.auth.clone(),
            ..Default::default()
        };
        let cfg = {
            let mut s = b.lock();
            s.config.accounts.retain(|a| a.sid != sid);
            s.config.accounts.push(account);
            s.toast(crate::t!("{service} connected", service = svc.name), false);
            s.config.clone()
        };
        let _ = cfg.save();
        ctx.request_repaint();
        return Ok(());
    }
    b.lock().link = Some(LinkState {
        sid,
        name: svc.name.clone(),
        url: String::new(),
        code: String::new(),
        status: crate::t!("Asking the service for a sign-in page…").into(),
        done: false,
        failed: false,
    });
    ctx.request_repaint();
    let device_id = speaker::device_id(&ip).unwrap_or_else(|| format!("Roomtone-{:x}", crate::sources::hash(&household)));
    let link = match crate::sources::smapi::start_link(&svc, &household, &device_id) {
        Ok(l) => l,
        Err(e) => {
            if let Some(l) = b.lock().link.as_mut() {
                l.status = crate::t!("{service} couldn't start a sign-in: {error}", service = svc.name, error = e);
                l.failed = true;
            }
            return Ok(());
        }
    };
    if let Some(l) = b.lock().link.as_mut() {
        l.url = link.url.clone();
        l.code = link.code.clone();
        l.status = crate::t!("Waiting for you to approve on the service's page…").into();
    }
    ctx.request_repaint();
    let (b2, ctx2) = (b.clone(), ctx.clone());
    thread::spawn(move || {
        for _ in 0..72 {
            thread::sleep(Duration::from_secs(5));
            if b2.lock().link.as_ref().is_none_or(|l| l.sid != sid) {
                return;
            }
            match crate::sources::smapi::finish_link(&svc, &household, &device_id, &link) {
                Ok(None) => continue,
                Ok(Some((token, key))) => {
                    let ips: Vec<String> = b2.lock().household().map(|h| h.rooms.iter().map(|r| r.ip.clone()).collect()).unwrap_or_else(|| vec![ip.clone()]);
                    let sn = ips.iter().find_map(|i| speaker::account_number(i, sid)).unwrap_or(1);
                    let account = crate::config::Account {
                        sid,
                        name: svc.name.clone(),
                        uri: svc.uri.clone(),
                        manifest: svc.manifest.clone(),
                        household: household.clone(),
                        device_id: device_id.clone(),
                        token,
                        key,
                        sn,
                        auth: svc.auth.clone(),
                    };
                    let cfg = {
                        let mut s = b2.lock();
                        s.config.accounts.retain(|a| a.sid != sid);
                        s.config.accounts.push(account);
                        if let Some(l) = s.link.as_mut() {
                            l.status = crate::t!("{service} is connected. Find it in Music Library and in Search.", service = svc.name);
                            l.done = true;
                        }
                        s.toast(crate::t!("{service} connected", service = svc.name), false);
                        s.config.clone()
                    };
                    let _ = cfg.save();
                    ctx2.request_repaint();
                    return;
                }
                Err(e) => {
                    if let Some(l) = b2.lock().link.as_mut() {
                        l.status = crate::t!("Sign-in didn't complete: {error}", error = e);
                        l.failed = true;
                    }
                    ctx2.request_repaint();
                    return;
                }
            }
        }
        if let Some(l) = b2.lock().link.as_mut() {
            l.status = crate::t!("Sign-in timed out. Try again when you're ready.").into();
            l.failed = true;
        }
        ctx2.request_repaint();
    });
    Ok(())
}

fn rescan(b: &Backend, ctx: &Waker) {
    let folders = b.lock().config.folders.clone();
    b.lock().local_status = if folders.is_empty() { String::new() } else { crate::t!("Scanning your folders…").into() };
    let b2 = b.clone();
    let ctx = ctx.clone();
    thread::spawn(move || {
        let b3 = b2.clone();
        let ctx2 = ctx.clone();
        crate::sources::local::rescan(&folders, move |msg| {
            b3.lock().local_status = msg;
            ctx2.request_repaint();
        });
        let mut s = b2.lock();
        s.browse.retain(|k, _| !k.starts_with("LOCAL:") && !k.starts_with("search:local:"));
        drop(s);
        ctx.request_repaint();
    });
}

/// Search every switched-on source at once; each fills in its own results as it finishes.
fn search_everywhere(b: &Backend, ctx: &Waker, term: String) {
    let (cfg, demo, ip) = {
        let s = b.lock();
        (s.config.clone(), s.phase == Phase::Demo, s.any_ip())
    };
    for src in crate::sources::all_search_sources(&cfg) {
        let src = src.as_str();
        let key = format!("search:{src}:{term}");
        if !crate::sources::enabled(&cfg, src) {
            b.lock().browse.insert(key, Browse::Ready(vec![]));
            continue;
        }
        // A service the room's system doesn't offer can't play there, so it isn't searched. One signed in
        // only on another system is searched but says so.
        let state = src.strip_prefix("svc:").and_then(|x| x.parse::<u32>().ok()).map(|sid| b.lock().service_state(sid));
        if state == Some(crate::sources::ServiceState::NotOffered) {
            b.lock().browse.insert(key, Browse::Ready(vec![]));
            continue;
        }
        let elsewhere = state == Some(crate::sources::ServiceState::ElsewhereOnly);
        let (b2, ctx2, cfg2, ip2, term2) = (b.clone(), ctx.clone(), cfg.clone(), ip.clone(), term.clone());
        let src = src.to_string();
        thread::spawn(move || {
            let lower = term2.to_lowercase();
            let speaker_list = |list: &str| -> Result<Vec<Item>, String> {
                if demo {
                    Ok(demo::browse(list))
                } else {
                    match &ip2 {
                        Some(ip) => speaker::browse(ip, list),
                        None => Ok(vec![]),
                    }
                }
            };
            let result: Result<Vec<Item>, String> = match src.as_str() {
                "favorites" => speaker_list("FV:2").map(|v| {
                    v.into_iter()
                        .chain(cfg2.favorites.iter().cloned())
                        .filter(|i| {
                            let service = crate::sources::service_of_item(i).map(|s| s.name.to_lowercase()).unwrap_or_default();
                            [i.title.to_lowercase(), i.artist.to_lowercase(), i.album.to_lowercase(), i.description.to_lowercase(), service].iter().any(|f| f.contains(&lower))
                        })
                        .map(|mut i| {
                            // Say which service it's from, so Apple Music and the like are easy to spot.
                            if let Some(svc) = crate::sources::service_of_item(&i) {
                                if !i.description.to_lowercase().contains(&svc.name.to_lowercase()) {
                                    let kind = kind_label(&i.class);
                                    i.description = format!("{} · {}", svc.name, if i.description.is_empty() { kind.to_string() } else { i.description.clone() });
                                }
                            }
                            i
                        })
                        .collect()
                }),
                "playlists" => speaker_list("SQ:").map(|v| v.into_iter().filter(|i| i.title.to_lowercase().contains(&lower)).collect()),
                "library" => {
                    if demo {
                        let mut s = AppState::default();
                        demo::apply(&mut s, &Cmd::Search(term2.clone()));
                        match s.browse.remove(&format!("search:{term2}")) {
                            Some(Browse::Ready(v)) => Ok(v.into_iter().filter(|i| !i.is_stream() && !i.class.contains("playlist")).collect()),
                            _ => Ok(vec![]),
                        }
                    } else {
                        let mut items = vec![];
                        if let Some(ip) = &ip2 {
                            for kind in ["A:ARTIST", "A:ALBUM", "A:TRACKS"] {
                                if let Ok(found) = speaker::browse(ip, &format!("{kind}:{term2}")) {
                                    items.extend(found.into_iter().take(50));
                                }
                            }
                        }
                        Ok(items)
                    }
                }
                other => crate::sources::search(other, &term2, &cfg2),
            };
            let state = match result {
                Ok(mut v) => {
                    for i in v.iter_mut() {
                        if i.source.is_empty() || matches!(src.as_str(), "favorites" | "playlists" | "library") {
                            i.source = src.clone();
                        }
                        if elsewhere {
                            let note = crate::t!("Signed in on your other system").to_string();
                            i.description = if i.description.is_empty() { note } else { format!("{note} · {}", i.description) };
                        }
                    }
                    Browse::Ready(v)
                }
                Err(e) => Browse::Failed(e),
            };
            save_renewed(&b2);
            b2.lock().browse.insert(format!("search:{src}:{term2}"), state);
            ctx2.request_repaint();
        });
    }
}

/// S1 speakers get https addresses relayed through this computer as plain http.
fn adapt_for_system(b: &Backend, gid: &str, mut item: Item) -> Item {
    let is_s1 = b.lock().find_group(gid).is_some_and(|(h, _)| h.system == System::S1);
    if !is_s1 || !item.uri.starts_with("https://") {
        return item;
    }
    let relayed = crate::sources::local::proxied(&item.uri);
    item.uri = if item.is_stream() { format!("x-rincon-mp3radio://{}", relayed.trim_start_matches("http://")) } else { relayed };
    item
}

/// Show last session's speakers straight away and check them at their known addresses;
/// a full network search runs in the background for new or moved speakers.
fn quick_start(b: &Backend, ctx: &Waker) -> Result<(), String> {
    let remembered = crate::known::load();
    if remembered.is_empty() {
        return discover(b, ctx);
    }
    {
        let mut s = b.lock();
        s.households = remembered;
        s.active = 0;
        s.phase = Phase::Live;
        s.ensure_selection();
    }
    ctx.request_repaint();
    let ok = try_reconnect(b);
    if ok {
        let n: usize = b.lock().households.iter().map(|h| h.rooms.len()).sum();
        b.lock().toast(crate::tn!(n, "Connected to 1 speaker", "Connected to {n} speakers"), false);
        remember_speakers(b);
        fetch_music_services(b);
        poll_everything(b);
        // Rooms' playing state is only known now; start on one that's playing.
        let mut s = b.lock();
        let selected_playing = s.selected_group.as_ref().and_then(|g| s.find_group(g)).is_some_and(|(_, g)| g.now.transport == Transport::Playing);
        if !selected_playing {
            s.selected_group = None;
            s.ensure_selection();
        }
    } else {
        let mut s = b.lock();
        for h in s.households.iter_mut() {
            for r in h.rooms.iter_mut().filter(|r| r.online.is_none()) {
                r.online = Some(false);
                r.problem = crate::t!("Not answering at its last known address").into();
            }
        }
        prefer_reachable_system(&mut s);
        s.toast(crate::t!("Some speakers from last time aren't answering yet. Still looking…"), true);
    }
    ctx.request_repaint();
    let (b2, ctx2) = (b.clone(), ctx.clone());
    thread::spawn(move || background_scan(&b2, &ctx2));
    Ok(())
}

/// Systems remembered from another network can't answer here. If the one shown first doesn't,
/// and another one does, start on the one that does (its rooms, its library, its playlists).
fn prefer_reachable_system(s: &mut AppState) {
    let answers = |h: &Household| h.rooms.iter().any(|r| r.online == Some(true));
    if s.households.get(s.active).is_some_and(answers) {
        return;
    }
    if let Some(i) = s.households.iter().position(answers) {
        s.active = i;
        s.selected_group = None;
        s.browse.clear();
        s.ensure_selection();
    }
}

/// Everything by one artist: albums on this computer, in the system's library and on
/// connected streaming services, each marked with where it came from.
fn artist_everywhere(b: &Backend, name: &str) -> Vec<Item> {
    let (cfg, demo_mode, ip) = {
        let s = b.lock();
        (s.config.clone(), s.phase == Phase::Demo, s.any_ip())
    };
    let mut out: Vec<Item> = vec![];
    if !cfg.folders.is_empty() {
        out.extend(crate::sources::local::browse(&format!("LOCAL:ARTIST/{name}"), &cfg.folders));
    }
    let library: Vec<Item> = if demo_mode {
        demo::browse(&format!("A:ARTIST/{name}"))
    } else if let Some(ip) = &ip {
        // The system's library finds the artist by name, then lists what it has.
        speaker::browse(ip, &format!("A:ARTIST:{name}"))
            .ok()
            .and_then(|found| found.into_iter().find(|a| a.title.eq_ignore_ascii_case(name)))
            .and_then(|a| speaker::browse(ip, &a.id).ok())
            .unwrap_or_default()
    } else {
        vec![]
    };
    out.extend(library.into_iter().map(|mut i| {
        i.source = "library".into();
        i
    }));
    for acc in &cfg.accounts {
        if let Ok(items) = crate::sources::smapi::artist_content(acc, name) {
            out.extend(items);
        }
    }
    save_renewed(b);
    out
}

/// Save the speakers currently known, for a fast start next time.
fn remember_speakers(b: &Backend) {
    let (live, households) = {
        let s = b.lock();
        (s.phase == Phase::Live, s.households.clone())
    };
    if live {
        crate::known::save(&households);
    }
}

/// Whether some system's list of services hasn't been read yet.
fn catalogues_missing(b: &Backend) -> bool {
    let s = b.lock();
    s.catalogues.len() < s.households.len()
}

fn fetch_music_services(b: &Backend) {
    // Saved sign-ins already have their names, so search and the library can label them at once.
    let saved: Vec<crate::sources::smapi::MusicService> = b
        .lock()
        .config
        .accounts
        .iter()
        .map(|a| crate::sources::smapi::MusicService { sid: a.sid, name: a.name.clone(), uri: String::new(), auth: String::new(), manifest: String::new() })
        .collect();
    crate::sources::learn_service_names(&saved);
    // Each system offers its own list, so ask one speaker of every system (the first that answers).
    let systems: Vec<(String, Vec<String>)> = b.lock().households.iter().map(|h| (h.id.clone(), h.rooms.iter().map(|r| r.ip.clone()).collect())).collect();
    if !systems.is_empty() {
        let b2 = b.clone();
        thread::spawn(move || {
            for (id, ips) in systems {
                if let Some(list) = ips.iter().find_map(|ip| speaker::music_services(ip).ok()) {
                    crate::sources::learn_service_names(&list);
                    let mut s = b2.lock();
                    if s.household().is_some_and(|h| h.id == id) {
                        s.music_services = list.clone();
                    }
                    s.catalogues.insert(id, list);
                }
            }
        });
    }
}

/// Remember that a service played on the system the group is in: it can use it from now on.
fn record_service_play(b: &Backend, gid: &str, sid: u32) {
    let changed = {
        let mut s = b.lock();
        let Some(household) = s.find_group(gid).map(|(h, _)| h.id.clone()) else { return };
        let play = crate::config::ServicePlay { household, sid };
        if s.config.service_plays.contains(&play) {
            false
        } else {
            s.config.service_plays.push(play);
            true
        }
    };
    if changed {
        let cfg = b.lock().config.clone();
        if let Err(e) = cfg.save() {
            b.lock().toast(crate::t!("Couldn't save settings: {error}", error = e), true);
        }
    }
}

/// Whether a speaker's announcement is worth a search: it says it's here, and we aren't
/// already talking to it.
fn announcement_is_news(s: &AppState, a: &crate::net::announce::Announcement) -> bool {
    s.phase == Phase::Live && !s.reconnecting && a.alive && !s.households.iter().any(|h| h.rooms.iter().any(|r| r.ip == a.ip && r.online == Some(true)))
}

/// Search at once when a speaker we aren't talking to announces itself (it just started, or
/// came back onto the network), instead of waiting for the next regular search.
fn watch_announcements(b: &Backend, ctx: &Waker) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (b, ctx, busy) = (b.clone(), ctx.clone(), Arc::new(AtomicBool::new(false)));
    crate::net::announce::listen(move |a| {
        if !announcement_is_news(&b.lock(), &a) || busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let (b2, ctx2, busy2) = (b.clone(), ctx.clone(), busy.clone());
        thread::spawn(move || {
            // Speakers announce several times in a row while starting up: let it settle, search once.
            thread::sleep(Duration::from_secs(3));
            background_scan(&b2, &ctx2);
            // Not more often than every 10 seconds, however many notices arrive.
            thread::sleep(Duration::from_secs(10));
            busy2.store(false, Ordering::SeqCst);
        });
    });
}

/// Whether a speaker that isn't one of a system's listed rooms is due to be asked about the
/// system again (at most every five minutes each, so the scans stay light).
fn probe_due(ip: &str) -> bool {
    use std::sync::{Mutex, OnceLock};
    static LAST: OnceLock<Mutex<std::collections::HashMap<String, Instant>>> = OnceLock::new();
    let mut last = LAST.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    let due = last.get(ip).is_none_or(|t| t.elapsed() > Duration::from_secs(300));
    if due {
        last.insert(ip.to_string(), Instant::now());
    }
    due
}

/// Look for speakers that are new, moved or weren't answering, without disturbing the rest.
fn background_scan(b: &Backend, ctx: &Waker) {
    if b.lock().phase != Phase::Live {
        return;
    }
    let found = discovery::search(Duration::from_millis(3000));
    let mut added = 0usize;
    let mut changed = false;
    for f in found {
        let (known_ip, needs_refresh, index) = {
            let s = b.lock();
            let known_ip = s.households.iter().any(|h| h.rooms.iter().any(|r| r.ip == f.ip && r.online == Some(true)));
            let index = f.household.as_ref().and_then(|id| s.households.iter().position(|h| &h.id == id));
            let needs_refresh = index.is_some_and(|i| s.households[i].rooms.iter().any(|r| r.online != Some(true)));
            (known_ip, needs_refresh, index)
        };
        if known_ip && !needs_refresh {
            continue;
        }
        if index.is_some() && !needs_refresh {
            // A speaker of a system we know that isn't one of its rooms: it may list a room the
            // others don't (a speaker added recently). Ask it now and then, not on every scan.
            let is_room = b.lock().households.iter().any(|h| h.rooms.iter().any(|r| r.ip == f.ip));
            if is_room || !probe_due(&f.ip) {
                continue;
            }
            let Ok(fresh) = discovery::household_from(&f.ip, f.household.clone()) else { continue };
            let mut s = b.lock();
            if let Some(i) = s.households.iter().position(|h| h.id == fresh.id) {
                let n = s.households[i].absorb(fresh);
                if n > 0 {
                    added += n;
                    changed = true;
                }
            }
            continue;
        }
        let Ok(mut fresh) = discovery::household_from(&f.ip, f.household.clone()) else { continue };
        // What this speaker doesn't list isn't necessarily gone: the system's other speakers are
        // asked too (a room that has been bonded into a pair stays hidden, as they report it).
        let others: Vec<String> = b
            .lock()
            .households
            .iter()
            .find(|h| h.id == fresh.id)
            .map(|h| h.rooms.iter().map(|r| r.ip.clone()).filter(|ip| !ip.is_empty() && *ip != f.ip).collect())
            .unwrap_or_default();
        for ip in others {
            if let Some(more) = discovery::unknown_to(&ip, &fresh) {
                fresh.absorb(more);
            }
        }
        let mut s = b.lock();
        match s.households.iter().position(|h| h.id == fresh.id) {
            Some(i) => {
                let before = s.households[i].rooms.len();
                let merged = merge_household(&s.households[i], fresh);
                added += merged.rooms.len().saturating_sub(before);
                s.households[i] = merged;
            }
            None => {
                added += fresh.rooms.len();
                s.households.push(fresh);
                s.households.sort_by_key(|h| (h.system != System::S2, h.id.clone()));
            }
        }
        s.ensure_selection();
        changed = true;
    }
    if changed {
        if added > 0 {
            b.lock().toast(crate::tn!(added, "Found 1 more speaker", "Found {n} more speakers"), false);
        }
        if catalogues_missing(b) {
            fetch_music_services(b);
        }
        remember_speakers(b);
        poll_everything(b);
    }
    ctx.request_repaint();
}

fn discover(b: &Backend, ctx: &Waker) -> Result<(), String> {
    let (was_live, previous) = {
        let s = b.lock();
        (s.phase == Phase::Live, s.households.clone())
    };
    b.lock().phase = Phase::Searching;
    ctx.request_repaint();
    let mut found = discovery::search(Duration::from_millis(2500));
    for ip in b.lock().manual_ips.clone() {
        if !found.iter().any(|f| f.ip == ip) {
            found.push(discovery::Found { ip, household: None });
        }
    }
    let mut households: Vec<Household> = vec![];
    let mut seen_ips = HashSet::new();
    let mut last_err = None;
    for f in found {
        // A speaker one we've read already lists is covered. One it doesn't list is asked too:
        // speakers don't always agree who is in the system, and what one says isn't the whole.
        if seen_ips.contains(&f.ip) {
            continue;
        }
        match discovery::household_from(&f.ip, f.household.clone()) {
            Ok(h) => {
                for r in &h.rooms {
                    seen_ips.insert(r.ip.clone());
                }
                match households.iter_mut().find(|x| x.id == h.id) {
                    Some(x) => {
                        x.absorb(h);
                    }
                    None => households.push(h),
                }
            }
            Err(e) => last_err = Some(e),
        }
    }
    // S2 first: it's where new features live.
    households.sort_by_key(|h| (h.system != System::S2, h.id.clone()));
    if households.is_empty() && was_live && !previous.is_empty() {
        // Keep the speakers we already have rather than switching to the demo.
        let mut s = b.lock();
        s.phase = Phase::Live;
        s.toast(crate::t!("No other speakers answered the search. Keeping the ones you have."), true);
        return Ok(());
    }
    if households.is_empty() {
        let mut s = b.lock();
        demo::load(&mut s);
        s.toast(
            match last_err {
                Some(e) => crate::t!("Couldn't read your speakers ({error}). Showing a demo system.", error = e),
                None => crate::t!("No speakers found on this network. Showing a demo system.").into(),
            },
            true,
        );
        return Ok(());
    }
    let count: usize = households.iter().map(|h| h.rooms.len()).sum();
    {
        let mut s = b.lock();
        s.households = households;
        s.active = 0;
        s.phase = Phase::Live;
        s.browse.clear();
        s.alarms = None;
        s.ensure_selection();
        s.toast(crate::tn!(count, "Connected to 1 speaker", "Connected to {n} speakers"), false);
    }
    remember_speakers(b);
    fetch_music_services(b);
    poll_everything(b);
    Ok(())
}

fn merge_household(old: &Household, mut new: Household) -> Household {
    new.system = old.system;
    for r in new.rooms.iter_mut() {
        if let Some(o) = old.room(&r.uuid) {
            if r.model.is_empty() {
                r.model = o.model.clone();
            }
            if r.version.is_empty() {
                r.version = o.version.clone();
            }
            r.volume = o.volume;
            r.muted = o.muted;
            if r.online.is_none() {
                r.online = o.online;
                r.last_seen = o.last_seen;
            }
            r.settings = o.settings.clone();
        }
    }
    for g in new.groups.iter_mut() {
        if let Some(o) = old.groups.iter().find(|o| o.id == g.id) {
            let members = std::mem::take(&mut g.members);
            *g = o.clone();
            g.members = members;
        }
    }
    new
}

fn refresh_topology(b: &Backend) -> Result<(), String> {
    let targets: Vec<(usize, Vec<String>, String)> = {
        let s = b.lock();
        s.households.iter().enumerate().filter(|(_, h)| !h.rooms.is_empty()).map(|(i, h)| (i, h.rooms.iter().map(|r| r.ip.clone()).collect(), h.id.clone())).collect()
    };
    for (i, ips, id) in targets {
        let mut new = discovery::household_again(&ips[0], &id)?;
        // The other speakers are asked too: what the first lists is not always the whole system.
        for ip in ips.iter().skip(1) {
            if let Some(more) = discovery::unknown_to(ip, &new) {
                new.absorb(more);
            }
        }
        let mut s = b.lock();
        if let Some(old) = s.households.get(i) {
            let merged = merge_household(old, new);
            s.households[i] = merged;
        }
        s.ensure_selection();
    }
    drop_repeated_systems(&mut b.lock());
    poll_everything(b);
    Ok(())
}

fn refresh_group(b: &Backend, gid: &str) -> Result<(), String> {
    thread::sleep(Duration::from_millis(250));
    poll_one(b, gid, true);
    Ok(())
}

fn load_queue(b: &Backend, gid: &str) -> Result<(), String> {
    let ip = need(b.lock().coordinator_ip(gid), n_!("That room"))?;
    let mut q = speaker::queue(&ip)?;
    crate::sources::memory::enrich(&mut q);
    // A queue full of songs from a service shows that the system has it set up, whichever system
    // Roomtone's own sign-in was made on.
    let seen: std::collections::BTreeSet<u32> = q.iter().filter_map(|i| service_of(&i.uri)).filter(|sid| b.lock().config.account(*sid).is_some()).collect();
    for sid in seen {
        record_service_play(b, gid, sid);
    }
    if let Some(g) = b.lock().group_mut(gid) {
        g.queue = Some(q);
    }
    Ok(())
}

fn poll_one(b: &Backend, gid: &str, full: bool) -> bool {
    let (ip, members) = {
        let s = b.lock();
        let Some(ip) = s.coordinator_ip(gid) else { return true };
        let members: Vec<(String, String)> =
            s.find_group(gid).map(|(h, g)| g.members.iter().filter_map(|m| h.room(m).map(|r| (m.clone(), r.ip.clone()))).collect()).unwrap_or_default();
        (ip, members)
    };
    let poll = match speaker::poll_group(&ip, full) {
        Ok(mut p) => {
            // Songs from this computer can reach the speaker without their details; fill them in.
            let mut probe = Item {
                uri: p.now.uri.clone(),
                title: p.now.title.clone(),
                artist: p.now.artist.clone(),
                album: p.now.album.clone(),
                art: p.now.art.clone(),
                duration: p.now.duration,
                ..Default::default()
            };
            crate::sources::memory::enrich(std::slice::from_mut(&mut probe));
            if probe.title != p.now.title || p.now.artist.is_empty() && !probe.artist.is_empty() {
                p.now.title = probe.title;
                p.now.artist = probe.artist;
                p.now.album = probe.album;
                if probe.art.is_some() {
                    p.now.art = probe.art;
                }
                if p.now.duration <= 0.0 {
                    p.now.duration = probe.duration;
                }
                if p.now.is_stream && p.now.uri.starts_with("http") && p.now.duration > 0.0 {
                    p.now.is_stream = false;
                }
            }
            p
        }
        Err(e) => {
            mark(b, &ip, Err(e));
            let mut s = b.lock();
            if s.selected_group.as_deref() == Some(gid) {
                s.failures += 1;
            }
            return false;
        }
    };
    mark(b, &ip, Ok(()));
    if b.lock().selected_group.as_deref() == Some(gid) {
        b.lock().failures = 0;
    }
    let mut vols = vec![];
    if full {
        for (uuid, rip) in &members {
            match speaker::volume(rip) {
                Ok(v) => {
                    mark(b, rip, Ok(()));
                    vols.push((uuid.clone(), v));
                }
                Err(e) => mark(b, rip, Err(e)),
            }
        }
    }
    let mut s = b.lock();
    let track_changed;
    if let Some(g) = s.group_mut(gid) {
        track_changed = g.now.title != poll.now.title || g.now.track_no != poll.now.track_no;
        g.now = poll.now;
        g.shuffle = poll.shuffle;
        g.repeat = poll.repeat;
        if let Some(c) = poll.crossfade {
            g.crossfade = c;
        }
        if let Some(v) = poll.volume {
            g.volume = v;
        }
        if let Some(m) = poll.muted {
            g.muted = m;
        }
        if full {
            g.sleep_left = poll.sleep_left;
        }
        // Every poll answers this, so a ringing alarm shows (and clears) for any room.
        if let Some(ringing) = poll.alarm_ringing {
            g.alarm_ringing = ringing;
        }
        if track_changed && g.queue.is_some() && full {
            // keep the queue; position highlight follows track_no
        }
    }
    for (uuid, (v, m)) in vols {
        if let Some(r) = s.room_mut(&uuid) {
            r.volume = v;
            r.muted = m;
        }
    }
    true
}

/// How long to leave a speaker alone after it has failed to answer `fails` times in a row: 5 s, then
/// doubling up to 2 minutes; the room being used is asked again within 10 s.
fn ask_again_after(fails: u32, selected: bool) -> Duration {
    let secs = 5u64.saturating_mul(1u64 << fails.saturating_sub(1).min(5));
    Duration::from_secs(secs.min(if selected { 10 } else { 120 }))
}

/// What the poller remembers about each speaker it asks: how often it failed in a row, when to ask next,
/// and whether an ask is still waiting. A speaker on a network this computer can't reach (the office
/// speakers, at home) would otherwise cost a connection timeout on every pass and hold up all the rest.
struct Ask {
    fails: u32,
    next: Instant,
    busy: bool,
}

fn asks() -> &'static Mutex<HashMap<String, Ask>> {
    static ASKS: std::sync::OnceLock<Mutex<HashMap<String, Ask>>> = std::sync::OnceLock::new();
    ASKS.get_or_init(Default::default)
}

/// May the speaker at `ip` be asked now? If so it is marked as being asked.
fn ask_begin(ip: &str) -> bool {
    let Ok(mut m) = asks().lock() else { return true };
    let a = m.entry(ip.to_string()).or_insert(Ask { fails: 0, next: Instant::now(), busy: false });
    if a.busy || Instant::now() < a.next {
        return false;
    }
    a.busy = true;
    true
}

fn ask_end(ip: &str, answered: bool, selected: bool) {
    let Ok(mut m) = asks().lock() else { return };
    if let Some(a) = m.get_mut(ip) {
        a.busy = false;
        if answered {
            a.fails = 0;
            a.next = Instant::now();
        } else {
            a.fails = a.fails.saturating_add(1);
            a.next = Instant::now() + ask_again_after(a.fails, selected);
        }
    }
}

/// The poller's way to ask a group how it is: in its own thread, so a speaker that is slow or can't be
/// reached doesn't hold up the others, and not at all while it is being left alone after failing.
fn poll_in_background(b: &Backend, gid: &str, full: bool, selected: bool) {
    let Some(ip) = b.lock().coordinator_ip(gid) else { return };
    if !ask_begin(&ip) {
        return;
    }
    let (b2, gid) = (b.clone(), gid.to_string());
    thread::spawn(move || {
        let answered = poll_one(&b2, &gid, full);
        ask_end(&ip, answered, selected);
    });
}

/// Record whether the speaker at `ip` answered.
fn mark(b: &Backend, ip: &str, result: Result<(), String>) {
    let mut s = b.lock();
    for h in s.households.iter_mut() {
        for r in h.rooms.iter_mut().filter(|r| r.ip == ip) {
            match &result {
                Ok(()) => {
                    r.online = Some(true);
                    r.last_seen = Some(Instant::now());
                    r.problem.clear();
                }
                Err(e) => {
                    r.online = Some(false);
                    r.problem = e.clone();
                }
            }
        }
    }
}

fn looks_like_lost_contact(e: &str) -> bool {
    let l = e.to_lowercase();
    ["connection", "timed out", "timeout", "unreachable", "network is down", "broken pipe", "reset by peer", "no route"].iter().any(|k| l.contains(k))
}

/// Find the speakers again after sleep or a dropped connection: their last known
/// addresses first, then a fresh search in case they moved. Never switches to the demo.
pub fn reconnect(b: &Backend, ctx: &Waker, asked: bool) {
    {
        let mut s = b.lock();
        if s.reconnecting || s.phase != Phase::Live {
            return;
        }
        s.reconnecting = true;
    }
    ctx.request_repaint();
    crate::sources::local::refresh_address();
    let attempts = if asked { 3 } else { 8 };
    let mut ok = false;
    for attempt in 0..attempts {
        if try_reconnect(b) {
            ok = true;
            break;
        }
        ctx.request_repaint();
        thread::sleep(Duration::from_secs((2 + attempt as u64 * 2).min(10)));
        crate::sources::local::refresh_address();
    }
    {
        let mut s = b.lock();
        s.reconnecting = false;
        s.failures = 0;
        if ok {
            s.toast(crate::t!("Reconnected to your speakers"), false);
            crate::known::save(&s.households);
        } else {
            for h in s.households.iter_mut() {
                for r in h.rooms.iter_mut() {
                    r.online = Some(false);
                    if r.problem.is_empty() {
                        r.problem = crate::t!("Not answering").into();
                    }
                }
            }
            s.toast(crate::t!("Your speakers aren't answering. Check they're on and on the same network, then choose Reconnect."), true);
        }
    }
    if ok {
        poll_everything(b);
        let gid = b.lock().selected_group.clone();
        if let Some(g) = gid {
            let _ = load_queue(b, &g);
        }
    }
    ctx.request_repaint();
}

fn try_reconnect(b: &Backend) -> bool {
    let targets: Vec<(usize, String, Vec<String>)> = {
        let s = b.lock();
        s.households.iter().enumerate().map(|(i, h)| (i, h.id.clone(), h.rooms.iter().map(|r| r.ip.clone()).collect())).collect()
    };
    // Each system is asked on its own thread: one on a network this computer can't reach takes a
    // connection timeout per address, and must not hold up the ones that are here.
    let mut firsts: Vec<_> = thread::scope(|scope| {
        let asked: Vec<_> = targets.iter().map(|(_, id, ips)| scope.spawn(move || ips.iter().find_map(|ip| discovery::household_again(ip, id).ok()))).collect();
        asked.into_iter().map(|h| h.join().ok().flatten()).collect()
    });
    if targets.is_empty() {
        return true;
    }
    let mut found_any = false;
    let mut missing: Vec<String> = vec![];
    let mut searched: Option<Vec<discovery::Found>> = None;
    for (n, (i, id, _)) in targets.into_iter().enumerate() {
        let mut fresh = firsts[n].take();
        if fresh.is_none() {
            let found = searched.get_or_insert_with(|| discovery::search(Duration::from_millis(2500)));
            for f in found.iter() {
                if f.household.as_ref().is_some_and(|h| h != &id) {
                    continue;
                }
                if let Ok(h) = discovery::household_from(&f.ip, f.household.clone()) {
                    if h.id == id {
                        fresh = Some(h);
                        break;
                    }
                }
            }
        }
        match fresh {
            Some(new) => {
                found_any = true;
                let mut s = b.lock();
                if let Some(old) = s.households.get(i) {
                    let merged = merge_household(old, new);
                    s.households[i] = merged;
                }
                s.ensure_selection();
            }
            None => missing.push(id),
        }
    }
    let mut s = b.lock();
    drop_repeated_systems(&mut s);
    // A system that wasn't found is marked on its own: finding the others is a reconnection.
    if found_any {
        for h in s.households.iter_mut().filter(|h| missing.contains(&h.id)) {
            for r in h.rooms.iter_mut() {
                r.online = Some(false);
                r.problem = crate::t!("Not answering at its last known address").into();
            }
        }
    }
    found_any
}

/// A speaker that was reset and then set up in a system already listed shows up twice once it
/// reports its new system: keep the first, which now has every room of it.
fn drop_repeated_systems(s: &mut AppState) {
    let mut i = 0;
    while i < s.households.len() {
        if s.households[..i].iter().any(|h| h.id == s.households[i].id) {
            s.households.remove(i);
            if s.active > i {
                s.active -= 1;
            }
            s.active = s.active.min(s.households.len().saturating_sub(1));
        } else {
            i += 1;
        }
    }
}

/// Ask every room for its state at once, so one slow speaker doesn't hold up the rest.
fn poll_everything(b: &Backend) {
    let gids: Vec<String> = b.lock().households.iter().flat_map(|h| h.groups.iter().map(|g| g.id.clone())).collect();
    thread::scope(|scope| {
        for g in &gids {
            scope.spawn(move || poll_one(b, g, true));
        }
    });
}

fn poller(b: Backend, ctx: Waker) {
    let mut tick: u64 = 0;
    // Wall-clock time keeps running while the computer sleeps; a big jump means it just woke.
    let mut last_wall = std::time::SystemTime::now();
    loop {
        thread::sleep(Duration::from_millis(1000));
        tick += 1;
        let now = std::time::SystemTime::now();
        let gap = now.duration_since(last_wall).unwrap_or_default();
        last_wall = now;
        let woke = gap > Duration::from_secs(15);
        let failing = b.lock().failures >= 3;
        if woke || failing {
            if woke {
                // Give the network a moment to come back after waking.
                thread::sleep(Duration::from_secs(2));
            }
            let (b2, ctx2) = (b.clone(), ctx.clone());
            thread::spawn(move || reconnect(&b2, &ctx2, false));
        }
        let (phase, selected, others) = {
            let s = b.lock();
            let selected = s.selected_group.clone();
            // Every system is watched, not just the one on show: the phone apps list them all, and without this the other system was only looked at every 20 seconds or so.
            let others: Vec<String> = s.households.iter().flat_map(|h| h.groups.iter().map(|g| g.id.clone())).filter(|g| Some(g) != selected.as_ref()).collect();
            (s.phase, selected, others)
        };
        match phase {
            Phase::Live => {
                // A system whose list of services we don't have yet is asked again about once a minute.
                if tick % 60 == 3 && catalogues_missing(&b) {
                    fetch_music_services(&b);
                }
                // When the speakers report changes themselves, asking is only a safety net.
                let quiet = |g: &str| events_reliable(&b, g);
                if let Some(g) = &selected {
                    if quiet(g) {
                        if tick.is_multiple_of(SAFETY_NET_SELECTED) {
                            poll_in_background(&b, g, true, true);
                        }
                    } else {
                        poll_in_background(&b, g, tick.is_multiple_of(2), true);
                    }
                }
                for g in &others {
                    let every = if quiet(g) { SAFETY_NET_OTHERS } else { 4 };
                    if tick.is_multiple_of(every) {
                        poll_in_background(&b, g, false, false);
                    }
                }
                let every = if events_topology_reliable(&b) { SAFETY_NET_TOPOLOGY } else { 20 };
                if tick.is_multiple_of(every) {
                    let _ = refresh_topology(&b);
                }
                if tick.is_multiple_of(60) {
                    remember_speakers(&b);
                }
                if tick.is_multiple_of(5) {
                    keep_links_in_step(&b);
                    track_episodes(&b);
                    track_history(&b);
                }
                if tick.is_multiple_of(120) && !b.lock().reconnecting {
                    let (b2, ctx2) = (b.clone(), ctx.clone());
                    thread::spawn(move || background_scan(&b2, &ctx2));
                }
            }
            Phase::Demo => {
                let mut s = b.lock();
                demo::tick(&mut s);
            }
            _ => {}
        }
        {
            let mut s = b.lock();
            s.toasts.retain(|t| t.at.elapsed() < Duration::from_secs(6));
        }
        ctx.request_repaint();
    }
}

/// Ask each room about its model (read-only). `rooms` is (name, address, model name as listed);
/// the demo system makes up details from the model name instead.
fn s2_reports(rooms: &[(String, String, String)], demo: bool) -> Vec<crate::s2::RoomReport> {
    rooms
        .iter()
        .filter_map(|(name, ip, model)| {
            let details = if demo { Some(demo_details(model)) } else { speaker::device_details(ip) }?;
            let verdict = crate::s2::assess(&details);
            Some(crate::s2::RoomReport { room: name.clone(), details, verdict })
        })
        .collect()
}

/// Made-up details for the demo system's S1 rooms: the "Connect" ones are the ambiguous kind,
/// the rest are first-generation Zone Players.
fn demo_details(model: &str) -> crate::s2::Details {
    let connect = model.to_lowercase().contains("connect");
    crate::s2::Details {
        model_name: format!("Sonos {model}"),
        model_number: if connect { "ZP120" } else { "ZP100" }.into(),
        hardware: "1.16.3.1-2.0".into(),
        software_generation: 1,
    }
}

/// Looks for a newer Roomtone: a few seconds after start-up and then once a day while the
/// setting is on, and whenever *Check now* is pressed. Only ever reads the project's release page.
/// Keep a note of the speakers' clock (the home's local time), which quiet hours go by.
fn clock_keeper(b: Backend) {
    loop {
        let ip = {
            let s = b.lock();
            if s.phase == Phase::Demo {
                None
            } else {
                s.any_ip()
            }
        };
        let wait = match ip.and_then(|ip| speaker::local_time_now(&ip)) {
            Some((h, m, sec)) => {
                b.lock().clock = Some((Instant::now(), h * 3600 + m * 60 + sec));
                Duration::from_secs(600)
            }
            None => Duration::from_secs(10),
        };
        thread::sleep(wait);
    }
}

/// One alarm being raised: which room group, and from where to where, over how long.
struct Rise {
    started: Instant,
    from: u8,
    to: u8,
    total_secs: u64,
    /// The last volume sent, to tell if someone else has taken the volume over since.
    sent: u8,
}

/// The alarm that fades in and is ringing in a group of rooms: one set to fade, in one of the
/// group's rooms, that started within the last `duration_min` minutes by the clock `now` (a
/// minute of the day).
pub fn fading_alarm<'a>(alarms: &'a [Alarm], members: &[String], now: u32) -> Option<&'a Alarm> {
    alarms
        .iter()
        .filter(|a| a.enabled && crate::model::fades(a) && members.contains(&a.room_uuid))
        .filter(|a| {
            let since = (now + 1440 - (a.hour * 60 + a.minute) % 1440) % 1440;
            since <= a.duration_min.max(1)
        })
        .min_by_key(|a| (now + 1440 - (a.hour * 60 + a.minute) % 1440) % 1440)
}

/// Raise the volume of a ringing alarm that fades in, a step at a time from its quiet start.
/// It stops when the alarm does (stopped or snoozed), and gives way at once if anyone else
/// changes the volume (or a volume limit holds it down).
fn alarm_fader(b: Backend) {
    let mut rising: HashMap<String, Rise> = HashMap::new();
    let mut done: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut asked = Instant::now() - Duration::from_secs(3600);
    loop {
        thread::sleep(Duration::from_secs(2));
        let mut sends: Vec<Cmd> = vec![];
        {
            let s = b.lock();
            if !matches!(s.phase, Phase::Live | Phase::Demo) {
                continue;
            }
            // Fading alarms are kept in the list so a ringing one is known at once.
            let any = !s.config.alarm_fades.is_empty() || s.alarms.as_ref().is_some_and(|l| l.iter().any(crate::model::fades));
            if any && s.alarms.is_none() && asked.elapsed() > Duration::from_secs(300) {
                asked = Instant::now();
                sends.push(Cmd::LoadAlarms);
            }
            let alarms = s.alarms.clone().unwrap_or_default();
            let now = s.local_minute();
            let groups: Vec<&Group> = s.households.iter().flat_map(|h| h.groups.iter()).collect();
            // A group is finished with once its alarm stops, the rise is complete, or someone
            // else has taken the volume over; it isn't started again until the alarm has stopped.
            done.retain(|gid| groups.iter().any(|g| &g.id == gid && g.alarm_ringing));
            rising.retain(|gid, r| {
                let g = groups.iter().find(|g| &g.id == gid);
                let keep = g.is_some_and(|g| g.alarm_ringing && g.volume.abs_diff(r.sent) <= 3) && r.sent != r.to;
                if !keep && g.is_some_and(|g| g.alarm_ringing) {
                    done.insert(gid.clone());
                }
                keep
            });
            for g in groups.iter().filter(|g| g.alarm_ringing) {
                if let Some(r) = rising.get_mut(&g.id) {
                    let v = crate::model::fade_volume(r.from, r.to, r.started.elapsed().as_secs(), r.total_secs);
                    if v != r.sent {
                        r.sent = v;
                        sends.push(Cmd::GroupVolume(g.id.clone(), v));
                    }
                    continue;
                }
                if done.contains(&g.id) {
                    continue;
                }
                let Some(now) = now else { continue };
                if let Some(a) = fading_alarm(&alarms, &g.members, now) {
                    let from = crate::model::fade_start(a.volume);
                    rising.insert(g.id.clone(), Rise { started: Instant::now(), from, to: a.volume, total_secs: a.fade_min as u64 * 60, sent: from });
                    // Make sure it really does start quietly.
                    if g.volume != from {
                        sends.push(Cmd::GroupVolume(g.id.clone(), from));
                    }
                }
            }
        }
        for c in sends {
            b.send(c);
        }
    }
}

/// With *keep_down* on, turn a room back down when something else has turned it over its limit.
fn volume_guard(b: Backend) {
    let mut last: HashMap<String, Instant> = HashMap::new();
    loop {
        thread::sleep(Duration::from_secs(3));
        let over = {
            let s = b.lock();
            if !s.config.volume_limits.keep_down || s.phase != Phase::Live {
                continue;
            }
            crate::limits::rooms_over(&s)
        };
        for (room, cap) in over {
            if last.get(&room).is_none_or(|t| t.elapsed() > Duration::from_secs(15)) {
                last.insert(room.clone(), Instant::now());
                b.send(Cmd::RoomVolume(room, cap));
            }
        }
    }
}

fn version_checker(b: Backend, ctx: Waker) {
    thread::sleep(Duration::from_secs(5));
    ask_at_startup(&b);
    loop {
        if version_check_due(&b) {
            check_for_new_version(&b, &ctx, &crate::version::fetch_over_https);
        }
        thread::sleep(Duration::from_secs(20));
    }
}

/// A fresh start knows nothing about newer versions, so look once straight away (if switched on)
/// instead of waiting for the day to pass.
fn ask_at_startup(b: &Backend) {
    let mut s = b.lock();
    if s.config.check_new_versions {
        s.version_check_asked = true;
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Is it time to look (asked for, or switched on and a day has passed)?
fn version_check_due(b: &Backend) -> bool {
    let s = b.lock();
    if s.version_check_asked {
        return true;
    }
    if !s.config.check_new_versions {
        return false;
    }
    // After a failed look, wait longer each time instead of asking every few seconds.
    let wait = if s.version_failures > 0 { crate::version::retry_after(s.version_failures).as_secs() } else { 0 };
    let since_failure = now_secs().saturating_sub(s.version_failed_at);
    since_failure >= wait && now_secs().saturating_sub(s.config.last_version_check) >= crate::version::EVERY.as_secs()
}

/// One look, with `fetch` standing in for the network (so tests don't use it).
fn check_for_new_version(b: &Backend, ctx: &Waker, fetch: &dyn Fn(&str) -> Result<String, String>) {
    {
        let mut s = b.lock();
        s.version_checking = true;
        s.version_check_asked = false;
    }
    ctx.request_repaint();
    let outcome = crate::version::check(crate::help::REPO_URL, env!("CARGO_PKG_VERSION"), fetch);
    {
        let mut s = b.lock();
        let first_time = matches!(&outcome, crate::version::Outcome::Newer(r) if s.new_version != crate::version::Outcome::Newer(r.clone()));
        if let crate::version::Outcome::Newer(r) = &outcome {
            if first_time {
                s.toast(crate::t!("Roomtone {version} is available. See Settings.", version = r.version), false);
            }
        }
        if matches!(outcome, crate::version::Outcome::Failed(_)) {
            s.version_failures = s.version_failures.saturating_add(1);
            s.version_failed_at = now_secs();
        } else {
            s.version_failures = 0;
            s.config.last_version_check = now_secs();
        }
        if first_time && !matches!(s.update_download, crate::update::Download::Working(..)) {
            s.update_download = Default::default();
        }
        s.new_version = outcome;
        s.version_checking = false;
    }
    let cfg = b.lock().config.clone();
    let _ = cfg.save();
    ctx.request_repaint();
}

/// Fetch the installer for this computer from the newer release, on a thread of its own.
fn start_update_download(b: &Backend, ctx: &Waker) {
    use crate::update::Download;
    let release = {
        let mut s = b.lock();
        let crate::version::Outcome::Newer(r) = &s.new_version else { return };
        if matches!(s.update_download, Download::Working(..)) {
            return;
        }
        let r = r.clone();
        let Some(asset) = crate::update::pick_asset(&r, crate::update::Platform::here()) else { return };
        s.update_download = Download::Working(0, asset.size);
        r
    };
    let (b2, ctx2) = (b.clone(), ctx.clone());
    thread::spawn(move || {
        let Some(asset) = crate::update::pick_asset(&release, crate::update::Platform::here()).cloned() else { return };
        let mut last = (std::time::Instant::now(), 0u64);
        let result = crate::update::download(&release, &asset, &crate::update::downloads_dir(), |done, total| {
            // Not more than a few times a second.
            if last.0.elapsed() >= Duration::from_millis(250) || done == total {
                last = (std::time::Instant::now(), done);
                b2.lock().update_download = Download::Working(done, total);
                ctx2.request_repaint();
            }
        });
        b2.lock().update_download = match result {
            Ok(path) => Download::Ready(path),
            Err(e) => Download::Failed(e),
        };
        ctx2.request_repaint();
    });
}

/// Count what each group has been playing for a while into the listening history, and keep
/// *Recently played* in step with it. Does nothing when history is switched off.
fn track_history(b: &Backend) {
    let playing: Vec<(String, Option<Item>)> = {
        let s = b.lock();
        if !s.config.remember_history || s.phase != Phase::Live {
            return;
        }
        s.households.iter().flat_map(|h| h.groups.iter()).map(|g| (g.id.clone(), (g.now.transport == Transport::Playing).then(|| g.now.as_item()).flatten())).collect()
    };
    let mut changed = false;
    for (gid, item) in &playing {
        changed |= crate::history::observe(gid, item.as_ref());
    }
    if changed {
        crate::history::flush(false);
        b.lock().recent = crate::history::recent(12);
    }
}

/// A podcast episode just started in a group: remember it, and pick up where the person left
/// off if they'd listened before.
fn episode_started(b: &Backend, gid: &str, ip: &str, item: &Item) {
    let resume = crate::sources::progress::start(item);
    if let Some(g) = b.lock().group_mut(gid) {
        g.episode = Some((item.uri.clone(), Instant::now()));
    }
    if let Some(pos) = resume {
        let (b2, ip2) = (b.clone(), ip.to_string());
        thread::spawn(move || {
            // The speaker needs a moment to start before it can be moved.
            for attempt in 0..3 {
                thread::sleep(Duration::from_millis(if attempt == 0 { 1500 } else { 2000 }));
                if speaker::seek(&ip2, pos).is_ok() {
                    b2.lock().toast(crate::t!("Resuming where you left off"), false);
                    return;
                }
            }
        });
    }
}

/// Every few seconds: note where each group's podcast episode has got to, and stop tracking
/// a group once it plays something else.
fn track_episodes(b: &Backend) {
    use crate::sources::progress;
    let mut s = b.lock();
    for h in s.households.iter_mut() {
        for g in h.groups.iter_mut() {
            let Some((key, since)) = g.episode.clone() else { continue };
            let same = progress::title_of(&key).is_some_and(|t| t == g.now.title);
            if (!same || g.now.is_empty()) && since.elapsed() > Duration::from_secs(12) {
                g.episode = None;
                continue;
            }
            if same && g.now.transport != Transport::Stopped && !g.now.is_stream {
                progress::record(&key, g.now.live_position(), g.now.duration);
            }
        }
    }
    drop(s);
    progress::flush(false);
}

/// A backup file, or a playlist file (M3U or CSV) read as a backup with one playlist in it.
fn load_backup_file(path: &std::path::Path) -> Result<crate::backup::Backup, String> {
    if crate::m3u::is_m3u(path) || crate::csv::is_csv(path) || crate::pls_xspf::is_pls(path) || crate::pls_xspf::is_xspf(path) {
        let bytes = std::fs::read(path).map_err(|e| crate::t!("Couldn't open the backup: {error}", error = e))?;
        let text = String::from_utf8_lossy(&bytes);
        let parsed = if crate::pls_xspf::is_pls(path) {
            crate::pls_xspf::parse_pls(&text, path.parent(), &crate::sources::local::item_for_path)
        } else if crate::pls_xspf::is_xspf(path) {
            crate::pls_xspf::parse_xspf(&text, path.parent(), &crate::sources::local::item_for_path)
        } else if crate::csv::is_csv(path) {
            crate::csv::parse(&text, path.parent(), &crate::sources::local::item_for_path, &crate::sources::local::item_for_name)
        } else {
            crate::m3u::parse(&text, path.parent(), &crate::sources::local::item_for_path)
        }
        .map_err(|e| crate::t!("Couldn't use that file: {error}", error = e))?;
        let title = parsed.title.unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        return Ok(crate::backup::Backup {
            roomtone_backup: crate::backup::FORMAT,
            created: now,
            app_version: crate::version::full(),
            sonos_playlists: vec![crate::backup::PlaylistBackup { title, tracks: parsed.tracks }],
            import_notes: parsed.notes,
            ..Default::default()
        });
    }
    let text = std::fs::read_to_string(path).map_err(|e| crate::t!("Couldn't open the backup: {error}", error = e))?;
    crate::backup::Backup::parse(&text).map_err(|e| crate::t!("Couldn't use that file: {error}", error = e))
}

/// The active system as the backup code sees it: the real speakers, or the demo system.
struct ActiveSystem {
    b: Backend,
    /// `None` for the demo system.
    ip: Option<String>,
    generation: String,
    rooms: Vec<(String, String)>,
}

/// Restore a backup onto each of these systems (household ids), one after another. Roomtone's own
/// lists and settings are put back once, with the first. One system gives the plain report; several
/// give one report each, named by system.
fn restore_onto(b: &Backend, path: &std::path::Path, sections: crate::backup::Sections, targets: &[String]) -> Result<Option<Cmd>, String> {
    let backup = load_backup_file(path)?;
    let mut reports: Vec<(String, crate::backup::Report)> = vec![];
    let mut cfg = b.lock().config.clone();
    for (n, hid) in targets.iter().enumerate() {
        let (system, name) = system_for(b, hid);
        // Sign-ins and settings of the app aren't per system: once is enough.
        let sections = if n == 0 { sections } else { crate::backup::Sections { app: false, ..sections } };
        let report = backup.restore(system.as_ref().map(|s| s as &dyn crate::backup::SystemAccess), &mut cfg, sections, hid);
        reports.push((name, report));
        if let Some(sys) = &system {
            if let Ok(list) = crate::backup::SystemAccess::alarms(sys) {
                if b.lock().household().is_some_and(|h| &h.id == hid) {
                    b.lock().alarms = Some(list);
                }
            }
        }
    }
    {
        let mut s = b.lock();
        s.config = cfg;
        // The demo system keeps its lists in this cache; real speakers are asked again.
        if s.phase != Phase::Demo {
            s.browse.remove("FV:2");
            s.browse.remove("SQ:");
        }
        s.backup_preview = None;
        s.backup_result = Some(if reports.len() == 1 { BackupResult::Restored(reports.remove(0).1) } else { BackupResult::RestoredEach(reports) });
    }
    let cfg = b.lock().config.clone();
    if let Err(e) = cfg.save() {
        b.lock().toast(crate::t!("Couldn't save settings: {error}", error = e), true);
    }
    Ok(None)
}

/// Keep systems in step: for each source system, what each other system is missing from its
/// favorites, playlists and alarms (by title and address, playlist name, alarm room and time), as a
/// preview (`dry`) or added for real. Only adds, never changes or removes. With `from`, one way
/// from that system to the others; without it, every system to every other (a union).
fn sync_systems(b: &Backend, ids: &[String], sections: crate::backup::Sections, from: Option<&str>, dry: bool) -> Result<Option<Cmd>, String> {
    let sections = crate::backup::Sections { app: false, ..sections };
    let cfg = b.lock().config.clone();
    let mut by_target: Vec<(String, crate::backup::Report)> = vec![];
    let sources: Vec<&String> = ids.iter().filter(|id| from.is_none_or(|f| f == id.as_str())).collect();
    for src in sources {
        let (Some(from_sys), from_name) = system_for(b, src) else {
            return Err(crate::t!("Couldn't reach the {system} system, so nothing was changed.", system = system_label(b, src)).to_string());
        };
        let _ = from_name;
        let (backup, _notes) = crate::backup::Backup::build(Some(&from_sys as &dyn crate::backup::SystemAccess), &cfg, sections, 0);
        for dst in ids.iter().filter(|d| *d != src) {
            let (Some(to_sys), to_name) = system_for(b, dst) else {
                return Err(crate::t!("Couldn't reach the {system} system, so nothing was changed.", system = system_label(b, dst)).to_string());
            };
            let report = if dry {
                backup.plan(&to_sys, sections)
            } else {
                let mut scratch = crate::config::Config::default();
                backup.restore(Some(&to_sys as &dyn crate::backup::SystemAccess), &mut scratch, sections, dst)
            };
            match by_target.iter_mut().find(|(n, _)| *n == to_name) {
                Some((_, total)) => merge_reports(total, report),
                None => by_target.push((to_name, report)),
            }
        }
    }
    let mut s = b.lock();
    if !dry && s.phase != Phase::Demo {
        s.browse.remove("FV:2");
        s.browse.remove("SQ:");
    }
    if dry {
        s.sync_result = None;
        s.sync_preview = Some(by_target);
    } else {
        s.sync_preview = None;
        s.sync_result = Some(by_target);
    }
    Ok(None)
}

fn system_label(b: &Backend, household: &str) -> String {
    b.lock().households.iter().find(|h| h.id == household).map(|h| h.system.label().to_string()).unwrap_or_default()
}

fn merge_reports(into: &mut crate::backup::Report, from: crate::backup::Report) {
    let add = |a: &mut crate::backup::Counts, c: &crate::backup::Counts| {
        a.favorites += c.favorites;
        a.playlists += c.playlists;
        a.alarms += c.alarms;
        a.app += c.app;
    };
    add(&mut into.added, &from.added);
    add(&mut into.skipped, &from.skipped);
    add(&mut into.failed, &from.failed);
    into.notes.extend(from.notes);
    into.would.extend(from.would);
}

/// A system by household id, as the backup code sees it, and its name for showing.
fn system_for(b: &Backend, household: &str) -> (Option<ActiveSystem>, String) {
    let s = b.lock();
    let Some(h) = s.households.iter().find(|h| h.id == household) else { return (None, String::new()) };
    let name = s.system_title(&h.id);
    let demo = s.phase == Phase::Demo;
    let ip = if demo { None } else { h.rooms.first().map(|r| r.ip.clone()) };
    if !demo && (s.phase != Phase::Live || ip.is_none()) {
        return (None, name);
    }
    (Some(ActiveSystem { b: b.clone(), ip, generation: h.system.label().to_string(), rooms: h.rooms.iter().map(|r| (r.uuid.clone(), r.name.clone())).collect() }), name)
}

/// The system a backup or restore works on, if there is one.
fn active_system(b: &Backend) -> Option<ActiveSystem> {
    let s = b.lock();
    let h = s.household()?;
    let demo = s.phase == Phase::Demo;
    let ip = if demo { None } else { Some(s.any_ip()?) };
    if !demo && s.phase != Phase::Live {
        return None;
    }
    Some(ActiveSystem { b: b.clone(), ip, generation: h.system.label().to_string(), rooms: h.rooms.iter().map(|r| (r.uuid.clone(), r.name.clone())).collect() })
}

impl ActiveSystem {
    /// The songs of one playlist (an item from the system's playlist list).
    fn playlist_tracks(&self, playlist: &Item) -> Result<Vec<Item>, String> {
        match &self.ip {
            Some(ip) => speaker::browse(ip, &playlist.id).map(|mut tracks| {
                crate::sources::memory::enrich(&mut tracks);
                tracks
            }),
            None => Ok(match self.b.lock().browse.get(&playlist.id) {
                Some(Browse::Ready(v)) => v.clone(),
                _ => demo::browse(&playlist.id),
            }),
        }
    }
}

impl crate::backup::SystemAccess for ActiveSystem {
    fn generation(&self) -> String {
        self.generation.clone()
    }
    fn rooms(&self) -> Vec<(String, String)> {
        self.rooms.clone()
    }
    fn favorites(&self) -> Result<Vec<Item>, String> {
        match &self.ip {
            Some(ip) => speaker::browse(ip, "FV:2"),
            None => Ok(match self.b.lock().browse.get("FV:2") {
                Some(Browse::Ready(v)) => v.clone(),
                _ => demo::browse("FV:2"),
            }),
        }
    }
    fn playlists(&self) -> Result<Vec<crate::backup::PlaylistBackup>, String> {
        match &self.ip {
            Some(ip) => speaker::playlists_with_tracks(ip),
            None => {
                let list = match self.b.lock().browse.get("SQ:") {
                    Some(Browse::Ready(v)) => v.clone(),
                    _ => demo::browse("SQ:"),
                };
                Ok(list
                    .into_iter()
                    .map(|p| {
                        let tracks = match self.b.lock().browse.get(&p.id) {
                            Some(Browse::Ready(v)) => v.clone(),
                            _ => demo::browse(&p.id),
                        };
                        crate::backup::PlaylistBackup { title: p.title, tracks }
                    })
                    .collect())
            }
        }
    }
    fn alarms(&self) -> Result<Vec<Alarm>, String> {
        match &self.ip {
            Some(ip) => {
                let mut list = speaker::alarms(ip)?;
                apply_fades(&self.b, &mut list);
                Ok(list)
            }
            None => Ok(self.b.lock().alarms.clone().unwrap_or_default()),
        }
    }
    fn add_favorite(&self, item: &Item) -> Result<(), String> {
        match &self.ip {
            Some(ip) => speaker::add_favorite(ip, item),
            None => {
                demo::add_favorite_quiet(&mut self.b.lock(), item);
                Ok(())
            }
        }
    }
    fn create_playlist(&self, title: &str, tracks: &[Item]) -> Result<(), String> {
        match &self.ip {
            Some(ip) => speaker::create_playlist(ip, title, tracks),
            None => {
                demo::add_playlist_quiet(&mut self.b.lock(), title, tracks);
                Ok(())
            }
        }
    }
    fn save_alarm(&self, alarm: &Alarm) -> Result<(), String> {
        match &self.ip {
            Some(ip) => {
                let mut on_speaker = alarm.clone();
                if crate::model::fades(alarm) {
                    on_speaker.volume = crate::model::fade_start(alarm.volume);
                }
                let id = speaker::save_alarm(ip, &on_speaker)?;
                remember_fade(&self.b, &id, alarm);
                Ok(())
            }
            None => {
                demo::apply(&mut self.b.lock(), &Cmd::SaveAlarm(alarm.clone()));
                Ok(())
            }
        }
    }
}

/// With speaker events working, a group is asked about this often (in seconds) as a safety net
/// (the playback position is counted on the screen between answers).
const SAFETY_NET_SELECTED: u64 = 10;
const SAFETY_NET_OTHERS: u64 = 30;
const SAFETY_NET_TOPOLOGY: u64 = 60;

/// Are events switched on and reliably reporting for this group's coordinator?
fn events_reliable(b: &Backend, gid: &str) -> bool {
    let ip = {
        let s = b.lock();
        if !s.config.speaker_events {
            return false;
        }
        s.coordinator_ip(gid)
    };
    ip.is_some_and(|ip| events::hub().reliable(&ip, Kind::Transport))
}

/// Are events reliably reporting changes of room layout for every system?
fn events_topology_reliable(b: &Backend) -> bool {
    let ips: Vec<String> = {
        let s = b.lock();
        if !s.config.speaker_events {
            return false;
        }
        s.households.iter().filter_map(|h| h.rooms.first().map(|r| r.ip.clone())).collect()
    };
    !ips.is_empty() && ips.iter().all(|ip| events::hub().reliable(ip, Kind::Topology))
}

/// Every speaker and kind of event we want to hear about right now.
fn wanted_subscriptions(b: &Backend) -> Vec<(String, Kind)> {
    let s = b.lock();
    let mut out = vec![];
    for h in &s.households {
        let reachable = |r: &&Room| r.online != Some(false) && !r.ip.is_empty();
        if let Some(first) = h.rooms.iter().find(reachable) {
            out.push((first.ip.clone(), Kind::Topology));
        }
        for r in h.rooms.iter().filter(reachable) {
            out.push((r.ip.clone(), Kind::Rendering));
        }
        for g in &h.groups {
            if let Some(r) = h.room(&g.coordinator).filter(|r| r.online != Some(false) && !r.ip.is_empty()) {
                out.push((r.ip.clone(), Kind::Transport));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0).then((a.1 as u8).cmp(&(b.1 as u8))));
    out.dedup();
    out
}

/// Which group does a notice from this speaker concern?
fn group_for_notice(s: &AppState, ip: &str, kind: Kind) -> Option<String> {
    s.households.iter().flat_map(|h| h.groups.iter().map(move |g| (h, g))).find_map(|(h, g)| {
        let hit = match kind {
            Kind::Transport => h.room(&g.coordinator).is_some_and(|r| r.ip == ip),
            _ => g.members.iter().any(|m| h.room(m).is_some_and(|r| r.ip == ip)),
        };
        hit.then(|| g.id.clone())
    })
}

/// Speaker events: keep the subscriptions in line with the speakers we know while the setting
/// is on, and turn each notice into a fresh read of just the group or layout that changed.
fn events_manager(b: Backend, ctx: Waker) {
    let syncing = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut running = false;
    let mut last_sync: Option<Instant> = None;
    loop {
        thread::sleep(Duration::from_millis(200));
        let (on, live) = {
            let s = b.lock();
            (s.config.speaker_events, s.phase == Phase::Live)
        };
        if !(on && live) {
            if running && !syncing.load(Ordering::SeqCst) {
                events::hub().stop(1400);
                running = false;
                last_sync = None;
                b.lock().events = Default::default();
                ctx.request_repaint();
            }
            continue;
        }
        if last_sync.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) && !syncing.swap(true, Ordering::SeqCst) {
            running = true;
            last_sync = Some(Instant::now());
            // Subscribing waits on each speaker, so it runs beside the notices.
            let (b2, ctx2, flag) = (b.clone(), ctx.clone(), syncing.clone());
            thread::spawn(move || {
                let wanted = wanted_subscriptions(&b2);
                events::hub().sync(&wanted, 1400);
                b2.lock().events = events::hub().summary();
                flag.store(false, Ordering::SeqCst);
                ctx2.request_repaint();
            });
        }
        let notices = events::hub().take_notices();
        if notices.is_empty() {
            continue;
        }
        let mut groups: Vec<String> = vec![];
        let mut layout = false;
        {
            let s = b.lock();
            for n in &notices {
                if n.kind == Kind::Topology {
                    layout = true;
                } else if let Some(g) = group_for_notice(&s, &n.ip, n.kind) {
                    if !groups.contains(&g) {
                        groups.push(g);
                    }
                }
            }
        }
        if layout {
            let _ = refresh_topology(&b);
        }
        for g in &groups {
            poll_one(&b, g, true);
        }
        b.lock().events = events::hub().summary();
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn a_speaker_still_settling_after_a_layout_change_is_asked_again() {
        let mut calls = 0;
        let r = retry_while_settling(5, Duration::from_millis(1), || {
            calls += 1;
            if calls < 3 {
                Err("AddHTSatellite was refused (HTTP 500, code 800)".into())
            } else {
                Ok(())
            }
        });
        assert_eq!((r, calls), (Ok(()), 3));
        // Any other refusal comes straight back, and so does the last one.
        let mut calls = 0;
        let r = retry_while_settling(5, Duration::from_millis(1), || {
            calls += 1;
            Err("no route to host".into())
        });
        assert_eq!((r, calls), (Err("no route to host".to_string()), 1));
        let mut calls = 0;
        let r = retry_while_settling(3, Duration::from_millis(1), || {
            calls += 1;
            Err("AddHTSatellite was refused (HTTP 500, code 800)".into())
        });
        assert!(r.is_err() && calls == 3);
    }

    use crate::test_support::{demo_backend, isolate, wait_for};

    #[test]
    fn a_speaker_that_does_not_answer_is_asked_less_and_less_often() {
        let secs = |fails, selected| ask_again_after(fails, selected).as_secs();
        assert_eq!([1, 2, 3, 4, 5, 6, 9].map(|n| secs(n, false)), [5, 10, 20, 40, 80, 120, 120]);
        assert_eq!([1, 2, 3, 9].map(|n| secs(n, true)), [5, 10, 10, 10], "the room in use is asked again within 10 s");
    }

    #[test]
    fn a_failed_speaker_is_left_alone_until_its_time_and_never_asked_twice_at_once() {
        let ip = "test-ask-gate.invalid";
        assert!(ask_begin(ip), "a new speaker is asked");
        assert!(!ask_begin(ip), "not while an ask is still waiting");
        ask_end(ip, false, false);
        assert!(!ask_begin(ip), "after a failure it is left alone for a while");
        ask_end(ip, true, false);
        assert!(ask_begin(ip), "an answer clears the wait at once");
        ask_end(ip, true, false);
    }

    #[test]
    fn podcast_episodes_resume_track_and_can_be_marked_played() {
        use crate::sources::progress::{self, Status};
        let b = demo_backend();
        let wait = Duration::from_secs(10);
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let url = format!("https://test.example/{unique}.mp3");
        let episode = Item { id: format!("POD:EP/{url}"), uri: url.clone(), title: "A long episode".into(), duration: 3000.0, source: "podcasts".into(), ..Default::default() };
        let gid = b.lock().selected_group.clone().expect("a group is selected");

        // Listened to 15 minutes before: it should pick up a few seconds earlier.
        assert_eq!(progress::start(&episode), None, "first time: from the start");
        progress::record(&url, 900.0, 3000.0);
        assert_eq!(progress::status(&url), Status::InProgress { left: 2100.0 });
        assert!(progress::continue_list(50).iter().any(|e| e.item.uri == url), "it's offered under Continue listening");

        b.send_and_wait(Cmd::PlayItem(gid.clone(), episode.clone(), PlayHow::Now), wait).unwrap();
        {
            let s = b.lock();
            let (_, g) = s.find_group(&gid).unwrap();
            assert_eq!(g.episode.as_ref().map(|(k, _)| k.as_str()), Some(url.as_str()), "the group knows it's playing an episode");
            assert!((g.now.live_position() - 897.0).abs() < 5.0, "resumed at {}", g.now.live_position());
        }

        // Marking it played takes it off Continue listening; unmarking starts it fresh.
        b.send_and_wait(Cmd::MarkEpisode(episode.clone(), true), wait).unwrap();
        assert_eq!(progress::status(&url), Status::Played);
        assert!(!progress::continue_list(50).iter().any(|e| e.item.uri == url));
        b.send_and_wait(Cmd::MarkEpisode(episode.clone(), false), wait).unwrap();
        assert_eq!(progress::status(&url), Status::New);
    }

    #[test]
    fn keeping_systems_in_step_previews_first_and_never_removes() {
        use crate::backup::Sections;
        let b = demo_backend();
        let wait = Duration::from_secs(10);
        let ids: Vec<String> = b.lock().households.iter().map(|h| h.id.clone()).collect();
        assert_eq!(ids.len(), 2);
        let lists = Sections { favorites: true, playlists: true, alarms: true, app: false };
        b.send_and_wait(Cmd::PreviewSync(ids.clone(), lists, None), wait).unwrap();
        {
            let s = b.lock();
            let preview = s.sync_preview.as_ref().expect("a preview");
            assert_eq!(preview.len(), 2, "one entry per system");
            assert!(s.sync_result.is_none());
        }
        let before = b.lock().alarms.clone();
        b.send_and_wait(Cmd::ApplySync(ids.clone(), lists, Some(ids[0].clone())), wait).unwrap();
        {
            let s = b.lock();
            assert!(s.sync_preview.is_none() && s.sync_result.as_ref().is_some_and(|r| r.len() == 1), "one way gives the one target");
            assert_eq!(s.alarms.as_ref().map(|a| a.len()), before.as_ref().map(|a| a.len()), "nothing was removed");
        }
        b.send_and_wait(Cmd::DismissSync, wait).unwrap();
        assert!(b.lock().sync_result.is_none());
    }

    #[test]
    fn a_backup_can_be_restored_to_each_chosen_system() {
        use crate::backup::Sections;
        let b = demo_backend();
        let wait = Duration::from_secs(10);
        let dir = std::env::temp_dir().join(format!("roomtone-multi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("b.json");
        b.send_and_wait(Cmd::SaveBackup(file.clone(), Sections::default()), wait).unwrap();
        let ids: Vec<String> = b.lock().households.iter().map(|h| h.id.clone()).collect();
        assert_eq!(ids.len(), 2, "the demo has two systems");
        // One system: the plain report. Two: one report each, named by system.
        b.send_and_wait(Cmd::RestoreBackupTo(file.clone(), Sections::default(), vec![ids[0].clone()]), wait).unwrap();
        assert!(matches!(b.lock().backup_result, Some(BackupResult::Restored(_))));
        b.send_and_wait(Cmd::RestoreBackupTo(file.clone(), Sections::default(), ids.clone()), wait).unwrap();
        match &b.lock().backup_result {
            Some(BackupResult::RestoredEach(list)) => {
                assert_eq!(list.len(), 2);
                assert!(list.iter().all(|(name, _)| name.contains("system")), "{list:?}");
            }
            other => panic!("expected a report per system: {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_backup_can_be_saved_read_and_restored_on_the_demo_system() {
        use crate::backup::{Backup, Sections};
        let b = demo_backend();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("backup-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("demo.json");
        let wait = Duration::from_secs(10);

        b.send_and_wait(Cmd::SaveBackup(file.clone(), Sections::default()), wait).unwrap();
        let saved = Backup::parse(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert!(!saved.sonos_favorites.is_empty() && !saved.sonos_playlists.is_empty() && !saved.alarms.is_empty(), "the demo system has all three");
        assert!(matches!(b.lock().backup_result, Some(BackupResult::Saved { .. })));

        // Restoring what's already there adds nothing.
        b.send_and_wait(Cmd::RestoreBackup(file.clone(), Sections::default()), wait).unwrap();
        match &b.lock().backup_result {
            Some(BackupResult::Restored(r)) => assert_eq!(r.added.favorites + r.added.playlists + r.added.alarms, 0, "{r:?}"),
            other => panic!("{other:?}"),
        }

        // A backup with something new in it: read it (preview), then restore.
        let mut more = saved.clone();
        more.sonos_favorites.push(Item { title: "Restored radio".into(), uri: "x-rincon-mp3radio://restored".into(), ..Default::default() });
        more.sonos_playlists
            .push(crate::backup::PlaylistBackup { title: "Restored mix".into(), tracks: vec![Item { title: "Song".into(), uri: "x://song".into(), ..Default::default() }] });
        // The test settings folder lasts between runs, so make the station new every time.
        let unique = format!("http://restored/{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        more.app.stations.push(crate::config::Station { name: "Restored station".into(), url: unique.clone(), genre: String::new() });
        std::fs::write(&file, more.to_json().unwrap()).unwrap();
        b.send_and_wait(Cmd::ReadBackup(file.clone()), wait).unwrap();
        let counts = b.lock().backup_preview.as_ref().map(|(_, s)| s.counts).expect("a preview is shown");
        assert_eq!(counts.favorites, saved.sonos_favorites.len() + 1);
        b.send_and_wait(Cmd::RestoreBackup(file.clone(), Sections::default()), wait).unwrap();
        {
            let s = b.lock();
            assert!(s.backup_preview.is_none());
            match &s.backup_result {
                Some(BackupResult::Restored(r)) => {
                    assert_eq!((r.added.favorites, r.added.playlists, r.added.app), (1, 1, 1), "{r:?}");
                    assert_eq!(r.failed.total(), 0, "{r:?}");
                }
                other => panic!("{other:?}"),
            }
            assert!(s.config.stations.iter().any(|x| x.url == unique));
            let favs = match s.browse.get("FV:2") {
                Some(Browse::Ready(v)) => v.clone(),
                _ => demo::browse("FV:2"),
            };
            assert!(favs.iter().any(|f| f.title == "Restored radio"));
        }
        b.send_and_wait(Cmd::DismissBackup, wait).unwrap();
        assert!(b.lock().backup_result.is_none());
        // A file that isn't a backup is refused with a message, not a crash.
        std::fs::write(&file, "{\"hello\": 1}").unwrap();
        assert!(b.send_and_wait(Cmd::ReadBackup(file), wait).is_err());
    }

    #[test]
    fn only_a_silent_system_can_be_forgotten_and_never_the_last() {
        let b = demo_backend();
        let wait = Duration::from_secs(10);
        let (first, second) = {
            let s = b.lock();
            (s.households[0].id.clone(), s.households[1].id.clone())
        };
        for r in b.lock().households[0].rooms.iter_mut() {
            r.online = Some(true);
        }
        assert!(b.send_and_wait(Cmd::ForgetSystem(first.clone()), wait).is_err(), "one that answers stays");
        for r in b.lock().households[0].rooms.iter_mut() {
            r.online = Some(false);
        }
        b.lock().active = 0;
        b.send_and_wait(Cmd::ForgetSystem(first.clone()), wait).unwrap();
        {
            let s = b.lock();
            assert!(s.households.iter().all(|h| h.id != first));
            assert_eq!(s.households[s.active].id, second, "the shown system moved to one that is left");
        }
        for r in b.lock().households[0].rooms.iter_mut() {
            r.online = Some(false);
        }
        let n = b.lock().households.len();
        if n == 1 {
            assert!(b.send_and_wait(Cmd::ForgetSystem(second), wait).is_err(), "the last one stays");
        }
    }

    #[test]
    fn one_playlist_can_be_exported_and_imported() {
        use crate::backup::Backup;
        let b = demo_backend();
        let wait = Duration::from_secs(10);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("backup-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("one-playlist.json");
        let playlist = demo::browse("SQ:").into_iter().next().expect("the demo has playlists");

        b.send_and_wait(Cmd::ExportPlaylist(playlist.clone(), file.clone()), wait).unwrap();
        let saved = Backup::parse(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(saved.sonos_playlists.len(), 1, "just the one playlist");
        assert_eq!(saved.sonos_playlists[0].title, playlist.title);
        assert!(!saved.sonos_playlists[0].tracks.is_empty());
        assert!(saved.sonos_favorites.is_empty() && saved.alarms.is_empty() && saved.app == Default::default(), "nothing else comes with it");

        // As a file to import: it's recognised, and since the demo already has it, it's skipped.
        b.send_and_wait(Cmd::ReadBackup(file.clone()), wait).unwrap();
        assert_eq!(b.lock().backup_preview.as_ref().map(|(_, s)| s.counts.playlists), Some(1));
        b.send_and_wait(Cmd::RestoreBackup(file.clone(), crate::backup::Sections::default()), wait).unwrap();
        match &b.lock().backup_result {
            Some(BackupResult::Restored(r)) => assert_eq!((r.added.playlists, r.skipped.playlists), (0, 1), "{r:?}"),
            other => panic!("{other:?}"),
        }
        // A playlist that isn't there yet is added, songs and all.
        let mut renamed = saved.clone();
        renamed.sonos_playlists[0].title = format!("Copy {}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        std::fs::write(&file, renamed.to_json().unwrap()).unwrap();
        b.send_and_wait(Cmd::RestoreBackup(file, crate::backup::Sections::default()), wait).unwrap();
        let result = b.lock().backup_result.clone();
        match result {
            Some(BackupResult::Restored(r)) => assert_eq!(r.added.playlists, 1, "{r:?}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_playlist_can_be_exported_as_m3u_and_imported_again() {
        use crate::backup::Sections;
        let b = demo_backend();
        let wait = Duration::from_secs(10);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("backup-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("road trip.m3u8");
        let playlist = demo::browse("SQ:").into_iter().next().expect("the demo has playlists");

        b.send_and_wait(Cmd::ExportPlaylist(playlist.clone(), file.clone()), wait).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("#EXTM3U\n#PLAYLIST:"), "{text}");
        assert!(text.contains("#EXTINF:"));

        // Read it as an import: its songs come back under the playlist's name.
        b.send_and_wait(Cmd::ReadBackup(file.clone()), wait).unwrap();
        let counts = b.lock().backup_preview.as_ref().map(|(_, s)| s.counts).expect("a preview is shown");
        assert_eq!((counts.playlists, counts.favorites, counts.alarms), (1, 0, 0));
        // Same name as one that's already there: skipped, with nothing lost or duplicated.
        b.send_and_wait(Cmd::RestoreBackup(file.clone(), Sections::default()), wait).unwrap();
        let result = b.lock().backup_result.clone();
        match result {
            Some(BackupResult::Restored(r)) => assert_eq!(r.added.playlists + r.skipped.playlists, 1, "{r:?}"),
            other => panic!("{other:?}"),
        }
        // A file that isn't a song list is refused with a message.
        std::fs::write(&file, "#EXTM3U\n#EXT-X-VERSION:3\n").unwrap();
        assert!(b.send_and_wait(Cmd::ReadBackup(file), wait).is_err());
    }

    #[test]
    fn a_playlist_can_be_exported_as_csv_and_imported_again() {
        use crate::backup::Sections;
        let b = demo_backend();
        let wait = Duration::from_secs(10);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("backup-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("spreadsheet list.csv");
        let playlist = demo::browse("SQ:").into_iter().next().expect("the demo has playlists");

        b.send_and_wait(Cmd::ExportPlaylist(playlist.clone(), file.clone()), wait).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("\u{feff}Title,Artist,Album,Duration (seconds),Address\r\n"), "{text}");

        // The demo's songs have made-up addresses, so add one the app can use and read it back.
        let with_address = format!("{text}Extra song,Some Band,,95,https://cdn.example/extra.mp3\r\n");
        std::fs::write(&file, with_address).unwrap();
        b.send_and_wait(Cmd::ReadBackup(file.clone()), wait).unwrap();
        let counts = b.lock().backup_preview.as_ref().map(|(_, s)| s.counts).expect("a preview is shown");
        assert_eq!((counts.playlists, counts.favorites, counts.alarms), (1, 0, 0));
        b.send_and_wait(Cmd::RestoreBackup(file.clone(), Sections::default()), wait).unwrap();
        let result = b.lock().backup_result.clone();
        match result {
            // Named after the file ("spreadsheet list"), so it's a new playlist.
            Some(BackupResult::Restored(r)) if r.added.playlists + r.skipped.playlists == 1 => {}
            other => panic!("{other:?}"),
        }
        // Not a song list: refused with a message.
        std::fs::write(&file, "Colour,Size\nred,3\n").unwrap();
        assert!(b.send_and_wait(Cmd::ReadBackup(file), wait).is_err());
    }

    #[test]
    fn rooms_can_be_arranged_and_the_order_is_kept() {
        let b = demo_backend();
        let wait = Duration::from_secs(10);
        // Work on a copy of the demo's first system to check the ordering rules themselves.
        let h = b.lock().households[0].clone();
        let ids: Vec<String> = h.groups.iter().map(|g| g.id.clone()).collect();
        assert!(ids.len() >= 3, "the demo has several groups");
        let names = |order: &[String]| -> Vec<String> { h.ordered_groups(order).iter().map(|g| g.id.clone()).collect() };
        assert_eq!(names(&[]), ids, "no order chosen: the speakers' own");
        let last_room = h.groups.last().unwrap().members[0].clone();
        let mut shown = names(std::slice::from_ref(&last_room));
        assert_eq!(shown[0], h.groups.last().unwrap().id, "a listed room comes first, the others follow in their own order");
        shown.remove(0);
        assert_eq!(shown, ids[..ids.len() - 1], "the rest keep their order");
        assert!(h.order_after_move(&[], &ids[0], -1).is_none(), "the first can't go up");
        assert!(h.order_after_move(&[], ids.last().unwrap(), 1).is_none(), "the last can't go down");
        assert!(h.order_after_move(&[], "nope", 1).is_none());

        // Moving through the app: the second card goes up, and that sticks.
        let second = ids[1].clone();
        b.send_and_wait(Cmd::MoveGroup(second.clone(), -1), wait).unwrap();
        let (shown, saved) = {
            let s = b.lock();
            let h = &s.households[0];
            (h.ordered_groups(&s.config.room_order).iter().map(|g| g.id.clone()).collect::<Vec<_>>(), s.config.room_order.clone())
        };
        assert_eq!(shown[0], second);
        assert_eq!(shown[1], ids[0]);
        assert!(!saved.is_empty());
        // (It's saved with the rest of the settings; the settings file is shared by every test
        // here, so its contents aren't checked, only that the order is in the app's config.)
        // The other system is untouched by moving rooms in this one.
        let other: Vec<String> = b.lock().households[1].groups.iter().map(|g| g.id.clone()).collect();
        let s = b.lock();
        let still: Vec<String> = s.households[1].ordered_groups(&s.config.room_order).iter().map(|g| g.id.clone()).collect();
        assert_eq!(still, other);
        drop(s);
        // Put it back so other tests see the speakers' own order.
        b.send_and_wait(Cmd::MoveGroup(second, 1), wait).unwrap();
    }

    #[test]
    fn the_s2_check_reports_every_room_without_changing_anything() {
        let b = demo_backend();
        let hid = b.lock().households.iter().find(|h| h.system == System::S1).map(|h| h.id.clone()).expect("the demo has an S1 system");
        let rooms = b.lock().households.iter().find(|h| h.id == hid).map(|h| h.rooms.len()).unwrap();
        b.send_and_wait(Cmd::CheckS2(hid.clone()), Duration::from_secs(10)).unwrap();
        assert!(wait_for(10, || matches!(b.lock().s2.get(&hid), Some(S2State::Done(_)))), "the look finishes");
        let state = b.lock().s2.get(&hid).cloned();
        let Some(S2State::Done(reports)) = state else { panic!("no report") };
        assert_eq!(reports.len(), rooms, "one line per room");
        let sum = crate::s2::summarize(&reports);
        assert_eq!(sum.already + sum.can + sum.cannot + sum.check, rooms);
        assert!(sum.cannot + sum.check > 0, "the demo's old speakers aren't all fine");
        // An unknown system is a plain error.
        assert!(b.send_and_wait(Cmd::CheckS2("nope".into()), Duration::from_secs(10)).is_err());
    }

    /// **Changes real speakers** (and puts them back): splits a stereo pair with Roomtone's own commands, looks at
    /// the rooms, then makes the pair again. No audio. Needs both speakers in one system, already paired, and
    /// `ROOMTONE_PAIR_TEST=1` (plus `HOME` set to a scratch folder):
    /// `ROOMTONE_PAIR_TEST=1 cargo test real_stereo_pair_round_trip -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_stereo_pair_round_trip() {
        if std::env::var_os("ROOMTONE_PAIR_TEST").is_none() {
            eprintln!("Set ROOMTONE_PAIR_TEST=1 to run this (it changes real speakers).");
            return;
        }
        let t0 = Instant::now();
        let step = |what: &str| eprintln!("[{:>5.1}s] {what}", t0.elapsed().as_secs_f32());
        step("starting");
        let b = Backend::start_with(Waker::none(), false, Options { serve_local_music: false, search_network: true });
        let wait = Duration::from_secs(60);
        assert!(wait_for(40, || b.lock().phase == Phase::Live && b.lock().households.iter().any(|h| h.system == System::S2)), "found the speakers");
        step("speakers found");
        b.lock().config.allow_layout = true;
        let rooms =
            |b: &Backend| b.lock().households.iter().filter(|h| h.system == System::S2).flat_map(|h| h.rooms.iter().map(|r| format!("{} ({})", r.name, r.ip))).collect::<Vec<_>>();
        b.send_and_wait(Cmd::LoadLayout, wait).unwrap();
        let listed = rooms(&b);
        let pair = {
            let s = b.lock();
            let l = s.layout.as_ref().expect("layout read");
            eprintln!("start: pairs={:?} rooms={:?}", l.pairs.iter().map(|p| (&p.name, &p.left, &p.right)).collect::<Vec<_>>(), listed);
            l.pairs.first().cloned().expect("a stereo pair to start from")
        };
        step("splitting");
        b.send_and_wait(Cmd::SplitPair(pair.left.clone()), wait).unwrap();
        step("split sent");
        b.send_and_wait(Cmd::LoadLayout, wait).unwrap();
        let split_rooms = rooms(&b);
        let pairs_now = b.lock().layout.as_ref().unwrap().pairs.len();
        eprintln!("after split: pairs={pairs_now} rooms={split_rooms:?}");
        assert_eq!(pairs_now, 0, "the pair is gone");
        step("making the pair again");
        b.send_and_wait(Cmd::CreatePair(pair.left.clone(), pair.right.clone()), wait).unwrap();
        step("pair sent");
        b.send_and_wait(Cmd::LoadLayout, wait).unwrap();
        let back = rooms(&b);
        let pairs_now = b.lock().layout.as_ref().unwrap().pairs.len();
        eprintln!("after making it again: pairs={pairs_now} rooms={back:?}");
        assert_eq!(pairs_now, 1, "the pair is back");
        assert!(split_rooms.len() > back.len(), "the right speaker is hidden again");
    }

    /// **Changes real speakers** (and puts them back): takes the rear speakers (and sub) off a real soundbar and
    /// adds them straight back, which a Beam refused for about 20 s (HTTP 500, code 800) before Roomtone asked again.
    /// No audio. Needs a soundbar with satellites bonded and `ROOMTONE_BAR_TEST=1` (plus `HOME` set to a scratch folder):
    /// `ROOMTONE_BAR_TEST=1 cargo test real_soundbar_remove_and_add_straight_away -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_soundbar_remove_and_add_straight_away() {
        if std::env::var_os("ROOMTONE_BAR_TEST").is_none() {
            eprintln!("Set ROOMTONE_BAR_TEST=1 to run this (it changes real speakers).");
            return;
        }
        let t0 = Instant::now();
        let step = |what: &str| eprintln!("[{:>5.1}s] {what}", t0.elapsed().as_secs_f32());
        let b = Backend::start_with(Waker::none(), false, Options { serve_local_music: false, search_network: true });
        let wait = Duration::from_secs(120);
        assert!(wait_for(40, || b.lock().phase == Phase::Live && b.lock().households.iter().any(|h| h.system == System::S2)), "found the speakers");
        b.send_and_wait(Cmd::LoadLayout, wait).unwrap();
        let set = b.lock().layout.as_ref().expect("layout read").sets.first().cloned().expect("a soundbar with satellites to start from");
        eprintln!("start: {} with {:?}", set.name, set.satellites.iter().map(|x| (&x.name, x.role)).collect::<Vec<_>>());
        step("removing every satellite");
        b.send_and_wait(Cmd::RemoveSatellites(set.bar.clone(), set.satellites.iter().map(|x| x.uuid.clone()).collect()), wait).unwrap();
        step("adding them straight back");
        let add: Vec<_> = set.satellites.iter().map(|x| (x.uuid.clone(), x.role)).collect();
        b.send_and_wait(Cmd::AddSatellites(set.bar.clone(), add), wait).unwrap();
        step("done");
        b.send_and_wait(Cmd::LoadLayout, wait).unwrap();
        let back = b.lock().layout.as_ref().unwrap().set_for(&set.bar).cloned().expect("the set is back");
        assert_eq!(back.satellites.len(), set.satellites.len(), "every satellite is bonded again");
    }

    /// Plays a station from a service with no sign-in (TuneIn) on a real S2 room for a few seconds, quietly,
    /// then pauses it and puts the volume back: `ROOMTONE_PLAY_TEST=Den cargo test real_tunein_plays -- --ignored --nocapture`.
    /// It makes sound. The settings are the test home's, so nothing is saved to the real app.
    #[test]
    #[ignore = "makes sound on a real speaker: set ROOMTONE_PLAY_TEST to a room name"]
    fn real_tunein_plays() {
        let Ok(room) = std::env::var("ROOMTONE_PLAY_TEST") else { return };
        let b = Backend::start_with(Waker::none(), false, Options { serve_local_music: false, search_network: true });
        let wait = Duration::from_secs(60);
        assert!(wait_for(40, || b.lock().phase == Phase::Live && b.lock().households.iter().any(|h| h.system == System::S2)), "found the speakers");
        assert!(wait_for(20, || !b.lock().music_services.is_empty()), "the system's service list arrived");
        let gid = {
            let s = b.lock();
            let h = s.households.iter().find(|h| h.rooms.iter().any(|r| r.name == room)).expect("the room");
            let uuid = h.rooms.iter().find(|r| r.name == room).unwrap().uuid.clone();
            h.groups.iter().find(|g| g.members.contains(&uuid)).expect("its group").id.clone()
        };
        let before = {
            let s = b.lock();
            let (_, g) = s.find_group(&gid).unwrap();
            (g.volume, g.now.transport, g.now.title.clone())
        };
        eprintln!("before: volume {} {:?} {:?}", before.0, before.1, before.2);
        // ROOMTONE_PLAY_SEARCH="325:Radio 2" plays the first playable search hit of a service already signed
        // in to (by the link test) instead of connecting TuneIn.
        let (station, folder) = if let Ok(spec) = std::env::var("ROOMTONE_PLAY_SEARCH") {
            let (sid, term) = spec.split_once(':').expect("sid:term");
            let cfg = b.lock().config.clone();
            let hits = crate::sources::search(&format!("svc:{sid}"), term, &cfg).unwrap();
            // The first playable hit, or the first thing inside the first folder (an album) that plays.
            let direct = hits.iter().find(|i| !i.is_container && !i.uri.is_empty()).cloned();
            let hit = direct.unwrap_or_else(|| {
                let mut next = hits.iter().find(|i| i.is_container).cloned().expect("a hit to open");
                for _ in 0..3 {
                    let inside = crate::sources::browse(&next.id, &cfg).unwrap();
                    if let Some(p) = inside.iter().find(|i| !i.is_container && !i.uri.is_empty()) {
                        return p.clone();
                    }
                    next = inside.into_iter().find(|i| i.is_container).expect("something to open");
                }
                panic!("nothing playable within three levels")
            });
            (hit, format!("search {term}"))
        } else {
            b.send_and_wait(Cmd::ConnectService(254), wait).unwrap();
            let cfg = b.lock().config.clone();
            let acc = cfg.account(254).expect("TuneIn connected without a sign-in").clone();
            eprintln!("connected: {} auth {} account number {}", acc.name, acc.auth, acc.number());
            let top = crate::sources::browse("SVC:254/root", &cfg).unwrap();
            let folder = top.iter().find(|i| i.is_container).expect("a folder").clone();
            let stations = crate::sources::browse(&folder.id, &cfg).unwrap();
            let station = stations.iter().find(|i| !i.is_container && !i.uri.is_empty()).expect("a station").clone();
            (station, folder.title)
        };
        let sid_playing: u32 = station.source.strip_prefix("svc:").and_then(|x| x.parse().ok()).unwrap_or(254);
        eprintln!("playing {:?} from {:?}: {}", station.title, folder, station.uri);
        b.send_and_wait(Cmd::GroupVolume(gid.clone(), 12), wait).unwrap();
        b.send_and_wait(Cmd::PlayItem(gid.clone(), station.clone(), PlayHow::Now), wait).unwrap();
        let playing = wait_for(25, || {
            let s = b.lock();
            s.find_group(&gid).is_some_and(|(_, g)| g.now.transport == Transport::Playing)
        });
        thread::sleep(Duration::from_secs(6));
        {
            let s = b.lock();
            let (_, g) = s.find_group(&gid).unwrap();
            eprintln!("during: playing={playing} transport {:?} title {:?} artist {:?} uri {:?}", g.now.transport, g.now.title, g.now.artist, g.now.uri);
            eprintln!("account number now {:?}", s.config.account(sid_playing).map(|a| a.sn));
        }
        // Put it back as it was.
        b.send_and_wait(Cmd::Pause(gid.clone()), wait).unwrap();
        b.send_and_wait(Cmd::GroupVolume(gid.clone(), before.0), wait).unwrap();
        assert!(playing, "the station started playing");
    }

    /// Signs in to a service that needs it (BBC Sounds is 325) on a real system, waiting up to 5 minutes for the
    /// person to approve on the service's page (the address is printed), then browses, searches and plays one
    /// item quietly for a few seconds: `ROOMTONE_LINK_TEST=325 ROOMTONE_PLAY_TEST=Den cargo test real_service_link -- --ignored --nocapture`.
    /// It makes sound. The sign-in is saved only to the test home's settings.
    #[test]
    #[ignore = "needs a person to approve a sign-in, and makes sound: set ROOMTONE_LINK_TEST and ROOMTONE_PLAY_TEST"]
    fn real_service_link_and_play() {
        let (Ok(sid), Ok(room)) = (std::env::var("ROOMTONE_LINK_TEST"), std::env::var("ROOMTONE_PLAY_TEST")) else { return };
        let sid: u32 = sid.parse().unwrap();
        let b = Backend::start_with(Waker::none(), false, Options { serve_local_music: false, search_network: true });
        let wait = Duration::from_secs(60);
        assert!(wait_for(40, || b.lock().phase == Phase::Live && b.lock().households.iter().any(|h| h.system == System::S2)), "found the speakers");
        assert!(wait_for(20, || !b.lock().music_services.is_empty()), "the system's service list arrived");
        let gid = {
            let s = b.lock();
            let h = s.households.iter().find(|h| h.rooms.iter().any(|r| r.name == room)).expect("the room");
            let uuid = h.rooms.iter().find(|r| r.name == room).unwrap().uuid.clone();
            h.groups.iter().find(|g| g.members.contains(&uuid)).expect("its group").id.clone()
        };
        let volume = b.lock().find_group(&gid).map(|(_, g)| g.volume).unwrap();
        b.send_and_wait(Cmd::ConnectService(sid), wait).unwrap();
        let mut said = false;
        let end = Instant::now() + Duration::from_secs(300);
        loop {
            let link = b.lock().link.clone();
            if let Some(l) = &link {
                if !said && !l.url.is_empty() {
                    said = true;
                    eprintln!("SIGN-IN PAGE: {} code {:?}", l.url, l.code);
                }
                if l.done || l.failed {
                    eprintln!("link: {} done={} failed={}", l.status, l.done, l.failed);
                    break;
                }
            }
            assert!(Instant::now() < end, "no approval within 5 minutes");
            thread::sleep(Duration::from_millis(500));
        }
        let cfg = b.lock().config.clone();
        let acc = cfg.account(sid).expect("connected").clone();
        eprintln!("connected: {} ({}) account number {}", acc.name, acc.auth, acc.number());
        let top = crate::sources::browse(&format!("SVC:{sid}/root"), &cfg).unwrap();
        eprintln!("root: {:?}", top.iter().take(8).map(|i| i.title.clone()).collect::<Vec<_>>());
        for term in ["news", "jazz"] {
            match crate::sources::search(&format!("svc:{sid}"), term, &cfg) {
                Ok(r) => eprintln!("search {term}: {} results, first {:?}", r.len(), r.first().map(|i| (i.title.clone(), i.class.clone()))),
                Err(e) => eprintln!("search {term} failed: {e}"),
            }
        }
        let playable = {
            let mut found = None;
            'outer: for folder in top.iter().filter(|i| i.is_container).take(4) {
                let Ok(items) = crate::sources::browse(&folder.id, &cfg) else { continue };
                for it in items.iter().take(30) {
                    if !it.is_container && !it.uri.is_empty() {
                        found = Some((folder.title.clone(), it.clone()));
                        break 'outer;
                    }
                }
            }
            found
        };
        let Some((folder, item)) = playable else {
            eprintln!("nothing directly playable in the first folders");
            return;
        };
        eprintln!("playing {:?} from {:?}: {}", item.title, folder, item.uri);
        b.send_and_wait(Cmd::GroupVolume(gid.clone(), 12), wait).unwrap();
        let result = b.send_and_wait(Cmd::PlayItem(gid.clone(), item.clone(), PlayHow::Now), wait);
        eprintln!("play request: {result:?}");
        let playing = wait_for(25, || b.lock().find_group(&gid).is_some_and(|(_, g)| g.now.transport == Transport::Playing));
        thread::sleep(Duration::from_secs(6));
        {
            let s = b.lock();
            let (_, g) = s.find_group(&gid).unwrap();
            eprintln!("during: playing={playing} transport {:?} title {:?} artist {:?} uri {:?}", g.now.transport, g.now.title, g.now.artist, g.now.uri);
            eprintln!("account number now {:?}", s.config.account(sid).map(|a| a.sn));
        }
        b.send_and_wait(Cmd::Pause(gid.clone()), wait).unwrap();
        b.send_and_wait(Cmd::GroupVolume(gid.clone(), volume), wait).unwrap();
    }

    /// Read-only check of the S2 report against real speakers (prints models and verdicts only):
    /// `ROOMTONE_SPEAKER=<ip> cargo test real_speaker_s2_report -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_speaker_s2_report() {
        let Ok(ip) = std::env::var("ROOMTONE_SPEAKER") else {
            eprintln!("Set ROOMTONE_SPEAKER=<ip> to run this.");
            return;
        };
        let reports = s2_reports(&[("room".into(), ip, String::new())], false);
        for r in &reports {
            eprintln!(
                "{} · {} · hardware {} · software generation {} → {:?}",
                r.details.model_name, r.details.model_number, r.details.hardware, r.details.software_generation, r.verdict
            );
        }
        assert!(!reports.is_empty(), "the speaker answers");
    }

    #[test]
    fn a_version_check_reports_and_remembers_when() {
        let b = demo_backend();
        let (ctx, current) = (Waker::none(), env!("CARGO_PKG_VERSION"));
        let newer = |_: &str| Ok(r#"{"tag_name":"v99.0.0","html_url":"https://github.com/ChrispyGee/Roomtone/releases/tag/v99.0.0"}"#.to_string());
        let same = move |_: &str| Ok(format!(r#"{{"tag_name":"v{current}"}}"#));
        let offline = |_: &str| Err("offline".to_string());

        // The scratch settings folder is shared between runs, so start from a known state.
        b.lock().config.check_new_versions = false;
        b.lock().config.last_version_check = 0;
        assert!(!version_check_due(&b), "switched off and nobody asked: no check");
        b.lock().version_check_asked = true;
        assert!(version_check_due(&b), "Check now works even when it's switched off");

        check_for_new_version(&b, &ctx, &newer);
        {
            let s = b.lock();
            assert!(matches!(&s.new_version, crate::version::Outcome::Newer(r) if r.version == "99.0.0"));
            assert!(!s.version_check_asked && !s.version_checking);
            assert!(s.config.last_version_check > 0, "the time of the look is kept");
            assert!(s.toasts.iter().any(|t| t.text.contains("99.0.0")), "said once");
        }
        let toasts_before = b.lock().toasts.len();
        check_for_new_version(&b, &ctx, &newer);
        assert!(b.lock().toasts.iter().filter(|t| t.text.contains("99.0.0")).count() <= toasts_before, "a second look at the same news doesn't say it again");

        check_for_new_version(&b, &ctx, &same);
        assert_eq!(b.lock().new_version, crate::version::Outcome::UpToDate);

        let kept = b.lock().config.last_version_check;
        check_for_new_version(&b, &ctx, &offline);
        {
            let s = b.lock();
            assert!(matches!(&s.new_version, crate::version::Outcome::Failed(m) if m == "offline"));
            assert_eq!(s.config.last_version_check, kept, "a failed look doesn't count, so it's tried again");
            assert_eq!(s.version_failures, 1);
        }
        // Switched on and a day overdue, but a look just failed: wait before asking again.
        {
            let mut s = b.lock();
            s.config.check_new_versions = true;
            s.config.last_version_check = now_secs() - crate::version::EVERY.as_secs() - 5;
            s.version_failed_at = now_secs();
        }
        assert!(!version_check_due(&b), "just failed: not straight away");
        b.lock().version_failed_at = now_secs() - crate::version::retry_after(1).as_secs() - 1;
        assert!(version_check_due(&b), "after the wait it tries again");
        b.lock().version_check_asked = true;
        b.lock().version_failed_at = now_secs();
        assert!(version_check_due(&b), "Check now ignores the wait");
        check_for_new_version(&b, &ctx, &same);
        assert_eq!(b.lock().version_failures, 0, "a good look clears the count");
        b.lock().config.check_new_versions = false;

        // Switched on: due after a day, not before.
        {
            let mut s = b.lock();
            s.config.check_new_versions = true;
            s.config.last_version_check = now_secs();
        }
        assert!(!version_check_due(&b));
        b.lock().config.last_version_check = now_secs() - crate::version::EVERY.as_secs() - 5;
        assert!(version_check_due(&b));
        b.lock().config.check_new_versions = false;

        // At start-up: looks straight away when switched on, even if it looked a minute ago.
        {
            let mut s = b.lock();
            s.config.last_version_check = now_secs();
            s.version_check_asked = false;
        }
        ask_at_startup(&b);
        assert!(!version_check_due(&b), "switched off: no look at start-up");
        b.lock().config.check_new_versions = true;
        ask_at_startup(&b);
        assert!(version_check_due(&b), "switched on: looks at start-up");
        b.lock().version_check_asked = false;
        b.lock().config.check_new_versions = false;
    }

    #[test]
    fn listening_history_can_be_switched_off_and_cleared() {
        let b = demo_backend();
        let wait = Duration::from_secs(10);
        // (The test settings file is shared by every test and keeps what an earlier run left, so
        // the default is checked on a fresh config, and the switch is set explicitly.)
        assert!(crate::config::Config::default().remember_history, "on by default");
        b.send_and_wait(Cmd::SetHistory(true), wait).unwrap();
        assert!(b.lock().config.remember_history);
        b.send_and_wait(Cmd::SetHistory(false), wait).unwrap();
        assert!(!b.lock().config.remember_history);
        b.lock().recent.push(Item { title: "Song".into(), uri: "x://song".into(), ..Default::default() });
        b.send_and_wait(Cmd::ClearHistory, wait).unwrap();
        assert!(b.lock().recent.is_empty(), "Recently played is emptied too");
        assert_eq!(crate::history::count(), 0);
        b.send_and_wait(Cmd::SetHistory(true), wait).unwrap();
        assert!(b.lock().config.remember_history);
        // The demo system's pretend songs are never added to the real history.
        track_history(&b);
        assert_eq!(crate::history::count(), 0);
    }

    #[test]
    fn a_program_that_finds_speakers_itself_starts_without_searching_the_network() {
        crate::test_support::isolate();
        let b = Backend::start_with(Waker::none(), false, Options { serve_local_music: false, search_network: false });
        std::thread::sleep(Duration::from_millis(500));
        let s = b.lock();
        assert!(s.households.is_empty(), "nothing is found until the program says where a speaker is");
        assert_ne!(s.phase, Phase::Live);
        assert_eq!(Options::default(), Options { serve_local_music: true, search_network: true }, "the desktop program keeps everything");
    }

    #[test]
    fn stream_look_ups_are_off_until_switched_on_and_the_demo_never_goes_online() {
        let b = demo_backend();
        let wait = Duration::from_secs(10);
        assert!(!crate::config::Config::default().probe_streams, "off by default");
        let url = "http://radio.example.com/live".to_string();
        b.send_and_wait(Cmd::SetProbeStreams(false), wait).unwrap();
        b.send_and_wait(Cmd::ProbeStream(url.clone()), wait).unwrap();
        assert!(b.lock().probes.is_empty(), "nothing is asked while it's off");
        b.send_and_wait(Cmd::SetProbeStreams(true), wait).unwrap();
        b.send_and_wait(Cmd::ProbeStream("x-sonosapi-stream:s1".into()), wait).unwrap();
        assert!(b.lock().probes.is_empty(), "only web addresses are asked");
        b.send_and_wait(Cmd::ProbeStream(url.clone()), wait).unwrap();
        let t0 = std::time::Instant::now();
        while !matches!(b.lock().probes.get(&url), Some(crate::stream_probe::State::Found(_))) {
            assert!(t0.elapsed() < wait, "the demo's made-up answer should arrive");
            thread::sleep(Duration::from_millis(20));
        }
        b.send_and_wait(Cmd::SetProbeStreams(false), wait).unwrap();
    }

    #[test]
    fn lyrics_are_off_until_switched_on_and_the_demo_never_goes_online() {
        let b = demo_backend();
        let wait = Duration::from_secs(10);
        assert!(!crate::config::Config::default().show_lyrics, "off by default");
        let ask = || Cmd::LoadLyrics("An Artist".into(), "A Song".into(), "An Album".into(), 200.0);
        let key = crate::lyrics::key("An Artist", "A Song");
        b.send_and_wait(Cmd::SetLyrics(false), wait).unwrap();
        b.send_and_wait(ask(), wait).unwrap();
        assert!(b.lock().lyrics.is_empty(), "nothing is looked up while it's off");
        b.send_and_wait(Cmd::SetLyrics(true), wait).unwrap();
        b.send_and_wait(ask(), wait).unwrap();
        let t0 = std::time::Instant::now();
        while !matches!(b.lock().lyrics.get(&key), Some(crate::lyrics::State::Found(_))) {
            assert!(t0.elapsed() < wait, "the demo's made-up lyrics should arrive");
            thread::sleep(Duration::from_millis(20));
        }
        b.send_and_wait(Cmd::SetLyrics(false), wait).unwrap();
    }

    /// The demo rooms have no network address; give each a made-up one.
    fn give_rooms_addresses(b: &Backend) {
        let mut s = b.lock();
        let mut n = 0;
        for h in s.households.iter_mut() {
            for r in h.rooms.iter_mut() {
                n += 1;
                r.ip = format!("10.0.0.{n}");
            }
        }
    }

    #[test]
    fn events_are_wanted_per_system_room_and_group() {
        let b = demo_backend();
        assert!(wanted_subscriptions(&b).is_empty(), "rooms without an address can't be subscribed to");
        give_rooms_addresses(&b);
        let wanted = wanted_subscriptions(&b);
        let s = b.lock();
        let rooms: usize = s.households.iter().map(|h| h.rooms.len()).sum();
        let groups: usize = s.households.iter().map(|h| h.groups.len()).sum();
        let of = |k: Kind| wanted.iter().filter(|(_, kind)| *kind == k).count();
        assert_eq!(of(Kind::Topology), s.households.len(), "one speaker per system reports the layout");
        assert_eq!(of(Kind::Rendering), rooms, "every room reports its volume");
        assert_eq!(of(Kind::Transport), groups, "every group's coordinator reports playback");
        let mut again = wanted.clone();
        again.dedup();
        assert_eq!(again.len(), wanted.len(), "nothing is asked for twice");
    }

    #[test]
    fn a_notice_points_at_the_right_group() {
        let b = demo_backend();
        give_rooms_addresses(&b);
        let s = b.lock();
        for h in &s.households {
            for g in &h.groups {
                let coordinator = h.room(&g.coordinator).unwrap().ip.clone();
                assert_eq!(group_for_notice(&s, &coordinator, Kind::Transport), Some(g.id.clone()));
                for m in &g.members {
                    let ip = h.room(m).unwrap().ip.clone();
                    assert_eq!(group_for_notice(&s, &ip, Kind::Rendering), Some(g.id.clone()), "a volume change belongs to the room's group");
                }
            }
        }
        assert_eq!(group_for_notice(&s, "203.0.113.9", Kind::Transport), None, "unknown speakers are ignored");
    }

    #[test]
    fn group_volume_scales_rooms_proportionally() {
        assert_eq!(scale_volume(20, 40, 20), 10);
        assert_eq!(scale_volume(30, 30, 60), 60);
        assert_eq!(scale_volume(80, 40, 100), 100, "never above 100");
        assert_eq!(scale_volume(10, 0, 25), 25, "from silence every room takes the new level");
    }

    #[test]
    fn startup_prefers_a_system_that_answers_over_one_remembered_from_another_network() {
        let mut s = AppState::default();
        demo::load(&mut s);
        assert!(s.households.len() >= 2);
        for r in s.households[0].rooms.iter_mut() {
            r.online = Some(false);
        }
        for r in s.households[1].rooms.iter_mut() {
            r.online = Some(true);
        }
        s.active = 0;
        prefer_reachable_system(&mut s);
        assert_eq!(s.active, 1);
        // Already on one that answers: stay.
        prefer_reachable_system(&mut s);
        assert_eq!(s.active, 1);
        // Nothing answers: stay where we are.
        for h in s.households.iter_mut() {
            for r in h.rooms.iter_mut() {
                r.online = Some(false);
            }
        }
        s.active = 0;
        prefer_reachable_system(&mut s);
        assert_eq!(s.active, 0);
    }

    #[test]
    fn a_failed_browse_is_asked_again_but_a_finished_one_is_kept() {
        let mut s = AppState::default();
        s.browse.insert("FV:2".into(), Browse::Failed("Browse: timed out".into()));
        optimistic(&mut s, &Cmd::Browse("FV:2".into()));
        assert!(matches!(s.browse.get("FV:2"), Some(Browse::Loading)), "asking again shows the spinner");
        s.browse.insert("SQ:".into(), Browse::Ready(vec![]));
        optimistic(&mut s, &Cmd::Browse("SQ:".into()));
        assert!(matches!(s.browse.get("SQ:"), Some(Browse::Ready(_))));
    }

    #[test]
    fn slider_drags_fold_into_the_latest() {
        assert_eq!(Cmd::GroupVolume("g".into(), 3).coalesce_key(), Cmd::GroupVolume("g".into(), 9).coalesce_key());
        assert_ne!(Cmd::RoomVolume("a".into(), 3).coalesce_key(), Cmd::RoomVolume("b".into(), 3).coalesce_key());
        assert!(Cmd::Play("g".into()).coalesce_key().is_none());
    }

    #[test]
    fn service_numbers_and_accounts_in_addresses() {
        assert_eq!(service_of("x-sonos-spotify:spotify%3atrack%3a1?sid=9&flags=8224&sn=3"), Some(9));
        assert_eq!(service_of("x-sonosapi-stream:s1?sid=254"), Some(254));
        assert_eq!(service_of("x-file-cifs://nas/a.mp3"), None);
        assert_eq!(with_account_number("x?sid=9&flags=1&sn=3", 5), "x?sid=9&flags=1&sn=5");
        assert_eq!(with_account_number("x?sid=9&sn=12&z=1", 2), "x?sid=9&sn=2&z=1");
        assert_eq!(with_account_number("x?sid=9", 4), "x?sid=9&sn=4");
    }

    #[test]
    fn notes_after_playing() {
        isolate();
        assert_eq!(played(PlayHow::Now, "Song"), "Playing Song");
        assert_eq!(played(PlayHow::Next, "Song"), "Playing next: Song");
        assert_eq!(played(PlayHow::End, "Song"), "Added to queue: Song");
    }

    fn two_groups() -> AppState {
        let mut s = AppState::default();
        crate::demo::load(&mut s);
        s
    }

    #[test]
    fn skipping_with_nothing_to_skip_to_is_not_an_error() {
        let refused = |c: u32| Err(format!("Next was refused (HTTP 500, code {c})"));
        assert!(nothing_to_skip_to(refused(711)).is_ok());
        assert!(nothing_to_skip_to(refused(701)).is_ok());
        assert!(nothing_to_skip_to(refused(402)).is_err(), "other refusals still show");
        assert!(nothing_to_skip_to(Err("Next: timed out".into())).is_err());
        assert!(nothing_to_skip_to(Ok(())).is_ok());
    }

    #[test]
    fn play_along_copies_controls_to_the_following_group() {
        let mut s = two_groups();
        let lead = s.households[0].groups[0].id.clone();
        let follow = s.households[1].groups[0].id.clone();
        assert!(mirror(&s, &Cmd::Pause(lead.clone())).is_empty(), "nothing is linked yet");
        s.links.push((lead.clone(), follow.clone()));
        let out = mirror(&s, &Cmd::Next(lead.clone()));
        assert!(matches!(out.as_slice(), [Cmd::Next(g)] if g == &follow));
        assert!(matches!(mirror(&s, &Cmd::Seek(lead.clone(), 42.0)).as_slice(), [Cmd::Seek(g, p)] if g == &follow && *p == 42.0));
        assert!(mirror(&s, &Cmd::GroupVolume(lead.clone(), 10)).is_empty(), "volumes stay separate");
        assert!(matches!(mirror(&s, &Cmd::Pause(follow.clone())).as_slice(), [Cmd::Pause(g)] if g == &lead), "using the follower moves the leader too");
        assert!(matches!(mirror(&s, &Cmd::RemoveFromQueue(lead.clone(), 2)).as_slice(), [Cmd::RemoveFromQueue(g, 2)] if g == &follow), "queue edits are passed on");
        assert!(matches!(mirror(&s, &Cmd::RemoveRangeFromQueue(follow.clone(), 0, 3)).as_slice(), [Cmd::RemoveRangeFromQueue(g, 0, 3)] if g == &lead));
        assert!(matches!(mirror(&s, &Cmd::MoveInQueue(lead.clone(), 1, 4)).as_slice(), [Cmd::MoveInQueue(g, 1, 4)] if g == &follow));
        assert!(mirror(&s, &Cmd::SetCrossfade(lead.clone(), true)).is_empty(), "other settings stay separate");
    }

    #[test]
    fn linked_groups_count_as_apart_only_for_a_different_song_or_state() {
        let now = |title: &str, no: u32, t: Transport| NowPlaying { title: title.into(), track_no: no, transport: t, source: "Queue".into(), ..Default::default() };
        let a = now("Bros", 1, Transport::Playing);
        assert!(!drifted(&a, &now("Bros", 1, Transport::Playing)));
        assert!(drifted(&a, &now("Every Cloud", 2, Transport::Playing)), "another song");
        assert!(drifted(&a, &now("Bros", 1, Transport::Paused)), "one stopped");
        assert!(!drifted(&now("Bros", 1, Transport::Paused), &now("Bros", 1, Transport::Stopped)), "paused and stopped are both not playing");
        assert!(!drifted(&a, &NowPlaying::default()), "nothing to compare");
        let radio = |t: Transport| NowPlaying { title: "6 Music".into(), is_stream: true, transport: t, ..Default::default() };
        assert!(!drifted(&radio(Transport::Playing), &radio(Transport::Playing)));
    }

    #[test]
    fn a_drifted_follower_is_copied_after_the_grace_period_and_the_last_used_side_wins() {
        let b = demo_backend();
        let (lead, follow) = {
            let s = b.lock();
            (s.households[0].groups[0].id.clone(), s.households[1].groups[0].id.clone())
        };
        {
            let mut s = b.lock();
            s.links.push((lead.clone(), follow.clone()));
            s.group_mut(&lead).unwrap().now.title = "One".into();
            s.group_mut(&lead).unwrap().now.transport = Transport::Playing;
            s.group_mut(&follow).unwrap().now.title = "Two".into();
            s.group_mut(&follow).unwrap().now.transport = Transport::Playing;
        }
        keep_links_in_step(&b);
        assert!(b.lock().link_sync[&lead].drift_since.is_some(), "noticed, but waits");
        assert!(b.lock().link_sync[&lead].resynced.is_none());
        {
            let mut s = b.lock();
            let st = s.link_sync.get_mut(&lead).unwrap();
            st.drift_since = Some(Instant::now() - DRIFT_GRACE - Duration::from_secs(1));
            st.acted = Some((lead.clone(), Instant::now() - QUIET_AFTER_USE - Duration::from_secs(1)));
        }
        keep_links_in_step(&b);
        assert!(b.lock().link_sync[&lead].resynced.is_some(), "copied after the grace period");
        {
            // Using a group lately keeps it from being overruled.
            let mut s = b.lock();
            let st = s.link_sync.get_mut(&lead).unwrap();
            st.resynced = None;
            st.drift_since = Some(Instant::now() - DRIFT_GRACE - Duration::from_secs(1));
            st.acted = Some((follow.clone(), Instant::now()));
        }
        keep_links_in_step(&b);
        assert!(b.lock().link_sync[&lead].resynced.is_none(), "not right after the person used it");
    }

    #[test]
    fn screen_reacts_before_the_speakers_answer() {
        let mut s = two_groups();
        let g = s.households[0].groups[0].clone();
        optimistic(&mut s, &Cmd::GroupVolume(g.id.clone(), 0));
        let after = s.find_group(&g.id).unwrap().1.clone();
        assert_eq!(after.volume, 0);
        for m in &g.members {
            assert_eq!(s.find_room(m).unwrap().1.volume, 0);
        }
        optimistic(&mut s, &Cmd::Pause(g.id.clone()));
        assert_eq!(s.find_group(&g.id).unwrap().1.now.transport, Transport::Paused);
        optimistic(&mut s, &Cmd::SetPlayMode(g.id.clone(), true, Repeat::One));
        let gr = s.find_group(&g.id).unwrap().1;
        assert!(gr.shuffle && gr.repeat == Repeat::One);
        optimistic(&mut s, &Cmd::Search("blue".into()));
        assert!(crate::sources::SEARCH_SOURCES.iter().all(|src| matches!(s.browse.get(&format!("search:{src}:blue")), Some(Browse::Loading))));
    }

    #[test]
    fn room_volume_updates_the_group_average() {
        let mut s = two_groups();
        let g = s.households[0].groups.iter().find(|g| g.members.len() > 1).unwrap().clone();
        for m in &g.members {
            optimistic(&mut s, &Cmd::RoomVolume(m.clone(), 50));
        }
        assert_eq!(s.find_group(&g.id).unwrap().1.volume, 50);
    }

    #[test]
    fn demo_commands_run_and_report_when_done() {
        let b = demo_backend();
        let gid = b.lock().households[0].groups[0].id.clone();
        let before = b.lock().find_group(&gid).unwrap().1.now.title.clone();
        b.send_and_wait(Cmd::Next(gid.clone()), Duration::from_secs(5)).unwrap();
        assert!(wait_for(3, || b.lock().find_group(&gid).unwrap().1.now.title != before), "next track");
        assert!(b.lock().done_seq > 0);
    }

    #[test]
    fn linking_gives_both_groups_the_same_repeat_and_no_shuffle() {
        assert_eq!(link_play_mode((false, Repeat::All), (false, Repeat::All)), None, "already alike");
        assert_eq!(link_play_mode((false, Repeat::Off), (false, Repeat::Off)), None);
        assert_eq!(link_play_mode((true, Repeat::All), (false, Repeat::Off)), Some((false, Repeat::All)), "shuffle off, the leader's repeat");
        assert_eq!(link_play_mode((false, Repeat::One), (false, Repeat::Off)), Some((false, Repeat::One)), "repeat copied");
        assert_eq!(link_play_mode((false, Repeat::Off), (true, Repeat::Off)), Some((false, Repeat::Off)), "the follower's shuffle goes off too");
        let b = demo_backend();
        let (lead, follow) = {
            let s = b.lock();
            (s.households[0].groups[0].id.clone(), s.households[1].groups[0].id.clone())
        };
        {
            let mut s = b.lock();
            let l = s.group_mut(&lead).unwrap();
            l.shuffle = true;
            l.repeat = Repeat::All;
            let f = s.group_mut(&follow).unwrap();
            f.shuffle = false;
            f.repeat = Repeat::Off;
        }
        b.send_and_wait(Cmd::LinkGroups(lead.clone(), follow.clone()), Duration::from_secs(5)).unwrap();
        assert!(
            wait_for(5, || {
                let s = b.lock();
                let (l, f) = (s.find_group(&lead).unwrap().1, s.find_group(&follow).unwrap().1);
                !l.shuffle && !f.shuffle && l.repeat == Repeat::All && f.repeat == Repeat::All
            }),
            "both groups end up with the leader's repeat and no shuffle"
        );
        assert!(b.lock().toasts.iter().any(|t| t.text.contains("Shuffle is off")), "the person is told");
    }

    #[test]
    fn a_chosen_shuffle_is_set_when_an_album_or_playlist_starts() {
        let item = |class: &str| Item { class: class.into(), ..Default::default() };
        let mut modes = std::collections::HashMap::new();
        assert_eq!(play_mode_for_start(&modes, &item("object.container.playlistContainer"), false, Repeat::All), None, "nothing chosen: left alone");
        modes.insert("playlist".to_string(), "shuffle".to_string());
        assert_eq!(play_mode_for_start(&modes, &item("object.container.playlistContainer"), false, Repeat::All), Some((true, Repeat::All)), "repeat is kept");
        assert_eq!(play_mode_for_start(&modes, &item("object.container.playlistContainer"), true, Repeat::Off), None, "already so");
        assert_eq!(play_mode_for_start(&modes, &item("object.container.album.musicAlbum"), false, Repeat::Off), None, "albums were not chosen");
        modes.insert("album".to_string(), "order".to_string());
        assert_eq!(play_mode_for_start(&modes, &item("object.container.album.musicAlbum"), true, Repeat::Off), Some((false, Repeat::Off)));
        assert_eq!(play_mode_for_start(&modes, &item("object.item.audioItem.musicTrack"), true, Repeat::Off), None, "a song is not an album");
        // Only the checks that never reach the saved settings file (other tests read it).
        let b = demo_backend();
        assert!(b.send_and_wait(Cmd::SetStartMode("album".into(), "sideways".into()), Duration::from_secs(5)).is_err());
        assert!(b.send_and_wait(Cmd::SetStartMode("station".into(), "shuffle".into()), Duration::from_secs(5)).is_err());
    }

    #[test]
    fn moving_playback_starts_it_there_and_stops_it_here() {
        let b = demo_backend();
        let (from, to) = {
            let s = b.lock();
            (s.households[0].groups[0].id.clone(), s.households[1].groups[0].id.clone())
        };
        b.send_and_wait(Cmd::Play(from.clone()), Duration::from_secs(5)).unwrap();
        let title = b.lock().find_group(&from).unwrap().1.now.title.clone();
        assert!(!title.is_empty());
        assert!(b.send_and_wait(Cmd::MovePlayback(from.clone(), from.clone()), Duration::from_secs(5)).is_err());
        b.send_and_wait(Cmd::MovePlayback(from.clone(), to.clone()), Duration::from_secs(5)).unwrap();
        assert!(
            wait_for(5, || {
                let s = b.lock();
                let (f, t) = (&s.find_group(&from).unwrap().1.now, &s.find_group(&to).unwrap().1.now);
                t.title == title && t.transport == Transport::Playing && f.transport != Transport::Playing
            }),
            "it plays there and no longer here"
        );
    }

    #[test]
    fn play_along_refuses_rooms_of_the_same_system() {
        let b = demo_backend();
        let (a, c) = {
            let s = b.lock();
            (s.households[0].groups[0].id.clone(), s.households[0].groups[1].id.clone())
        };
        assert!(b.send_and_wait(Cmd::LinkGroups(a.clone(), c), Duration::from_secs(5)).is_err());
        let other = b.lock().households[1].groups[0].id.clone();
        b.send_and_wait(Cmd::LinkGroups(a.clone(), other.clone()), Duration::from_secs(5)).unwrap();
        assert_eq!(b.lock().linked_with(&a), Some(other.as_str()));
        b.send_and_wait(Cmd::Unlink(a.clone()), Duration::from_secs(5)).unwrap();
        assert!(b.lock().linked_with(&a).is_none());
    }

    #[test]
    fn only_an_announcement_from_a_speaker_we_are_not_talking_to_is_news() {
        use crate::net::announce::Announcement;
        let b = demo_backend();
        let mut s = b.lock();
        s.phase = Phase::Live;
        s.reconnecting = false;
        let ip = "10.9.8.7".to_string();
        s.households[0].rooms[0].ip = ip.clone();
        s.households[0].rooms[0].online = Some(true);
        let hello = |ip: &str, alive| Announcement { ip: ip.into(), alive };
        assert!(!announcement_is_news(&s, &hello(&ip, true)), "already talking to it");
        assert!(announcement_is_news(&s, &hello("10.9.8.99", true)), "a speaker we haven't met");
        assert!(!announcement_is_news(&s, &hello("10.9.8.99", false)), "leaving isn't news");
        s.households[0].rooms[0].online = Some(false);
        assert!(announcement_is_news(&s, &hello(&ip, true)), "it was silent and is back");
        s.reconnecting = true;
        assert!(!announcement_is_news(&s, &hello(&ip, true)), "a reconnect is already searching");
        s.reconnecting = false;
        s.phase = Phase::Demo;
        assert!(!announcement_is_news(&s, &hello(&ip, true)), "never in the demo");
    }

    #[test]
    fn hiding_a_service_is_remembered_and_can_be_undone() {
        let b = demo_backend();
        b.send(Cmd::HideService(325, true));
        b.send(Cmd::HideService(325, true));
        assert!(wait_for(5, || b.lock().config.service_hidden(325)));
        // Other tests share the scratch settings folder and may have hidden another service, so
        // look only at this one.
        assert_eq!(b.lock().config.hidden_services.iter().filter(|&&id| id == 325).count(), 1, "hiding twice keeps one entry");
        b.send(Cmd::HideService(325, false));
        assert!(wait_for(5, || !b.lock().config.service_hidden(325)));
    }

    #[test]
    fn a_newer_build_than_offered_counts_as_done() {
        assert!(build_reached("98.0-82170", "98.0-82170"));
        assert!(build_reached("98.1-82500", "98.0-82170"), "taken further by another controller");
        assert!(build_reached("86.11-82170", "98.0-82170"), "the same release under another name, as seen on a real speaker");
        assert!(build_reached("86.11-100000", "98.0-82170"), "numbers, not text: 100000 is more than 82170");
        assert!(!build_reached("73.0-42060", "98.0-82170"), "a stage on the way");
        assert!(!build_reached("65.1-21040", "98.0-82170"));
        assert!(build_reached("weird", "weird"), "unreadable builds only match exactly");
        assert!(!build_reached("weird", "98.0-82170"));
    }

    #[test]
    fn an_update_is_followed_until_every_room_reports_it() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let b = demo_backend();
        let (hid, n) = {
            let s = b.lock();
            (s.households[0].id.clone(), s.households[0].rooms.len())
        };
        let seen = std::sync::Mutex::new(vec![]);
        // The tracker is held back until this test has looked at each stage, so a slow or busy
        // machine can't skip past a short-lived stage before it is seen. The waits are bounded, so
        // a stage that never shows up fails the assertions below instead of hanging.
        let saw_start = AtomicBool::new(false);
        let saw_restart = AtomicBool::new(false);
        let wait = |flag: &AtomicBool| {
            let until = std::time::Instant::now() + Duration::from_secs(5);
            while !flag.load(SeqCst) && std::time::Instant::now() < until {
                thread::sleep(Duration::from_millis(2));
            }
        };
        // Round 0: nobody is done. Round 1: the first room restarts. Round 2: everyone is on the new build.
        let probe = |round: usize, i: usize, _ip: &str| -> Option<String> {
            match round {
                0 => Some("old".into()),
                1 if i == 0 => {
                    wait(&saw_start);
                    None
                }
                1 => Some("old".into()),
                _ => {
                    wait(&saw_restart);
                    Some("new".into())
                }
            }
        };
        let end = std::thread::scope(|scope| {
            let h = scope.spawn(|| {
                track_update(
                    &b,
                    &Waker::none(),
                    &hid,
                    "new",
                    &probe,
                    Timing { every: Duration::from_millis(20), give_up: Duration::from_secs(30), stall_after: Duration::from_secs(3600) },
                )
            });
            while !h.is_finished() {
                if let Some(UpdateState::Progress(p)) = b.lock().updates.get(&hid).cloned() {
                    match (p.done, p.restarting, p.total) {
                        (0, 0, t) if t == n => saw_start.store(true, SeqCst),
                        (0, 1, t) if t == n => {
                            saw_start.store(true, SeqCst);
                            saw_restart.store(true, SeqCst);
                        }
                        _ => {}
                    }
                    seen.lock().unwrap().push((p.done, p.restarting, p.total));
                }
                thread::sleep(Duration::from_millis(2));
            }
            h.join().unwrap()
        });
        assert_eq!(end, UpdateState::Finished("new".into()));
        let seen = seen.into_inner().unwrap();
        assert!(seen.contains(&(0, 0, n)), "the start was shown: {seen:?}");
        assert!(seen.contains(&(0, 1, n)), "a restarting room was shown: {seen:?}");
    }

    #[test]
    fn an_update_that_never_finishes_is_reported_as_unfinished() {
        let b = demo_backend();
        let hid = b.lock().households[0].id.clone();
        let probe = |_: usize, _: usize, _: &str| Some("old".to_string());
        match track_update(
            &b,
            &Waker::none(),
            &hid,
            "new",
            &probe,
            Timing { every: Duration::from_millis(5), give_up: Duration::from_millis(30), stall_after: Duration::from_secs(3600) },
        ) {
            UpdateState::Unfinished(p) => assert_eq!((p.done, p.version.as_str()), (0, "new")),
            other => panic!("expected Unfinished, got {other:?}"),
        }
    }

    #[test]
    fn a_speaker_that_never_restarts_is_reported_as_not_started() {
        let b = demo_backend();
        let (hid, first) = {
            let s = b.lock();
            (s.households[0].id.clone(), s.households[0].rooms[0].name.clone())
        };
        // Room 0 answers on the old software throughout (it never started); the others restart and finish.
        let probe = |round: usize, i: usize, _: &str| -> Option<String> {
            match (i, round) {
                (0, _) => Some("old".to_string()),
                (_, 0) => None,
                _ => Some("new".to_string()),
            }
        };
        match track_update(
            &b,
            &Waker::none(),
            &hid,
            "new",
            &probe,
            Timing { every: Duration::from_millis(5), give_up: Duration::from_millis(80), stall_after: Duration::from_millis(20) },
        ) {
            UpdateState::Unfinished(p) => assert_eq!(p.stuck, vec![first], "only the speaker that never restarted is named"),
            other => panic!("expected Unfinished, got {other:?}"),
        }
        // Before the waiting time is up nobody is named.
        let hid2 = hid.clone();
        let probe2 = |_: usize, _: usize, _: &str| Some("old".to_string());
        match track_update(
            &b,
            &Waker::none(),
            &hid2,
            "new",
            &probe2,
            Timing { every: Duration::from_millis(5), give_up: Duration::from_millis(30), stall_after: Duration::from_secs(3600) },
        ) {
            UpdateState::Unfinished(p) => assert!(p.stuck.is_empty()),
            other => panic!("expected Unfinished, got {other:?}"),
        }
    }

    #[test]
    fn each_speakers_own_step_is_reported_while_an_update_runs() {
        let b = demo_backend();
        let (hid, names): (String, Vec<String>) = {
            let s = b.lock();
            (s.households[0].id.clone(), s.households[0].rooms.iter().map(|r| r.name.clone()).collect())
        };
        assert!(names.len() >= 3);
        // Room 0 has updated, room 1 is down, the rest still answer on the old software.
        let probe = |_: usize, i: usize, _: &str| -> Option<String> {
            match i {
                0 => Some("new".to_string()),
                1 => None,
                _ => Some("old".to_string()),
            }
        };
        let state = track_update(
            &b,
            &Waker::none(),
            &hid,
            "new",
            &probe,
            Timing { every: Duration::from_millis(5), give_up: Duration::from_millis(60), stall_after: Duration::from_secs(60) },
        );
        let UpdateState::Unfinished(p) = state else { panic!("expected Unfinished, got {state:?}") };
        assert_eq!(p.steps.len(), names.len());
        assert_eq!(p.steps[0], (names[0].clone(), UpdateStep::Done));
        assert_eq!(p.steps[1], (names[1].clone(), UpdateStep::Restarting));
        assert_eq!(p.steps[2], (names[2].clone(), UpdateStep::Waiting));
    }

    #[test]
    fn rooms_without_their_own_address_keep_their_own_names_in_the_update_steps() {
        let b = demo_backend();
        let (hid, names): (String, Vec<String>) = {
            let s = b.lock();
            (s.households[0].id.clone(), s.households[0].rooms.iter().map(|r| r.name.clone()).collect())
        };
        // The demo's rooms have no address, so every update target is the same empty string.
        b.lock().update_targets.insert(hid.clone(), names.iter().map(|_| String::new()).collect());
        let probe = |_: usize, _: usize, _: &str| Some("old".to_string());
        let state = track_update(
            &b,
            &Waker::none(),
            &hid,
            "new",
            &probe,
            Timing { every: Duration::from_millis(5), give_up: Duration::from_millis(30), stall_after: Duration::from_secs(60) },
        );
        let UpdateState::Unfinished(p) = state else { panic!("expected Unfinished, got {state:?}") };
        assert_eq!(p.steps.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(), names);
    }

    #[test]
    fn the_time_estimate_grows_with_the_number_of_speakers_but_never_drops_below_ten_minutes() {
        assert_eq!(update_minutes(1), 10);
        assert_eq!(update_minutes(2), 12);
        assert_eq!(update_minutes(5), 30);
    }

    #[test]
    fn a_speaker_that_restarts_but_keeps_its_old_software_is_reported_as_declined() {
        let b = demo_backend();
        let (hid, names): (String, Vec<String>) = {
            let s = b.lock();
            (s.households[0].id.clone(), s.households[0].rooms.iter().map(|r| r.name.clone()).collect())
        };
        // Every room is down for a moment (a quick restart) and comes back on the old build.
        let probe = |round: usize, _: usize, _: &str| -> Option<String> {
            if round == 1 {
                None
            } else {
                Some("old".to_string())
            }
        };
        match track_update(
            &b,
            &Waker::none(),
            &hid,
            "new",
            &probe,
            Timing { every: Duration::from_millis(5), give_up: Duration::from_secs(5), stall_after: Duration::from_millis(30) },
        ) {
            UpdateState::Unfinished(p) => {
                assert_eq!(p.declined, names, "all rooms named, and following stopped without waiting for the give-up time");
                assert!(p.stuck.is_empty());
            }
            other => panic!("expected Unfinished, got {other:?}"),
        }
        // A room that comes back on a newer build is not declined, and one that was never down is not either.
        let probe2 = |round: usize, i: usize, _: &str| -> Option<String> {
            match (i, round) {
                (0, 1) => None,
                (0, _) if round > 1 => Some("new".to_string()),
                _ => Some("old".to_string()),
            }
        };
        if let UpdateState::Unfinished(p) = track_update(
            &b,
            &Waker::none(),
            &hid,
            "new",
            &probe2,
            Timing { every: Duration::from_millis(5), give_up: Duration::from_millis(200), stall_after: Duration::from_millis(30) },
        ) {
            assert!(!p.declined.contains(&names[0]), "the room that updated isn't declined: {p:?}");
        }
    }

    #[test]
    fn a_speaker_on_the_build_its_manifest_gives_it_is_up_to_date() {
        let at_goal = UpdateLook {
            offer: Ok(Some(speaker::UpdateOffer { manifest: String::new(), version: "98.1-83231".into(), url: "http://u".into(), size: 0 })),
            build: Some("86.12-83150".into()),
            goal: Some("86.12-83150".into()),
        };
        assert!(matches!(decide_update(System::S2, vec![at_goal]).0, UpdateState::UpToDate), "the offer's newest build is not one this speaker can reach");
        let behind = UpdateLook {
            offer: Ok(Some(speaker::UpdateOffer { manifest: String::new(), version: "98.1-83231".into(), url: "http://u".into(), size: 0 })),
            build: Some("86.11-82170".into()),
            goal: Some("86.12-83150".into()),
        };
        assert!(matches!(decide_update(System::S2, vec![behind]).0, UpdateState::Available(_)));
    }

    #[test]
    fn a_speakers_goal_comes_from_the_manifest_not_just_the_offers_header() {
        // The shape of a real manifest (trimmed): the offer names 98.1-83231, but no image installs it, and the
        // newest image for the older models is 86.12-83150, which needs 73.0-42060 or newer to start from.
        let manifest = r#"<update_manifest system_version="98.1-83231" swgen="2"><update_list>
            <image model="8" fromver_min="57.19-46310" fromver_max="57.99-99999" version="86.12-83150">http://x/a</image>
            <image model="8" fromver_min="73.0-42060" version="86.12-83150">http://update-firmware.sonos.com/firmware/products/players/cep20/x/^86.12-83150</image>
            <image model="12" fromver_min="73.0-42060" version="86.12-83150">http://x/a</image>
            <image model="3" fromver_min="64.3-21160" fromver_max="90.0-67299" version="90.0-67300">http://x/b</image>
            <image model="10" version="82.3-60160" is_store="1">https://store</image>
            <image model="13" fromver_max="57.5-87009" version="57.5-87010">http://x/c</image>
        </update_list></update_manifest>"#;
        assert_eq!(goal_from_manifest(manifest, "86.11-82170", "98.1-83231", System::S2).0, "86.12-83150", "an older model ends on its own newest image");
        assert_eq!(
            goal_from_manifest(manifest, "86.12-83150", "98.1-83231", System::S2).0,
            "86.12-83150",
            "the last build the manifest gives this kind of speaker: it is at its goal"
        );
        assert_eq!(goal_from_manifest(manifest, "98.1-83231", "98.1-83231", System::S2).0, "98.1-83231", "already on the offer");
        assert_eq!(
            goal_from_manifest(manifest, "86.11-82170", "98.1-83231", System::S2).1.as_deref(),
            Some("http://update-firmware.sonos.com/firmware/products/players/cep20/x/^86.12-83150"),
            "the image's own address is the one to send"
        );
        assert_eq!(goal_from_manifest(manifest, "86.11-82170", "98.1-83231", System::S1), ("98.1-83231".to_string(), None), "an S2 image is never picked for an S1 system");
        assert_eq!(goal_from_manifest("not xml", "86.11-82170", "98.1-83231", System::S2).0, "98.1-83231", "an unreadable manifest falls back");
        assert_eq!(goal_from_manifest(manifest, "unknown", "98.1-83231", System::S2).0, "98.1-83231");
    }

    #[test]
    fn a_speaker_that_a_newer_image_fits_is_not_at_its_goal() {
        // A model the system's newest build does cover: an image to 98.1-83231 fits a speaker on 86.12-83150.
        let manifest = r#"<update_manifest system_version="98.1-83231" swgen="2"><update_list>
            <image model="8" fromver_min="73.0-42060" version="86.12-83150">http://update-firmware.sonos.com/firmware/products/players/cep20/x/^86.12-83150</image>
            <image model="20" fromver_min="86.0-80000" version="98.1-83231">http://update-firmware.sonos.com/firmware/products/players/cep25/x/^98.1-83231</image>
        </update_list></update_manifest>"#;
        assert_eq!(goal_from_manifest(manifest, "86.12-83150", "98.1-83231", System::S2).0, "98.1-83231");
        // And an unknown build, or a manifest that lists nothing for it, still goes to the offer's build.
        assert_eq!(goal_from_manifest(manifest, "60.0-12345", "98.1-83231", System::S2).0, "98.1-83231");
    }

    #[test]
    fn an_update_that_ends_below_the_offers_build_still_counts_as_finished() {
        let b = demo_backend();
        let hid = b.lock().households[0].id.clone();
        let n = b.lock().households[0].rooms.len();
        // Every room restarts once and reports 86.12-83150, though the offer was 98.1-83231.
        let probe = |round: usize, _: usize, _: &str| -> Option<String> {
            match round {
                0 => Some("86.11-82170".to_string()),
                1 => None,
                _ => Some("86.12-83150".to_string()),
            }
        };
        let goals = vec!["86.12-83150".to_string(); n];
        let timing = Timing { every: Duration::from_millis(5), give_up: Duration::from_secs(5), stall_after: Duration::from_secs(3600) };
        assert!(matches!(track_update_to(&b, &Waker::none(), &hid, "86.12-83150", &goals, &probe, timing), UpdateState::Finished(v) if v == "86.12-83150"));
        // Judged against the offer's header it never would be.
        let timing = Timing { every: Duration::from_millis(5), give_up: Duration::from_millis(60), stall_after: Duration::from_secs(3600) };
        assert!(matches!(track_update(&b, &Waker::none(), &hid, "98.1-83231", &probe, timing), UpdateState::Unfinished(_)));
    }

    #[test]
    fn a_reset_speaker_that_joined_a_listed_system_is_not_listed_twice() {
        let b = demo_backend();
        let mut s = b.lock();
        let first = s.households[0].clone();
        let mut again = first.clone();
        again.rooms.truncate(1);
        s.households.push(again);
        let mut other = first.clone();
        other.id = "Sonos_other".into();
        s.households.push(other);
        s.active = 1;
        let before = s.households.len();
        drop_repeated_systems(&mut s);
        assert_eq!(s.households.len(), before - 1);
        assert_eq!(s.households[0].rooms.len(), first.rooms.len(), "the one with every room stays");
        assert_eq!(s.households.iter().filter(|h| h.id == first.id).count(), 1);
        assert!(s.active < s.households.len());
        drop_repeated_systems(&mut s);
        assert_eq!(s.households.len(), before - 1, "nothing more to drop");
    }

    #[test]
    fn a_service_sign_in_for_another_system_is_recognised() {
        assert!(is_other_system("Sonos_S1", Some("Sonos_S2")));
        assert!(!is_other_system("Sonos_S1", Some("Sonos_S1")));
        assert!(!is_other_system("", Some("Sonos_S2")), "an old sign-in without a system is not blamed");
        assert!(!is_other_system("Sonos_S1", None));
        assert!(!is_other_system("Sonos_S1", Some("")));
    }

    fn bare_room(uuid: &str, name: &str, ip: &str) -> crate::model::Room {
        crate::model::Room {
            uuid: uuid.into(),
            name: name.into(),
            ip: ip.into(),
            model: String::new(),
            version: String::new(),
            volume: 0,
            muted: false,
            settings: None,
            online: Some(true),
            last_seen: None,
            problem: String::new(),
        }
    }

    fn solo(uuid: &str) -> Group {
        Group { id: uuid.into(), coordinator: uuid.into(), members: vec![uuid.into()], ..Default::default() }
    }

    #[test]
    fn a_speaker_the_first_one_does_not_list_is_added_when_another_lists_it() {
        // "Den" doesn't know about "Den 2"; "Den 2" lists both. Either way the system has both rooms.
        let mut den_view = Household { id: "hh".into(), system: System::S2, rooms: vec![bare_room("A", "Den", "10.0.0.1")], groups: vec![solo("A")] };
        let den2_view = Household {
            id: "hh".into(),
            system: System::S2,
            rooms: vec![bare_room("B", "Den 2", "10.0.0.2"), bare_room("A", "Den", "10.0.0.1")],
            groups: vec![solo("B"), solo("A")],
        };
        assert_eq!(den_view.absorb(den2_view), 1);
        assert_eq!(den_view.rooms.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Den", "Den 2"]);
        assert_eq!(den_view.groups.len(), 2);
        // Doing it again changes nothing, and a room that was last seen not answering isn't brought back.
        assert_eq!(den_view.absorb(Household { id: "hh".into(), system: System::S2, rooms: vec![bare_room("B", "Den 2", "10.0.0.2")], groups: vec![solo("B")] }), 0);
        let mut gone = bare_room("C", "Gone", "10.0.0.3");
        gone.online = Some(false);
        assert_eq!(den_view.absorb(Household { id: "hh".into(), system: System::S2, rooms: vec![gone], groups: vec![solo("C")] }), 0);
        assert_eq!(den_view.rooms.len(), 2);
    }

    #[test]
    fn a_new_room_the_other_view_grouped_with_one_we_have_is_kept_on_its_own() {
        let mut mine = Household { id: "hh".into(), system: System::S2, rooms: vec![bare_room("A", "Den", "10.0.0.1")], groups: vec![solo("A")] };
        let theirs = Household {
            id: "hh".into(),
            system: System::S2,
            rooms: vec![bare_room("A", "Den", "10.0.0.1"), bare_room("B", "Den 2", "10.0.0.2")],
            groups: vec![Group { id: "B".into(), coordinator: "B".into(), members: vec!["B".into(), "A".into()], ..Default::default() }],
        };
        mine.absorb(theirs);
        assert_eq!(mine.rooms.len(), 2);
        assert!(mine.groups.iter().all(|g| g.members.len() == 1), "both rooms appear, each in a group of its own here");
    }

    #[test]
    fn a_refused_service_favorite_is_explained_in_plain_words() {
        let b = demo_backend();
        b.lock().music_services =
            vec![crate::sources::smapi::MusicService { sid: 325, name: "BBC Sounds".into(), uri: String::new(), auth: String::new(), manifest: String::new() }];
        let refused = "SetAVTransportURI was refused (HTTP 500, code 402)".to_string();
        let item = |uri: &str| Item { title: "Radio 2".into(), uri: uri.into(), ..Default::default() };
        let known = explain_refusal(&b, &item("x-sonosapi-hls:abc?sid=325&flags=288&sn=4"), refused.clone());
        assert!(known.contains("Radio 2") && known.contains("BBC Sounds") && known.contains("Sonos app") && !known.contains("402"), "{known}");
        let unknown = explain_refusal(&b, &item("x-sonosapi-hls:abc?sid=999&sn=2"), refused.clone());
        assert!(unknown.contains("a music service") && !unknown.contains("402"), "{unknown}");
        assert_eq!(explain_refusal(&b, &item("x-rincon-mp3radio://example.com/s"), refused.clone()), refused, "no service: left as it was");
        let other = "SetAVTransportURI was refused (HTTP 500, code 714)".to_string();
        assert_eq!(explain_refusal(&b, &item("x-sonosapi-hls:abc?sid=325&sn=4"), other.clone()), other, "a service favorite with another code is left as it was");
        let gone = explain_refusal(&b, &item("x-rincon-mp3radio://example.com/s"), other.clone());
        assert!(gone.contains("Radio 2") && gone.contains("Try another station") && gone.contains("code 714"), "plain words first, the speaker's own detail kept: {gone}");
        assert!(explain_refusal(&b, &item("https://example.com/s"), other.clone()).contains("Try another station"), "an https station too");
        assert_eq!(explain_refusal(&b, &item("x-file-cifs://nas/a.mp3"), other.clone()), other, "a song file is left as it was");
    }

    fn look(offer: Result<Option<&str>, &str>, build: Option<&str>) -> UpdateLook {
        UpdateLook {
            offer: offer
                .map(|o| o.map(|v| speaker::UpdateOffer { manifest: String::new(), version: v.into(), url: "http://example/update".into(), size: 0 }))
                .map_err(|e| e.to_string()),
            build: build.map(String::from),
            goal: None,
        }
    }

    #[test]
    fn one_speaker_behind_makes_the_update_available_even_if_the_first_is_current() {
        // The first speaker already has the offered build; the second is on an older one.
        let looks = vec![look(Ok(Some("98.0-82170")), Some("86.11-82170")), look(Ok(Some("98.0-82170")), Some("86.4-73290"))];
        let (state, behind) = decide_update(System::S2, looks);
        assert!(matches!(state, UpdateState::Available(o) if o.version == "98.0-82170"));
        assert_eq!(behind, vec![1], "only the second speaker is behind");
    }

    #[test]
    fn every_speaker_on_the_offered_build_or_newer_is_up_to_date() {
        let looks = vec![look(Ok(Some("98.0-82170")), Some("86.11-82170")), look(Ok(Some("98.0-82170")), Some("86.12-90000")), look(Ok(None), None)];
        assert!(matches!(decide_update(System::S2, looks).0, UpdateState::UpToDate));
    }

    #[test]
    fn an_s1_system_is_never_offered_s2_software() {
        // S2 builds start at 58: an offer of one is ignored for an S1 system, whatever the speaker is on.
        let looks = vec![look(Ok(Some("98.0-82170")), Some("11.2-40000"))];
        assert!(matches!(decide_update(System::S1, looks).0, UpdateState::UpToDate));
    }

    #[test]
    fn a_speaker_that_does_not_answer_does_not_hide_one_that_has_an_update() {
        let looks = vec![look(Err("no answer"), None), look(Ok(Some("98.0-82170")), Some("86.4-73290"))];
        assert!(matches!(decide_update(System::S2, looks).0, UpdateState::Available(_)));
        // Nobody answered at all: say why, don't claim "up to date".
        assert!(matches!(decide_update(System::S2, vec![look(Err("no answer"), None), look(Err("other"), None)]).0, UpdateState::Failed(e) if e == "no answer"));
        // Some answered with nothing newer, one didn't: the ones that answered decide.
        assert!(matches!(decide_update(System::S2, vec![look(Ok(None), None), look(Err("no answer"), None)]).0, UpdateState::UpToDate));
    }

    #[test]
    fn a_speaker_that_was_never_set_up_is_not_asked_for_updates() {
        let b = demo_backend();
        let id = {
            let mut s = b.lock();
            s.households[0].id = format!("{}10.0.0.5", crate::model::UNSET_PREFIX);
            s.households[0].id.clone()
        };
        match check_updates(&b, &id) {
            UpdateState::Failed(e) => assert!(e.starts_with("Not set up yet"), "{e}"),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn demo_updates_offer_s2_only_and_install() {
        let b = demo_backend();
        let (s2, s1) = {
            let s = b.lock();
            let id = |sys| s.households.iter().find(|h| h.system == sys).unwrap().id.clone();
            (id(System::S2), id(System::S1))
        };
        for h in [&s2, &s1] {
            b.send_and_wait(Cmd::CheckUpdates(h.clone()), Duration::from_secs(5)).unwrap();
        }
        assert!(wait_for(5, || !matches!(b.lock().updates.get(&s2), Some(UpdateState::Checking) | None)));
        assert!(wait_for(5, || !matches!(b.lock().updates.get(&s1), Some(UpdateState::Checking) | None)));
        assert!(matches!(b.lock().updates.get(&s2), Some(UpdateState::Available(o)) if o.system() == System::S2));
        assert_eq!(b.lock().updates.get(&s1), Some(&UpdateState::UpToDate), "S1 is never offered S2 software");
        b.send_and_wait(Cmd::InstallUpdate(s2.clone()), Duration::from_secs(5)).unwrap();
        assert!(wait_for(20, || matches!(b.lock().updates.get(&s2), Some(UpdateState::Finished(_)))), "the update is followed to its end");
        let s = b.lock();
        assert!(s.households.iter().find(|h| h.id == s2).unwrap().rooms.iter().all(|r| r.version == "16.5"));
    }

    #[test]
    fn only_the_speakers_that_are_behind_are_listed_and_updated() {
        let b = demo_backend();
        let (s2, current, others) = {
            let mut s = b.lock();
            let i = s.households.iter().position(|h| h.system == System::S2).unwrap();
            // One speaker is already on the offered software.
            s.households[i].rooms[0].version = "16.5".into();
            let h = &s.households[i];
            (h.id.clone(), h.rooms[0].name.clone(), h.rooms.iter().skip(1).map(|r| r.name.clone()).collect::<Vec<_>>())
        };
        b.send_and_wait(Cmd::CheckUpdates(s2.clone()), Duration::from_secs(5)).unwrap();
        assert!(wait_for(5, || matches!(b.lock().updates.get(&s2), Some(UpdateState::Available(_)))));
        let behind = b.lock().update_behind.get(&s2).cloned().unwrap();
        assert!(!behind.contains(&current), "the speaker that is up to date isn't listed");
        assert_eq!(behind, others);
        b.send_and_wait(Cmd::InstallUpdate(s2.clone()), Duration::from_secs(5)).unwrap();
        // The count is of the speakers being updated, not of the whole system.
        let seen_total = std::cell::Cell::new(None);
        assert!(wait_for(20, || {
            if let Some(UpdateState::Progress(p)) = b.lock().updates.get(&s2) {
                seen_total.set(Some(p.total));
            }
            matches!(b.lock().updates.get(&s2), Some(UpdateState::Finished(_)))
        }));
        assert_eq!(seen_total.get(), Some(others.len()), "only the speakers that were behind are counted");
        assert!(b.lock().households.iter().find(|h| h.id == s2).unwrap().rooms.iter().all(|r| r.version == "16.5"));
    }

    #[test]
    fn install_needs_a_checked_offer_first() {
        let b = demo_backend();
        let s2 = b.lock().households[0].id.clone();
        assert!(b.send_and_wait(Cmd::InstallUpdate(s2), Duration::from_secs(5)).is_err());
    }

    #[test]
    fn appearance_setting_accepts_known_values_only() {
        let b = demo_backend();
        b.send_and_wait(Cmd::SetTheme("light".into()), Duration::from_secs(5)).unwrap();
        assert_eq!(b.lock().config.theme, "light");
        b.send_and_wait(Cmd::SetTheme("purple".into()), Duration::from_secs(5)).unwrap();
        assert_eq!(b.lock().config.theme, "auto");
    }

    #[test]
    fn high_contrast_is_off_until_switched_on_and_is_remembered() {
        assert!(!crate::config::Config::default().high_contrast);
        let old: crate::config::Config = serde_json::from_str("{}").unwrap();
        assert!(!old.high_contrast, "a settings file from before this setting reads as off");
        let b = demo_backend();
        b.send_and_wait(Cmd::SetContrast(true), Duration::from_secs(5)).unwrap();
        assert!(b.lock().config.high_contrast);
        b.send_and_wait(Cmd::SetContrast(false), Duration::from_secs(5)).unwrap();
        assert!(!b.lock().config.high_contrast);
    }

    #[test]
    fn a_timer_rings_on_the_nearest_whole_minute_and_never_in_the_past() {
        let ring = |now: (u32, u32, u32), min: u32| {
            let a = timer_alarm(now, min, "R", 30);
            (a.hour, a.minute)
        };
        assert_eq!(ring((12, 0, 0), 10), (12, 10));
        assert_eq!(ring((12, 0, 40), 10), (12, 11), "10 minutes from 12:00:40 is 12:10:40, nearest minute 12:11");
        assert_eq!(ring((12, 0, 10), 1), (12, 1));
        assert_eq!(ring((12, 0, 50), 1), (12, 2), "a minute from 12:00:50 can't ring at 12:01 (10 seconds away)");
        assert_eq!(ring((23, 55, 0), 10), (0, 5), "it can pass midnight");
        assert_eq!(ring((12, 0, 0), 0), (12, 1), "at least a minute");
        let a = timer_alarm((9, 30, 0), 15, "ROOM", 40);
        assert_eq!((a.recurrence.as_str(), a.room_uuid.as_str(), a.volume, a.duration_min, a.enabled, a.id.as_str()), ("ONCE", "ROOM", 40, 1, true, ""));
        assert_eq!(a.program_uri, "x-rincon-buzzer:0", "a chime");
    }

    #[test]
    fn old_timers_are_tidied_away_but_only_one_time_alarms_are_deleted() {
        use crate::config::AlarmTimer;
        let timer = |id: &str, due: u64| AlarmTimer { household: "h".into(), id: id.into(), due };
        let alarm = |id: &str, rec: &str| Alarm { id: id.into(), recurrence: rec.into(), ..Default::default() };
        let timers = [timer("1", 1000), timer("2", 1000), timer("3", 1000), timer("4", 5000)];
        let alarms = [alarm("1", "ONCE"), alarm("3", "DAILY"), alarm("4", "ONCE")];
        let steps = timer_steps(&timers, &alarms, 1000 + TIMER_GRACE_SECS + 1);
        assert_eq!(
            steps,
            [TimerStep::Delete("1".into()), TimerStep::Forget("2".into()), TimerStep::Forget("3".into())],
            "1 is old and one-time, 2 is gone, 3 became a daily alarm, 4 isn't due yet"
        );
        assert!(timer_steps(&timers, &alarms, 900).iter().all(|s| matches!(s, TimerStep::Forget(id) if id == "2")), "before they are due only the missing one is dropped");
    }

    #[test]
    fn a_timer_on_the_demo_system_is_made_and_cancelled() {
        let b = demo_backend();
        let room = b.lock().household().unwrap().rooms[0].uuid.clone();
        b.send_and_wait(Cmd::LoadAlarms, Duration::from_secs(5)).unwrap();
        let before = b.lock().alarms.as_ref().map(|l| l.len()).unwrap_or(0);
        b.send_and_wait(Cmd::StartTimer(room.clone(), 12, 35), Duration::from_secs(5)).unwrap();
        let (id, alarm) = {
            let s = b.lock();
            let t = s.config.alarm_timers.last().cloned().expect("the timer is remembered");
            assert!(t.household.starts_with("demo-"));
            (t.id.clone(), s.alarms.as_ref().unwrap().iter().find(|a| a.id == t.id).cloned().expect("and it is an alarm"))
        };
        assert_eq!((alarm.recurrence.as_str(), alarm.room_uuid.as_str(), alarm.volume), ("ONCE", room.as_str(), 35));
        assert_eq!(b.lock().alarms.as_ref().unwrap().len(), before + 1);
        b.send_and_wait(Cmd::CancelTimer(id.clone()), Duration::from_secs(5)).unwrap();
        let s = b.lock();
        assert_eq!(s.alarms.as_ref().unwrap().len(), before);
        assert!(!s.config.alarm_timers.iter().any(|t| t.id == id));
    }

    #[test]
    fn volume_limits_hold_what_the_app_sends_and_are_tidied_when_saved() {
        use crate::config::{QuietHours, RoomLimit, VolumeLimits};
        let b = demo_backend();
        let (room, name) = {
            let s = b.lock();
            let r = &s.household().unwrap().rooms[0];
            (r.uuid.clone(), r.name.clone())
        };
        b.send_and_wait(Cmd::RoomVolume(room.clone(), 20), Duration::from_secs(5)).unwrap();
        // 100 is no limit, a repeated room counts once, and a bogus time is brought inside a day.
        let asked = VolumeLimits {
            rooms: vec![
                RoomLimit { room: room.clone(), max: 35 },
                RoomLimit { room: room.clone(), max: 10 },
                RoomLimit { room: "other".into(), max: 100 },
                RoomLimit { room: String::new(), max: 5 },
            ],
            quiet: QuietHours { enabled: false, from: 1500, to: 99, max: 200 },
            keep_down: false,
        };
        b.send_and_wait(Cmd::SetVolumeLimits(asked), Duration::from_secs(5)).unwrap();
        let saved = b.lock().config.volume_limits.clone();
        assert_eq!(saved.rooms, vec![RoomLimit { room: room.clone(), max: 35 }]);
        assert_eq!((saved.quiet.from, saved.quiet.to, saved.quiet.max), (60, 99, 100));
        // A slider (or the keyboard, the command line, an assistant) can't take it past 35.
        b.send_and_wait(Cmd::RoomVolume(room.clone(), 80), Duration::from_secs(5)).unwrap();
        assert_eq!(b.lock().find_room(&room).map(|(_, r)| r.volume), Some(35));
        let note = b.lock().toasts.iter().map(|t| t.text.clone()).find(|t| t.contains("limited"));
        assert_eq!(note, Some(format!("{name} is limited to 35")));
        b.send_and_wait(Cmd::RoomVolume(room.clone(), 30), Duration::from_secs(5)).unwrap();
        assert_eq!(b.lock().find_room(&room).map(|(_, r)| r.volume), Some(30), "under the limit goes through");
        b.send_and_wait(Cmd::SetVolumeLimits(VolumeLimits::default()), Duration::from_secs(5)).unwrap();
        b.send_and_wait(Cmd::RoomVolume(room.clone(), 80), Duration::from_secs(5)).unwrap();
        assert_eq!(b.lock().find_room(&room).map(|(_, r)| r.volume), Some(80), "no limit, no clamp");
    }

    #[test]
    fn the_volume_step_is_one_of_the_offered_sizes() {
        assert_eq!(crate::config::Config::default().volume_step, 5, "the shortcut keeps moving by 5 until changed");
        let b = demo_backend();
        for (ask, kept) in [(1, 1), (2, 2), (10, 10), (7, 5), (0, 5), (5, 5)] {
            b.send_and_wait(Cmd::SetVolumeStep(ask), Duration::from_secs(5)).unwrap();
            assert_eq!(b.lock().config.volume_step, kept, "asked for {ask}");
        }
        let old: crate::config::Config = serde_json::from_str("{}").unwrap();
        assert_eq!(old.volume_step, 5, "a settings file from before this setting reads as 5");
    }

    #[test]
    fn a_fade_rises_in_a_straight_line_and_never_overshoots() {
        use crate::model::fade_volume;
        assert_eq!(fade_volume(5, 45, 0, 600), 5);
        assert_eq!(fade_volume(5, 45, 300, 600), 25);
        assert_eq!(fade_volume(5, 45, 600, 600), 45);
        assert_eq!(fade_volume(5, 45, 9999, 600), 45);
        assert_eq!(fade_volume(5, 45, 10, 0), 45, "no time to rise in means the full volume");
        assert_eq!(fade_volume(30, 20, 10, 600), 20, "never falls");
    }

    #[test]
    fn only_an_alarm_set_to_fade_that_has_just_started_in_the_ringing_room_is_raised() {
        let alarm = |id: &str, room: &str, h: u32, m: u32, fade: u32| Alarm {
            id: id.into(),
            room_uuid: room.into(),
            hour: h,
            minute: m,
            duration_min: 60,
            enabled: true,
            volume: 40,
            fade_min: fade,
            ..Default::default()
        };
        let list = vec![alarm("1", "A", 7, 0, 10), alarm("2", "B", 7, 0, 10), alarm("3", "A", 7, 0, 0), alarm("4", "A", 6, 59, 5)];
        let members = vec!["A".to_string()];
        assert_eq!(fading_alarm(&list, &members, 7 * 60 + 1).map(|a| a.id.as_str()), Some("1"), "the latest to have started wins");
        assert!(fading_alarm(&list, &["C".to_string()], 7 * 60 + 1).is_none(), "another room's alarm isn't this one");
        assert!(fading_alarm(&list, &members, 9 * 60).is_none(), "an alarm that finished isn't ringing");
        assert!(fading_alarm(&[alarm("5", "A", 23, 59, 5)], &members, 0).is_some(), "it can pass midnight");
        let mut off = alarm("6", "A", 7, 0, 10);
        off.enabled = false;
        assert!(fading_alarm(&[off], &members, 7 * 60).is_none());
        let mut quiet = alarm("7", "A", 7, 0, 10);
        quiet.volume = 4;
        assert!(fading_alarm(&[quiet], &members, 7 * 60).is_none(), "nothing to fade when it starts that quiet");
    }

    #[test]
    fn a_fade_is_remembered_put_back_and_forgotten_when_the_alarm_is_changed_elsewhere() {
        use crate::model::fade_start;
        let b = demo_backend();
        let a = Alarm { volume: 40, fade_min: 10, ..Default::default() };
        remember_fade(&b, "9", &a);
        let hh = b.lock().household().map(|h| h.id.clone()).unwrap();
        assert_eq!(b.lock().config.alarm_fades.len(), 1);
        // The speaker holds it quiet: reading it back shows the target volume and the fade.
        let mut list = vec![Alarm { id: "9".into(), volume: fade_start(40), ..Default::default() }];
        apply_fades(&b, &mut list);
        assert_eq!((list[0].volume, list[0].fade_min), (40, 10));
        // Saving it again without a fade forgets it.
        remember_fade(&b, "9", &Alarm { volume: 40, fade_min: 0, ..Default::default() });
        assert!(b.lock().config.alarm_fades.iter().all(|f| f.household != hh));
        // Changed on the speaker by something else: taken at its word.
        remember_fade(&b, "9", &a);
        let mut list = vec![Alarm { id: "9".into(), volume: 25, ..Default::default() }];
        apply_fades(&b, &mut list);
        assert_eq!((list[0].volume, list[0].fade_min), (25, 0));
        assert!(b.lock().config.alarm_fades.is_empty());
        // One whose alarm no longer exists is tidied away.
        remember_fade(&b, "9", &a);
        apply_fades(&b, &mut []);
        assert!(b.lock().config.alarm_fades.is_empty());
    }

    #[test]
    fn a_ringing_fade_alarm_starts_quiet_then_rises_and_gives_way_to_a_hand_on_the_volume() {
        let b = demo_backend();
        let (gid, room) = {
            let s = b.lock();
            let g = s.households[0].groups[0].clone();
            (g.id.clone(), g.members[0].clone())
        };
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() % 86_400;
        let alarm = Alarm {
            room_uuid: room,
            hour: (secs / 3600) as u32,
            minute: (secs % 3600 / 60) as u32,
            duration_min: 60,
            recurrence: "DAILY".into(),
            enabled: true,
            volume: 60,
            fade_min: 1,
            ..Default::default()
        };
        b.send_and_wait(Cmd::SaveAlarm(alarm), Duration::from_secs(5)).unwrap();
        {
            let mut s = b.lock();
            let g = s.group_mut(&gid).unwrap();
            g.volume = 60;
            g.alarm_ringing = true;
        }
        let vol = || b.lock().find_group(&gid).map(|(_, g)| g.volume).unwrap();
        assert!(crate::test_support::wait_for(8, || vol() == crate::model::FADE_START), "it starts quietly, at {}", vol());
        assert!(crate::test_support::wait_for(12, || vol() > crate::model::FADE_START), "then rises, at {}", vol());
        // Someone turns it up by hand: the fade leaves it alone from then on.
        b.send_and_wait(Cmd::GroupVolume(gid.clone(), 30), Duration::from_secs(5)).unwrap();
        std::thread::sleep(Duration::from_secs(5));
        assert_eq!(vol(), 30, "the fade gave way");
    }

    #[test]
    fn stereo_pairs_and_soundbar_speakers_can_be_made_and_undone_on_the_demo_system() {
        use crate::layout::Role;
        let b = demo_backend();
        let rooms = |b: &Backend| b.lock().household().map(|h| h.rooms.iter().map(|r| r.uuid.clone()).collect::<Vec<_>>()).unwrap_or_default();
        let before = rooms(&b);
        assert!(before.contains(&"D-STUDY".to_string()));
        let wait = Duration::from_secs(5);
        b.send_and_wait(Cmd::LoadLayout, wait).unwrap();
        assert!(b.lock().layout.as_ref().unwrap().pairs.is_empty());

        b.send_and_wait(Cmd::CreatePair("D-KITCHEN".into(), "D-STUDY".into()), wait).unwrap();
        assert!(!rooms(&b).contains(&"D-STUDY".to_string()), "the right speaker is part of the pair now");
        assert_eq!(b.lock().layout.as_ref().unwrap().pairs.len(), 1);
        let balance = |b: &Backend| b.lock().find_room("D-KITCHEN").and_then(|(_, r)| r.settings.as_ref().and_then(|st| st.balance));
        assert_eq!(balance(&b), Some(0), "a made pair starts centred");
        b.send_and_wait(Cmd::SetBalance("D-KITCHEN".into(), -40), wait).unwrap();
        assert_eq!(balance(&b), Some(-40));
        assert!(b.lock().household().unwrap().groups.iter().all(|g| !g.members.contains(&"D-STUDY".to_string())));
        b.send_and_wait(Cmd::SplitPair("D-KITCHEN".into()), wait).unwrap();
        assert!(rooms(&b).contains(&"D-STUDY".to_string()), "splitting brings it back as a room");
        assert_eq!(balance(&b), None, "a single speaker has no balance");
        assert!(b.lock().layout.as_ref().unwrap().pairs.is_empty());

        b.send_and_wait(Cmd::AddSatellites("D-LIVING".into(), vec![("D-BEDROOM".into(), Role::RearLeft), ("D-STUDY".into(), Role::RearRight)]), wait).unwrap();
        {
            let s = b.lock();
            let set = s.layout.as_ref().unwrap().set_for("D-LIVING").expect("the soundbar has a set").clone();
            assert_eq!(set.satellites.len(), 2);
            assert_eq!(set.map, "D-LIVING:LF,RF;D-BEDROOM:LR;D-STUDY:RR");
        }
        assert!(!rooms(&b).contains(&"D-BEDROOM".to_string()));
        b.send_and_wait(Cmd::RemoveSatellites("D-LIVING".into(), vec!["D-BEDROOM".into(), "D-STUDY".into()]), wait).unwrap();
        assert!(b.lock().layout.as_ref().unwrap().sets.is_empty());
        let mut after = rooms(&b);
        let mut was = before;
        after.sort();
        was.sort();
        assert_eq!(after, was, "every room is back");
    }

    #[test]
    fn the_layout_buttons_are_off_until_switched_on() {
        assert!(!crate::config::Config::default().allow_layout);
        let old: crate::config::Config = serde_json::from_str("{}").unwrap();
        assert!(!old.allow_layout, "a settings file from before this reads as off");
    }
}
