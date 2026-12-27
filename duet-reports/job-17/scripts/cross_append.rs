
// ---- Two versions of the library reading each other's books (not for merging) ----

#[derive(serde::Serialize, serde::Deserialize)]
struct Kept {
    file: String,
    state: State,
    past: BTreeMap<String, i64>,
    /// What the next device's file means for this one: how it was judged, what it asks
    /// about, the common version, and each result.
    judged: String,
    ask: BTreeSet<String>,
    base: Option<State>,
    results: Vec<State>,
}

fn bare(mut s: State) -> State {
    for t in s.texts.values_mut() {
        t.held.clear();
    }
    s
}

fn past_of(b: &Book) -> BTreeMap<String, i64> {
    b.version().iter().map(|(p, n)| (p.to_string(), i64::from(*n))).collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn meet(mine: &[u8], theirs: &[u8]) -> (String, BTreeSet<String>, Option<State>, Vec<State>) {
    let mut book = Book::read(mine).unwrap();
    match book.judge(theirs) {
        Err(e) => (format!("no: {e}"), BTreeSet::new(), None, Vec::new()),
        Ok(Judged::Old) => ("old".into(), BTreeSet::new(), None, Vec::new()),
        Ok(Judged::Fits(t)) => {
            let base = t.base.clone().map(bare);
            book.accept(t).unwrap();
            ("fits".into(), BTreeSet::new(), base, vec![bare(book.state())])
        }
        Ok(Judged::Asks(t)) => {
            let mut results = Vec::new();
            for pick in [Pick::Mine, Pick::Theirs] {
                let mut book = Book::read(mine).unwrap();
                assert!(book.answer_with(&t, pick).unwrap());
                results.push(bare(book.state()));
            }
            ("asks".into(), t.ask.clone(), t.base.clone().map(bare), results)
        }
    }
}

const SHAPES: [Shape; 4] = [
    TWO,
    Shape { devices: 3, steps: 90, ..TWO },
    Shape { power_cuts: 15, trims: 60, ..TWO },
    Shape { forgets: 50, ..TWO },
];

fn side_by_side(n: u64, one: impl Fn(u64) + Sync) {
    let next = std::sync::atomic::AtomicU64::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= n {
                    return;
                }
                one(i);
            });
        }
    });
}

fn cross() -> (std::path::PathBuf, u64) {
    let n = std::env::var("WROS_CROSS_RUNS").unwrap().parse().unwrap();
    (std::env::var_os("WROS_CROSS").unwrap().into(), n)
}

#[test]
#[ignore]
fn cross_write() {
    let (dir, runs) = cross();
    std::fs::create_dir_all(&dir).unwrap();
    side_by_side(runs * 4, |i| {
        let k = SHAPES[(i % 4) as usize];
        // Seeds the usual rounds never play.
        let seed = (i / 4) * 7919 + 1_000_003;
        let mut p = Play::new(k.devices, k.power_cuts);
        for (act, seed) in script(k, seed) {
            let dice = &mut Dice(seed);
            match act {
                Act::Write(d) => p.write(d, dice),
                Act::Upload(d) => p.upload(d),
                Act::Download(d, from, old) => {
                    p.download(d, from, old);
                    p.take(d, dice);
                }
                Act::Look(d) => p.look(d, dice),
                Act::Answer(d) => {
                    p.answer(d, dice);
                    p.take(d, dice);
                }
                Act::Save(d) => p.save(d),
                Act::Trim(d) => p.trim(d),
                Act::Forget(d) => p.forget(d),
            }
        }
        let mut out = Vec::new();
        for stage in 0..3 {
            if stage == 1 {
                p.settle(&mut Dice(seed ^ 0x5555));
                if !p.faults.is_empty() {
                    println!("FAULT shape {} seed {seed}: {:?}", i % 4, p.faults);
                }
            }
            if stage == 2 {
                // Everybody has the same, and each writes one thing: often a quiet merge.
                for d in 0..k.devices {
                    p.write(d, &mut Dice(seed ^ (0x7777 + d as u64)));
                }
            }
            let files: Vec<Vec<u8>> = p.devices.iter().map(|d| d.book.bytes().unwrap()).collect();
            for (d, file) in files.iter().enumerate() {
                let book = &p.devices[d].book;
                let (judged, ask, base, results) = meet(file, &files[(d + 1) % files.len()]);
                out.push(Kept {
                    file: hex(file),
                    state: bare(book.state()),
                    past: past_of(book),
                    judged,
                    ask,
                    base,
                    results,
                });
            }
        }
        if out.len() % k.devices != 0 {
            return;
        }
        let name = dir.join(format!("{i:05}.json"));
        std::fs::write(name, serde_json::to_vec(&(k.devices, out)).unwrap()).unwrap();
    });
}

