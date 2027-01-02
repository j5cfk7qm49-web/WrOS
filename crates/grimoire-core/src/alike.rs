//! Are two files two versions of one scene? Sync apps call the version that
//! lost "Letter 2" or "Letter (1)", and so do people who wrote a second
//! letter. Only the words can tell them apart.

use crate::front;
use std::collections::HashMap;

/// How many letters in a row, blanks left out, make a place in a text that
/// hardly any other text has: three or four words. In three long novels by one
/// author, no two chapters had one place in a hundred in common, and a chapter
/// with every fifth word changed still had forty.
const RUN: usize = 16;
/// About how many places of the shorter text are looked up in the longer one.
const LOOKS: usize = 2000;

/// Two versions of one scene, going by the words: a third of the shorter one
/// is in the other, or a tenth when both say the same title. Nothing written
/// is no evidence, so an empty file is never a version of anything.
pub fn same_scene(a: &str, b: &str) -> bool {
    let ((front_a, a), (front_b, b)) = (front::split(a), front::split(b));
    let title = |f: Option<&str>| front::get(f?, "title").filter(|t| !t.trim().is_empty());
    let same_title = title(front_a).is_some_and(|t| title(front_b) == Some(t));
    shared(a, b) >= if same_title { 10 } else { 33 }
}

/// How much of the shorter text is in the longer one too, in percent. Headings
/// are left out: a template gives every scene the same ones. In a block of source
/// they are its words.
fn shared(a: &str, b: &str) -> usize {
    let letters = |t: &str| {
        let lines: Vec<&str> = t.lines().collect();
        let source = crate::clean::source_lines(&lines);
        let said = lines.iter().zip(source);
        let said = said.filter(|(l, source)| *source || crate::prose::atx_heading(l).is_none());
        let all = said
            .flat_map(|(l, _)| l.chars())
            .filter(|c| !c.is_whitespace());
        all.collect::<Vec<char>>()
    };
    let (a, b) = (letters(a), letters(b));
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short.len() < RUN {
        // Too short to say much: the same, or the other one just begun.
        return if !short.is_empty() && long.starts_with(&short) {
            100
        } else {
            0
        };
    }
    let count = |text: &[char], every| {
        let mut all = HashMap::<u64, usize>::new();
        for place in places(text, every) {
            *all.entry(place).or_default() += 1;
        }
        all
    };
    let percent = |from: &[char], to: &[char], every| {
        let (from, to) = (count(from, every), count(to, every));
        if every > 1 && from.len().min(to.len()) < LOOKS / 10 {
            return None;
        }
        let all: usize = from.values().sum();
        let both = from
            .iter()
            .map(|(place, n)| to.get(place).map_or(0, |m| *n.min(m)));
        (both.sum::<usize>() * 100).checked_div(all)
    };
    // A text that says one thing over and over can have hardly any of the
    // places that are picked. Then all of them are looked at.
    let every = (short.len() / LOOKS).max(1) as u64;
    let read = |from: &[char], to: &[char]| {
        percent(from, to, every)
            .or_else(|| percent(from, to, 1))
            .unwrap_or(0)
    };
    let seen = read(&short, &long);
    if short.len() == long.len() {
        seen.min(read(&long, &short))
    } else {
        seen
    }
}

