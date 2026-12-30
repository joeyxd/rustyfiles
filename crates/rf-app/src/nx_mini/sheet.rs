//! The mini's one sheet (a child module of `picker`, for its private parts): who asks, the line, the places, the folder around
//! upstream's list, "Lo último", and the foot. Every answer to the program goes through `picker::accept`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::*;
use nitro_explorer_dialog::proto::Mode;
use rf_core::{Entry, EntryKind, Location};
use rf_ui::input::{InputEvent, InputState};
use rf_ui::{FluentBuilder as _, Icon, IconName as L, h_flex, v_flex};

use super::nx_ask::{Place, Said, Send, Spot, ago, been, counted, kind_of, place_of, said, what, who, Who, whole_paths};
use super::{PickSession, accept, app_key, cancel, folder_choice, names_text, ok_label, select_name, selection, suggestions, sync_name, takes_folders, use_windows_dialog};
use crate::nx_i18n::tr;
use crate::nx_mini::latest::{self, CARDS, Found, TILES};
use crate::nx_mini::*;
use crate::theme::Palette;
use crate::workspace::Workspace;

/// What the mini keeps while its window is open.
pub(crate) struct Mini {
    worn: Worn,
    line: Entity<InputState>,
    prep: Prep,
    places: Vec<Place>,
    start: Location,
    /// The size it was opened with, and what the window said it was at its first frame (on its own monitor by then).
    asked: Size<Pixels>,
    opened: Cell<Option<Size<Pixels>>>,
    page_scroll: ScrollHandle,
    /// Every newest file, of any kind: the kinds menu chooses among them without another look at the disk.
    found: RefCell<Rc<Vec<Found>>>,
    /// The row of three is still in its place: he has gone nowhere else and searched nothing.
    row: Cell<bool>,
    /// The place "Lo último" is on.
    page: Cell<bool>,
    /// Chosen outside the list.
    chosen: RefCell<Vec<Found>>,
    /// The list's selection as last seen, and the file type it was seen with.
    seen: RefCell<Vec<PathBuf>>,
    spec: RefCell<String>,
    /// The folder a search left.
    before: RefCell<Option<Location>>,
    /// Save: the file of another folder whose whole path `found_elsewhere` put in the name box.
    elsewhere: RefCell<Option<PathBuf>>,
    typed: RefCell<String>,
    turn: Cell<u64>,
    note: Cell<Option<&'static str>>,
    /// Whether a name typed by a screen reader is a folder: asked of the disk once.
    folder: RefCell<Option<(PathBuf, bool)>>,
    frost: RefCell<Option<Arc<RenderImage>>>,
    frost_turn: Cell<u64>,
    _subs: Vec<Subscription>,
}

fn mini(ws: &Workspace) -> Option<Rc<PickSession>> {
    ws.picker().filter(|s| s.nx.is_some())
}

impl PickSession {
    fn m(&self) -> &Mini {
        self.nx.as_ref().expect("asked only of a mini")
    }
}

