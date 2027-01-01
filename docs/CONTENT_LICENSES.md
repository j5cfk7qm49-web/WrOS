# Content licensing and attribution

This is an engineering rights inventory, **not a legal opinion or worldwide public-domain certification**. Machine-readable source of truth: [content-licenses.json](content-licenses.json). Software and dictionary notices are separate in [software-licenses.json](software-licenses.json) and `assets/dict/DICTIONARY-LICENSE`.

## Actually bundled creative/tutorial content

The 50 tutorial instructions, two short demo scenes, thirty M5 exercises and M6 original Spark bundle are under repository MIT terms to the extent rights subsist. M6 contains 1,047 accepted original plots and 84 exercises with AI-assisted drafting and agent authoring/editorial review; four additional held plot drafts remain in source, not the runtime count. Every accepted record pins edition/section/file/line/file SHA-256/text SHA-256 and adaptation/attribution. No independent human/legal or exclusive-copyright claim is made. No third-party creative exercise, historical book body or modern prompt list is bundled or counted. Existing Hunspell dictionaries have their retained SCOWL/Ispell notices; they are software/reference data, not a creative prompt license shortcut.

## Evaluated candidates (not bundled)

| Source / exact edition evaluated | Rights finding and decision |
|---|---|
| William Wallace Cook, *Plotto*, Ellis Publishing Co., **1928 original** | US public-domain candidate; exclude modern Tin House forewords/introductions/artwork. Before ingesting, pin the exact scan/transcription, checksum and territorial distribution decision. A modern reprint's free preview is not permission |
| Georges Polti, *The Thirty-Six Dramatic Situations*, **1916 English translation by Lucile Ray** | US public-domain candidate for that edition; do not assume all translations/annotations are PD worldwide. Pin the source/translation and exclude modern additions |
| Greever and Jones, *The Century Handbook of Writing*, PG **30294** | PG marks US public domain. The actual inspected title page is **1927**, copyright **1918**, not a guessed modern edition; retain authors/provenance and review the PG redistribution/trademark terms if using its branded file |
| Anonymous, *How to Write a Novel: A Practical Guide to the Art of Fiction*, Grant Richards, **London 1901**, PG **38887** | PG marks US public domain; inspected 1901 title page. Do not conflate the 2012 e-book release date with the book's publication date; translation/quoted additions still deserve review |
| Bailey, Simonian and Smith, *Vanguard: Exercises for the Creative Writing Classroom* (2020) | CC BY-SA 4.0 book-level notice. Audit per-chapter/third-party exceptions before adapting; retain creator/title/source/license/change notice and ShareAlike scope. Adapted material remains under a compatible ShareAlike license, separated from MIT code |
| Lein/Freeman/Lumen, *Introduction to Creative Writing* | CC BY 4.0 book-level notice, with separately credited material requiring review. Attribution, source/license link and modification indication required for covered adaptations |
| Stephen Fried, *Word into Idea: A Creative Writing Exercise*, CUNY CSI (2021) | CC BY 4.0 repository notice. Pin the actual exercise file and credit author/title/source/license/changes before redistribution |
| Established constraint methods | General ideas/methods may be independently implemented with original wording. Do not copy a modern Oulipo prompt list or assume a tradition is a blanket content license |

Verified source pages: <https://www.gutenberg.org/ebooks/30294>, <https://www.gutenberg.org/cache/epub/30294/pg30294-images.html>, <https://www.gutenberg.org/ebooks/38887>, <https://www.gutenberg.org/cache/epub/38887/pg38887-images.html>, <https://raider.pressbooks.pub/vanguard/>, <https://pressbooks.hcfl.edu/creativewriting/>, <https://academicworks.cuny.edu/si_oers/24/>.

## Ingestion gate

Every bundled item needs exact edition and file hash, source URL/section, creator, license or territorial PD basis, redistribution/adaptation permissions, attribution and retained notices, modifications and ShareAlike obligations. Unclear-rights/NC/ND/incompatible exceptions stay excluded unless separately cleared. Store third-party notices with the offline corpus, not only as a web link. Do not use cover images or a publisher's modern additions without their own rights.

A full OS also contains GPL and other independently licensed packages. The repository's MIT license is not a license for the entire WrOS image, its NixOS packages or its firmware. Preserve package copyright notices and satisfy corresponding-source obligations for distributed binaries. The manifests aid review but do not automatically certify a production distribution.

## Software inventory generation

`python3 tools/generate-wros-manifests.py` uses cached `cargo metadata --locked --offline`, retains Rust package notices in `os/licenses/RUST-THIRD-PARTY-NOTICES.txt`, hashes bundled original/dictionary files, and inventories the **staged guest** Debian packages. It marks which resolved crates belong to the Linux no-audio native build. These totals describe the recorded generated snapshot. The generator's selected graph is Linux without audio, and its OS inventory is Debian-only. It does not certify the NixOS release's `audio` graph or system closure. Regenerate and review the release graph and separately inventory NixOS packages, firmware and corresponding-source obligations before claiming release coverage. The clock widget's repository-root notices come from its packaged source revision. For `drm-fourcc` 2.2.0, WrOS retains the MIT text the maintainer later added for the existing license declaration. The manifest pins the package and notice revisions separately. Full OS corresponding-source review remains open. [Upstream license change](https://github.com/dzfranklin/drm-fourcc-rs/pull/21) The retained notice sources are in `upstream-notice-sources.json` in the installed notices and in `docs/upstream-notice-sources.json` in the source tree.

