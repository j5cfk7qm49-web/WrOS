# "Both" can lose a paragraph that both versions have

Found while preparing job 17, on `claude/rc37-fix-open` at `46bca128` with the pinned `loro` 1.20.0. The version of `loro` plays no part in it.

**What a writer would see.** Three laptops. One moves a scene to another chapter, one carries that scene's last paragraph to a third chapter, one changes a word in the scene. After a few questions, one laptop is asked once more. The paragraph is in both versions on the screen, in different chapters. The writer picks *both*, and the paragraph is in no chapter afterwards. The other laptops take that without a question. The words are only left in the book's history.

**How often.** 23 of 40 tries of the short list below. It depends on the random IDs. In the long random play it came up once in the first 750 or so rounds with seeds the tests don't use.

**Why.** `Trial::both` in `crates/grimoire-book/src/judge.rs` looks at one text at a time. The common version of the two is put together from what both know, and here it has the paragraph in two chapters at once. So each chapter by itself says "the other one took it out, and I didn't touch it" (the arm `(Some(was), None) if was == *words => {}`, and `mine_took_it_out` further down), and it goes from both.

**The code is wrong, not the test.** A way to fix it: in `version(Pick::Both)`, after `tidy_both`, put back every paragraph that both sides have in the asked texts and that is in none of the draft, where mine has it. I didn't change the code.

**To see it.** Copy [both_keeps_what_both_had.rs](both_keeps_what_both_had.rs) to `crates/grimoire-book/tests/` and run

```sh
cargo test -p grimoire-book --locked --test both_keeps_what_both_had
```

In `judge_sim.rs` it is the shape with three devices and 90 steps, seed 2457099, fault `answered both had it`. The IDs are random there too, so one seed doesn't always end the same way: about half of the plays of this one show it. A run that found nothing can find something the next time, with the same seeds. The shortest list of steps:

```text
1 moves a scene (2 1 0 0)
1 uploads 1
2 takes a word out (2 1 0)
2 uploads 2
0 carries a paragraph (2 1 2 1)
2 downloads 1
1 downloads 2
0 uploads 3
1 downloads 3
1 is asked about 2, answers Mine
1 is asked about 3, answers Theirs
2 downloads 3
2 is asked about 1, answers Theirs
2 is asked about 3, answers Both
1 uploads 4
2 downloads 4
2 is asked about 4, answers Both      <- the paragraph is gone
```
