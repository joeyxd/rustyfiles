//! nx: Halo, the right click of Nitro: the Explorer offers each right click to Nitro's app (a bounded COPYDATA message) and
//! runs what the person picks there with its own commands. "Más" is nx_halo_list.rs. The wire: product/halo/CONTRACT.md.
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, mpsc};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::{StreamExt, channel::{mpsc as async_mpsc, oneshot}};
use gpui::{AnyWindowHandle, App, Context, Entity, Pixels, Point, WeakEntity, Window};
use serde::Deserialize;
use serde_json::json;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW, Performance::QueryPerformanceCounter};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::folder_view::FolderView;
use crate::fluent_menu::MenuView;
use crate::nx_halo_list::{self as list, Listed};
use crate::nx_halo_own::{self as own, Own};

const MAGIC: usize = 0x4E48414C;
const LIMIT: usize = 4096;
/// The class of the hidden window that takes the right click in Nitro's app: Halo's own door, apart from Orbit.
const DOOR: windows::core::PCWSTR = w!("NitroHaloDoor");

fn kind(background: bool, count: usize, single_dir: bool) -> &'static str {
    match (background, count, single_dir) {
        (true, _, _) | (_, 0, _) => "folderBackground",
        (false, 1, true) => "folder",
        (false, 1, false) => "file",
        _ => "multi",
    }
}

/// What this Explorer can do, told with each opening: 2 = it runs every place and hands its menu over as data, 3 = it also
/// tells Max what was clicked.
const HALF: u8 = 3;
/// The most things named to Max, and the most one message holds: the rest is only counted.
const TOLD: usize = 100;
const TOLD_BYTES: usize = 64 * 1024;
/// How long a pick waits for the Explorer's own thread to look at its target. Past it the answer is "gone" and nothing runs:
/// the window has just been given the keyboard back and may be drawing, so it is not a short time.
const LOOK: Duration = Duration::from_millis(500);
/// A press on an item that stays still this long opens the ring under the held button (the flick); one that moves before it is
/// a drag with the right button, as ever. The desktop's half waits the same.
const HOLD: Duration = Duration::from_millis(180);

/// What the door's answer means: whether the ring is up, and whether its page follows the button that is still held.
fn shown(answer: Option<usize>) -> (bool, bool) { (matches!(answer, Some(1 | 4)), answer == Some(4)) }

fn right_down() -> bool { unsafe { GetKeyState(VK_RBUTTON.0 as i32) < 0 } }

#[allow(clippy::too_many_arguments)]
fn open_json(id: &str, kind: &str, count: usize, mut label: &str, x: i32, y: i32, t0: i64, off: &[&str], held: bool, own: &str) -> Vec<u8> {
    loop {
        let bytes = serde_json::to_vec(&json!({"half":HALF,"off":off,"held":held,"own":own,"v":1,"type":"halo:open","context":id,"kind":kind,"count":count,"label":label,"x":x,"y":y,"t0":t0})).unwrap();
        if bytes.len() <= LIMIT || label.is_empty() { return bytes; }
        let mut end = label.len().saturating_sub(bytes.len() - LIMIT).max(label.len() / 2).min(LIMIT);
        while !label.is_char_boundary(end) { end -= 1; }
        label = &label[..end];
    }
}

#[derive(Debug, Deserialize)]
struct Act {
    v: u32,
    #[serde(rename = "type")]
    message_type: String,
    context: String,
    request: u64,
    action: String,
}

fn parse_act(bytes: &[u8]) -> Option<Act> {
    if bytes.len() > LIMIT { return None; }
    let act: Act = serde_json::from_slice(bytes).ok()?;
    (act.v == 1 && act.message_type == "halo:act" && act.context.len() <= 64).then_some(act)
}

/// What a pick runs. Each one is a command the Explorer's own menu has.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pick { Open, Rename, Copy, Cut, Properties, Share, Paste, NewFolder, NewText, Terminal, Undo, OwnMenu, WindowsMenu, List, Max, Own(Own), Row(u32) }

