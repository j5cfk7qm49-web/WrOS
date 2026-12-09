//! Where things live on disk, for the parts of Grimoire that have no terminal.
//!
//! Split out of `main.rs` when the core became its own crate, so the library
//! and every front end that uses it agree on one answer.

use std::path::PathBuf;

/// The user's home folder. `$HOME` on macOS and Linux; on Windows, where
/// `HOME` usually isn't set at all, the profile folder (`C:\Users\name`).
/// On Android there is no home in that sense: the app passes its own base
/// directory instead, so nothing here assumes this path is writable.
pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

static DATA_DIR: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Where Grimoire keeps things of its own that don't belong in a book and
/// don't travel with it — per machine. The platform's usual place:
/// `$XDG_DATA_HOME/grimoire` or `~/.local/share/grimoire` on Linux,
/// `~/Library/Application Support/grimoire` on macOS, `%APPDATA%\grimoire` on
/// Windows. A front end with its own idea (the phone) sets it with
/// [`set_data_dir`], and so do tests.
pub fn data_dir() -> PathBuf {
    if let Some(d) = DATA_DIR.read().ok().and_then(|d| d.clone()) {
        return d;
    }
    if cfg!(target_os = "macos") {
        return home().join("Library/Application Support/grimoire");
    }
    if cfg!(windows)
        && let Some(app) = std::env::var_os("APPDATA")
    {
        return PathBuf::from(app).join("grimoire");
    }
    match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Some(x) => PathBuf::from(x).join("grimoire"),
        None => home().join(".local/share/grimoire"),
    }
}

/// Use `dir` for [`data_dir`] from now on.
pub fn set_data_dir(dir: PathBuf) {
    #[cfg(test)]
    let mut conflict = None;
    if let Ok(mut d) = DATA_DIR.write() {
        #[cfg(test)]
        if let Some(prev) = d.as_ref()
            && prev != &dir
        {
            conflict = Some(prev.clone());
        } else {
            *d = Some(dir.clone());
        }
        #[cfg(not(test))]
        {
            *d = Some(dir);
        }
    }
    #[cfg(test)]
    if let Some(prev) = conflict {
        panic!(
            "paths::set_data_dir cannot redirect the shared test data folder \
             within one process (was {}, got {}); run the test in an isolated child process",
            prev.display(),
            dir.display(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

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
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        assert!(
            root.join("crates/grimoire-core/src/paths.rs").is_file(),
            "expected workspace root at {}",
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
            if rel == "crates/grimoire-core/src/paths.rs" {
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

    #[test]
    fn set_data_dir_rejects_redirecting_to_another_folder_in_tests() {
        const TEST_DIR: &str = "GRIMOIRE_PATHS_GUARD_TEST_DIR";
        let Some(base) = std::env::var_os(TEST_DIR) else {
            let base = tempfile::tempdir().unwrap();
            let (_, module) = module_path!().split_once("::").unwrap();
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    &format!(
                        "{module}::set_data_dir_rejects_redirecting_to_another_folder_in_tests"
                    ),
                    "--nocapture",
                ])
                .env(TEST_DIR, base.path())
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&result.stdout);
            assert!(
                result.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{}",
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        };
        let base = PathBuf::from(base);
        let first = base.join("first");
        let second = base.join("second");
        set_data_dir(first.clone());
        assert_eq!(data_dir(), first);
        // Repeating the same directory is allowed (as sessions::tests::temp_dir does).
        set_data_dir(first.clone());
        assert_eq!(data_dir(), first);
        // Redirecting to a different directory within one test process must fail.
        let redirected = std::panic::catch_unwind(|| set_data_dir(second));
        assert!(redirected.is_err());
        assert_eq!(data_dir(), first);
    }
}
