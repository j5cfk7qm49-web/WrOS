//! Google Drive as a place that keeps complete copies, through `wros-sync`.

use crate::backup_service::{Terms, run_helper};
use grimoire_copy::{Entry, Mark, Result, Shelf, Trouble};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const MISSING: &str = "the program for Google Drive isn't here, or didn't answer";
const CUT_OFF: &str = "cut off";

pub(crate) struct DriveShelf {
    script: PathBuf,
    env: Vec<(&'static str, PathBuf)>,
    /// Set by whoever can't wait: what is under way ends at once.
    stop: Arc<AtomicBool>,
    consent: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Response {
    ok: bool,
    #[serde(default)]
    data: Reply,
    error: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Reply {
    trouble: Option<String>,
    why: String,
    files: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    name: String,
    size: u64,
    sha256: Option<String>,
}

/// The helper has limits of its own for each step, so this one is only for a
/// helper that hangs. A copy that's cut off is no harm: the one before it
/// counts. So it doesn't hold up a shutdown.
fn terms(size: u64) -> Terms<'static> {
    Terms {
        unavailable: MISSING,
        cancelled: CUT_OFF,
        time: Duration::from_secs(3600 + size / 50_000),
        answer: 64 * 1024 * 1024,
        holds: false,
        consent: None,
    }
}

impl DriveShelf {
    pub(crate) fn new(
        script: PathBuf,
        env: Vec<(&'static str, PathBuf)>,
        stop: Arc<AtomicBool>,
    ) -> Self {
        Self {
            script,
            env,
            stop,
            consent: None,
        }
    }

    pub(crate) fn with_consent(mut self, path: PathBuf) -> Self {
        self.consent = Some(path);
        self
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.consent.as_ref().is_some_and(|p| !p.is_file())
    }

    fn ask(&self, request: &Value, size: u64) -> Result<Reply> {
        let here = |why: &str| Trouble::Here(why.to_string());
        if self.stopped() {
            return Err(Trouble::Stopped);
        }
        let input = request.to_string();
        let answer = run_helper(
            &self.script,
            input.as_bytes(),
            &self.env,
            &self.stop,
            None,
            &Terms {
                consent: self.consent.as_deref(),
                ..terms(size)
            },
        );
        let answer = answer.map_err(|why| match why.as_str() {
            CUT_OFF if self.stopped() => Trouble::Stopped,
            CUT_OFF => Trouble::Offline,
            _ => Trouble::Here(why),
        })?;
        let said: Response = serde_json::from_slice(&answer).map_err(|_| here(MISSING))?;
        if !said.ok {
            return Err(Trouble::Here(said.error.unwrap_or_else(|| MISSING.into())));
        }
        let Reply { trouble, why, .. } = &said.data;
        match trouble.as_deref() {
            None => Ok(said.data),
            Some("offline") => Err(Trouble::Offline),
            Some("full") => Err(Trouble::Full),
            Some("signed-out") => Err(Trouble::SignedOut),
            Some("limited") => Err(Trouble::Limited),
            Some("missing") => Err(Trouble::Damaged(why.clone())),
            Some(_) => Err(Trouble::Here(why.clone())),
        }
    }
}

/// JSON has no room for a name that isn't text.
fn text(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| {
        let why = format!("{} has a name that can't be sent", path.display());
        Trouble::Here(why)
    })
}

impl DriveShelf {
    fn listing(&self, folder: &str, forget: Option<&str>) -> Result<Vec<Entry>> {
        let mut request = json!({"op": "copy-list", "name": folder});
        if let Some(device) = forget {
            request["forget"] = json!(device);
        }
        let files = self.ask(&request, 0)?.files;
        let entry = |f: File| Entry {
            name: f.name,
            size: f.size,
            sha256: f.sha256,
        };
        Ok(files.into_iter().map(entry).collect())
    }
}

impl Shelf for DriveShelf {
    fn list(&self, folder: &str) -> Result<Vec<Entry>> {
        self.listing(folder, None)
    }

    fn list_for_forget(&self, folder: &str, device: &str) -> Result<Vec<Entry>> {
        self.listing(folder, Some(device))
    }

    fn put_over(&self, from: &Path, name: &str, mark: &Mark, others: usize) -> Result<()> {
        let mut request = json!({
            "op": "copy-put", "name": name, "path": text(from)?,
            "size": mark.size, "sha256": mark.sha256,
        });
        if others > 0 {
            request["others"] = json!(others);
        }
        self.ask(&request, mark.size).map(drop)
    }

    fn get_matching(&self, name: &str, size: u64, to: &Path, sum: Option<&str>) -> Result<()> {
        let mut request = json!({"op": "copy-get", "name": name, "path": text(to)?, "size": size});
        if let Some(sum) = sum {
            request["sha256"] = json!(sum);
        }
        self.ask(&request, size).map(drop)
    }

    fn delete(&self, name: &str) -> Result<()> {
        let request = json!({"op": "copy-delete", "name": name});
        self.ask(&request, 0).map(drop)
    }
}

#[cfg(test)]
#[cfg(target_os = "linux")]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    use std::time::Instant;

    /// Keeps files in a folder, notes what it was asked, and says what a test
    /// tells it to.
    const STAND_IN: &str = r#"
import hashlib, json, os, shutil, sys, time
from pathlib import Path
here = Path(os.environ['STUB_DIR'])
request = json.load(sys.stdin)
with open(here / 'asked', 'a') as log:
    log.write(json.dumps(request, sort_keys=True) + '\n')
if (here / 'hang').exists():
    time.sleep(60)
if (here / 'says').exists():
    print((here / 'says').read_text())
    sys.exit(1 if (here / 'fails').exists() else 0)
at = here / 'drive' / request['name']
data = {}
if request['op'] == 'copy-list':
    hidden = here / 'hidden'
    hidden_name = hidden.read_text() if hidden.exists() else ''
    data['files'] = [{'name': str(f.relative_to(at)), 'size': f.stat().st_size,
                      'sha256': hashlib.sha256(f.read_bytes()).hexdigest()}
                     for f in sorted(at.rglob('*')) if f.is_file()
                     and str(f.relative_to(here / 'drive')) != hidden_name]
elif request['op'] == 'copy-put':
    at.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy(request['path'], at)
    lose = here / 'lose-manifest-reply'
    if at.name.startswith('copy-') and lose.exists():
        lose.unlink()
        (here / 'hidden').write_text(request['name'])
        data['trouble'] = 'offline'
elif request['op'] == 'copy-get':
    shutil.copy(at, request['path'])
elif request['op'] == 'copy-delete':
    at.unlink()
print(json.dumps({'ok': True, 'data': data}))
"#;

    /// The stand-in's script and environment, in a folder of its own.
    pub(crate) fn drive(dir: &Path) -> (PathBuf, Vec<(&'static str, PathBuf)>) {
        fs::create_dir_all(dir).unwrap();
        let script = dir.join("wros-sync");
        fs::write(&script, STAND_IN).unwrap();
        (script, vec![("STUB_DIR", dir.to_path_buf())])
    }

    fn stand_in() -> (tempfile::TempDir, DriveShelf) {
        let dir = tempfile::tempdir().unwrap();
        let (script, env) = drive(dir.path());
        (dir, DriveShelf::new(script, env, Arc::default()))
    }

    #[test]
    fn a_file_goes_there_and_comes_back() {
        let (dir, shelf) = stand_in();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        fs::write(&from, "Wren lit the lamp.").unwrap();
        let mark = Mark::of(&from).unwrap();
        let name = "projects/ab/cd/book-1.wros";
        shelf.put(&from, name, &mark).unwrap();
        let there = shelf.list("projects").unwrap();
        let entry = Entry {
            name: "ab/cd/book-1.wros".into(),
            size: 18,
            sha256: Some(mark.sha256.clone()),
        };
        assert_eq!(there, [entry]);
        shelf.get(name, 18, &to).unwrap();
        assert_eq!(fs::read(&to).unwrap(), fs::read(&from).unwrap());
        shelf.delete(name).unwrap();
        assert_eq!(shelf.list("projects").unwrap(), []);
        // The names that os/scripts/wros-sync knows.
        let asked = fs::read_to_string(dir.path().join("asked")).unwrap();
        let asked: Vec<Value> = asked
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(
            asked,
            [
                json!({"op": "copy-put", "name": name, "path": from, "size": 18, "sha256": mark.sha256}),
                json!({"op": "copy-list", "name": "projects"}),
                json!({"op": "copy-get", "name": name, "path": to, "size": 18}),
                json!({"op": "copy-delete", "name": name}),
                json!({"op": "copy-list", "name": "projects"}),
            ]
        );
    }

    #[test]
    fn it_says_how_many_other_files_have_the_name() {
        let (dir, shelf) = stand_in();
        let from = dir.path().join("from");
        fs::write(&from, "Wren lit the lamp.").unwrap();
        let mark = Mark::of(&from).unwrap();
        let name = "projects/ab/cd/book-1.wros";
        shelf.put_over(&from, name, &mark, 2).unwrap();
        let asked = fs::read_to_string(dir.path().join("asked")).unwrap();
        let asked: Value = serde_json::from_str(&asked).unwrap();
        assert_eq!(asked["others"], 2);
    }

    #[test]
    fn each_trouble_keeps_its_kind() {
        let (dir, shelf) = stand_in();
        let says = |what: &str| fs::write(dir.path().join("says"), what).unwrap();
        for (kind, trouble) in [
            ("offline", Trouble::Offline),
            ("full", Trouble::Full),
            ("signed-out", Trouble::SignedOut),
            ("limited", Trouble::Limited),
            ("missing", Trouble::Damaged("Why.".into())),
            ("here", Trouble::Here("Why.".into())),
        ] {
            says(&format!(
                r#"{{"ok":true,"data":{{"trouble":"{kind}","why":"Why."}}}}"#
            ));
            assert_eq!(shelf.delete("files/x"), Err(trouble));
        }
        says(r#"{"ok":false,"error":"Not on this laptop."}"#);
        fs::write(dir.path().join("fails"), "").unwrap();
        let why = Trouble::Here("Not on this laptop.".into());
        assert_eq!(shelf.delete("files/x"), Err(why));
        says("nonsense");
        assert_eq!(shelf.delete("files/x"), Err(Trouble::Here(MISSING.into())));
        let gone = DriveShelf::new(dir.path().join("no such"), Vec::new(), Arc::default());
        assert_eq!(gone.delete("files/x"), Err(Trouble::Here(MISSING.into())));
    }

    #[test]
    fn it_stops_when_told_to() {
        let (dir, shelf) = stand_in();
        fs::write(dir.path().join("hang"), "").unwrap();
        let (from, stop) = (Instant::now(), shelf.stop.clone());
        let asked = dir.path().join("asked");
        std::thread::spawn(move || {
            while !asked.exists() && from.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(Duration::from_millis(5));
            }
            stop.store(true, Ordering::Relaxed);
        });
        assert_eq!(shelf.list("projects"), Err(Trouble::Stopped));
        assert!(from.elapsed() < Duration::from_secs(40));
        // And nothing new begins.
        assert_eq!(shelf.list("projects"), Err(Trouble::Stopped));
        let asked = fs::read_to_string(dir.path().join("asked")).unwrap();
        assert_eq!(asked.lines().count(), 1);
    }

    #[test]
    fn a_long_list_and_a_slow_line_are_waited_for() {
        let (dir, shelf) = stand_in();
        let file = json!({"name": "a".repeat(100), "size": 1, "sha256": "b".repeat(64)});
        let files = vec![file; 20_000];
        let said = json!({"ok": true, "data": {"files": files}}).to_string();
        assert!(said.len() > 3 * 1024 * 1024);
        fs::write(dir.path().join("says"), said).unwrap();
        assert_eq!(shelf.list("projects").unwrap().len(), 20_000);
        // An audiobook, at 100 kB a second.
        let (size, line) = (2_000_000_000, 100_000);
        assert!(terms(size).time > Duration::from_secs(size / line));
        assert!(!terms(size).holds, "a shutdown doesn't wait for it");
    }
}