fn pick(action: &str) -> Option<Pick> {
    Some(match action {
        "win.open" | "many.open" => Pick::Open,
        "win.rename" | "many.rename" => Pick::Rename,
        "win.copy" => Pick::Copy,
        "win.cut" => Pick::Cut,
        "win.properties" => Pick::Properties,
        "share.windows" => Pick::Share,
        "win.paste" => Pick::Paste,
        "win.newFolder" => Pick::NewFolder,
        "new.text" => Pick::NewText,
        "win.terminal" => Pick::Terminal,
        "win.undo" => Pick::Undo,
        // (the first Nitro with Halo: "Más" was this menu, drawn by the Explorer)
        "ui.more" => Pick::OwnMenu,
        "ui.shellMenu" => Pick::WindowsMenu,
        "ui.list" => Pick::List,
        "ui.max" => Pick::Max,
        _ => match own::pick(action) { Some(own) => Pick::Own(own), None => Pick::Row(action.strip_prefix("row:")?.parse().ok()?) },
    })
}

impl Pick {
    /// The commands of items never run on a folder's empty area, nor the other way round: what they would take is not
    /// what was clicked.
    fn fits(self, background: bool) -> bool {
        match self {
            Pick::Open | Pick::Rename | Pick::Copy | Pick::Cut | Pick::Properties | Pick::Share | Pick::Own(_) => !background,
            Pick::Paste | Pick::NewFolder | Pick::NewText | Pick::Terminal | Pick::Undo => background,
            Pick::OwnMenu | Pick::WindowsMenu | Pick::List | Pick::Max | Pick::Row(_) => true,
        }
    }
}

/// The answer to a pick (1 it runs, 2 its target is gone, 0 not a command here) and whether this one runs it.
/// `same`: the window, the folder and the items are the ones that were clicked. `has_row`: the list still holds a row.
/// `told`: something of it can be named to Max.
fn answer(act: &Act, id: &str, background: bool, same: bool, told: bool, has_row: impl Fn(u32) -> bool, seen: &HashSet<u64>) -> (isize, bool) {
    let Some(pick) = pick(&act.action).filter(|pick| pick.fits(background)) else { return (0, false) };
    if act.context != id || !same { return (2, false); }
    if seen.contains(&act.request) { return (1, false); }
    if matches!(pick, Pick::Row(row) if !has_row(row)) || pick == Pick::Max && !told { return (2, false); }
    (1, true)
}

/// What Max is told: the clicked things, or the folder of an empty area; only those with a path of their own on the disk.
fn for_max(items: &[PathBuf], dir: &Path, background: bool) -> Vec<PathBuf> {
    // (the disk is asked only when a name in the path looks like an archive: an offline network path would hang)
    let on_disk = |path: &&PathBuf| path.is_absolute() && path.to_str().is_some() && !rf_win::ftp::is_remote(path)
        && rf_core::Location::Path((*path).clone()).cloud_address().is_none() && crate::archive_view::split_inside(path).is_none();
    if background { return Some(dir.to_path_buf()).iter().filter(on_disk).cloned().collect(); }
    items.iter().filter(on_disk).cloned().collect()
}

/// The message with them: as many as fit, all of them counted.
fn files_json(id: &str, paths: &[PathBuf]) -> Vec<u8> {
    let mut names: Vec<&str> = paths.iter().filter_map(|path| path.to_str()).take(TOLD).collect();
    loop {
        let bytes = serde_json::to_vec(&json!({"v":1,"type":"halo:files","context":id,"count":paths.len(),"paths":names})).unwrap();
        if bytes.len() <= TOLD_BYTES || names.len() <= 1 { return bytes; }
        names.truncate(names.len() / 2);
    }
}

/// Tells Nitro's app, on a thread of its own: it opens a new chat, so it may take the front from this program.
fn tell_max(mut bytes: Vec<u8>) {
    let Some(reply) = REPLY_HWND.with_borrow(|h| *h) else { return };
    std::thread::spawn(move || {
        unsafe {
            if let Ok(door) = FindWindowW(DOOR, None) {
                let mut app = 0;
                GetWindowThreadProcessId(door, Some(&mut app));
                let _ = AllowSetForegroundWindow(app);
            }
        }
        let answer = to_door(&mut bytes, reply, 1000);
        log_line(|| format!("explorer max answer={}", answer.map_or(-1, |n| n as isize)));
    });
}

