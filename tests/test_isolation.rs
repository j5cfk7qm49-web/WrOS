//! Source-level fail-closed guard ensuring every `set_data_dir` occurrence in
//! the workspace has been reviewed for test isolation.

use std::fs;
use std::path::{Path, PathBuf};

struct ReviewedSite {
    path: &'static str,
    line: &'static str,
    count: usize,
}

/// Every whole-word `set_data_dir` line in the workspace (including comments
/// and strings), except the definition line in `crates/grimoire-core/src/paths.rs`
/// and this guard file itself.
const REVIEWED: &[ReviewedSite] = &[
    // `grimoire_core::paths::data_dir` doc comment; documentation only, not a call.
    ReviewedSite {
        path: "crates/grimoire-core/src/paths.rs",
        line: "/// [`set_data_dir`], and so do tests.",
        count: 1,
    },
    // `sessions::tests::temp_dir`: compiled only under `#[cfg(test)]` in
    // `grimoire-core`, always sets the same per-PID temp folder
    // (`grimoire-sessions-data-<pid>`), and never deletes it.
    ReviewedSite {
        path: "crates/grimoire-core/src/sessions.rs",
        line: "crate::paths::set_data_dir(",
        count: 1,
    },
    // `pair::tests::with_isolated_data_dir`: explanatory comment inside the child-process helper.
    ReviewedSite {
        path: "src/app/pair.rs",
        line: "// paths::set_data_dir is process-wide. Give each persistence test its",
        count: 1,
    },
    // `pair::tests::with_isolated_data_dir`: runs only inside the `GRIMOIRE_PAIR_TEST_DIR`
    // child process with its own temporary data folder.
    ReviewedSite {
        path: "src/app/pair.rs",
        line: "grimoire_core::paths::set_data_dir(base.join(\"data\"));",
        count: 1,
    },
    // `timeline::tests::with_book`: explanatory comment inside the child-process helper.
    ReviewedSite {
        path: "src/app/timeline.rs",
        line: "// paths::set_data_dir is process-wide. Give each worker test its own",
        count: 1,
    },
    // `timeline::tests::with_book`: runs only inside the `GRIMOIRE_TIMELINE_TEST_DIR`
    // child process with its own temporary data folder.
    ReviewedSite {
        path: "src/app/timeline.rs",
        line: "grimoire_core::paths::set_data_dir(base.join(\"data\"));",
        count: 1,
    },
    // `ui_tests::a_synced_book_with_history_inside_offers_to_move_it_out`:
    // explanatory comment inside the child-process test.
    ReviewedSite {
        path: "src/ui_tests.rs",
        line: "// paths::set_data_dir is process-wide. Run this test in its own child",
        count: 1,
    },
    // `ui_tests::a_synced_book_with_history_inside_offers_to_move_it_out`:
    // runs only inside the `GRIMOIRE_UI_SYNCED_TEST_DIR` child process with
    // its own temporary data folder.
    ReviewedSite {
        path: "src/ui_tests.rs",
        line: "grimoire_core::paths::set_data_dir(base.join(\"data\"));",
        count: 1,
    },
];

const DEFINITION_PATH: &str = "crates/grimoire-core/src/paths.rs";
const DEFINITION_LINE: &str = "pub fn set_data_dir(dir: PathBuf) {";

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            collect_rs_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Returns true if `line` contains `word` as a whole ASCII identifier anywhere,
/// including inside comments and string literals.
fn contains_whole_word(line: &str, word: &str) -> bool {
    let bytes = line.as_bytes();
    let needle = word.as_bytes();
    let mut start = 0;
    while let Some(rel) = line[start..].find(word) {
        let pos = start + rel;
        let end = pos + needle.len();
        let before_ok = pos == 0 || !is_ident_byte(bytes[pos - 1]);
        let after_ok = end == bytes.len() || !is_ident_byte(bytes[end]);
        if before_ok && after_ok {
            return true;
        }
        start = end;
    }
    false
}

fn check_sources(files: &[(&str, &str)], reviewed: &[ReviewedSite]) -> Vec<String> {
    let mut matched_counts = vec![0usize; reviewed.len()];
    let mut errors = Vec::new();

    for &(rel, source) in files {
        for (idx, raw_line) in source.lines().enumerate() {
            if !contains_whole_word(raw_line, "set_data_dir") {
                continue;
            }
            let trimmed = raw_line.trim();
            if rel == DEFINITION_PATH && trimmed == DEFINITION_LINE {
                continue;
            }
            let line_no = idx + 1;
            if let Some(pos) = reviewed
                .iter()
                .position(|site| site.path == rel && site.line == trimmed)
            {
                matched_counts[pos] += 1;
                if matched_counts[pos] > reviewed[pos].count {
                    errors.push(format!(
                        "{rel}:{line_no}: unexpected extra occurrence of reviewed line \
                         (expected {}, saw {}): `{trimmed}` — review the new call and \
                         update REVIEWED in tests/test_isolation.rs",
                        reviewed[pos].count, matched_counts[pos]
                    ));
                }
            } else {
                errors.push(format!(
                    "{rel}:{line_no}: unreviewed `set_data_dir` occurrence: `{trimmed}` — \
                     review the new call for test isolation and add it to REVIEWED in \
                     tests/test_isolation.rs"
                ));
            }
        }
    }

    for (site, &seen) in reviewed.iter().zip(&matched_counts) {
        if seen < site.count {
            errors.push(format!(
                "{}: stale REVIEWED entry (expected {}, found {}): `{}` — \
                 remove or update it in tests/test_isolation.rs",
                site.path, site.count, seen, site.line
            ));
        }
    }

    errors
}

