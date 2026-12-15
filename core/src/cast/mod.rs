//! Google Cast: finding Cast devices on the home network and talking to them (experimental).
//!
//! * [`proto`]: the Cast v2 message format, by hand (no protobuf library).
//! * [`session`]: one TLS connection to one device (port 8009): connect, keep alive, launch the
//!   Default Media Receiver, load an address, play, pause, seek, stop, volume, status.
//! * this file: what a device is, and how it is found (DNS-SD `_googlecast._tcp`).
//!
//! Nothing here knows about rooms or the window; `cast_play` turns devices into places to play.
//! The sender never leaves the home network: it refuses a device whose address isn't a
//! home-network address, and the traffic is listed in SPEC.md §9.

pub mod proto;
#[cfg(feature = "cast")]
pub mod session;

use std::collections::HashMap;
use std::net::IpAddr;

/// The DNS-SD service type Cast devices announce.
pub const SERVICE_TYPE: &str = "_googlecast._tcp.local.";
/// The port Cast devices listen on for senders.
pub const PORT: u16 = 8009;

/// A Cast device found on the network.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// The device's own id (32 hex characters) from its announcement; steady across restarts.
    pub id: String,
    /// The name the owner gave it ("Office speaker").
    pub name: String,
    /// What it is ("Google Home Mini", "Chromecast").
    pub model: String,
    pub ip: IpAddr,
    pub port: u16,
    /// A group of speakers set up in the Google Home app (plays in step as one).
    pub group: bool,
    /// Sound only: no screen.
    pub audio_only: bool,
}

/// Capability bits in the announcement's `ca` field.
const CA_VIDEO_OUT: u32 = 1;
const CA_AUDIO_OUT: u32 = 4;
const CA_MULTIZONE_GROUP: u32 = 32;

/// Make a [`Device`] from what an announcement says. `txt` looks up a TXT key, `instance` is the
/// service's instance name (used when the device doesn't give a friendly name). `None` when it
/// has no usable address, cannot play sound, or has no id.
pub fn parse_announcement(instance: &str, ips: &[IpAddr], port: u16, txt: impl Fn(&str) -> Option<String>) -> Option<Device> {
    // Home-network IPv4 first: the device is reached by that address, and link-local IPv6
    // addresses need an interface name we don't have.
    let ip = ips.iter().copied().find(|ip| ip.is_ipv4() && crate::local_play::is_private_host(&ip.to_string())).or_else(|| ips.iter().copied().find(|ip| ip.is_ipv4()))?;
    let ca: u32 = txt("ca").and_then(|c| c.trim().parse().ok()).unwrap_or(CA_AUDIO_OUT);
    if ca & (CA_AUDIO_OUT | CA_VIDEO_OUT) == 0 {
        return None;
    }
    let id = txt("id").map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))?;
    let name: String = txt("fn").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| instance.split("._googlecast").next().unwrap_or(instance).to_string());
    let name: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
    let model = txt("md").unwrap_or_default().trim().chars().filter(|c| !c.is_control()).take(60).collect();
    Some(Device { id, name, model, ip, port: if port == 0 { PORT } else { port }, group: ca & CA_MULTIZONE_GROUP != 0, audio_only: ca & CA_VIDEO_OUT == 0 })
}

/// What discovery found, kept by announcement name so a device that goes away can be dropped.
#[derive(Default)]
pub struct Found {
    by_instance: HashMap<String, Device>,
}

impl Found {
    pub fn add(&mut self, instance: String, d: Device) {
        self.by_instance.insert(instance, d);
    }
    pub fn remove(&mut self, instance: &str) -> bool {
        self.by_instance.remove(instance).is_some()
    }
    /// The devices, one per id, by name.
    pub fn devices(&self) -> Vec<Device> {
        let mut by_id: HashMap<&str, &Device> = HashMap::new();
        for d in self.by_instance.values() {
            by_id.insert(&d.id, d);
        }
        let mut v: Vec<Device> = by_id.into_values().cloned().collect();
        v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.id.cmp(&b.id)));
        v
    }
}

#[cfg(feature = "cast")]
mod browse {
    use super::*;
    use std::sync::{Mutex, OnceLock};

