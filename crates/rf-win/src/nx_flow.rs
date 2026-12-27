//! nx: What Nitro Flow's verbs ask of Windows: whether a program answers for an address, the clipboard's files, and Windows' own menu.

use std::path::PathBuf;
use std::sync::mpsc::sync_channel;
use std::time::Duration;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Registry::{HKEY_CLASSES_ROOT, RRF_RT_ANY, RegGetValueW};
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

/// Runs on the clipboard's own thread, and does not wait for ever for a program that holds the clipboard.
fn on_clipboard<R: Send + 'static>(f: impl FnOnce(HWND) -> anyhow::Result<R> + Send + 'static) -> anyhow::Result<R> {
    let (tx, rx) = sync_channel(1);
    crate::sta::run_clipboard(move |owner| drop(tx.send(f(owner))));
    rx.recv_timeout(Duration::from_secs(2)).map_err(|_| anyhow::anyhow!("another program holds the clipboard"))?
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

/// Windows' own right-click menu at a point of the screen; what he picks runs as Windows runs it. Does not wait for it. `show`: the
/// target of a shortcut's "Open file location", which is for the Explorer's window.
pub fn menu(target: ShellTarget, at: (i32, i32), show: impl FnOnce(PathBuf) + Send + 'static) {
    crate::sta::run(move |owner| {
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
    });
}
