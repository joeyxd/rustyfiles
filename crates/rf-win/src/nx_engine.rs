//! Worker-side choices for callers without an owner window.
use crate::fileops::Tracker;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};
use windows::core::{Error, HRESULT, Result};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Question {
    ForGood,
    Admin,
}

pub type Ask = Arc<dyn Fn(Question, &[PathBuf]) -> bool + Send + Sync>;
pub type Pair = (PathBuf, PathBuf);

/// A file's size and time when he was asked about it.
pub type Seen = (u64, Option<std::time::SystemTime>);

pub fn seen(path: &Path) -> Seen {
    std::fs::symlink_metadata(path).map_or((0, None), |m| (m.len(), m.modified().ok()))
}

#[derive(Default)]
pub struct Keep {
    #[cfg(test)]
    bin_dir: Option<PathBuf>,
    /// The places he chose to replace knowing that the old file cannot be kept (`can_keep` said no). It is filled while the job runs,
    /// when the question about names is answered, with each file as it was then (`seen`), and each yes is used up by one replace. Empty on
    /// resume.
    pub without_bin: Mutex<std::collections::HashMap<PathBuf, Seen>>,
    pub replaced: Mutex<Vec<Pair>>,
    /// What was left where it was, and the question the caller said no to; None where it could not be done (the place was taken and
    /// the file in it could not be kept, the file is in use, a folder arrived in part). The rest of the job is done, so a transfer
    /// answers Ok(false) with this list, never an error.
    pub stayed: Mutex<Vec<(PathBuf, Option<Question>)>>,
    /// The bytes in each bin and until when that count is good (see `held`).
    held: Mutex<std::collections::HashMap<PathBuf, (u64, Instant)>>,
    /// The bytes this job has put in the bin of each drive (see `reserve`).
    mine: Mutex<std::collections::HashMap<PathBuf, u64>>,
    #[cfg(test)]
    bin_max: Option<u64>,
    /// When the bin's windows and icon were last told.
    told: Mutex<Option<Instant>>,
    #[cfg(test)]
    gaps: Mutex<Vec<Duration>>,
}

/// A prediction for the conflict card. Recheck at commit since the bin can change.
pub fn can_keep(path: &Path) -> bool {
    if !crate::engine_guard::shell_present() {
        let Some(sid) = crate::dock::startuser::current_sid() else { return false };
        let Some(root) = path.ancestors().last() else { return false };
        if !root.join("$Recycle.Bin").join(sid).is_dir() {
            return false;
        }
    }
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && !crate::fastcopy::is_reparse(&m)
        && !crate::recycle::in_bin(path) && crate::organize::on_fixed_drive(path)
        && crate::organize::bin_accepts(crate::organize::bin_settings(path), m.len()))
}

/// `can_keep` for all the files one job would replace, in order: together they must fit in the bin too, or Windows would drop the first
/// ones to take the last. This is the `kept` of each clash.
pub fn can_keep_all(paths: &[PathBuf]) -> Vec<bool> {
    let keep = Keep::default();
    paths.iter().map(|p| can_keep(p) && p.metadata().is_ok_and(|m| keep.reserve(p, m.len()))).collect()
}

impl Keep {
    /// Room for `size` more bytes of this job in the bin, counted before the file goes. What others put there does not count: Windows
    /// makes room for a new item by dropping its oldest, but a job must never drop what it has just kept itself.
    fn reserve(&self, path: &Path, size: u64) -> bool {
        #[allow(unused_mut)]
        let mut settings = crate::organize::bin_settings(path);
        #[cfg(test)]
        if self.bin_max.is_some() {
            settings.max_bytes = self.bin_max;
        }
        let Some(root) = path.ancestors().last() else { return false };
        let mut mine = self.mine.lock().unwrap();
        let sum = mine.entry(root.to_owned()).or_default();
        let fits = crate::organize::bin_accepts(settings, *sum + size);
        if fits {
            *sum += size;
        }
        fits
    }

