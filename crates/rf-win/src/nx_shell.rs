//! Shell passes for the door. This module shares fileops' private COM helpers.
use super::*;
use crate::nx_engine::{Question::*, require};
use windows::Win32::UI::Shell::FOF_NO_UI;

pub(super) fn quiet_flags(t: &Tracker) -> u32 {
    if t.before_windows.is_some() { FOF_NO_UI.0 as u32 } else { FOF_NOERRORUI.0 as u32 }
}

pub(crate) fn bin_only(paths: &[PathBuf], t: Arc<Tracker>) -> anyhow::Result<()> {
    needs_shell(Op::RecycleDelete)?;
    t.spare_unrecyclable.store(true, Ordering::Relaxed);
    let paths = paths.to_vec();
    engine(Op::RecycleDelete, move |life| {
        let op = new_op(recycle_flags() | FOF_NO_UI.0 as u32)?;
        for p in &paths {
            unsafe { op.DeleteItem(&item(p)?, None)? };
        }
        perform_tracked(&op, t, life)?;
        Ok(())
    })
}

/// The shell's part of a door's transfer: what fastcopy could not do. One pass and one question for all of it, never one per item.
pub(crate) fn transfer_pass(
    kind: Transfer, paths: &[PathBuf], dir: &Path, tracker: Arc<Tracker>,
    run: impl Fn(&[PathBuf], u32, Arc<Tracker>) -> anyhow::Result<bool>,
) -> anyhow::Result<bool> {
    anyhow::ensure!(dir.is_dir(), "destination gone");
    let names = tracker.names.lock().unwrap().clone();
    let target = |p: &Path| names.get(p).map(|n| n.as_os_str()).or(p.file_name()).map(|n| dir.join(n));
    // The protected swap is fastcopy's alone: what has something in its place is not handed to IFileOperation (also on resume).
    let (taken, free): (Vec<_>, Vec<_>) = paths.iter().cloned()
        .partition(|p| target(p).is_none_or(|t| tracker.keep.is_some() && t != *p && t.symlink_metadata().is_ok()));
    let flags = FOF_RENAMEONCOLLISION.0 as u32;
    let r = if free.is_empty() {
        Ok(true)
    } else if tracker.before_windows.is_none() {
        run(&free, flags, tracker.clone())
    } else if kind == Transfer::Move {
        quietly(free, Held::Move, flags | FOFX_SHOWELEVATIONPROMPT.0, tracker.clone(), |items, extra, t| run(items, flags | extra, t))
    } else {
        copy_quietly(&free, target, flags, &tracker, run)
    };
    let Some(keep) = &tracker.keep else { return r.map(|ok| ok && taken.is_empty()) };
    // An item that stays ends the item, not the job: an error here would skip fastcopy's check and a move's clean-up of the rest.
    let mut stayed: Vec<_> = taken.into_iter().map(|p| (p, None)).collect();
    let r = r.or_else(|e| e.downcast::<crate::nx_engine::Skipped>().map(|s| {
        stayed.extend(s.left.into_iter().map(|p| (p, Some(s.question))));
        false
    }));
    let all = stayed.is_empty();
    keep.stayed.lock().unwrap().extend(stayed);
    r.map(|ok| ok && all)
}

/// A copy without windows, then once more with Windows' own for what needs the administrator, if the caller agrees. (`quietly` is for
/// deletes and moves: what is left there is told by the source, and a copied source still exists.)
fn copy_quietly(
    paths: &[PathBuf], target: impl Fn(&Path) -> Option<PathBuf>, flags: u32, tracker: &Arc<Tracker>,
    run: impl Fn(&[PathBuf], u32, Arc<Tracker>) -> anyhow::Result<bool>,
) -> anyhow::Result<bool> {
    tracker.failures.lock().unwrap().clear();
    let first = run(paths, flags | FOF_NO_UI.0 as u32, tracker.clone());
    let failures = std::mem::take(&mut *tracker.failures.lock().unwrap());
    let rights = failures.iter().any(|(hr, _)| needs_rights(*hr))
        || first.as_ref().is_err_and(|e| e.downcast_ref::<windows::core::Error>().is_some_and(|w| needs_rights(w.code())));
    let left: Vec<PathBuf> = paths.iter().filter(|p| target(p).is_some_and(|t| t.symlink_metadata().is_err())).cloned().collect();
    if !rights || left.is_empty() || tracker.cancel.load(Ordering::Relaxed) {
        return first.map(|ok| ok && failures.is_empty());
    }
    require(tracker, Admin, &left)?;
    run(&left, flags | FOFX_SHOWELEVATIONPROMPT.0, tracker.clone())
}

