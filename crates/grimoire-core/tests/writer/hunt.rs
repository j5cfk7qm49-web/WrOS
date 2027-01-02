//! Many rounds, each made from a number, and the shortest way to every kind
//! of fault they find.
//!
//! `WROS_PLAY_RUNS` says how many, `WROS_PLAY_FROM` leaves out so many of the
//! first ones, `WROS_PLAY_SEED` plays one alone, and with `WROS_PLAY_ALL=1` a
//! fault doesn't end it: each kind is counted and shown once. With
//! `WROS_PLAY_STRAY=1` it also looks for signs that nobody typed.

use super::model::Fault;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

pub struct Dice(pub u64);

impl Dice {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    pub fn often(&mut self, n: usize) -> bool {
        self.below(100) < n
    }
    pub fn one<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
}

/// What happened in a round, up to its fault if it has one.
#[derive(Default)]
pub struct Round {
    pub log: Vec<String>,
    /// How often each action was really done.
    pub did: BTreeMap<&'static str, u64>,
    pub fault: Option<Fault>,
}

impl Round {
    pub fn did(&mut self, what: &'static str, said: impl Into<String>) {
        *self.did.entry(what).or_default() += 1;
        self.log.push(said.into());
    }
}

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

thread_local! {
    static PLAYING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static LAST_PANIC: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Play it, and make a fault of a panic.
fn careful<A>(
    play: &(impl Fn(usize, &[A], &mut Round) + Sync),
    thread: usize,
    acts: &[A],
) -> Round {
    let mut round = Round::default();
    PLAYING.set(true);
    let done = catch_unwind(AssertUnwindSafe(|| play(thread, acts, &mut round)));
    PLAYING.set(false);
    if done.is_err() {
        let said = LAST_PANIC.with(|p| p.take());
        round.fault = Some(Fault {
            kind: format!("panic at {}", said.lines().next().unwrap_or_default()),
            detail: said,
        });
    }
    round
}

/// A script for each round is a list of actions with a number of their own, so
/// leaving one out leaves the others as they were.
pub fn hunt<A: Clone + Sync>(
    name: &str,
    runs: u64,
    threads: usize,
    script: impl Fn(u64) -> Vec<A> + Sync,
    play: impl Fn(usize, &[A], &mut Round) + Sync,
) {
    // Whatever goes wrong in here, the next failure has to be seen again.
    static HOOK: Mutex<()> = Mutex::new(());
    let guard = HOOK.lock().unwrap();
    let before = std::sync::Arc::new(std::panic::take_hook());
    let other = before.clone();
    std::panic::set_hook(Box::new(move |info| {
        if !PLAYING.get() {
            return other(info);
        }
        let at = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()));
        let what = info.payload();
        let what = (what.downcast_ref::<String>().cloned())
            .or_else(|| what.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        LAST_PANIC.with(|p| *p.borrow_mut() = format!("{}\n{what}", at.unwrap_or_default()));
    }));
    let done = catch_unwind(AssertUnwindSafe(|| {
        all_of(name, runs, threads, script, play)
    }));
    drop(std::panic::take_hook());
    std::panic::set_hook(std::sync::Arc::into_inner(before).unwrap());
    drop(guard);
    let (count, said) = done.unwrap_or_else(|payload| std::panic::resume_unwind(payload));
    println!("{said}");
    assert!(count == 0, "{said}");
}

/// How many rounds have a fault, and what to say about them.
fn all_of<A: Clone + Sync>(
    name: &str,
    runs: u64,
    threads: usize,
    script: impl Fn(u64) -> Vec<A> + Sync,
    play: impl Fn(usize, &[A], &mut Round) + Sync,
) -> (usize, String) {
    let one = number("WROS_PLAY_SEED");
    let from = one.unwrap_or(number("WROS_PLAY_FROM").unwrap_or(0));
    let runs = one.map_or(number("WROS_PLAY_RUNS").unwrap_or(runs), |n| {
        n.checked_add(1)
            .expect("the very last seed there is can't be played")
    });
    let all = number("WROS_PLAY_ALL") == Some(1);
    let threads = number("WROS_PLAY_THREADS").map_or(threads, |n| n as usize);
    assert!(threads > 0, "nobody would play");
    let next = AtomicU64::new(from);
    type Kinds = BTreeMap<String, Vec<u64>>;
    let found: Mutex<Kinds> = Mutex::default();
    let did: Mutex<BTreeMap<&'static str, u64>> = Mutex::default();
    let work = |thread: usize| {
        loop {
            let seed = next.fetch_add(1, Ordering::Relaxed);
            if seed >= runs || !all && !found.lock().unwrap().is_empty() {
                return;
            }
            let round = careful(&play, thread, &script(seed));
            for (what, n) in round.did {
                *did.lock().unwrap().entry(what).or_default() += n;
            }
            if let Some(fault) = round.fault {
                let mut found = found.lock().unwrap();
                found.entry(fault.kind).or_default().push(seed);
            }
        }
    };
    let work = &work;
    std::thread::scope(|s| {
        for thread in 0..threads {
            s.spawn(move || work(thread));
        }
    });
    let mut found = found.into_inner().unwrap();
    let did = did.into_inner().unwrap();
    println!("{name}: rounds {from}..{runs}");
    for (what, n) in &did {
        println!("  {n:>9} {what}");
    }
    let count: usize = found.values().map(Vec::len).sum();
    let mut said = format!("{name}: {count} of the rounds {from}..{runs} have a fault");
    let most = number("WROS_PLAY_SHOW").unwrap_or(30) as usize;
    let mut kinds: Vec<_> = found.iter_mut().collect();
    kinds.sort_by_key(|(_, seeds)| std::cmp::Reverse(seeds.len()));
    for (kind, seeds) in kinds.into_iter().take(if all { most } else { 1 }) {
        seeds.sort();
        // The shortest of a few.
        let mut best: Option<(u64, Vec<A>)> = None;
        for &seed in seeds.iter().take(4) {
            let acts = shorter(script(seed), |acts| {
                let round = careful(&play, 0, acts);
                round.fault.is_some_and(|f| f.kind == *kind)
            });
            if best.as_ref().is_none_or(|b| acts.len() < b.1.len()) {
                best = Some((seed, acts));
            }
        }
        let Some((seed, acts)) = best else { continue };
        let round = careful(&play, 0, &acts);
        let some: Vec<_> = seeds.iter().take(12).collect();
        said += &format!(
            "\n\n=== {kind}\n{} rounds, seeds {some:?}. The shortest, from seed {seed}:\n  {}\n{}",
            seeds.len(),
            round.log.join("\n  "),
            round.fault.map_or("not seen again".into(), |f| f.detail),
        );
    }
    (count, said)
}

fn shorter<A: Clone>(mut acts: Vec<A>, fails: impl Fn(&[A]) -> bool) -> Vec<A> {
    let mut chunk = acts.len().div_ceil(2);
    while chunk > 0 {
        let mut i = 0;
        let mut fewer = false;
        while i < acts.len() {
            let mut less = acts.clone();
            less.drain(i..(i + chunk).min(acts.len()));
            if fails(&less) {
                acts = less;
                fewer = true;
            } else {
                i += chunk;
            }
        }
        if !(chunk == 1 && fewer) {
            chunk /= 2;
        }
    }
    acts
}