fn same_selection(before: &[PathBuf], after: &[PathBuf]) -> bool {
    before == after || (before.len() == after.len()
        && before.iter().collect::<HashSet<_>>() == after.iter().collect::<HashSet<_>>())
}

struct Opening {
    id: String,
    items: Vec<PathBuf>,
    // Background clicks have no target items, but the view may still have a cursor item.
    selection: Vec<PathBuf>,
    dir: PathBuf,
    location: rf_core::Location,
    background: bool,
    /// Its number, for the menu built for its list.
    number: u32,
    list: Option<Listed>,
    anchor: Point<Pixels>,
    view: WeakEntity<FolderView>,
    window: AnyWindowHandle,
    seen: HashSet<u64>,
}

impl Opening {
    fn valid(&self, cx: &App) -> bool {
        cx.windows().contains(&self.window) && self.view.upgrade().is_some_and(|view| {
            let view = view.read(cx);
            same_selection(&self.selection, &view.selection_paths()) && view.menu_dir(&self.items).as_ref() == Some(&self.dir)
                && *view.location() == self.location
        })
    }
    /// What the pick runs, looked at now.
    fn answer(&self, act: &Act, cx: &App) -> (isize, bool) {
        let told = act.action != "ui.max" || !for_max(&self.items, &self.dir, self.background).is_empty();
        let same = self.valid(cx) && own::pick(&act.action).is_none_or(|own| own.fits(self.items.len()));
        answer(act, &self.id, self.background, same, told, |row| self.has_row(row), &self.seen)
    }
    fn has_row(&self, row: u32) -> bool { self.list.as_ref().is_some_and(|list| list.run_of(row).is_some()) }
}

struct Incoming {
    act: Act,
    answer: mpsc::Sender<isize>,
    replied: oneshot::Receiver<()>,
}

thread_local! {
    static OPENING: RefCell<Option<Opening>> = const { RefCell::new(None) };
    static REPLY: RefCell<Option<async_mpsc::UnboundedSender<Incoming>>> = const { RefCell::new(None) };
    static REPLY_HWND: RefCell<Option<isize>> = const { RefCell::new(None) };
}

fn log_path() -> Option<&'static std::ffi::OsString> {
    static PATH: OnceLock<Option<std::ffi::OsString>> = OnceLock::new();
    PATH.get_or_init(|| std::env::var_os("NITRO_HALO_PROOF_LOG")).as_ref()
}

fn log_line(line: impl FnOnce() -> String) {
    let Some(path) = log_path() else { return };
    static LOGGER: OnceLock<mpsc::Sender<String>> = OnceLock::new();
    let tx = LOGGER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            use std::io::Write;
            while let Ok(line) = rx.recv() {
                if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                    let _ = writeln!(file, "{line}");
                }
            }
        });
        tx
    });
    let _ = tx.send(line());
}

pub(crate) fn menu_start() -> Option<Instant> { log_path().map(|_| Instant::now()) }

fn single_dir(view: &FolderView, cx: &App, items: &[PathBuf]) -> bool {
    items.len() == 1 && view.name_selection(cx).first().is_some_and(|(_, dir)| *dir)
}

pub(crate) fn menu_shown(start: Option<Instant>, view: &FolderView, items: &[PathBuf], background: bool, cx: &App) {
    let Some(start) = start else { return };
    let ms = start.elapsed().as_secs_f64() * 1000.;
    let kind = kind(background, items.len(), single_dir(view, cx, items));
    log_line(|| format!("explorer menu kind={kind} count={} build_ms={ms:.3}", items.len()));
}

