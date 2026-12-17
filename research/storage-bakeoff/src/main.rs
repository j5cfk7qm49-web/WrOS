//! Throwaway storage comparison for the merged rc37/rc38 editor update.
//!
//! Two axes, measured separately:
//! - `text`: the truth-and-merge layer for a long manuscript (Loro, Yrs, Automerge, SQLite).
//! - `graph`: the query layer for linked notes (SQLite, LadybugDB, Grafeo).
//!
//! Each measurement runs in its own process so peak memory (VmHWM) belongs to that step alone.
//! Every result is one JSON line on stdout.

#[cfg(any(feature = "graph-sqlite", feature = "graph-lbug", feature = "graph-grafeo"))]
mod graph;
#[cfg(feature = "text")]
mod text;

use std::time::Instant;

pub type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// Small deterministic generator so every engine sees the same workload.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

const WORDS: &[&str] = &[
    "the", "light", "river", "she", "said", "and", "under", "quiet", "house", "window", "they",
    "walked", "toward", "morning", "letter", "never", "again", "because", "small", "voice",
    "remembered", "garden", "winter", "door", "opened", "slowly", "while", "rain", "kept",
    "falling", "across", "field", "old", "city", "bridge", "promise", "kitchen", "table",
];

pub fn word(rng: &mut Rng) -> &'static str {
    WORDS[rng.below(WORDS.len() as u64) as usize]
}

/// Peak resident memory of this process, in KiB.
pub fn peak_rss_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(0)
}

pub fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

/// p50 and p95 of samples in milliseconds.
pub fn pct(mut v: Vec<f64>) -> (f64, f64) {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |p: f64| v[((v.len() as f64 - 1.0) * p).round() as usize];
    (at(0.5), at(0.95))
}

pub fn emit(value: serde_json::Value) {
    let mut value = value;
    value["peak_rss_kib"] = peak_rss_kib().into();
    println!("{value}");
}

/// Total size of a file or a directory tree, in bytes.
pub fn disk_bytes(path: &std::path::Path) -> u64 {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => m.len(),
        Ok(m) if m.is_dir() => std::fs::read_dir(path)
            .map(|d| d.flatten().map(|e| disk_bytes(&e.path())).sum())
            .unwrap_or(0),
        _ => 0,
    }
}

/// Whether `needle` appears anywhere in the bytes of a file or a directory tree.
pub fn bytes_contain(path: &std::path::Path, needle: &[u8]) -> bool {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => std::fs::read(path)
            .map(|b| b.windows(needle.len()).any(|w| w == needle))
            .unwrap_or(false),
        Ok(m) if m.is_dir() => std::fs::read_dir(path)
            .map(|d| d.flatten().any(|e| bytes_contain(&e.path(), needle)))
            .unwrap_or(false),
        _ => false,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        #[cfg(feature = "text")]
        ["text", engine, phase, dir] => text::run(engine, phase, std::path::Path::new(dir)),
        #[cfg(any(feature = "graph-sqlite", feature = "graph-lbug", feature = "graph-grafeo"))]
        ["graph", engine, phase, dir] => graph::run(engine, phase, std::path::Path::new(dir)),
        _ => Err("usage: storage-bakeoff (text|graph) ENGINE PHASE DIR".into()),
    };
    if let Err(e) = result {
        eprintln!("storage-bakeoff: {e}");
        println!(
            "{}",
            serde_json::json!({"args": args, "error": e.to_string(), "peak_rss_kib": peak_rss_kib()})
        );
        std::process::exit(1);
    }
}
