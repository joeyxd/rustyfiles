//! nx: Halo's place for the kind of file: what is done most with a zip, a picture, a program… stands on the circle, not in "Más".
//! The opening names one (`own`), Nitro draws it, and a pick comes back here. The wire: product/halo/CONTRACT.md, "The file's own place".
use std::path::{Path, PathBuf};

use gpui::{App, Context, Window};
use rf_win::{ctxmenu::ShellTarget, fileactions as files};
use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};

use crate::folder_view::FolderView;
use crate::status_center::{self as jobs, ExtractTo};
use crate::t;

/// Past this many things their names are not read one by one before the ring: it must come at once.
const MOST: usize = 500;
/// Papers that are printed. (A picture or a text file can be too, and it is not what is done most with them.)
const PAPERS: [&str; 11] = ["pdf", "doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "ppt", "pptx", "odp"];
const SOUNDS_AND_VIDEOS: [&str; 15] = ["mp3", "wav", "flac", "m4a", "aac", "ogg", "opus", "wma", "mp4", "mkv", "mov", "avi", "webm", "m4v", "wmv"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Own { Here, Smart, Named, Where, Zip, SevenZ, Archive, Wallpaper, Left, Right, Admin, Mount, Install, Print }

pub(crate) fn pick(action: &str) -> Option<Own> {
    Some(match action {
        "extract.here" => Own::Here,
        "extract.smart" => Own::Smart,
        "extract.named" => Own::Named,
        "extract.where" => Own::Where,
        "compress.zip" => Own::Zip,
        "compress.7z" => Own::SevenZ,
        "compress.more" => Own::Archive,
        "picture.wallpaper" => Own::Wallpaper,
        "picture.left" => Own::Left,
        "picture.right" => Own::Right,
        "win.admin" => Own::Admin,
        "win.mount" => Own::Mount,
        "win.install" => Own::Install,
        "win.print" => Own::Print,
        _ => return None,
    })
}

fn ends(path: &Path, list: &[&str]) -> bool {
    path.extension().and_then(|end| end.to_str()).is_some_and(|end| list.iter().any(|one| one.eq_ignore_ascii_case(end)))
}

/// The kind of what was clicked, "" when it has no act of its own: the ring is then as it always was. Names only, and the registry for the
/// few that need a command of Windows.
pub(crate) fn offered(items: &[PathBuf], dir: &Path, single_dir: bool) -> &'static str {
    let [first, rest @ ..] = items else { return "" };
    if single_dir || items.len() > MOST || !crate::ctx_menu::can_open_terminal(dir) { return ""; }
    let (one, all) = (rest.is_empty(), |is: fn(&Path) -> bool| items.iter().all(|path| is(path)));
    if one && files::is_disk_image(first) && files::has_verb(first, "mount") { return "mount"; }
    if all(rf_archive::is_supported) { return "extract"; }
    if all(|path| files::is_image(path) && rf_win::rotate::can_rotate(path)) { return "picture"; }
    if all(files::is_font) { return "install"; }
    if !one { return "compress"; }
    if files::is_runnable(first) { return "admin"; }
    if ends(first, &PAPERS) && files::has_verb(first, "print") { return "print"; }
    if ends(first, &SOUNDS_AND_VIDEOS) && crate::ctx_menu::convert_rows(items).is_some() { return "convert"; }
    ""
}

impl Own {
    /// Each does what its row of the Explorer's own menu does (ctx_menu.rs).
    pub(crate) fn run(self, view: &mut FolderView, items: Vec<PathBuf>, window: &mut Window, cx: &mut Context<FolderView>) {
        match self {
            Own::Here => jobs::extract_to(cx, items, ExtractTo::Here),
            Own::Smart => jobs::extract_to(cx, items, ExtractTo::Smart),
            Own::Named => jobs::extract_to(cx, items, ExtractTo::Named),
            Own::Where => jobs::extract_pick(cx, items),
            Own::Zip => crate::ctx_menu::quick_compress(cx, items, Some(rf_archive::Format::Zip)),
            Own::SevenZ => crate::ctx_menu::quick_compress(cx, items, Some(rf_archive::Format::SevenZ)),
            Own::Archive => crate::ctx_menu::create_archive_dialog(items, window, cx),
            Own::Left => view.rotate_selection(false, window, cx),
            Own::Right => view.rotate_selection(true, window, cx),
            Own::Wallpaper => if let Some(picture) = items.into_iter().next() {
                std::thread::spawn(move || if let Err(e) = files::set_wallpaper(&picture) { log::warn!("halo wallpaper: {e:#}"); });
            },
            Own::Admin => verb(ShellTarget::One(items[0].clone()), "runas"),
            Own::Mount => verb(ShellTarget::One(items[0].clone()), "mount"),
            Own::Print => verb(ShellTarget::Items(items), "print"),
            Own::Install => install(items, cx),
        }
    }
    /// The acts of one thing alone never run on several.
    pub(crate) fn fits(self, items: usize) -> bool { items == 1 || items > 1 && !matches!(self, Own::Wallpaper | Own::Admin | Own::Mount) }
}

fn verb(target: ShellTarget, verb: &'static str) {
    let mut at = POINT::default();
    let _ = unsafe { GetCursorPos(&mut at) };
    rf_win::sta::run(move |owner| if let Err(e) = rf_win::ctxmenu::invoke_verb(owner, &target, verb, (at.x, at.y)) { log::warn!("halo {verb}: {e:#}"); });
}

fn install(fonts: Vec<PathBuf>, cx: &mut App) {
    let title = format!("{} {}", t!("Yazı tipi yükleniyor:"), crate::i18n::items(fonts.len()));
    jobs::start_with(cx, title, move |_| {
        for font in &fonts { files::install_font_for_user(font)?; }
        Ok(true)
    }, None);
}

#[cfg(test)]
mod tests {
    use super::{Own, offered, pick};
    use std::path::{Path, PathBuf};

    fn kind(names: &[&str]) -> &'static str {
        let dir = Path::new(r"C:\Users\me\Descargas");
        offered(&names.iter().map(|name| dir.join(name)).collect::<Vec<PathBuf>>(), dir, false)
    }

    #[test]
    fn each_kind_of_file_has_the_act_that_is_done_most_with_it() {
        for (names, own) in [
            (&["fotos.zip"][..], "extract"), (&["a.RAR"], "extract"), (&["a.tar.gz", "b.7z"], "extract"), (&["playa.jpg"], "picture"), (&["a.png", "b.JPG"], "picture"),
            (&["letra.ttf"], "install"), (&["setup.exe"], "admin"), (&["a.bat"], "admin"), (&["a.txt", "b.jpg"], "compress"), (&["a.zip", "b.txt"], "compress"),
            (&["notas.txt"], ""), (&["sin-nombre"], ""), (&["dibujo.tmp"], ""),
        ] { assert_eq!(kind(names), own, "{names:?}"); }
        assert_eq!(offered(&[PathBuf::from(r"C:\a\fotos.zip")], Path::new(r"C:\a"), true), "", "a folder with a zip's name is a folder");
        assert_eq!(offered(&[PathBuf::from("ftp://site/a.zip")], Path::new("ftp://site/"), false), "");
        assert_eq!(offered(&[], Path::new(r"C:\a"), false), "");
    }

    #[test]
    fn a_pick_of_one_thing_never_runs_on_several() {
        for (action, one_alone) in [("extract.here", false), ("extract.where", false), ("compress.zip", false), ("picture.left", false), ("win.print", false), ("win.install", false),
            ("picture.wallpaper", true), ("win.admin", true), ("win.mount", true)] {
            let own = pick(action).unwrap();
            assert_eq!((own.fits(0), own.fits(1), own.fits(2)), (false, true, !one_alone), "{action}");
        }
        assert_eq!((pick("extract.smart"), pick("win.delete"), pick("extract")), (Some(Own::Smart), None, None));
    }
}