fn log_act(act: Option<&Act>, answer: isize) {
    // Only wire identifiers are written, even for a malformed or unknown action.
    fn token(s: &str) -> &str {
        if !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) { s } else { "-" }
    }
    log_line(|| {
        let (context, action) = act.map(|a| (token(&a.context), token(&a.action))).unwrap_or(("-", "-"));
        format!("explorer act context={context} action={action} answer={answer}")
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg != WM_COPYDATA { return unsafe { DefWindowProcW(hwnd, msg, wp, lp) }; }
    let act = if lp.0 != 0 {
        let cds = unsafe { &*(lp.0 as *const COPYDATASTRUCT) };
        if cds.dwData == MAGIC && cds.cbData as usize <= LIMIT && !cds.lpData.is_null() {
            parse_act(unsafe { std::slice::from_raw_parts(cds.lpData.cast(), cds.cbData as usize) })
        } else { None }
    } else { None };
    let Some(act) = act else { log_act(None, 0); return LRESULT(0) };
    if pick(&act.action).is_none() { log_act(Some(&act), 0); return LRESULT(0); }
    let (tx, rx) = mpsc::channel();
    let (replied, gate) = oneshot::channel();
    let context = act.context.clone();
    let action = act.action.clone();
    let sent = REPLY.with_borrow(|sender| sender.as_ref().is_some_and(|s| s.unbounded_send(Incoming { act, answer: tx, replied: gate }).is_ok()));
    let result = if sent { rx.recv_timeout(LOOK).unwrap_or(2) } else { 2 };
    // Release the synchronous sender before allowing the GPUI task to perform the pick.
    if unsafe { ReplyMessage(LRESULT(result)) }.as_bool() && result == 1 { let _ = replied.send(()); }
    log_line(|| format!("explorer act context={} action={} answer={result}",
        if context.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) { &context } else { "-" }, action));
    LRESULT(result)
}

/// At the Explorer's start, so that the first right click does not wait for the reply thread.
pub(crate) fn start(cx: &mut App) { start_reply(cx); }

fn start_reply(cx: &mut App) -> Option<isize> {
    if let Some(hwnd) = REPLY_HWND.with_borrow(|h| *h) { return Some(hwnd); }
    let (sender, mut receiver) = async_mpsc::unbounded::<Incoming>();
    let (tx, rx) = mpsc::sync_channel(0);
    std::thread::Builder::new().name("nx-halo-reply".into()).spawn(move || unsafe {
        REPLY.with_borrow_mut(|s| *s = Some(sender));
        let class = w!("NitroExplorerHaloReply");
        let instance = GetModuleHandleW(None).unwrap_or_default();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: instance.into(), lpszClassName: class, ..Default::default() });
        let hwnd = CreateWindowExW(Default::default(), class, w!(""), Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(instance.into()), None).ok();
        if tx.send(hwnd.map(|h| h.0 as isize)).is_err() {
            if let Some(hwnd) = hwnd { let _ = DestroyWindow(hwnd); }
            return;
        }
        if hwnd.is_none() { return; }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 { let _ = TranslateMessage(&msg); DispatchMessageW(&msg); }
    }).ok()?;
    let hwnd = rx.recv_timeout(Duration::from_millis(60)).ok().flatten()?;
    REPLY_HWND.with_borrow_mut(|h| *h = Some(hwnd));
    cx.spawn(async move |cx| {
        while let Some(Incoming { act, answer: tx, replied }) = receiver.next().await {
            let (result, fresh) = cx.update(|cx| OPENING.with_borrow(|opening| {
                opening.as_ref().map_or((2, false), |o| o.answer(&act, cx))
            }));
            if tx.send(result).is_ok() && fresh && replied.await.is_ok() {
                let _ = cx.update(|cx| run(&act, cx));
            }
        }
    }).detach();
    Some(hwnd)
}

