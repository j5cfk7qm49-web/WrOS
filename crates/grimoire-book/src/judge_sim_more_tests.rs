//! More of what writers do: long scenes, scenes cut in two and put together,
//! whole chapters that go while somebody writes in them, and words in other
//! scripts. The rounds themselves are the ones of `judge_sim.rs`.

use super::*;

/// What a writer does with more than one paragraph at a time.
#[derive(Debug, Clone, Copy)]
pub(super) enum Rich {
    TypesAPage,
    CutsAPassage,
    CarriesAPassage,
    CarriesAndChanges,
    SplitsAScene,
    JoinsTwoScenes,
    NumbersTheScenes,
    AddsAChapter,
    RenamesAChapter,
    DeletesAChapter,
    PutsAChapterBack,
    JoinsTwoChapters,
}

use Rich::*;

#[derive(Clone, Copy)]
pub(super) struct More {
    /// How often in 100 a writer does one of `kinds`.
    pub often: usize,
    pub kinds: &'static [Rich],
    /// Scenes of twelve paragraphs of twelve words, and not three of four.
    pub long: bool,
    /// Accents, emoji, Chinese and more, also in the names of files.
    pub scripts: bool,
}

/// In the order of their names, as the folder has them.
pub(super) fn by_name(scenes: &mut [Page]) {
    scenes.sort_by(|a, b| crate::working::in_order(&a.details.file, &b.details.file));
}

/// The same word in another script. Four in a row are in the same one, so
/// that whole paragraphs are.
fn dressed(plain: &str, n: usize) -> String {
    let chinese = |c: char| match c {
        '0'..='9' => "〇一二三四五六七八九"
            .chars()
            .nth(c as usize - '0' as usize)
            .unwrap(),
        'b' => '本',
        'x' => '行',
        'w' => '文',
        _ => '灯',
    };
    match n / 4 % 9 {
        0 => format!("é{plain}"),
        // The accent is a sign of its own.
        1 => format!("{plain}e\u{301}"),
        2 => format!("{plain}🏮"),
        // Three signs that show as one, and two.
        3 => format!("👩\u{200d}🚀{plain}"),
        4 => format!("👍🏽{plain}"),
        // Its small letters are longer than the big ones.
        5 => format!("İ{plain}ß"),
        6 => format!("ที่{plain}"),
        _ => plain.chars().map(chinese).collect(),
    }
}

impl More {
    pub(super) const NONE: More = More {
        often: 0,
        kinds: &[],
        long: false,
        scripts: false,
    };

    pub(super) fn word(&self, d: usize, n: usize) -> String {
        let plain = format!("w{d}n{n}");
        if self.scripts {
            dressed(&plain, n)
        } else {
            plain
        }
    }

    pub(super) fn first_book(&self) -> Working {
        let mut out = first_book();
        let mut n = 0;
        for page in out.folders.iter_mut().flat_map(|f| &mut f.scenes) {
            let mut words = read_words(page);
            if self.long {
                for (p, i) in (3..12).flat_map(|p| (0..4).map(move |i| (p, i))) {
                    words.resize(p + 1, Vec::new());
                    words[p].push(format!("b{n}x{i}x{p}"));
                }
                for (p, paragraph) in words.iter_mut().enumerate() {
                    paragraph.extend((4..12).map(|i| format!("b{n}x{i}x{p}")));
                }
                n += 100;
            }
            if self.scripts {
                for w in words.iter_mut().flatten() {
                    n += 1;
                    *w = dressed(w, n);
                }
            }
            write_words(page, &words);
        }
        out
    }
}

/// Two places in the project: a chapter and a scene in it.
type At = (usize, usize);

fn some_scene(w: &Working, dice: &mut Dice) -> Option<At> {
    let f = dice.below(w.folders.len());
    let scenes = &w.folders.get(f)?.scenes;
    (!scenes.is_empty()).then(|| (f, dice.below(scenes.len())))
}

fn is_free(w: &Working, place: &str) -> bool {
    w.folders.iter().all(|f| f.place != place)
}

impl Play {
    pub(super) fn change_richly(
        &mut self,
        d: usize,
        w: &mut Working,
        dice: &mut Dice,
    ) -> Option<String> {
        let kind = self.more.kinds[dice.below(self.more.kinds.len())];
        self.do_richly(kind, d, w, dice)?;
        Some(format!("{kind:?}"))
    }

