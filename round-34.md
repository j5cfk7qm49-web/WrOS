# WrOS, Neon round 34: the next two lock-test fixes

## 0. Tools and source

Same sandbox and rules as round 18. Fresh clone of `rc36/lockbuild` (now with your rounds 29 and
33):

```sh
git clone --branch rc36/lockbuild --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros34
cd wros34 && git log --oneline -1   # "Check the lock title glyph by glyph; test two screens on one GPU"
```

Change only `nixos/tests/wayland-lock.nix` and `nixos/tests/night-light-vm.nix`. Never change the
lock or Night light itself. Codex checks your work; Claude reviews it.

## 1. The rerun (your round 33 worked: two screens now boot, and the title passes)

Log excerpts by Claude:

1. **`wayland-lock-outputs`** fails in `assert_single_gamma_control` (`night-light-vm.nix`, which says
   "Both VMs have one output") with `overlapping gamma controls`. The trace is correct behaviour for
   two screens: one control per output.
   ```
   -> zwlr_gamma_control_manager_v1@3.get_gamma_control(zwlr_gamma_control_v1@6, wl_output@4)
   -> zwlr_gamma_control_manager_v1@3.get_gamma_control(zwlr_gamma_control_v1@7, wl_output@5)
   <- zwlr_gamma_control_v1@6.failed, ()
   <- zwlr_gamma_control_v1@7.failed, ()
   -> … get_gamma_control(zwlr_gamma_control_v1@8, wl_output@4)
   -> … get_gamma_control(zwlr_gamma_control_v1@9, wl_output@5)
   …
   ```
   Track the active control **per `wl_output`**: still fail on two overlapping controls for the
   **same** output, accept one per output. Parse the output from the request line (both the Rust
   backend's `@` form and libwayland's `#`/`new id` form, as the current regex handles).
2. **`wayland-lock`** now passes every title glyph check, then fails `check_look` with an **empty**
   `AssertionError` (generated script line 488). The only assertion there without a message is
   `assert "password" in ocr(frame, f"384x48+{field_x}+400", 6).lower()`: OCR didn't read the password
   field's label, the same fragility as the title. Fix it the way round 33 fixed the title: check the
   label's Unifont glyphs at their cells (find the label text and its position in
   `crates/wros-greeter/src/lib.rs` `render_lock` / `crates/wros-greeter/src/form.rs`, and where
   `field_x` comes from), keep OCR as a loose second check with a message that prints what it read,
   and give **every** assertion in `check_look` a message.

## What to return

`WrOS-Neon-result-r34.zip` offered as a download here: patches, `NEON_REPORT.md`. Also paste the report
in the chat.
