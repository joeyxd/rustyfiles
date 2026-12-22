//! The Halo proof uses a bounded COPYDATA offer and sends accepted picks through GPUI.
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, mpsc};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::{StreamExt, channel::{mpsc as async_mpsc, oneshot}};
use gpui_kit::{AnyWindowHandle, App, Context, Pixels, Point, WeakEntity, Window};
use serde::Deserialize;
use serde_json::json;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW, Performance::QueryPerformanceCounter};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::folder_view::FolderView;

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

fn open_json(id: &str, kind: &str, count: usize, mut label: &str, x: i32, y: i32, t0: i64) -> Vec<u8> {
    loop {
        let bytes = serde_json::to_vec(&json!({"v":1,"type":"halo:open","context":id,"kind":kind,"count":count,"label":label,"x":x,"y":y,"t0":t0})).unwrap();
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

fn answer(act: &Act, id: &str, same_selection: bool, seen: &HashSet<u64>) -> (isize, bool) {
    if !matches!(act.action.as_str(), "win.copy" | "ui.more") { return (0, false); }
    if act.context != id || !same_selection { return (2, false); }
    (1, !seen.contains(&act.request))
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
    background: bool,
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
        })
    }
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
    if !matches!(act.action.as_str(), "win.copy" | "ui.more") { log_act(Some(&act), 0); return LRESULT(0); }
    let (tx, rx) = mpsc::channel();
    let (replied, gate) = oneshot::channel();
    let context = act.context.clone();
    let action = act.action.clone();
    let sent = REPLY.with_borrow(|sender| sender.as_ref().is_some_and(|s| s.unbounded_send(Incoming { act, answer: tx, replied: gate }).is_ok()));
    let result = if sent { rx.recv_timeout(Duration::from_millis(20)).unwrap_or(2) } else { 2 };
    // Release the synchronous sender before allowing the GPUI task to perform the pick.
    if unsafe { ReplyMessage(LRESULT(result)) }.as_bool() && result == 1 { let _ = replied.send(()); }
    log_line(|| format!("explorer act context={} action={} answer={result}",
        if context.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) { &context } else { "-" }, action));
    LRESULT(result)
}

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
                opening.as_ref().map_or((2, false), |o| answer(&act, &o.id, o.valid(cx), &o.seen))
            }));
            if tx.send(result).is_ok() && fresh && replied.await.is_ok() {
                let _ = cx.update(|cx| run(&act, cx));
            }
        }
    }).detach();
    Some(hwnd)
}

fn run(act: &Act, cx: &mut App) {
    let opening = OPENING.with_borrow_mut(|opening| {
        let o = opening.as_mut()?;
        if o.id != act.context || !o.valid(cx) || !o.seen.insert(act.request) { return None; }
        Some((o.view.clone(), o.window, o.items.clone(), o.dir.clone(), o.background, o.anchor))
    });
    let Some((view, window, items, dir, background, anchor)) = opening else { return };
    let _ = window.update(cx, |_, window, cx| view.update(cx, |view, cx| {
        match act.action.as_str() {
            "win.copy" if !items.is_empty() => view.copy_to_clipboard(rf_win::fileops::Transfer::Copy, window, cx),
            "ui.more" => view.show_halo_menu(items, dir, background, Some(anchor - window.bounds().origin), menu_start(), window, cx),
            _ => {}
        }
    }));
}

pub(crate) fn offer(view: &FolderView, items: &[PathBuf], dir: &Path, background: bool, window: &mut Window, cx: &mut Context<FolderView>) -> bool {
    let Ok(desktop) = (unsafe { FindWindowW(DOOR, None) }) else { return false };
    if desktop.is_invalid() { return false; }
    let ask = menu_start();
    let mut t0 = 0;
    let mut mouse = POINT::default();
    unsafe { let _ = QueryPerformanceCounter(&mut t0); let _ = GetCursorPos(&mut mouse); }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = format!("{}-{t0}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let kind = kind(background, items.len(), single_dir(view, cx, items));
    let label = if background { dir.file_name() } else if items.len() == 1 { items[0].file_name() } else { None };
    let label = label.map(|s| s.to_string_lossy()).unwrap_or_default();
    let mut bytes = open_json(&id, kind, items.len(), &label, mouse.x, mouse.y, t0);
    OPENING.with_borrow_mut(|o| *o = None);
    let taken = start_reply(cx).is_some_and(|reply| {
        let cds = COPYDATASTRUCT { dwData: MAGIC, cbData: bytes.len() as u32, lpData: bytes.as_mut_ptr().cast() };
        let mut answer = 0;
        let sent = unsafe { SendMessageTimeoutW(desktop, WM_COPYDATA, WPARAM(reply as usize), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG | SMTO_BLOCK, 60, Some(&mut answer)) };
        sent.0 != 0 && answer == 1
    });
    if taken {
        OPENING.with_borrow_mut(|o| *o = Some(Opening { id: id.clone(), items: items.to_vec(), selection: view.selection_paths(), dir: dir.to_path_buf(), background,
            anchor: window.bounds().origin + window.mouse_position(), view: cx.entity().downgrade(), window: window.window_handle(), seen: HashSet::new() }));
    }
    if let Some(ask) = ask {
        let ms = ask.elapsed().as_secs_f64() * 1000.;
        log_line(|| format!("explorer offer context={id} kind={kind} count={} taken={} ask_ms={ms:.3}", items.len(), u8::from(taken)));
    }
    taken
}

#[cfg(test)]
mod tests {
    use super::{DOOR, answer, kind, open_json, parse_act, same_selection};
    use std::path::PathBuf;
    use std::collections::HashSet;
    use serde_json::Value;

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
