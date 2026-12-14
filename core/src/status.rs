//! How a speaker is connected to the network, from what it reports about its own network
//! interfaces (`/status/ifconfig`, read-only). A speaker that's plugged into the router or
//! another speaker with a cable carries its traffic on `eth0`; one on Wi-Fi or SonosNet carries
//! it on its wireless interface (`ath0`, `ath1`, `ra0`, `wlan0`).
//!
//! The signal strength isn't shown: the speakers' status pages don't give one that can be
//! relied on, so Roomtone doesn't make one up.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
    Wired,
    Wireless,
    /// Not enough traffic to tell yet, or an interface layout this doesn't know.
    Unknown,
}

const WIRELESS: &[&str] = &["ath0", "ath1", "ra0", "wlan0", "mlan0", "apcli0"];

/// Packets received on each interface, from `ifconfig` text.
fn received(text: &str) -> Vec<(String, u64)> {
    let mut out = vec![];
    let mut name: Option<String> = None;
    for line in text.lines() {
        if let Some((before, _)) = line.split_once("Link encap") {
            // The first interface shares its line with the page's XML, so take the last word
            // before "Link encap" (after any closing `>`).
            name = before.rsplit(['>', ' ', '\t']).find(|w| !w.is_empty()).map(String::from);
        } else if let Some(rest) = line.trim().strip_prefix("RX packets:") {
            if let (Some(n), Some(count)) = (&name, rest.split_whitespace().next().and_then(|c| c.parse::<u64>().ok())) {
                out.push((n.clone(), count));
            }
        }
    }
    out
}

/// Decide from the packet counts: whichever of the cable (`eth0`) and the radio carried clearly
/// more is how the speaker is connected.
pub fn from_ifconfig(text: &str) -> Connection {
    let rx = received(text);
    let cable = rx.iter().find(|(n, _)| n == "eth0").map(|(_, c)| *c).unwrap_or(0);
    let radio = rx.iter().filter(|(n, _)| WIRELESS.contains(&n.as_str())).map(|(_, c)| *c).max().unwrap_or(0);
    const ENOUGH: u64 = 100;
    if cable >= ENOUGH && cable > radio.saturating_mul(2) {
        Connection::Wired
    } else if radio >= ENOUGH && radio > cable.saturating_mul(2) {
        Connection::Wireless
    } else {
        Connection::Unknown
    }
}

/// What the system itself says about one speaker: its zone list gives each member a
/// `WirelessMode` (0: cable, 1: wireless). Used when the traffic counts can't decide, which
/// happens on a speaker whose Wi-Fi traffic isn't counted on any interface of its own.
pub fn from_topology(state: &str, ip: &str) -> Connection {
    let Ok(doc) = roxmltree::Document::parse(state) else { return Connection::Unknown };
    let member = doc
        .descendants()
        .find(|n| n.tag_name().name() == "ZoneGroupMember" && n.attribute("Location").is_some_and(|l| l.trim_start_matches("http://").split(':').next() == Some(ip)));
    match member.and_then(|m| m.attribute("WirelessMode")) {
        Some("0") => Connection::Wired,
        Some("1") => Connection::Wireless,
        _ => Connection::Unknown,
    }
}

/// One speaker's health, put together from what the polls already read (nothing new is asked).
#[derive(Clone, Debug)]
pub struct RoomHealth {
    pub name: String,
    pub model: String,
    pub version: String,
    pub connection: Connection,
    /// Did it answer the last time? (None: not asked yet.)
    pub answering: Option<bool>,
    /// Seconds since it last answered, when it has.
    pub last_reply_secs: Option<u64>,
    /// Plain things to try, only when something looks wrong.
    pub tips: Vec<String>,
}

/// One system's health: its speakers and anything worth saying about the system as a whole.
#[derive(Clone, Debug)]
pub struct SystemHealth {
    /// The system's household id, to tell systems of one kind apart.
    pub household: String,
    pub system: crate::model::System,
    pub rooms: Vec<RoomHealth>,
    pub notes: Vec<String>,
}

/// The tip for a speaker that isn't answering while others in its system are.
fn silent_tip(c: Connection) -> String {
    match c {
        Connection::Wired => crate::t!("Check that its power and network cable are plugged in firmly, then unplug it for ten seconds and plug it back in.").to_string(),
        _ => crate::t!(
            "Move it closer to your router or to another speaker, then unplug it for ten seconds and plug it back in. If it keeps dropping off, a network cable usually helps."
        )
        .to_string(),
    }
}

