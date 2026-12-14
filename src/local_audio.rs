//! Sound on this computer for the experimental *This computer* room (see
//! `roomtone_core::local_play` for what the room is and does).
//!
//! An address is fetched with the program's own web client, asking for a radio station's song
//! titles (ICY metadata) and stripping them from the audio; a background thread reads ahead so a
//! hiccup on the network doesn't reach the sound card; `rodio` (symphonia inside) decodes MP3,
//! AAC (ADTS and MP4), Ogg Vorbis, FLAC and WAV and plays it on the default output. One thread
//! owns the sound card and is told what to do through a channel. The card is only opened while
//! something plays, and let go again a moment after it stops.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use roomtone_core::local_play::{Output, Status};

/// How much is read ahead of the sound card: this many pieces of [`CHUNK`] bytes (about 2 MB;
/// 16 seconds of a 128 kbit/s station).
const AHEAD: usize = 128;
const CHUNK: usize = 16 * 1024;

/// A radio station's metadata block is at most 255 × 16 bytes.
const MAX_META: usize = 255 * 16;

/// What the audio thread is asked to do.
enum Msg {
    Play(Box<Prepared>, u8, Sender<Result<(), String>>),
    Pause,
    Resume,
    Stop,
    Volume(u8),
}

/// An address that has been fetched and recognised, ready for the sound card.
struct Prepared {
    source: rodio::Decoder<Ahead>,
    watch: Watch,
}

/// What the reading side learns while playing, shared with the audio thread.
#[derive(Clone, Default)]
struct Watch {
    title: Arc<Mutex<Option<String>>>,
    problem: Arc<Mutex<Option<String>>>,
}

/// The program's sound output. Cheap to hold; the audio thread starts with it.
pub struct Audio {
    tx: Mutex<Sender<Msg>>,
    status: Arc<Mutex<Status>>,
}

impl Audio {
    pub fn new() -> Audio {
        let (tx, rx) = channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let shared = status.clone();
        thread::Builder::new().name("local-audio".into()).spawn(move || audio_thread(rx, shared)).ok();
        Audio { tx: Mutex::new(tx), status }
    }

    fn send(&self, m: Msg) {
        let _ = self.tx.lock().unwrap_or_else(|e| e.into_inner()).send(m);
    }
}

impl Output for Audio {
    fn open(&self, url: &str, percent: u8) -> Result<(), String> {
        let prepared = prepare(url)?;
        let (reply, answer) = channel();
        self.send(Msg::Play(Box::new(prepared), percent, reply));
        answer.recv_timeout(Duration::from_secs(8)).map_err(|_| "the sound output didn't answer".to_string())?
    }
    fn pause(&self) {
        self.send(Msg::Pause);
    }
    fn resume(&self) {
        self.send(Msg::Resume);
    }
    fn stop(&self) {
        self.send(Msg::Stop);
    }
    fn set_volume(&self, percent: u8) {
        self.send(Msg::Volume(percent));
    }
    fn status(&self) -> Status {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// Give the program's core a way to make sound on this computer (the *This computer* room needs one).
pub fn install(b: &roomtone_core::backend::Backend, waker: &roomtone_core::backend::Waker) {
    b.set_local_output(waker, Arc::new(Audio::new()));
}

/// For pictures only (`--screenshot`): pretends to play, and makes no sound.
#[derive(Default)]
pub struct Silent(Mutex<Option<Instant>>);

impl Output for Silent {
    fn open(&self, _: &str, _: u8) -> Result<(), String> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        Ok(())
    }
    fn pause(&self) {}
    fn resume(&self) {}
    fn stop(&self) {}
    fn set_volume(&self, _: u8) {}
    fn status(&self) -> Status {
        let since = *self.0.lock().unwrap_or_else(|e| e.into_inner());
        Status { position: since.map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0), ..Default::default() }
    }
}

/// The player volume for a slider position: a gentle curve, so the lower half of the slider isn't
/// all nearly the same loudness.
pub fn gain(percent: u8) -> f32 {
    let p = (percent.min(100) as f32) / 100.0;
    p * p
}

