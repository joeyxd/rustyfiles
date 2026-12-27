//! Flow mini: the small round window that answers when a program asks Windows for a file (product/flow/explorer/MINI.md in Nitro).
//!
//! The list, the search and the answer to the program stay upstream's. This module holds the look's one table, what is read before
//! the window opens, and the window's own settings; `sheet` (a child of `picker`) draws and listens, `ask` (another) has the rules.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use gpui::*;
use nitro_explorer_dialog::proto::{Mode, Request};
use parking_lot::RwLock;
use rf_win::known::KnownFolder;

use crate::theme::Palette;
use ask::{Place, Spot};

pub(crate) use crate::picker::nx_ask as ask;
pub(crate) mod frost;
pub(crate) mod latest;

/// False: the whole Explorer window of before answers again.
pub(crate) const ON: bool = true;

// ---- THE TABLE: material, radius and every colour of the mini. Another glass is another table. ----
/// A colour and how much of it.
pub(crate) type Tone = (u32, f32);
pub(crate) const SHEET_R: f32 = 26.;
pub(crate) const SIZE: (f32, f32) = (980., 640.);
pub(crate) const MIN_SIZE: (f32, f32) = (640., 420.);
/// Under the frost, and alone until the frost is ready.
pub(crate) const GROUND: Tone = (0x0f1840, 1.);
/// The sheet's veil over the frost: top, at 40 %, bottom.
pub(crate) const VEIL: [Tone; 3] = [(0x4056a8, 0.36), (0x141e50, 0.50), (0x0c1336, 0.62)];
pub(crate) const FROST_W: u32 = 200;
pub(crate) const FROST_BLUR: f32 = 7.;
pub(crate) const FROST_SATURATION: f32 = 1.15;
pub(crate) const SHEET_RIM: Tone = (0xd6e2ff, 0.45);
pub(crate) const RIM: Tone = (0xc6d6ff, 0.26);
/// A capsule (line, places, foot): top, bottom.
pub(crate) const CAPSULE: [Tone; 2] = [(0x546abe, 0.34), (0x121c4c, 0.58)];
pub(crate) const CARD: [Tone; 2] = [(0x8caaff, 0.42), (0x324aa0, 0.46)];
pub(crate) const CARD_RIM: Tone = (0xc4d6ff, 0.50);
/// The folder's sheet from 40 % and at its end; its beginning is the place's colour.
pub(crate) const FOLD: [Tone; 2] = [(0x3a62a8, 0.50), (0x1a2660, 0.62)];
pub(crate) const FOLD_TOP: f32 = 0.62;
/// What the list fades into at the sheet's foot, and over how much.
pub(crate) const FADE: (u32, f32) = (0x26346e, 34.);
pub(crate) const ON_ROW: Tone = (0xd6e4ff, 0.18);
pub(crate) const ON_RIM: Tone = (0xd6e4ff, 0.30);
pub(crate) const HOVER: Tone = (0xd6e4ff, 0.09);
pub(crate) const MINT: u32 = 0x7dffd8;
pub(crate) const INK: u32 = 0xf4f7ff;
pub(crate) const DIM: u32 = 0xb3c2ea;
/// The green button: top, bottom, its words.
pub(crate) const GO: [u32; 3] = [0x9affe4, 0x5fe9c4, 0x07332c];
/// What opens over the sheet (a name box, a question).
pub(crate) const RAISED: Tone = (0x18224e, 0.98);
/// The list's tiles: the room each asks for, the gap upstream leaves, the row's height, the face's size and corners.
pub(crate) const TILE_W: f32 = 116.;
pub(crate) const TILE_GAP: f32 = 4.;
pub(crate) const TILE_H: f32 = 108.;
pub(crate) const TILE_FACE: (f32, f32) = (92., 60.);
pub(crate) const TILE_R: f32 = 9.;

pub(crate) fn spot_color(spot: Spot, nth: usize) -> u32 {
    match spot {
        Spot::Latest => 0x7dffd8,
        Spot::Downloads => 0x62e6b8,
        Spot::Pictures => 0xb3a4ff,
        Spot::Desktop => 0x9fc0ff,
        Spot::Documents => 0x8fb4ff,
        Spot::Videos => 0x6fd6ef,
        Spot::Drive => 0xc3cee8,
        Spot::Been => [0x8fb4ff, 0xf1b48c][nth % 2],
    }
}
// ---- the end of the table ----

pub(crate) fn hexa(color: u32, a: f32) -> Hsla {
    Hsla { a, ..rgb(color).into() }
}

pub(crate) fn tone(t: Tone) -> Hsla {
    hexa(t.0, t.1)
}

