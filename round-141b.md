# WrOS, Neon round 141, part 2: make your fixes compile

Your round 141 patches (all 47) apply cleanly on `development` and touch only your files: good. But
the coordinator's full build fails: `cargo clippy --locked --workspace --all-targets -- -D warnings`
stops with 36 errors, in both your fixes and your new tests. The full compiler output is below.

Do this on your branch `neon/sweep-r141` (in your own folder `/tmp/wros-r141` or
`/dev/shm/wros-r141`):

1. Fix every error below. Where a test calls a helper that doesn't exist (`App::for_test`,
   `Setup::default`, `Theme::default`/`from_name`, a `NodeId(..)` constructor, the `zip` crate,
   `MediaImport`, `Edition.record`), use what the code base really has: look at how existing tests
   in the same file or `src/ui_tests*.rs` build an app, a theme, a node ID or an edition. Never
   relax an existing test, and keep each new test proving its bug.
2. You must compile this time. Disk is shared with three other rounds, so: delete your old target
   folders first, use one target dir (`CARGO_TARGET_DIR=/dev/shm/target-r141` if `/dev/shm` has
   room, else `/tmp/target-r141`), build with `-j2`, and compile before running:
   `cargo clippy -p grimoire-tui --all-targets -- -D warnings`, then
   `cargo test -p grimoire-tui --bin grimoire rc36_`, `cargo test -p grimoire-tui --bin wros-pdf-reader`,
   `cargo test -p grimoire-tui --test pdf_reader --test test_isolation`. If the disk still runs out,
   say so plainly and stop; don't guess.