/// Looks at the target once more and runs the pick in the same turn of the Explorer's thread: nothing can come between.
fn run(act: &Act, cx: &mut App) {
    let opening = OPENING.with_borrow_mut(|opening| {
        let o = opening.as_mut()?;
        if !o.answer(act, cx).1 { return None; }
        o.seen.insert(act.request);
        let pick = pick(&act.action)?;
        if pick == Pick::Max { tell_max(files_json(&o.id, &for_max(&o.items, &o.dir, o.background))); return None; }
        let row = match pick { Pick::Row(row) => Some(o.list.as_ref()?.run_of(row)?), _ => None };
        Some((pick, row, o.view.clone(), o.window, o.items.clone(), o.dir.clone(), o.background, o.anchor, o.number))
    });
    let Some((pick, row, view, window, items, dir, background, anchor, number)) = opening else { return };
    let _ = window.update(cx, |_, window, cx| {
        // A row runs what the Explorer's own menu would, which takes the view itself.
        if let Some(row) = row { return row(window, cx); }
        let _ = view.update(cx, |view, cx| match pick {
            Pick::Open => view.open_from_menu(cx),
            Pick::Rename => view.rename_selection(window, cx),
            Pick::Copy => view.copy_to_clipboard(rf_win::fileops::Transfer::Copy, window, cx),
            Pick::Cut => view.copy_to_clipboard(rf_win::fileops::Transfer::Move, window, cx),
            Pick::Properties => view.properties(cx),
            Pick::Share => view.share(window, cx),
            Pick::Paste => view.paste(window, cx),
            Pick::NewFolder => view.create_new(true, window, cx),
            Pick::NewText => view.create_new(false, window, cx),
            Pick::Terminal => crate::ctx_menu::open_terminal(dir),
            Pick::Undo => crate::undo::undo(cx),
            Pick::OwnMenu => view.show_halo_menu(items, dir, background, Some(anchor - window.bounds().origin), menu_start(), window, cx),
            Pick::WindowsMenu => view.show_native_menu(background, window, cx),
            // With every command, as Shift+right click has them: the list is where all of them are.
            Pick::List => crate::ctx_menu::with_options(|| view.show_halo_menu(items, dir, background, Some(list::nowhere(number)), None, window, cx)),
            Pick::Own(own) => own.run(view, items, window, cx),
            Pick::Max | Pick::Row(_) => {}
        });
    });
}

/// A menu was made for the list (ctx_menu.rs calls this for every menu; only a hidden one is ours): its rows go to Nitro
/// now and again each time the Explorer fills more of it.
pub(crate) fn listed(menu: &Entity<MenuView>, pos: Point<Pixels>, cx: &mut App) {
    let Some(number) = list::hidden(pos) else { return };
    let ours = OPENING.with_borrow_mut(|opening| opening.as_mut().filter(|o| o.number == number).map(|o| o.list = Some(Listed::new(menu.clone()))).is_some());
    if !ours { return; }
    let watch = cx.observe(menu, move |_, cx| tell(number, cx));
    OPENING.with_borrow_mut(|opening| if let Some(list) = opening.as_mut().and_then(|o| o.list.as_mut()) { list.watch = Some(watch); });
    tell(number, cx);
}

fn tell(number: u32, cx: &App) {
    let Some(reply) = REPLY_HWND.with_borrow(|h| *h) else { return };
    OPENING.with_borrow_mut(|opening| {
        let Some(o) = opening.as_mut().filter(|o| o.number == number) else { return };
        if let Some(rows) = &mut o.list { list::post(&o.id, rows.messages(&o.id, cx), reply); }
    });
}

/// One message to Halo's door in Nitro's app; what it answered.
pub(crate) fn to_door(bytes: &mut [u8], reply: isize, wait_ms: u32) -> Option<usize> {
    let door = unsafe { FindWindowW(DOOR, None) }.ok().filter(|door| !door.is_invalid())?;
    let cds = COPYDATASTRUCT { dwData: MAGIC, cbData: bytes.len() as u32, lpData: bytes.as_mut_ptr().cast() };
    let mut answer = 0;
    let sent = unsafe { SendMessageTimeoutW(door, WM_COPYDATA, WPARAM(reply as usize), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG | SMTO_BLOCK, wait_ms, Some(&mut answer)) };
    (sent.0 != 0).then_some(answer)
}

/// What cannot be done right now, by the maps' reason names.
fn off(background: bool, dir: &Path) -> Vec<&'static str> {
    if !background { return Vec::new(); }
    [("clipboardEmpty", !rf_win::clipboard::can_paste()), ("nothingToUndo", crate::undo::next_labels().0.is_none()), ("noTerminal", !crate::ctx_menu::can_open_terminal(dir))]
        .into_iter().filter(|(_, off)| *off).map(|(why, _)| why).collect()
}

