//! Source-level fail-closed guard ensuring every `set_data_dir` occurrence in
//! the workspace has been reviewed for test isolation, and that each reviewed
//! call stays bound to the fingerprint of its enclosing function.

use std::fs;
use std::path::{Path, PathBuf};

struct ReviewedSite {
    path: &'static str,
    line: &'static str,
    count: usize,
    /// 64-bit FNV-1a fingerprint of the enclosing function for code lines
    /// (lines whose trimmed text does not start with `//`). `None` for
    /// comment-only entries.
    fn_hash: Option<u64>,
}

/// Every whole-word `set_data_dir` line in the workspace (including comments
/// and strings), except the definition line in `crates/grimoire-core/src/paths.rs`
/// and this guard file itself.
const REVIEWED: &[ReviewedSite] = &[
    // `convert::tests::own_data`: test builds only. Set once in a process, to a
    // folder named for it, before a project is moved. Nothing else in that
    // crate's tests sets one.
    ReviewedSite {
        path: "crates/grimoire-book/src/convert_tests.rs",
        line: "paths::set_data_dir(std::env::temp_dir().join(name));",
        count: 1,
        fn_hash: Some(0x167d_00e7_4253_a2ac),
    },
    // `grimoire_core::paths::data_dir` doc comment; documentation only, not a call.
    ReviewedSite {
        path: "crates/grimoire-core/src/paths.rs",
        line: "/// [`set_data_dir`], and so do tests.",
        count: 1,
        fn_hash: None,
    },
    // `sessions::tests::temp_dir`: compiled only under `#[cfg(test)]` in
    // `grimoire-core`, always sets the same per-PID temp folder
    // (`grimoire-sessions-data-<pid>`), and never deletes it.
    ReviewedSite {
        path: "crates/grimoire-core/src/sessions.rs",
        line: "crate::paths::set_data_dir(",
        count: 1,
        fn_hash: Some(0xb4c7_3378_3975_2dc5),
    },
    // `timeline::tests::with_book`: explanatory comment inside the child-process helper.
    ReviewedSite {
        path: "src/app/timeline.rs",
        line: "// paths::set_data_dir is process-wide. Give each worker test its own",
        count: 1,
        fn_hash: None,
    },
    // `timeline::tests::with_book`: runs only inside the `GRIMOIRE_TIMELINE_TEST_DIR`
    // child process with its own temporary data folder.
    ReviewedSite {
        path: "src/app/timeline.rs",
        line: "grimoire_core::paths::set_data_dir(base.join(\"data\"));",
        count: 1,
        fn_hash: Some(0xd4e8_030f_00bb_75a6),
    },
    // `ui_tests::own_data`: test builds only. Set once in a process, to a folder
    // named for it, before the first project is made; child-process tests keep
    // the folder they chose. Without it, words kept while a project is away
    // would go to the data folder of whoever runs the tests.
    ReviewedSite {
        path: "src/ui_tests.rs",
        line: "grimoire_core::paths::set_data_dir(std::env::temp_dir().join(name));",
        count: 1,
        fn_hash: Some(0x6a76_667d_3fa2_d62d),
    },
    // `ui_tests::a_synced_book_with_history_inside_offers_to_move_it_out`:
    // explanatory comment inside the child-process test.
    ReviewedSite {
        path: "src/ui_tests.rs",
        line: "// paths::set_data_dir is process-wide. Run this test in its own child",
        count: 1,
        fn_hash: None,
    },
    // `ui_tests::a_synced_book_with_history_inside_offers_to_move_it_out`:
    // runs only inside the `GRIMOIRE_UI_SYNCED_TEST_DIR` child process with
    // its own temporary data folder.
    ReviewedSite {
        path: "src/ui_tests.rs",
        line: "grimoire_core::paths::set_data_dir(base.join(\"data\"));",
        count: 1,
        fn_hash: Some(0x03af_606d_b05c_ff4a),
    },
];

const DEFINITION_PATH: &str = "crates/grimoire-core/src/paths.rs";
const DEFINITION_LINE: &str = "pub fn set_data_dir(dir: PathBuf) {";

fn collect_rs_entries<I>(dir: &Path, entries: I, out: &mut Vec<PathBuf>) -> Result<(), String>
where
    I: IntoIterator<Item = std::io::Result<PathBuf>>,
{
    for entry in entries {
        let path =
            entry.map_err(|err| format!("failed to read entry in {}: {err}", dir.display()))?;
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            collect_rs_files(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|err| format!("failed to read directory {}: {err}", dir.display()))?;
    collect_rs_entries(dir, entries.map(|res| res.map(|entry| entry.path())), out)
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

fn is_fn_header(trimmed: &str) -> bool {
    trimmed.starts_with("fn ")
        || trimmed.starts_with("pub fn ")
        || trimmed.starts_with("pub(crate) fn ")
}

fn fnv1a_64_lines(lines: &[&str]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;

    let mut hash = OFFSET_BASIS;
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            hash ^= u64::from(b'\n');
            hash = hash.wrapping_mul(PRIME);
        }
        for &b in line.trim_end_matches(' ').as_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(PRIME);
        }
    }
    hash
}

