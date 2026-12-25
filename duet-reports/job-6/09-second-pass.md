DUET REPORT 6 second pass (branches that moved after the first pass)

Heads checked at the end of the first pass: only claude/rc37-storage-design and claude/rc37-leftovers had moved. The rest still match the commits in the first-pass reports.

DUET REPORT 6 claude/rc37-storage-design 44ee4ba4ba5b4b5b94fdb07aa6ba997b07761422
Compiled: yes. fmt clean.
- clippy (both feature sets): FAILS, 2 errors from the code: crates/grimoire-core/src/typst_text.rs:873:12 (clippy::question_mark) and crates/grimoire-book/src/judge.rs:136:14 (needless_range_loop). The judge_sim.rs type_complexity error from 9f89ef5 is fixed on this head (`type Said`).
- cargo test --workspace: 3784 passed, 15 failed, 14 ignored. grimoire-tui --no-default-features: 1629 passed, 14 failed, 8 ignored.
- From the code: test_isolation set_data_dir_occurrences_are_all_reviewed still fails (crates/grimoire-book/src/convert_tests.rs:8 unreviewed).
- The rest are the baseline machine failures (pdf_review x3, prose_ui_tests x10, unlock_pty timing).
- Suggested fix for this head: branch duet/fix-rc37-storage-design-v2 (3 files). With it, both clippy runs are clean and test_isolation passes 8/8. (The older duet/fix-rc37-storage-design no longer applies cleanly here because of judge_sim.rs.)

DUET REPORT 6 claude/rc37-leftovers 27ba2c6c279a7677f8d8595a3e023c7b2418e997
Compiled: yes. fmt clean, clippy clean (both feature sets).
- cargo test --workspace: 3763 passed, 14 failed, 14 ignored. grimoire-tui --no-default-features: 1625 passed, 13 failed, 8 ignored.
- Nothing from the code; the failures are the baseline machine set.

Heads at the end of the second pass: no further moves.