/// The runs of letters in `text`, each as a number, and of a long text only
/// one in `every`: which ones depends on the letters alone, so two texts pick
/// the same.
fn places(text: &[char], every: u64) -> impl Iterator<Item = u64> + '_ {
    const BASE: u64 = 0x0100_0000_01b3;
    let leaves = BASE.wrapping_pow(RUN as u32);
    let mut sum = 0u64;
    let runs = text.iter().enumerate().filter_map(move |(i, &c)| {
        sum = sum.wrapping_mul(BASE).wrapping_add(u64::from(c) + 1);
        if i >= RUN {
            sum = sum.wrapping_sub((u64::from(text[i - RUN]) + 1).wrapping_mul(leaves));
        }
        (i + 1 >= RUN).then_some(sum)
    });
    runs.filter(move |sum| {
        let mixed = (sum ^ (sum >> 32)).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
        mixed.is_multiple_of(every)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dice::{Dice, many};

    #[test]
    fn headings_in_a_block_of_source_are_its_words() {
        let block = |words: &str| format!("```\n{words}\n```\n");
        assert!(!same_scene(
            &block("## Where"),
            &block("## What goes wrong")
        ));
        assert!(same_scene(&block("## Where"), &block("## Where")));
        // Outside of one a template's headings still say nothing.
        assert!(!same_scene(
            "```\na\n```\n## What goes wrong\nThe cellar.",
            "```\nb\n```\n## What goes wrong\nThe attic."
        ));
    }

    #[test]
    fn r7_a_match_needs_an_occurrence_for_each_repeated_run() {
        let repeated = "a".repeat(100);
        let distinct = "a".repeat(16) + &"b".repeat(85);
        for (a, b) in [(&repeated, &distinct), (&distinct, &repeated)] {
            assert!(!same_scene(a, b));
        }
        assert!(same_scene(
            &repeated,
            &(repeated.clone() + "Next came rain.")
        ));
    }

    /// Of a long text only some places are looked at. They must not all be the
    /// ones that say the same.
    #[test]
    fn a_long_text_that_repeats_itself_is_still_alike() {
        let text = |a: char, b: char| a.to_string().repeat(6000) + &b.to_string().repeat(2000);
        for one in 'b'..='j' {
            for other in ('b'..='j').filter(|c| *c != one) {
                assert!(
                    same_scene(&text('a', one), &text('a', other)),
                    "{one} {other}"
                );
                assert!(
                    !same_scene(&text(one, 'a'), &text(other, 'a')),
                    "{one} {other}"
                );
            }
        }
    }

    #[test]
    fn r6_equal_length_comparisons_are_symmetric() {
        let repeated = "a".repeat(100);
        let distinct = "a".repeat(16) + &"b".repeat(84);
        assert!(!same_scene(&repeated, &distinct));
        assert!(!same_scene(&distinct, &repeated));
        assert!(same_scene(&repeated, &repeated));
    }

    #[test]
    fn r5_indented_headings_do_not_match_two_unrelated_scenes() {
        for indent in ["", " ", "  ", "   "] {
            let template = format!(
                "{indent}## Where\n\n{indent}## Who wants what\n\n{indent}## What goes wrong\n\n"
            );
            assert!(!same_scene(
                &format!("{template}The cellar."),
                &format!("{template}The attic.")
            ));
        }
        assert!(same_scene(
            "#marked prose stays here.",
            "#marked prose stays here."
        ));
        assert!(same_scene(
            "    ## Code stays here.",
            "    ## Code stays here."
        ));
    }

    #[test]
    fn a_later_version_is_alike_and_a_second_letter_isnt() {
        let harbor = "The ferry left at dawn with nobody on it but the cook, and the gulls went along as far as the bar.";
        for (a, b, same) in [
            (harbor, harbor, true),
            // Written on, and cut back.
            (
                harbor,
                &format!("{harbor} Nobody came back that day, or the next.")[..],
                true,
            ),
            (
                harbor,
                "The ferry left at dawn with nobody on it but the cook.",
                true,
            ),
            // Begun, and gone on with somewhere else.
            ("The ferry left.", harbor, false),
            ("The ferry left", harbor, true),
            // Two letters: one hand, one greeting.
            (
                "Dear Mara,\n\nThe harbor froze last night.\n\nYours, Tom",
                "Dear Mara,\n\nI sold the piano and kept the stool.\n\nYours, Tom",
                false,
            ),
            // Two scenes begun from one template.
            (
                "## Where\n\n## Who wants what\n\n## What goes wrong\n\nThe cellar.",
                "## Where\n\n## Who wants what\n\n## What goes wrong\n\nThe attic.",
                false,
            ),
            // Nothing written says nothing.
            ("", harbor, false),
            ("\n\n", "\n", false),
            (
                "---\ntitle: One\n---\n\n",
                "---\ntitle: One\n---\n\n",
                false,
            ),
            // The same title helps a scene that was rewritten.
            (
                "---\ntitle: One\n---\n\nThe ferry left at dawn with nobody on it. Then he sat down and wrote to his sister about the price of coal and rope.",
                "---\ntitle: \"One\"\n---\n\nThe ferry left at dawn with nobody on it. Gulls. She counted the lamps along the quay until there were none left to count, and went in.",
                true,
            ),
            (
                "---\ntitle: One\n---\n\nThe ferry left at dawn with nobody on it. Then he sat down and wrote to his sister about the price of coal and rope.",
                "---\ntitle: Two\n---\n\nThe ferry left at dawn with nobody on it. Gulls. She counted the lamps along the quay until there were none left to count, and went in.",
                false,
            ),
            // No blanks between the words.
            (
                "船は夜明けに出た。乗っていたのは料理人ひとりだけだった。鴎は砂州までついて来て、そこで水の上に座って待っていた。",
                "船は夜明けに出た。乗っていたのは料理人ひとりだけだった。鴎は砂州までついて来て、そこで水の上に座って待っていた。誰も戻らなかった。",
                true,
            ),
        ] {
            assert_eq!(same_scene(a, b), same, "{a:?}\n{b:?}");
            assert_eq!(same_scene(b, a), same, "{b:?}\n{a:?}");
        }
    }

    /// Of a long text only some places are looked at. One that says the same
    /// thing over and over can have none of those.
    #[test]
    fn a_long_text_that_repeats_itself_is_alike() {
        for letter in ["a", "b", "c", "x", "\u{66f8}"] {
            for long in [6000, 10_000, 50_000] {
                let text = letter.repeat(long);
                assert!(same_scene(&text, &text), "{long} times {letter}");
                let later = format!("{text} And then it stopped.");
                assert!(same_scene(&text, &later), "{long} times {letter}");
                assert!(!same_scene(&text, &"-".repeat(long)));
            }
        }
        assert!(!same_scene("", ""));
    }

    /// Scenes of any length: a version with every tenth word changed is always
    /// known, and another scene in the same words never is.
    #[test]
    fn random_scenes_are_told_from_their_versions() {
        fn words(d: &mut Dice, n: usize) -> Vec<String> {
            let word = |d: &mut Dice| -> String {
                let n = 1 + d.below(9);
                (0..n).map(|_| (b'a' + d.below(26) as u8) as char).collect()
            };
            // An author's words: the same few hundred, again and again.
            let own: Vec<String> = (0..300).map(|_| word(d)).collect();
            (0..n).map(|_| d.pick(&own).clone()).collect()
        }
        many(300, |seed, d| {
            let long = *d.pick(&[40, 200, 1500, 9000]);
            let all = words(d, long * 2);
            let (one, other) = all.split_at(long);
            let mut later = one.to_vec();
            for _ in 0..long / 10 {
                let at = d.below(later.len());
                match d.below(3) {
                    0 => later[at] = "instead".into(),
                    1 => later.insert(at, "besides".into()),
                    _ => drop(later.remove(at)),
                }
            }
            let (one, other, later) = (one.join(" "), other.join(" "), later.join("\n"));
            let say = format!("{seed}: {long} words");
            let percent = shared(&one, &later);
            assert!(percent >= 33, "{say}, {percent} % of a version");
            let percent = shared(&one, &other);
            assert!(percent <= 5, "{say}, {percent} % of another scene");
        });
    }
}