    fn give_back(&self, path: &Path, size: u64) {
        if let Some(root) = path.ancestors().last() && let Some(sum) = self.mine.lock().unwrap().get_mut(root) {
            *sum = sum.saturating_sub(size);
        }
    }
}

/// A cut job goes on: `late` are the places with a file no plan foresaw, a half-copied one as a rule. Where the bin will not take it, it
/// is asked about once, as a delete for good; with a no it stays, and so does what was to come there.
pub(crate) fn resume_over(t: &Tracker, late: &[PathBuf]) {
    let Some(keep) = &t.keep else { return };
    let lost: Vec<PathBuf> = late.iter().zip(can_keep_all(late)).filter(|(_, kept)| !kept).map(|(p, _)| p.clone()).collect();
    if !lost.is_empty() && t.before_windows.is_some() && ask(t, Question::ForGood, &lost) {
        keep.without_bin.lock().unwrap().extend(lost.into_iter().map(|p| { let s = seen(&p); (p, s) }));
    }
}

pub(crate) fn ask(t: &Tracker, kind: Question, paths: &[PathBuf]) -> bool {
    let Some(answer) = &t.before_windows else { return true };
    !t.cancel.load(Ordering::Relaxed) && answer(kind, paths) && !t.cancel.load(Ordering::Relaxed)
}

#[derive(Debug)]
pub struct Skipped {
    pub question: Question,
    pub left: Vec<PathBuf>,
}

impl std::fmt::Display for Skipped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {} skipped", self.question, self.left.len())
    }
}

impl std::error::Error for Skipped {}

pub(crate) fn require(t: &Tracker, kind: Question, paths: &[PathBuf]) -> anyhow::Result<()> {
    if !ask(t, kind, paths) {
        return Err(Skipped { question: kind, left: paths.to_vec() }.into());
    }
    Ok(())
}

/// What the bin holds, counted once for a run of swaps: `fastrecycle` reads every record of the bin for each call, so 2,000
/// replaced files read it 2,000 times. Good for two seconds, or longer where the count itself is slow.
pub(crate) fn held(t: &Tracker, bin: &Path, count: impl FnOnce() -> Option<u64>) -> Option<u64> {
    let Some(keep) = &t.keep else { return count() };
    let mut held = keep.held.lock().unwrap();
    if let Some((bytes, until)) = held.get(bin) && Instant::now() < *until {
        return Some(*bytes);
    }
    let began = Instant::now();
    let bytes = count()?;
    held.insert(bin.to_owned(), (bytes, Instant::now() + (began.elapsed() * 20).max(Duration::from_secs(2))));
    Some(bytes)
}

/// Whether the bin's windows and icon are told now: at once without a Keep, once a second during a run of swaps.
pub(crate) fn tell_bin(t: &Tracker) -> bool {
    let Some(keep) = &t.keep else { return true };
    let mut told = keep.told.lock().unwrap();
    let due = told.is_none_or(|at| at.elapsed() > Duration::from_secs(1));
    if due {
        *told = Some(Instant::now());
    }
    due
}

/// The end of a run of swaps: the last ones are told too.
pub(crate) fn swaps_done(t: &Tracker) {
    if t.keep.as_ref().is_some_and(|keep| keep.told.lock().unwrap().take().is_some()) {
        crate::fastrecycle::notify_bin();
    }
}

fn refused() -> Error {
    Error::from_hresult(HRESULT(0x80070005u32 as i32))
}