impl Mini {
    pub(crate) fn new(mut prep: Prep, hwnd: isize, worn: Worn, start: &Location, asked: Size<Pixels>, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let open = crate::workspace::open_folders(cx);
        let mut places = prep.places.clone();
        places.extend(been(&open, &prep.last, &places, rf_win::drives::is_network_path));
        let line = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Escribe un nombre o pega una ruta", "Type a name or paste a path")));
        let subs = vec![
            cx.subscribe_in(&line, window, |ws, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => line_changed(ws, window, cx),
                InputEvent::PressEnter { .. } => line_enter(ws, window, cx),
                _ => {}
            }),
            // (the piece of the wallpaper follows the window a moment after it stands still)
            cx.observe_window_bounds(window, |ws, window, cx| {
                let Some(s) = mini(ws) else { return };
                let turn = s.m().frost_turn.get() + 1;
                s.m().frost_turn.set(turn);
                cx.spawn_in(window, async move |ws, cx| {
                    cx.background_executor().timer(Duration::from_millis(120)).await;
                    let _ = ws.update_in(cx, |ws, window, cx| {
                        if mini(ws).is_some_and(|s| s.m().frost_turn.get() == turn) {
                            cut_frost(ws, window, cx);
                        }
                    });
                })
                .detach();
            }),
        ];
        if let Some(rx) = prep.found.take() {
            // (nothing after its time: the scan gives no late answer)
            cx.spawn(async move |ws, cx| {
                let Ok(all) = rx.await else { return };
                let _ = ws.update(cx, |ws, cx| {
                    if let Some(s) = mini(ws) {
                        *s.m().found.borrow_mut() = Rc::new(all);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.spawn_in(window, async move |ws, cx| {
            let fresh = cx.background_executor().spawn(async { frost::refresh(test().map(|t| t.home.as_path())) }).await;
            let _ = ws.update_in(cx, |ws, window, cx| {
                // (not fresh and none here: it was being made while the window opened)
                if fresh || mini(ws).is_some_and(|s| s.m().frost.borrow().is_none()) {
                    cut_frost(ws, window, cx);
                }
            });
        })
        .detach();
        if let Some(t) = test() {
            let at = t.at;
            // (on the main thread, but outside every update: a window moved inside one loses its new place)
            cx.spawn(async move |_, cx| {
                cx.background_executor().timer(Duration::from_millis(1)).await;
                rf_win::nx_mini::show_unseen(hwnd, at[0], at[1]);
            })
            .detach();
        }
        let frost = rf_win::window::rect_of(hwnd).and_then(frost::under);
        Self {
            worn,
            line,
            places,
            start: start.clone(),
            asked,
            opened: Cell::new(None),
            page_scroll: ScrollHandle::new(),
            found: RefCell::default(),
            row: Cell::new(true),
            page: Cell::new(false),
            chosen: RefCell::default(),
            seen: RefCell::default(),
            spec: RefCell::default(),
            before: RefCell::default(),
            elsewhere: RefCell::default(),
            typed: RefCell::default(),
            turn: Cell::new(0),
            note: Cell::new(None),
            folder: RefCell::default(),
            frost: RefCell::new(frost),
            frost_turn: Cell::new(0),
            _subs: subs,
            prep,
        }
    }
}

fn cut_frost(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(s) = mini(ws) else { return };
    let Some(new) = rf_win::window::rect_of(s.m().worn.0).and_then(frost::under) else { return };
    if let Some(old) = s.m().frost.borrow_mut().replace(new) {
        cx.drop_image(old, Some(window));
    }
    cx.notify();
}

/// The size to open with next time: the one it was opened with, and what he added or took. (Windows' unseen frame counts in one of the
/// window's two sizes and not in the other: kept as either, the window grew or shrank a little at every opening.)
pub(crate) fn size_to_keep(ws: &Workspace, window: &Window) -> Option<Size<Pixels>> {
    let s = mini(ws)?;
    let now = window.viewport_size();
    Some(resized(s.m().asked, s.m().opened.get().unwrap_or(now), now))
}

fn resized(asked: Size<Pixels>, was: Size<Pixels>, now: Size<Pixels>) -> Size<Pixels> {
    size(asked.width + now.width - was.width, asked.height + now.height - was.height)
}

// ---- what he does ----

pub(crate) fn is_mini(ws: &Workspace) -> bool {
    mini(ws).is_some()
}

/// The keyboard goes to the line (in Save, where the name is what he came to type, it stays the name box's).
pub(crate) fn focus_line(ws: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> bool {
    let Some(s) = mini(ws).filter(|s| s.req.mode != Mode::Save) else { return false };
    s.m().line.update(cx, |l, cx| l.focus(window, cx));
    true
}

/// Whether the keyboard is in the line.
pub(crate) fn in_line(s: &PickSession, window: &Window, cx: &App) -> bool {
    s.nx.as_ref().is_some_and(|m| m.line.read(cx).focus_handle(cx).is_focused(window))
}

/// Saving over a file that a search found in another folder than the one it began in: its whole path is the name, so that it is saved
/// where it lies, and the foot says so.
pub(crate) fn found_elsewhere(ws: &Workspace, files: &[PathBuf], cx: &App) -> Option<String> {
    let [file] = files else { return None };
    let s = mini(ws).filter(|s| s.req.mode == Mode::Save)?;
    let dir = ws.active_view().read(cx).current_dir();
    let here = dir.as_deref().map(super::nx_ask::key);
    (file.parent().map(super::nx_ask::key) != here).then(|| {
        s.m().elsewhere.replace(Some(file.clone()));
        file.to_string_lossy().into_owned()
    })
}

/// That whole path is a name again once he has left the search: the folder on screen is where he saves.
fn forget_elsewhere(ws: &Workspace, s: &PickSession, window: &mut Window, cx: &mut App) {
    let Some(file) = s.m().elsewhere.borrow().clone() else { return };
    let his = *s.name.read(cx).value() != *file.to_string_lossy();
    let still = matches!(ws.active_view().read(cx).location(), Location::Search { .. }) || !selection(ws, cx).is_empty();
    if his || !still {
        s.m().elsewhere.take();
    }
    if let (false, false, Some(name)) = (his, still, file.file_name()) {
        s.last_selection.borrow_mut().clear();
        set_name(s, name.to_string_lossy().into_owned(), window, cx);
    }
}

/// The question before a file is written over says which one: its folder may not be the one on screen.
pub(crate) fn over_what(file: &Path, ask: String) -> String {
    match file.parent().filter(|_| crate::nx_mini::ON) {
        Some(dir) => format!("{} {}. {ask}", tr("Está en", "It is in"), dir.display()),
        None => ask,
    }
}

/// Where the keyboard can stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    Line,
    List,
    Name,
}

/// The next one: only what is on screen. Pure.
fn next_stop(here: Stop, forward: bool, save: bool, page: bool) -> Stop {
    let round: &[Stop] = match (save, page) {
        (true, _) => &[Stop::Line, Stop::List, Stop::Name],
        (_, true) => &[Stop::Line],
        _ => &[Stop::Line, Stop::List],
    };
    let at = round.iter().position(|s| *s == here).unwrap_or(0);
    round[(at + if forward { 1 } else { round.len() - 1 }) % round.len()]
}

/// Tab and Shift+Tab. Whether this is a mini.
pub(crate) fn tab(ws: &mut Workspace, forward: bool, window: &mut Window, cx: &mut Context<Workspace>) -> bool {
    let Some(s) = mini(ws) else { return false };
    let here = match () {
        _ if in_line(&s, window, cx) => Stop::Line,
        _ if s.name.read(cx).focus_handle(cx).is_focused(window) => Stop::Name,
        _ => Stop::List,
    };
    if !(forward && here == Stop::Name && super::suggest_tab(&s, window, cx)) {
        match next_stop(here, forward, s.req.mode == Mode::Save, s.m().page.get()) {
            Stop::Line => s.m().line.update(cx, |l, cx| l.focus(window, cx)),
            Stop::Name => s.name.update(cx, |n, cx| n.focus(window, cx)),
            Stop::List => to_list(ws, window, cx),
        }
    }
    cx.notify();
    true
}

/// Escape: the line's text first. Whether there was one.
pub(crate) fn escape(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> bool {
    let Some(s) = mini(ws) else { return false };
    if s.m().line.read(cx).value().is_empty() {
        return false;
    }
    set_line(&s, "", window, cx);
    leave_search(ws, &s, cx);
    true
}

/// Text pasted over the list goes to the line.
pub(crate) fn pasted(ws: &mut Workspace, text: &str, window: &mut Window, cx: &mut Context<Workspace>) -> bool {
    let Some(s) = mini(ws).filter(|s| s.req.mode != Mode::Save) else { return false };
    let text = super::name_from_pasted(text);
    if !text.is_empty() {
        set_line(&s, "", window, cx);
        s.m().line.update(cx, |l, cx| {
            l.set_value(text, window, cx);
            l.focus(window, cx);
        });
        line_changed(ws, window, cx);
    }
    true
}

fn set_line(s: &PickSession, text: &str, window: &mut Window, cx: &mut App) {
    *s.m().typed.borrow_mut() = text.to_string();
    s.m().turn.set(s.m().turn.get() + 1);
    s.m().note.set(None);
    s.m().line.update(cx, |l, cx| l.set_value(text.to_string(), window, cx));
}

fn leave_search(ws: &mut Workspace, s: &PickSession, cx: &mut Context<Workspace>) {
    if let Some(back) = s.m().before.borrow_mut().take() {
        ws.active_view().update(cx, |v, cx| v.navigate(back, cx));
    }
    cx.notify();
}

fn line_changed(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(s) = mini(ws) else { return };
    let m = s.m();
    let text = m.line.read(cx).value().to_string();
    let was = m.typed.replace(text.clone());
    if was == text {
        return;
    }
    let turn = m.turn.get() + 1;
    m.turn.set(turn);
    m.note.set(None);
    match said(&text) {
        Said::Nothing => leave_search(ws, &s, cx),
        // (a path typed letter by letter waits for Enter; one that came all at once was pasted)
        Said::Path(p) if text.chars().count() > was.chars().count() + 2 => look_at(p, false, window, cx),
        Said::Path(_) => {}
        Said::Search(q) => cx
            .spawn_in(window, async move |ws, cx| {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let _ = ws.update(cx, |ws, cx| {
                    if mini(ws).is_some_and(|s| s.m().turn.get() == turn) {
                        search(ws, q, cx);
                    }
                });
            })
            .detach(),
    }
    cx.notify();
}

fn search(ws: &mut Workspace, query: String, cx: &mut Context<Workspace>) {
    let Some(s) = mini(ws) else { return };
    let view = ws.active_view();
    let here = view.read(cx).location().clone();
    match here {
        // (he came back to a search: it began in the folder it looked in)
        Location::Search { root, .. } => {
            if s.m().before.borrow().is_none() && !root.as_os_str().is_empty() {
                s.m().before.replace(Some(Location::Path(root)));
            }
        }
        here => drop(s.m().before.replace(Some(here))),
    }
    let everywhere = cx.global::<crate::settings::Settings>().picker_search_everywhere;
    let root = s.m().before.borrow().as_ref().filter(|_| !everywhere).and_then(|l| l.path().map(Path::to_path_buf)).unwrap_or_default();
    s.m().page.set(false);
    s.m().row.set(false);
    let to = Location::Search { root, query };
    if *view.read(cx).location() != to {
        view.update(cx, |v, cx| v.navigate(to, cx));
    }
}

fn line_enter(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(s) = mini(ws) else { return };
    match said(&s.m().line.read(cx).value()) {
        Said::Nothing => press_go(ws, window, cx),
        Said::Path(p) => match s.m().chosen.borrow().as_slice() {
            [f] if super::nx_ask::key(&f.path()) == super::nx_ask::key(&p) => cx.defer_in(window, press_go),
            _ => look_at(p, true, window, cx),
        },
        Said::Search(q) => {
            // (what was chosen before he wrote this is never what Enter means)
            let view = ws.active_view();
            let found = matches!(view.read(cx).location(), Location::Search { query, .. } if *query == q);
            match s.req.mode {
                _ if !found => search(ws, q, cx),
                Mode::Save => to_list(ws, window, cx),
                _ if !selection(ws, cx).is_empty() => press_go(ws, window, cx),
                mode => drop(view.update(cx, |v, cx| v.nx_first(mode == Mode::Folder, cx))),
            }
        }
    }
}

/// The keyboard goes to the list.
fn to_list(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    ws.focus_active(window, cx);
    ws.active_view().update(cx, |v, cx| v.keyboard_entered(cx));
}

/// Before an answer: what was chosen since the last frame counts.
pub(crate) fn settle(ws: &Workspace, window: &mut Window, cx: &mut App) {
    if let Some(s) = mini(ws).filter(|s| s.req.mode != Mode::Save) {
        sync(ws, &s, window, cx);
    }
}

/// A path in the line: a folder is gone to (on Enter), a file chosen. What it is, is asked off the drawing thread.
fn look_at(path: PathBuf, enter: bool, window: &mut Window, cx: &mut Context<Workspace>) {
    cx.spawn_in(window, async move |ws, cx| {
        let p = path.clone();
        let got = cx.background_executor().spawn(async move { std::fs::metadata(&p).ok() }).await;
        let _ = ws.update_in(cx, |ws, window, cx| {
            let Some(s) = mini(ws) else { return };
            if said(&s.m().line.read(cx).value()) != Said::Path(path.clone()) {
                return; // (he wrote on meanwhile)
            }
            let named = (path.parent().map(Path::to_path_buf), path.file_name().map(|n| n.to_string_lossy().into_owned()));
            match (got, named, s.req.mode) {
                (Some(d), ..) if d.is_dir() => {
                    if enter {
                        go(ws, path, window, cx);
                    }
                }
                (Some(d), (Some(dir), Some(name)), Mode::Open) => {
                    let ms = |t: std::io::Result<std::time::SystemTime>| t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_millis() as i64);
                    let entry = Entry::new(&name, EntryKind::File, d.len(), ms(d.modified()), ms(d.created()), 0);
                    choose(ws, Found { dir, entry }, false, window, cx);
                }
                (Some(_), (Some(dir), Some(name)), Mode::Save) if enter => {
                    go(ws, dir, window, cx);
                    s.name.update(cx, |n, cx| n.set_value(name, window, cx));
                    select_name(&s.name, window, cx);
                }
                _ if enter => s.m().note.set(Some(tr("No encuentro esa ruta", "I can't find that path"))),
                _ => {}
            }
            cx.notify();
        });
    })
    .detach();
}

/// Goes to a folder: the line is empty again and the page closed. A file chosen in "Lo último" stays chosen, as the foot shows.
fn go(ws: &mut Workspace, to: PathBuf, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(s) = mini(ws) else { return };
    set_line(&s, "", window, cx);
    s.m().before.take();
    s.m().page.set(false);
    ws.active_view().update(cx, |v, cx| v.navigate(Location::Path(to), cx));
    ws.focus_active(window, cx);
    cx.notify();
}

fn open_page(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(s) = mini(ws) else { return };
    set_line(&s, "", window, cx);
    leave_search(ws, &s, cx);
    s.m().page.set(true);
    s.m().row.set(false);
    ws.active_view().update(cx, |v, cx| v.nx_clear(cx));
    focus_line(ws, window, cx);
    if s.m().found.borrow().is_empty() {
        let dirs = latest::folders(&s.m().places, &s.m().prep.shots);
        cx.spawn(async move |ws, cx| {
            let all = cx.background_executor().spawn(async move { latest::scan(&dirs, Instant::now() + latest::PAGE) }).await;
            let _ = ws.update(cx, |ws, cx| {
                if let (Some(s), Some(all)) = (mini(ws), all) {
                    *s.m().found.borrow_mut() = Rc::new(all);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    cx.notify();
}

/// A file outside the list is chosen; `more`: beside those already chosen there, or no longer.
fn choose(ws: &mut Workspace, f: Found, more: bool, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(s) = mini(ws) else { return };
    {
        let mut chosen = s.m().chosen.borrow_mut();
        match chosen.iter().position(|c| c.path() == f.path()) {
            Some(i) if more => drop(chosen.remove(i)),
            _ if more => chosen.push(f),
            _ => *chosen = vec![f],
        }
    }
    ws.active_view().update(cx, |v, cx| v.nx_clear(cx));
    s.m().seen.borrow_mut().clear();
    name_chosen(&s, window, cx);
    cx.notify();
}

fn name_chosen(s: &PickSession, window: &mut Window, cx: &mut App) {
    let text = whole_paths(&s.m().chosen.borrow());
    set_name(s, text, window, cx);
}

fn set_name(s: &PickSession, text: String, window: &mut Window, cx: &mut App) {
    s.name.update(cx, |n, cx| n.set_value(text, window, cx));
}

/// The name box, which the answer is read from, follows what is chosen: the list, or "Lo último", never both, and nothing that is no
/// longer chosen or no longer fits the file type.
fn sync(ws: &Workspace, s: &PickSession, window: &mut Window, cx: &mut App) {
    if s.req.mode == Mode::Save {
        if ws.active_view().update(cx, |v, _| v.nx_was_read()) {
            s.touched.set(true); // (his own pick, as a press in the list is)
        }
        sync_name(ws, s, window, cx);
        return forget_elsewhere(ws, s, window, cx);
    }
    let m = s.m();
    let spec = s.patterns();
    if *m.spec.borrow() != spec {
        let mut chosen = m.chosen.borrow_mut();
        let n = chosen.len();
        chosen.retain(|f| latest::fits(&f.entry.name, &spec));
        let changed = n != chosen.len();
        drop(chosen);
        m.spec.replace(spec);
        if changed {
            name_chosen(s, window, cx);
        }
    }
    let sel = selection(ws, cx);
    let now: Vec<PathBuf> = sel.iter().map(|(p, _)| p.clone()).collect();
    if *m.seen.borrow() == now {
        return;
    }
    if !now.is_empty() {
        m.chosen.borrow_mut().clear();
    }
    m.seen.replace(now);
    if m.chosen.borrow().is_empty() {
        let named: Vec<PathBuf> = sel.into_iter().filter(|(_, dir)| *dir == (s.req.mode == Mode::Folder)).map(|(p, _)| p).collect();
        set_name(s, names_text(&named), window, cx);
    }
}

fn to_send(ws: &Workspace, s: &PickSession, cx: &App) -> Send {
    let dir = ws.active_view().read(cx).current_dir();
    what(&s.req, &selection(ws, cx), &s.name.read(cx).value(), dir.as_deref(), |p| {
        let mut known = s.m().folder.borrow_mut();
        if known.as_ref().is_none_or(|(k, _)| k != p) {
            *known = Some((p.to_path_buf(), crate::is_dir_bounded(p.to_path_buf(), Duration::from_millis(200)) == Some(true)));
        }
        known.as_ref().is_some_and(|(_, is)| *is)
    })
}

/// The green button, and Enter on an empty line.
fn press_go(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if mini(ws).is_some_and(|s| to_send(ws, &s, cx) != Send::Nothing) {
        accept(ws, window, cx);
    }
}

// ---- what he hears ----
//
// Every part has its name for a screen reader, and the parts Windows' own dialog has keep its numbers, by which programs that drive
// such a window find them: the file name 1001, the button that answers 1, Cancel 2.

/// What a screen reader's "press" does: the same as a press, wherever the part is (GPUI's own answer presses at its middle, which may
/// be scrolled away under something else).
fn heard(me: &Context<Workspace>, act: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static) -> impl FnMut(Option<&accesskit::ActionData>, &mut Window, &mut App) + 'static {
    let me = me.entity().downgrade();
    move |_, window, cx| drop(me.update(cx, |ws, cx| act(ws, window, cx)))
}

/// The name of the file name box, in Windows' words.
fn name_label(mode: Mode) -> &'static str {
    if mode == Mode::Folder { tr("Carpeta:", "Folder:") } else { tr("Nombre de archivo:", "File name:") }
}

/// A name, or a path, written by a program that drives the window: where the foot only shows what is chosen, it is taken as typed.
fn name_heard(cx: &Context<Workspace>) -> impl FnMut(Option<&accesskit::ActionData>, &mut Window, &mut App) + 'static {
    let me = cx.entity().downgrade();
    move |data, window, cx| {
        let Some(accesskit::ActionData::Value(text)) = data else { return };
        let _ = me.update(cx, |ws, cx| {
            let Some(s) = mini(ws) else { return };
            s.touched.set(true);
            set_name(&s, text.to_string(), window, cx);
            cx.notify();
        });
    }
}

fn heard_file(f: &Found, cx: &Context<Workspace>) -> impl FnMut(Option<&accesskit::ActionData>, &mut Window, &mut App) + 'static {
    let f = f.clone();
    heard(cx, move |ws, window, cx| choose(ws, f.clone(), false, window, cx))
}

// ---- what he sees ----

pub(crate) fn sheet(ws: &mut Workspace, list: AnyElement, p: &Palette, window: &mut Window, cx: &mut Context<Workspace>) -> AnyElement {
    let Some(s) = mini(ws) else { return list };
    sync(ws, &s, window, cx);
    let m = s.m();
    let here = ws.active_view().read(cx).location().clone();
    if here != m.start {
        m.row.set(false);
    }
    if m.opened.get().is_none() {
        m.opened.set(Some(window.viewport_size()));
    }
    // He left the search by another way than the line (a folder it found, a double click on nothing): it is over, and Escape does not
    // throw him back out of where he went.
    if !matches!(here, Location::Search { .. }) && m.before.take().is_some() {
        set_line(&s, "", window, cx);
    }
    let (w, h) = (f32::from(window.viewport_size().width), f32::from(window.viewport_size().height));
    let tree = w >= 760.;
    let top = top_row(ws, &s, w, cx);
    let places = tree.then(|| places(&s, &here, h, cx));
    let fold = fold(ws, &s, &here, list, (w - if tree { 230. } else { 36. }, h), p, cx);
    let foot = foot(ws, &s, p, window, cx);
    macro_rules! still {
        ($d:expr, $($a:ident)+) => { $d$(.capture_action(|_: &crate::actions::$a, _, cx| cx.stop_propagation()))+ };
    }
    macro_rules! to_line {
        ($d:expr, $($a:ident)+) => { $d$(.capture_action(cx.listener(|ws, _: &crate::actions::$a, window, cx| {
            cx.stop_propagation();
            focus_line(ws, window, cx);
        })))+ };
    }
    let d = div().relative().size_full().text_color(hexa(INK, 1.)).text_size(px(14.));
    // (the parts of the whole Explorer that have no place here)
    let d = still!(d, NewTab DuplicateTab ReopenClosedTab ToggleDualPane SplitPaneSideBySide SplitPaneStacked TogglePreview ToggleSidebar ToggleShelf
        GoSettings GoRecycleBin GoHome ToggleCommandPalette SearchFolderHistory SearchTabs QuickJump ToggleCompactOverlay ToggleFullscreen ToggleToolbar);
    let d = to_line!(d, FocusSearch FocusAddress ToggleFilter);
    d.children(ground(m, h)).child(top).children(places).child(fold).child(foot).into_any_element()
}

fn ground(m: &Mini, h: f32) -> Vec<AnyElement> {
    let layer = || div().absolute().inset_0().rounded(px(SHEET_R));
    // (the veil has three colours and a gradient two: two pieces that meet at 40 %)
    let half = px((h * 0.4).round());
    let down = |a: Tone, b: Tone| linear_gradient(180., linear_color_stop(tone(a), 0.), linear_color_stop(tone(b), 1.));
    vec![
        layer().bg(tone(GROUND)).into_any_element(),
        layer().children(m.frost.borrow().clone().map(|im| img(im).size_full().object_fit(ObjectFit::Fill).rounded(px(SHEET_R)))).into_any_element(),
        div().absolute().top_0().left_0().right_0().h(half).rounded_t(px(SHEET_R)).bg(down(VEIL[0], VEIL[1])).into_any_element(),
        div().absolute().top(half).left_0().right_0().bottom_0().rounded_b(px(SHEET_R)).bg(down(VEIL[1], VEIL[2])).into_any_element(),
        layer().border_1().border_color(tone(SHEET_RIM)).into_any_element(),
    ]
}

fn capsule(r: f32) -> Div {
    div().absolute().rounded(px(r)).bg(fall(CAPSULE[0], CAPSULE[1])).border_1().border_color(tone(RIM))
}

fn ink_icon(name: L, size: f32, color: u32) -> Icon {
    Icon::new(name).size(px(size)).text_color(hexa(color, 1.))
}

fn one_line(text: impl Into<SharedString>) -> Div {
    div().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().child(text.into())
}

fn top_row(ws: &Workspace, s: &Rc<PickSession>, w: f32, cx: &mut Context<Workspace>) -> Div {
    let m = s.m();
    let line_w = (w * 0.45).clamp(240., 440.);
    let left = ((w - line_w) / 2. + 30.).max(300.).min(w - 64. - line_w);
    let Who { program, asks, words } = who(&s.req, &s.patterns(), &m.prep.program);
    let icon = m.prep.exe.as_ref().and_then(|e| ws.active_view().read(cx).nx_images().update(cx, |c, cx| c.shell_icon_ui(&e.to_string_lossy(), 32, cx)));
    let everywhere = cx.global::<crate::settings::Settings>().picker_search_everywhere;
    let asks = h_flex()
        .absolute().left(px(26.)).top(px(if words.is_some() { 6. } else { 20. })).h(px(if words.is_some() { 62. } else { 22. })).max_w(px(left - 40.)).gap(px(10.)).items_center()
        .child(match icon {
            Some(im) => img(im).size(px(22.)).flex_shrink_0().into_any_element(),
            None => ink_icon(L::File, 18., DIM).into_any_element(),
        })
        .child(
            v_flex()
                .min_w_0()
                // (in a narrow window the end of the sentence goes first, never the program's name)
                .child(h_flex().min_w_0().overflow_hidden().child(one_line(program).font_weight(FontWeight::SEMIBOLD).flex_shrink_0().max_w(px((left - 72.) * 0.7))).child(one_line(asks).text_color(hexa(DIM, 1.))))
                // (its own words go on to a second and a third line: a warning cut short is no warning)
                .children(words.map(|t| div().w_full().line_clamp(3).text_ellipsis().text_size(px(12.)).line_height(px(14.)).text_color(hexa(INK, 0.86)).child(t))),
        );
    let line = capsule(20.)
        .id("mini-line").occlude().left(px(left)).top(px(14.)).w(px(line_w)).h(px(40.)).flex().items_center().gap(px(8.))
        .pl(px(14.)).pr(px(12.)).key_context(crate::actions::PICK_NAME_CTX)
        .capture_key_down(cx.listener(|ws, ev: &KeyDownEvent, window, cx| {
            let k = &ev.keystroke;
            if k.modifiers.modified() || k.modifiers.shift {
                return;
            }
            match k.key.as_str() {
                "escape" => {
                    cx.stop_propagation();
                    if !escape(ws, window, cx) {
                        cancel(ws, window);
                    }
                }
                "down" if mini(ws).is_some_and(|s| !s.m().page.get()) => {
                    cx.stop_propagation();
                    to_list(ws, window, cx);
                }
                _ => {}
            }
        }))
        .child(ink_icon(L::Search, 17., DIM))
        .child(div().flex_1().min_w_0().child(crate::text_menu::input(&m.line).appearance(false).text_color(hexa(INK, 1.))))
        .child(
            div()
                .id("mini-everywhere").role(Role::Button).aria_label(tr("Buscar en toda la PC", "Search the whole PC")).aria_toggled(everywhere.into()).size(px(26.)).flex().flex_shrink_0().items_center().justify_center().rounded_full()
                .cursor_pointer()
                .when(everywhere, |d| d.bg(tone(ON_ROW)))
                .hover(|d| d.bg(tone(HOVER)))
                .child(ink_icon(L::Globe, 15., if everywhere { MINT } else { DIM }))
                .tooltip(|_, cx| rf_ui::tooltip::label(tr("Buscar en toda la PC", "Search the whole PC"), cx))
                .on_click(cx.listener(|ws, _, window, cx| {
                    crate::settings::update(cx, |st| st.picker_search_everywhere = !st.picker_search_everywhere);
                    let Some(s) = mini(ws) else { return };
                    if let Said::Search(q) = said(&s.m().line.read(cx).value()) {
                        search(ws, q, cx);
                    }
                    s.m().line.update(cx, |l, cx| l.focus(window, cx));
                    cx.notify();
                })),
        )
        .child(div().flex_shrink_0().px(px(7.)).py(px(3.)).rounded(px(7.)).bg(hexa(0xffffff, 0.10)).border_1().border_color(hexa(0xffffff, 0.16)).text_size(px(11.)).text_color(hexa(DIM, 1.)).font_weight(FontWeight::SEMIBOLD).child("Esc"));
    let close = div()
        .id("mini-close").occlude().role(Role::Button).accessibility_id("2").aria_label(tr("Cancelar", "Cancel")).absolute().right(px(20.)).top(px(16.))
        .size(px(32.)).flex().items_center().justify_center().rounded_full().bg(hexa(0xffffff, 0.07))
        .hover(|d| d.bg(hexa(0xffffff, 0.16)))
        .cursor_pointer()
        .child(ink_icon(L::X, 15., INK))
        .on_click(cx.listener(|ws, _, window, _| cancel(ws, window)));
    // (every empty part of the row moves the window, as a title bar does)
    div().absolute().top_0().left_0().right_0().h(px(64.)).child(div().id("mini-drag").absolute().inset_0().window_control_area(WindowControlArea::Drag).child(asks)).child(line).child(close)
}

fn spot_icon(spot: Spot) -> L {
    match spot {
        Spot::Latest => L::Clock,
        Spot::Downloads => L::Download,
        Spot::Pictures => L::Image,
        Spot::Desktop => L::Monitor,
        Spot::Documents => L::FileText,
        Spot::Videos => L::Video,
        Spot::Drive => L::HardDrive,
        Spot::Been => L::Folder,
    }
}

/// The place on screen: "Lo último", or the one the folder (the one searched in) belongs to.
fn on_place(m: &Mini, here: &Location) -> Option<usize> {
    if m.page.get() {
        return m.places.iter().position(|p| p.spot == Spot::Latest);
    }
    let before = m.before.borrow();
    place_of(&m.places, before.as_ref().unwrap_or(here).path()?)
}

fn color_at(m: &Mini, i: usize) -> u32 {
    let first = m.places.iter().position(|p| p.spot == Spot::Been).unwrap_or(0);
    spot_color(m.places[i].spot, i.saturating_sub(first))
}

fn places(s: &Rc<PickSession>, here: &Location, h: f32, cx: &mut Context<Workspace>) -> AnyElement {
    let m = s.m();
    let on = on_place(m, here);
    let mut col = v_flex().p(px(8.));
    for (i, p) in m.places.iter().enumerate() {
        if p.spot == Spot::Been && (i == 0 || m.places[i - 1].spot != Spot::Been) {
            col = col.child(div().px(px(10.)).pt(px(9.)).pb(px(5.)).text_size(px(12.5)).text_color(hexa(DIM, 1.)).child(tr("Donde estuviste", "Where you were")));
        }
        let to = p.path.clone();
        let there = move |ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| if to.as_os_str().is_empty() { open_page(ws, window, cx) } else { go(ws, to.clone(), window, cx) };
        let is_on = on == Some(i);
        col = col.child(
            h_flex()
                .id(("mini-place", i)).role(Role::ListBoxOption).aria_label(p.name()).aria_selected(is_on).on_a11y_action(accesskit::Action::Click, heard(cx, there.clone())).h(px(35.)).flex_shrink_0().px(px(10.)).gap(px(10.))
                .items_center().rounded(px(12.)).border_1()
                .border_color(if is_on { tone(ON_RIM) } else { hexa(0, 0.) })
                .cursor_pointer()
                .when(is_on, |d| d.bg(tone(ON_ROW)).font_weight(FontWeight::SEMIBOLD))
                .when(!is_on, |d| d.hover(|d| d.bg(tone(HOVER))))
                .child(ink_icon(spot_icon(p.spot), 18., color_at(m, i)))
                .child(one_line(p.name()))
                .on_click(cx.listener(move |ws, _, window, cx| there(ws, window, cx))),
        );
    }
    capsule(22.).id("mini-places").role(Role::ListBox).aria_label(tr("Lugares", "Places")).left(px(18.)).top(px(72.)).w(px(176.)).max_h(px(h - 150.)).overflow_y_scroll().child(col).into_any_element()
}

/// The folder-shaped sheet: a tab `tab` wide at the left, a soft step down to the body, round corners.
fn fold_shape(b: Bounds<Pixels>, tab: f32, mut path: PathBuilder) -> Option<gpui::Path> {
    let (l, t, r, e) = (f32::from(b.left()) + 1., f32::from(b.top()) + 1., f32::from(b.right()) - 1., f32::from(b.bottom()) - 1.);
    let at = |x: f32, y: f32| point(px(x), px(y));
    let round = point(px(23.), px(23.));
    let step = t + 40.;
    let x = l + tab;
    path.move_to(at(l + 23., t));
    path.line_to(at(x, t));
    path.cubic_bezier_to(at(x + 56., step), at(x + 24., t), at(x + 26., step));
    path.line_to(at(r - 23., step));
    path.arc_to(round, px(0.), false, true, at(r, step + 23.));
    path.line_to(at(r, e - 23.));
    path.arc_to(round, px(0.), false, true, at(r - 23., e));
    path.line_to(at(l + 23., e));
    path.arc_to(round, px(0.), false, true, at(l, e - 23.));
    path.line_to(at(l, t + 23.));
    path.arc_to(round, px(0.), false, true, at(l + 23., t));
    path.close();
    path.build().ok()
}

fn mixed(a: u32, b: u32, share: f32) -> u32 {
    [16, 8, 0].iter().fold(0, |out, s| out | ((((a >> s) & 255) as f32 * share + ((b >> s) & 255) as f32 * (1. - share)).round() as u32) << s)
}

fn fold(ws: &Workspace, s: &Rc<PickSession>, here: &Location, list: AnyElement, (w, h): (f32, f32), p: &Palette, cx: &mut Context<Workspace>) -> AnyElement {
    let m = s.m();
    let view = ws.active_view();
    let page = m.page.get();
    let on = on_place(m, here);
    let (icon, color) = on.map_or((L::Folder, spot_color(Spot::Been, 0)), |i| (spot_icon(m.places[i].spot), color_at(m, i)));
    let spec = s.patterns();
    let kind = kind_of(&spec);
    let found = latest::fitting(&m.found.borrow(), &spec);
    let place = on.map(|i| &m.places[i]);
    let (name, up) = match (place, here.path()) {
        (Some(pl), _) if page => (pl.name(), None),
        _ if matches!(here, Location::Search { .. }) => (tr("Resultados", "Results").to_string(), None),
        (Some(pl), Some(d)) if super::nx_ask::key(&pl.path) == super::nx_ask::key(d) => (pl.name(), None),
        (pl, Some(d)) => {
            let parent = d.parent().map(Path::to_path_buf);
            let called = parent.as_deref().map(|d| pl.filter(|pl| super::nx_ask::key(&pl.path) == super::nx_ask::key(d)).map_or_else(|| rf_core::history::display_name(d), Place::name));
            (rf_core::history::display_name(d), parent.zip(called))
        }
        _ => (view.read(cx).title(cx), None),
    };
    let (n, files) = if page { (found.len().min(CARDS + TILES), true) } else { view.read(cx).nx_count() };
    let count = counted(n, kind, files);
    // (the tab is as wide as drawn, wider for a long name)
    let wide = |t: &str, k: f32| t.chars().count() as f32 * k;
    let tab = (90. + wide(&name, 11.5) + wide(&count, 7.) + up.as_ref().map_or(0., |(_, n)| 40. + wide(n, 7.).min(120.))).max(292.).min(w - 110.);
    let shape = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            // Three colours from two gradients: the body's two, and over them the place's own, which ends at 40 %.
            let body = linear_gradient(155., linear_color_stop(tone(FOLD[0]), 0.4), linear_color_stop(tone(FOLD[1]), 1.));
            let from = mixed(color, 0x10603a, 0.82);
            let own = linear_gradient(155., linear_color_stop(hexa(from, FOLD_TOP), 0.), linear_color_stop(hexa(from, 0.), 0.4));
            for fill in [body, own] {
                if let Some(path) = fold_shape(b, tab, PathBuilder::fill()) {
                    window.paint_path(path, fill);
                }
            }
        },
    )
    .absolute()
    .size_full();
    // After the list, and asked while painting, when the list knows its length: it goes out softly at the foot while there is more
    // of it below. Then the sheet's outline. (A canvas takes no pointer.)
    let scroll = if page { m.page_scroll.clone() } else { view.read(cx).nx_scroll() };
    let edge = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            if -scroll.offset().y < scroll.max_offset().y - px(2.) {
                let r = px(22.);
                let at = Bounds::from_corners(point(b.left() + px(1.5), b.bottom() - px(FADE.1)), point(b.right() - px(1.5), b.bottom() - px(1.5)));
                let down = linear_gradient(180., linear_color_stop(hexa(FADE.0, 0.), 0.), linear_color_stop(hexa(FADE.0, 0.92), 1.));
                window.paint_quad(gpui::fill(at, down).corner_radii(Corners { bottom_left: r, bottom_right: r, ..Corners::default() }));
            }
            if let Some(path) = fold_shape(b, tab, PathBuilder::stroke(px(1.2))) {
                window.paint_path(path, hexa(mixed(color, 0xe0fff4, 0.5), 0.6));
            }
        },
    )
    .absolute()
    .size_full();
    let head = h_flex()
        .absolute().left(px(22.)).top(px(11.)).h(px(28.)).max_w(px(tab - 10.)).gap(px(10.)).items_center()
        .children(up.map(|(to, called)| {
            h_flex()
                .id("mini-up").role(Role::Button).aria_label(format!("{} {called}", tr("Subir a", "Up to"))).h(px(24.)).px(px(8.)).gap(px(4.)).items_center()
                .flex_shrink_0().rounded(px(12.)).cursor_pointer().bg(tone(HOVER))
                .hover(|d| d.bg(tone(ON_ROW)))
                .text_size(px(12.5)).text_color(hexa(DIM, 1.))
                .child(ink_icon(L::ArrowUp, 13., INK))
                .child(one_line(called).max_w(px(110.)))
                .on_click(cx.listener(move |ws, _, window, cx| go(ws, to.clone(), window, cx)))
        }))
        .child(ink_icon(icon, 20., INK))
        .child(one_line(name).text_size(px(21.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD))
        .child(div().flex_shrink_0().text_size(px(12.)).text_color(hexa(DIM, 1.)).child(count));
    let new_folder = (s.req.mode != Mode::Open && here.path().is_some()).then(|| {
        h_flex()
            .id("mini-new-folder").role(Role::Button).aria_label(tr("Carpeta nueva", "New folder")).absolute().top(px(6.))
            .right(px(4.)).h(px(28.)).px(px(12.)).gap(px(7.)).items_center().rounded(px(14.)).bg(tone(ON_ROW))
            .hover(|d| d.bg(tone(ON_RIM)))
            .cursor_pointer().text_size(px(12.5))
            .child(ink_icon(L::FolderPlus, 15., MINT))
            .child(tr("Carpeta nueva", "New folder"))
            .on_click(cx.listener(|ws, _, window, cx| {
                ws.focus_active(window, cx);
                // (upstream's own action, once the list has the keyboard)
                cx.on_next_frame(window, |_, window, cx| window.dispatch_action(Box::new(crate::actions::NewFolder), cx));
            }))
    });
    let title = |text: &'static str| div().h(px(20.)).flex_shrink_0().text_size(px(13.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(hexa(INK, 0.92)).child(text);
    let row = !page && m.row.get() && h >= 560. && !found.is_empty();
    let newest = tr("Lo último que sirve aquí", "The latest that fits here");
    let cards = (row || page).then(|| {
        // (on its own page the whole page is the list)
        let mut r = h_flex().id("mini-cards").when(!page, |d| d.role(Role::ListBox).aria_label(newest)).h(px(166.)).flex_shrink_0().gap(px(14.));
        // (a card's inside: a third of the row, without its rim and the air round the picture)
        let face_w = ((w - 40. - 28.) / 3. - 17.).floor();
        for (i, f) in found.iter().take(CARDS).enumerate() {
            r = r.child(card(ws, s, i, f, face_w, cx));
        }
        // (one or two cards keep a third's width)
        (found.len()..CARDS).fold(r, |r, _| r.child(div().flex_1()))
    });
    let body = if page {
        let tiles = found.iter().enumerate().skip(CARDS).take(TILES).map(|(i, f)| small_tile(ws, s, i, f, p, cx)).collect::<Vec<_>>();
        let nothing = found.is_empty().then(|| div().py(px(30.)).text_color(hexa(DIM, 1.)).child(tr("Nada reciente sirve aquí", "Nothing recent fits here")));
        div().id("mini-page").role(Role::ListBox).aria_label(newest).size_full().overflow_y_scroll().track_scroll(&m.page_scroll).px(px(6.)).child(v_flex().gap(px(8.)).pb(px(12.)).child(title(newest)).children(cards.filter(|_| !found.is_empty())).children(nothing).child(h_flex().flex_wrap().items_start().children(tiles)))
    } else {
        let touch = cx.listener(|ws, _: &MouseDownEvent, _, _| {
            if let Some(s) = ws.picker() {
                s.touched.set(true); // (a press in the list is his own pick, as upstream has it)
            }
        });
        div().id("mini-list").size_full().flex().flex_col().children(cards.map(|c| v_flex().flex_shrink_0().px(px(6.)).pb(px(6.)).gap(px(8.)).child(title(newest)).child(c))).child(div().flex_1().min_h_0().flex().flex_col().capture_any_mouse_down(touch).child(list))
    };
    div()
        .absolute().right(px(18.)).top(px(72.)).bottom(px(78.)).w(px(w))
        .child(shape)
        .child(head)
        .children(new_folder)
        .child(div().absolute().left(px(14.)).right(px(14.)).top(px(if row || page { 56. } else { 48. })).bottom(px(2.)).overflow_hidden().child(body))
        .child(edge)
        .into_any_element()
}

/// A file's face: its picture, filled, or its sheet (also while the picture is on its way, as in the list). In a flex box: elsewhere a
/// picture takes the height of its own proportions, whatever height it is given.
fn face(ws: &Workspace, f: &Found, w: f32, h: f32, r: f32, cx: &mut Context<Workspace>) -> AnyElement {
    let images = ws.active_view().read(cx).nx_images();
    let side = (w.max(h) * 1.6).clamp(64., w.max(256.));
    let picture = crate::icons::has_thumbnail(&f.entry).then(|| images.update(cx, |c, cx| c.thumbnail(&f.dir, &f.entry, crate::image_cache::ui_px(side as u32), cx))).flatten();
    let of = div().w(px(w)).h(px(h)).flex().flex_shrink_0().items_center().justify_center();
    if let Some(im) = picture {
        return of.child(img(im).w(px(w)).h(px(h)).flex_shrink_0().object_fit(ObjectFit::Cover).rounded(px(r))).into_any_element();
    }
    let side = (h.min(w) * 0.72).min(56.);
    let icon = images.update(cx, |c, cx| c.icon_sized(&f.dir, &f.entry, crate::image_cache::ui_px(side.ceil() as u32), cx));
    of.rounded(px(r)).bg(tone(HOVER)).children(icon.map(|im| img(im).size(px(side)))).into_any_element()
}

/// A press chooses, Ctrl and a press adds, a double press sends.
fn press(f: &Found, cx: &mut Context<Workspace>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let f = f.clone();
    cx.listener(move |ws, ev: &ClickEvent, window, cx| {
        let more = ev.modifiers().control && ws.picker().is_some_and(|s| s.req.multi);
        if ev.click_count() < 2 {
            choose(ws, f.clone(), more, window, cx);
            focus_line(ws, window, cx);
        } else if ev.click_count() == 2 && !more {
            press_go(ws, window, cx);
        }
    })
}

fn card(ws: &Workspace, s: &PickSession, i: usize, f: &Found, face_w: f32, cx: &mut Context<Workspace>) -> AnyElement {
    let on = s.m().chosen.borrow().iter().any(|c| c.path() == f.path());
    let when = ago(f.when(), chrono::Utc::now().timestamp_millis()).unwrap_or_else(|| rf_core::format::date(f.when()));
    let facts = format!("{} · {when}", rf_core::format::size(f.entry.size));
    let picture = div().absolute().top(px(7.)).left(px(7.)).child(face(ws, f, face_w, FACE_H, 11., cx));
    div()
        .id(("mini-card", i)).role(Role::ListBoxOption).aria_label(f.entry.name.to_string()).aria_description(facts.clone()).aria_selected(on)
        .on_a11y_action(accesskit::Action::Click, heard_file(f, cx)).relative().flex_1()
        .min_w_0().h_full().rounded(px(16.)).bg(fall(CARD[0], CARD[1])).border(px(1.5))
        .border_color(if on { hexa(MINT, 1.) } else { tone(CARD_RIM) })
        .when(!on, |d| d.hover(|d| d.border_color(hexa(CARD_RIM.0, 0.8))))
        .cursor_pointer()
        .child(picture)
        .child(one_line(f.entry.name.to_string()).absolute().left(px(13.)).right(px(13.)).bottom(px(25.)).line_height(px(19.)).font_weight(FontWeight::SEMIBOLD))
        .child(one_line(facts).absolute().left(px(13.)).right(px(13.)).bottom(px(7.)).line_height(px(17.)).text_size(px(12.5)).text_color(hexa(DIM, 1.)))
        .when(on, |d| d.child(div().absolute().right(px(13.)).top(px(13.)).size(px(24.)).flex().items_center().justify_center().rounded_full().bg(hexa(MINT, 1.)).child(ink_icon(L::Check, 14., GO[2]))))
        .on_click(press(f, cx)).into_any_element()
}

/// The height of a card's picture.
const FACE_H: f32 = 108.;

fn small_tile(ws: &Workspace, s: &PickSession, i: usize, f: &Found, p: &Palette, cx: &mut Context<Workspace>) -> AnyElement {
    let on = s.m().chosen.borrow().iter().any(|c| c.path() == f.path());
    v_flex()
        .id(("mini-tile", i)).role(Role::ListBoxOption).aria_label(f.entry.name.to_string()).aria_selected(on)
        .on_a11y_action(accesskit::Action::Click, heard_file(f, cx)).w(relative(1. / 6.))
        .min_w(px(TILE_W - 4.)).h(px(TILE_H - 8.)).p(px(4.)).gap(px(5.)).items_center().rounded(px(9.)).border_1()
        .border_color(if on { p.selection_border } else { hexa(0, 0.) })
        .when(on, |d| d.bg(p.selection))
        .when(!on, |d| d.hover(|d| d.bg(p.hover)))
        .cursor_pointer()
        .child(face(ws, f, TILE_FACE.0, TILE_FACE.1, TILE_R, cx))
        .child(one_line(f.entry.name.to_string()).max_w_full().text_size(px(12.5)))
        .on_click(press(f, cx)).into_any_element()
}

fn foot(ws: &Workspace, s: &Rc<PickSession>, p: &Palette, window: &mut Window, cx: &mut Context<Workspace>) -> AnyElement {
    let m = s.m();
    let send = to_send(ws, s, cx);
    let bar = capsule(24.).id("mini-foot").left(px(18.)).right(px(18.)).bottom(px(16.)).h(px(48.)).flex().items_center().gap(px(12.)).pl(px(8.)).pr(px(6.));
    let dim = |t: &'static str| one_line(t).flex_shrink_1().text_size(px(13.)).text_color(hexa(DIM, 1.));
    let bar = if s.req.mode == Mode::Save {
        // (the names offered go with the keyboard, and with the folder they are in)
        if !s.name.read(cx).focus_handle(cx).is_focused(window) || ws.active_view().read(cx).current_dir() != s.suggest.borrow().dir {
            s.suggest.take();
        }
        bar.child(
            h_flex()
                .relative().flex_1().min_w_0().h(px(34.)).px(px(12.)).items_center().rounded(px(17.)).bg(tone(ON_ROW)).border_1()
                .border_color(tone(ON_RIM)).key_context(crate::actions::PICK_NAME_CTX)
                .child(div().flex_1().min_w_0().child(crate::text_menu::input(&s.name).appearance(false).text_color(hexa(INK, 1.))))
                .children(suggestions(s, p)),
        )
        .children(m.note.get().map(dim))
    } else {
        let name = |p: &Path| p.file_name().map_or_else(|| p.to_string_lossy().trim_end_matches('\\').to_string(), |n| n.to_string_lossy().into_owned());
        // (a folder that is a place has the place's name, as its tab does)
        let called = |d: &Path| m.places.iter().find(|p| super::nx_ask::key(&p.path) == super::nx_ask::key(d)).map_or_else(|| name(d), Place::name);
        let (text, first) = match &send {
            Send::Nothing => (if s.req.mode == Mode::Folder { tr("Elige una carpeta", "Choose a folder") } else { tr("Elige un archivo", "Choose a file") }.to_string(), None),
            Send::Folder(d) => (called(d), None),
            Send::Files(f) if f.len() > 1 => (format!("{} {}", f.len(), tr("archivos", "files")), f.first()),
            Send::Files(f) => (name(&f[0]), f.first()),
        };
        let chosen = first.map(|f| m.chosen.borrow().iter().find(|c| c.path() == *f).cloned().or_else(|| ws.active_view().read(cx).nx_find(f)).unwrap_or_else(|| Found { dir: f.parent().map(Path::to_path_buf).unwrap_or_default(), entry: Entry::new(&name(f), EntryKind::File, 0, 0, 0, 0) }));
        let pic = match (&send, chosen) {
            (_, Some(f)) => Some(face(ws, &f, 34., 24., 12., cx)),
            (Send::Folder(_), _) => Some(ink_icon(L::Folder, 17., MINT).into_any_element()),
            _ => None,
        };
        let empty = send == Send::Nothing;
        bar.child(
            h_flex()
                .id("mini-name").role(Role::TextInput).accessibility_id("1001").aria_label(name_label(s.req.mode)).aria_value(s.name.read(cx).value())
                .on_a11y_action(accesskit::Action::SetValue, name_heard(cx))
                .relative().h(px(34.)).min_w_0().max_w(relative(0.5)).gap(px(9.))
                .pl(px(if matches!(send, Send::Files(_)) { 5. } else { 12. }))
                .pr(px(12.)).items_center().rounded(px(17.))
                .bg(tone(if empty { (ON_ROW.0, 0.07) } else { ON_ROW }))
                .text_size(px(13.5))
                .when(empty, |d| d.text_color(hexa(DIM, 1.)))
                .children(pic)
                .child(one_line(text)),
        )
        .children(match m.note.get() {
            Some(n) => Some(dim(n)),
            None => (s.req.multi && s.req.mode == Mode::Open).then(|| dim(tr("Ctrl y clic para elegir más", "Ctrl and click to choose more"))),
        })
        .child(div().flex_1())
    };
    // The button says what it will do, in the program's own words when it has some.
    let dir = ws.active_view().read(cx).current_dir();
    let label: SharedString = match folder_choice(takes_folders(&s.req), &selection(ws, cx), &s.name.read(cx).value(), dir.as_deref()) {
        Some(_) => s.req.folder_label.replace('&', "").into(),
        None if s.req.mode == Mode::Folder && s.req.ok_label.trim().is_empty() => tr("Elegir esta carpeta", "Choose this folder").into(),
        None => ok_label(&s.req),
    };
    let kinds: SharedString = s.req.filters.get(s.filter_ix.get().saturating_sub(1) as usize).filter(|_| s.req.mode != Mode::Folder).map_or_else(|| tr("Más", "More").to_string(), |f| f.name.split(" (*").next().unwrap_or_default().to_string()).into();
    let ready = send != Send::Nothing;
    let at = s.ok_at.clone();
    bar.child(
        h_flex()
            .id("mini-kinds").role(Role::Button).aria_label(kinds.clone()).h(px(32.)).px(px(10.)).gap(px(6.)).max_w(px(220.))
            .items_center().flex_shrink_0().rounded(px(16.)).cursor_pointer()
            .hover(|d| d.bg(tone(HOVER)))
            .text_size(px(13.5)).text_color(hexa(DIM, 1.))
            .child(one_line(kinds))
            .child(ink_icon(L::ChevronDown, 12., DIM))
            .on_click(cx.listener(|ws, ev: &ClickEvent, window, cx| kinds_menu(ws, ev.position(), window, cx))),
    )
    .child(
        div()
            .id("mini-go").role(Role::Button).accessibility_id("1").aria_label(label.clone()).relative().h(px(36.)).px(px(24.)).flex().flex_shrink_0()
            .items_center().justify_center().rounded(px(18.))
            .bg(linear_gradient(180., linear_color_stop(hexa(GO[0], 1.), 0.), linear_color_stop(hexa(GO[1], 1.), 1.)))
            .text_color(hexa(GO[2], 1.)).font_weight(FontWeight::BOLD)
            .map(|d| if ready { d.cursor_pointer().hover(|d| d.opacity(0.9)) } else { d.opacity(0.4) })
            .child(label)
            .child(canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .on_click(cx.listener(|ws, _, window, cx| press_go(ws, window, cx))),
    )
    .into_any_element()
}

/// The file types, and under a line what upstream's strip had: the folder this program always starts in, and Windows' own window.
fn kinds_menu(ws: &mut Workspace, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Workspace>) {
    use crate::fluent_menu::{Item, Menu, MenuIcon};
    let Some(s) = mini(ws) else { return };
    let me = cx.entity().downgrade();
    let mut items = Vec::new();
    if s.req.mode != Mode::Folder {
        for (i, f) in s.req.filters.iter().enumerate() {
            let (me, ix) = (me.clone(), i as u32 + 1);
            let pick = move |window: &mut Window, cx: &mut App| drop(me.update(cx, |ws, cx| ws.set_pick_filter(ix, window, cx)));
            items.push(Item::action(f.name.clone(), MenuIcon::None, pick).checked(s.filter_ix.get() == ix));
        }
    }
    let key = app_key(&s.req);
    if !key.is_empty() {
        if !items.is_empty() {
            items.push(Item::Separator);
        }
        if let Some(dir) = ws.active_view().read(cx).current_dir().map(|d| d.display().to_string()) {
            let here = cx.global::<crate::settings::Settings>().dialog_folders.get(&key) == Some(&dir);
            items.push(Item::action(tr("Abrir siempre aquí", "Always open here"), MenuIcon::Lucide(L::Pin), move |_, cx| {
                let (key, dir) = (key.clone(), dir.clone());
                crate::settings::update(cx, move |st| {
                    if here { st.dialog_folders.remove(&key) } else { st.dialog_folders.insert(key, dir) };
                });
            }).checked(here));
        }
        let label = format!("{} {}", tr("Usar la ventana de Windows con", "Use Windows' own window with"), s.m().prep.program);
        items.push(Item::action(label, MenuIcon::Lucide(L::AppWindow), move |window, cx| drop(me.update(cx, |ws, cx| use_windows_dialog(ws, window, cx)))));
    }
    if !items.is_empty() {
        crate::fluent_menu::show(Menu { quick: Vec::new(), items }, at, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Stop, next_stop, resized};

    #[test]
    fn tab_goes_round_what_is_on_screen_only() {
        use Stop::*;
        let round = |save, page| {
            let mut at = Line;
            (0..4).map(|_| { at = next_stop(at, true, save, page); at }).collect::<Vec<_>>()
        };
        assert_eq!(round(false, false), [List, Line, List, Line]);
        assert_eq!(round(true, false), [List, Name, Line, List]);
        assert_eq!(round(false, true), [Line; 4], "on the page the list is not there");
        for save in [false, true] {
            for at in [Line, List] {
                assert_eq!(next_stop(next_stop(at, true, save, false), false, save, false), at, "Shift+Tab goes back");
            }
        }
    }

    use gpui::{px, size};

    #[test]
    fn a_window_only_moved_keeps_its_size_and_a_resized_one_what_he_added() {
        // (980 wide on the screen says 977 of itself: Windows' unseen frame)
        let (asked, was) = (size(px(980.), px(640.)), size(px(977.), px(637.)));
        assert_eq!(resized(asked, was, was), asked);
        assert_eq!(resized(asked, was, size(px(1077.), px(600.))), size(px(1080.), px(603.)));
    }
}