#[test]
#[ignore]
fn cross_read() {
    let (dir, runs) = cross();
    let books = std::sync::atomic::AtomicU64::new(0);
    let kinds = std::sync::Mutex::new(BTreeMap::<String, u64>::new());
    side_by_side(runs * 4, |i| {
        let name = dir.join(format!("{i:05}.json"));
        let (devices, all): (usize, Vec<Kept>) =
            serde_json::from_slice(&std::fs::read(name).unwrap()).unwrap();
        for group in all.chunks(devices) {
            for (d, k) in group.iter().enumerate() {
                let file = unhex(&k.file);
                let mut book = Book::read(&file).unwrap();
                assert_eq!(bare(book.state()), k.state, "{i} {d}");
                assert_eq!(past_of(&book), k.past, "{i} {d}");
                // Saved again by this version, it says the same.
                let again = Book::read(&book.bytes().unwrap()).unwrap();
                assert_eq!(again.state(), book.state(), "{i} {d}");
                let next = unhex(&group[(d + 1) % devices].file);
                let (judged, ask, base, results) = meet(&file, &next);
                assert_eq!((&judged, &ask), (&k.judged, &k.ask), "{i} {d}");
                assert!(base == k.base, "another common version: {i} {d}");
                assert!(results == k.results, "another merge: {i} {d}");
                *kinds.lock().unwrap().entry(judged).or_default() += 1;
                // It can be written in.
                let mut w = book.working();
                if let Some(p) = w.folders.iter_mut().flat_map(|f| &mut f.scenes).next() {
                    p.typst.push_str(" \u{76d0} after");
                    book.take_in(&w, true).unwrap();
                    let again = Book::read(&book.bytes().unwrap()).unwrap();
                    assert_eq!(again.working().prose(), w.prose(), "{i} {d}");
                }
                books.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    });
    println!("{} books, {:?}", books.into_inner(), kinds.into_inner().unwrap());
}

/// IDs are random, so one list of steps can go well or not. Tried until it doesn't.
fn faulty(k: Shape, acts: &[(Act, u64)], seed: u64, want: &str, tries: usize) -> Option<Play> {
    (0..tries)
        .map(|_| play(k, acts, seed))
        .find(|p| p.faults.iter().any(|f| f.contains(want)))
}

fn say(p: &Play) {
    for d in &p.devices {
        for (id, t) in &d.book.state().texts {
            println!("   {id} gone={} {:?} {:?}", t.gone, t.typst, t.ids);
        }
        println!("   --");
    }
}

#[test]
#[ignore]
fn cross_shrink() {
    let at = |name: &str| -> u64 { std::env::var(name).unwrap().parse().unwrap() };
    let (k, seed) = (SHAPES[at("WROS_SHAPE") as usize], at("WROS_SEED"));
    let want = std::env::var("WROS_FAULT").unwrap().replace('.', " ");
    let mut acts = script(k, seed);
    let n = (0..200).filter(|_| faulty(k, &acts, seed, &want, 1).is_some()).count();
    println!("{n} of 200 plays of the whole list");
    if n == 0 {
        return;
    }
    let tries = 60;
    let mut chunk = acts.len() / 2;
    while chunk > 0 {
        let mut i = 0;
        while i < acts.len() {
            let mut less = acts.clone();
            less.drain(i..(i + chunk).min(acts.len()));
            if faulty(k, &less, seed, &want, tries).is_some() {
                acts = less;
            } else {
                i += chunk;
            }
        }
        chunk /= 2;
    }
    let n = (0..500).filter(|_| faulty(k, &acts, seed, &want, 1).is_some()).count();
    println!("{n} of 500 plays of the short list");
    let p = faulty(k, &acts, seed, &want, 5000).unwrap();
    println!("{:?}\n{}", p.faults, p.log.join("\n"));
    say(&p);
}
