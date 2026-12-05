//! How a background worker hands its result back to the interface.
//!
//! The interface draws a frame only when something asks for one: input, an
//! animation, or a repaint request. A worker that writes its result where
//! the frame reads it, and asks for nothing, leaves the result unseen until
//! the person moves the mouse or changes the window focus.
//!
//! [`Handback`] is the one way such a result is written: each
//! [`Handback::deliver`] changes the value and then wakes the interface.
//! The wake is the interface's to give ([`Wakes::set_wake`], wired by the
//! shell's frame from its context); a delivery made before it is wired is
//! not lost: the wake fires as soon as it is given.
//!
//! [`WORKERS`] lists the threads the desktop's crates spawn and how each
//! hands its result back; a test checks the list against the sources, so a
//! new worker is declared, and one that hands a result to the interface
//! says how it wakes it.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Wakes the interface (asks for a frame) from any thread.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Something a background worker hands results through: the interface
/// gives it the wake each delivery calls.
pub trait Wakes: Send + Sync {
    /// The wake each delivery calls from now on; called at once when a
    /// delivery was made while none was given.
    fn set_wake(&self, wake: Wake);
    /// Whether a wake was given.
    fn wakes(&self) -> bool;
}

/// A value a background worker changes and the interface reads, each
/// change waking the interface. Cloned, it is the same value.
pub struct Handback<T> {
    inner: Arc<Inner<T>>,
}

struct Inner<T> {
    value: Mutex<T>,
    wake: Mutex<Option<Wake>>,
    /// A delivery was made while no wake was given.
    missed: AtomicBool,
    /// Deliveries made, for tests and logs.
    delivered: AtomicU64,
}

impl<T> Clone for Handback<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T: Default> Default for Handback<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T> Handback<T> {
    pub fn new(value: T) -> Self {
        Self {
            inner: Arc::new(Inner {
                value: Mutex::new(value),
                wake: Mutex::new(None),
                missed: AtomicBool::new(false),
                delivered: AtomicU64::new(0),
            }),
        }
    }

    /// Reads the value.
    pub fn read<R>(&self, read: impl FnOnce(&T) -> R) -> R {
        read(&lock(&self.inner.value))
    }

    /// Changes the value, then wakes the interface (the value's lock is
    /// let go first): the only way to change it.
    pub fn deliver<R>(&self, change: impl FnOnce(&mut T) -> R) -> R {
        let out = change(&mut lock(&self.inner.value));
        self.inner.delivered.fetch_add(1, Ordering::Relaxed);
        self.wake();
        out
    }

    /// How many deliveries were made.
    pub fn delivered(&self) -> u64 {
        self.inner.delivered.load(Ordering::Relaxed)
    }

    fn wake(&self) {
        let wake = lock(&self.inner.wake).clone();
        match wake {
            Some(wake) => wake(),
            None => self.inner.missed.store(true, Ordering::SeqCst),
        }
    }
}

impl<T: Send> Wakes for Handback<T> {
    fn set_wake(&self, wake: Wake) {
        *lock(&self.inner.wake) = Some(wake.clone());
        if self.inner.missed.swap(false, Ordering::SeqCst) {
            wake();
        }
    }

    fn wakes(&self) -> bool {
        lock(&self.inner.wake).is_some()
    }
}

/// How a worker thread hands its result back to the interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandsBack {
    /// Through a [`Handback`], a wake it calls itself (an egui context's
    /// repaint request, a wake handed in, a bus event the host's waker
    /// repaints on), or a frame that polls it on a timer
    /// (`request_repaint_after`) while it runs.
    Wakes,
    /// Nothing a frame must show: a writer, a watchdog, a thread its
    /// caller joins, a result read by code that is not the interface.
    Nothing,
}

/// A thread the desktop's crates spawn, by the name it is given (the part
/// before any formatted suffix), and how it hands its result back.
#[derive(Clone, Copy, Debug)]
pub struct Worker {
    pub thread: &'static str,
    pub hands_back: HandsBack,
}

const fn wakes(thread: &'static str) -> Worker {
    Worker {
        thread,
        hands_back: HandsBack::Wakes,
    }
}

const fn nothing(thread: &'static str) -> Worker {
    Worker {
        thread,
        hands_back: HandsBack::Nothing,
    }
}

/// The crates whose threads [`WORKERS`] lists, from the workspace's
/// `crates/` folder.
pub const WORKER_CRATES: &[&str] = &["helios-gui", "helios-storage-ui", "helios-health"];

