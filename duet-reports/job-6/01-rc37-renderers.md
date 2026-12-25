DUET REPORT 6 claude/rc37-renderers 14f9b04eb5e438d8d641313bd9c4d7cc57f467bb

Compiled: yes (whole workspace, all targets; default features and grimoire-tui --no-default-features).
- cargo fmt --all --check: clean
- clippy --workspace --all-targets -D warnings: clean
- clippy -p grimoire-tui --no-default-features -D warnings: clean
- cargo test --workspace --no-fail-fast: 3721 passed, 17 failed, 14 ignored
- cargo test -p grimoire-tui --no-default-features: 1620 passed, 16 failed, 8 ignored
- typst test: skipped, typst not installed

All failures look environmental:
1. standard_colours::tests x3 (tests/support/gamma.rs:38 and :52): wayland-scanner / wayland-server.h missing. After installing libwayland-bin + libwayland-dev, all 3 pass on this commit.
2. ui_tests::pdf_review x3: review_existing_edition_preserves_credits_untouched (src/ui_tests/pdf_review.rs:114), review_explicit_lookup_fills_blanks_and_f1_opens_pdf_help (:366), slow_open_library_resolution_cannot_overwrite_later_crossref_choice (:555). Panic: "WrOS could not verify that this PDF opens. Press K to confirm Keep file first." No pdfium library here (WROS_PDFIUM_LIB unset). src/ui_tests/pdf.rs skips when WROS_PDFIUM_LIB is unset; pdf_review.rs has no such gate, so it fails instead of skipping on machines without pdfium.
3. ui_tests::prose_ui_tests x10 (src/prose_ui_tests.rs:18): "provision the documented pinned Python runtime" — no build/prose-runtime, no TOOLS_PYTHON.
4. wros-boot --test unlock_pty::a_console_that_goes_away_ends_with_nothing_written (crates/wros-boot/tests/unlock_pty.rs:182, "wros-boot never exited"): failed once in the full parallel run; 8/8 pass when rerun alone. Timing-sensitive under load.

Machine: Ubuntu 24.04, 4 CPU, 15 GiB, no KVM; tests run as a non-root user (as root, permission-denied tests fail falsely). Installed: libasound2-dev libudev-dev libinput-dev libxkbcommon-dev libseat-dev libpam0g-dev libsystemd-dev libwayland-dev libwayland-bin wordnet-base. Baseline (claude/rc37-grimoire-0.10.1) comparison after the list.
