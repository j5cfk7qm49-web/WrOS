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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::RecvTimeoutError;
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
const MAX_TRACK_BYTES: u64 = 512 * 1024 * 1024;
const FREE_SPACE_RESERVE: u64 = 512 * 1024 * 1024;
static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
struct DownloadLimits {
    max_bytes: u64,
    reserve_bytes: u64,
    #[cfg(test)]
    available_override: Option<u64>,
}

impl Default for DownloadLimits {
    fn default() -> Self {
        Self {
            max_bytes: MAX_TRACK_BYTES,
            reserve_bytes: FREE_SPACE_RESERVE,
            #[cfg(test)]
            available_override: None,
        }
    }
}

#[cfg(unix)]
pub(crate) fn available_bytes(dir: &Path) -> Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(dir.as_os_str().as_bytes())
        .map_err(|_| anyhow!("temp directory path contains a NUL byte"))?;
    let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `c_path` is a valid NUL-terminated path and `statvfs` initializes `info` on success.
    if unsafe { libc::statvfs(c_path.as_ptr(), info.as_mut_ptr()) } == -1 {
        return Err(anyhow!(
            "cannot check free space: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: `statvfs` returned 0, so `info` is initialized.
    let info = unsafe { info.assume_init() };
    let available = u128::from(info.f_bavail) * u128::from(info.f_frsize);
    Ok(u64::try_from(available).unwrap_or(u64::MAX))
}

#[cfg(not(unix))]
pub(crate) fn available_bytes(_dir: &Path) -> Result<u64> {
    Ok(MAX_TRACK_BYTES.saturating_add(FREE_SPACE_RESERVE))
}

fn download_budget(available: u64, limits: DownloadLimits) -> Result<u64> {
    if available <= limits.reserve_bytes {
        return Err(anyhow!(
            "not enough free space to cache this track while keeping the reserve"
        ));
    }
    Ok(available
        .saturating_sub(limits.reserve_bytes)
        .min(limits.max_bytes))
}

fn copy_with_budget(
    reader: &mut dyn std::io::Read,
    writer: &mut dyn std::io::Write,
    max_bytes: u64,
) -> Result<u64> {
    let mut buf = [0u8; 64 * 1024];
    let mut written: u64 = 0;
    loop {
        let remaining = max_bytes.saturating_sub(written);
        let to_read = buf
            .len()
            .min(usize::try_from(remaining.saturating_add(1)).unwrap_or(usize::MAX));
        let n = match reader.read(&mut buf[..to_read]) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        let next = written.saturating_add(n as u64);
        if next > max_bytes {
            return Err(anyhow!(
                "track exceeds the {max_bytes}-byte download budget"
            ));
        }
        writer.write_all(&buf[..n])?;
        written = next;
    }
    Ok(written)
}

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

trait TrackLoader: Send + Sync {
    fn fetch(
        &self,
        track: &TrackRef,
        read: &mut dyn FnMut(&mut dyn std::io::Read) -> Result<()>,
    ) -> Result<()>;
}

trait SinkBackend: Send {
    fn load(&mut self, path: &Path, paused: bool) -> Result<()>;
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
    fn load(&mut self, path: &Path, paused: bool) -> Result<()> {
        let file = std::io::BufReader::new(std::fs::File::open(path)?);
        let decoded = rodio::Decoder::new(file).context("decoding the track")?;
        self.sink.clear();
        self.sink.pause();
        self.sink.append(decoded);
        if !paused {
            self.sink.play();
        }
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

/// How long a key waits for its track. One that's quick starts, or says what's
/// wrong, there and then. The rest arrive while the keys go on working.
const QUICK: Duration = Duration::from_millis(250);

/// A downloaded track in a file of its own, deleted with this unless it's kept.
struct Staged(Option<PathBuf>);

impl Staged {
    fn path(&self) -> &Path {
        self.0.as_deref().unwrap_or(Path::new(""))
    }
    fn keep(mut self) -> Option<PathBuf> {
        self.0.take()
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// A track on its way here. Dropped, it stops at the next piece that arrives,
/// and nothing of it is left.
struct Download {
    index: usize,
    /// Paused while it was on its way: it waits for a key to start.
    paused: bool,
    result: std::sync::mpsc::Receiver<Result<Staged>>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Download {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

type Fetch = Box<dyn FnOnce() + Send>;

/// Two workers so that a skip need not wait for a slow server. While
/// both wait, only the last choice still matters.
struct Downloads {
    next: Arc<std::sync::Mutex<Option<Fetch>>>,
    wake: std::sync::mpsc::SyncSender<()>,
    #[cfg(test)]
    threads: Vec<std::thread::JoinHandle<()>>,
}
impl Downloads {
    fn new() -> Result<Self> {
        let next = Arc::new(std::sync::Mutex::new(None::<Fetch>));
        let (wake, wait) = std::sync::mpsc::sync_channel(1);
        let wait = Arc::new(std::sync::Mutex::new(wait));
        #[cfg(test)]
        let mut threads = Vec::new();
        for _ in 0..2 {
            let next = next.clone();
            let wait = wait.clone();
            let thread = std::thread::Builder::new()
                .name("track".into())
                .spawn(move || {
                    loop {
                        let received = wait.lock().unwrap_or_else(|e| e.into_inner()).recv();
                        if received.is_err() {
                            break;
                        }
                        let task = next.lock().unwrap_or_else(|e| e.into_inner()).take();
                        if let Some(fetch) = task {
                            fetch();
                        }
                    }
                })?;
            #[cfg(test)]
            threads.push(thread);
            #[cfg(not(test))]
            drop(thread);
        }
        Ok(Self {
            next,
            wake,
            #[cfg(test)]
            threads,
        })
    }
    fn submit(&self, task: Fetch) -> Result<()> {
        *self.next.lock().unwrap_or_else(|e| e.into_inner()) = Some(task);
        if let Err(std::sync::mpsc::TrySendError::Disconnected(_)) = self.wake.try_send(()) {
            return Err(anyhow!("The download workers stopped."));
        }
        Ok(())
    }
    #[cfg(test)]
    fn finish(self) {
        drop(self.wake);
        for thread in self.threads {
            thread.join().unwrap();
        }
    }
}
impl Download {
    fn start(
        workers: &Downloads,
        loader: Arc<dyn TrackLoader>,
        track: TrackRef,
        index: usize,
        budget: u64,
        paused: bool,
    ) -> Result<Download> {
        let (tx, result) = std::sync::mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancelled);
        workers.submit(Box::new(move || {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let mut staged = Staged(None);
            let fetched = loader.fetch(&track, &mut |reader| {
                let tmp = staged_track_file();
                let mut out = std::fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&tmp)?;
                staged = Staged(Some(tmp));
                copy_with_budget(&mut Until(reader, &stop), &mut out, budget)?;
                Ok(())
            });
            // Nobody waiting for it any more: the file goes with it.
            let _ = tx.send(fetched.map(|()| staged));
        }))?;
        Ok(Download {
            index,
            paused,
            result,
            cancelled,
        })
    }
}

/// Reads until it's told to stop.
struct Until<'a>(&'a mut dyn std::io::Read, &'a AtomicBool);

impl std::io::Read for Until<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.1.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("the track isn't wanted any more"));
        }
        self.0.read(buf)
    }
}

/// Owns the queue and, when built with the `audio` feature, the output device.
/// Named to avoid colliding with `rodio::Player`, which is rodio's sink.
pub struct Jukebox {
    catalog: Box<dyn Catalog>,
    loader: Arc<dyn TrackLoader>,
    workers: Option<Downloads>,
    download: Option<Download>,
    queue: Vec<TrackRef>,
    /// Navigation cursor: moves immediately on `step`/`play_at` so a failed
    /// track does not strand manual skipping.
    idx: usize,
    /// Index of the track actually loaded in the audio sink.
    playing: Option<usize>,
    started: bool,
    playing_file: Option<PathBuf>,
    auto_retry_at: Option<Instant>,
    limits: DownloadLimits,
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
        let loader: Arc<dyn TrackLoader> = Arc::new(HttpLoader);
        #[cfg(not(feature = "audio"))]
        let loader: Arc<dyn TrackLoader> = Arc::new(NoAudioLoader);
        Jukebox {
            catalog,
            loader,
            workers: None,
            download: None,
            queue: Vec::new(),
            idx: 0,
            playing: None,
            started: false,
            playing_file: None,
            auto_retry_at: None,
            limits: DownloadLimits::default(),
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
            loader: loader.into(),
            workers: None,
            download: None,
            queue: Vec::new(),
            idx: 0,
            playing: None,
            started: false,
            playing_file: None,
            auto_retry_at: None,
            limits: DownloadLimits::default(),
            sink: Some(sink),
        }
    }

    #[cfg(test)]
    pub(crate) fn failed_next_track(&mut self) {
        let (tx, result) = std::sync::mpsc::channel();
        tx.send(Err(anyhow!("track missing"))).unwrap();
        self.started = true;
        self.playing = Some(0);
        self.idx = 1;
        self.download = Some(Download {
            index: 1,
            paused: false,
            result,
            cancelled: Arc::default(),
        });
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
    ///
    /// A slow server isn't waited for: its track starts when it has come, and
    /// until then what's playing can be paused, or another one chosen.
    fn load(&mut self, i: usize) -> Result<()> {
        let paused = self.download.take().map_or_else(
            || {
                self.started
                    && self
                        .sink
                        .as_ref()
                        .is_some_and(|sink| !sink.empty() && sink.is_paused())
            },
            |next| next.paused,
        );
        let Some(track) = self.queue.get(i).cloned() else {
            return Ok(());
        };
        let folder = std::env::temp_dir();
        #[cfg(test)]
        let known = self.limits.available_override;
        #[cfg(not(test))]
        let known = None;
        let available = match known {
            Some(bytes) => bytes,
            None => available_bytes(&folder)?,
        };
        let budget = download_budget(available, self.limits)?;
        if self.workers.is_none() {
            self.workers = Some(Downloads::new()?);
        }
        let workers = self.workers.as_ref().context("No download workers")?;
        let download =
            Download::start(workers, Arc::clone(&self.loader), track, i, budget, paused)?;
        let quick = download.result.recv_timeout(QUICK);
        self.download = Some(download);
        self.arrived(quick)
    }

    /// Start the track that was on its way, if it has come.
    fn finish_download(&mut self) -> Result<()> {
        let Some(download) = &self.download else {
            return Ok(());
        };
        let came = download.result.recv_timeout(Duration::ZERO);
        self.arrived(came)
    }

    fn arrived(&mut self, came: Result<Result<Staged>, RecvTimeoutError>) -> Result<()> {
        if matches!(came, Err(RecvTimeoutError::Timeout)) {
            return Ok(());
        }
        let Some(download) = self.download.take() else {
            return Ok(());
        };
        let staged = came.map_err(|_| anyhow!("fetching the track stopped"))??;
        let sink = self.ensure_sink()?;
        sink.load(staged.path(), download.paused)?;
        if let Some(new) = staged.keep()
            && let Some(old) = self.playing_file.replace(new)
        {
            let _ = std::fs::remove_file(old);
        }
        self.playing = Some(download.index);
        self.idx = download.index;
        self.started = true;
        self.auto_retry_at = None;
        Ok(())
    }

    pub fn toggle(&mut self) -> Result<()> {
        self.ensure_queue()?;
        if !self.started || self.ensure_sink()?.empty() {
            // Nothing to hear yet but one on its way: the key takes that back.
            if self.download.take().is_some() {
                self.started = false;
                return Ok(());
            }
            let i = self.idx;
            return self.load(i);
        }
        let sink = self.ensure_sink()?;
        let pause = !sink.is_paused();
        if pause {
            sink.pause();
        } else {
            sink.play();
        }
        if let Some(next) = &mut self.download {
            next.paused = pause;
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
            Some(s) => (s.position(), !s.is_paused() && !s.empty(), s.empty()),
            None => (0.0, false, false),
        }
    }

    pub fn started(&self) -> bool {
        self.started
    }

    /// Roll onto the next track when the current one runs out, backing off
    /// after failures so an unreachable queue is not polled repeatedly.
    ///
    /// An error is about a track that was asked for and came too late to say
    /// so at the key.
    pub fn advance_if_finished(&mut self) -> Result<()> {
        if self.download.is_some() {
            let came = self.finish_download();
            if came.is_err() {
                self.auto_retry_at = Some(Instant::now() + AUTO_ADVANCE_RETRY_AFTER);
            }
            return came;
        }
        let (_, _, ended) = self.progress();
        if !self.started || !ended {
            return Ok(());
        }
        if self.auto_retry_at.is_some_and(|at| Instant::now() < at) {
            return Ok(());
        }
        match self.step(1) {
            Ok(()) => self.auto_retry_at = None,
            Err(_) => {
                self.auto_retry_at = Some(Instant::now() + AUTO_ADVANCE_RETRY_AFTER);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tests that stage downloads share the process's temp-file name prefix,
    /// so they take this lock to keep one test's files out of another's count.
    static STAGED_FILES: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn wait_for_track(p: &mut Jukebox) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(60);
        while p.download.is_some() {
            assert!(Instant::now() < deadline, "download did not finish");
            p.advance_if_finished()?;
            if p.download.is_some() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        Ok(())
    }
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
        let _staged = STAGED_FILES.lock().unwrap_or_else(|e| e.into_inner());
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex};

        struct ScriptedLoader {
            calls: Arc<Mutex<Vec<String>>>,
            responses: HashMap<String, Result<Vec<u8>, String>>,
        }
        impl TrackLoader for ScriptedLoader {
            fn fetch(
                &self,
                track: &TrackRef,
                read: &mut dyn FnMut(&mut dyn std::io::Read) -> Result<()>,
            ) -> Result<()> {
                self.calls.lock().unwrap().push(track.title.clone());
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
        struct FakeSink(Arc<Mutex<SinkState>>);
        impl SinkBackend for FakeSink {
            fn load(&mut self, path: &Path, _paused: bool) -> Result<()> {
                let bytes = std::fs::read(path)?;
                let mut s = self.0.lock().unwrap();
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
                self.0.lock().unwrap().paused
            }
            fn play(&mut self) {
                self.0.lock().unwrap().paused = false;
            }
            fn pause(&mut self) {
                self.0.lock().unwrap().paused = true;
            }
            fn position(&self) -> f64 {
                self.0.lock().unwrap().pos
            }
            fn empty(&self) -> bool {
                self.0.lock().unwrap().empty
            }
        }

        let calls = Arc::new(Mutex::new(Vec::new()));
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
        let sink_state = Arc::new(Mutex::new(SinkState::default()));
        let mut p = Jukebox::with_test_io(
            Box::new(Fake(tracks.clone())),
            Box::new(ScriptedLoader {
                calls: Arc::clone(&calls),
                responses,
            }),
            Box::new(FakeSink(Arc::clone(&sink_state))),
        );
        p.limits.available_override = Some(1024 * 1024 * 1024);
        p.play_at(0).and_then(|()| wait_for_track(&mut p)).unwrap();
        let a_file = sink_state.lock().unwrap().active_path.clone().unwrap();
        assert_eq!(p.current().unwrap().title, "A");
        assert_eq!(p.index(), 0);
        assert_eq!(p.progress().0, 42.0);
        assert_eq!(std::fs::read(&a_file).unwrap(), b"TRACK_A_BYTES");

        assert!(p.step(1).and_then(|()| wait_for_track(&mut p)).is_err());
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
        wait_for_track(&mut p).unwrap();
        assert_eq!(p.current().unwrap().title, "C");
        assert_eq!(sink_state.lock().unwrap().active_bytes, b"TRACK_C_BYTES");

        // 2. Fail B during decode while A is playing: A's file must not be truncated.
        let calls2 = Arc::new(Mutex::new(Vec::new()));
        let mut responses2 = HashMap::new();
        responses2.insert("u://a".to_string(), Ok(b"TRACK_A_BYTES".to_vec()));
        responses2.insert("u://b".to_string(), Ok(b"CORRUPT_B_BYTES".to_vec()));
        responses2.insert("u://c".to_string(), Ok(b"TRACK_C_BYTES".to_vec()));
        let sink_state2 = Arc::new(Mutex::new(SinkState {
            fail_decode_prefix: b"CORRUPT_".to_vec(),
            ..Default::default()
        }));
        let mut p2 = Jukebox::with_test_io(
            Box::new(Fake(tracks.clone())),
            Box::new(ScriptedLoader {
                calls: Arc::clone(&calls2),
                responses: responses2,
            }),
            Box::new(FakeSink(Arc::clone(&sink_state2))),
        );
        p2.limits.available_override = Some(1024 * 1024 * 1024);
        p2.play_at(0)
            .and_then(|()| wait_for_track(&mut p2))
            .unwrap();
        let a_file2 = sink_state2.lock().unwrap().active_path.clone().unwrap();
        assert!(
            p2.play_at(1)
                .and_then(|()| wait_for_track(&mut p2))
                .is_err()
        );
        assert_eq!(p2.current().unwrap().title, "A");
        assert_eq!(std::fs::read(&a_file2).unwrap(), b"TRACK_A_BYTES");
        assert_eq!(p2.progress().0, 42.0);
        p2.step(1).and_then(|()| wait_for_track(&mut p2)).unwrap();
        assert_eq!(p2.current().unwrap().title, "C");

        // 3. Empty sink with all downloads failing must back off after one attempt.
        let calls3 = Arc::new(Mutex::new(Vec::new()));
        let mut responses3 = HashMap::new();
        responses3.insert("u://a".to_string(), Ok(b"TRACK_A_BYTES".to_vec()));
        responses3.insert("u://b".to_string(), Err("offline".to_string()));
        responses3.insert("u://c".to_string(), Err("offline".to_string()));
        let sink_state3 = Arc::new(Mutex::new(SinkState::default()));
        let mut p3 = Jukebox::with_test_io(
            Box::new(Fake(tracks)),
            Box::new(ScriptedLoader {
                calls: Arc::clone(&calls3),
                responses: responses3,
            }),
            Box::new(FakeSink(Arc::clone(&sink_state3))),
        );
        p3.limits.available_override = Some(1024 * 1024 * 1024);
        p3.play_at(0)
            .and_then(|()| wait_for_track(&mut p3))
            .unwrap();
        sink_state3.lock().unwrap().empty = true;
        calls3.lock().unwrap().clear();

        p3.advance_if_finished().unwrap();
        if p3.download.is_some() {
            assert!(wait_for_track(&mut p3).is_err());
        }
        p3.advance_if_finished().unwrap();
        p3.advance_if_finished().unwrap();
        assert_eq!(
            calls3.lock().unwrap().len(),
            1,
            "consecutive polls must not hammer failing downloads"
        );
    }

    #[test]
    fn nrev_141_013_download_over_budget_fails_without_partial_file() {
        let _staged = STAGED_FILES.lock().unwrap_or_else(|e| e.into_inner());
        struct GeneratedReader {
            remaining: usize,
        }
        impl std::io::Read for GeneratedReader {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.remaining == 0 {
                    return Ok(0);
                }
                let n = buf.len().min(self.remaining);
                buf[..n].fill(b'x');
                self.remaining -= n;
                Ok(n)
            }
        }

        struct SizedLoader {
            len: usize,
        }
        impl TrackLoader for SizedLoader {
            fn fetch(
                &self,
                _track: &TrackRef,
                read: &mut dyn FnMut(&mut dyn std::io::Read) -> Result<()>,
            ) -> Result<()> {
                let mut r = GeneratedReader {
                    remaining: self.len,
                };
                read(&mut r)
            }
        }

        struct NoopSink;
        impl SinkBackend for NoopSink {
            fn load(&mut self, _path: &Path, _paused: bool) -> Result<()> {
                Ok(())
            }
            fn is_paused(&self) -> bool {
                false
            }
            fn play(&mut self) {}
            fn pause(&mut self) {}
            fn position(&self) -> f64 {
                0.0
            }
            fn empty(&self) -> bool {
                false
            }
        }

        // Small injected capacity: 1024 available, 768 reserve => 256 byte budget.
        let limits = DownloadLimits {
            max_bytes: 1024,
            reserve_bytes: 768,
            available_override: Some(1024),
        };
        let budget = download_budget(1024, limits).unwrap();
        assert_eq!(budget, 256);

        let before: std::collections::HashSet<_> = std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.starts_with(&format!("grimoire-now-playing-{}-", std::process::id()))
                })
            })
            .collect();

        // One byte over budget (257 bytes) must fail and leave no partial file.
        let mut p = Jukebox::with_test_io(
            Box::new(Fake(vec![t("Concert")])),
            Box::new(SizedLoader { len: 257 }),
            Box::new(NoopSink),
        );
        p.limits = limits;
        let err = p
            .play_at(0)
            .and_then(|()| wait_for_track(&mut p))
            .unwrap_err();
        assert!(
            err.to_string().contains("budget"),
            "unexpected error: {err}"
        );
        assert!(p.playing_file.is_none());

        let after: std::collections::HashSet<_> = std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.starts_with(&format!("grimoire-now-playing-{}-", std::process::id()))
                })
            })
            .collect();
        let leaked: Vec<_> = after.difference(&before).collect();
        assert!(
            leaked.is_empty(),
            "partial temp files must be removed on budget error: {leaked:?}"
        );

        // Exactly at budget (256 bytes) succeeds while keeping the reserve intact.
        let mut p_ok = Jukebox::with_test_io(
            Box::new(Fake(vec![t("Short")])),
            Box::new(SizedLoader { len: 256 }),
            Box::new(NoopSink),
        );
        p_ok.limits = limits;
        p_ok.play_at(0)
            .and_then(|()| wait_for_track(&mut p_ok))
            .unwrap();
        let staged = p_ok.playing_file.as_ref().unwrap();
        assert_eq!(std::fs::metadata(staged).unwrap().len(), 256);
    }

    #[test]
    fn cr264_failed_fetch_leaves_existing_staging_path_untouched() {
        let _staged = STAGED_FILES.lock().unwrap_or_else(|e| e.into_inner());
        struct FailingLoader;
        impl TrackLoader for FailingLoader {
            fn fetch(
                &self,
                _track: &TrackRef,
                _read: &mut dyn FnMut(&mut dyn std::io::Read) -> Result<()>,
            ) -> Result<()> {
                Err(anyhow!("offline before callback"))
            }
        }
        struct NoopSink;
        impl SinkBackend for NoopSink {
            fn load(&mut self, _path: &Path, _paused: bool) -> Result<()> {
                Ok(())
            }
            fn is_paused(&self) -> bool {
                false
            }
            fn play(&mut self) {}
            fn pause(&mut self) {}
            fn position(&self) -> f64 {
                0.0
            }
            fn empty(&self) -> bool {
                false
            }
        }
        let seq = NEXT_STAGE.load(Ordering::Relaxed);
        let existing = std::env::temp_dir().join(format!(
            "grimoire-now-playing-{}-{seq}.audio",
            std::process::id()
        ));
        std::fs::write(&existing, b"keep-me").unwrap();

        let tracks = vec![TrackRef {
            title: "A".into(),
            artist: "Artist".into(),
            duration: 100.0,
            url: "u://a".into(),
        }];
        let mut p = Jukebox::with_test_io(
            Box::new(Fake(tracks)),
            Box::new(FailingLoader),
            Box::new(NoopSink),
        );
        p.limits.available_override = Some(1024 * 1024 * 1024);
        let err = p.play_at(0).and_then(|()| wait_for_track(&mut p));
        assert!(err.is_err());
        let preserved = std::fs::read(&existing).ok();
        let _ = std::fs::remove_file(&existing);
        assert_eq!(preserved.as_deref(), Some(b"keep-me".as_slice()));
    }

    #[test]
    fn cr264_empty_sink_reports_stopped_and_toggle_reloads() {
        empty_sink(false)
    }
    #[test]
    fn desk_fix_cancel_pending() {
        empty_sink(true)
    }
    fn empty_sink(cancel: bool) {
        use std::sync::{Arc, Mutex};
        let _staged = STAGED_FILES.lock().unwrap_or_else(|e| e.into_inner());
        struct CountingLoader(Arc<Mutex<usize>>);
        impl TrackLoader for CountingLoader {
            fn fetch(
                &self,
                _track: &TrackRef,
                read: &mut dyn FnMut(&mut dyn std::io::Read) -> Result<()>,
            ) -> Result<()> {
                *self.0.lock().unwrap() += 1;
                let mut cursor = std::io::Cursor::new(b"TRACK_A_BYTES".as_slice());
                read(&mut cursor)
            }
        }
        struct ToggleSink(Arc<Mutex<(bool, bool)>>);
        impl SinkBackend for ToggleSink {
            fn load(&mut self, _path: &Path, paused: bool) -> Result<()> {
                let mut s = self.0.lock().unwrap();
                s.0 = paused;
                s.1 = false;
                Ok(())
            }
            fn is_paused(&self) -> bool {
                self.0.lock().unwrap().0
            }
            fn play(&mut self) {
                self.0.lock().unwrap().0 = false;
            }
            fn pause(&mut self) {
                self.0.lock().unwrap().0 = true;
            }
            fn position(&self) -> f64 {
                0.0
            }
            fn empty(&self) -> bool {
                self.0.lock().unwrap().1
            }
        }
        let tracks = vec![TrackRef {
            title: "A".into(),
            artist: "Artist".into(),
            duration: 100.0,
            url: "u://a".into(),
        }];
        let fetches = Arc::new(Mutex::new(0usize));
        let sink_state = Arc::new(Mutex::new((false, false)));
        let mut p = Jukebox::with_test_io(
            Box::new(Fake(tracks)),
            Box::new(CountingLoader(Arc::clone(&fetches))),
            Box::new(ToggleSink(Arc::clone(&sink_state))),
        );
        p.limits.available_override = Some(1024 * 1024 * 1024);
        p.play_at(0).and_then(|()| wait_for_track(&mut p)).unwrap();
        assert!(
            p.progress().1,
            "loaded non-empty sink should report playing"
        );

        sink_state.lock().unwrap().1 = true;
        assert!(
            !p.progress().1,
            "empty sink must report stopped, not playing"
        );
        assert!(p.progress().2);

        if cancel {
            let (_send, result) = std::sync::mpsc::channel();
            p.download = Some(Download {
                index: 0,
                paused: false,
                result,
                cancelled: Arc::new(AtomicBool::new(false)),
            });
            p.toggle().unwrap();
            p.advance_if_finished().unwrap();
            assert!(p.download.is_none() && !p.progress().1);
            return;
        }
        *fetches.lock().unwrap() = 0;
        p.toggle().unwrap();
        wait_for_track(&mut p).unwrap();
        assert_eq!(
            *fetches.lock().unwrap(),
            1,
            "toggle on an empty sink must reload the current track"
        );
        assert!(p.progress().1);
    }

    /// A server that takes its time: the keys work meanwhile, and what was
    /// paused doesn't start by itself when its track comes.
    #[test]
    fn r2_app_stalled_tracks_have_bounded_work() {
        struct Blocked(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);
        impl TrackLoader for Blocked {
            fn fetch(
                &self,
                _: &TrackRef,
                _: &mut dyn FnMut(&mut dyn std::io::Read) -> Result<()>,
            ) -> Result<()> {
                self.0.lock().unwrap().recv()?;
                Ok(())
            }
        }
        let (release, wait) = std::sync::mpsc::channel();
        let mut p = Jukebox::new(Box::new(Fake(vec![t("one"), t("two")])));
        p.loader = Arc::new(Blocked(std::sync::Mutex::new(wait)));
        p.limits.available_override = Some(1024 * 1024 * 1024);
        for _ in 0..10 {
            p.step(1).unwrap();
        }
        let retained = Arc::strong_count(&p.loader);
        drop(release);
        p.workers.take().unwrap().finish();
        assert!(retained <= 4, "{retained} copies of the loader");
    }
    #[test]
    fn a_slow_track_holds_up_neither_pause_nor_next() {
        changing_slow_tracks(true);
    }

    #[test]
    fn a_replacement_track_keeps_playback_paused() {
        changing_slow_tracks(false);
    }

    fn changing_slow_tracks(resume_and_pause: bool) {
        use std::sync::Mutex;
        use std::sync::mpsc::{Receiver, channel};
        let _staged = STAGED_FILES.lock().unwrap_or_else(|e| e.into_inner());

        /// Every track but the first waits for a word.
        struct Slow(Mutex<Receiver<()>>);
        impl TrackLoader for Slow {
            fn fetch(
                &self,
                track: &TrackRef,
                read: &mut dyn FnMut(&mut dyn std::io::Read) -> Result<()>,
            ) -> Result<()> {
                if track.title != "one" {
                    self.0.lock().unwrap().recv()?;
                }
                read(&mut track.title.as_bytes())
            }
        }
        #[derive(Default)]
        struct Heard {
            track: String,
            paused: bool,
            started: Vec<String>,
        }
        struct Speaker(Arc<Mutex<Heard>>);
        impl SinkBackend for Speaker {
            fn load(&mut self, path: &Path, paused: bool) -> Result<()> {
                let track = std::fs::read_to_string(path)?;
                let mut heard = self.0.lock().unwrap();
                if !paused {
                    heard.started.push(track.clone());
                }
                heard.track = track;
                heard.paused = paused;
                Ok(())
            }
            fn is_paused(&self) -> bool {
                self.0.lock().unwrap().paused
            }
            fn play(&mut self) {
                self.0.lock().unwrap().paused = false;
            }
            fn pause(&mut self) {
                self.0.lock().unwrap().paused = true;
            }
            fn position(&self) -> f64 {
                0.0
            }
            fn empty(&self) -> bool {
                false
            }
        }
        let heard = Arc::new(Mutex::new(Heard::default()));
        let now = || {
            let h = heard.lock().unwrap();
            (h.track.clone(), h.paused)
        };
        let (go, wait) = channel();
        let mut p = Jukebox::with_test_io(
            Box::new(Fake(vec![t("one"), t("two"), t("three")])),
            Box::new(Slow(Mutex::new(wait))),
            Box::new(Speaker(Arc::clone(&heard))),
        );
        p.limits.available_override = Some(1024 * 1024 * 1024);
        p.play_at(0).and_then(|()| wait_for_track(&mut p)).unwrap();
        assert_eq!(now(), ("one".into(), false));

        p.step(1).unwrap();
        p.toggle().unwrap();
        assert_eq!(now(), ("one".into(), true), "paused at once");
        assert_eq!(p.current().unwrap().title, "one");

        // Another one instead: the second never starts, even when it comes.
        p.step(1).unwrap();
        if resume_and_pause {
            p.toggle().unwrap();
            assert_eq!(now(), ("one".into(), false));
            p.toggle().unwrap();
        }
        go.send(()).unwrap();
        go.send(()).unwrap();
        wait_for_track(&mut p).unwrap();
        p.workers.take().unwrap().finish();
        assert_eq!(now(), ("three".into(), true), "it was paused");
        assert_eq!(p.index(), 2);
        assert_eq!(heard.lock().unwrap().started, ["one"]);
    }
}