/// Every thread the desktop's crates ([`WORKER_CRATES`]) spawn, and how
/// it hands its result back.
pub const WORKERS: &[Worker] = &[
    wakes("card-safety"),
    nothing("catalogue-snapshot"),
    nothing("catalogue-snapshots"),
    wakes("chosen-glances"),
    nothing("end-picks"),
    wakes("helios-activity"),
    wakes("helios-activity-ask"),
    wakes("helios-boot"),
    wakes("helios-calibrate"),
    wakes("helios-camera-look"),
    wakes("helios-conflicts"),
    wakes("helios-copy-image"),
    nothing("helios-ending"),
    wakes("helios-export-plan"),
    nothing("helios-export-stop"),
    wakes("helios-first-paint"),
    nothing("helios-focus-mode"),
    nothing("helios-glance-disk"),
    nothing("helios-glance-shown"),
    nothing("helios-gpu-open"),
    wakes("helios-gui-waker"),
    wakes("helios-head-render"),
    wakes("helios-health"),
    wakes("helios-image-open"),
    wakes("helios-import-recorded"),
    wakes("helios-import-scan"),
    nothing("helios-import-sources"),
    wakes("helios-import-sources-follow"),
    wakes("helios-import-thumbs"),
    wakes("helios-import-watch"),
    wakes("helios-library-read"),
    wakes("helios-library-undo"),
    wakes("helios-preview"),
    wakes("helios-queue-read"),
    nothing("helios-quit-"),
    nothing("helios-quit-watch"),
    nothing("helios-read-cache"),
    wakes("helios-relay-"),
    wakes("helios-relay-in-"),
    wakes("helios-remote-original"),
    wakes("helios-session-end"),
    wakes("helios-settings-follow"),
    wakes("helios-signals"),
    nothing("helios-stall-watchdog"),
    nothing("helios-unkept-sessions"),
    wakes("helios-update-check"),
    wakes("helios-version-render"),
    nothing("helios-visible"),
    wakes("helios-workshop-ask"),
    wakes("import-accounts"),
    wakes("import-album"),
    wakes("import-albums"),
    wakes("import-chosen"),
    wakes("open in browser"),
    wakes("plugin-consent"),
    wakes("plugin-grant"),
    wakes("storage-node"),
    wakes("workshop-run"),
];

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[test]
    fn a_delivery_wakes_the_interface_and_none_is_lost_before_the_wake() {
        let back = Handback::new(0u32);
        // Delivered before the interface gave its wake: kept as missed.
        let other = back.clone();
        std::thread::spawn(move || other.deliver(|v| *v = 1))
            .join()
            .unwrap();
        assert!(!back.wakes());
        let woken = Arc::new(AtomicUsize::new(0));
        let w = woken.clone();
        back.set_wake(Arc::new(move || {
            w.fetch_add(1, Ordering::SeqCst);
        }));
        assert_eq!(woken.load(Ordering::SeqCst), 1, "the missed delivery wakes");
        let other = back.clone();
        std::thread::spawn(move || other.deliver(|v| *v = 2))
            .join()
            .unwrap();
        assert_eq!(woken.load(Ordering::SeqCst), 2, "each delivery wakes");
        assert_eq!(back.read(|v| *v), 2);
        assert_eq!(back.delivered(), 2);
    }

    /// The threads spawned in `dir`'s sources: the literal start of each
    /// `.name(…)` given to a `thread::Builder`.
    fn spawned(dir: &Path, found: &mut Vec<(String, PathBuf)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                spawned(&path, found);
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            for (i, line) in lines.iter().enumerate() {
                let Some(at) = line.find(".name(") else {
                    continue;
                };
                let before = lines[i.saturating_sub(3)..=i].join("\n");
                if !before.contains("Builder") {
                    continue;
                }
                let rest = &line[at + ".name(".len()..];
                let rest = rest.strip_prefix("format!(").unwrap_or(rest);
                let Some(rest) = rest.strip_prefix('"') else {
                    continue;
                };
                let name: String = rest
                    .chars()
                    .take_while(|c| *c != '"' && *c != '{')
                    .collect();
                found.push((name, path.clone()));
            }
        }
    }

    /// Every thread the desktop's crates spawn is declared in [`WORKERS`]
    /// with how it hands its result back, and every one declared is
    /// spawned: a new worker says whether the interface is woken when its
    /// result lands.
    #[test]
    fn every_desktop_worker_is_declared_with_how_it_hands_back() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut found = Vec::new();
        for name in WORKER_CRATES {
            spawned(&crates.join(name).join("src"), &mut found);
        }
        assert!(found.len() > 20, "the sources were read: {found:?}");
        let undeclared: Vec<String> = found
            .iter()
            .filter(|(name, _)| !WORKERS.iter().any(|w| w.thread == name))
            .map(|(name, path)| format!("{name} ({})", path.display()))
            .collect();
        assert!(
            undeclared.is_empty(),
            "threads spawned with no line in handback::WORKERS (say how each \
             hands its result back to the interface): {undeclared:?}"
        );
        let gone: Vec<&str> = WORKERS
            .iter()
            .filter(|w| !found.iter().any(|(name, _)| name == w.thread))
            .map(|w| w.thread)
            .collect();
        assert!(gone.is_empty(), "declared, no longer spawned: {gone:?}");
    }
}