/// Software versions that differ within one system, as "15.5 on Kitchen, Den; 15.4 on Office"
/// (most common first); None when they all match or none is known.
pub fn version_spread(rooms: &[(String, String)]) -> Option<String> {
    let mut groups: Vec<(String, Vec<String>)> = vec![];
    for (name, version) in rooms.iter().filter(|(_, v)| !v.is_empty()) {
        match groups.iter_mut().find(|(v, _)| v == version) {
            Some((_, names)) => names.push(name.clone()),
            None => groups.push((version.clone(), vec![name.clone()])),
        }
    }
    if groups.len() < 2 {
        return None;
    }
    groups.sort_by_key(|(_, names)| std::cmp::Reverse(names.len()));
    Some(groups.iter().map(|(v, names)| format!("{v} - {}", names.join(", "))).collect::<Vec<_>>().join("; "))
}

/// How each system's speakers are doing, with a plain "what to try" where something looks wrong.
pub fn health(s: &crate::model::AppState) -> Vec<SystemHealth> {
    s.households
        .iter()
        .map(|h| {
            let any_answering = h.rooms.iter().any(|r| r.online == Some(true));
            let all_silent = !h.rooms.is_empty() && h.rooms.iter().all(|r| r.online == Some(false));
            let rooms = h
                .rooms
                .iter()
                .map(|r| {
                    let connection = s.connections.get(&r.uuid).copied().unwrap_or(Connection::Unknown);
                    let mut tips = vec![];
                    if r.online == Some(false) && any_answering {
                        tips.push(silent_tip(connection));
                    }
                    RoomHealth {
                        name: r.name.clone(),
                        model: r.model.clone(),
                        version: r.version.clone(),
                        connection,
                        answering: r.online,
                        last_reply_secs: r.last_seen.map(|t| t.elapsed().as_secs()),
                        tips,
                    }
                })
                .collect();
            let mut notes = vec![];
            if all_silent {
                notes.push(crate::t!("None of the speakers in this system are answering. Check that your router is on and that this computer is on the same network, then restart the router if they still don't appear.").to_string());
            }
            let pairs: Vec<(String, String)> = h.rooms.iter().map(|r| (r.name.clone(), r.version.clone())).collect();
            if let Some(spread) = version_spread(&pairs) {
                notes.push(crate::t!("These speakers are on different software versions ({versions}). They can behave oddly until they match; use Check for updates to bring them together.", versions = spread));
            }
            SystemHealth { household: h.id.clone(), system: h.system, rooms, notes }
        })
        .collect()
}

#[cfg(test)]
mod health_tests {
    use super::*;
    use crate::model::{AppState, Household, Room, System};

    fn room(name: &str, version: &str, online: Option<bool>) -> Room {
        Room {
            uuid: name.into(),
            name: name.into(),
            ip: "10.0.0.1".into(),
            model: "One".into(),
            version: version.into(),
            volume: 10,
            muted: false,
            settings: None,
            online,
            last_seen: None,
            problem: String::new(),
        }
    }

    fn state(rooms: Vec<Room>) -> AppState {
        AppState { households: vec![Household { id: "h".into(), system: System::S2, rooms, groups: vec![] }], ..Default::default() }
    }

    #[test]
    fn a_silent_room_among_answering_ones_gets_a_tip_that_fits_how_it_connects() {
        let mut s = state(vec![room("Kitchen", "15.5", Some(true)), room("Den", "15.5", Some(false))]);
        s.connections.insert("Den".into(), Connection::Wired);
        let h = health(&s);
        assert!(h[0].rooms[0].tips.is_empty());
        assert!(h[0].rooms[1].tips[0].contains("cable"), "{:?}", h[0].rooms[1].tips);
        s.connections.insert("Den".into(), Connection::Wireless);
        assert!(health(&s)[0].rooms[1].tips[0].contains("closer"), "wireless gets the other advice");
        assert!(h[0].notes.is_empty(), "same versions, someone answering: nothing to say about the system");
    }

    #[test]
    fn a_wholly_silent_system_points_at_the_network_not_one_speaker() {
        let h = health(&state(vec![room("Kitchen", "15.5", Some(false)), room("Den", "15.5", Some(false))]));
        assert!(h[0].rooms.iter().all(|r| r.tips.is_empty()));
        assert!(h[0].notes[0].contains("router"), "{:?}", h[0].notes);
    }

    #[test]
    fn rooms_not_asked_yet_get_no_advice() {
        let h = health(&state(vec![room("Kitchen", "15.5", None), room("Den", "15.5", Some(true))]));
        assert!(h[0].rooms[0].tips.is_empty() && h[0].notes.is_empty());
    }

