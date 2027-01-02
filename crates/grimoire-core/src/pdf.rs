//! PDF. WrOS brings Typst along, and every PDF is made with it.
//!
//! Where there's no Typst, by way of LibreOffice: the manuscript DOCX converted headless, so the
//! PDF is page for page what an agent would see opening the Word file.
//!
//! A PDF writer of our own would be a second typesetter to keep in step with
//! the DOCX; LibreOffice already lays the DOCX out, and is free on every
//! system. Found on PATH (`soffice`, `libreoffice`), in the usual install
//! places on macOS and Windows, or as the Flatpak
//! (`org.libreoffice.LibreOffice`). When none is there, [`find`] says so and
//! the caller says how to get it — never a silent nothing.

use crate::export::Pictures;
use crate::export_print::Face;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// How to reach LibreOffice on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Office {
    /// An `soffice` binary.
    Binary(PathBuf),
    /// The Flatpak, run as `flatpak run <id>` — its own command is
    /// `libreoffice`, which takes soffice's arguments.
    Flatpak,
}

const FLATPAK_ID: &str = "org.libreoffice.LibreOffice";

/// What to tell someone who has no LibreOffice.
pub const HOW_TO_GET: &str = "PDF needs LibreOffice (free): libreoffice.org, or `flatpak install flathub org.libreoffice.LibreOffice`";

fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

fn typst_paths() -> Option<(PathBuf, PathBuf)> {
    // Named when it is run, or when it was built, or found.
    let command = match std::env::var_os("WROS_TYPST").map(PathBuf::from) {
        Some(named) => named.is_file().then_some(named),
        None => option_env!("WROS_TYPST")
            .map(PathBuf::from)
            .or_else(|| on_path(if cfg!(windows) { "typst.exe" } else { "typst" })),
    }?;
    let font_dir = option_env!("WROS_MLA_FONT_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("WROS_MLA_FONT_DIR").map(PathBuf::from))?;
    font_dir
        .join("LiberationSerif-Regular.ttf")
        .is_file()
        .then_some((std::path::absolute(command).ok()?, font_dir))
}

pub fn has_typst() -> bool {
    typst_paths().is_some()
}

/// A PDF that LibreOffice made, and the one that stepped aside for it because
/// somebody worked in it.
#[derive(Debug)]
pub struct Made {
    pub file: PathBuf,
    pub kept: Option<PathBuf>,
}

/// Compile a generated MLA layout with the pinned fonts and publish it atomically.
/// The answer is that of [`print`].
pub fn typst(layout: &str, pictures: &Pictures, output: &Path) -> Result<Option<PathBuf>> {
    compile(layout, pictures, output, true)
}

/// Print a manuscript or a paperback. Any font on this computer will do, and
/// Typst brings one for books. What was at `output` steps aside if somebody
/// worked in it: the answer is its new place.
pub fn print(document: &str, pictures: &Pictures, output: &Path) -> Result<Option<PathBuf>> {
    compile(document, pictures, output, false)
}

/// The font a book asks for, or the nearest there is.
pub fn face(wanted: &str) -> Face {
    static FAMILIES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let here = FAMILIES.get_or_init(|| families().unwrap_or_default());
    nearest(wanted, here)
}

fn families() -> Result<Vec<String>> {
    use std::io::{Read, Seek};
    let (command, fonts) = typst_paths().context("Typst is unavailable")?;
    let mut output = tempfile::tempfile()?;
    let child = Command::new(command)
        .arg("fonts")
        .arg("--font-path")
        .arg(fonts)
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .spawn()?;
    let patience = Duration::from_secs(30);
    #[cfg(test)]
    let patience = if std::env::var_os("R5_FONT_QUERY").is_some() {
        Duration::ZERO
    } else {
        patience
    };
    if !wait(child, patience)?.success() {
        bail!("Typst couldn't list the fonts");
    }
    output.rewind()?;
    let mut names = String::new();
    output.take(1024 * 1024).read_to_string(&mut names)?;
    Ok(names.lines().map(|line| line.trim().to_string()).collect())
}

fn wait(mut child: Child, patience: Duration) -> Result<ExitStatus> {
    let started = Instant::now();
    let result = loop {
        if started.elapsed() >= patience {
            break Err(anyhow::anyhow!(
                "Typst took longer than {} seconds",
                patience.as_secs()
            ));
        }
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
            Err(error) => break Err(error.into()),
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    result
}

fn nearest(wanted: &str, here: &[String]) -> Face {
    let like = match wanted.trim().to_lowercase().as_str() {
        "garamond" => "EB Garamond",
        "times" | "times new roman" => "Liberation Serif",
        "courier" | "courier new" => "Liberation Mono",
        "arial" | "helvetica" => "Liberation Sans",
        _ => BOOK_FACE,
    };
    let family = [wanted.trim(), like]
        .iter()
        .find_map(|name| here.iter().find(|h| h.eq_ignore_ascii_case(name)))
        .map_or(BOOK_FACE, String::as_str)
        .to_string();
    Face {
        small_caps: matches!(family.as_str(), BOOK_FACE | "EB Garamond"),
        family,
    }
}

/// The book font inside Typst.
const BOOK_FACE: &str = "Libertinus Serif";

fn compile(
    layout: &str,
    pictures: &Pictures,
    output: &Path,
    paper: bool,
) -> Result<Option<PathBuf>> {
    let (command, fonts) = typst_paths().context("a PDF needs Typst and Liberation Serif")?;
    let stage = tempfile::tempdir().context("Creating a private PDF staging directory")?;
    let input = stage.path().join("paper.typ");
    let result = stage.path().join("paper.pdf");
    let trouble = stage.path().join("trouble.txt");
    std::fs::write(&input, layout)?;
    pictures.put_beside(layout, stage.path())?;
    // A long book takes a small laptop a while.
    let patience = Duration::from_secs(if paper { 45 } else { 300 });
    let child = Command::new(command)
        .current_dir(stage.path())
        .arg("compile")
        .args(
            ["--ignore-system-fonts", "--ignore-embedded-fonts"]
                .iter()
                .filter(|_| paper),
        )
        .arg("--font-path")
        .arg(fonts)
        .arg(&input)
        .arg(&result)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&trouble)?)
        .spawn()
        .context("Starting Typst")?;
    let status = wait(child, patience)?;
    let said = std::fs::read(&trouble).unwrap_or_default();
    let said = String::from_utf8_lossy(&said);
    if !status.success() {
        match said.lines().find(|l| l.starts_with("error")) {
            Some(why) => bail!("Typst couldn't lay it out ({why})"),
            None => bail!("Typst couldn't lay it out"),
        }
    }
    let missing = left_out(&said);
    if let Some(why) = missing {
        bail!("some of your words would be missing from it, so it wasn't made ({why})");
    }
    let bytes = std::fs::read(&result).context("Reading the rendered PDF")?;
    if !bytes.starts_with(b"%PDF-") {
        bail!("Typst didn't write a PDF");
    }
    crate::made::put(crate::made::book_of(output), output, &bytes)
}

