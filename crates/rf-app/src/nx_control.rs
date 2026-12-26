// nx: Commands for Nitro's agent, with a short history of folder icons and window moves.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{Cursor, Read, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt;
use gpui::{AnyWindowHandle, App, AsyncApp};
use rf_core::desktop::geom::Rect;
use rf_core::history::Location;
use rf_win::dock::monitors::{displays, monitor_of_window};
use rf_win::folder_custom::set_folder_icon;
use rf_win::snip::place::rect_of;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW,
};
use windows::Win32::UI::Shell::{SHCNE_UPDATEITEM, SHCNF_PATHW, SHChangeNotify};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, SetWindowPlacement, SetWindowPos, ShowWindow, WINDOWPLACEMENT,
    SW_RESTORE, SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER,
};
use windows::core::PCWSTR;

/// Whether the first start of a new install makes the explorer the file manager, as upstream's does (upstream commit d193242c).
/// In Nitro it does not. Joi's order, 6 Dec 2026: his test on the real desktop first, then HE turns on "Open folders in Nitro
/// Explorer" (Settings, or Quick setup on Home). The switch gives Explorer back, and so does Nitro desktop's explorer_guard.rs
/// when the registered exe is gone. (Since upstream's sync of 21 Dec 2026 the first start asks in its first window instead of
/// taking over, installer.rs `ask_first_start`; in Nitro it does not ask either: the same gate.)
pub(crate) const FIRST_START_TAKES_OVER: bool = false;

/// Whether Quick setup and the tip strip suggest upstream's Dock and HyperGlass. In Nitro they do not: Nitro's own dock
/// covers the taskbar, and the glass is Nitro's Look, the Board's material (C10, 6 Dec 2026). Their Settings switches stay.
pub(crate) const SUGGESTS_UPSTREAM_DOCK_AND_GLASS: bool = false;

const TIMEOUT: Duration = Duration::from_secs(5);
const NO_ANSWER: &str = "Nitro Explorer did not answer";
const NOT_RUNNING: &str = "Nitro Explorer is not running";
const PIPE_ENV: &str = "NITRO_EXPLORER_CONTROL_PIPE";
const ICON_LIMIT: u64 = 32 * 1024 * 1024;
type Bounds = [i32; 4];
type ControlResult<T> = Result<T, String>;

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    State {},
    Open { path: PathBuf, new_window: bool },
    Arrange { layout: Layout, windows: Option<Vec<u64>>, monitor: Option<usize> },
    Icon { path: PathBuf, image: PathBuf },
    Undo {},
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Layout {
    Columns,
    Rows,
    Grid,
}

enum Undo {
    Icon { dir: PathBuf, previous: IconState },
    Arrange(Vec<(u64, WINDOWPLACEMENT)>),
}

#[derive(Debug, PartialEq, Eq)]
struct IconState {
    ini: Option<(Vec<u8>, u32)>,
    readonly: bool,
}

fn remember<T>(history: &mut VecDeque<T>, change: T) {
    if history.len() == 20 {
        history.pop_front();
    }
    history.push_back(change);
}

fn parse(line: &str) -> ControlResult<Request> {
    if !line.trim_start().starts_with('{') {
        return Err("Control request must be a JSON object".into());
    }
    serde_json::from_str(line).map_err(|e| format!("Invalid control request: {e}"))
}

fn error(message: &str) -> Value {
    json!({"ok": false, "error": message})
}

fn test_copy_needs_pipe() -> bool {
    std::env::var_os("NITRO_EXPLORER_CONFIG_DIR").is_some() && std::env::var_os(PIPE_ENV).is_none()
}

pub(crate) fn start(cx: &mut App) {
    // (a one-shot window beside a copy that runs as administrator leaves the door to that copy)
    if test_copy_needs_pipe() || crate::background::one_shot() {
        return;
    }
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<(String, Instant, std::sync::mpsc::Sender<String>)>();
    let door = crate::nx_door_sources::door(cx);
    // (and those that act: their checks run on the client's thread too, and only the start crosses to the drawing loop)
    crate::nx_jobs::attach(&door, cx);
    let served = rf_win::nx_pipe::serve_clients(move |line, client| {
        // The verbs that only look are answered here, on the client's own thread: a busy window does not slow them.
        if let Some(reply) = door.answer(&line, client.deadline, &|| client.gone()) {
            return reply;
        }
        let (back, answer) = std::sync::mpsc::channel();
        let deadline = (Instant::now() + TIMEOUT).min(client.deadline);
        if tx.unbounded_send((line, deadline, back)).is_err() {
            return error("Nitro Explorer is closing").to_string();
        }
        answer.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap_or_else(|_| error(NO_ANSWER).to_string())
    });
    if !served {
        log::warn!("control pipe: could not start");
        return;
    }
    cx.spawn(async move |cx| {
        let mut history = VecDeque::new();
        while let Some((line, deadline, back)) = rx.next().await {
            let reply = execute(&line, deadline, &mut history, cx).await;
            let _ = back.send(reply.unwrap_or_else(|e| error(&e)).to_string());
        }
    }).detach();
}

