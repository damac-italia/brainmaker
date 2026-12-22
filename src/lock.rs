// SPDX-License-Identifier: GPL-3.0-or-later

//! The locks that coordinate runs sharing one root.
//!
//! # Why this exists
//!
//! The `SessionStart` hook and the hourly agent both run `sync`, and nothing
//! orders them. Both use the same temporary paths under the root, and each one
//! clears those paths before it starts. Without a lock, one run deletes the
//! directory that the other run is filling. A run takes an exclusive lock on
//! a file under the root while it works.
//!
//! Claude Code also starts `session-context` together with `sync`, and the
//! context reads the files that `sync` is changing. A run therefore holds a
//! shared lock on the session lock file until those files are current, and
//! `session-context` waits a bounded time for it. Many runs can share that
//! lock at once; the waiter asks for the exclusive lock only to see that no
//! holder is left.
//!
//! The operating system drops a lock when the handle closes, so a run that is
//! killed leaves no stale lock behind.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::files::{FileContext, FileError};

/// How often a waiting run asks for the exclusive lock again.
const POLL: Duration = Duration::from_millis(200);

/// How often a waiting `session-context` asks whether the session lock is
/// free.
const SHARED_POLL: Duration = Duration::from_millis(50);

/// A held lock, exclusive for a run lock and shared for the session lock.
/// Dropping the value releases it.
#[derive(Debug)]
pub struct RunLock {
    file: File,
}

impl Drop for RunLock {
    fn drop(&mut self) {
        // Closing the file is not enough. A child process that another thread
        // starts holds a copy of every open file until it runs its program,
        // and the lock stays while any copy is open. An error changes nothing:
        // the close that follows releases the lock too.
        let _ = self.file.unlock();
    }
}

/// Creates the directory that holds the lock file at `path`.
fn create_parent(path: &Path) -> Result<(), FileError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).at("create the directory", parent)?;
    }
    Ok(())
}

/// Opens the lock file at `path`, creating it when `create` is true.
fn open(path: &Path, create: bool) -> std::io::Result<File> {
    OpenOptions::new()
        .create(create)
        .write(true)
        .truncate(false)
        .open(path)
}

/// Takes the lock at `path`, and waits up to `wait` for another run to
/// release it.
///
/// Returns `None` when another run still holds the lock after `wait`.
pub fn acquire(path: &Path, wait: Duration) -> Result<Option<RunLock>, FileError> {
    create_parent(path)?;
    let file = open(path, true).at("open the lock file", path)?;

    let deadline = Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(RunLock { file })),
            Err(TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    return Ok(None);
                }
                std::thread::sleep(POLL);
            }
            Err(TryLockError::Error(error)) => {
                return Err(error).at("lock", path);
            }
        }
    }
}