/// Typst prints a page without what it can't put there, and only warns. Below
/// a warning it shows the line of the book that it's about.
fn left_out(said: &str) -> Option<&str> {
    said.lines()
        .find(|l| l.starts_with("warning") && l.contains("was ignored"))
}

/// LibreOffice, if this machine has it.
pub fn find() -> Option<Office> {
    for name in ["soffice", "libreoffice", "soffice.exe"] {
        if let Some(p) = on_path(name) {
            return Some(Office::Binary(p));
        }
    }
    let fixed = [
        "/Applications/LibreOffice.app/Contents/MacOS/soffice",
        "C:\\Program Files\\LibreOffice\\program\\soffice.exe",
        "C:\\Program Files (x86)\\LibreOffice\\program\\soffice.exe",
    ];
    if let Some(p) = fixed.iter().map(PathBuf::from).find(|p| p.is_file()) {
        return Some(Office::Binary(p));
    }
    let flatpak_installed = on_path("flatpak").is_some()
        && Command::new("flatpak")
            .args(["info", FLATPAK_ID])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    flatpak_installed.then_some(Office::Flatpak)
}

/// Convert `docx` to a PDF beside it. Runs
/// LibreOffice with a profile of its own, so an open LibreOffice window (or a
/// locked profile) can't make the conversion quietly do nothing.
///
/// The Flatpak sees the home folder but not everything else (not `/tmp`, not
/// every mounted drive), so for it the DOCX goes through a folder in the
/// cache and the PDF is copied back beside the original.
pub fn convert(office: &Office, docx: &Path) -> Result<Made> {
    if *office == Office::Flatpak {
        let stage = crate::paths::home()
            .join(".cache")
            .join("grimoire")
            .join(format!("pdf-{}", std::process::id()));
        std::fs::create_dir_all(&stage).with_context(|| format!("creating {}", stage.display()))?;
        let name = docx.file_name().context("the manuscript has no name")?;
        let staged = stage.join(name);
        let result = std::fs::copy(docx, &staged)
            .with_context(|| format!("copying to {}", staged.display()))
            .and_then(|_| convert_here(office, &staged))
            .and_then(|made| {
                let out = docx.with_extension("pdf");
                let bytes = std::fs::read(&made).context("reading the PDF")?;
                let kept = crate::made::put(crate::made::book_of(&out), &out, &bytes)?;
                Ok(Made { file: out, kept })
            });
        let _ = std::fs::remove_dir_all(&stage);
        return result;
    }
    let dir = tempfile::tempdir()?;
    let staged = dir
        .path()
        .join(docx.file_name().context("the manuscript has no name")?);
    std::fs::copy(docx, &staged)?;
    let made = convert_here(office, &staged)?;
    let out = docx.with_extension("pdf");
    let kept = crate::made::put(crate::made::book_of(&out), &out, &std::fs::read(made)?)?;
    Ok(Made { file: out, kept })
}