fn time_left(deadline: Instant) -> ControlResult<()> {
    if Instant::now() < deadline { Ok(()) } else { Err(NO_ANSWER.into()) }
}

async fn execute(line: &str, deadline: Instant, history: &mut VecDeque<Undo>, cx: &mut AsyncApp) -> ControlResult<Value> {
    time_left(deadline)?;
    match parse(line)? {
        Request::State {} => cx.update(state),
        Request::Open { path, new_window } => {
            let path = cx.background_executor().spawn(async move {
                let path = std::path::absolute(path).map_err(|e| format!("Could not resolve folder path: {e}"))?;
                if !path.is_dir() {
                    return Err("Path must be an existing directory".into());
                }
                Ok::<_, String>(path)
            }).await?;
            time_left(deadline)?;
            cx.update(|cx| open(path, new_window, cx))
        }
        Request::Arrange { layout, windows, monitor } => {
            let (reply, moves) = cx.update(|cx| arrange(layout, windows, monitor, history, cx))?;
            // SetWindowPos delivers resize messages immediately. GPUI needs the app borrow released.
            let mut actual = Vec::new();
            for &(hwnd, target) in &moves {
                if let Err(e) = move_window(hwnd, target) {
                    log::warn!("control pipe: could not arrange window {hwnd:#x}: {e}");
                }
                actual.push(rf_win::snip::place::rect_of(hwnd).map(bounds));
            }
            // A window never gets smaller than its minimum size, so a smaller cell would leave windows overlapping:
            // put them all back (the change just recorded) and say what fits.
            if let Some(message) = misfit(&moves, &actual) {
                undo(history, deadline, cx).await?;
                return Err(message);
            }
            Ok(reply)
        }
        Request::Icon { path, image } => {
            let (stored, change) = cx.background_executor().spawn(async move { change_icon(&path, &image, deadline) }).await?;
            remember(history, change);
            Ok(json!({"ok": true, "icon": stored}))
        }
        Request::Undo {} => undo(history, deadline, cx).await,
    }
}

fn workspaces(cx: &App) -> impl Iterator<Item = AnyWindowHandle> + '_ {
    crate::workspace::open_workspaces(cx).into_iter().filter_map(move |(handle, ws)| {
        let ws = ws.upgrade()?;
        (!ws.read(cx).is_picker()).then_some(handle)
    })
}

fn main_windows(cx: &App) -> Vec<AnyWindowHandle> {
    let open = cx.windows();
    workspaces(cx).filter(|h| open.contains(h)).collect()
}

fn id(handle: AnyWindowHandle) -> u64 {
    handle.window_id().as_u64()
}

fn hwnd(handle: AnyWindowHandle, cx: &mut App) -> ControlResult<isize> {
    handle.update(cx, |_, window, _| crate::look::window::hwnd_of(window)).ok()
        .filter(|&hwnd| hwnd != 0).ok_or_else(|| "Window handle is unavailable".into())
}

fn bounds(rect: Rect) -> Bounds {
    [rect.left, rect.top, rect.right, rect.bottom]
}

fn placement(hwnd: isize) -> ControlResult<WINDOWPLACEMENT> {
    let mut saved = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe { GetWindowPlacement(HWND(hwnd as *mut _), &mut saved) }
        .map_err(|e| format!("Window placement is unavailable: {e}"))?;
    Ok(saved)
}

fn shown(saved: &WINDOWPLACEMENT) -> &'static str {
    match saved.showCmd as i32 {
        cmd if cmd == SW_SHOWMINIMIZED.0 => "minimized",
        cmd if cmd == SW_SHOWMAXIMIZED.0 => "maximized",
        _ => "normal",
    }
}