3. Commit the compile fixes as new commits on top (don't rewrite the 47). Deliver
   `WrOS-Neon-result-r141b.zip` with `NEON_REPORT.md` (which errors you fixed and how, and every
   check result as actually run) and `git format-patch 80f54ebe..HEAD`.

The rules and off-limits list of round 141 still hold. No credentials, and never ask for any.

## Compiler output

```
error: field `0` is never read
  --> tests/../src/pdf_reader/mod.rs:69:17
   |
69 |     PageHasText(bool),
   |     ----------- ^^^^
   |     |
   |     field in this variant
   |
   = note: `Reply` has a derived impl for the trait `Debug`, but this is intentionally ignored during dead code analysis
   = note: `-D dead-code` implied by `-D warnings`
   = help: to override `-D warnings` add `#[expect(dead_code)]` or `#[allow(dead_code)]`
help: consider changing the field to be of unit type to suppress this warning while preserving the field numbering, or remove the field
   |
69 -     PageHasText(bool),
69 +     PageHasText(()),
   |

error: could not compile `grimoire-tui` (test "pdf_reader") due to 1 previous error
warning: build failed, waiting for other jobs to finish...
error[E0502]: cannot borrow `meta` as immutable because it is also borrowed as mutable
   --> src/bin/../pdf_reader/worker.rs:495:42
    |
476 |       for field in [
    |  __________________-
477 | |         &mut meta.info.keywords,
    | |         ----------------------- mutable borrow occurs here
478 | |         &mut meta.info.subject,
479 | |         &mut meta.info.producer,
...   |
492 | |         &mut meta.info.title,
493 | |     ] {
    | |_____- a temporary with access to the mutable borrow is created here ...
494 |           *field = None;
495 |           let encoded = serde_json::to_vec(&meta).map_err(|_| Failure::Limit)?;
    |                                            ^^^^^ immutable borrow occurs here
...
499 |       }
    |       - ... and the mutable borrow might be used here, when that temporary is dropped and runs the `Drop` code for type `std::array::IntoIter`

For more information about this error, try `rustc --explain E0502`.
error: could not compile `grimoire-tui` (bin "wros-pdf-reader" test) due to 1 previous error
error[E0433]: cannot find module or crate `zip` in this scope
    --> src/app/read.rs:1434:27
     |
1434 |             let mut zip = zip::ZipWriter::new(file);
     |                           ^^^ use of unresolved module or unlinked crate `zip`
     |
     = help: if you wanted to use a crate named `zip`, use `cargo add zip` to add it to your `Cargo.toml`

error[E0433]: cannot find module or crate `zip` in this scope
    --> src/app/read.rs:1435:26
     |
1435 |             let stored = zip::write::SimpleFileOptions::default()
     |                          ^^^ use of unresolved module or unlinked crate `zip`
     |
     = help: if you wanted to use a crate named `zip`, use `cargo add zip` to add it to your `Cargo.toml`

error[E0433]: cannot find module or crate `zip` in this scope
    --> src/app/read.rs:1436:37
     |
1436 |                 .compression_method(zip::CompressionMethod::Stored);
     |                                     ^^^ use of unresolved module or unlinked crate `zip`
     |
     = help: if you wanted to use a crate named `zip`, use `cargo add zip` to add it to your `Cargo.toml`

error[E0423]: cannot find function, tuple struct or tuple variant `NodeId` in module `grimoire_brain::model`
   --> src/app/read/pdf/library.rs:465:42
    |
465 |             work: grimoire_brain::model::NodeId(1),
    |                                          ^^^^^^
    |
    = note: an enum named `grimoire_brain::model::NodeId` exists in another namespace
help: try to construct one of the enum's variants
    |
465 -             work: grimoire_brain::model::NodeId(1),
465 +             work: ui_tests::outline_locations_r126_ui_tests::NodeId::Builtin(1),
    |
465 -             work: grimoire_brain::model::NodeId(1),
465 +             work: ui_tests::outline_locations_r126_ui_tests::NodeId::Note(1),
    |
465 -             work: grimoire_brain::model::NodeId(1),
465 +             work: ui_tests::outline_locations_r126_ui_tests::NodeId::Today(1),
    |

error[E0423]: cannot find function, tuple struct or tuple variant `NodeId` in module `grimoire_brain::model`
   --> src/app/read/pdf/library.rs:466:45
    |
466 |             edition: grimoire_brain::model::NodeId(2),
    |                                             ^^^^^^
    |
    = note: an enum named `grimoire_brain::model::NodeId` exists in another namespace
help: try to construct one of the enum's variants
    |
466 -             edition: grimoire_brain::model::NodeId(2),
466 +             edition: ui_tests::outline_locations_r126_ui_tests::NodeId::Builtin(2),
    |
466 -             edition: grimoire_brain::model::NodeId(2),
466 +             edition: ui_tests::outline_locations_r126_ui_tests::NodeId::Note(2),
    |
466 -             edition: grimoire_brain::model::NodeId(2),
466 +             edition: ui_tests::outline_locations_r126_ui_tests::NodeId::Today(2),
    |

error[E0423]: cannot find function, tuple struct or tuple variant `NodeId` in module `grimoire_brain::model`
    --> src/app/read/pdf.rs:2662:42
     |
2662 |             node: grimoire_brain::model::NodeId(99),
     |                                          ^^^^^^
     |
     = note: an enum named `grimoire_brain::model::NodeId` exists in another namespace
help: try to construct one of the enum's variants
     |
2662 -             node: grimoire_brain::model::NodeId(99),
2662 +             node: ui_tests::outline_locations_r126_ui_tests::NodeId::Builtin(99),
     |
2662 -             node: grimoire_brain::model::NodeId(99),
2662 +             node: ui_tests::outline_locations_r126_ui_tests::NodeId::Note(99),
     |
2662 -             node: grimoire_brain::model::NodeId(99),
2662 +             node: ui_tests::outline_locations_r126_ui_tests::NodeId::Today(99),
     |

error[E0599]: no associated function or constant named `default` found for struct `app::Setup` in the current scope
   --> src/app/overlays/shelf.rs:913:48
    |
913 |         let mut app = App::with(proj_a, Setup::default()).unwrap();
    |                                                ^^^^^^^ associated function or constant not found in `app::Setup`
    |
   ::: src/app.rs:179:1
    |
179 | pub struct Setup {
    | ---------------- associated function or constant `default` not found for this struct
    |
note: if you're trying to build a new `app::Setup`, consider using `app::Setup::from_config` which returns `app::Setup`
   --> src/app.rs:188:5
    |
188 |     pub fn from_config() -> Setup {
    |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
    = help: items from traits can only be used if the trait is implemented and in scope
    = note: the following traits define an item `default`, perhaps you need to implement one of them:
            candidate #1: `std::default::Default`
            candidate #2: `tinyvec::array::Array`

error[E0599]: no associated function or constant named `for_test` found for struct `app::App` in the current scope
    --> src/app/read/pdf/library.rs:463:40
     |
 463 |         let mut app = crate::app::App::for_test();
     |                                        ^^^^^^^^ associated function or constant not found in `app::App`
     |
    ::: src/app.rs:208:1
     |
 208 | pub struct App {
     | -------------- associated function or constant `for_test` not found for this struct
     |
note: if you're trying to build a new `app::App` consider using one of the following associated functions:
      app::App::new
      app::App::with
    --> src/app.rs:1009:5
     |
1009 |     pub fn new(project: Project) -> Result<Self> {
     |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
...
1021 |     pub fn with(mut project: Project, setup: Setup) -> Result<Self> {
     |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

error[E0308]: arguments to this method are incorrect
   --> src/app/read/pdf/page.rs:576:31
    |
576 |             let (sx, sy) = vp.pdf_point_to_page_pixel(px, py, facts);
    |                               ^^^^^^^^^^^^^^^^^^^^^^^ --      ----- expected `f32`, found `&pdf_reader::PageFacts`
    |                                                       |
    |                                                       expected `&pdf_reader::PageFacts`, found `f32`
    |
note: method defined here
   --> src/app/read/pdf/page.rs:232:19
    |
232 |     pub(super) fn pdf_point_to_page_pixel(
    |                   ^^^^^^^^^^^^^^^^^^^^^^^
help: swap these arguments
    |
576 -             let (sx, sy) = vp.pdf_point_to_page_pixel(px, py, facts);
576 +             let (sx, sy) = vp.pdf_point_to_page_pixel(facts, py, px);
    |

error[E0308]: mismatched types
   --> src/app/read/pdf/page.rs:576:17
    |
576 |             let (sx, sy) = vp.pdf_point_to_page_pixel(px, py, facts);
    |                 ^^^^^^^^   ----------------------------------------- this expression has type `std::option::Option<(f32, f32)>`
    |                 |
    |                 expected `Option<(f32, f32)>`, found `(_, _)`
    |
    = note: expected enum `std::option::Option<(f32, f32)>`
              found tuple `(_, _)`
help: try wrapping the pattern in `Some`
    |
576 |             let Some((sx, sy)) = vp.pdf_point_to_page_pixel(px, py, facts);
    |                 +++++        +

error[E0599]: no associated function or constant named `from_name` found for struct `wros_shell::grimoire_theme::Theme` in the current scope
   --> src/app/read/pdf/text.rs:947:42
    |
947 |         let theme = crate::theme::Theme::from_name("parchment");
    |                                          ^^^^^^^^^ associated function or constant not found in `wros_shell::grimoire_theme::Theme`
    |
help: there is an associated function `from_angle` with a similar name
    |
947 -         let theme = crate::theme::Theme::from_name("parchment");
947 +         let theme = crate::theme::Theme::from_angle("parchment");
    |

error[E0423]: cannot find function, tuple struct or tuple variant `NodeId` in this scope
    --> src/app/read/pdf/capture.rs:1051:27
     |
1051 |                     work: NodeId(1),
     |                           ^^^^^^
     |
     = note: an enum named `NodeId` exists in another namespace
help: try to construct one of the enum's variants
     |
1051 -                     work: NodeId(1),
1051 +                     work: ui_tests::outline_locations_r126_ui_tests::NodeId::Builtin(1),
     |
1051 -                     work: NodeId(1),
1051 +                     work: ui_tests::outline_locations_r126_ui_tests::NodeId::Note(1),
     |
1051 -                     work: NodeId(1),
1051 +                     work: ui_tests::outline_locations_r126_ui_tests::NodeId::Today(1),
     |

error[E0423]: cannot find function, tuple struct or tuple variant `NodeId` in this scope
    --> src/app/read/pdf/capture.rs:1052:30
     |
1052 |                     edition: NodeId(2),
     |                              ^^^^^^
     |
     = note: an enum named `NodeId` exists in another namespace
help: try to construct one of the enum's variants
     |
1052 -                     edition: NodeId(2),
1052 +                     edition: ui_tests::outline_locations_r126_ui_tests::NodeId::Builtin(2),
     |
1052 -                     edition: NodeId(2),
1052 +                     edition: ui_tests::outline_locations_r126_ui_tests::NodeId::Note(2),
     |
1052 -                     edition: NodeId(2),
1052 +                     edition: ui_tests::outline_locations_r126_ui_tests::NodeId::Today(2),
     |

error[E0423]: cannot find function, tuple struct or tuple variant `NodeId` in this scope
    --> src/app/read/pdf/capture.rs:1102:27
     |
1102 |                     work: NodeId(1),
     |                           ^^^^^^
     |
     = note: an enum named `NodeId` exists in another namespace
help: try to construct one of the enum's variants
     |
1102 -                     work: NodeId(1),
1102 +                     work: ui_tests::outline_locations_r126_ui_tests::NodeId::Builtin(1),
     |
1102 -                     work: NodeId(1),
1102 +                     work: ui_tests::outline_locations_r126_ui_tests::NodeId::Note(1),
     |
1102 -                     work: NodeId(1),
1102 +                     work: ui_tests::outline_locations_r126_ui_tests::NodeId::Today(1),
     |

error[E0423]: cannot find function, tuple struct or tuple variant `NodeId` in this scope
    --> src/app/read/pdf/capture.rs:1103:30
     |
1103 |                     edition: NodeId(2),
     |                              ^^^^^^
     |
     = note: an enum named `NodeId` exists in another namespace
help: try to construct one of the enum's variants
     |
1103 -                     edition: NodeId(2),
1103 +                     edition: ui_tests::outline_locations_r126_ui_tests::NodeId::Builtin(2),
     |
1103 -                     edition: NodeId(2),
1103 +                     edition: ui_tests::outline_locations_r126_ui_tests::NodeId::Note(2),
     |
1103 -                     edition: NodeId(2),
1103 +                     edition: ui_tests::outline_locations_r126_ui_tests::NodeId::Today(2),
     |

error[E0599]: no associated function or constant named `default` found for struct `wros_shell::grimoire_theme::Theme` in the current scope
    --> src/app/read/pdf.rs:2516:42
     |
2516 |         let theme = crate::theme::Theme::default();
     |                                          ^^^^^^^ associated function or constant not found in `wros_shell::grimoire_theme::Theme`

error[E0599]: no associated function or constant named `default` found for struct `wros_shell::grimoire_theme::Theme` in the current scope
    --> src/app/read/pdf.rs:2575:42
     |
2575 |         let theme = crate::theme::Theme::default();
     |                                          ^^^^^^^ associated function or constant not found in `wros_shell::grimoire_theme::Theme`

error[E0599]: no associated function or constant named `for_test` found for struct `app::App` in the current scope
    --> src/app/read/pdf.rs:2681:28
     |
2681 |         let mut app = App::for_test();
     |                            ^^^^^^^^ associated function or constant not found in `app::App`
     |
    ::: src/app.rs:208:1
     |
 208 | pub struct App {
     | -------------- associated function or constant `for_test` not found for this struct
     |
note: if you're trying to build a new `app::App` consider using one of the following associated functions:
      app::App::new
      app::App::with
    --> src/app.rs:1009:5
     |
1009 |     pub fn new(project: Project) -> Result<Self> {
     |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
...
1021 |     pub fn with(mut project: Project, setup: Setup) -> Result<Self> {
     |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

error[E0599]: no associated function or constant named `for_test` found for struct `app::App` in the current scope
    --> src/app/read/pdf.rs:2757:28
     |
2757 |         let mut app = App::for_test();
     |                            ^^^^^^^^ associated function or constant not found in `app::App`
     |
    ::: src/app.rs:208:1
     |
 208 | pub struct App {
     | -------------- associated function or constant `for_test` not found for this struct
     |
note: if you're trying to build a new `app::App` consider using one of the following associated functions:
      app::App::new
      app::App::with
    --> src/app.rs:1009:5
     |
1009 |     pub fn new(project: Project) -> Result<Self> {
     |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
...
1021 |     pub fn with(mut project: Project, setup: Setup) -> Result<Self> {
     |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

error[E0599]: no associated function or constant named `for_test` found for struct `app::App` in the current scope
    --> src/app/read/pdf.rs:2916:28
     |
2916 |         let mut app = App::for_test();
     |                            ^^^^^^^^ associated function or constant not found in `app::App`
     |
    ::: src/app.rs:208:1
     |
 208 | pub struct App {
     | -------------- associated function or constant `for_test` not found for this struct
     |
note: if you're trying to build a new `app::App` consider using one of the following associated functions:
      app::App::new
      app::App::with
    --> src/app.rs:1009:5
     |
1009 |     pub fn new(project: Project) -> Result<Self> {
     |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
...
1021 |     pub fn with(mut project: Project, setup: Setup) -> Result<Self> {
     |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

error[E0599]: no associated function or constant named `default` found for struct `app::Setup` in the current scope
    --> src/app/read.rs:1428:60
     |
1428 |         let mut app = App::with(proj_a, crate::app::Setup::default()).unwrap();
     |                                                            ^^^^^^^ associated function or constant not found in `app::Setup`
     |
    ::: src/app.rs:179:1
     |
 179 | pub struct Setup {
     | ---------------- associated function or constant `default` not found for this struct
     |
note: if you're trying to build a new `app::Setup`, consider using `app::Setup::from_config` which returns `app::Setup`
    --> src/app.rs:188:5
     |
 188 |     pub fn from_config() -> Setup {
     |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
     = help: items from traits can only be used if the trait is implemented and in scope
     = note: the following traits define an item `default`, perhaps you need to implement one of them:
             candidate #1: `std::default::Default`
             candidate #2: `tinyvec::array::Array`

error[E0423]: cannot find function, tuple struct or tuple variant `NodeId` in this scope
    --> src/app/read.rs:1467:23
     |
1467 |                 work: NodeId(1),
     |                       ^^^^^^
     |
     = note: an enum named `NodeId` exists in another namespace
help: try to construct one of the enum's variants
     |
1467 -                 work: NodeId(1),
1467 +                 work: ui_tests::outline_locations_r126_ui_tests::NodeId::Builtin(1),
     |
1467 -                 work: NodeId(1),
1467 +                 work: ui_tests::outline_locations_r126_ui_tests::NodeId::Note(1),
     |
1467 -                 work: NodeId(1),
1467 +                 work: ui_tests::outline_locations_r126_ui_tests::NodeId::Today(1),
     |

error[E0423]: cannot find function, tuple struct or tuple variant `NodeId` in this scope
    --> src/app/read.rs:1468:26
     |
1468 |                 edition: NodeId(2),
     |                          ^^^^^^
     |
     = note: an enum named `NodeId` exists in another namespace
help: try to construct one of the enum's variants
     |
1468 -                 edition: NodeId(2),
1468 +                 edition: ui_tests::outline_locations_r126_ui_tests::NodeId::Builtin(2),
     |
1468 -                 edition: NodeId(2),
1468 +                 edition: ui_tests::outline_locations_r126_ui_tests::NodeId::Note(2),
     |
1468 -                 edition: NodeId(2),
1468 +                 edition: ui_tests::outline_locations_r126_ui_tests::NodeId::Today(2),
     |

error[E0609]: no field `record` on type `grimoire_brain::library::Edition`
    --> src/catalogue/review.rs:2191:21
     |
2191 |             edition.record.get("author"),
     |                     ^^^^^^ unknown field
     |
     = note: available fields are: `label`, `bibliography`, `added_at`, `files`

error[E0609]: no field `record` on type `grimoire_brain::library::Edition`
    --> src/catalogue/review.rs:2199:20
     |
2199 |             edited.record.get("author"),
     |                    ^^^^^^ unknown field
     |
     = note: available fields are: `label`, `bibliography`, `added_at`, `files`

error[E0506]: cannot assign to `*rects` because it is borrowed
   --> src/app/read/pdf/capture.rs:287:5
    |
277 |     let mut iter = rects.drain(..);
    |                    ----- `*rects` is borrowed here
...
287 |     *rects = next;
    |     ^^^^^^ `*rects` is assigned to here but it was already borrowed
288 | }
    | - borrow might be used here, when `iter` is dropped and runs the `Drop` code for type `std::vec::Drain`

error[E0502]: cannot borrow `*anchor` as immutable because it is also borrowed as mutable
   --> src/app/read/pdf/capture.rs:325:32
    |
322 |     if let Some(anc) = anchor.as_mut() {
    |                        ------ mutable borrow occurs here
323 |         while anc.rects.len() > 1 {
    |               --------- mutable borrow later used here
324 |             merge_rect_pairs(&mut anc.rects);
325 |             if fits(quote_str, anchor) {
    |                                ^^^^^^ immutable borrow occurs here

error[E0502]: cannot borrow `*anchor` as immutable because it is also borrowed as mutable
   --> src/app/read/pdf/capture.rs:332:32
    |
322 |     if let Some(anc) = anchor.as_mut() {
    |                        ------ mutable borrow occurs here
...
332 |             if fits(quote_str, anchor) {
    |                                ^^^^^^ immutable borrow occurs here
...
336 |         while !anc.exact_quote.is_empty() && !fits(quote_str, anchor) {
    |                --------------- mutable borrow later used here

error[E0502]: cannot borrow `*anchor` as immutable because it is also borrowed as mutable
   --> src/app/read/pdf/capture.rs:336:63
    |
322 |     if let Some(anc) = anchor.as_mut() {
    |                        ------ mutable borrow occurs here
...
336 |         while !anc.exact_quote.is_empty() && !fits(quote_str, anchor) {
    |                                                               ^^^^^^ immutable borrow occurs here
337 |             let next_len = anc.exact_quote.len() / 2;
    |                            --------------- mutable borrow later used here

error[E0502]: cannot borrow `book.reattach` as mutable because it is also borrowed as immutable
   --> src/app/read/pdf.rs:671:42
    |
659 |                     let Some(page) = book.current_page().filter(|p| p.index == book.target) else {
    |                                      ---- immutable borrow occurs here
...
671 |                     let Some(reattach) = book.reattach.take() else {
    |                                          ^^^^^^^^^^^^^^^^^^^^ mutable borrow occurs here
...
674 |                     let Ok(selection) = reattach_selection(book.selection.as_ref(), page) else {
    |                                                                                     ---- immutable borrow later used here

error[E0509]: cannot move out of type `catalogue::review::StagedMedia`, which implements the `Drop` trait
    --> src/catalogue/review.rs:1781:24
     |
1781 |             Path::new(&staged.staged.unwrap().media().name)
     |                        ^^^^^^^^^^^^^
     |                        |
     |                        cannot move out of here
     |                        move occurs because `staged.staged` has type `std::option::Option<grimoire_brain::library::filing::StagedMedia>`, which does not implement the `Copy` trait

error[E0433]: cannot find type `MediaImport` in this scope
   --> src/app/read/pdf/library.rs:143:13
    |
143 |             MediaImport::Saved {
    |             ^^^^^^^^^^^ use of undeclared type `MediaImport`

error[E0433]: cannot find type `MediaImport` in this scope
   --> src/app/read/pdf/library.rs:150:13
    |
150 |             MediaImport::Saved {
    |             ^^^^^^^^^^^ use of undeclared type `MediaImport`

error[E0433]: cannot find type `MediaImport` in this scope
   --> src/app/read/pdf/library.rs:157:13
    |
157 |             MediaImport::Duplicate {
    |             ^^^^^^^^^^^ use of undeclared type `MediaImport`

Some errors have detailed explanations: E0308, E0423, E0433, E0502, E0506, E0509, E0599, E0609.
For more information about an error, try `rustc --explain E0308`.
error: could not compile `grimoire-tui` (bin "grimoire" test) due to 34 previous errors
exit 101
```
