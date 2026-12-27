//! nx: What Nitro Flow's verbs ask of Windows: whether a program answers for an address, the clipboard's files, and Windows' own menu.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Registry::{HKEY_CLASSES_ROOT, RRF_RT_ANY, RegGetValueW};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CANCELMODE};
use windows::core::{PCWSTR, w};

use crate::clipboard;
use crate::ctxmenu::{self, MenuOutcome, ShellTarget};
use crate::fileops::Transfer;
pub use crate::fileops::nx_shell::new_file_tracked;

/// Whether some program of this PC answers for `scheme:` (`ms-settings`, `spotify`).
pub fn is_protocol(scheme: &str) -> bool {
    let key = crate::wide::wide(scheme);
    // SAFETY: the key ends in NUL and outlives the call; no value is asked for, only whether it is there
    unsafe { RegGetValueW(HKEY_CLASSES_ROOT, PCWSTR(key.as_ptr()), w!("URL Protocol"), RRF_RT_ANY, None, None, None) }.is_ok()
}

/// The files on the clipboard, whether they were cut, and the clipboard's number at that moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
    pub seq: u32,
}

/// Runs on the clipboard's own thread, and does not wait for ever for a program that holds the clipboard; what nobody waits for any more
/// is not done later over something newer.
fn on_clipboard<R: Send + 'static>(f: impl FnOnce(HWND) -> anyhow::Result<R> + Send + 'static) -> anyhow::Result<R> {
    let (tx, rx) = sync_channel(1);
    let wanted = Arc::new(AtomicBool::new(true));
    let still = wanted.clone();
    crate::sta::run_clipboard(move |owner| if still.swap(false, Ordering::SeqCst) { drop(tx.send(f(owner))) });
    match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(done) => done,
        // (it began this moment: its answer is on the way)
        Err(_) if !wanted.swap(false, Ordering::SeqCst) => rx.recv_timeout(Duration::from_secs(2)).map_err(|_| anyhow::anyhow!("another program holds the clipboard"))?,
        Err(_) => anyhow::bail!("another program holds the clipboard"),
    }
}

pub fn clip_put(paths: Vec<PathBuf>, cut: bool) -> anyhow::Result<()> {
    on_clipboard(move |owner| clipboard::set_files(owner, &paths, if cut { Transfer::Move } else { Transfer::Copy }))
}

pub fn clip_look() -> anyhow::Result<Option<Clip>> {
    on_clipboard(|owner| {
        let seq = clipboard::sequence();
        Ok(clipboard::get_files(owner)?.map(|(paths, kind)| Clip { paths, cut: kind == Transfer::Move, seq }))
    })
}

/// A cut that was pasted is not on the clipboard any more, unless something else is there since.
pub fn clip_spent(seq: u32) -> anyhow::Result<()> {
    on_clipboard(move |owner| if clipboard::sequence() == seq { clipboard::clear(owner) } else { Ok(()) })
}

/// The menu that is open: its number, its owner window (0 until it is up) and since when.
static OPEN: Mutex<Option<(u32, isize, Instant)>> = Mutex::new(None);
/// How long an open menu has to close when another is asked for, and when it is given up: by then the menus have a new thread (sta.rs).
const CLOSES: Duration = Duration::from_secs(1);
const GIVEN_UP: Duration = Duration::from_secs(5);

/// Closed, however its work ended.
struct Closed(u32);

impl Drop for Closed {
    fn drop(&mut self) {
        let mut open = OPEN.lock();
        if open.is_some_and(|(n, ..)| n == self.0) {
            *open = None;
        }
    }
}

/// Takes the only place there is for a menu; the one that is open is told to close.
fn take_menu() -> Option<Closed> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let asked = Instant::now();
    loop {
        let mut open = OPEN.lock();
        match *open {
            Some((_, owner, since)) if asked.elapsed() < CLOSES || since.elapsed() < GIVEN_UP => {
                if asked.elapsed() >= CLOSES {
                    return None;
                }
                if owner != 0 {
                    // SAFETY: a message with no pointers, to a window that may be gone
                    let _ = unsafe { PostMessageW(Some(HWND(owner as *mut _)), WM_CANCELMODE, WPARAM(0), LPARAM(0)) };
                }
            }
            _ => {
                let n = NEXT.fetch_add(1, Ordering::Relaxed);
                *open = Some((n, 0, Instant::now()));
                return Some(Closed(n));
            }
        }
        drop(open);
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// Windows' own right-click menu at a point of the screen; what he picks runs as Windows runs it. Does not wait for it. On the menus' own
/// thread and one at a time: a second one inside the first breaks both. False when the last one does not let go. `show`: the target of a
/// shortcut's "Open file location", which is for the Explorer's window.
pub fn menu(target: ShellTarget, at: (i32, i32), show: impl FnOnce(PathBuf) + Send + 'static) -> bool {
    let Some(place) = take_menu() else { return false };
    crate::sta::run_menu(move |owner| {
        if let Some((n, window, _)) = OPEN.lock().as_mut() && *n == place.0 {
            *window = owner.0 as isize;
        }
        let picked = match &target {
            ShellTarget::Items(items) => ctxmenu::show_for_items(owner, items, at, false, &[]),
            // (without Rename: Windows leaves that one to the window that shows the file)
            ShellTarget::One(item) => ctxmenu::show_for_one(owner, item, at, false, &[]),
            ShellTarget::Background(dir) => ctxmenu::show_for_background(owner, dir, at, false, &[]),
        };
        match picked {
            Ok(MenuOutcome::OpenLocation(target)) => show(target),
            Ok(_) => (),
            Err(e) => log::warn!("Windows' menu: {e:#}"),
        }
        drop(place);
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nx_one_menu_at_a_time_and_a_stuck_one_is_given_up() {
        let first = take_menu().unwrap();
        let asked = Instant::now();
        assert!(take_menu().is_none(), "the first does not let go");
        assert!(asked.elapsed() >= CLOSES && asked.elapsed() < CLOSES * 3);
        drop(first);
        let second = take_menu().unwrap();
        OPEN.lock().as_mut().unwrap().2 = Instant::now() - GIVEN_UP;
        let third = take_menu().expect("a stuck one is left behind");
        drop(second);
        assert!(OPEN.lock().is_some(), "what ends late does not close the menu that came after it");
        drop(third);
        assert!(OPEN.lock().is_none());
    }
}
