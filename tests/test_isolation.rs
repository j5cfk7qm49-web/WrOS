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

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Skip a raw string literal starting at `i` (pointing at `r` in `r"..."` or `r#"..."#`).
/// Returns the byte index right after the closing delimiter, or `None` if not a raw string.
fn skip_raw_string(bytes: &[u8], i: usize) -> Option<usize> {
    if bytes.get(i) != Some(&b'r') {
        return None;
    }
    let mut j = i + 1;
    let mut hashes = 0usize;
    while bytes.get(j) == Some(&b'#') {
        hashes += 1;
        j += 1;
    }
    if bytes.get(j) != Some(&b'"') {
        return None;
    }
    j += 1;
    while j < bytes.len() {
        if bytes[j] == b'"' {
            let mut k = j + 1;
            let mut matched = 0;
            while matched < hashes && bytes.get(k) == Some(&b'#') {
                matched += 1;
                k += 1;
            }
            if matched == hashes {
                return Some(k);
            }
        }
        j += 1;
    }
    Some(bytes.len())
}

/// Skip a Rust char literal starting at `i` (pointing at `'`), returning the index
/// right after the closing `'`, or `None` if this is a lifetime (e.g. `'a`).
fn skip_char_literal(bytes: &[u8], i: usize) -> Option<usize> {
    if bytes.get(i) != Some(&b'\'') {
        return None;
    }
    if bytes.get(i + 1) == Some(&b'\\') {
        let mut j = i + 2;
        if j < bytes.len() {
            j += 1;
        }
        while j < bytes.len() && bytes[j] != b'\'' && bytes[j] != b'\n' {
            j += 1;
        }
        return (bytes.get(j) == Some(&b'\'')).then_some(j + 1);
    }
    // Single UTF-8 scalar followed by closing `'`.
    let rest = std::str::from_utf8(&bytes[i + 1..]).ok()?;
    let ch = rest.chars().next()?;
    if ch == '\'' || ch == '\n' {
        return None;
    }
    let close = i + 1 + ch.len_utf8();
    (bytes.get(close) == Some(&b'\'')).then_some(close + 1)
}

/// Scan `source` outside comments and string/char literals to collect:
/// - every `fn <ident> ... { ... }` body byte span `(open_brace, close_brace_exclusive)`
/// - every `set_data_dir(` call site `(byte_offset, one_based_line)`
struct Scan {
    fn_bodies: Vec<(usize, usize)>,
    calls: Vec<(usize, usize)>,
}

