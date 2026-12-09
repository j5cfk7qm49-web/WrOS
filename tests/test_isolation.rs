//! Source-level guard ensuring tests that call `paths::set_data_dir` run in an
//! isolated child process rather than mutating the shared test process's data
//! folder.

use std::fs;
use std::path::{Path, PathBuf};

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

fn unisolated_set_data_dir_lines(source: &str) -> Vec<usize> {
    let lines: Vec<&str> = source.lines().collect();
    let mut bad = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        if !code.contains("set_data_dir(") || code.contains("fn set_data_dir(") {
            continue;
        }
        let start = idx.saturating_sub(35);
        let end = (idx + 35).min(lines.len().saturating_sub(1));
        let window = lines[start..=end].join("\n");
        let isolated = window.contains("var_os(")
            && window.contains("current_exe(")
            && window.contains("\"--exact\"");
        if !isolated {
            bad.push(idx + 1);
        }
    }
    bad
}

#[test]
fn set_data_dir_calls_in_tests_are_isolated() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(
        root.join("crates/grimoire-core/src/paths.rs").is_file(),
        "expected repository root at {}",
        root.display()
    );

    let mut files = Vec::new();
    for sub in ["src", "crates", "tests"] {
        collect_rs_files(&root.join(sub), &mut files);
    }
    files.sort();

    let mut violations = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if rel == "crates/grimoire-core/src/paths.rs" || rel == "tests/test_isolation.rs" {
            continue;
        }
        let source = fs::read_to_string(&path).unwrap();
        let bad = unisolated_set_data_dir_lines(&source);
        if rel == "crates/grimoire-core/src/sessions.rs" {
            // sessions::tests::temp_dir is #[cfg(test)] in grimoire-core only,
            // always writes the same per-PID temp folder, and never deletes it.
            // Any second unisolated call in sessions.rs still fails.
            assert!(
                bad.len() <= 1,
                "{rel} has unexpected unisolated set_data_dir calls on lines {bad:?}"
            );
            continue;
        }
        for line in bad {
            violations.push(format!("{rel}:{line}"));
        }
    }
    assert!(
        violations.is_empty(),
        "unisolated paths::set_data_dir calls in workspace (run tests that set \
         data_dir in an isolated child process with var_os + current_exe + --exact): \
         {violations:?}"
    );
}

#[test]
fn isolation_guard_rejects_unisolated_call_and_accepts_child_process_pattern() {
    let unisolated = r#"
#[test]
fn bad_test() {
    let base = tempfile::tempdir().unwrap();
    grimoire_core::paths::set_data_dir(base.path().join("data"));
}
"#;
    assert_eq!(unisolated_set_data_dir_lines(unisolated), vec![5]);

    let isolated = r#"
#[test]
fn good_test() {
    if let Some(base) = std::env::var_os("TEST_DIR") {
        grimoire_core::paths::set_data_dir(PathBuf::from(base).join("data"));
    } else {
        let _ = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "mod::good_test"])
            .output();
    }
}
"#;
    assert!(unisolated_set_data_dir_lines(isolated).is_empty());
}
