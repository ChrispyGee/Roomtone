# Playing somewhere other than a Sonos speaker

*A report with a recommendation, written 2026-12-14. Nothing here is built. It answers [roadmap item 16](ROADMAP.md) ("Other kinds of speakers") for the part that is cheapest and most useful first: playing on the phone or computer itself, and what that opens up for Bluetooth, AirPlay and Google Cast.*

**What was checked, and what wasn't.** The source layer, the roadmaps and the competitor notes in this repository were read. The behaviour of the AirPlay and Cast protocols, their licences and the platform rules below are from general knowledge and have **not** been looked up for this report; each is marked *check first* where a decision depends on it. No device was tried.

## Recommendation

1. **Yes, offer "This phone" (and "This computer") as a place to play**, for music Roomtone can fetch as a plain web address: internet radio, podcasts, the Internet Archive, and files served from the computer's library. Streaming services (Spotify and the like) keep their music on the speakers and can't play this way, and the app should say so in words.
2. **Bluetooth comes with it almost for free**, because the system sends the phone's sound to whichever Bluetooth speaker or headphones are connected. **AirPlay on iPhone and iPad also comes with it**, through the system's own route picker. Neither needs Roomtone to speak a protocol.
3. **Google Cast is a separate, later step** (the Cast SDK, one device per play, the device fetches the address itself). **AirPlay from Android or a computer, and other DLNA speakers, are larger and should wait** for a real device to test on and a reason to build them.
4. Build it in the order in *Phases*. The first phase is small enough to try on one platform before committing to the rest.

## What can play where

| Music | This phone or computer | Cast (later) | AirPlay | Why |
| --- | --- | --- | --- | --- |
| Internet radio (Radio Browser and stations) | Yes | Yes | Yes on iPhone and iPad via the system | The core already turns a station into a stream address (`resolve_stream`) |
| Podcasts | Yes | Yes | Yes (as above) | Episodes are plain addresses |
| Internet Archive | Yes | Yes | Yes (as above) | Plain addresses |
| Files from the computer's library | Yes, while Roomtone is open on that computer | Yes, same | Yes (as above) | Roomtone already serves them to the speakers over the home network |
| Spotify, Apple Music, other signed-in services | **No** | No | No | The speaker holds the sign-in and the music is protected; the phone gets no address it may play |
| Sonos Radio and other Sonos-only sources | **No** | No | No | Same reason |

So "This phone" has a smaller catalogue than a Sonos room. The Music page must show what is playable for the chosen place, and say why the rest isn't (*Plays on Sonos speakers only*), instead of hiding it or failing when tapped.

## The ways to send sound

