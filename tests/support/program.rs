//! A stand-in program for a test to run.
#![cfg(test)]

use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

/// Writes `script` to `path` and makes it a program, ready to run at once.
///
/// A shell writes it, not this process. Another test's thread can be starting a program at the
/// same moment, and for an instant that program has every file this process has open. If the
/// script were one of them, running it would fail with "Text file busy".
pub fn write(path: &Path, script: &str) {
    let mut shell = Command::new("/bin/sh")
        .args(["-c", "cat >\"$1\" && chmod 700 \"$1\"", "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = shell.stdin.take().unwrap();
    input.write_all(script.as_bytes()).unwrap();
    drop(input);
    assert!(shell.wait().unwrap().success(), "{}", path.display());
}
