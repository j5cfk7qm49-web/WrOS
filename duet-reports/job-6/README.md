# Job 6: RC37 draft build and test reports

Report only. Nothing on the `claude/rc37-*` branches was changed.

Each branch was checked with `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo test --workspace --locked --no-fail-fast`, and the same clippy and tests for `grimoire-tui` with `--no-default-features`.
The typst test was skipped: typst is not installed on this machine.

Machine: Ubuntu 24.04, 4 CPUs, 15 GiB, no `/dev/kvm`, no sound card, no pdfium library, no pinned Python runtime.
Tests run as a non-root user. Extra packages: libasound2-dev libudev-dev libinput-dev libxkbcommon-dev libseat-dev
libpam0g-dev libsystemd-dev libwayland-dev libwayland-bin wordnet-base.

| # | Branch | Commit | Compiles | fmt / clippy | Tests (passed / failed / ignored, workspace) | Failures from code |
|---|---|---|---|---|---|---|
| 1 | claude/rc37-renderers | 14f9b04 | yes | clean | 3721 / 17 / 14 | none found |
| 2 | claude/rc37-storage-design | 9f89ef5 | yes | clippy fails: 3 errors | 3784 / 15 / 14 | 3 clippy errors, 1 test (test_isolation); fix on duet/fix-rc37-storage-design |
| 3 | claude/rc37-desk | 1a4110c | yes | clippy fails: 4 errors | 3806 / 16 / 14 | 1 new clippy error (desk.rs:511), carried ones; intermittent convert test (race in convert::remember); fix on duet/fix-rc37-desk |
| 4 | claude/rc37-desk-views | bff045e | yes | clippy fails: 8 errors | 3837 / 15 / 14 | 4 new lints in layout/tabs.rs, layout/screens.rs, desk_views_ui_tests.rs |
| 5 | claude/rc37-boxes | 225cb8c | yes | clippy fails: 14 new errors | 3928 / 15 / 14 | sessions.rs expect misplaced, hint.rs expect() x3, 10 dead items in overlays/kit.rs and shelf.rs |
| 6 | claude/rc37-editor | 7cc61d8 | **no**: 5 errors | fmt fails (1 diff) | not run | 3 test calls missing `&Pictures`, missing `Color` import, private `inspector_wheel`, and two features both named `OutlineBeside` (needs a product choice); partial fix on duet/fix-rc37-editor |
| 7 | claude/rc37-history | 86280f0 | yes | fmt fails (1 diff); clippy: storage-design errors only | 3786 / 15 / 14 | nothing new besides formatting; fix on duet/fix-rc37-history |
| 8 | claude/rc37-leftovers | 01bb3a9 | yes | clean | 3763 / 14 / 14 | none found |
| base | claude/rc37-grimoire-0.10.1 | c6f05ae | yes | clean | 3755 / 14 / 14 | baseline: the same 14 machine failures as every branch (pdf_review x3, prose_ui_tests x10, unlock_pty timing) |

Second pass (branches that moved after the first pass): storage-design 9f89ef5 -> 44ee4ba and leftovers 01bb3a9 -> 27ba2c6. Results follow below as they finish.
| 2b | claude/rc37-storage-design | 44ee4ba | yes | clippy fails: 2 errors | 3784 / 15 / 14 | typst_text.rs:873, judge.rs:136, test_isolation; judge_sim.rs fixed; fix on duet/fix-rc37-storage-design-v2 |
| 8b | claude/rc37-leftovers | 27ba2c6 | yes | clean | 3763 / 14 / 14 | none found |

Pass finished. No branch had moved again at the end.