/// Never let an error retry the swap through an unguarded shell overwrite.
pub(crate) fn swap(t: &Tracker, dst: &Path, install: impl FnOnce(bool) -> Result<()>) -> Result<()> {
    let Some(keep) = &t.keep else { return install(true) };
    if t.cancel.load(Ordering::Relaxed) {
        return Err(refused());
    }
    let size = match std::fs::symlink_metadata(dst) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return install(false),
        Err(_) => return Err(refused()),
        Ok(m) if m.is_file() && !crate::fastcopy::is_reparse(&m) => m.len(),
        Ok(_) => return Err(refused()),
    };
    #[cfg(test)]
    let fixture = keep.bin_dir.as_ref();
    #[cfg(test)]
    let simulated = fixture.is_some();
    #[cfg(not(test))]
    let simulated = false;
    if !simulated && !can_keep(dst) || !keep.reserve(dst, size) {
        // (one yes is one replace: a second file of the same name must not take the place of the first, nor the first of a newer one)
        let yes = keep.without_bin.lock().unwrap().remove(dst);
        return if yes.is_some_and(|was| was == seen(dst)) { install(true) } else { Err(refused()) };
    }

    // A separate tracker keeps delete results out of the transfer's undo list.
    // Don't call user code between the two renames.
    let mut bin = Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false)));
    bin.keep = Some(keep.clone());
    let bin = Arc::new(bin);
    let one = [dst.to_owned()];
    #[cfg(test)]
    let left = fixture.map(|dir| tests::recycle_to(dir, dst, &bin)).transpose()?;
    if !simulated && !crate::fastrecycle::recycle(&one, &bin).is_empty() {
        // A bin-only operation is never upgraded to permanent deletion.
        // The sink can record a successful rename even on a later COM error.
        if crate::fileops::nx_shell::bin_only(&one, bin.clone()).is_err() {
            // A shell that did not answer in time may still wake up: its sink asks this before each item.
            bin.cancel.store(true, Ordering::Relaxed);
        }
    }
    #[cfg(test)]
    let left = left.unwrap_or_else(Instant::now);
    let Some((_, saved)) = bin.results.lock().unwrap().pop() else {
        keep.give_back(dst, size);
        return Err(refused());
    };
    if let Some(dir) = saved.parent() && let Some(held) = keep.held.lock().unwrap().get_mut(dir) {
        held.0 += size;
    }
    let pair = (dst.to_owned(), saved);
    let result = if t.cancel.load(Ordering::Relaxed) { Err(refused()) } else { install(false) };
    #[cfg(test)]
    keep.gaps.lock().unwrap().push(left.elapsed());
    if result.is_err() && put_back(&pair) {
        keep.give_back(dst, size);
        return result;
    }
    keep.replaced.lock().unwrap().push(pair);
    result
}

// restore_moved checks for a taken name then uses std::fs::rename, which can
// overwrite a racing writer on Windows. Rollback must never take that chance.
fn put_back(pair: &Pair) -> bool {
    let ok = out_of_bin(pair);
    if ok && crate::recycle::in_bin(&pair.1) {
        crate::fastrecycle::notify_bin();
    }
    ok
}

fn out_of_bin((old, saved): &Pair) -> bool {
    if crate::fileops::rename_no_replace(saved, old).is_err() {
        return false;
    }
    if let Some(name) = saved.file_name().and_then(|s| s.to_str()).and_then(|s| s.strip_prefix("$R")) {
        let _ = std::fs::remove_file(saved.with_file_name(format!("$I{name}")));
    }
    true
}

/// `recycle::restore_moved` for the door's undo, never over a file that took the place in the meantime.
pub fn give_back(pairs: &[Pair], cancel: &dyn Fn() -> bool) -> crate::recycle::Restored {
    let mut out = crate::recycle::Restored::default();
    for pair in pairs {
        if cancel() {
            break;
        }
        if pair.1.symlink_metadata().is_err() {
            out.gone += 1;
            continue;
        }
        if let Some(dir) = pair.0.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if out_of_bin(pair) { &mut out.done } else { &mut out.taken }.push(pair.clone());
    }
    if !out.done.is_empty() {
        crate::fastrecycle::notify_bin();
    }
    out
}

#[cfg(test)]
#[path = "nx_engine_tests.rs"]
mod tests;
