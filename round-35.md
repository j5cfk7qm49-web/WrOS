# WrOS, Neon round 35: one last lock-test fix

Same sandbox and rules. Fresh clone of `rc36/lockbuild` (now with your round 34):

```sh
git clone --branch rc36/lockbuild --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros35
cd wros35 && git log --oneline -1   # "Check Night light per screen and the password label glyph by glyph"
```

Your round 34 worked: on both `wayland-lock` and `wayland-lock-outputs`, the two screens, Night light
per screen, the title and **all eight password-label glyph checks pass**. Both tests now fail only
on the loose OCR check of the small label:
`AssertionError: password label OCR mismatch: 'RT3 NIl'`.

The exact glyph check proves the label is drawn; OCR on an 80x16 crop of regular-weight Unifont
adds nothing. In `nixos/tests/wayland-lock.nix`, keep the glyph checks as they are and turn the
password-label OCR into a printed diagnostic (`print(f"password label OCR (informational): {pw_ocr!r}")`)
instead of an assertion. Leave the title's OCR check as it is (it passes). Change nothing else.

Return `WrOS-Neon-result-r35.zip` offered as a download here (the patch and a short
`NEON_REPORT.md`), and paste the report in the chat.