fn audio_thread(rx: Receiver<Msg>, status: Arc<Mutex<Status>>) {
    struct Live {
        // Keeps the sound card open for as long as the player is.
        _sink: rodio::MixerDeviceSink,
        player: rodio::Player,
        watch: Watch,
    }
    let mut live: Option<Live> = None;
    let mut over_since: Option<Instant> = None;
    let set = |f: &dyn Fn(&mut Status)| f(&mut status.lock().unwrap_or_else(|e| e.into_inner()));
    loop {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(Msg::Play(prepared, percent, reply)) => {
                live = None;
                let opened = rodio::DeviceSinkBuilder::open_default_sink()
                    .map_err(|_| "no speaker or headphones answered on this computer. Check one is connected and not in use by another program.".to_string());
                match opened {
                    Ok(sink) => {
                        let player = rodio::Player::connect_new(sink.mixer());
                        player.set_volume(gain(percent));
                        let Prepared { source, watch } = *prepared;
                        player.append(source);
                        set(&|s| *s = Status::default());
                        over_since = None;
                        live = Some(Live { _sink: sink, player, watch });
                        let _ = reply.send(Ok(()));
                    }
                    Err(e) => {
                        let _ = reply.send(Err(e));
                    }
                }
            }
            Ok(Msg::Pause) => {
                if let Some(l) = &live {
                    l.player.pause();
                }
            }
            Ok(Msg::Resume) => {
                if let Some(l) = &live {
                    l.player.play();
                }
            }
            Ok(Msg::Stop) => {
                live = None;
                set(&|s| *s = Status::default());
            }
            Ok(Msg::Volume(p)) => {
                if let Some(l) = &live {
                    l.player.set_volume(gain(p));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let mut let_go = false;
        if let Some(l) = &live {
            let over = l.player.empty();
            let pos = l.player.get_pos().as_secs_f32();
            let title = l.watch.title.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let problem = if over { l.watch.problem.lock().unwrap_or_else(|e| e.into_inner()).clone() } else { None };
            set(&|s| {
                s.position = pos;
                s.ended = over && problem.is_none();
                s.failed = problem.clone();
                s.stream_title = title.clone();
            });
            if over {
                // Let the sound card go a moment after the end (the core has had time to look).
                let since = *over_since.get_or_insert_with(Instant::now);
                let_go = since.elapsed() > Duration::from_secs(3);
            }
        }
        if let_go {
            live = None;
            over_since = None;
        }
    }
}

// --- fetching ---------------------------------------------------------------------------------

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(8)).timeout_read(Duration::from_secs(12)).user_agent(concat!("Roomtone/", env!("CARGO_PKG_VERSION"))).build()
}

/// Fetch `url` and recognise what it is. Blocks (a few seconds at most); the error is in words.
fn prepare(url: &str) -> Result<Prepared, String> {
    let resp = agent().get(url).set("Icy-MetaData", "1").call().map_err(|e| explain(&e))?;
    let kind = resp.content_type().to_lowercase();
    if kind.starts_with("text/") || kind.contains("json") || kind.contains("xml") || kind.contains("mpegurl") {
        return Err(format!("that address gave a web page or playlist ({kind}), not sound"));
    }
    let metaint = resp.header("icy-metaint").and_then(|v| v.trim().parse::<usize>().ok()).filter(|n| *n > 0);
    let watch = Watch::default();
    let body = resp.into_reader();
    let reader: Box<dyn Read + Send> = match metaint {
        Some(n) => Box::new(IcyReader::new(body, n, watch.title.clone())),
        None => Box::new(body),
    };
    let ahead = Ahead::new(reader, watch.problem.clone());
    let mut builder = rodio::Decoder::builder().with_data(ahead).with_seekable(false);
    let ext = url.split(['?', '#']).next().unwrap_or("").rsplit('.').next().unwrap_or("").to_lowercase();
    if (1..=4).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        builder = builder.with_hint(&ext);
    }
    if !kind.is_empty() && kind != "application/octet-stream" {
        builder = builder.with_mime_type(&kind);
    }
    let source = builder.build().map_err(|e| match e {
        rodio::decoder::DecoderError::UnrecognizedFormat => {
            format!("this kind of sound ({}) can't be played here yet", if kind.is_empty() { "unknown format".to_string() } else { kind.clone() })
        }
        // A stream that ends in the middle of its first moments, or that is a variant of a format
        // the decoder doesn't know (some AAC streams), ends here.
        rodio::decoder::DecoderError::IoError(_) | rodio::decoder::DecoderError::NoStreams => {
            "the sound couldn't be read; it may be a kind of stream this computer can't play yet".to_string()
        }
        other => format!("the sound couldn't be read ({other})"),
    })?;
    Ok(Prepared { source, watch })
}

