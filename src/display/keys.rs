//! The keyboard layout on the desk, as it was last set.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::SystemTime;

use super::sway;

/// `wros-keyboard` names a layout on trial here, and the one that comes back.
const FILE: &str = "/run/wros/sway-keyboard.conf";
const VARIANTS: [&str; 4] = ["", "colemak", "colemak_dh", "colemak_dh_iso"];
const TRIES: u8 = 3;

/// Sway reads the file when it starts. What changes later it has to be told.
pub(super) struct Keys {
    file: PathBuf,
    /// When the layout that sway was told was set.
    told: Option<SystemTime>,
    /// It said no, and is told once more.
    again: bool,
    asked: Option<Receiver<io::Result<()>>>,
    failed: u8,
}

impl Default for Keys {
    fn default() -> Self {
        Self {
            file: FILE.into(),
            told: None,
            again: false,
            asked: None,
            failed: 0,
        }
    }
}

impl Keys {
    pub fn follow(&mut self, socket: &Path) {
        if let Some(asked) = &self.asked {
            let done = match asked.try_recv() {
                Ok(done) => done,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err(io::Error::other("sway worker stopped")),
            };
            self.asked = None;
            if let Err(e) = done {
                crate::console_lock::log_desk_event(&format!("keyboard layout: {e}"));
                self.failed += 1;
                self.again = self.failed < TRIES;
            }
        }
        let Some((set, variant)) = self.layout() else {
            return;
        };
        if self.told != Some(set) {
            self.failed = 0;
        } else if !self.again {
            return;
        }
        let (send, asked) = mpsc::sync_channel(1);
        let socket = socket.to_path_buf();
        let started = std::thread::Builder::new()
            .name("desk-keys".into())
            .spawn(move || {
                let _ = send.send(sway::keyboard(&socket, variant));
            });
        if started.is_ok() {
            (self.told, self.asked) = (Some(set), Some(asked));
            self.again = false;
        }
    }

    fn layout(&self) -> Option<(SystemTime, &'static str)> {
        let about = std::fs::symlink_metadata(&self.file).ok()?;
        if !about.is_file() || about.len() > 512 {
            return None;
        }
        let text = std::fs::read_to_string(&self.file).ok()?;
        let named = text
            .lines()
            .find_map(|line| line.trim().strip_prefix("xkb_variant"))?
            .trim()
            .trim_matches('"');
        let variant = VARIANTS.into_iter().find(|v| *v == named)?;
        Some((about.modified().ok()?, variant))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::os::unix::net::UnixListener;
    use std::time::{Duration, Instant};

    /// A sway that says yes to everything but its `no` first commands.
    fn sway_that_listens(socket: &Path, mut no: usize) -> Receiver<String> {
        let listener = UnixListener::bind(socket).unwrap();
        let (send, commands) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut head = [0; 14];
                stream.read_exact(&mut head).unwrap();
                let size = u32::from_le_bytes(head[6..10].try_into().unwrap());
                let mut command = vec![0; size as usize];
                stream.read_exact(&mut command).unwrap();
                let reply = format!(r#"[{{"success":{}}}]"#, no == 0);
                no = no.saturating_sub(1);
                head[6..10].copy_from_slice(&(reply.len() as u32).to_le_bytes());
                // Whoever has the answer finds the command here.
                if send.send(String::from_utf8(command).unwrap()).is_err() {
                    return;
                }
                stream.write_all(&head).unwrap();
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        commands
    }

    fn set(keys: &mut Keys, variant: &str) {
        let conf = format!(
            "input type:keyboard {{\n    xkb_layout us\n    xkb_variant \"{variant}\"\n}}\n"
        );
        let new = keys.file.with_extension("new");
        std::fs::write(&new, conf).unwrap();
        // Two of them can't have the same time.
        let later = keys.told.unwrap_or(SystemTime::UNIX_EPOCH) + Duration::from_secs(1);
        let file = std::fs::File::options().write(true).open(&new).unwrap();
        file.set_modified(later).unwrap();
        std::fs::rename(new, &keys.file).unwrap();
    }

    fn heard(keys: &mut Keys, socket: &Path, commands: &Receiver<String>) -> Vec<String> {
        let mut all = Vec::new();
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            keys.follow(socket);
            all.extend(commands.try_iter());
            if keys.asked.is_none() {
                return all;
            }
            assert!(Instant::now() < end, "{all:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_layout_on_trial_is_on_the_desk_and_goes_again() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("sway.sock");
        let commands = sway_that_listens(&socket, 0);
        let mut keys = Keys {
            file: dir.path().join("sway-keyboard.conf"),
            ..Keys::default()
        };
        assert!(heard(&mut keys, &socket, &commands).is_empty());
        for variant in ["colemak", "", "colemak_dh_iso"] {
            set(&mut keys, variant);
            let want = format!("input type:keyboard xkb_variant \"{variant}\"");
            assert_eq!(heard(&mut keys, &socket, &commands), [want]);
            assert!(heard(&mut keys, &socket, &commands).is_empty(), "only once");
        }
        set(&mut keys, "colemak\" exec sh");
        assert!(heard(&mut keys, &socket, &commands).is_empty());
    }

    #[test]
    fn sway_is_asked_again_when_it_says_no_but_not_for_ever() {
        for (no, times) in [(1, 2), (9, 3)] {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("sway.sock");
            let commands = sway_that_listens(&socket, no);
            let mut keys = Keys {
                file: dir.path().join("sway-keyboard.conf"),
                ..Keys::default()
            };
            set(&mut keys, "colemak");
            assert_eq!(heard(&mut keys, &socket, &commands).len(), times);
            set(&mut keys, "");
            assert!(!heard(&mut keys, &socket, &commands).is_empty());
        }
    }

    #[test]
    fn a_layout_set_while_another_is_asked_for_has_all_its_tries() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("sway.sock");
        let commands = sway_that_listens(&socket, 9);
        let mut keys = Keys {
            file: dir.path().join("sway-keyboard.conf"),
            ..Keys::default()
        };
        set(&mut keys, "colemak");
        keys.follow(&socket);
        let first = commands.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(first.contains("\"colemak\""), "{first}");
        set(&mut keys, "colemak_dh");
        let after = heard(&mut keys, &socket, &commands);
        assert_eq!(after.len(), usize::from(TRIES), "{after:?}");
        assert!(after.iter().all(|c| c.contains("\"colemak_dh\"")));
    }
}