fn undo_placement(mut saved: WINDOWPLACEMENT) -> WINDOWPLACEMENT {
    // Keep the restore rectangle in Windows' workspace coordinates.
    saved.showCmd = match shown(&saved) {
        "minimized" => SW_SHOWMINIMIZED.0,
        "maximized" => SW_SHOWMAXIMIZED.0,
        _ => SW_SHOWNORMAL.0,
    } as u32;
    saved
}

fn state(cx: &mut App) -> ControlResult<Value> {
    // Keep the state API's fields and add placement data in the same workspace order.
    let mut data: Value = serde_json::from_str(&crate::state_api::json(cx)).map_err(|e| e.to_string())?;
    let windows = data["windows"].as_array_mut().ok_or("Window state is unavailable")?;
    let displays = displays();
    let handles: Vec<_> = workspaces(cx).collect();
    let open = cx.windows();
    for (mut entry, handle) in std::mem::take(windows).into_iter().zip(handles) {
        if !open.contains(&handle) {
            continue;
        }
        let hwnd = hwnd(handle, cx)?;
        let saved = placement(hwnd)?;
        let shown = shown(&saved);
        let rect = if shown == "minimized" {
            None
        } else {
            Some(bounds(rect_of(hwnd).ok_or("Window bounds are unavailable")?))
        };
        let monitor = monitor_of_window(hwnd).and_then(|h| displays.iter().position(|d| d.info.handle == h));
        entry["id"] = json!(id(handle));
        entry["hwnd"] = json!(hwnd);
        entry["shown"] = json!(shown);
        entry["bounds"] = json!(rect);
        entry["monitor"] = json!(monitor);
        windows.push(entry);
    }
    data["ok"] = json!(true);
    Ok(data)
}

fn open(path: PathBuf, new_window: bool, cx: &mut App) -> ControlResult<Value> {
    let opened = if new_window {
        crate::open_main_window_in_front_at(Some(Location::Path(path)), None, cx).is_some()
    } else {
        crate::workspace::route_ipc_shown(path.to_string_lossy().into_owned(), cx)
    };
    if !opened {
        return Err("Could not open the folder".into());
    }
    let handle = main_windows(cx).last().copied().ok_or("No window opened the folder")?;
    Ok(json!({"ok": true, "window": id(handle)}))
}

fn tiles([left, top, right, bottom]: Bounds, layout: Layout, count: usize) -> Vec<Bounds> {
    if count == 0 {
        return Vec::new();
    }
    let columns = match layout {
        Layout::Columns => count,
        Layout::Rows => 1,
        Layout::Grid => {
            let root = count.isqrt();
            root + usize::from(root * root < count)
        }
    };
    let rows = count.div_ceil(columns);
    let edge = |start: i32, end: i32, i: usize, parts: usize| {
        (i64::from(start) + (i64::from(end) - i64::from(start)) * i as i64 / parts as i64) as i32
    };
    (0..count).map(|i| {
        let (x, y) = (i % columns, i / columns);
        [edge(left, right, x, columns), edge(top, bottom, y, rows),
         edge(left, right, x + 1, columns), edge(top, bottom, y + 1, rows)]
    }).collect()
}

fn arrange(layout: Layout, windows: Option<Vec<u64>>, monitor: Option<usize>, history: &mut VecDeque<Undo>, cx: &mut App)
    -> ControlResult<(Value, Vec<(isize, Bounds)>)>
{
    let displays = displays();
    let display = match monitor {
        Some(i) => displays.get(i),
        None => displays.iter().find(|d| d.primary),
    }.ok_or("Unknown monitor")?;
    let open = main_windows(cx);
    let mut targets = Vec::new();
    let mut previous = Vec::new();
    for wanted in windows.unwrap_or_else(|| open.iter().copied().map(id).collect()) {
        let handle = open.iter().copied().find(|&h| id(h) == wanted).ok_or_else(|| format!("Unknown window {wanted}"))?;
        if previous.iter().any(|&(i, _)| i == wanted) {
            return Err(format!("Window {wanted} appears more than once"));
        }
        let hwnd = hwnd(handle, cx)?;
        previous.push((wanted, placement(hwnd)?));
        targets.push((wanted, hwnd));
    }
    let work = display.info.work;
    let mut placed = Vec::new();
    let mut moves = Vec::new();
    let bounds = tiles([work.left, work.top, work.right, work.bottom], layout, targets.len());
    for ((id, hwnd), bounds) in targets.into_iter().zip(bounds) {
        placed.push(json!({"id": id, "bounds": bounds}));
        moves.push((hwnd, bounds));
    }
    if !previous.is_empty() {
        remember(history, Undo::Arrange(previous));
    }
    Ok((json!({"ok": true, "placed": placed}), moves))
}