pub fn rename_tracked(path: &Path, name: &str, t: Arc<Tracker>) -> anyhow::Result<bool> {
    let dst = path.with_file_name(name);
    if dst != path && dst.symlink_metadata().is_ok() {
        return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into());
    }
    if guard::plan(Op::Rename, guard::shell_present()) == Plan::Own {
        rename_no_replace(path, &path.with_file_name(name))?;
        return Ok(true);
    }
    let one = &[path.to_owned()];
    let run = |flags| {
        let (p, n, tracker) = (path.to_owned(), name.to_owned(), t.clone());
        engine(Op::Rename, move |life| rename_op(&p, &n, flags, tracker, life))
    };
    t.failures.lock().unwrap().clear();
    let first = run(FOF_NO_UI.0 as u32);
    let failed = t.failures.lock().unwrap().clone();
    if failed.iter().any(|(hr, _)| in_use(*hr)) {
        return Err(InUse.into());
    }
    if t.cancel.load(Ordering::Relaxed) || failed.is_empty() && first.is_ok() {
        return first;
    }
    require(&t, Admin, one)?;
    run(FOFX_SHOWELEVATIONPROMPT.0)
}

pub fn new_folder_tracked(dir: &Path, name: &str, t: Arc<Tracker>) -> anyhow::Result<PathBuf> {
    let p = unique_name(dir, name, "");
    match std::fs::create_dir(&p) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            require(&t, Admin, std::slice::from_ref(&p))?;
            new_item_by_shell(&p, true)?;
        }
        r => r?,
    }
    Ok(p)
}

pub(crate) fn delete_tracked_worker(
    paths: &[PathBuf], permanent: bool, t: Arc<Tracker>, too_large: impl Fn(&Path) -> bool,
) -> anyhow::Result<bool> {
    let (erase, bin): (Vec<_>, Vec<_>) = paths.iter().cloned().partition(|p| {
        permanent || device_named(p) || !crate::organize::on_fixed_drive(p)
            || crate::organize::bin_settings(p).disabled || too_large(p)
    });
    if !bin.is_empty() && !delete_through_engine(&bin, false, recycle_flags(), t.clone())? {
        return Ok(false);
    }
    if erase.is_empty() {
        return Ok(true);
    }
    require(&t, ForGood, &erase)?;
    delete_through_engine(&erase, true, FOF_NOCONFIRMATION.0 as u32, t)
}

pub(super) fn delete_pass(
    paths: &[PathBuf], permanent: bool, t: Arc<Tracker>,
    run: impl Fn(&[PathBuf], u32, Arc<Tracker>) -> anyhow::Result<bool>,
) -> anyhow::Result<bool> {
    let pass = |items: &[PathBuf], flags: u32| {
        quietly(items.to_vec(), Held::Delete, FOFX_SHOWELEVATIONPROMPT.0, t.clone(),
            |left, extra, tracker| run(left, flags | FOF_SILENT.0 as u32 | extra, tracker))
    };
    if permanent {
        return pass(paths, FOF_NOCONFIRMATION.0 as u32);
    }
    recycle_asking(paths, &t, |items, permanent| {
        if permanent {
            require(&t, ForGood, items)?;
            delete_through_engine(items, true, FOF_NOCONFIRMATION.0 as u32, t.clone())
        } else {
            pass(items, recycle_flags())
        }
    })
}