    fn do_richly(&mut self, kind: Rich, d: usize, w: &mut Working, dice: &mut Dice) -> Option<()> {
        match kind {
            TypesAPage => {
                let (f, s) = some_scene(w, dice)?;
                let page = &mut w.folders[f].scenes[s];
                let mut words = read_words(page);
                let at = dice.below(words.len() + 1);
                for _ in 0..2 + dice.below(3) {
                    let one = (0..6 + dice.below(8)).map(|_| self.new_word(d)).collect();
                    words.insert(at, one);
                }
                write_words(page, &words);
            }
            CutsAPassage => {
                let at = some_scene(w, dice)?;
                cut(w, at, dice)?;
            }
            CarriesAPassage | CarriesAndChanges => {
                let (from, to) = (some_scene(w, dice)?, some_scene(w, dice)?);
                let mut passage = cut(w, from, dice)?;
                if matches!(kind, CarriesAndChanges) {
                    for one in passage.iter_mut().filter(|p| !p.is_empty()) {
                        let at = dice.below(one.len());
                        one[at] = self.new_word(d);
                    }
                }
                let page = &mut w.folders[to.0].scenes[to.1];
                let mut words = read_words(page);
                let at = dice.below(words.len() + 1);
                words.splice(at..at, passage);
                write_words(page, &words);
            }
            SplitsAScene => {
                let (f, s) = some_scene(w, dice)?;
                let scenes = &mut w.folders[f].scenes;
                let mut words = read_words(&scenes[s]);
                let rest = words.split_off(1 + dice.below(words.len().checked_sub(1)?));
                let stem = scenes[s].details.file.trim_end_matches(".md");
                let mut new = page(&format!("{stem}z{}.md", self.new_word(d)), "");
                if rest.is_empty() || new.details.file.len() > 200 {
                    return None;
                }
                write_words(&mut new, &rest);
                write_words(&mut scenes[s], &words);
                scenes.push(new);
                by_name(scenes);
            }
            JoinsTwoScenes => {
                let (f, s) = some_scene(w, dice)?;
                let scenes = &mut w.folders[f].scenes;
                if s + 1 == scenes.len() {
                    return None;
                }
                let next = scenes.remove(s + 1);
                let mut words = read_words(&scenes[s]);
                words.extend(read_words(&next));
                write_words(&mut scenes[s], &words);
            }
            NumbersTheScenes => {
                let (f, _) = some_scene(w, dice)?;
                for (n, page) in w.folders[f].scenes.iter_mut().enumerate() {
                    let name = page.details.file.split_once('-')?.1;
                    page.details.file = format!("{:02}-{name}", n + 1);
                }
            }
            AddsAChapter => {
                let place = format!("manuscript/{:02}-{}", dice.below(9), self.new_word(d));
                let mut scene = page("01-New.md", "");
                let words = (0..2).map(|_| (0..4).map(|_| self.new_word(d)).collect());
                write_words(&mut scene, &words.collect());
                w.folders.push(Folder {
                    place,
                    scenes: vec![scene],
                });
            }
            RenamesAChapter => {
                let (f, _) = some_scene(w, dice)?;
                w.folders[f].place =
                    format!("manuscript/{:02}-{}", dice.below(9), self.new_word(d));
            }
            DeletesAChapter => {
                // Something has to be left to write in.
                if w.folders.len() < 3 {
                    return None;
                }
                let one = w.folders.remove(dice.below(w.folders.len()));
                self.bin[d].push(one);
            }
            PutsAChapterBack => {
                let one = self.bin[d].pop()?;
                if !is_free(w, &one.place) {
                    return None;
                }
                for page in &one.scenes {
                    self.back.extend(read_words(page).into_iter().flatten());
                }
                w.folders.push(one);
            }
            JoinsTwoChapters => {
                if w.folders.len() < 3 {
                    return None;
                }
                let one = w.folders.remove(dice.below(w.folders.len()));
                let f = dice.below(w.folders.len());
                let to = &mut w.folders[f].scenes;
                for mut page in one.scenes {
                    if to.iter().any(|p| p.details.file == page.details.file) {
                        page.details.file = format!("{:02}-J{}.md", 9, self.new_word(d));
                    }
                    to.push(page);
                }
                by_name(to);
            }
        }
        w.folders
            .sort_by(|a, b| crate::working::in_order(&a.place, &b.place));
        Some(())
    }
}

/// Take some paragraphs in a row out of a scene.
fn cut(w: &mut Working, (f, s): At, dice: &mut Dice) -> Option<Words> {
    let page = &mut w.folders[f].scenes[s];
    let mut words = read_words(page);
    if words.is_empty() {
        return None;
    }
    let from = dice.below(words.len());
    let to = (from + 1 + dice.below(3)).min(words.len());
    let out: Words = words.drain(from..to).collect();
    write_words(page, &words);
    Some(out)
}

const MORE: Shape = Shape {
    power_cuts: 5,
    trims: 30,
    ..TWO
};

#[test]
fn long_scenes_lose_nothing() {
    let more = More {
        often: 50,
        kinds: &[TypesAPage, CutsAPassage, CarriesAPassage, CarriesAndChanges],
        long: true,
        ..More::NONE
    };
    many(
        Shape {
            steps: 40,
            more,
            ..MORE
        },
        40,
    );
}

#[test]
fn scenes_cut_in_two_and_put_together_lose_nothing() {
    many(cuts(), 100);
}

fn cuts() -> Shape {
    let more = More {
        often: 50,
        kinds: &[
            SplitsAScene,
            JoinsTwoScenes,
            NumbersTheScenes,
            CarriesAPassage,
            CarriesAndChanges,
        ],
        ..More::NONE
    };
    Shape { more, ..MORE }
}

#[test]
fn shared_words_survive_cuts() {
    for seed in [10714408, 38343799] {
        let k = cuts();
        let acts = script(k, seed);
        check_replay(seed, || play(k, &acts, seed));
    }
}

#[test]
fn chapters_that_go_while_somebody_writes_in_them_lose_nothing() {
    let more = More {
        often: 35,
        kinds: &[
            AddsAChapter,
            RenamesAChapter,
            DeletesAChapter,
            PutsAChapterBack,
            JoinsTwoChapters,
        ],
        ..More::NONE
    };
    many(Shape { more, ..MORE }, 100);
}

#[test]
fn words_in_every_script_lose_nothing() {
    many(scripts(), 100);
}

fn scripts() -> Shape {
    let more = More {
        often: 40,
        kinds: &[
            TypesAPage,
            CarriesAPassage,
            CarriesAndChanges,
            SplitsAScene,
            JoinsTwoScenes,
            RenamesAChapter,
            DeletesAChapter,
            PutsAChapterBack,
        ],
        scripts: true,
        ..More::NONE
    };
    Shape { more, ..MORE }
}

#[test]
fn shared_words_survive_scripts() {
    for seed in [16178518, 22790883, 28278750] {
        let k = scripts();
        let acts = script(k, seed);
        check_replay(seed, || play(k, &acts, seed));
    }
}
