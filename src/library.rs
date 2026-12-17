//! Playing from your own server.
//!
//! Jellyfin and Plex are the one case where Grimoire can legitimately *play*
//! rather than remote-control. These are your files on your hardware — no
//! terms of service to violate, no subscription to side-step. So unlike the
//! YouTube Music and Spotify sources, nothing else has to be running.
//!
//! Both servers differ only in how you ask them for a track list and a stream
//! URL, so that is all `Catalog` abstracts. Everything after — queue, decode,
//! transport, position — is shared.

use anyhow::{Context, Result, anyhow};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const AGENT_TIMEOUT: Duration = Duration::from_secs(10);
/// A whole track can be tens of megabytes over a slow link: ten seconds to
/// be answered, but minutes to arrive.
#[cfg(feature = "audio")]
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const CLIENT: &str = "Grimoire";
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Enough to play a track and say what it is.
#[derive(Debug, Clone)]
pub struct TrackRef {
    pub title: String,
    pub artist: String,
    pub duration: f64,
    /// Where to fetch it from — only read when there's audio to play it with.
    #[cfg_attr(not(feature = "audio"), allow(dead_code))]
    pub url: String,
}

/// Where a track list comes from. The only thing the two servers disagree on.
pub trait Catalog: Send {
    fn fetch(&self, limit: usize) -> Result<Vec<TrackRef>>;
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(AGENT_TIMEOUT))
        .build()
        .new_agent()
}

#[cfg(feature = "audio")]
fn download_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(AGENT_TIMEOUT))
        .timeout_recv_response(Some(AGENT_TIMEOUT))
        .timeout_global(Some(DOWNLOAD_TIMEOUT))
        .build()
        .new_agent()
}

const AUTO_ADVANCE_RETRY_AFTER: Duration = Duration::from_secs(30);
static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);

/// A unique temp file for each staged download, so a new fetch never overwrites
/// the file the active decoder is still reading.
fn staged_track_file() -> PathBuf {
    let seq = NEXT_STAGE.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "grimoire-now-playing-{}-{seq}.audio",
        std::process::id()
    ))
}

// ── Jellyfin ─────────────────────────────────────────────────────────

pub struct Jellyfin {
    pub server: String,
    pub token: String,
    pub user_id: String,
}

