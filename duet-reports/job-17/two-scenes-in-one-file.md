# Two pieces of a chapter can want the same file

Found the same way as [the first one](both-loses-a-paragraph.md), on `claude/rc37-fix-open` at `46bca128` with the pinned `loro` 1.20.0. The version of `loro` plays no part in it. **It is the same fault as the first one of job 16.**

**What a writer would see.** Two laptops, and two questions answered with *both*. Afterwards the third chapter has two pieces, and both belong in a file with the same name, `99-Found-….md`. The project's folder gets only one of them. The next time the folder is taken in, the other piece counts as deleted, so it leaves the book too. Its words are only left in the book's history.

**How often.** The test below fails every time (5 of 5). The random play finds it with two devices, seeds 1593928 and 2552127, every time (fault `two scenes in one file`).

**Why.**

1. After the first *both*, a paragraph stands before the first scene of its chapter. `working()` in `crates/grimoire-book/src/working.rs` puts such words in a file named after the chapter's ID, `99-Found-<chapter>.md`.
2. With the next save that file is taken in as a real scene, and keeps its name.
3. The second *both* leaves words before the first scene again. They get the same name, and `Working::prose` keeps one file for each name.

`no_name_twice` in `judge.rs` looks only at real scenes, so it doesn't see this.

**The code is wrong, not the test.** Two ways to fix it: give the words before the first scene a scene of their own when an answer is written, or let `working()` pick a name that is free. I would do the first, because then such words never stand outside a scene. I didn't change the code.

**To see it.** Copy [two_scenes_in_one_file.rs](two_scenes_in_one_file.rs) to `crates/grimoire-book/tests/` and run

```sh
cargo test -p grimoire-book --locked --test two_scenes_in_one_file
```