The boot menu is drawn with DejaVu Sans Mono from nixpkgs
(`nixos/pkgs/branding.nix`), and its notice ships with WrOS. `assets/wros-startup.png` colours the owner's four-box
WrOS sketch from `crates/wros-shell/src/logo.rs`. The font notice is `DEJAVU-LICENSE` in the installed notices and `assets/DEJAVU-LICENSE` in the source tree.

WrOS's screens draw in GNU Unifont. rc36 embeds version 18.0.02
(`assets/fonts/unifont-18.0.02.hex.gz`, unmodified upstream file, signature
checked against Paul Hardy's key 95D2E9AB8740D8046387FD151A09227B1F435A33).
WrOS modifies some glyphs: at build time `crates/wros-graphics/build.rs` refits
Unifont's two-cell symbols in U+2000–2BFF into one cell (scaled evenly and
re-thinned), then replaces 23 of them with hand drawings
(`assets/fonts/wros-narrow.txt`). The modified glyphs are compiled into
`grimoire`, `wros-greeter` and `wros-boot`; the OFL text and the source notice
ship under `share/doc/wros/` in the `wros-licenses` Nix store output. WrOS uses Unifont under the SIL Open Font License 1.1
(Unifont is also offered under GPL 2 or later with the font-embedding
exception); no Reserved Font Name is declared.
See `UNIFONT-SOURCE.md` and `UNIFONT-OFL-1.1.txt` in the installed notices or in the source tree under `assets/fonts/`.

PDFs are laid out with the Typst program that WrOS installs, or with LibreOffice on other systems that
don't have it. PDFs of MLA papers always need Typst. The page beside a scene is laid out with Typst 0.15.1. Its helper, `wros-page`, carries the
fonts of the `typst-assets` package unchanged: Libertinus Serif (OFL 1.1), New Computer Modern (GUST Font
License; its 10-point Regular is GPL 3 or later with the font and distribution exceptions), DejaVu Sans Mono
(Bitstream Vera) and the Foxit fonts of PDFium (BSD 3-Clause). Each file's hash and license is under
`bundled_fonts` in [software-licenses.json](software-licenses.json). The Rust notice bundle includes the
font notices. The GUST notice for New Computer Modern links to the LPPL 1.3c or later terms. The bundle
omits those terms. No legal review of these has been done.

## M3b content review

Lesson 13 now instructs an actual safe-demo secondary edit; its wording is original MIT project text, as are the unchanged two demo scenes. Regenerate the bundled tutorial/demo hashes after reviewing this catalog change. No evaluated third-party candidate has been promoted to bundled status by adding the document engine or these tests.

## M6 original content decision

The source tree files `docs/CHALLENGE_LIBRARY.md` and `docs/spark-corpus-manifest.json` distinguish all 1,051 literal plot drafts from 1,047 accepted situations; holds 0544/0679/0922/0986 are substantive-overlap decisions, not renumbered slots. The compiler validates stable IDs, normalized duplicates and exact provenance and publishes fixed editorial/lexical samples; none of that is independent human/legal attestation. `legal_clearance` and distribution readiness remain false.

Cook's exact 1928 Archive OCR/XML research is recorded but not ingested into runtime. Sampled extraction defects and territory/narrative-span gaps led to independently worded originals instead. A modern cleaned transcript's absent license was not inferred from US public-domain status. All evaluated third-party candidates remain unbundled. No CC BY-SA content was relabeled MIT. Lessons 22–24 instructions are new original project wording, and the license registry pins their current catalog hash.

## M7a packaged models and omitted notices

Harper/Brill/POS 3.2 is now linked as an **optional disclosed local model-based grammar service**, not merely evaluated. [model-licenses.json](model-licenses.json) pins nine packaged dictionary/annotation/tagger/chunker files by hash/size and locked crate archive/VCS identity. Root Apache-2.0 notices omitted by the three Harper archives, and MIT/Apache texts omitted by five selected Burn/CubeCL/Embassy archives, are retained verbatim; the Harper notice is from an earlier revision pending verification against its packaged revision; `upstream-notice-sources.json` in the installed notices records URLs and hashes. The generated installed Rust bundle contains them. Run `python3 tools/audit-writing-checks-assets.py` offline against the fetched locked graph; it is a verifier gate.

This is integrity/upstream-declaration review, **not independent training-data/inherited-dictionary provenance, legal clearance or complete corresponding-source certification**. `distribution_ready` remains false; the package-wide Apache declaration is not silently promoted into such an attestation. Model review is distinct from creative-prompt rights. The original supplemental lesson-40 wording is project MIT text, not imported third-party exercise content.