| Place | How | What it can do | Work | Notes |
| --- | --- | --- | --- | --- |
| This phone's speaker or earpiece | The app's own player (Media3 on Android, AVPlayer on iPhone) | Play, pause, seek, volume (the phone's), lock-screen controls, background play | **Medium** | The Android media session already exists for the Sonos controls (§20 in the phone spec), so it grows rather than starts |
| Bluetooth speaker or headphones | The system's output chooser; the app plays locally and the system routes it | As local play; the volume is the phone's own | **Almost nothing** once local play works | Roomtone doesn't discover or pair anything. It shows a button that opens the system chooser. Android and iOS differ in where that chooser is |
| AirPlay, from iPhone and iPad | The system route picker, again through local play | As local play | **Almost nothing** on top of local play | Apple's picker lists the AirPlay receivers on the network. *Check first:* wording and logo use |
| AirPlay, from Android or a computer | Roomtone would have to send the stream itself (the protocol is not openly published; libraries exist) | Play, volume, metadata | **Large** | *Check first:* licence and legal position of any library; encryption and pairing change between AirPlay versions. Needs a real receiver to test on |
| Google Cast | The Cast SDK on Android and iPhone; the Cast device is given an address and fetches it | Play, pause, seek, volume, status | **Medium** | *Check first:* the SDK's terms, the developer registration, and the logo and name rules. Needs a real Cast device |
| Other DLNA speakers | Roomtone already speaks UPnP to Sonos | Play a URL, volume, basic status | **Medium** | Many vendors "support" DLNA unevenly; worth a read-only finder first, as the roadmap already says |

## How it fits the design

- **A new kind of place, with a list of what it can do.** The core thinks in Sonos systems, rooms and groups. A place that plays locally has no group with Sonos rooms (nothing would stay in step), no queue kept on the device, no sound settings and no scenes. The screens should offer only what the place can do, taken from that list, and not try-then-fail.
- **The core stays out of audio.** It already finds the music and turns it into an address. It would also hand the app a short "play this" answer: the address, the title, artist and picture. The app plays it with the system's player. This keeps the rule in the phone notes that speaker work goes through the core, without teaching the core to decode sound. On the desktop the same would need an audio library in the app, which is a choice to make when that phase arrives.
- **One place at a time.** "This phone" is its own card on the Rooms page, shown only when turned on in Settings, so people who only use Sonos see nothing new. Play along, move music and scenes stay Sonos-only; *Move music to…* could later offer "This phone" (a Sonos room's radio station carries over; a service song doesn't).
- **Roomtone Pro.** Local play costs nothing to run and fits the free part. Sending to Cast or AirPlay is a candidate for Pro. Decide when it is built.
- **Privacy and network.** No new destinations: the radio and podcast hosts are the same ones the speakers already use, and Cast and AirPlay discovery stays on the home network. No sign-in, no account, no analytics.
- **Safety.** The phone's volume is the phone's. Roomtone's volume limits and quiet hours are about Sonos rooms and don't apply, and the app shouldn't say or imply that they do.

## Mocks

![This phone as a room, and the choice of what to play through](images/other-outputs-mock-rooms.svg)

![The Music page while This phone is the place, and a sketch of the desktop list](images/other-outputs-mock-music.svg)

1. The Rooms page with a **This phone** card above the Sonos rooms. It shows what is playing, which output it is going through, play or pause and a volume slider.
2. Tapping the card opens **Play on this phone through**: the phone's speaker, a Bluetooth speaker or headphones (opens the system chooser), AirPlay (iPhone and iPad only) and, later, Google Cast.
3. The Music page while This phone is the place: what can play there, and services that can't, with the reason in words.
4. A sketch of the desktop list: **This computer** first, then Sonos rooms, and a greyed list of what may come later.

## Phases

| Phase | What | Needs | Done when |
| --- | --- | --- | --- |
| 0 | This report agreed; the open questions below answered | The owner | A decision recorded here |
| 1 | **This phone on Android**: the card, radio, podcasts and Archive, lock-screen controls, "Plays on Sonos speakers only" notes, six languages | The Pixel and the emulator | Seen on a real Pixel playing a station, through the speaker and through a Bluetooth device |
| 2 | **This phone on iPhone and iPad**, with the system route picker for AirPlay and Bluetooth | The iPad and an iPhone, and one AirPlay receiver | Seen on a real device with a real receiver |
| 3 | **This computer** on the desktop app | An audio decoder choice; the desktop's output device | A station playing from the app on the three desktop systems |
| 4 | **Google Cast** from the phones | A Cast device; the SDK terms read | A station and a podcast on a real Cast device |
| 5 | AirPlay from Android and computers, and DLNA finder | A reason, a receiver and a legal read | Only if people ask |

Each phase is a small pull request with its spec, changelog and device test plan updated, and is **experimental until tried on a real device**, and says so on screen.

## Risks and costs

- **Scope.** The product is a Sonos controller, and the competitor notes already say Bluetooth and phone-library casting are "not what a Sonos controller needs". This widens the audience (people with a Sonos at home and Bluetooth elsewhere) and also the testing, because every new place needs a real device. Phase 1 alone is the cheap way to learn whether people want it.
- **Background play.** Playing locally means the app must keep playing with the screen off, show controls on the lock screen and handle calls, headphones being pulled out and other apps taking over the sound. This is a different job from remote control and has its own bugs.
- **Store review and names.** Cast, AirPlay and Bluetooth are other companies' or standards bodies' marks. Use their wording and logos only as their rules allow. *Check first* before putting any of them on a screen or in a store listing.
- **Expectations.** Some people will expect Spotify to work on "This phone". The words on screen have to make the limit obvious before they try.
- **Testing.** Only radio, podcasts and the Archive can be tried without a speaker of another make. Cast and AirPlay need real devices; the notes record that none is at hand.

## Decisions (owner, 2026-12-14)

1. **Wanted.** Users have asked for it. Sonos stays the main focus; local play is a convenience for people who want one app for music and podcasts.
2. **Off by default.** It is an experimental feature, switched on in Settings. With it off, nothing about "This phone" shows.
3. **Pro on the phones; free on the desktop.** Local play, Google Cast and AirPlay are Roomtone Pro features on the phone apps. Everything on the desktop app is free (it has no Pro gate), so "This computer" is free. (This replaces the earlier suggestion that local play be free everywhere.)
4. **Android first.**
5. **Test devices.** The office Google Home Mini can be used to try Cast and Bluetooth. No AirPlay receiver is named yet.

## A much smaller set of music sources when playing locally

Playing on the phone or computer reaches only a fraction of what the speakers can play. **Works locally:** radio stations the person added, podcasts, Internet Archive items, and songs from the computer's library. **Speaker-only:** Spotify and every other signed-in service, Sonos Radio and the radio directory, line-in (TV, turntable), the queue, saved Sonos playlists that hold service music, and network shares. This must be said plainly in the product, not left to be found out:

- In the setting's own description ("Plays radio, podcasts, the Internet Archive and your computer's songs. Music services such as Spotify only play on your Sonos speakers.").
- On Music while the target is the phone or computer: a short line at the top, and speaker-only rows dimmed and marked *Plays on Sonos speakers only* (already built on Android).
- In the store listing and the help text, so no one buys Pro expecting Spotify on the phone.

## Can our Spotify sign-in play Spotify on the phone?

**Probably not as it stands, and the reason is the sign-in itself.** The sign-in used to browse a service is the one the speaker system uses for it (through Sonos's service interface). What it returns for Spotify is a reference that only a Sonos speaker can decode: the item's type is `audio/x-spotify` and the address is `x-sonos-spotify:…`, not a web address with audio behind it. Our sign-in therefore can't be turned into sound on the phone, however it is presented.

What could work, and what each costs (*check first*: from general knowledge, not looked up):

- **Hand off to the Spotify app on the phone.** Use Spotify's own sign-in and its remote-control interface (App Remote or the Web API's start-playback call) to tell the Spotify app on the phone to play. The sound comes from the Spotify app, not from Roomtone. This is a new sign-in (Spotify's, not the speaker system's), a new network destination (Spotify's servers), a Spotify developer registration with its usage limits, and the person needs the Spotify app and, I believe, Premium. It also conflicts with the "no accounts, no new network destinations" rules, so it needs an explicit decision before any work.
- **Play Spotify audio inside Roomtone.** Not available to third-party apps, as far as I know. Treat as no.
- **Other services** (Apple Music, Amazon, Deezer and the rest) have the same shape: protected audio, with each service's own app or SDK as the only legitimate player.

So phase 1 stays with sources that are plain addresses, and the "Plays on Sonos speakers only" note stays on the services. The Spotify hand-off is a possible later phase, only if it is wanted and the rules question is settled.

