//! The page alone, played by a writer who does everything in random order.
//! It's the quick half of `src/ui_tests/player.rs`, which plays the whole desk.
#![cfg(test)]

#[path = "writer/alone.rs"]
mod alone;
mod writer;

use alone::Alone;
use writer::hunt::{Dice, Round, hunt};
use writer::page::{Act, Page, Scene, Words, any};

#[test]
fn r13_typed_bullet_is_literal() {
    use grimoire_core::clean::Block;
    use writer::model::{Para, Touch, agree};
    let want = vec![Para::plain("• ")];
    let mut page = vec![Para::plain("")];
    page[0].block = Block::Bullet;
    let before = vec![Para::plain("•")];
    assert!(agree(&want, &want, &[Touch::Typed], &before).is_ok());
    assert!(agree(&page, &want, &[Touch::Typed], &before).is_err());
}

fn play(acts: &[(Act, u64)], round: &mut Round) {
    let mut alone = Alone::new("");
    let mut scene = Scene::new("");
    let mut clip = Vec::new();
    let mut words = Words::default();
    for &(act, seed) in acts {
        let mut page = Page {
            hands: &mut alone,
            scene: &mut scene,
            clip: &mut clip,
            words: &mut words,
            round: &mut *round,
        };
        if let Err(fault) = page.act(act, &mut Dice(seed)) {
            round.fault = Some(fault);
            round
                .log
                .push(format!("    the text now: {:?}", alone.editor.text()));
            return;
        }
        // With `WROS_PLAY_TEXT=1` a round that's shown has the text after
        // each step, signs and all.
        if std::env::var_os("WROS_PLAY_TEXT").is_some() {
            let text = format!("    {:?}", alone.editor.text());
            round.log.push(text);
        }
    }
}

#[test]
fn a_page_keeps_every_word_whatever_a_writer_does() {
    hunt(
        "the page alone",
        300,
        4,
        |seed| {
            let mut dice = Dice(seed.wrapping_mul(7919).wrapping_add(1));
            (0..40).map(|_| (any(&mut dice), dice.next())).collect()
        },
        |_, acts, round| play(acts, round),
    );
}

#[test]
fn r14_literal_item_keeps_its_number() {
    use grimoire_core::clean::Block;
    use writer::model::{Para, Touch, agree};
    let mut want = vec![Para::plain("A"), Para::plain("C")];
    want[0].goes_on = true;
    want[1].block = Block::Number(1);
    let mut page = want.clone();
    for literal in ["1. C", "9. C", ". C", "01. C"] {
        page[1] = Para::plain(literal);
        let result = agree(&page, &want, &[Touch::No, Touch::Kept], &want);
        assert_eq!(result.is_ok(), literal == "1. C", "{literal}");
    }
}

#[test]
fn r15_changed_word_does_not_excuse_another_words_style() {
    use writer::model::{Touch, agree, read_afresh};
    let before = read_afresh("*a* **stable**");
    let mut want = before.clone();
    want[0].letters.insert(1, writer::model::Letter::new('b'));
    for text in ["*ab* **stable**", "ab stable"] {
        let result = agree(&read_afresh(text), &want, &[Touch::Kept], &before);
        assert_eq!(result.is_ok(), text.starts_with('*'));
    }
}

#[test]
fn r15_unrelated_panics_keep_their_message() {
    if std::env::var_os("WROS_HOOK_CHILD").is_some() {
        hunt(
            "diagnostics",
            1,
            1,
            |_| vec![()],
            |_, _, _| {
                assert!(
                    std::thread::spawn(|| panic!("other failure"))
                        .join()
                        .is_err()
                );
            },
        );
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "r15_unrelated_panics_keep_their_message",
            "--nocapture",
        ])
        .env("WROS_HOOK_CHILD", "1")
        .env("WROS_PLAY_SEED", "0")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("other failure"));
}