/// Why a layout did not fit: a window ended up bigger than its cell (its minimum size won). None when all fit.
fn misfit(moves: &[(isize, Bounds)], actual: &[Option<Bounds>]) -> Option<String> {
    let (mut need_w, mut need_h, mut over) = (1, 1, false);
    for ((_, [l, t, r, b]), got) in moves.iter().zip(actual) {
        let Some([al, at, ar, ab]) = *got else { continue };
        over |= ar - al > r - l + 2 || ab - at > b - t + 2;
        need_w = need_w.max(ar - al);
        need_h = need_h.max(ab - at);
    }
    if !over {
        return None;
    }
    let width = moves.iter().map(|m| m.1[2]).max()? - moves.iter().map(|m| m.1[0]).min()?;
    let height = moves.iter().map(|m| m.1[3]).max()? - moves.iter().map(|m| m.1[1]).min()?;
    Some(format!(
        "Windows cannot be smaller than {need_w}x{need_h} px and the work area is {width}x{height} px: at most {} fit across and {} down. The windows were put back; use fewer windows or another layout.",
        (width / need_w).max(1),
        (height / need_h).max(1)
    ))
}

fn move_window(hwnd: isize, [left, top, right, bottom]: Bounds) -> ControlResult<()> {
    if !rf_win::window::exists(hwnd) {
        return Err("Window closed before it could be moved".into());
    }
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        SetWindowPos(hwnd, None, left, top, right - left, bottom - top, SWP_NOZORDER | SWP_NOACTIVATE)
    }.map_err(|e| e.to_string())
}

fn guard_icon_dir(dir: &Path, is_dir: bool, windows: &Path) -> ControlResult<()> {
    if !is_dir {
        return Err("Path must be an existing directory".into());
    }
    if dir.parent().is_none() {
        return Err("Cannot change the icon of a drive root".into());
    }
    let dir = PathBuf::from(dir.to_string_lossy().to_uppercase());
    let windows = PathBuf::from(windows.to_string_lossy().to_uppercase());
    if dir.starts_with(windows) {
        return Err("Cannot change folder icons in the Windows directory".into());
    }
    Ok(())
}

fn icon_dir(path: &Path) -> ControlResult<PathBuf> {
    let dir = path.canonicalize().map_err(|e| format!("Could not resolve folder path: {e}"))?;
    let windows = std::env::var_os("WINDIR").ok_or("Windows directory is unavailable")?;
    let windows = PathBuf::from(windows).canonicalize().map_err(|e| format!("Could not resolve Windows directory: {e}"))?;
    guard_icon_dir(&dir, dir.is_dir(), &windows)?;
    Ok(dir)
}

fn ico_bytes(path: &Path) -> ControlResult<Vec<u8>> {
    use image::ImageFormat;
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
    let format = match ext.as_str() {
        "ico" => ImageFormat::Ico,
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::WebP,
        _ => return Err("Image must be an ICO, PNG, JPEG, or WebP file".into()),
    };
    if !path.is_file() {
        return Err("Image must be an existing file".into());
    }
    let file = File::open(path).map_err(|e| format!("Could not open image: {e}"))?;
    let mut bytes = Vec::new();
    file.take(ICON_LIMIT + 1).read_to_end(&mut bytes).map_err(|e| format!("Could not read image: {e}"))?;
    if bytes.len() as u64 > ICON_LIMIT {
        return Err("Image exceeds 32 MiB".into());
    }
    if format == ImageFormat::Ico {
        return Ok(bytes);
    }
    let rgba = image::ImageReader::with_format(Cursor::new(bytes), format).decode()
        .map_err(|e| format!("Could not decode image: {e}"))?.into_rgba8();
    let picture = rf_convert::Picture { width: rgba.width(), height: rgba.height(), rgba: rgba.as_raw() };
    rf_convert::encode_picture(picture, rf_convert::PictureFormat::Ico, &rf_convert::PictureOptions::default())
        .map_err(|e| format!("Could not encode icon: {e}"))
}

fn store_name(bytes: &[u8]) -> String {
    format!("{:x}.ico", Sha256::digest(bytes))
}

