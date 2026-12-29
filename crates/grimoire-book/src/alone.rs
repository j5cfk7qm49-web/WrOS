//! A lock that says which window has something.

use std::fs::{File, TryLockError};

/// It ends when this is dropped. Closing the file alone isn't enough: a program
/// that is being started at that moment still has it open for an instant, and
/// the next one to ask would hear that another window has it.
#[derive(Debug)]
pub struct Alone(pub(crate) File);

impl Alone {
    pub fn new(file: File) -> Result<Alone, TryLockError> {
        file.try_lock().map(|()| Alone(file))
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_ends_even_if_a_program_that_starts_still_has_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let open = || File::create(dir.path().join("lock")).unwrap();
        let alone = Alone::new(open()).unwrap();
        let program = alone.0.try_clone().unwrap();
        assert!(matches!(Alone::new(open()), Err(TryLockError::WouldBlock)));
        drop(alone);
        Alone::new(open()).unwrap();
        drop(program);
    }
}