/// The right button went down on an item: held still, the ring comes without waiting for the release. When it cannot, the press is
/// left as it was and the release opens a menu as always.
pub(crate) fn hold(view: &FolderView, press: (Point<Pixels>, u32), window: &mut Window, cx: &mut Context<FolderView>) {
    // What he pressed on: a folder that changed meanwhile (Back, a key) selects something else, and that is not his.
    let was = (view.location().clone(), view.selection_paths());
    cx.spawn_in(window, async move |view, cx| {
        cx.background_executor().timer(HOLD).await;
        let _ = view.update_in(cx, |view, window, cx| {
            if view.right_press != Some(press) || !right_down() || crate::ctx_menu::shift_down() || cx.global::<crate::settings::Settings>().menu.always_classic
                || matches!(view.location(), rf_core::Location::Shell { .. }) || view.location().cloud_address().is_some() { return; }
            let items = view.selection_paths();
            if *view.location() != was.0 || items != was.1 { return; }
            let Some(dir) = view.menu_dir(&items).filter(|_| !items.is_empty()) else { return };
            if offer(view, &items, &dir, false, window, cx) { view.right_press = None; }
        });
    }).detach();
}

pub(crate) fn offer(view: &FolderView, items: &[PathBuf], dir: &Path, background: bool, window: &mut Window, cx: &mut Context<FolderView>) -> bool {
    let Ok(desktop) = (unsafe { FindWindowW(DOOR, None) }) else { return false };
    // (as administrator, Windows lets no pick of the app come back: the Explorer's own menu then)
    if desktop.is_invalid() || rf_elevate::win::is_elevated() { return false; }
    let ask = menu_start();
    let mut t0 = 0;
    let mut mouse = POINT::default();
    unsafe { let _ = QueryPerformanceCounter(&mut t0); let _ = GetCursorPos(&mut mouse); }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    // (a number a menu's place can carry exactly: list::nowhere)
    let number = (NEXT.fetch_add(1, Ordering::Relaxed) % (1 << 20)) as u32;
    let id = format!("{}-{t0}-{number}", std::process::id());
    let folder = single_dir(view, cx, items);
    let kind = kind(background, items.len(), folder);
    let own = if background { "" } else { own::offered(items, dir, folder) };
    let label = if background { dir.file_name() } else if items.len() == 1 { items[0].file_name() } else { None };
    let label = label.map(|s| s.to_string_lossy()).unwrap_or_default();
    let held = right_down();
    let mut bytes = open_json(&id, kind, items.len(), &label, mouse.x, mouse.y, t0, &off(background, dir), held, own);
    OPENING.with_borrow_mut(|o| *o = None);
    let (taken, follows) = shown(start_reply(cx).and_then(|reply| to_door(&mut bytes, reply, 60)));
    if taken {
        // The moves and the release of the button go to the ring's page from now on, not to this window.
        if follows { let _ = unsafe { ReleaseCapture() }; }
        OPENING.with_borrow_mut(|o| *o = Some(Opening { id: id.clone(), items: items.to_vec(), selection: view.selection_paths(), dir: dir.to_path_buf(), location: view.location().clone(), background, number, list: None,
            anchor: window.bounds().origin + window.mouse_position(), view: cx.entity().downgrade(), window: window.window_handle(), seen: HashSet::new() }));
    }
    if let Some(ask) = ask {
        let ms = ask.elapsed().as_secs_f64() * 1000.;
        log_line(|| format!("explorer offer context={id} kind={kind} count={} taken={} ask_ms={ms:.3} held={} follows={}", items.len(), u8::from(taken), u8::from(held), u8::from(follows)));
    }
    taken
}

#[cfg(test)]
mod tests {
    use super::{DOOR, Pick, kind, parse_act, pick, same_selection};
    use std::path::PathBuf;
    use std::collections::HashSet;
    use serde_json::Value;

    fn open_json(id: &str, kind: &str, count: usize, label: &str, x: i32, y: i32, t0: i64) -> Vec<u8> {
        super::open_json(id, kind, count, label, x, y, t0, &["clipboardEmpty"], true, "extract")
    }
    /// On items, with a list that holds row 7.
    fn answer(act: &super::Act, id: &str, same: bool, seen: &HashSet<u64>) -> (isize, bool) {
        super::answer(act, id, false, same, true, |row| row == 7, seen)
    }
    fn act(action: &str) -> super::Act {
        parse_act(serde_json::json!({"v": 1, "type": "halo:act", "context": "id", "request": 9, "action": action}).to_string().as_bytes()).unwrap()
    }