/// A gradient downwards, a little to the left, as the drawing's.
pub(crate) fn fall(from: Tone, to: Tone) -> Background {
    linear_gradient(172., linear_color_stop(tone(from), 0.), linear_color_stop(tone(to), 1.))
}

/// The windows that are minis: the palette asks by window.
static MINIS: RwLock<Vec<isize>> = RwLock::new(Vec::new());

/// The mini's colours for its own window, so that upstream's list wears them. Whether `hwnd` is a mini.
pub(crate) fn palette(hwnd: isize, p: &mut Palette) -> bool {
    if hwnd == 0 || !MINIS.read().contains(&hwnd) {
        return false;
    }
    let clear = hexa(0, 0.);
    p.dark = true;
    p.text = hexa(INK, 1.);
    p.text_secondary = hexa(DIM, 1.);
    p.text_tertiary = hexa(DIM, 0.75);
    (p.window_bg, p.content_bg, p.titlebar_bg, p.sidebar_bg, p.bar_bg) = (clear, clear, clear, clear, clear);
    p.card_bg = tone(RAISED);
    p.border = tone(RIM);
    p.divider = hexa(RIM.0, 0.14);
    p.hover = tone(HOVER);
    p.pressed = tone(ON_ROW);
    p.accent = hexa(MINT, 1.);
    p.accent_text = hexa(GO[2], 1.);
    p.selection = hexa(MINT, 0.16);
    p.selection_border = hexa(MINT, 0.85);
    true
}

/// This window is a mini from now until the value is dropped (Windows gives a closed window's number to another one).
pub(crate) struct Worn(pub isize);

impl Drop for Worn {
    fn drop(&mut self) {
        MINIS.write().retain(|h| *h != self.0);
    }
}

pub(crate) fn dress(hwnd: isize) -> Worn {
    MINIS.write().push(hwnd);
    rf_win::window::set_no_system_frame(hwnd);
    Worn(hwnd)
}

/// `NITRO_EXPLORER_MINI_TEST`: a file that places the window out of sight and gives it a made-up home.
#[derive(Clone, Debug, serde::Deserialize)]
pub(crate) struct Test {
    pub at: [i32; 2],
    pub home: PathBuf,
}

pub(crate) fn test() -> Option<&'static Test> {
    static TEST: OnceLock<Option<Test>> = OnceLock::new();
    TEST.get_or_init(|| serde_json::from_slice(&std::fs::read(std::env::var_os("NITRO_EXPLORER_MINI_TEST")?).ok()?).ok()).as_ref()
}

/// What the window needs from the disk and from Windows, read before it opens, off the drawing thread.
pub(crate) struct Prep {
    pub places: Vec<Place>,
    /// The last folders he was in, those that are still there.
    pub last: Vec<PathBuf>,
    pub program: String,
    pub exe: Option<PathBuf>,
    pub found: Option<oneshot::Receiver<Vec<latest::Found>>>,
    pub shots: PathBuf,
}

static DOWNLOADS: RwLock<String> = RwLock::new(String::new());

pub(crate) fn is_downloads(p: &Path) -> bool {
    *DOWNLOADS.read() == ask::key(p) && !p.as_os_str().is_empty()
}

pub(crate) fn prepare(req: &Request) -> Prep {
    let at = Instant::now();
    let home = |k: KnownFolder, name: &str| match test() {
        Some(t) => Some(t.home.join(name)),
        None => k.path(),
    };
    let usual = [
        (Spot::Downloads, home(KnownFolder::Downloads, "Downloads")),
        (Spot::Pictures, home(KnownFolder::Pictures, "Pictures")),
        (Spot::Desktop, home(KnownFolder::Desktop, "Desktop")),
        (Spot::Documents, home(KnownFolder::Documents, "Documents")),
        (Spot::Videos, home(KnownFolder::Videos, "Videos")),
    ];
    let mut places: Vec<Place> = Vec::new();
    if req.mode == Mode::Open {
        places.push(Place { spot: Spot::Latest, path: PathBuf::new() });
    }
    places.extend(usual.into_iter().filter_map(|(spot, p)| Some(Place { spot, path: p? })));
    let fixed = |l: &char| rf_win::drives::kind_of(*l) == rf_win::DriveKind::Fixed;
    places.extend(rf_win::drives::letters_of_mask(rf_win::drives::drive_mask()).into_iter().filter(fixed).map(|l| Place { spot: Spot::Drive, path: format!("{l}:\\").into() }));
    let of = |spot| places.iter().find(|p| p.spot == spot).map(|p| p.path.clone()).unwrap_or_default();
    *DOWNLOADS.write() = ask::key(&of(Spot::Downloads));
    let shots = of(Spot::Pictures).join("Screenshots");
    let found = (req.mode == Mode::Open).then(|| {
        let (tx, rx) = oneshot::channel();
        let dirs = latest::folders(&places, &shots);
        std::thread::spawn(move || {
            if let Some(all) = latest::scan(&dirs, at + latest::SOON) {
                let _ = tx.send(all);
            }
        });
        rx
    });
    let exe = rf_win::nx_mini::exe_of_window(req.owner).filter(|e| !rf_win::drives::is_network_path(e));
    let program = ask::program(exe.as_deref().and_then(rf_win::pe::info).and_then(|i| i.description).as_deref(), &req.app);
    crate::folder_history::load();
    let last = crate::folder_history::latest(&crate::folder_history::snapshot(), 12, &[]);
    // (side by side and with one short limit: a disk that sleeps or does not answer never holds the window back)
    let ask = last.into_iter().filter(|p| !rf_win::drives::is_network_path(p)).map(|p| p.to_string_lossy().into_owned()).collect();
    let mut last = Vec::new();
    crate::FolderChecks::start(ask, Duration::from_millis(120)).each_folder(|p| last.push(PathBuf::from(p)));
    Prep { places, last, program, exe, found, shots }
}