#[test]
fn set_data_dir_occurrences_are_all_reviewed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(
        root.join(DEFINITION_PATH).is_file(),
        "expected repository root at {}",
        root.display()
    );

    let mut paths = Vec::new();
    for sub in ["src", "crates", "tests"] {
        collect_rs_files(&root.join(sub), &mut paths);
    }
    paths.sort();

    let mut loaded = Vec::new();
    for path in paths {
        let rel = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if rel == "tests/test_isolation.rs" {
            continue;
        }
        let source = fs::read_to_string(&path).unwrap();
        loaded.push((rel, source));
    }

    let refs: Vec<(&str, &str)> = loaded
        .iter()
        .map(|(rel, src)| (rel.as_str(), src.as_str()))
        .collect();
    let errors = check_sources(&refs, REVIEWED);
    assert!(
        errors.is_empty(),
        "set_data_dir isolation review failed:\n{}",
        errors.join("\n")
    );
}

#[test]
fn reviewed_list_accepts_listed_call_and_skips_definition() {
    let files = [
        (
            DEFINITION_PATH,
            "pub fn set_data_dir(dir: PathBuf) {\n    let _ = dir;\n}\n",
        ),
        (
            "src/example.rs",
            "#[test]\nfn isolated() {\n    grimoire_core::paths::set_data_dir(base.join(\"data\"));\n}\n",
        ),
    ];
    let reviewed = [ReviewedSite {
        path: "src/example.rs",
        line: "grimoire_core::paths::set_data_dir(base.join(\"data\"));",
        count: 1,
    }];
    assert!(check_sources(&files, &reviewed).is_empty());
}

#[test]
fn reviewed_list_rejects_unlisted_call_including_tricky_rust_syntax() {
    let tricky = r#"
#[test]
fn /* comment before name */ tricky<const N: usize>() {
    let _c = cr"/*";
    let _arr = [0u8; { 1 }];
    grimoire_core::paths::set_data_dir /* comment before paren */ (base.join("data"));
}
"#;
    let errors = check_sources(&[("src/tricky.rs", tricky)], &[]);
    assert_eq!(errors.len(), 1, "expected 1 error, got {errors:?}");
    assert!(errors[0].contains("src/tricky.rs:6:"));
    assert!(errors[0].contains("REVIEWED"));
}

#[test]
fn reviewed_list_rejects_comment_mention_unless_listed() {
    let src = "// Remember: set_data_dir is process-wide.\nfn helper() {}\n";
    let errors = check_sources(&[("src/note.rs", src)], &[]);
    assert_eq!(errors.len(), 1, "expected 1 error, got {errors:?}");
    assert!(errors[0].contains("src/note.rs:1:"));

    let reviewed = [ReviewedSite {
        path: "src/note.rs",
        line: "// Remember: set_data_dir is process-wide.",
        count: 1,
    }];
    assert!(check_sources(&[("src/note.rs", src)], &reviewed).is_empty());
}

#[test]
fn reviewed_list_reports_stale_and_extra_entries() {
    let reviewed = [ReviewedSite {
        path: "src/example.rs",
        line: "grimoire_core::paths::set_data_dir(base.join(\"data\"));",
        count: 1,
    }];

    // Missing occurrence -> stale entry reported.
    let stale = check_sources(&[("src/example.rs", "fn clean() {}\n")], &reviewed);
    assert_eq!(stale.len(), 1, "expected 1 stale error, got {stale:?}");
    assert!(stale[0].contains("stale REVIEWED entry"));
    assert!(stale[0].contains("src/example.rs"));

    // Duplicate occurrence beyond reviewed count -> extra occurrence reported with line number.
    let dup_src = "\
grimoire_core::paths::set_data_dir(base.join(\"data\"));
grimoire_core::paths::set_data_dir(base.join(\"data\"));
";
    let extra = check_sources(&[("src/example.rs", dup_src)], &reviewed);
    assert_eq!(extra.len(), 1, "expected 1 extra error, got {extra:?}");
    assert!(extra[0].contains("src/example.rs:2:"));
    assert!(extra[0].contains("unexpected extra occurrence"));
}