/// Locates the enclosing function around `idx` without parsing Rust:
/// - start: nearest line above (or at) `idx` whose trimmed text starts with
///   `fn `, `pub fn `, or `pub(crate) fn `;
/// - end: first line after `start` that is exactly `start`'s indentation
///   followed by `}` (ignoring trailing spaces);
/// - requires `start <= idx <= end`.
///
/// Returns `(start_line_trimmed, fnv1a_64_hash)` on success.
fn enclosing_fn_fingerprint<'a>(
    lines: &[&'a str],
    idx: usize,
) -> Result<(&'a str, u64), &'static str> {
    let start = (0..=idx)
        .rev()
        .find(|&i| is_fn_header(lines[i].trim()))
        .ok_or("no enclosing `fn` header found above this line")?;

    let start_line = lines[start];
    let indent_len = start_line.len() - start_line.trim_start().len();
    let indent = &start_line[..indent_len];

    let end = (start + 1..lines.len())
        .find(|&j| {
            let trimmed_end = lines[j].trim_end_matches(' ');
            trimmed_end.len() == indent.len() + 1
                && trimmed_end.starts_with(indent)
                && trimmed_end.ends_with('}')
        })
        .ok_or("no matching closing `}` at the function's indentation")?;

    if idx > end {
        return Err("occurrence lies outside the nearest enclosing function body");
    }

    let hash = fnv1a_64_lines(&lines[start..=end]);
    Ok((start_line.trim(), hash))
}

fn check_sources(files: &[(&str, &str)], reviewed: &[ReviewedSite]) -> Vec<String> {
    let mut matched_counts = vec![0usize; reviewed.len()];
    let mut errors = Vec::new();

    for &(rel, source) in files {
        let lines: Vec<&str> = source.lines().collect();
        for (idx, &raw_line) in lines.iter().enumerate() {
            if !contains_whole_word(raw_line, "set_data_dir") {
                continue;
            }
            let trimmed = raw_line.trim();
            if rel == DEFINITION_PATH && trimmed == DEFINITION_LINE {
                continue;
            }
            let line_no = idx + 1;
            let Some(pos) = reviewed
                .iter()
                .position(|site| site.path == rel && site.line == trimmed)
            else {
                errors.push(format!(
                    "{rel}:{line_no}: unreviewed `set_data_dir` occurrence: `{trimmed}` — \
                     review the new call for test isolation and add it to REVIEWED in \
                     tests/test_isolation.rs"
                ));
                continue;
            };

            let site = &reviewed[pos];
            matched_counts[pos] += 1;
            if matched_counts[pos] > site.count {
                errors.push(format!(
                    "{rel}:{line_no}: unexpected extra occurrence of reviewed line \
                     (expected {}, saw {}): `{trimmed}` — review the new call and \
                     update REVIEWED in tests/test_isolation.rs",
                    site.count, matched_counts[pos]
                ));
            }

            if !trimmed.starts_with("//") {
                let Some(expected) = site.fn_hash else {
                    errors.push(format!(
                        "{rel}:{line_no}: reviewed code line `{trimmed}` is missing `fn_hash` \
                         in REVIEWED"
                    ));
                    continue;
                };
                match enclosing_fn_fingerprint(&lines, idx) {
                    Ok((fn_header, actual)) if actual != expected => {
                        errors.push(format!(
                            "{rel}:{line_no}: `{fn_header}` has fingerprint 0x{actual:016x} \
                             (expected 0x{expected:016x}): the code around this reviewed call \
                             changed; review its isolation again, then update the fingerprint \
                             in REVIEWED"
                        ));
                    }
                    Ok(_) => {}
                    Err(reason) => {
                        errors.push(format!(
                            "{rel}:{line_no}: could not fingerprint enclosing function for \
                             `{trimmed}`: {reason}"
                        ));
                    }
                }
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
        let dir = root.join(sub);
        collect_rs_files(&dir, &mut paths).unwrap_or_else(|err| {
            panic!(
                "failed to enumerate Rust sources under {}: {err}",
                dir.display()
            )
        });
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
    let src = "\
#[test]
fn isolated() {
    if let Some(base) = std::env::var_os(\"TEST_DIR\") {
        grimoire_core::paths::set_data_dir(base.join(\"data\"));
    } else {
        spawn_child();
    }
}
";
    let lines: Vec<&str> = src.lines().collect();
    let (_, hash) = enclosing_fn_fingerprint(&lines, 3).unwrap();
    let files = [
        (
            DEFINITION_PATH,
            "pub fn set_data_dir(dir: PathBuf) {\n    let _ = dir;\n}\n",
        ),
        ("src/example.rs", src),
    ];
    let reviewed = [ReviewedSite {
        path: "src/example.rs",
        line: "grimoire_core::paths::set_data_dir(base.join(\"data\"));",
        count: 1,
        fn_hash: Some(hash),
    }];
    assert!(check_sources(&files, &reviewed).is_empty());
}

#[test]
fn reviewed_list_rejects_changed_enclosing_function() {
    let original = "\
fn with_isolated_data_dir() {
    if let Some(base) = std::env::var_os(\"TEST_DIR\") {
        grimoire_core::paths::set_data_dir(base.join(\"data\"));
    } else {
        spawn_child();
    }
}
";
    let orig_lines: Vec<&str> = original.lines().collect();
    let (_, orig_hash) = enclosing_fn_fingerprint(&orig_lines, 2).unwrap();

    // Remove the child-process spawn while leaving the setter line untouched.
    let weakened = "\
fn with_isolated_data_dir() {
    let base = tempfile::tempdir().unwrap();
    grimoire_core::paths::set_data_dir(base.join(\"data\"));
}
";
    let reviewed = [ReviewedSite {
        path: "src/example.rs",
        line: "grimoire_core::paths::set_data_dir(base.join(\"data\"));",
        count: 1,
        fn_hash: Some(orig_hash),
    }];

    let errors = check_sources(&[("src/example.rs", weakened)], &reviewed);
    assert_eq!(errors.len(), 1, "expected 1 error, got {errors:?}");
    assert!(errors[0].contains("src/example.rs:3:"));
    assert!(errors[0].contains("fn with_isolated_data_dir() {"));
    assert!(errors[0].contains(
        "the code around this reviewed call changed; review its isolation again, then update the fingerprint in REVIEWED"
    ));
}

#[test]
fn reviewed_list_fails_closed_when_function_end_is_missing() {
    let unclosed = "\
fn unclosed_helper() {
    grimoire_core::paths::set_data_dir(base.join(\"data\"));
";
    let reviewed = [ReviewedSite {
        path: "src/unclosed.rs",
        line: "grimoire_core::paths::set_data_dir(base.join(\"data\"));",
        count: 1,
        fn_hash: Some(0x1234_5678_9abc_def0),
    }];
    let errors = check_sources(&[("src/unclosed.rs", unclosed)], &reviewed);
    assert_eq!(errors.len(), 1, "expected 1 error, got {errors:?}");
    assert!(errors[0].contains("src/unclosed.rs:2:"));
    assert!(errors[0].contains("could not fingerprint enclosing function"));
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
        fn_hash: None,
    }];
    assert!(check_sources(&[("src/note.rs", src)], &reviewed).is_empty());
}

#[test]
fn reviewed_list_reports_stale_and_extra_entries() {
    let dup_src = "\
fn dup() {
    grimoire_core::paths::set_data_dir(base.join(\"data\"));
    grimoire_core::paths::set_data_dir(base.join(\"data\"));
}
";
    let dup_lines: Vec<&str> = dup_src.lines().collect();
    let (_, dup_hash) = enclosing_fn_fingerprint(&dup_lines, 1).unwrap();
    let reviewed = [ReviewedSite {
        path: "src/example.rs",
        line: "grimoire_core::paths::set_data_dir(base.join(\"data\"));",
        count: 1,
        fn_hash: Some(dup_hash),
    }];

    // Missing occurrence -> stale entry reported.
    let stale = check_sources(&[("src/example.rs", "fn clean() {}\n")], &reviewed);
    assert_eq!(stale.len(), 1, "expected 1 stale error, got {stale:?}");
    assert!(stale[0].contains("stale REVIEWED entry"));
    assert!(stale[0].contains("src/example.rs"));

    // Duplicate occurrence beyond reviewed count -> extra occurrence reported with line number.
    let extra = check_sources(&[("src/example.rs", dup_src)], &reviewed);
    assert_eq!(extra.len(), 1, "expected 1 extra error, got {extra:?}");
    assert!(extra[0].contains("src/example.rs:3:"));
    assert!(extra[0].contains("unexpected extra occurrence"));
}

#[test]
fn rc36_cr214_058() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("missing_subdir");
    let mut out = Vec::new();
    let err = collect_rs_files(&missing, &mut out).unwrap_err();
    assert!(err.contains(&missing.display().to_string()), "got: {err}");

    let err = collect_rs_entries(
        tmp.path(),
        [Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "simulated entry error",
        ))],
        &mut out,
    )
    .unwrap_err();
    assert!(
        err.contains(&tmp.path().display().to_string()),
        "got: {err}"
    );
    assert!(err.contains("simulated entry error"), "got: {err}");
}