    #[test]
    fn each_place_runs_its_own_command_on_its_own_kind_of_target() {
        use Pick::*;
        let (items, background) = ((true, false), (false, true));
        for (action, runs, (on_items, on_background)) in [
            ("win.open", Open, items), ("many.open", Open, items), ("win.rename", Rename, items), ("many.rename", Rename, items),
            ("win.copy", Copy, items), ("win.cut", Cut, items), ("win.properties", Properties, items), ("share.windows", Share, items),
            ("win.paste", Paste, background), ("win.newFolder", NewFolder, background), ("new.text", NewText, background),
            ("win.terminal", Terminal, background), ("win.undo", Undo, background),
            ("ui.more", OwnMenu, (true, true)), ("ui.shellMenu", WindowsMenu, (true, true)), ("ui.list", List, (true, true)), ("ui.max", Max, (true, true)), ("extract.here", Own(super::Own::Here), items), ("win.print", Own(super::Own::Print), items), ("row:7", Row(7), (true, true)),
        ] {
            assert_eq!(pick(action), Some(runs), "{action}");
            for (on_background, works) in [(false, on_items), (true, on_background)] {
                let said = super::answer(&act(action), "id", on_background, true, true, |row| row == 7, &HashSet::new());
                assert_eq!(said, if works { (1, true) } else { (0, false) }, "{action} on the background: {on_background}");
            }
            // Never on a target that changed.
            assert!(!super::answer(&act(action), "id", !on_items, false, true, |_| true, &HashSet::new()).1, "{action}");
        }
        for action in ["", "row:", "row:-1", "row:x", "win.delete", "ui.share", "look.tint"] { assert_eq!(pick(action), None, "{action}"); }
    }
    #[test]
    fn a_row_that_went_away_runs_nothing() {
        assert_eq!(answer(&act("row:7"), "id", true, &HashSet::new()), (1, true));
        assert_eq!(answer(&act("row:8"), "id", true, &HashSet::new()), (2, false));
        assert_eq!(answer(&act("row:7"), "id", true, &HashSet::from([9])), (1, false), "a repeated request");
    }

    #[test]
    fn max_is_told_only_what_has_a_path_on_the_disk() {
        let on_disk = std::env::current_exe().unwrap();
        let folder = on_disk.parent().unwrap().to_path_buf();
        let kept = std::env::temp_dir().join(format!("nx-halo-max-{}", std::process::id()));
        std::fs::create_dir_all(&kept).unwrap();
        let zip = kept.join("a.zip");
        std::fs::write(&zip, b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0").unwrap();
        let items = [on_disk.clone(), PathBuf::from("ftp://site/a.txt"), zip.clone(), zip.join("inside.txt"), PathBuf::from("bare.txt")];
        let told = super::for_max(&items, &folder, false);
        let _ = std::fs::remove_dir_all(&kept);
        assert_eq!(told, [on_disk, zip], "an archive is a file, what is inside it is not");
        assert_eq!(super::for_max(&[], &folder, true), [folder], "an empty area is its folder");
        assert_eq!(super::for_max(&[], &PathBuf::from("ftp://site/"), true), [] as [PathBuf; 0]);
        let with = |told| super::answer(&act("ui.max"), "id", false, true, told, |_| false, &HashSet::new());
        assert_eq!((with(true), with(false)), ((1, true), (2, false)), "nothing to tell: nothing runs");
    }
    #[test]
    fn a_long_selection_is_named_in_part_and_counted_whole() {
        let read = |paths: &[PathBuf]| { let bytes = super::files_json("id", paths); assert!(bytes.len() <= 64 * 1024); serde_json::from_slice::<Value>(&bytes).unwrap() };
        let short: Vec<PathBuf> = (0..240).map(|n| format!(r"C:\Fotos\año {n}.jpg").into()).collect();
        let told = read(&short);
        assert_eq!((&told["type"], &told["v"], &told["context"], &told["count"]), (&"halo:files".into(), &1.into(), &"id".into(), &240.into()));
        assert_eq!((told["paths"].as_array().unwrap().len(), &told["paths"][0]), (100, &r"C:\Fotos\año 0.jpg".into()));
        let long: Vec<PathBuf> = (0..90).map(|n| format!(r"C:\{}\{n}", "界".repeat(400)).into()).collect();
        let told = read(&long);
        assert!((1..90).contains(&told["paths"].as_array().unwrap().len()) && told["count"] == 90);
    }

    /// An app from before the flick answers 1 to a held press: the ring is up, and the button stays this window's.
    #[test]
    fn the_button_is_handed_over_only_to_a_page_that_follows_it() {
        assert_eq!([Some(1), Some(4), Some(3), Some(0), None].map(super::shown), [(true, false), (true, true), (false, false), (false, false), (false, false)]);
    }

    #[test]
    fn halo_has_its_own_door() { assert_eq!(unsafe { DOOR.to_string() }.unwrap(), "NitroHaloDoor"); }
    #[test]
    fn background() { assert_eq!(kind(true, 0, false), "folderBackground"); }
    #[test]
    fn file() { assert_eq!(kind(false, 1, false), "file"); }
    #[test]
    fn folder() { assert_eq!(kind(false, 1, true), "folder"); }
    #[test]
    fn multi() { assert_eq!(kind(false, 3, true), "multi"); }

    #[test]
    fn json_label_round_trip() {
        let label = "a\"\\é中文";
        let bytes = open_json("id", "file", 1, label, -100, 200, 123);
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["label"], label);
        assert_eq!(value["v"], 1);
        assert_eq!(value["type"], "halo:open");
        assert_eq!(value["x"], -100);
        assert_eq!(value["t0"], 123);
        assert_eq!((&value["half"], &value["off"], &value["held"], &value["own"]), (&serde_json::json!(3), &serde_json::json!(["clipboardEmpty"]), &serde_json::json!(true), &serde_json::json!("extract")));
    }