fn store_icon(bytes: &[u8]) -> std::io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = crate::settings::app_dir().ok_or_else(|| std::io::Error::other("Settings folder is unavailable"))?.join("folder-icons");
    fs::create_dir_all(&dir)?;
    let dir = std::path::absolute(dir)?;
    let stored = dir.join(store_name(bytes));
    if stored.is_file() {
        return Ok(stored);
    }
    let temp = dir.join(format!(".{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&temp)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let saved = written.and_then(|()| fs::rename(&temp, &stored));
    if saved.is_err() {
        let _ = fs::remove_file(temp);
    }
    saved.map(|()| stored)
}

fn ini_attributes(path: &Path) -> std::io::Result<Option<u32>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 => {
            Ok(Some(meta.file_attributes()))
        }
        Ok(_) => Err(std::io::Error::other("desktop.ini must be a regular file")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn icon_state(dir: &Path) -> std::io::Result<IconState> {
    let path = dir.join("desktop.ini");
    let ini = match ini_attributes(&path)? {
        Some(attrs) => Some((fs::read(&path)?, attrs)),
        None => None,
    };
    let readonly = fs::metadata(dir)?.file_attributes() & FILE_ATTRIBUTE_READONLY.0 != 0;
    Ok(IconState { ini, readonly })
}

fn set_attributes(path: &Path, attrs: u32) -> std::io::Result<()> {
    let wide = rf_win::wide::wide(path);
    unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(attrs)) }
        .map_err(|e| std::io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
}

fn restore_icon(dir: &Path, previous: IconState) -> std::io::Result<()> {
    let path = dir.join("desktop.ini");
    let attrs = fs::metadata(dir)?.file_attributes();
    let existing = ini_attributes(&path)?;
    if existing.is_some_and(|attrs| attrs != FILE_ATTRIBUTE_NORMAL.0) {
        set_attributes(&path, FILE_ATTRIBUTE_NORMAL.0)?;
    }
    let restored = match previous.ini {
        Some((bytes, attrs)) => fs::write(&path, bytes).and_then(|()| set_attributes(&path, attrs)),
        None if existing.is_some() => fs::remove_file(&path),
        None => Ok(()),
    };
    if restored.is_err() && let Some(current) = existing {
        let _ = set_attributes(&path, current);
    }
    restored?;
    let with_readonly = if previous.readonly {
        attrs | FILE_ATTRIBUTE_READONLY.0
    } else {
        attrs & !FILE_ATTRIBUTE_READONLY.0
    };
    if with_readonly != attrs {
        set_attributes(dir, with_readonly)?;
    }
    let wide = rf_win::wide::wide(dir);
    unsafe { SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(wide.as_ptr().cast()), None) };
    Ok(())
}

fn apply_folder_icon(dir: PathBuf, stored: &str, deadline: Instant) -> ControlResult<Undo> {
    let previous = icon_state(&dir).map_err(|e| format!("Could not record the previous folder icon: {e}"))?;
    time_left(deadline)?;
    if let Err(e) = set_folder_icon(&dir, Some((stored, 0))) {
        return match restore_icon(&dir, previous) {
            Ok(()) => Err(format!("Could not set folder icon: {e}")),
            Err(restore) => Err(format!("Could not set folder icon: {e}. Could not restore the previous icon: {restore}")),
        };
    }
    Ok(Undo::Icon { dir, previous })
}

fn change_icon(path: &Path, image: &Path, deadline: Instant) -> ControlResult<(String, Undo)> {
    let dir = icon_dir(path)?;
    let bytes = ico_bytes(image)?;
    time_left(deadline)?;
    let stored = store_icon(&bytes).map_err(|e| format!("Could not store icon: {e}"))?.to_string_lossy().into_owned();
    if icon_dir(&dir)? != dir {
        return Err("Folder path changed before setting its icon".into());
    }
    let change = apply_folder_icon(dir, &stored, deadline)?;
    Ok((stored, change))
}

fn take_undo(history: &mut VecDeque<Undo>) -> ControlResult<Undo> {
    history.pop_back().ok_or_else(|| "nothing to undo".into())
}

fn undo_icon(dir: PathBuf, previous: IconState, deadline: Instant) -> ControlResult<()> {
    if icon_dir(&dir)? != dir {
        return Err("Folder path changed before restoring its icon".into());
    }
    time_left(deadline)?;
    restore_icon(&dir, previous).map_err(|e| format!("Could not restore folder icon: {e}"))
}