/// Where the window starts when neither the program nor its last time names a folder.
pub(crate) fn first_folder(prep: &Prep, mode: Mode) -> Option<PathBuf> {
    let want = if mode == Mode::Open { Spot::Downloads } else { Spot::Documents };
    prep.places.iter().find(|p| p.spot == want).map(|p| p.path.clone())
}

/// The size he left it at, else the drawing's; at most 95 % of the work area.
pub(crate) fn window_size(kept: Option<[u16; 2]>, area: Size<Pixels>) -> Size<Pixels> {
    let (w, h) = kept.map_or(SIZE, |[w, h]| (f32::from(w), f32::from(h)));
    size(px(w).min(area.width * 0.95).max(px(MIN_SIZE.0)), px(h).min(area.height * 0.95).max(px(MIN_SIZE.1)))
}

pub(crate) fn options(mut o: WindowOptions) -> WindowOptions {
    o.window_min_size = Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1)));
    o.window_background = WindowBackgroundAppearance::Transparent;
    if test().is_some() {
        // (a window whose place is on no screen is opened by GPUI in the middle of one: it is shown afterwards, where it should be)
        (o.focus, o.show) = (false, false);
    }
    o
}

/// Makes the glass ready before the first question: once, when the Explorer has been up for a few seconds.
pub(crate) fn warm(cx: &mut App) {
    if ON {
        cx.background_executor().spawn(async_warm(cx.background_executor().clone())).detach();
    }
}

async fn async_warm(ex: BackgroundExecutor) {
    ex.timer(Duration::from_secs(8)).await;
    frost::refresh(test().map(|t| t.home.as_path()));
}

#[cfg(test)]
mod tests {
    use super::{ask::Spot, ask::Place, first_folder, window_size};
    use gpui::{px, size};

    #[test]
    fn the_window_has_the_drawings_size_the_kept_one_and_room_on_a_small_screen() {
        let big = size(px(2560.), px(1400.));
        assert_eq!(window_size(None, big), size(px(980.), px(640.)));
        assert_eq!(window_size(Some([1200, 700]), big), size(px(1200.), px(700.)));
        assert_eq!(window_size(Some([300, 200]), big), size(px(640.), px(420.)));
        assert_eq!(window_size(Some([4000, 3000]), size(px(1000.), px(600.))), size(px(950.), px(570.)));
    }

    #[test]
    fn only_a_window_of_the_mini_wears_its_colours() {
        let mut p = crate::theme::Palette::dark();
        let text = p.text;
        assert!(!super::palette(0, &mut p) && !super::palette(-77, &mut p));
        assert_eq!(p.text, text);
        super::MINIS.write().push(-77);
        let worn = super::Worn(-77);
        assert!(super::palette(-77, &mut p));
        assert_ne!(p.text, text);
        drop(worn);
        assert!(!super::palette(-77, &mut p), "Windows gives the number to another window later");
    }

    #[test]
    fn a_question_without_a_folder_starts_in_downloads_and_a_save_in_documents() {
        use nitro_explorer_dialog::proto::Mode;
        let place = |spot, p: &str| Place { spot, path: p.into() };
        let prep = super::Prep {
            places: vec![place(Spot::Latest, ""), place(Spot::Downloads, r"C:\d"), place(Spot::Documents, r"C:\doc")],
            last: Vec::new(),
            program: String::new(),
            exe: None,
            found: None,
            shots: Default::default(),
        };
        assert_eq!(first_folder(&prep, Mode::Open), Some(r"C:\d".into()));
        assert_eq!(first_folder(&prep, Mode::Save), Some(r"C:\doc".into()));
        assert_eq!(first_folder(&prep, Mode::Folder), Some(r"C:\doc".into()));
    }
}