/// `path` as a file URL on every system: file:///tmp/… and file:///C:/Users/….
/// What LibreOffice takes for the profile it runs with.
pub(crate) fn file_url(path: &Path) -> String {
    let slashed = path.to_string_lossy().replace('\\', "/");
    if slashed.starts_with('/') {
        format!("file://{slashed}")
    } else {
        format!("file:///{slashed}")
    }
}

/// [`convert`], with the PDF written in the DOCX's own folder.
fn convert_here(office: &Office, docx: &Path) -> Result<PathBuf> {
    let dir = docx
        .parent()
        .context("the manuscript has no folder to put the PDF in")?;
    let stem = docx
        .file_stem()
        .context("the manuscript has no name")?
        .to_string_lossy()
        .to_string();
    let out = dir.join(format!("{stem}.pdf"));
    let profile = std::env::temp_dir().join(format!("grimoire-lo-{}", std::process::id()));
    let profile_url = file_url(&profile);
    let mut cmd = match office {
        Office::Binary(p) => Command::new(p),
        Office::Flatpak => {
            let mut c = Command::new("flatpak");
            c.args(["run", FLATPAK_ID]);
            c
        }
    };
    cmd.arg(format!("-env:UserInstallation={profile_url}"))
        .args([
            "--headless",
            "--norestore",
            "--convert-to",
            "pdf",
            "--outdir",
        ])
        .arg(dir)
        .arg(docx);
    let before = std::fs::metadata(&out).and_then(|m| m.modified()).ok();
    let result = cmd.output().context("couldn't start LibreOffice")?;
    let _ = std::fs::remove_dir_all(&profile);
    let after = std::fs::metadata(&out).and_then(|m| m.modified()).ok();
    if !result.status.success() || after.is_none() || after == before {
        let why = String::from_utf8_lossy(&result.stderr);
        let why = why
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("");
        bail!(
            "LibreOffice didn't write the PDF{}",
            if why.is_empty() {
                String::new()
            } else {
                format!(" ({why})")
            }
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r6_text_the_release_diagnostic_detects_dropped_content() {
        let lost = "warning: some text was ignored";
        assert_eq!(left_out(&format!("warning: unrelated\n{lost}")), Some(lost));
        assert_eq!(left_out("warning: unrelated"), None);
        // The writer's own words, in the line that Typst shows with a warning.
        let shown = "warning: unknown font family: missing\n  1 │ #\"It was ignored.\"";
        assert_eq!(left_out(shown), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r5_text_a_stalled_font_query_falls_back() {
        use std::os::unix::fs::PermissionsExt;
        if std::env::var_os("R5_FONT_QUERY").is_some() {
            assert!(has_typst(), "the fixture must be used by font discovery");
            assert_eq!(face("Caslon").family, BOOK_FACE);
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("typst-fixture");
        std::fs::write(d.path().join("LiberationSerif-Regular.ttf"), []).unwrap();
        std::fs::write(
            &bin,
            "#!/bin/sh\n[ \"$1\" = fonts ] || exit 1\nsleep 1\nprintf 'Caslon\\n'\n",
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        let run = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "pdf::tests::r5_text_a_stalled_font_query_falls_back",
            ])
            .env("R5_FONT_QUERY", "1")
            .env("WROS_TYPST", bin)
            .env("WROS_MLA_FONT_DIR", d.path())
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stdout)
        );
    }

    #[cfg(unix)]
    #[test]
    fn r3_late_edit() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("convert");
        let dir = d.path().join("exports");
        std::fs::create_dir(&dir).unwrap();
        let doc = dir.join("tide.docx");
        std::fs::write(&doc, "draft").unwrap();
        std::fs::write(
            &bin,
            r#"#!/bin/sh
for last do :; done
echo generated > "${last%.docx}.pdf"
if test ! -f "$0.done"; then
  echo annotated > "$(dirname "$0")/exports/tide.pdf"
  touch "$0.done"
fi
"#,
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        for _ in 0..2 {
            convert(&Office::Binary(bin.clone()), &doc).unwrap();
        }
        assert!(
            std::fs::read_dir(dir)
                .unwrap()
                .flatten()
                .any(|f| std::fs::read(f.path()).is_ok_and(|b| b == b"annotated\n"))
        );
    }

    #[test]
    fn r3_text_override() {
        if std::env::var_os("R3_OVERRIDE").is_some() {
            assert!(typst_paths().unwrap().0.is_absolute());
            return;
        }
        let d = tempfile::tempdir().unwrap();
        for name in ["tool", "LiberationSerif-Regular.ttf"] {
            std::fs::write(d.path().join(name), "").unwrap();
        }
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("r3_text_override")
            .current_dir(d.path())
            .env("R3_OVERRIDE", "1")
            .env("WROS_TYPST", "./tool")
            .env("WROS_MLA_FONT_DIR", d.path())
            .status()
            .unwrap();
        assert!(run.success());
    }

    #[test]
    fn a_pdf_that_would_miss_some_words_is_not_made() {
        if !has_typst() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let exports = dir.path().join("exports");
        std::fs::create_dir(&exports).unwrap();
        let pdf = exports.join("book.pdf");
        let lost = "#par[Kept. #block[Lost.]]";
        let why = print(lost, &Pictures::default(), &pdf).unwrap_err();
        assert!(why.to_string().contains("words would be missing"), "{why}");
        assert!(!pdf.exists());
        print("Kept. #block[Kept too.]", &Pictures::default(), &pdf).unwrap();
        assert!(pdf.is_file());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn r7_text_pdf_publication_distinguishes_warnings_from_missing_words() {
        use std::os::unix::fs::PermissionsExt;
        if let Some(dir) = std::env::var_os("R7_PDF_DIAGNOSTICS") {
            let exports = PathBuf::from(dir).join("exports");
            std::fs::create_dir(&exports).unwrap();
            let pdf = exports.join("draft.pdf");
            let missing = print("missing", &Pictures::default(), &pdf).unwrap_err();
            assert!(
                missing.to_string().contains("words would be missing"),
                "{missing}"
            );
            assert!(!pdf.exists());
            print("complete", &Pictures::default(), &pdf).unwrap();
            assert_eq!(std::fs::read(pdf).unwrap(), b"%PDF-example");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("typst-fixture");
        std::fs::write(dir.path().join("LiberationSerif-Regular.ttf"), []).unwrap();
        std::fs::write(
            &bin,
            r#"#!/bin/sh
if grep -qx missing "$4"; then
    printf '%s\n' 'warning: this content was ignored' >&2
else
    printf '%s\n' 'warning: using another font' >&2
fi
printf '%%PDF-example' > "$5"
"#,
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        let run = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "pdf::tests::r7_text_pdf_publication_distinguishes_warnings_from_missing_words",
            ])
            .env("R7_PDF_DIAGNOSTICS", dir.path())
            .env("WROS_TYPST", bin)
            .env("WROS_MLA_FONT_DIR", dir.path())
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stdout)
        );
    }

    #[test]
    fn a_font_that_is_not_here_is_replaced_by_the_nearest() {
        let here: Vec<String> = ["Libertinus Serif", "Liberation Serif", "Caslon"]
            .map(String::from)
            .into();
        let of = |wanted: &str| nearest(wanted, &here).family;
        assert_eq!(of("caslon"), "Caslon");
        assert_eq!(of("Times New Roman"), "Liberation Serif");
        assert_eq!(of("Garamond"), "Libertinus Serif");
        assert_eq!(of(""), "Libertinus Serif");
        assert!(nearest("Garamond", &here).small_caps);
        assert!(!nearest("Caslon", &here).small_caps);
    }

    #[test]
    fn the_profile_url_is_a_file_url_on_every_system() {
        assert_eq!(
            file_url(Path::new("/tmp/grimoire-lo-1/profile")),
            "file:///tmp/grimoire-lo-1/profile"
        );
        assert_eq!(
            file_url(Path::new("C:\\Users\\ada\\AppData\\Local\\Temp\\profile")),
            "file:///C:/Users/ada/AppData/Local/Temp/profile"
        );
    }
}