fn scan_functions_and_calls(source: &str) -> Scan {
    let bytes = source.as_bytes();
    let mut fn_bodies = Vec::new();
    let mut calls = Vec::new();

    // Each open `{` pushes `Some(open_pos)` if it opened a `fn` body, else `None`.
    let mut brace_stack: Vec<Option<usize>> = Vec::new();
    // Waiting for the `{` of a `fn <ident>` header at the current brace depth.
    let mut awaiting_fn_body: Option<(usize, usize, usize)> = None; // (brace_depth, paren_depth, bracket_depth)

    let mut i = 0usize;
    let mut line = 1usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        // Line comment.
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Nested block comment.
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'\n' {
                    line += 1;
                    i += 1;
                } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        // Raw string literal (`r"..."`, `r#"..."#`, `br"..."`).
        if b == b'r'
            && (i == 0
                || !is_ident_byte(bytes[i - 1])
                || (bytes[i - 1] == b'b' && (i == 1 || !is_ident_byte(bytes[i - 2]))))
            && let Some(end) = skip_raw_string(bytes, i)
        {
            line += bytes[i..end].iter().filter(|&&c| c == b'\n').count();
            i = end;
            continue;
        }
        // Normal string literal.
        if b == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    if bytes.get(i + 1) == Some(&b'\n') {
                        line += 1;
                    }
                    i = (i + 2).min(bytes.len());
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    if bytes[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
            }
            continue;
        }
        // Char literal (not a lifetime).
        if b == b'\''
            && let Some(end) = skip_char_literal(bytes, i)
        {
            i = end;
            continue;
        }

        // Track `fn <ident>` headers (not `fn(...)` function-pointer types).
        if b == b'f'
            && bytes.get(i + 1) == Some(&b'n')
            && (i == 0 || !is_ident_byte(bytes[i - 1]))
            && bytes.get(i + 2).is_none_or(|&c| !is_ident_byte(c))
        {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if bytes
                .get(j)
                .is_some_and(|&c| c.is_ascii_alphabetic() || c == b'_')
            {
                awaiting_fn_body = Some((brace_stack.len(), 0, 0));
            }
            i += 2;
            continue;
        }

        // Track `set_data_dir(` calls (excluding `fn set_data_dir(` definitions).
        const NEEDLE: &[u8] = b"set_data_dir(";
        if bytes[i..].starts_with(NEEDLE) && (i == 0 || !is_ident_byte(bytes[i - 1])) {
            let is_def = awaiting_fn_body.is_some()
                && bytes[..i]
                    .iter()
                    .rev()
                    .skip_while(|&&c| c.is_ascii_whitespace())
                    .take(2)
                    .eq(b"nf".iter());
            if !is_def {
                calls.push((i, line));
            }
            i += NEEDLE.len();
            continue;
        }

        match b {
            b'(' => {
                if let Some((_, p, _)) = &mut awaiting_fn_body {
                    *p += 1;
                }
            }
            b')' => {
                if let Some((_, p, _)) = &mut awaiting_fn_body {
                    *p = p.saturating_sub(1);
                }
            }
            b'[' => {
                if let Some((_, _, br)) = &mut awaiting_fn_body {
                    *br += 1;
                }
            }
            b']' => {
                if let Some((_, _, br)) = &mut awaiting_fn_body {
                    *br = br.saturating_sub(1);
                }
            }
            b';' => {
                if let Some((depth, 0, 0)) = awaiting_fn_body
                    && brace_stack.len() == depth
                {
                    awaiting_fn_body = None;
                }
            }
            b'{' => {
                let starts_fn = if let Some((depth, 0, 0)) = awaiting_fn_body
                    && brace_stack.len() == depth
                {
                    awaiting_fn_body = None;
                    Some(i)
                } else {
                    None
                };
                brace_stack.push(starts_fn);
            }
            b'}' => {
                if let Some(Some(open_pos)) = brace_stack.pop() {
                    fn_bodies.push((open_pos, i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }

    Scan { fn_bodies, calls }
}

fn unisolated_set_data_dir_lines(source: &str) -> Vec<usize> {
    let Scan { fn_bodies, calls } = scan_functions_and_calls(source);
    let mut bad = Vec::new();
    for (pos, line) in calls {
        // Find the innermost enclosing `fn` body containing this `set_data_dir(` call.
        let enclosing = fn_bodies
            .iter()
            .filter(|&&(start, end)| start <= pos && pos < end)
            .min_by_key(|&&(start, end)| end - start);
        let isolated = enclosing.is_some_and(|&(start, end)| {
            let body = &source[start..end];
            body.contains("var_os(")
                && body.contains("current_exe(")
                && body.contains("\"--exact\"")
        });
        if !isolated {
            bad.push(line);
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

#[test]
fn isolation_guard_rejects_unisolated_test_adjacent_to_isolated_test() {
    let adjacent = r#"
#[test]
fn bad_before() {
    grimoire_core::paths::set_data_dir(std::env::temp_dir().join("leak-before"));
}
#[test]
fn good_middle() {
    let _brace_in_str = "}"; // }
    if let Some(base) = std::env::var_os("TEST_DIR") {
        grimoire_core::paths::set_data_dir(PathBuf::from(base).join("data"));
    } else {
        let _ = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "mod::good_middle"])
            .output();
    }
}
#[test]
fn bad_after() {
    grimoire_core::paths::set_data_dir(std::env::temp_dir().join("leak-after"));
}
"#;
    assert_eq!(unisolated_set_data_dir_lines(adjacent), vec![4, 19]);
}