async fn undo(history: &mut VecDeque<Undo>, deadline: Instant, cx: &mut AsyncApp) -> ControlResult<Value> {
    let change = match take_undo(history)? {
        Undo::Icon { dir, previous } => {
            cx.background_executor().spawn(async move { undo_icon(dir, previous, deadline) }).await?;
            "icon"
        }
        Undo::Arrange(previous) => {
            let targets = cx.update(|cx| {
                let open = main_windows(cx);
                let mut targets = Vec::new();
                for (i, placement) in previous {
                    if let Some(handle) = open.iter().copied().find(|&h| id(h) == i) {
                        targets.push((hwnd(handle, cx)?, undo_placement(placement)));
                    }
                }
                Ok::<_, String>(targets)
            })?;
            // SetWindowPlacement can also deliver resize messages before it returns.
            let mut first_error = None;
            for (hwnd, saved) in targets {
                if rf_win::window::exists(hwnd)
                    && let Err(e) = unsafe { SetWindowPlacement(HWND(hwnd as *mut _), &saved) }
                {
                    log::warn!("control pipe: could not restore window {hwnd:#x}: {e}");
                    first_error.get_or_insert_with(|| format!("Could not restore window placement: {e}"));
                }
            }
            if let Some(e) = first_error {
                return Err(e);
            }
            "arrange"
        }
    };
    Ok(json!({"ok": true, "undid": change}))
}

fn cli_reply(reply: Option<String>) -> (i32, String) {
    match reply {
        Some(reply) => {
            let ok = serde_json::from_str::<Value>(&reply).ok().and_then(|v| v["ok"].as_bool());
            match ok {
                Some(true) => (0, reply),
                Some(false) => (1, reply),
                None => (1, error("Invalid reply from Nitro Explorer").to_string()),
            }
        }
        None => (2, error(NOT_RUNNING).to_string()),
    }
}

