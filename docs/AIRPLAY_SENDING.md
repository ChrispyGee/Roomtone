# Sending audio to AirPlay receivers: feasibility report

*Status: research only, no product code. Written 2026-12-14 for [ROADMAP](ROADMAP.md) item 16. Nothing here was tested on real devices; no device was contacted and no audio was played. Everything below is from public pages read on 2026-12-14 (URLs given). Anything not confirmed from a primary source is marked **unverified**.*

## Summary

- **macOS desktop:** the system has AirPlay output built in, but there is **no public API for a third-party app to pick or drive AirPlay 2 targets** on macOS (Wikipedia's MFi/AirPlay articles say this; weak source, **unverified against Apple docs**). The user can route all Mac audio to a HomePod from the menu bar's Sound control, so "play on this computer" already reaches AirPlay on a Mac with no Roomtone work. Windows and Linux have nothing like it.
- **Realistic path for Android and desktop:** *stream audio* to the receiver with the older **RAOP / "AirPlay 1"** protocol (what pyatv and libraop do), not "tell the receiver to fetch a URL". HomePods and Apple TVs accept RAOP streams, but newer ones need pairing, and **Apple's own AirPlay 2 protocol is undocumented**; open-source AirPlay 2 *sending* is partial.
- **Licences:** the best candidates are MIT (libraop, pyatv). OwnTone (GPL-2.0) is not usable in closed code. No Rust or JVM library was verified as ready to use.
- **Recommendation:** do **not** commit to AirPlay yet. Do Google Cast first (documented SDK, owner already has a Google Home Mini). If AirPlay is wanted, run a time-boxed spike on the desktop with a RAOP sender in a separate process, and buy a HomePod mini and an Apple TV first. See the end.

## 1. Two approaches

### A. Tell the receiver to fetch a URL ("play URL")

The sender gives an Apple TV a web address over AirPlay's video protocol, and the receiver downloads and plays it itself (like casting a video from an iPhone).

- pyatv lists "AirPlay play URL (including local files)" and says the AirPlay (video) protocol has "very limited support"; it applies to Apple TVs ([pyatv supported features](https://pyatv.dev/documentation/supported_features/)). The protocols table there lists the AirPlay video protocol for Apple TV only, and RAOP for HomePod and third-party speakers.
- Community reports (not Apple) say sending a stream URL to a HomePod mini via pyatv sometimes plays and sometimes fails with "Streaming the requested media is not supported" ([Home Assistant forum, search result, not opened](https://community.home-assistant.io/t/working-solution-homepod-gen-1-tts-via-pyatv-fix-for-the-10-second-timeout-ha-green-piper-june-2026/1015165)). The Home Assistant Apple TV page says that for streams "the best bet is MP4" ([source](https://www.home-assistant.io/integrations/apple_tv/)). Whether a HomePod accepts HLS is **unverified**.
- Upside: the receiver pulls the audio, so the phone or computer need not stay in the loop and radio keeps playing if the app closes. Downside: Apple TV only in practice, picky about formats, and our radio/podcast/Archive addresses are plain MP3/AAC/Ogg rather than Apple-style HLS.

### B. Stream audio to the receiver (RAOP / AirTunes, AirPlay 2)

The sender decodes (or relays) audio and pushes it as RTP over UDP, with an RTSP session on TCP.

- **RAOP ("AirPlay 1")** is the old audio protocol. pyatv: `stream_file` works from files and basic http(s); WAV, MP3, FLAC, OGG; one stream at a time; volume works, other remote commands (play/pause) do not; password-protected devices only work with RAOP; Apple TV 4 and later need pairing ([pyatv supported features](https://pyatv.dev/documentation/supported_features/)).
- Devices pyatv lists as verified for RAOP audio: Apple TV 3, Apple TV 4K gen 1, HomePod mini (tvOS/HomePod software 14.5 at the time), AirPort Express, a Yamaha receiver, shairport-sync, airplay2-receiver. **No full-size HomePod, no other AirPlay 2 speaker, and no HomePod on current software is listed** (same page). Current HomePod behaviour is therefore **unverified** by that source.
- Music Assistant (a current project) says it "implements RAOP and AirPlay2", uses AirPlay 2 where the device supports it, and says HomePods, Apple TVs and many third-party speakers work; lossless up to 48 kHz/24-bit on AirPlay 2, 44.1 kHz/16-bit on AirPlay 1 ([Music Assistant AirPlay page](https://www.music-assistant.io/player-support/airplay/), read 2026-12-14). It does not say which library it uses (**unverified**). So AirPlay 2 sending exists in the wild, but there is no clear reusable library for it (section 3).
- Multi-room sync across several AirPlay receivers needs AirPlay 2 timing; pyatv's pages don't mention it (treat as **not supported**). OwnTone says it plays to "AirPlay 1+2 speakers" ([OwnTone repo](https://github.com/owntone/owntone-server)).

**Which fits Roomtone?** B. Our sources are plain web addresses, so the app would fetch and decode them and push PCM/ALAC, or hand the URL to a helper process. That keeps phones/computers busy (battery, Wi-Fi) and ties playback to the app running. A only helps for Apple TV.

## 2. Pairing, authentication, encryption, and what's documented

**Apple publishes no AirPlay protocol specification for third parties** that I could find. The public AirPlay developer page did not render for the fetch tool (unverified). What exists is reverse-engineered:

- [Unofficial AirPlay Specification](https://openairplay.github.io/airplay-spec/): says it was gathered "by using various techniques of reverse engineering", so "somewhat inaccurate and incomplete". It covers Apple TV 5.0 / iOS 5.1 (about 2012). Not a source for AirPlay 2.
- [pyatv protocol notes](https://pyatv.dev/documentation/protocols/): legacy "device authentication" arrived with tvOS 10.2 and also works for RAOP; AirPlay 2 needs HomeKit-style (HAP) authentication, which forces encryption. pyatv supports **only legacy pairing for RAOP**, "as encryption has not been implemented for HAP based authentication" (supported-features page). The AirPlay 2 discovery/pairing sections of the protocol notes are marked TBD (as read; the page was long and partly summarised, so treat that as **partly unverified**).
- Companion-protocol pairing needs a PIN shown on the Apple TV (works on Apple TV, not HomePod or Mac).
- Music Assistant: Apple TVs, HomePods and other AirPlay 2 speakers "must be paired" by entering the PIN shown on the device; password-protected devices ask for the password; HomePods must be set to everyone on the network, not "Only people in this home"; HomeKit "has been reported to interfere"; 24-bit can crackle on HomePods over Wi-Fi.
- **Receiver access settings.** Apple's HomePod guide ([Let other people play audio on HomePod](https://support.apple.com/guide/homepod/apdb68d3dec5/homepod), reached by search, body not fetched) is described in search results as offering *Everyone*, *Anyone on the Same Network*, *Only People Sharing This Home*, and a password toggle. Home Assistant's Apple TV page says the Apple TV must allow "Anyone on the Same Network" and the Home app's Speakers & TV access must be "Everyone" for pairing to work ([source](https://www.home-assistant.io/integrations/apple_tv/)). Exact wording per OS version: **unverified**.
- **MFi / AirPlay licensing.** Apple's MFi site says AirPlay audio is an MFi-licensed technology for *hardware* makers ([MFi FAQ](https://mfi.apple.com/faqs), reached by search, not fetched). The AirPlay 2 receiver key exchange uses MFi authentication chips (`et=4` MFiSAP in pyatv's notes), so *receivers* carry Apple hardware auth; *senders* open-source projects work around it differently. Whether a software-only sender on a non-Apple platform needs an Apple licence: **unverified; Apple's public pages do not say.** A 2011 report says licensees paid $4 per component ([MacRumors](https://www.macrumors.com/2011/03/23/apple-seeking-to-license-airplay-for-video-streaming)), which is old and about hardware. We should assume there is no licence we can obtain as an app maker, and ask Apple (or a lawyer) before shipping.

**Practical result:** expect "works with older devices and with receivers set to allow anyone, with a PIN step for Apple TV and HomePod", and expect breakage whenever Apple changes the protocol. We cannot promise it works with every HomePod.

## 3. Open-source libraries

Licences below are from the repos' licence files read on 2026-12-14 unless noted. "Last commit" is from the commits page.

| Project | Licence | Last commit seen | Role | Fit |
| --- | --- | --- | --- | --- |
| [libraop](https://github.com/philippe44/libraop) (C) | **MIT** (LICENSE.txt; bundled third-party code keeps its own licences, not audited) | 2026-12-13 | RAOP sender and library; README says Windows, macOS, Linux x86/ARM; AirPlay 2 not claimed | Best candidate for RAOP. C, so Rust via FFI or a bundled helper, and NDK/JNI on Android (**unverified** that it builds for Android) |
| [pyatv](https://github.com/postlund/pyatv) (Python) | **MIT** (LICENSE.md) | Release 0.18.0 on 2026-06-19 (releases page) | Controller plus sender; play-URL (Apple TV), RAOP stream, volume; AirPlay 2 only for remote control | Good reference and a test tool; Python is a poor fit to embed in a phone app or a small desktop download |
| [OwnTone](https://github.com/owntone/owntone-server) (C) | **GPL-2.0** (COPYING) | 2026-12-14 | Server that plays to AirPlay 1+2 and Cast | **Incompatible** with closed code. Could only be a separately installed program the user runs |
| [shairport-sync](https://github.com/mikebrady/shairport-sync) (C) | Per-file ("refer to the individual source files"); not resolved | 2026-12-14 | **Receiver**, not sender | Useful as a *test receiver* only |
| [openairplay/airplay2-receiver](https://github.com/openairplay/airplay2-receiver) (Python) | No licence file found in the file listing: no grant visible | 2023-10-02 | Receiver | Don't use; test receiver at most |
| [serezhka/java-airplay-lib](https://github.com/serezhka/java-airplay-lib) (Java) | MIT | 2022-12-14 | AirPlay 2 **receiver** library | Not a sender; stale |
| [LinusU/rust-raop-player](https://github.com/search?q=raop+language%3ARust&type=repositories) (Rust) | **Unverified** | search shows "Sep 11" (no year) | RAOP sender, 32 stars | Probably a port of libraop's sender; check licence |
| Lyoraxis/raop-sender, mickegris/raop_send, SkrOYC/pyatv-rs (Rust) | **Unverified** | various | Small, 0-2 stars | Not mature |

Not found: any maintained **JVM/Kotlin** AirPlay *sender* (my agents did not complete that search; **unverified**), and crates.io's list (the page did not render; run `cargo search airplay` to check). Music Assistant's mobile app is Kotlin (Apache-2.0) but that is a remote control for a server, not a sender.

**Compatibility with closed code:** MIT libraries (libraop, pyatv) need only a copyright notice. GPL code (OwnTone) would force the combined program open. Receivers' licences don't matter unless bundled. Because libraop carries bundled third-party code, run a licence audit before shipping.

**Safest architecture if we do it:** run a RAOP sender as a separate helper process (desktop) or a small native library (Android), so Roomtone's core stays free of protocol code and a break can be fixed by swapping the helper.

## 4. Legal and store risks

- **Name and logo.** AirPlay is a registered Apple mark, listed as a "software feature"; use it as an adjective ("AirPlay speakers"), not as a verb or plural; marks stay in English in translated text ([Apple trademark list](https://www.apple.com/legal/intellectual-property/trademark/appletmlist.html), footer "updates as of November 20, 2026"; [App Store marketing guidelines](https://developer.apple.com/app-store/marketing/guidelines/), which also say not to suggest an association with Apple). The "Works with Apple AirPlay" badge is for licensed hardware makers (**unverified**: I could not read the licensing page). We should use the word "AirPlay" only descriptively ("send to AirPlay speakers") and never the logo or badge; also check the exact rules in [Apple's third-party guidelines](https://www.apple.com/legal/intellectual-property/guidelinesfor3rdparties.html) (not read).
- **Reverse-engineered protocol.** Roomtone already works this way with Sonos' local protocol (see [PROTOCOL.md](PROTOCOL.md)). I found no source on Apple taking action against open-source AirPlay senders (the search for this was not completed; **unverified**). Several widely used projects (OwnTone, Music Assistant, Home Assistant) ship AirPlay sending today.
- **Google Play.** The Impersonation policy bans apps that falsely imply an affiliation with or authorisation by another company ([Google Play policy](https://support.google.com/googleplay/android-developer/answer/9888374)). It has no rule about reverse-engineered protocols; other Play policy pages were not read. Descriptive naming of AirPlay avoids the impersonation problem.
- **Apple App Store (iOS)** is not affected: iOS uses the system route picker.
- **Security.** Pairing credentials for Apple devices would be stored on the phone/computer: treat like any other secret, off by default, nothing in logs.

## 5. Recommendation, phases and test devices

**Order:** Google Cast first (documented, owner already has a Google Home Mini). AirPlay second, and only after phase 0 below shows it works on real receivers.

| Phase | What | Effort (rough, one developer) |
| --- | --- | --- |
| 0. Spike (desktop) | Run libraop's sender and pyatv's `stream_file` (as separate tools, by hand, one test receiver at a time) against a HomePod mini and an Apple TV: record which pair, need a PIN, play MP3/AAC, and how long it stays stable. Decide go/no-go. Also read Apple's licensing terms or ask Apple. | 2-4 days, plus buying devices |
| 1. Discovery only | Read-only: find `_raop._tcp` and `_airplay._tcp` receivers via mDNS and list them in the app. No playback. | 2-3 days desktop; similar on Android (NSD) |
| 2. Desktop RAOP sending | Helper process around libraop; play one web address (radio/podcast) to one receiver; volume; pairing UI (PIN/password). Own `Cmd`s, demo support, and MCP tools per [AGENTS.md](../AGENTS.md). | 2-3 weeks |
| 3. Android | libraop via NDK (or a Kotlin RAOP port), foreground service, same pairing UI | 3-5 weeks, higher risk (no known maintained JVM sender) |
| 4. Later | Grouping/multi-room sync, AirPlay 2 features, queue mirroring | unknown; AirPlay 2 sending is partial in open source |

**Test devices to buy (none are named yet):**
1. **HomePod mini** (current AirPlay 2; most Roomtone users' likely target).
2. **Apple TV 4K** (pairing PIN, play-URL path, tvOS settings).
3. Optional: a cheap third-party AirPlay speaker or older AirPort Express for classic RAOP. A Raspberry Pi running shairport-sync is a free software test receiver for protocol work (it is a receiver, so no real-world pairing behaviour).
The Google Home Mini is a Cast device and **cannot** test AirPlay. Use a spare Apple ID/Home for the HomePod so household settings are not touched, and follow the AGENTS.md rule about shared real speakers.

**Open questions for the owner:** is closed-source desktop likely (rules out GPL)? Is a "may stop working after an Apple update" label acceptable? Who will check Apple's licensing position before release?

## Sources not readable on 2026-12-14

Apple developer AirPlay and MFi pages (body didn't load), Apple HomePod support pages (fetch failed; seen only via search), emanuelecozzi.net AirPlay 2 notes (expired certificate), crates.io search (script-rendered).