    #[test]
    fn long_label() {
        let label = "\"界\\".repeat(2000);
        let bytes = open_json("id", "file", 1, &label, 0, 0, 0);
        assert!(bytes.len() <= 4096);
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        let shortened = value["label"].as_str().unwrap();
        assert!(!shortened.is_empty() && shortened.len() < label.len() && label.starts_with(shortened));
    }

    const VALID: &[u8] = br#"{"v":1,"type":"halo:act","context":"id","request":9,"action":"win.copy"}"#;

    #[test]
    fn valid_act() {
        let act = parse_act(VALID).unwrap();
        assert_eq!((act.context.as_str(), act.request, act.action.as_str()), ("id", 9, "win.copy"));
    }
    #[test]
    fn invalid_version() {
        assert!(parse_act(br#"{"v":2,"type":"halo:act","context":"id","request":9,"action":"win.copy"}"#).is_none());
    }
    #[test]
    fn invalid_type() {
        assert!(parse_act(br#"{"v":1,"type":"halo:open","context":"id","request":9,"action":"win.copy"}"#).is_none());
    }
    #[test]
    fn oversized_act() {
        let mut bytes = VALID.to_vec();
        bytes.resize(4097, b' ');
        assert!(parse_act(&bytes).is_none());
    }
    #[test]
    fn other_context() { assert_eq!(answer(&parse_act(VALID).unwrap(), "old", true, &HashSet::new()), (2, false)); }
    #[test]
    fn changed_selection() {
        let before = [PathBuf::from("a"), PathBuf::from("b")];
        let after = [PathBuf::from("a"), PathBuf::from("c")];
        assert_eq!(answer(&parse_act(VALID).unwrap(), "id", same_selection(&before, &after), &HashSet::new()), (2, false));
        assert!(same_selection(&before, &[PathBuf::from("b"), PathBuf::from("a")]));
    }
    #[test]
    fn unknown_action() {
        let act = parse_act(br#"{"v":1,"type":"halo:act","context":"id","request":9,"action":"win.delete"}"#).unwrap();
        assert_eq!(answer(&act, "id", true, &HashSet::new()), (0, false));
    }
    #[test]
    fn repeated_request() {
        let act = parse_act(VALID).unwrap();
        let mut seen = HashSet::new();
        assert_eq!(answer(&act, "id", true, &seen), (1, true));
        seen.insert(act.request);
        assert_eq!(answer(&act, "id", true, &seen), (1, false));
    }
}