    fn daemon() -> &'static Mutex<Option<mdns_sd::ServiceDaemon>> {
        static D: OnceLock<Mutex<Option<mdns_sd::ServiceDaemon>>> = OnceLock::new();
        D.get_or_init(Default::default)
    }

    /// Start listening for Cast devices. Only asks the network (mDNS, UDP 5353) and listens; it
    /// sends nothing to a device. `on_change` gets the whole list whenever it changes. A second
    /// call restarts the search.
    pub fn start(on_change: impl Fn(Vec<Device>) + Send + 'static) -> Result<(), String> {
        stop();
        let d = mdns_sd::ServiceDaemon::new().map_err(|e| e.to_string())?;
        let rx = d.browse(SERVICE_TYPE).map_err(|e| e.to_string())?;
        *daemon().lock().unwrap_or_else(|e| e.into_inner()) = Some(d);
        std::thread::spawn(move || {
            let mut found = Found::default();
            loop {
                match rx.recv() {
                    Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                        let ips: Vec<IpAddr> = info.get_addresses().iter().map(|a| a.to_ip_addr()).collect();
                        let instance = info.get_fullname().to_string();
                        if let Some(dev) = parse_announcement(&instance, &ips, info.get_port(), |k| info.get_property_val_str(k).map(str::to_string)) {
                            found.add(instance, dev);
                            on_change(found.devices());
                        }
                    }
                    Ok(mdns_sd::ServiceEvent::ServiceRemoved(_, full)) => {
                        if found.remove(&full) {
                            on_change(found.devices());
                        }
                    }
                    Ok(_) => {}
                    // The search was stopped.
                    Err(_) => break,
                }
            }
        });
        Ok(())
    }

    /// Stop listening.
    pub fn stop() {
        if let Some(d) = daemon().lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = d.shutdown();
        }
    }
}
#[cfg(feature = "cast")]
pub use browse::{start as start_browsing, stop as stop_browsing};

#[cfg(test)]
mod tests {
    use super::*;

    fn txt<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| pairs.iter().find(|(a, _)| *a == k).map(|(_, v)| v.to_string())
    }
    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn a_speakers_announcement_becomes_a_device() {
        let t = [("id", "0123456789abcdef0123456789abcdef"), ("fn", "Office speaker"), ("md", "Google Home Mini"), ("ca", "199172")];
        let d = parse_announcement("Google-Home-Mini-0123._googlecast._tcp.local.", &[ip("fe80::1"), ip("192.168.1.40")], 8009, txt(&t)).unwrap();
        assert_eq!((d.name.as_str(), d.model.as_str(), d.ip, d.port), ("Office speaker", "Google Home Mini", ip("192.168.1.40"), 8009));
        assert!(d.audio_only && !d.group, "ca 199172 has audio out and no video out");
    }

    #[test]
    fn a_screen_and_a_speaker_group_are_told_apart() {
        let tv = [("id", "aa"), ("fn", "Living room TV"), ("ca", "5")];
        assert!(!parse_announcement("x", &[ip("10.0.0.2")], 8009, txt(&tv)).unwrap().audio_only);
        let grp = [("id", "bb"), ("fn", "Downstairs"), ("ca", "36")];
        assert!(parse_announcement("x", &[ip("10.0.0.3")], 8009, txt(&grp)).unwrap().group);
    }

    #[test]
    fn without_a_name_the_announcement_name_is_used_and_odd_ones_are_refused() {
        let t = [("id", "cc")];
        let d = parse_announcement("Chromecast-Audio-cc._googlecast._tcp.local.", &[ip("10.0.0.4")], 0, txt(&t)).unwrap();
        assert_eq!((d.name.as_str(), d.port), ("Chromecast-Audio-cc", 8009));
        assert!(parse_announcement("x", &[], 8009, txt(&t)).is_none(), "no address");
        assert!(parse_announcement("x", &[ip("fe80::1")], 8009, txt(&t)).is_none(), "only an IPv6 link-local address");
        assert!(parse_announcement("x", &[ip("10.0.0.4")], 8009, txt(&[("fn", "No id")])).is_none(), "no id");
        assert!(parse_announcement("x", &[ip("10.0.0.4")], 8009, txt(&[("id", "../etc"), ("fn", "Bad")])).is_none(), "an id with odd characters");
        assert!(parse_announcement("x", &[ip("10.0.0.4")], 8009, txt(&[("id", "dd"), ("ca", "2")])).is_none(), "can't play sound or pictures");
    }

    #[test]
    fn found_devices_come_once_by_name_and_go_when_removed() {
        let mk = |id: &str, name: &str| Device { id: id.into(), name: name.into(), model: String::new(), ip: ip("10.0.0.9"), port: 8009, group: false, audio_only: true };
        let mut f = Found::default();
        f.add("b._googlecast._tcp.local.".into(), mk("2", "Bedroom"));
        f.add("a._googlecast._tcp.local.".into(), mk("1", "attic"));
        f.add("b2._googlecast._tcp.local.".into(), mk("2", "Bedroom"));
        assert_eq!(f.devices().iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["attic", "Bedroom"]);
        assert!(f.remove("a._googlecast._tcp.local.") && !f.remove("a._googlecast._tcp.local."));
        assert_eq!(f.devices().len(), 1);
    }
}
