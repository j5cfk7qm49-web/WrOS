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