/// Takes a shared lock at `path` without waiting.
///
/// Many runs can hold this lock at the same time. Returns `None` when a
/// waiter held the file for an instant.
pub fn share(path: &Path) -> Result<Option<RunLock>, FileError> {
    create_parent(path)?;
    let file = open(path, true).at("open the lock file", path)?;
    match file.try_lock_shared() {
        Ok(()) => Ok(Some(RunLock { file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error).at("lock", path),
    }
}

/// Waits until no run holds the shared session lock at `path`.
///
/// A run can create the lock file a moment after this call starts, so the
/// wait lasts at least `grace` when nobody has held the file yet. It gives up
/// after `limit`, whether the lock is held or not, and at once on any file
/// system error besides a missing file. A missing file or directory counts as
/// a free lock.
pub fn wait_for_shared(path: &Path, grace: Duration, limit: Duration) {
    let start = Instant::now();
    let mut seen_held = false;
    loop {
        let free = match open(path, false) {
            Ok(file) => match file.try_lock() {
                Ok(()) => {
                    drop(RunLock { file });
                    true
                }
                Err(TryLockError::WouldBlock) => {
                    seen_held = true;
                    false
                }
                Err(TryLockError::Error(_)) => return,
            },
            Err(error) if error.kind() == ErrorKind::NotFound => true,
            Err(_) => return,
        };
        let elapsed = start.elapsed();
        if free && (seen_held || elapsed >= grace) {
            return;
        }
        if elapsed >= limit {
            return;
        }
        std::thread::sleep(SHARED_POLL);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};

    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "brainmaker-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_second_holder_waits_and_then_gives_up() {
        let dir = temp_dir("lock-held");
        let path = dir.join(".lock");

        let first = acquire(&path, Duration::ZERO).unwrap();
        assert!(first.is_some(), "the first holder takes a free lock");

        // With no wait, the second holder gives up at once.
        let second = acquire(&path, Duration::ZERO).unwrap();
        assert!(second.is_none(), "the lock is held, so nobody else gets it");

        // With a wait, it gives up only after the wait has passed.
        let wait = Duration::from_millis(250);
        let started = Instant::now();
        let third = acquire(&path, wait).unwrap();
        assert!(third.is_none(), "the lock is still held after the wait");
        assert!(
            started.elapsed() >= wait,
            "the run gave up after {:?}, before the {wait:?} wait ended",
            started.elapsed()
        );

        drop(first);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_lock_is_free_again_after_the_holder_drops_it() {
        let dir = temp_dir("lock-dropped");
        let path = dir.join(".lock");

        let first = acquire(&path, Duration::ZERO).unwrap();
        assert!(first.is_some(), "the first holder takes a free lock");
        drop(first);

        let second = acquire(&path, Duration::ZERO).unwrap();
        assert!(second.is_some(), "the lock is free once its holder is gone");

        drop(second);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn creates_the_directory_that_holds_the_lock() {
        let dir = temp_dir("lock-directory");
        let path = dir.join("absent").join(".lock");

        let held = acquire(&path, Duration::ZERO).unwrap();

        assert!(held.is_some());
        assert!(path.is_file(), "the lock file exists at {}", path.display());

        drop(held);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn two_runs_share_the_session_lock() {
        let dir = temp_dir("lock-shared");
        let path = dir.join(".session.lock");

        let first = share(&path).unwrap();
        assert!(first.is_some(), "the first run takes the shared lock");
        let second = share(&path).unwrap();
        assert!(second.is_some(), "the second run shares the lock");

        drop(second);
        drop(first);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_waiter_goes_on_when_the_last_holder_ends() {
        let dir = temp_dir("lock-shared-end");
        let path = dir.join(".session.lock");
        let held = share(&path).unwrap().expect("the session lock is free");
        let ended = Arc::new(AtomicBool::new(false));
        let (go, wait_for_go) = mpsc::channel();
        let holder = std::thread::spawn({
            let ended = Arc::clone(&ended);
            move || {
                wait_for_go.recv().unwrap();
                std::thread::sleep(Duration::from_millis(300));
                ended.store(true, Ordering::SeqCst);
                drop(held);
            }
        });

        // The grace is as long as the limit, so only a lock that was seen held
        // and then free ends the wait early.
        let limit = Duration::from_secs(5);
        go.send(()).unwrap();
        let started = Instant::now();
        wait_for_shared(&path, limit, limit);
        let elapsed = started.elapsed();
        let holder_ended = ended.load(Ordering::SeqCst);
        holder.join().unwrap();

        assert!(
            holder_ended,
            "the waiter returned after {elapsed:?}, before the holder ended"
        );
        assert!(
            elapsed < limit,
            "the waiter returned after {elapsed:?}, not well before {limit:?}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_waiter_goes_on_after_the_grace_when_nobody_holds_the_lock() {
        let dir = temp_dir("lock-shared-grace");
        let missing = dir.join("absent");
        let path = missing.join(".session.lock");
        let grace = Duration::from_millis(150);
        let limit = Duration::from_secs(5);

        let started = Instant::now();
        wait_for_shared(&path, grace, limit);
        let elapsed = started.elapsed();

        assert!(
            elapsed >= grace,
            "the waiter returned after {elapsed:?}, before the {grace:?} grace"
        );
        assert!(
            elapsed < limit,
            "the waiter returned after {elapsed:?}, not well before {limit:?}"
        );
        assert!(!missing.exists(), "waiting created {}", missing.display());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_waiter_gives_up_at_the_limit() {
        let dir = temp_dir("lock-shared-limit");
        let path = dir.join(".session.lock");
        let held = share(&path).unwrap().expect("the session lock is free");
        let limit = Duration::from_millis(250);

        let started = Instant::now();
        wait_for_shared(&path, Duration::from_millis(50), limit);
        let elapsed = started.elapsed();

        assert!(
            elapsed >= limit,
            "the waiter gave up after {elapsed:?}, before the {limit:?} limit"
        );
        assert!(
            elapsed < Duration::from_secs(5),
            "the waiter gave up after {elapsed:?}, far past the limit"
        );
        drop(held);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_dropped_lock_is_free_while_a_copy_of_its_handle_is_open() {
        // A child process holds such a copy between its fork and its exec.
        let dir = temp_dir("lock-copied");
        let path = dir.join("lock");
        let held = acquire(&path, Duration::ZERO).unwrap().unwrap();
        let copy = held.file.try_clone().unwrap();

        drop(held);

        assert!(acquire(&path, Duration::ZERO).unwrap().is_some());
        drop(copy);
        fs::remove_dir_all(&dir).unwrap();
    }
}