fn explain(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Status(404 | 410, _) => "that address isn't there any more".into(),
        ureq::Error::Status(401 | 403, _) => "the server wouldn't let this computer listen".into(),
        ureq::Error::Status(code, _) => format!("the server answered with an error ({code})"),
        ureq::Error::Transport(t) => {
            let why = t.to_string();
            if why.contains("timed out") || why.contains("Timeout") {
                "the server took too long to answer".into()
            } else if why.to_lowercase().contains("certificate") || why.to_lowercase().contains("tls") {
                format!("a secure connection couldn't be made ({why})")
            } else {
                format!("it couldn't be reached ({why})")
            }
        }
    }
}

// --- reading ----------------------------------------------------------------------------------

/// Takes a radio station's song titles out of its audio. After every `interval` bytes of sound the
/// station sends one length byte (in 16-byte units) and that many bytes of text, such as
/// `StreamTitle='Artist - Song';`.
struct IcyReader<R> {
    inner: R,
    interval: usize,
    left: usize,
    title: Arc<Mutex<Option<String>>>,
}

impl<R: Read> IcyReader<R> {
    fn new(inner: R, interval: usize, title: Arc<Mutex<Option<String>>>) -> Self {
        IcyReader { inner, interval, left: interval, title }
    }

    fn take_block(&mut self) -> io::Result<()> {
        let mut len = [0u8; 1];
        self.inner.read_exact(&mut len)?;
        let n = (len[0] as usize * 16).min(MAX_META);
        if n > 0 {
            let mut block = vec![0u8; n];
            self.inner.read_exact(&mut block)?;
            if let Some(t) = stream_title(&block) {
                *self.title.lock().unwrap_or_else(|e| e.into_inner()) = (!t.is_empty()).then_some(t);
            }
        }
        self.left = self.interval;
        Ok(())
    }
}

impl<R: Read> Read for IcyReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            self.take_block()?;
        }
        let want = buf.len().min(self.left);
        let got = self.inner.read(&mut buf[..want])?;
        self.left -= got;
        Ok(got)
    }
}

/// The song in a metadata block: what is between `StreamTitle='` and the `';` after it.
fn stream_title(block: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(block);
    let text = text.trim_end_matches('\0');
    let rest = text.split_once("StreamTitle='")?.1;
    let title = match rest.find("';") {
        Some(end) => &rest[..end],
        None => rest.trim_end_matches(';').trim_end_matches('\''),
    };
    Some(title.trim().to_string())
}

/// Reads the web response on a thread of its own and hands it on in pieces, so the sound card
/// never waits on the network directly. It can only go forward (a live station can't go back); the
/// decoder is told it isn't seekable, and only asks where it is.
struct Ahead {
    rx: Mutex<Receiver<Vec<u8>>>,
    piece: Vec<u8>,
    at: usize,
    pos: u64,
}

