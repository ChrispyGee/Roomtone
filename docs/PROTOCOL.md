# How Roomtone talks to the speakers

Notes on the local protocols the app uses. Everything here was worked out from the speakers' own published service descriptions and their replies, not from any other app's code. When you learn something new about the speakers, add it here. The code lives in `src/net/` (speakers) and `src/sources/smapi.rs` (streaming services).

S1 (firmware 11.x) and S2 speakers expose **the same local services**, so one client drives both. Differences are noted where they matter.

## 1. Finding speakers

- **SSDP announcements** (`NOTIFY` with `NTS: ssdp:alive` or `ssdp:byebye`, `NT`/`USN` mentioning `ZonePlayer`, `SERVER` mentioning Sonos) are listened for on `239.255.255.250:1900` (the port is shared with other programs). An `alive` from a speaker we aren't talking to starts a search; `byebye` is ignored, since polling notices a speaker that has gone.
- **SSDP** `M-SEARCH` to `239.255.255.250:1900` (and the broadcast address, also each connection's own), sent out of every connection that is up (not just the default one), with `ST: urn:schemas-upnp-org:device:ZonePlayer:1` and `MX: 1`. Replies carry a `LOCATION` such as `http://<ip>:1400/xml/device_description.xml`.
- **Device description** (`/xml/device_description.xml`) gives `modelName`, `displayVersion` (e.g. `11.15`, `16.4`) and `softwareVersion` (the build, e.g. `57.19-41110`).
- **Telling S1 from S2** (`net::discovery::system_from`): display version major below 12, or build major 57 or lower, means S1. Anything newer is S2.
- **Topology**: `ZoneGroupTopology#GetZoneGroupState` returns XML of groups (`ZoneGroup Coordinator=…`) and members (`ZoneGroupMember UUID=… Location=… ZoneName=… Invisible=…`). Invisible members (bonded surrounds and subs) are hidden.
- **Household id**: `DeviceProperties#GetHouseholdID`. S1 and S2 speakers are always in different households.
- **Manual add**: the person can type an IP; the app reads that speaker's description and topology directly.

## 2. Control (UPnP/SOAP on port 1400)

Each call is an HTTP POST to `http://<ip>:1400<control path>` with `SOAPACTION: "<service urn>#<Action>"` (see `net::soap`).

| Service (control path) | Actions used |
| --- | --- |
| AVTransport (`/MediaRenderer/AVTransport/Control`) | `Play`, `Pause`, `Stop`, `Next`, `Previous`, `Seek` (`REL_TIME` and `TRACK_NR`), `SetAVTransportURI`, `AddURIToQueue`, `AddMultipleURIsToQueue` (up to 16 songs; addresses and metadata separated by a space; falls back to `AddURIToQueue`), `RemoveTrackFromQueue`, `RemoveTrackRangeFromQueue` (falls back to `RemoveTrackFromQueue`, last first), `RemoveAllTracksFromQueue`, `ReorderTracksInQueue`, `SaveQueue`, `SetPlayMode`, `GetTransportSettings`, `GetCrossfadeMode`, `SetCrossfadeMode`, `GetTransportInfo`, `GetPositionInfo`, `GetRunningAlarmProperties` (answers with the alarm's id while one rings; error 800 when none does, seen on real S1 and S2 speakers), `SnoozeAlarm` (`Duration` as `HH:MM:SS`), `GetMediaInfo`, `ConfigureSleepTimer`, `GetRemainingSleepTimerDuration`, `BecomeCoordinatorOfStandaloneGroup` |
| RenderingControl (`/MediaRenderer/RenderingControl/Control`) | `GetVolume`, `SetVolume` (`Channel` `Master`, or `LF` and `RF` for a stereo pair's balance: both 0 to 100, the louder side at 100; untried on real speakers), `GetMute`, `SetMute`, `SetBass`, `SetTreble`, `GetLoudness`, `SetLoudness`, `GetEQ`, `SetEQ` (`NightMode`, `DialogLevel`) |
| GroupRenderingControl (`/MediaRenderer/GroupRenderingControl/Control`) | `GetGroupVolume`, `SetGroupVolume` (after `SnapshotGroupVolume`), `GetGroupMute`, `SetGroupMute` |
| ContentDirectory (`/MediaServer/ContentDirectory/Control`) | `Browse` (`BrowseDirectChildren`), `CreateObject` (add favorite), `DestroyObject` (remove favorite or playlist) |
| ZoneGroupTopology (`/ZoneGroupTopology/Control`) | `GetZoneGroupState`, `CheckForUpdate`, `BeginSoftwareUpdate` |
| DeviceProperties (`/DeviceProperties/Control`) | `GetHouseholdID`, `GetZoneAttributes`, `SetZoneAttributes` (rename), `GetLEDState`, `SetLEDState` |
| AlarmClock (`/AlarmClock/Control`) | `ListAlarms`, `CreateAlarm`, `UpdateAlarm`, `DestroyAlarm`, `GetTimeNow` (its `CurrentTimeZone` is all zeros when the system has no time zone set, and then its alarms never ring; read when alarms load) |
| MusicServices (`/MusicServices/Control`) | `ListAvailableServices` (the services this system offers, with their numbers and API addresses; **differs between systems**: another list, and the same service can have another number, e.g. Spotify 9 or 12. It is the catalogue, not what is set up) |
| SystemProperties (`/SystemProperties/Control`) | `GetString` (the device id used for streaming sign-in) |

**Grouping**: a room joins a group by `SetAVTransportURI` to `x-rincon:<coordinator uuid>`, and leaves with `BecomeCoordinatorOfStandaloneGroup`. A group's id is its coordinator's uuid.

**Volume**: group volume changes move members proportionally on the speakers; the app mirrors that in its optimistic update (`backend::scale_volume`).

## 3. Browse ids (ContentDirectory)

| Id | Contents |
| --- | --- |
| `FV:2` | The system's Favorites |
| `SQ:` | Saved playlists (`SQ:<n>` one playlist) |
| `Q:0` | The queue |
| `A:ARTIST`, `A:ALBUMARTIST`, `A:ALBUM`, `A:TRACKS`, `A:GENRE`, `A:COMPOSER`, `A:PLAYLISTS` | Music library (append `:<term>` to search, `/<name>` to open) |
| `S:` | Shared folders |
| `R:0/0` | Saved radio stations |

The app adds ids of its own for other sources, all handled in `run_common`, never sent to speakers: `LOCAL:…` (this computer), `RADIO:…`, `POD:…`, `IA:…`, `SVC:<sid>/<id>` (streaming services), `ARTIST:<name>` (an artist everywhere), `ALL:…` (combined library lists), `FVSVC:<sid>` (favorites from one service) and `search:<source>:<term>`.

## 4. What the speakers can play (addresses)

| Address | Means |
| --- | --- |
| `x-rincon-queue:<uuid>#0` | The group's queue |
| `x-rincon:<uuid>` | Join that coordinator's group |
| `x-rincon-stream:<uuid>` | Another speaker's line-in |
| `x-sonos-htastream:<uuid>:spdif` | A home-theatre speaker's TV input |
| `x-rincon-buzzer:0` | The alarm chime |
| `x-rincon-mp3radio:<url>` | Plain internet radio (also used for `http` streams on S1) |
| `x-sonosapi-stream:<id>?sid=<n>&flags=…&sn=<account>` | A service's live station |
| `x-sonosapi-radio:<id>?sid=…` | A service's radio/programme |
| `x-sonosapi-hls:` / `x-sonosapi-hls-static:` | HLS streams from a service |
| `x-sonos-http:<id>.mp4?sid=…&sn=…` | A track from a service |
| `x-sonos-spotify:<id>?sid=9&…` | A Spotify track |
| `x-rincon-cpcontainer:<prefix><id>?sid=…` | A service's album or playlist as a whole (prefix `1004206c` album, `1006206c` playlist, `10052064` artist) |
| `http://<this computer>:52880/t/<code>` | A song served from this computer (`sources::local`). Answers only local-network addresses, with time-outs and size and connection limits |

Metadata goes with every address as DIDL-Lite (`net::didl`). Service items carry `<desc id="cdudn">SA_RINCON<sid*256+7>_X_#Svc<sid*256+7>-0-Token</desc>`, which also tells which service a favorite came from (`sources::from_service`).

**Account number (`sn=`)**: the system can hold several accounts per service; `sn` picks one. It isn't published anywhere on S2, so the app reads it from what's playing or from saved items, and otherwise tries 1–6 (`backend::play_from_service`).

**S1 and https**: S1 speakers can't play some `https` streams, so the app serves them through this computer (`relays` in `songs.json`).

## 5. Streaming services (SMAPI)

Each service has its own SOAP API address, listed by `ListAvailableServices`. Calls go to that address with a `credentials` header carrying the speaker-system's `deviceId` and `householdId`, plus a `loginToken` once signed in (`sources::smapi`).

| Step | Call |
| --- | --- |
| Start sign-in | `getAppLink` (services with `AppLink` auth) or `getDeviceLinkCode` → a `regUrl` web page and a `linkCode` |
| Finish sign-in | `getDeviceAuthToken` (polled every 5 s for up to 6 minutes; `NOT_LINKED_RETRY` means "not yet") → `authToken` + `privateKey` |
| Browse | `getMetadata` (`id=root` for the home, 100 at a time, up to 600) |
| Search | `search` with the service's categories (from its presentation map), e.g. `artist`, `album`, `track`, `playlist` |
| Renewed sign-in | A `TokenRefreshRequired` fault carries new `authToken`/`privateKey`; the app retries once and saves them |

Services seen refusing third-party sign-in (2026-11-11): Apple Music (`getAppLink` returns an empty, encrypted link), YouTube Music (HTTP 403, unregistered caller), SoundCloud (`Client.NOT_AUTHORIZED`). Don't work around these by pretending to be another app.

## 6. Software updates

- `ZoneGroupTopology#CheckForUpdate(UpdateType=All, CachedOnly=0, Version="")` returns `UpdateItem`, an escaped XML element with attributes such as `Version` (a build number), `UpdateURL` and `DownloadSize`. Empty means up to date.
- `ZoneGroupTopology#BeginSoftwareUpdate(UpdateURL, Flags=0, ExtraOptions="")` makes that speaker download and install; it restarts when done. The speaker offers no progress figure (`/status/info` is empty and `/support/review` only describes the speaker); Roomtone follows an update by reading each room's own `softwareVersion` from `/xml/device_description.xml` every 5 seconds until it reaches the offered build. The `ManifestURL` in the offer is a public XML file: `supported_models` (per software generation) and an `update_list` of `image` entries, each for a numeric model id (not the `modelNumber` the speaker reports), optionally with `fromver_min`/`fromver_max` and `submodel_*` ranges, naming the build and download address it takes that model to. The offer's `Version` is the system's newest build; older models can end on an earlier one (seen: offer `98.1-83231`, images for models 8, 9, 12, 13, 14, 17, 20 and 22 ending at `86.12-83150`, address path `cep20` where the offer's own is `cep25`). Sending `BeginSoftwareUpdate` the offer's own `UpdateURL` (`cep25`) to two Play:3 speakers made each restart for about 20 seconds and stay on `86.11-82170`; sending the matching image's address from the manifest (`cep20/prod/86.12-83150-…/^86.12-83150`) took both to `86.12-83150` in under two minutes (December 2026, real speakers, S2 system). Roomtone follows each room to the manifest's build for it (`backend::goal_from_manifest`, an estimate, since the speaker's numeric model id isn't readable). Builds are compared by the id after the dash: a Play:3 updated by the maker's app went 65.1-21040, 73.0-42060, then 86.11-82170 (display version 27.3, with a restart between each) while the update service kept offering "98.0-82170" (same id 82170, a differently numbered prefix) for the same release. A speaker whose `/support/review` shows a `QuarantineReason` (seen: `secreg`, a speaker not yet registered with the maker's service) may refuse updates.
- **Safety rule** (`backend::check_updates`, `install_update`): an offer is accepted only if its build generation matches the system (S1 ≤ 57, S2 ≥ 58). It is checked again just before installing. Never send S2 software to an S1 system.
- Not yet tried against real speakers. Whether one call per system is enough, or each speaker needs one, is an open question; the app calls every speaker in turn.

## 6a. Playlists (backup and restore)

- Reading: `ContentDirectory#Browse` of `SQ:` lists the saved playlists; browsing a playlist's id (`SQ:<n>`) lists its songs with their addresses and details.
- Creating (used by *Restore*, **not yet tried against real speakers**): `AVTransport#CreateSavedQueue(Title, EnqueuedURI, EnqueuedURIMetaData)` with the first song returns `AssignedObjectID` (`SQ:<n>`) and `NewUpdateID`; each further song is `AVTransport#AddURIToSavedQueue(ObjectID, UpdateID, EnqueuedURI, EnqueuedURIMetaData, AddAtIndex=4294967295)`, passing the previous call's `NewUpdateID`. This doesn't touch the queue that's playing.
- Favorites are created with `ContentDirectory#CreateObject` in `FV:2` (`speaker::add_favorite`); alarms with `AlarmClock#CreateAlarm`.

## 6c. Sound quality of what's playing

*(Stream details, experimental and off by default, adds one thing to this: for a plain `http(s)` stream the app reads the stream's own reply headers (`icy-br`, `icy-audio-info`, `icy-sr`, `Content-Type`) once, with `stream_probe`. See SPEC §9.)*

Read from the track's address and its DIDL-Lite `TrackMetaData` (from `GetPositionInfo`), with no extra calls (`quality::of`):

- `res@protocolInfo` third field is the MIME type: `audio/flac`, `audio/mpeg`, `audio/mp4`, `audio/ogg`, `audio/wav`… → format and whether it's lossless. **Seen on a real S1 system** for tracks from the music library (only the MIME type; no rate or depth).
- Standard UPnP `res` attributes `sampleFrequency` (Hz), `bitsPerSample`, `nrAudioChannels` and `bitrate` (bytes per second by the standard; values above 64000 are treated as bits per second: an estimate) are used if a speaker sends them.
- A `streamInfo` element, if present, is read as JSON or `key=value` pairs (`sampleRate`, `bitDepth`, `bitrate`, `codec`, `channels`); anything not understood is only listed in *Technical details*. **Not yet seen from a real speaker**: what S2 actually sends here is unconfirmed, which is why the details list and *Copy details* exist.
- Without any of these the format falls back to the song address (file extension, `x-rincon-mp3radio:` is MP3, `x-sonosapi-hls*` is AAC).

## 6b. Events (UPnP `SUBSCRIBE`)

Used by `net::events` when *Speaker updates* is on. Plain HTTP on port 1400:

| Step | Request |
| --- | --- |
| Subscribe | `SUBSCRIBE <path>` with `CALLBACK: <http://this-computer:port/>`, `NT: upnp:event`, `TIMEOUT: Second-1800` → `200` with `SID` and `TIMEOUT` |
| Renew | `SUBSCRIBE <path>` with `SID` and `TIMEOUT` (no callback) → `200` (anything else: subscribe again) |
| Cancel | `UNSUBSCRIBE <path>` with `SID` |
| Notice | The speaker sends `NOTIFY /` to the callback with `SID`, `NT: upnp:event`, `NTS: upnp:propchange`, `SEQ` and an XML property set; we answer `200` |

Paths: `/MediaRenderer/AVTransport/Event` (a group's coordinator), `/MediaRenderer/RenderingControl/Event` (each room), `/ZoneGroupTopology/Event` (one room per system). The body (`LastChange` XML) is deliberately not parsed: a notice only triggers the usual read of that group, so there is one way of reading state. Checked once against a real S1 speaker (Connect:Amp, firmware 11.16.1, 2026-11-13) with the ignored test `real_speaker_events`: all three subscriptions were accepted, each sent its first notice about 4–5 s after subscribing, the lease was 1800 s and renewing and cancelling worked. Not yet checked: S2 speakers, bonded pairs and groups, and what happens when a speaker restarts. The app counts a subscription as working only after the first notice.

## 6d. Status pages and device details (read-only)

- `GET /xml/device_description.xml` is used for the model, hardware version and software generation (the S2 check) and as the "does it answer?" test in *Can't find your speakers?*.
- `GET /status/ifconfig` lists the speaker's network interfaces with packet counts. Whichever of the cable (`eth0`) and the wireless interface (`ath0`, `ath1`, `ra0`, `wlan0`, `mlan0`, and `apcli0` on the Sonos One SL) has carried clearly more decides *Wired* or *Wireless*; with under about 100 packets, or both busy, nothing is claimed. **Seen on a real S1 Connect:Amp (wired) and on two real S2 Sonos One SL speakers on Wi-Fi (2026-11-17; their traffic is on `apcli0`, the cable interface `eth0` carries none).** **A real S2 Play:3 (2026-11-19) on Wi-Fi counted nothing on `eth0` or `ath0` (its traffic showed only on the internal bridge `br0`), so the counters could not tell; on the cable `eth0` carried it and read Wired.** The zone list (`GetZoneGroupState`) also gives each member a `WirelessMode` (`0` cable, `1` wireless) and, on Wi-Fi, a `ChannelFreq`: the same Play:3 reported `WirelessMode="1" ChannelFreq="5200"` on Wi-Fi and `WirelessMode="0"` on the cable, and five wired S1 Connect:Amps report `0`. `/status/zp` and `/status/proc/ath_rincon/status` exist but give no signal strength that can be relied on, so none is shown.

## 7. Things that are guesses

Mark guesses in code comments with "estimate", and list them here.

- Which models have line-in or TV inputs (`model::Room::has_line_in` / `has_tv`) is guessed from the model name.
- Address formats for service tracks (`smapi::to_item`) were checked against common services, not every one.
- Software update behaviour (section 6).
- Wired/wireless from packet counts (section 6d) is a heuristic: a speaker that just started, or one that's busy on both, is reported as unknown.

## Speaker layouts (bonding)

`DeviceProperties` (`/DeviceProperties/Control`) has `CreateStereoPair` and `SeparateStereoPair` (argument `ChannelMapSet`, such as `RINCON_L:LF,LF;RINCON_R:RF,RF`, asked of the left speaker), `AddHTSatellite` (argument `HTSatChanMapSet`, the whole set such as `RINCON_BAR:LF,RF;RINCON_SUB:SW;RINCON_C:LR;RINCON_D:RR`, asked of the soundbar) and `RemoveHTSatellite` (argument `SatRoomUUID`). Checked read-only on a real speaker on 2026-11-22: the actions and argument names are in its service description. **Not yet tried:** that they do what is expected (the argument forms are from public notes), what mismatched models do, and what happens to a measured Trueplay tuning. The current layout is read from `GetZoneGroupState`: `ChannelMapSet` on both members of a pair, `HTSatChanMapSet` and nested `Satellite` entries on a soundbar.