pub(crate) fn cli_main() -> i32 {
    if test_copy_needs_pipe() {
        crate::state_api::write_out(&error("a test copy needs NITRO_EXPLORER_CONTROL_PIPE").to_string());
        return 2;
    }
    let (code, reply) = match std::env::args().nth(2) {
        Some(line) if line.trim_end().contains('\n') => (1, error("Expected a single JSON request line").to_string()),
        Some(line) => cli_reply(rf_win::nx_pipe::ask(&line, TIMEOUT)),
        None => (1, error("Expected a JSON request after --control").to_string()),
    };
    crate::state_api::write_out(&reply);
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_state() {
        assert_eq!(parse(r#"{"cmd":"state"}"#).unwrap(), Request::State {});
    }

    #[test]
    fn parses_open() {
        assert_eq!(parse(r#"{"cmd":"open","path":"C:\\work","new_window":true}"#).unwrap(),
            Request::Open { path: r"C:\work".into(), new_window: true });
    }

    #[test]
    fn parses_arrange_with_defaults_and_explicit_targets() {
        assert_eq!(parse(r#"{"cmd":"arrange","layout":"grid"}"#).unwrap(),
            Request::Arrange { layout: Layout::Grid, windows: None, monitor: None });
        assert_eq!(parse(r#"{"cmd":"arrange","layout":"rows","windows":[7,4],"monitor":2}"#).unwrap(),
            Request::Arrange { layout: Layout::Rows, windows: Some(vec![7, 4]), monitor: Some(2) });
    }

    #[test]
    fn parses_icon() {
        assert_eq!(parse(r#"{"cmd":"icon","path":"C:\\work","image":"C:\\art.png"}"#).unwrap(),
            Request::Icon { path: r"C:\work".into(), image: r"C:\art.png".into() });
    }

    #[test]
    fn parses_undo() {
        assert_eq!(parse(r#"{"cmd":"undo"}"#).unwrap(), Request::Undo {});
    }

    #[test]
    fn refuses_unknown_fields() {
        assert!(parse(r#"{"cmd":"state","extra":0}"#).unwrap_err().contains("unknown field"));
        assert!(parse(r#"{"cmd":"undo","extra":0}"#).unwrap_err().contains("unknown field"));
        assert!(parse(r#"{"cmd":"arrange","layout":"columns","extra":0}"#).unwrap_err().contains("unknown field"));
    }

    #[test]
    fn refuses_unknown_commands() {
        assert!(parse(r#"{"cmd":"close"}"#).unwrap_err().contains("unknown variant"));
    }

    #[test]
    fn refuses_bad_json_and_non_object_requests() {
        for invalid in [r#"{"cmd":"state""#, r#"{"cmd":"state"} {}"#, "null", r#"["state",{}]"#] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
    }

    const WORK: Bounds = [-27, 23, 74, 124];

    #[test]
    fn a_layout_whose_cells_are_under_the_minimum_size_is_refused_with_what_fits() {
        let cells = tiles([0, 30, 2560, 1440], Layout::Columns, 3);
        let moves: Vec<(isize, Bounds)> = cells.iter().map(|&c| (1, c)).collect();
        assert_eq!(misfit(&moves, &cells.iter().map(|&c| Some(c)).collect::<Vec<_>>()), None);
        // the minimum (1102 px wide at 150 %) won in every cell
        let grown: Vec<Option<Bounds>> = cells.iter().map(|&[l, t, _, b]| Some([l, t, l + 1102, b])).collect();
        let message = misfit(&moves, &grown).unwrap();
        assert!(message.contains("1102x1410") && message.contains("at most 2 fit across and 1 down"), "{message}");
        // a window that closed meanwhile is not held against the layout
        assert_eq!(misfit(&moves, &[None, None, None]), None);
    }

    #[test]
    fn tiles_columns_with_no_gaps() {
        for (n, edges) in [
            (1, vec![-27, 74]),
            (2, vec![-27, 23, 74]),
            (3, vec![-27, 6, 40, 74]),
            (5, vec![-27, -7, 13, 33, 53, 74]),
        ] {
            let expected: Vec<_> = edges.windows(2).map(|x| [x[0], 23, x[1], 124]).collect();
            assert_eq!(tiles(WORK, Layout::Columns, n), expected);
        }
    }

    #[test]
    fn tiles_rows_with_no_gaps() {
        for (n, edges) in [
            (1, vec![23, 124]),
            (2, vec![23, 73, 124]),
            (3, vec![23, 56, 90, 124]),
            (5, vec![23, 43, 63, 83, 103, 124]),
        ] {
            let expected: Vec<_> = edges.windows(2).map(|y| [-27, y[0], 74, y[1]]).collect();
            assert_eq!(tiles(WORK, Layout::Rows, n), expected);
        }
    }

    #[test]
    fn tiles_grid_in_row_major_order() {
        assert_eq!(tiles(WORK, Layout::Grid, 1), [WORK]);
        assert_eq!(tiles(WORK, Layout::Grid, 2), [[-27, 23, 23, 124], [23, 23, 74, 124]]);
        assert_eq!(tiles(WORK, Layout::Grid, 3), [[-27, 23, 23, 73], [23, 23, 74, 73], [-27, 73, 23, 124]]);
        assert_eq!(tiles(WORK, Layout::Grid, 5), [
            [-27, 23, 6, 73], [6, 23, 40, 73], [40, 23, 74, 73], [-27, 73, 6, 124], [6, 73, 40, 124],
        ]);
        assert!(tiles(WORK, Layout::Grid, 0).is_empty());
    }

    #[test]
    fn refuses_drive_roots_for_icons() {
        assert!(guard_icon_dir(Path::new(r"\\?\C:\"), true, Path::new(r"\\?\C:\Windows")).unwrap_err().contains("drive root"));
    }

    #[test]
    fn refuses_windows_subfolders_case_insensitively() {
        let windows = Path::new(r"\\?\C:\Windows");
        assert!(guard_icon_dir(Path::new(r"\\?\c:\WINDOWS\System32"), true, windows).is_err());
        assert!(guard_icon_dir(Path::new(r"\\?\C:\Windows.old"), true, windows).is_ok());
    }

    #[test]
    fn refuses_file_paths_for_icons() {
        let file = std::env::current_exe().unwrap();
        assert!(file.is_file());
        assert!(guard_icon_dir(&file, file.is_dir(), Path::new(r"C:\Windows")).unwrap_err().contains("directory"));
    }

    #[test]
    fn icon_names_use_the_stored_bytes() {
        assert_eq!(store_name(b"icon"), store_name(b"icon"));
        assert_ne!(store_name(b"icon"), store_name(b"other icon"));
        assert_eq!(store_name(b"icon").len(), 64 + ".ico".len());
        assert!(store_name(b"icon").ends_with(".ico"));
    }

    #[test]
    fn undo_history_keeps_twenty_and_pops_newest_first() {
        let mut history = VecDeque::new();
        for i in 0..25 {
            remember(&mut history, i);
        }
        assert_eq!(history.len(), 20);
        for i in (5..25).rev() {
            assert_eq!(history.pop_back(), Some(i));
        }
        assert_eq!(history.pop_back(), None);
    }

    #[test]
    fn undo_placement_uses_the_restore_rectangle_and_show_state() {
        use windows::Win32::Foundation::RECT;
        let normal = RECT { left: -220, top: 80, right: 35, bottom: 600 };
        for (before, name, after) in [
            (SW_RESTORE, "normal", SW_SHOWNORMAL),
            (SW_SHOWMINIMIZED, "minimized", SW_SHOWMINIMIZED),
            (SW_SHOWMAXIMIZED, "maximized", SW_SHOWMAXIMIZED),
        ] {
            let saved = WINDOWPLACEMENT { showCmd: before.0 as u32, rcNormalPosition: normal, ..Default::default() };
            assert_eq!(shown(&saved), name);
            let undo = undo_placement(saved);
            assert_eq!(undo.showCmd, after.0 as u32);
            assert_eq!(undo.rcNormalPosition, normal);
        }
    }

    struct TempFolder(PathBuf);

    impl TempFolder {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let name = format!("nx-icon-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
            let path = std::env::temp_dir().join(name);
            fs::create_dir(&path).unwrap();
            Self(path.canonicalize().unwrap())
        }
    }

    impl Drop for TempFolder {
        fn drop(&mut self) {
            let ini = self.0.join("desktop.ini");
            let _ = set_attributes(&ini, FILE_ATTRIBUTE_NORMAL.0);
            let _ = fs::remove_file(ini);
            let _ = set_attributes(&self.0, FILE_ATTRIBUTE_NORMAL.0);
            let _ = fs::remove_dir(&self.0);
        }
    }

    fn check_icon_undo(folder: &Path) {
        let before = icon_state(folder).unwrap();
        let deadline = Instant::now() + TIMEOUT;
        let change = apply_folder_icon(folder.to_path_buf(), r"C:\icons\test.ico", deadline).unwrap();
        assert_eq!(rf_win::folder_custom::folder_icon(folder), Some((r"C:\icons\test.ico".into(), 0)));
        assert_ne!(icon_state(folder).unwrap(), before);
        let Undo::Icon { dir, previous } = change else { panic!("expected icon undo") };
        undo_icon(dir, previous, deadline).unwrap();
        assert_eq!(icon_state(folder).unwrap(), before);
    }

    #[test]
    fn icon_undo_restores_legacy_ini_bytes_and_attributes() {
        use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
        let folder = TempFolder::new();
        let ini = folder.0.join("desktop.ini");
        fs::write(&ini, "[.ShellClassInfo]\r\nIconFile=legacy.dll\r\nIconIndex=-4\r\nInfoTip=café\r\n").unwrap();
        set_attributes(&ini, (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_READONLY).0).unwrap();
        set_attributes(&folder.0, FILE_ATTRIBUTE_READONLY.0).unwrap();
        check_icon_undo(&folder.0);
    }

    #[test]
    fn icon_undo_removes_a_new_ini_and_clears_folder_readonly() {
        let folder = TempFolder::new();
        assert_eq!(icon_state(&folder.0).unwrap(), IconState { ini: None, readonly: false });
        check_icon_undo(&folder.0);
    }

    #[test]
    fn a_failed_undo_leaves_the_older_change_available() {
        let folder = TempFolder::new();
        let mut history = VecDeque::from([
            Undo::Arrange(Vec::new()),
            Undo::Icon { dir: folder.0.join("missing"), previous: IconState { ini: None, readonly: false } },
        ]);
        let Undo::Icon { dir, previous } = take_undo(&mut history).unwrap() else { panic!("expected icon undo") };
        assert!(undo_icon(dir, previous, Instant::now() + TIMEOUT).is_err());
        assert!(matches!(take_undo(&mut history), Ok(Undo::Arrange(_))));
        assert_eq!(take_undo(&mut history).err().as_deref(), Some("nothing to undo"));
    }

    #[test]
    fn cli_maps_replies_to_exit_codes() {
        for (line, code) in [(r#"{"ok":true}"#, 0), (r#"{"ok":false,"error":"no"}"#, 1)] {
            assert_eq!(cli_reply(Some(line.into())), (code, line.into()));
        }
        let (code, reply) = cli_reply(None);
        assert_eq!(code, 2);
        assert_eq!(serde_json::from_str::<Value>(&reply).unwrap(), error(NOT_RUNNING));
    }
}