    #[test]
    fn different_software_versions_in_one_system_are_noticed() {
        let pair = |n: &str, v: &str| (n.to_string(), v.to_string());
        assert_eq!(version_spread(&[pair("A", "15.5"), pair("B", "15.5"), pair("C", "15.4")]).unwrap(), "15.5 - A, B; 15.4 - C");
        assert!(version_spread(&[pair("A", "15.5"), pair("B", "15.5")]).is_none());
        assert!(version_spread(&[pair("A", "15.5"), pair("B", "")]).is_none(), "an unknown version isn't a difference");
        let h = health(&state(vec![room("A", "15.5", Some(true)), room("B", "15.4", Some(true))]));
        assert!(h[0].notes[0].contains("different software versions"), "{:?}", h[0].notes);
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    fn text(eth0: u64, ath0: u64) -> String {
        format!(
            "<Command cmdline='/sbin/ifconfig'>ath0      Link encap:Ethernet  HWaddr 00:00\n          UP BROADCAST RUNNING MULTICAST  MTU:1500  Metric:1\n          RX packets:{ath0} errors:0 dropped:0 overruns:0 frame:0\n\n\
             br0       Link encap:Ethernet  HWaddr 00:00\n          inet addr:192.168.1.5\n          RX packets:15118057 errors:0 dropped:0 overruns:0 frame:0\n\n\
             eth0      Link encap:Ethernet  HWaddr 00:00\n          UP BROADCAST RUNNING MULTICAST  MTU:1500  Metric:1\n          RX packets:{eth0} errors:0 dropped:0 overruns:0 frame:58\n\n\
             lo        Link encap:Local Loopback\n          RX packets:41 errors:0 dropped:0 overruns:0 frame:0\n</Command>"
        )
    }

    #[test]
    fn traffic_shows_how_a_speaker_is_connected() {
        assert_eq!(from_ifconfig(&text(15_347_629, 0)), Connection::Wired);
        assert_eq!(from_ifconfig(&text(12, 4_000_000)), Connection::Wireless);
        assert_eq!(from_ifconfig(&text(30, 20)), Connection::Unknown, "too little to tell");
        assert_eq!(from_ifconfig(&text(5_000, 4_000)), Connection::Unknown, "both busy: not guessed");
        assert_eq!(from_ifconfig("nothing useful"), Connection::Unknown);
    }

    #[test]
    fn a_wifi_client_interface_counts_as_wireless() {
        // The layout a Sonos One SL (S2) reports on Wi-Fi: its traffic is on `apcli0`, none on `eth0`.
        let t = "<Command cmdline='/sbin/ifconfig'>apcli0    Link encap:Ethernet  HWaddr 00:00\n          RX packets:7663411 errors:0\n\nbr0       Link encap:Ethernet  HWaddr 00:00\n          RX packets:7655978 errors:0\n\neth0      Link encap:Ethernet  HWaddr 00:00\n          RX packets:0 errors:0\n\nra0       Link encap:Ethernet  HWaddr 00:00\n          RX packets:0 errors:0\n</Command>";
        assert_eq!(from_ifconfig(t), Connection::Wireless);
    }

    #[test]
    fn the_systems_own_report_decides_when_traffic_cannot() {
        let state = |mode: &str| {
            format!(
                "<ZoneGroups><ZoneGroup Coordinator=\"RINCON_A\"><ZoneGroupMember UUID=\"RINCON_A\" Location=\"http://10.0.0.5:1400/xml/device_description.xml\" ZoneName=\"Den\" WirelessMode=\"{mode}\" ChannelFreq=\"5200\"/><ZoneGroupMember UUID=\"RINCON_B\" Location=\"http://10.0.0.6:1400/xml/device_description.xml\" ZoneName=\"Office\" WirelessMode=\"0\"/></ZoneGroup></ZoneGroups>"
            )
        };
        assert_eq!(from_topology(&state("1"), "10.0.0.5"), Connection::Wireless);
        assert_eq!(from_topology(&state("0"), "10.0.0.5"), Connection::Wired);
        assert_eq!(from_topology(&state("1"), "10.0.0.6"), Connection::Wired, "each member is read for itself");
        assert_eq!(from_topology(&state("2"), "10.0.0.5"), Connection::Unknown, "other modes are not guessed");
        assert_eq!(from_topology(&state("1"), "10.0.0.9"), Connection::Unknown, "not a member");
        assert_eq!(from_topology("not xml", "10.0.0.5"), Connection::Unknown);
    }

    #[test]
    fn interfaces_are_read_by_name() {
        let rx = received(&text(7, 9));
        assert!(rx.contains(&("eth0".to_string(), 7)) && rx.contains(&("ath0".to_string(), 9)) && rx.contains(&("lo".to_string(), 41)), "{rx:?}");
    }

    /// Read-only check against a real speaker (prints how it's connected, no addresses):
    /// `ROOMTONE_SPEAKER=<ip> cargo test real_speaker_connection -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_speaker_connection() {
        let Ok(ip) = std::env::var("ROOMTONE_SPEAKER") else {
            eprintln!("Set ROOMTONE_SPEAKER=<ip> to run this.");
            return;
        };
        let c = crate::net::speaker::connection(&ip);
        eprintln!("connection: {c:?}");
        assert!(c.is_some(), "the speaker answers its status page");
    }
}
