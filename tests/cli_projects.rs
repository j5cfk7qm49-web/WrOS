#[cfg(unix)]
#[test]
fn suggested_commands_pass_one_absolute_path_to_the_shell() {
    use std::{fs, process::Command};
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    fs::write(home.join("The Long Night.md"), "# One\nHello.\n").unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_grimoire"))
            .args(args)
            .current_dir(home)
            .env("HOME", home)
            .env("XDG_DATA_HOME", home.join("data"))
            .output()
            .unwrap()
    };
    for args in [
        &["new", "The Writer's $Project"][..],
        &["copy", "The Writer's $Project"],
        &["import", "The Long Night.md"],
    ] {
        let result = cli(args);
        assert!(result.status.success(), "{:?}", result.stderr);
        let output = String::from_utf8(result.stdout).unwrap();
        let command = output
            .lines()
            .last()
            .unwrap()
            .split_once("  grimoire ")
            .unwrap()
            .1;
        let checked = Command::new("sh")
            .args([
                "-c",
                &format!("set -- {command}\ntest \"$#\" = 1 && test -e \"$1\" && printf %s \"$1\""),
            ])
            .current_dir("/")
            .output()
            .unwrap();
        assert!(checked.status.success(), "{command}");
        if args[0] == "import" {
            assert!(
                std::path::Path::new(std::str::from_utf8(&checked.stdout).unwrap())
                    .starts_with(home)
            );
        }
    }
    for (args, diagnostic) in [
        (
            &["new", "one", "extra"][..],
            "new takes one project folder",
        ),
        (
            &["copy", "one", "extra"],
            "usage: grimoire copy [project folder]",
        ),
        (
            &["import", "The Long Night.md", "one", "extra"],
            "import takes a draft and one project folder",
        ),
        (&["one", "extra"], "give one project folder or copy to open"),
    ] {
        let result = cli(args);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success(), "{args:?}: {stderr}");
        assert!(stderr.contains(diagnostic), "{args:?}: {stderr}");
    }
}

/// `grimoire export | head -1`: nobody reads the rest of what it says, and
/// the files are all made just the same.
#[test]
fn a_command_finishes_when_nobody_reads_what_it_says() {
    use std::process::{Command, Stdio};
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let book = home.join("book");
    std::fs::create_dir_all(book.join("manuscript")).unwrap();
    std::fs::write(book.join("manuscript/01-Scene.md"), "She took the lamp.").unwrap();
    let closed = || {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        Stdio::from(writer)
    };
    let export = ["export", "--epub", "--docx", "--markdown"];
    for errors_too in [false, true] {
        for args in [
            &["--help"][..],
            &["where"],
            &["compile"],
            &["index"],
            &export,
        ] {
            let child = Command::new(env!("CARGO_BIN_EXE_grimoire"))
                .args(args)
                .current_dir(&book)
                .env("HOME", home)
                .env("XDG_DATA_HOME", home.join("data"))
                .env("USERPROFILE", home)
                .stdin(Stdio::null())
                .stdout(closed())
                .stderr(if errors_too { closed() } else { Stdio::piped() })
                .spawn()
                .unwrap();
            let end = child.wait_with_output().unwrap();
            let said = String::from_utf8_lossy(&end.stderr);
            assert!(end.status.success(), "{args:?} {}: {said}", end.status);
            assert!(!said.contains("panicked"), "{args:?}: {said}");
        }
        let made = std::fs::read_dir(book.join("exports")).unwrap().count();
        assert_eq!(made, 3, "a Word file, an ebook and a Markdown file");
        std::fs::remove_dir_all(book.join("exports")).unwrap();
    }
}

/// A name from a very old disk isn't text to this system: said, and no crash.
#[cfg(target_os = "linux")]
#[test]
fn a_name_that_cant_be_read_is_told() {
    use std::os::unix::ffi::OsStrExt;
    for args in [&[&b"import"[..], b"Caf\xe9.md"][..], &[b"Caf\xe9"]] {
        let result = std::process::Command::new(env!("CARGO_BIN_EXE_grimoire"))
            .args(args.iter().map(|a| std::ffi::OsStr::from_bytes(a)))
            .env("HOME", std::env::temp_dir())
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success());
        assert!(said.contains("can't be read: Caf"), "{said}");
        assert!(!said.contains("panicked"), "{said}");
    }
}