impl Ahead {
    fn new(mut source: Box<dyn Read + Send>, problem: Arc<Mutex<Option<String>>>) -> Ahead {
        let (tx, rx): (SyncSender<Vec<u8>>, _) = sync_channel(AHEAD);
        thread::Builder::new()
            .name("local-audio-fetch".into())
            .spawn(move || loop {
                let mut piece = vec![0u8; CHUNK];
                match source.read(&mut piece) {
                    Ok(0) => return,
                    Ok(n) => {
                        piece.truncate(n);
                        if tx.send(piece).is_err() {
                            return;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => {
                        let why = if e.kind() == io::ErrorKind::TimedOut || e.kind() == io::ErrorKind::WouldBlock {
                            "the connection stalled".to_string()
                        } else {
                            format!("the connection dropped ({e})")
                        };
                        *problem.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
                        return;
                    }
                }
            })
            .ok();
        Ahead { rx: Mutex::new(rx), piece: vec![], at: 0, pos: 0 }
    }
}

impl Read for Ahead {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.piece.len() {
            match self.rx.get_mut().unwrap_or_else(|e| e.into_inner()).recv() {
                Ok(p) => {
                    self.piece = p;
                    self.at = 0;
                }
                Err(_) => return Ok(0),
            }
        }
        let n = buf.len().min(self.piece.len() - self.at);
        buf[..n].copy_from_slice(&self.piece[self.at..self.at + n]);
        self.at += n;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Ahead {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        match to {
            SeekFrom::Current(0) => Ok(self.pos),
            _ => Err(io::Error::new(io::ErrorKind::Unsupported, "a live stream can't be skipped around in")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::net::TcpListener;

    /// A WAV file of `secs` seconds of silence, mono, 8 kHz, 16 bit.
    fn silent_wav(secs: u32) -> Vec<u8> {
        let rate = 8000u32;
        let data = (rate * secs * 2) as usize;
        let mut v = Vec::with_capacity(44 + data);
        v.extend(b"RIFF");
        v.extend((36 + data as u32).to_le_bytes());
        v.extend(b"WAVEfmt ");
        v.extend(16u32.to_le_bytes());
        v.extend(1u16.to_le_bytes());
        v.extend(1u16.to_le_bytes());
        v.extend(rate.to_le_bytes());
        v.extend((rate * 2).to_le_bytes());
        v.extend(2u16.to_le_bytes());
        v.extend(16u16.to_le_bytes());
        v.extend(b"data");
        v.extend((data as u32).to_le_bytes());
        v.extend(std::iter::repeat_n(0u8, data));
        v
    }

    /// Put an ICY metadata block after every `interval` bytes of `audio`.
    fn with_icy(audio: &[u8], interval: usize, titles: &[&str]) -> Vec<u8> {
        let mut out = vec![];
        for (i, chunk) in audio.chunks(interval).enumerate() {
            out.extend(chunk);
            if chunk.len() < interval {
                break;
            }
            match titles.get(i) {
                Some(t) => {
                    let mut block = format!("StreamTitle='{t}';").into_bytes();
                    let units = block.len().div_ceil(16);
                    block.resize(units * 16, 0);
                    out.push(units as u8);
                    out.extend(block);
                }
                None => out.push(0),
            }
        }
        out
    }

    /// Serve `body` once per connection, on a free local port; returns the address.
    fn serve(body: Vec<u8>, headers: &'static str, content_type: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { return };
                let body = body.clone();
                thread::spawn(move || {
                    use std::io::Write;
                    let mut req = [0u8; 2048];
                    let _ = s.read(&mut req);
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\n{headers}Connection: close\r\nContent-Length: {}\r\n\r\n", body.len());
                    let _ = s.write_all(head.as_bytes());
                    let _ = s.write_all(&body);
                });
            }
        });
        format!("http://127.0.0.1:{port}/live")
    }

    #[test]
    fn titles_are_read_out_of_the_metadata_block() {
        assert_eq!(stream_title(b"StreamTitle='Miles Davis - So What';StreamUrl='';\0\0\0"), Some("Miles Davis - So What".into()));
        assert_eq!(stream_title(b"StreamTitle='Don't Stop';StreamUrl='';"), Some("Don't Stop".into()));
        assert_eq!(stream_title(b"StreamTitle='';"), Some(String::new()));
        assert_eq!(stream_title(b"StreamTitle='No end"), Some("No end".into()));
        assert_eq!(stream_title(b"StreamUrl='x';"), None);
    }

    #[test]
    fn the_audio_comes_through_without_the_titles() {
        let audio: Vec<u8> = (0..5000u32).map(|n| (n % 251) as u8).collect();
        let framed = with_icy(&audio, 1000, &["First - Song", "Second - Song"]);
        assert!(framed.len() > audio.len());
        let title = Arc::new(Mutex::new(None));
        let mut r = IcyReader::new(Cursor::new(framed), 1000, title.clone());
        let mut got = vec![];
        r.read_to_end(&mut got).unwrap_or(0);
        // The last chunk is exactly one interval, so the stream ends where a block would start.
        assert_eq!(got, audio);
        assert_eq!(title.lock().unwrap().as_deref(), Some("Second - Song"));
    }

    #[test]
    fn a_plain_wav_over_http_is_recognised_and_has_no_seeking() {
        let url = serve(silent_wav(2), "", "audio/wav");
        let p = prepare(&url).expect("a WAV should be recognised");
        use rodio::Source;
        assert_eq!(p.source.channels().get(), 1);
        assert_eq!(p.source.sample_rate().get(), 8000);
    }

    #[test]
    fn a_station_with_titles_is_recognised_and_its_titles_are_caught() {
        let wav = silent_wav(2);
        let header = 44usize;
        // Titles go after the header's worth of audio, as a station would send them.
        let framed = with_icy(&wav, 4096, &["Nina Simone - Feeling Good", "Nina Simone - Feeling Good"]);
        assert!(framed.len() > wav.len() && header < 4096);
        let url = serve(framed, "icy-metaint: 4096\r\nicy-name: Test FM\r\n", "audio/wav");
        let mut p = prepare(&url).expect("recognised");
        // Pull the audio through: this reads the titles.
        let n = p.source.by_ref().take(9000).count();
        assert!(n >= 8000, "got {n} samples");
        assert_eq!(p.watch.title.lock().unwrap().as_deref(), Some("Nina Simone - Feeling Good"));
    }

    #[test]
    fn a_web_page_is_refused_in_words() {
        let url = serve(b"<html>nope</html>".to_vec(), "", "text/html");
        let err = prepare(&url).err().expect("refused");
        assert!(err.contains("not sound"), "{err}");
    }

    #[test]
    fn something_that_is_not_audio_is_refused_in_words() {
        let url = serve(vec![7u8; 5000], "", "application/octet-stream");
        let err = prepare(&url).err().expect("refused");
        assert!(err.contains("can't be played") || err.contains("couldn't be read"), "{err}");
    }

    #[test]
    fn a_dead_address_is_refused_in_words() {
        let err = prepare("http://127.0.0.1:1/none").err().expect("refused");
        assert!(err.contains("couldn't be reached"), "{err}");
    }

    /// Real files: `ROOMTONE_TEST_AUDIO=a.mp3:b.m4a cargo test real_files -- --ignored --nocapture`.
    /// Each is served from this computer, fetched, recognised and decoded (nothing is played), plain
    /// and with a radio station's titles mixed in.
    #[test]
    #[ignore]
    fn real_files_decode() {
        use rodio::Source;
        let list = std::env::var("ROOMTONE_TEST_AUDIO").unwrap_or_default();
        for path in list.split(':').filter(|p| !p.is_empty()) {
            let bytes = std::fs::read(path).unwrap();
            let kind = match path.rsplit('.').next().unwrap_or("") {
                "mp3" => "audio/mpeg",
                "aac" => "audio/aac",
                "m4a" | "mp4" => "audio/mp4",
                "flac" => "audio/flac",
                "ogg" | "oga" => "audio/ogg",
                _ => "audio/wav",
            };
            for icy in [false, true] {
                let (body, headers) =
                    if icy { (with_icy(&bytes, 8192, &["Some Artist - Some Song", "Some Artist - Some Song"]), "icy-metaint: 8192\r\n") } else { (bytes.clone(), "") };
                let url = serve(body, headers, kind);
                let mut p = prepare(&url).unwrap_or_else(|e| panic!("{path} (titles {icy}): {e}"));
                let (ch, rate) = (p.source.channels().get(), p.source.sample_rate().get());
                let n = p.source.by_ref().count();
                println!("{path} titles={icy}: {ch} ch, {rate} Hz, {n} samples, title {:?}", p.watch.title.lock().unwrap());
                assert!(n > 1000, "{path} decoded to almost nothing");
            }
        }
    }

    #[test]
    fn the_volume_curve_runs_from_silence_to_full() {
        assert_eq!(gain(0), 0.0);
        assert_eq!(gain(100), 1.0);
        assert_eq!(gain(200), 1.0);
        assert!(gain(50) < 0.5 && gain(50) > 0.2);
    }
}