impl Jellyfin {
    /// Log in with the credentials you already use for the web UI, rather than
    /// making someone hunt through the dashboard for an API key.
    pub fn login(server: &str, user: &str, pass: &str) -> Result<(String, String)> {
        let server = server.trim_end_matches('/');
        let auth = format!(
            "MediaBrowser Client=\"{CLIENT}\", Device=\"{CLIENT}\", DeviceId=\"grimoire-tui\", Version=\"{VERSION}\""
        );
        let mut res = agent()
            .post(format!("{server}/Users/AuthenticateByName"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .send_json(serde_json::json!({ "Username": user, "Pw": pass }))
            .map_err(|e| anyhow!("Jellyfin rejected the login ({e})"))?;

        let v: serde_json::Value = res.body_mut().read_json()?;
        let token = v["AccessToken"]
            .as_str()
            .ok_or_else(|| anyhow!("no AccessToken in the reply"))?
            .to_string();
        let uid = v["User"]["Id"]
            .as_str()
            .ok_or_else(|| anyhow!("no user id in the reply"))?
            .to_string();
        Ok((token, uid))
    }
}

impl Catalog for Jellyfin {
    fn fetch(&self, limit: usize) -> Result<Vec<TrackRef>> {
        let server = self.server.trim_end_matches('/');
        let url = format!(
            "{server}/Items?userId={}&IncludeItemTypes=Audio&Recursive=true&SortBy=Random&Limit={limit}&Fields=RunTimeTicks",
            self.user_id
        );
        let mut res = agent()
            .get(&url)
            .header("X-Emby-Token", &self.token)
            .call()
            .context("asking Jellyfin for tracks")?;
        let v: serde_json::Value = res.body_mut().read_json()?;

        let items = v["Items"].as_array().cloned().unwrap_or_default();
        Ok(items
            .iter()
            .filter_map(|it| {
                let id = it["Id"].as_str()?;
                Some(TrackRef {
                    title: it["Name"].as_str().unwrap_or("untitled").to_string(),
                    artist: it["Artists"]
                        .as_array()
                        .and_then(|a| a.first())
                        .and_then(|a| a.as_str())
                        .or_else(|| it["AlbumArtist"].as_str())
                        .unwrap_or("")
                        .to_string(),
                    // Jellyfin counts in 100-nanosecond ticks.
                    duration: it["RunTimeTicks"].as_f64().unwrap_or(0.0) / 10_000_000.0,
                    url: format!(
                        "{server}/Audio/{id}/stream?static=true&api_key={}",
                        self.token
                    ),
                })
            })
            .collect())
    }
}

// ── Plex ─────────────────────────────────────────────────────────────

pub struct Plex {
    pub server: String,
    pub token: String,
}

impl Plex {
    /// Find the first music library on the server.
    fn music_section(&self) -> Result<String> {
        let server = self.server.trim_end_matches('/');
        let mut res = agent()
            .get(format!(
                "{server}/library/sections?X-Plex-Token={}",
                self.token
            ))
            .header("Accept", "application/json")
            .call()
            .context("asking Plex for its libraries")?;
        let v: serde_json::Value = res.body_mut().read_json()?;
        v["MediaContainer"]["Directory"]
            .as_array()
            .and_then(|d| {
                d.iter()
                    .find(|s| s["type"].as_str() == Some("artist"))
                    .and_then(|s| s["key"].as_str())
                    .map(str::to_string)
            })
            .ok_or_else(|| anyhow!("no music library found on this Plex server"))
    }
}

impl Catalog for Plex {
    fn fetch(&self, limit: usize) -> Result<Vec<TrackRef>> {
        let server = self.server.trim_end_matches('/');
        let section = self.music_section()?;
        // type=10 is a track.
        let url = format!(
            "{server}/library/sections/{section}/all?type=10&X-Plex-Token={}&X-Plex-Container-Start=0&X-Plex-Container-Size={limit}",
            self.token
        );
        let mut res = agent()
            .get(&url)
            .header("Accept", "application/json")
            .call()
            .context("asking Plex for tracks")?;
        let v: serde_json::Value = res.body_mut().read_json()?;

        let items = v["MediaContainer"]["Metadata"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        Ok(items
            .iter()
            .filter_map(|it| {
                let part = it["Media"].as_array()?.first()?["Part"]
                    .as_array()?
                    .first()?["key"]
                    .as_str()?;
                Some(TrackRef {
                    title: it["title"].as_str().unwrap_or("untitled").to_string(),
                    artist: it["grandparentTitle"]
                        .as_str()
                        .or_else(|| it["originalTitle"].as_str())
                        .unwrap_or("")
                        .to_string(),
                    duration: it["duration"].as_f64().unwrap_or(0.0) / 1000.0,
                    url: format!("{server}{part}?X-Plex-Token={}", self.token),
                })
            })
            .collect())
    }
}

// ── the player ───────────────────────────────────────────────────────

trait TrackLoader {
    fn fetch(
        &self,
        track: &TrackRef,
        read: &mut dyn FnMut(&mut dyn std::io::Read) -> Result<()>,
    ) -> Result<()>;
}

trait SinkBackend {
    fn load_and_play(&mut self, path: &Path) -> Result<()>;
    fn is_paused(&self) -> bool;
    fn play(&mut self);
    fn pause(&mut self);
    fn position(&self) -> f64;
    fn empty(&self) -> bool;
}

#[cfg(feature = "audio")]
struct HttpLoader;

#[cfg(feature = "audio")]
impl TrackLoader for HttpLoader {
    fn fetch(
        &self,
        track: &TrackRef,
        read: &mut dyn FnMut(&mut dyn std::io::Read) -> Result<()>,
    ) -> Result<()> {
        let mut res = download_agent()
            .get(&track.url)
            .call()
            .context("fetching the track")?;
        read(&mut res.body_mut().as_reader())
    }
}

#[cfg(not(feature = "audio"))]
struct NoAudioLoader;

#[cfg(not(feature = "audio"))]
impl TrackLoader for NoAudioLoader {
    fn fetch(
        &self,
        _track: &TrackRef,
        _read: &mut dyn FnMut(&mut dyn std::io::Read) -> Result<()>,
    ) -> Result<()> {
        Err(anyhow!(
            "this build has no audio support, so rebuild with the `audio` feature"
        ))
    }
}

#[cfg(feature = "audio")]
struct RodioSink {
    // Held only to keep the device open; dropping it silences everything.
    _device: rodio::MixerDeviceSink,
    sink: rodio::Player,
}

#[cfg(feature = "audio")]
impl RodioSink {
    fn open() -> Result<Self> {
        let device = rodio::DeviceSinkBuilder::open_default_sink()
            .map_err(|e| anyhow!("no audio output available ({e})"))?;
        let sink = rodio::Player::connect_new(device.mixer());
        Ok(Self {
            _device: device,
            sink,
        })
    }
}

#[cfg(feature = "audio")]
impl SinkBackend for RodioSink {
    fn load_and_play(&mut self, path: &Path) -> Result<()> {
        let file = std::io::BufReader::new(std::fs::File::open(path)?);
        let decoded = rodio::Decoder::new(file).context("decoding the track")?;
        self.sink.clear();
        self.sink.append(decoded);
        self.sink.play();
        Ok(())
    }

    fn is_paused(&self) -> bool {
        self.sink.is_paused()
    }

    fn play(&mut self) {
        self.sink.play();
    }

    fn pause(&mut self) {
        self.sink.pause();
    }

    fn position(&self) -> f64 {
        self.sink.get_pos().as_secs_f64()
    }

    fn empty(&self) -> bool {
        self.sink.empty()
    }
}

/// Owns the queue and, when built with the `audio` feature, the output device.
/// Named to avoid colliding with `rodio::Player`, which is rodio's sink.
pub struct Jukebox {
    catalog: Box<dyn Catalog>,
    loader: Box<dyn TrackLoader>,
    queue: Vec<TrackRef>,
    /// Navigation cursor: moves immediately on `step`/`play_at` so a failed
    /// track does not strand manual skipping.
    idx: usize,
    /// Index of the track actually loaded in the audio sink.
    playing: Option<usize>,
    started: bool,
    playing_file: Option<PathBuf>,
    auto_retry_at: Option<Instant>,
    sink: Option<Box<dyn SinkBackend>>,
}

impl Drop for Jukebox {
    fn drop(&mut self) {
        // The player lets go of the file first, or Windows keeps it.
        self.sink = None;
        if let Some(path) = self.playing_file.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Jukebox {
    pub fn new(catalog: Box<dyn Catalog>) -> Jukebox {
        #[cfg(feature = "audio")]
        let loader: Box<dyn TrackLoader> = Box::new(HttpLoader);
        #[cfg(not(feature = "audio"))]
        let loader: Box<dyn TrackLoader> = Box::new(NoAudioLoader);
        Jukebox {
            catalog,
            loader,
            queue: Vec::new(),
            idx: 0,
            playing: None,
            started: false,
            playing_file: None,
            auto_retry_at: None,
            sink: None,
        }
    }

    #[cfg(test)]
    fn with_test_io(
        catalog: Box<dyn Catalog>,
        loader: Box<dyn TrackLoader>,
        sink: Box<dyn SinkBackend>,
    ) -> Jukebox {
        Jukebox {
            catalog,
            loader,
            queue: Vec::new(),
            idx: 0,
            playing: None,
            started: false,
            playing_file: None,
            auto_retry_at: None,
            sink: Some(sink),
        }
    }

    pub fn queue_len(&self) -> usize {
        self.queue.len()
    }

    /// The playing track once playback has started, or the cursor before then.
    pub fn current(&self) -> Option<&TrackRef> {
        self.playing
            .and_then(|i| self.queue.get(i))
            .or_else(|| self.queue.get(self.idx))
    }

    /// The whole queue, for browsing, and where we are in it.
    pub fn tracks(&self) -> &[TrackRef] {
        &self.queue
    }

    pub fn index(&self) -> usize {
        self.playing.unwrap_or(self.idx)
    }

    /// Jump straight to a track in the queue.
    pub fn play_at(&mut self, i: usize) -> Result<()> {
        self.ensure_queue()?;
        if i >= self.queue.len() {
            return Ok(());
        }
        self.idx = i;
        self.load(i)
    }

    /// Load a queue if we don't have one. Cheap to call repeatedly.
    pub fn ensure_queue(&mut self) -> Result<()> {
        if self.queue.is_empty() {
            self.queue = self.catalog.fetch(300)?;
            self.idx = 0;
            self.playing = None;
        }
        Ok(())
    }

    fn ensure_sink(&mut self) -> Result<&mut dyn SinkBackend> {
        if self.sink.is_none() {
            #[cfg(feature = "audio")]
            {
                self.sink = Some(Box::new(RodioSink::open()?));
            }
            #[cfg(not(feature = "audio"))]
            {
                return Err(anyhow!(
                    "this build has no audio support, so rebuild with the `audio` feature"
                ));
            }
        }
        match self.sink.as_deref_mut() {
            Some(sink) => Ok(sink),
            None => Err(anyhow!("no audio output available")),
        }
    }

    /// Fetch to a fresh temp file, then decode and swap into the sink.
    /// Leaving the old file untouched until decode succeeds keeps the active
    /// track playing cleanly if the next track fails to download or decode.
    fn load(&mut self, i: usize) -> Result<()> {
        let Some(track) = self.queue.get(i).cloned() else {
            return Ok(());
        };
        let tmp = staged_track_file();
        let copy_res = self.loader.fetch(&track, &mut |reader| {
            let mut out = std::fs::File::create(&tmp)?;
            std::io::copy(reader, &mut out)?;
            Ok(())
        });
        if let Err(err) = copy_res {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }

        let play_res = self.ensure_sink().and_then(|sink| sink.load_and_play(&tmp));
        if let Err(err) = play_res {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }

        if let Some(old) = self.playing_file.replace(tmp) {
            let _ = std::fs::remove_file(old);
        }
        self.playing = Some(i);
        self.idx = i;
        self.started = true;
        self.auto_retry_at = None;
        Ok(())
    }

    pub fn toggle(&mut self) -> Result<()> {
        self.ensure_queue()?;
        if !self.started {
            let i = self.idx;
            return self.load(i);
        }
        let sink = self.ensure_sink()?;
        if sink.is_paused() {
            sink.play();
        } else {
            sink.pause();
        }
        Ok(())
    }

    pub fn step(&mut self, delta: isize) -> Result<()> {
        self.ensure_queue()?;
        if self.queue.is_empty() {
            return Ok(());
        }
        let n = self.queue.len() as isize;
        let next = ((self.idx as isize + delta) % n + n) % n;
        // Move the cursor first: a track that fails to fetch or decode should
        // not strand you on it. `playing` stays put until `load` succeeds.
        self.idx = next as usize;
        self.load(self.idx)
    }

    /// Position in seconds, whether it's playing, and whether the track ended.
    pub fn progress(&mut self) -> (f64, bool, bool) {
        match &self.sink {
            Some(s) => (s.position(), !s.is_paused(), s.empty()),
            None => (0.0, false, false),
        }
    }

    pub fn started(&self) -> bool {
        self.started
    }

    /// Roll onto the next track when the current one runs out, backing off
    /// after failures so an unreachable queue is not polled repeatedly.
    pub fn advance_if_finished(&mut self) {
        let (_, _, ended) = self.progress();
        if !self.started || !ended {
            return;
        }
        if self
            .auto_retry_at
            .is_some_and(|at| Instant::now() < at)
        {
            return;
        }
        match self.step(1) {
            Ok(()) => self.auto_retry_at = None,
            Err(_) => {
                self.auto_retry_at = Some(Instant::now() + AUTO_ADVANCE_RETRY_AFTER);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(Vec<TrackRef>);
    impl Catalog for Fake {
        fn fetch(&self, _l: usize) -> Result<Vec<TrackRef>> {
            Ok(self.0.clone())
        }
    }

    fn t(name: &str) -> TrackRef {
        TrackRef {
            title: name.into(),
            artist: "A".into(),
            duration: 100.0,
            url: String::new(),
        }
    }

    #[test]
    fn the_queue_loads_once_and_starts_at_the_top() {
        let mut p = Jukebox::new(Box::new(Fake(vec![t("one"), t("two"), t("three")])));
        assert_eq!(p.queue_len(), 0);
        p.ensure_queue().unwrap();
        assert_eq!(p.queue_len(), 3);
        assert_eq!(p.current().unwrap().title, "one");
    }

    #[test]
    fn stepping_wraps_in_both_directions() {
        let mut p = Jukebox::new(Box::new(Fake(vec![t("one"), t("two"), t("three")])));
        p.ensure_queue().unwrap();
        // load() fails without a real device or URL; index movement is what matters.
        let _ = p.step(-1);
        assert_eq!(
            p.idx, 2,
            "stepping back from the first track wraps to the last"
        );
        let _ = p.step(1);
        assert_eq!(p.idx, 0, "and forward from the last wraps to the first");
    }

    #[test]
    fn an_empty_library_does_not_panic() {
        let mut p = Jukebox::new(Box::new(Fake(vec![])));
        assert!(p.ensure_queue().is_ok());
        assert!(p.step(1).is_ok());
        assert!(p.current().is_none());
    }

    #[test]
    fn nrev_141_012_failed_skip_keeps_playing_track_and_backs_off_auto_advance() {
        use std::cell::RefCell;
        use std::collections::HashMap;
        use std::rc::Rc;

        struct ScriptedLoader {
            calls: Rc<RefCell<Vec<String>>>,
            responses: HashMap<String, Result<Vec<u8>, String>>,
        }
        impl TrackLoader for ScriptedLoader {
            fn fetch(
                &self,
                track: &TrackRef,
                read: &mut dyn FnMut(&mut dyn std::io::Read) -> Result<()>,
            ) -> Result<()> {
                self.calls.borrow_mut().push(track.title.clone());
                match self.responses.get(&track.url) {
                    Some(Ok(bytes)) => {
                        let mut cursor = std::io::Cursor::new(bytes.as_slice());
                        read(&mut cursor)
                    }
                    Some(Err(msg)) => Err(anyhow!("{msg}")),
                    None => Err(anyhow!("unexpected url")),
                }
            }
        }

        #[derive(Default)]
        struct SinkState {
            active_path: Option<PathBuf>,
            active_bytes: Vec<u8>,
            pos: f64,
            paused: bool,
            empty: bool,
            fail_decode_prefix: Vec<u8>,
        }
        struct FakeSink(Rc<RefCell<SinkState>>);
        impl SinkBackend for FakeSink {
            fn load_and_play(&mut self, path: &Path) -> Result<()> {
                let bytes = std::fs::read(path)?;
                let mut s = self.0.borrow_mut();
                if !s.fail_decode_prefix.is_empty() && bytes.starts_with(&s.fail_decode_prefix) {
                    return Err(anyhow!("decode failed"));
                }
                s.active_path = Some(path.to_path_buf());
                s.active_bytes = bytes;
                s.pos = 42.0;
                s.paused = false;
                s.empty = false;
                Ok(())
            }
            fn is_paused(&self) -> bool {
                self.0.borrow().paused
            }
            fn play(&mut self) {
                self.0.borrow_mut().paused = false;
            }
            fn pause(&mut self) {
                self.0.borrow_mut().paused = true;
            }
            fn position(&self) -> f64 {
                self.0.borrow().pos
            }
            fn empty(&self) -> bool {
                self.0.borrow().empty
            }
        }

        let calls = Rc::new(RefCell::new(Vec::new()));
        let mut responses = HashMap::new();
        responses.insert("u://a".to_string(), Ok(b"TRACK_A_BYTES".to_vec()));
        responses.insert("u://b".to_string(), Err("B unavailable".to_string()));
        responses.insert("u://c".to_string(), Ok(b"TRACK_C_BYTES".to_vec()));
        let tracks = vec![
            TrackRef {
                title: "A".into(),
                artist: "Artist".into(),
                duration: 100.0,
                url: "u://a".into(),
            },
            TrackRef {
                title: "B".into(),
                artist: "Artist".into(),
                duration: 100.0,
                url: "u://b".into(),
            },
            TrackRef {
                title: "C".into(),
                artist: "Artist".into(),
                duration: 100.0,
                url: "u://c".into(),
            },
        ];

        // 1. Fail B before download while A is playing.
        let sink_state = Rc::new(RefCell::new(SinkState::default()));
        let mut p = Jukebox::with_test_io(
            Box::new(Fake(tracks.clone())),
            Box::new(ScriptedLoader {
                calls: Rc::clone(&calls),
                responses,
            }),
            Box::new(FakeSink(Rc::clone(&sink_state))),
        );
        p.play_at(0).unwrap();
        let a_file = sink_state.borrow().active_path.clone().unwrap();
        assert_eq!(p.current().unwrap().title, "A");
        assert_eq!(p.index(), 0);
        assert_eq!(p.progress().0, 42.0);
        assert_eq!(std::fs::read(&a_file).unwrap(), b"TRACK_A_BYTES");

        assert!(p.step(1).is_err());
        assert_eq!(
            p.current().unwrap().title,
            "A",
            "title must stay paired with playing track A after B fails to download"
        );
        assert_eq!(p.index(), 0, "playing index must stay on A");
        assert_eq!(p.progress().0, 42.0);
        assert_eq!(std::fs::read(&a_file).unwrap(), b"TRACK_A_BYTES");

        // Manual Next from the moved cursor reaches C.
        p.step(1).unwrap();
        assert_eq!(p.current().unwrap().title, "C");
        assert_eq!(sink_state.borrow().active_bytes, b"TRACK_C_BYTES");

        // 2. Fail B during decode while A is playing: A's file must not be truncated.
        let calls2 = Rc::new(RefCell::new(Vec::new()));
        let mut responses2 = HashMap::new();
        responses2.insert("u://a".to_string(), Ok(b"TRACK_A_BYTES".to_vec()));
        responses2.insert("u://b".to_string(), Ok(b"CORRUPT_B_BYTES".to_vec()));
        responses2.insert("u://c".to_string(), Ok(b"TRACK_C_BYTES".to_vec()));
        let sink_state2 = Rc::new(RefCell::new(SinkState {
            fail_decode_prefix: b"CORRUPT_".to_vec(),
            ..Default::default()
        }));
        let mut p2 = Jukebox::with_test_io(
            Box::new(Fake(tracks.clone())),
            Box::new(ScriptedLoader {
                calls: Rc::clone(&calls2),
                responses: responses2,
            }),
            Box::new(FakeSink(Rc::clone(&sink_state2))),
        );
        p2.play_at(0).unwrap();
        let a_file2 = sink_state2.borrow().active_path.clone().unwrap();
        assert!(p2.play_at(1).is_err());
        assert_eq!(p2.current().unwrap().title, "A");
        assert_eq!(std::fs::read(&a_file2).unwrap(), b"TRACK_A_BYTES");
        assert_eq!(p2.progress().0, 42.0);
        p2.step(1).unwrap();
        assert_eq!(p2.current().unwrap().title, "C");

        // 3. Empty sink with all downloads failing must back off after one attempt.
        let calls3 = Rc::new(RefCell::new(Vec::new()));
        let mut responses3 = HashMap::new();
        responses3.insert("u://a".to_string(), Ok(b"TRACK_A_BYTES".to_vec()));
        responses3.insert("u://b".to_string(), Err("offline".to_string()));
        responses3.insert("u://c".to_string(), Err("offline".to_string()));
        let sink_state3 = Rc::new(RefCell::new(SinkState::default()));
        let mut p3 = Jukebox::with_test_io(
            Box::new(Fake(tracks)),
            Box::new(ScriptedLoader {
                calls: Rc::clone(&calls3),
                responses: responses3,
            }),
            Box::new(FakeSink(Rc::clone(&sink_state3))),
        );
        p3.play_at(0).unwrap();
        sink_state3.borrow_mut().empty = true;
        calls3.borrow_mut().clear();

        p3.advance_if_finished();
        p3.advance_if_finished();
        p3.advance_if_finished();
        assert_eq!(
            calls3.borrow().len(),
            1,
            "consecutive polls must not hammer failing downloads"
        );
    }
}
