//! Flow mini's plain rules, without a window and without the disk: who asks, which places, what the line means, what would be sent.

use std::path::{Path, PathBuf};

use nitro_explorer_dialog::proto::{Mode, Request};

use super::{folder_choice, name_from_pasted, names_text, parse_names, resolve, takes_folders};
use crate::nx_i18n::tr;
use crate::nx_mini::latest::Found;

/// What the chosen file type asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Image,
    Video,
    Audio,
    Pdf,
    Any,
}

const IMAGE: &str = " png jpg jpeg jpe jfif pjp pjpeg gif bmp dib webp tif tiff ico cur heic heif avif svg svgz xbm apng jxl jxr psd raw cr2 cr3 nef arw dng ";
const VIDEO: &str = " mp4 mov mkv avi wmv webm m4v mpg mpeg mpe m1v m2v flv ogv ogm qt 3gp 3g2 asf asx m2ts mts divx ts ";
const AUDIO: &str = " mp3 wav flac aac ogg oga opus m4a m4b wma aif aiff aifc mid midi weba amr mka ";

pub(crate) fn kind_of(spec: &str) -> Kind {
    let mut exts = Vec::new();
    for p in spec.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        match p.strip_prefix("*.") {
            Some(e) if !e.contains(['*', '?']) => exts.push(format!(" {} ", e.to_lowercase())),
            _ => return Kind::Any,
        }
    }
    let all = |of: &str| !exts.is_empty() && exts.iter().all(|e| of.contains(e.as_str()));
    match () {
        _ if all(IMAGE) => Kind::Image,
        _ if all(VIDEO) => Kind::Video,
        _ if all(AUDIO) => Kind::Audio,
        _ if all(" pdf ") => Kind::Pdf,
        _ => Kind::Any,
    }
}

/// "12 imágenes", "34 cosas": the folder's tab. The kind's own word only when nothing else (a folder) is among them.
pub(crate) fn counted(n: usize, kind: Kind, only_files: bool) -> String {
    let (one, many) = match kind {
        Kind::Image if only_files => (tr("imagen", "image"), tr("imágenes", "images")),
        Kind::Video if only_files => (tr("video", "video"), tr("videos", "videos")),
        Kind::Audio if only_files => (tr("audio", "audio file"), tr("audios", "audio files")),
        Kind::Pdf if only_files => (tr("PDF", "PDF"), tr("PDF", "PDFs")),
        _ => (tr("cosa", "item"), tr("cosas", "items")),
    };
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The program's name: what its file says of itself, else the file's own name with a capital.
pub(crate) fn program(description: Option<&str>, app: &str) -> String {
    if let Some(d) = description.map(str::trim).filter(|d| !d.is_empty()) {
        return d.to_string();
    }
    let app = app.trim();
    let stem = if app.to_lowercase().ends_with(".exe") { &app[..app.len() - 4] } else { app };
    let mut c = stem.chars();
    match c.next() {
        Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
        None => tr("Un programa", "A program").to_string(),
    }
}

/// Titles that say nothing of the program's own.
const GENERIC: &[&str] = &[
    "abrir", "abrir archivo", "abrir archivos", "abrir carpeta", "open", "open file", "open files", "open folder", "guardar", "guardar como",
    "guardar archivo", "save", "save as", "save file", "save file as", "seleccionar carpeta", "seleccione una carpeta", "selecciona una carpeta",
    "seleccionar archivo", "seleccionar archivos", "elegir archivo", "elegir archivos", "elegir carpeta", "select folder", "select a folder",
    "select file", "select files", "select a file", "choose file", "choose files", "choose a file", "choose folder", "choose a folder",
    "browse for folder", "buscar carpeta", "file upload", "carga de archivos", "cargar archivo", "cargar archivos", "subir archivo", "subir archivos",
];

/// Who asks, at the top left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Who {
    /// The sentence's strong part, and the rest of it.
    pub program: String,
    pub asks: String,
    /// The program's own title, when it says something: whole, for it can be a warning (Chrome's, when a site saves a file).
    pub words: Option<String>,
}

pub(crate) fn who(req: &Request, spec: &str, program: &str) -> Who {
    let title = req.title.trim();
    let plain = title.trim_end_matches(['…', '.', ':']).replace('&', "").trim().to_lowercase();
    let words = (!plain.is_empty() && !GENERIC.contains(&plain.as_str())).then(|| title.replace('&', ""));
    let says = match (req.mode, req.multi) {
        (Mode::Save, _) => tr("guarda un archivo", "saves a file"),
        (Mode::Folder, _) => tr("pide una carpeta", "asks for a folder"),
        (Mode::Open, false) => match kind_of(spec) {
            Kind::Image => tr("pide una imagen", "asks for an image"),
            Kind::Video => tr("pide un video", "asks for a video"),
            Kind::Audio => tr("pide un audio", "asks for an audio file"),
            Kind::Pdf => tr("pide un PDF", "asks for a PDF"),
            Kind::Any => tr("pide un archivo", "asks for a file"),
        },
        (Mode::Open, true) => match kind_of(spec) {
            Kind::Image => tr("pide imágenes", "asks for images"),
            Kind::Video => tr("pide videos", "asks for videos"),
            Kind::Audio => tr("pide audios", "asks for audio files"),
            Kind::Pdf => tr("pide archivos PDF", "asks for PDFs"),
            Kind::Any => tr("pide archivos", "asks for files"),
        },
    };
    Who { program: program.to_string(), asks: format!(" {says}"), words }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Spot {
    Latest,
    Downloads,
    Pictures,
    Desktop,
    Documents,
    Videos,
    Drive,
    /// "Donde estuviste".
    Been,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub spot: Spot,
    /// Empty for "Lo último".
    pub path: PathBuf,
}

impl Place {
    pub fn name(&self) -> String {
        match self.spot {
            Spot::Latest => tr("Lo último", "Latest").into(),
            Spot::Downloads => tr("Descargas", "Downloads").into(),
            Spot::Pictures => tr("Imágenes", "Pictures").into(),
            Spot::Desktop => tr("Escritorio", "Desktop").into(),
            Spot::Documents => tr("Documentos", "Documents").into(),
            Spot::Videos => tr("Videos", "Videos").into(),
            Spot::Drive => self.path.to_string_lossy().trim_end_matches('\\').to_string(),
            Spot::Been => rf_core::history::display_name(&self.path),
        }
    }
}

/// The same folder whatever its capitals or a bar at its end.
pub(crate) fn key(p: &Path) -> String {
    p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase()
}

pub(crate) const BEEN: usize = 4;

/// "Donde estuviste": the folders open now, then the last ones; none twice, none that is a place already, none on the network.
pub(crate) fn been(open: &[PathBuf], last: &[PathBuf], places: &[Place], network: impl Fn(&Path) -> bool) -> Vec<Place> {
    let mut seen: Vec<String> = places.iter().map(|p| key(&p.path)).collect();
    let mut out = Vec::new();
    for p in open.iter().chain(last) {
        let k = key(p);
        if out.len() == BEEN || k.is_empty() || seen.contains(&k) || network(p) {
            continue;
        }
        seen.push(k);
        out.push(Place { spot: Spot::Been, path: p.clone() });
    }
    out
}

/// The place a folder belongs to: the deepest one it is, or is in.
pub(crate) fn place_of(places: &[Place], dir: &Path) -> Option<usize> {
    let k = key(dir);
    let holds = |p: &Place| {
        let root = key(&p.path);
        !root.is_empty() && (k == root || k.starts_with(&format!("{root}\\")))
    };
    places.iter().enumerate().filter(|(_, p)| holds(p)).max_by_key(|(i, p)| (key(&p.path).len(), std::cmp::Reverse(*i))).map(|(i, _)| i)
}

/// What the text in the line is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Said {
    Nothing,
    Path(PathBuf),
    Search(String),
}

pub(crate) fn said(text: &str) -> Said {
    let t = name_from_pasted(text);
    let b = t.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    if t.is_empty() {
        Said::Nothing
    } else if drive && b.len() == 2 {
        Said::Path(PathBuf::from(format!("{t}\\")))
    } else if (drive && matches!(b[2], b'\\' | b'/')) || (t.starts_with(r"\\") && t.len() > 2) {
        Said::Path(PathBuf::from(t.replace('/', "\\")))
    } else {
        Said::Search(t)
    }
}

/// What the green button would send, which is what the foot shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Send {
    Nothing,
    Files(Vec<PathBuf>),
    Folder(PathBuf),
}

/// The list's selection, the name box and the folder on screen, as `picker::accept_as_typed` reads them: the same questions in the
/// same order. `folder`: whether a path is a folder (asked for a typed name in Folder mode only).
pub(crate) fn what(req: &Request, sel: &[(PathBuf, bool)], text: &str, dir: Option<&Path>, folder: impl Fn(&Path) -> bool) -> Send {
    let text = text.trim();
    let some = |files: Vec<PathBuf>| if files.is_empty() { Send::Nothing } else { Send::Files(if req.multi { files } else { files.into_iter().take(1).collect() }) };
    match req.mode {
        Mode::Folder => match sel {
            [(p, true)] => Send::Folder(p.clone()),
            _ => resolve(dir, text).filter(|p| !text.is_empty() && folder(p)).or(dir.map(Path::to_path_buf)).map_or(Send::Nothing, Send::Folder),
        },
        Mode::Save => (!text.is_empty()).then(|| resolve(dir, text)).flatten().map_or(Send::Nothing, |p| Send::Files(vec![p])),
        Mode::Open => {
            if let Some(f) = folder_choice(takes_folders(req), sel, text, dir) {
                return Send::Folder(f);
            }
            let files: Vec<PathBuf> = sel.iter().filter(|(_, d)| !d).map(|(p, _)| p.clone()).collect();
            if !files.is_empty() && text == names_text(&files) {
                return some(files);
            }
            some(parse_names(text).iter().filter_map(|n| resolve(dir, n)).collect())
        }
    }
}

/// The name box's text for files chosen outside the list: whole paths, which the answer takes from any folder.
pub(crate) fn whole_paths(files: &[Found]) -> String {
    match files {
        [one] => one.path().to_string_lossy().into_owned(),
        _ => files.iter().map(|f| format!("\"{}\"", f.path().display())).collect::<Vec<_>>().join(" "),
    }
}

/// "hace 2 min": how long ago, from two times in milliseconds. `None` past a week: the date says more.
pub(crate) fn ago(then: i64, now: i64) -> Option<String> {
    let min = (now - then).max(0) / 60_000;
    let (n, es, en) = match min {
        0 => return Some(tr("ahora mismo", "just now").into()),
        1..=59 => (min, "min", "min ago"),
        60..=1439 => (min / 60, "h", "h ago"),
        1440..=10079 => (min / 1440, "d", "d ago"),
        _ => return None,
    };
    Some(if tr("es", "en") == "es" { format!("hace {n} {es}") } else { format!("{n} {en}") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nitro_explorer_dialog::proto::Filter;

    const PICS: &str = "*.png;*.JPG;*.jpeg;*.webp;*.svgz;*.xbm";

    fn req(mode: Mode, multi: bool, title: &str) -> Request {
        Request { mode, multi, title: title.into(), filters: vec![Filter { name: "x".into(), spec: PICS.into() }], filter_index: 1, ..Request::default() }
    }

    fn in_spanish() {
        rf_i18n::set(rf_i18n::Lang::from_code("es"));
    }

    #[test]
    fn the_sentence_says_who_asks_and_for_what() {
        in_spanish();
        let say = |mode, multi, title: &str, spec: &str| {
            let w = who(&req(mode, multi, title), spec, "Chrome");
            (w.program + &w.asks, w.words)
        };
        let ours = |mode, multi, title: &str, spec: &str| {
            let (sentence, words) = say(mode, multi, title, spec);
            assert_eq!(words, None, "{title}");
            sentence
        };
        assert_eq!(ours(Mode::Open, false, "", PICS), "Chrome pide una imagen");
        assert_eq!(ours(Mode::Open, true, "Abrir", PICS), "Chrome pide imágenes");
        assert_eq!(ours(Mode::Open, false, "Open", "*.mp4;*.webm"), "Chrome pide un video");
        assert_eq!(ours(Mode::Open, false, "Open…", "*.mp3"), "Chrome pide un audio");
        assert_eq!(ours(Mode::Open, false, "&Open", "*.pdf"), "Chrome pide un PDF");
        for any in ["*.*", "", "*.png;*.pdf", "*.png;*", "*.zip"] {
            assert_eq!(ours(Mode::Open, false, "", any), "Chrome pide un archivo", "{any}");
        }
        assert_eq!(ours(Mode::Save, false, "Save As", "*.*"), "Chrome guarda un archivo");
        assert_eq!(ours(Mode::Folder, false, "Seleccionar carpeta", ""), "Chrome pide una carpeta");
        // the program's own words stay whole, also when they begin like a plain title, and never in the place of who asks
        let both = |s: &str, words: &str| (s.to_string(), Some(words.to_string()));
        assert_eq!(say(Mode::Open, false, "Elige tu foto de perfil", PICS), both("Chrome pide una imagen", "Elige tu foto de perfil"));
        assert_eq!(say(Mode::Open, false, "Open &Workspace from File", "*.*"), both("Chrome pide un archivo", "Open Workspace from File"));
        let warning = "Advertencia: Este sitio puede ver los cambios que haces";
        assert_eq!(say(Mode::Save, false, warning, "*.txt"), both("Chrome guarda un archivo", warning));
    }

    #[test]
    fn a_program_has_its_own_name_else_its_files() {
        in_spanish();
        assert_eq!(program(Some(" Google Chrome "), "chrome.exe"), "Google Chrome");
        assert_eq!(program(Some("  "), "chrome.EXE"), "Chrome");
        assert_eq!(program(None, "órbita.exe"), "Órbita");
        assert_eq!(program(None, ""), "Un programa");
    }

    #[test]
    fn the_tab_counts_what_is_shown() {
        in_spanish();
        assert_eq!(counted(12, Kind::Image, true), "12 imágenes");
        assert_eq!(counted(1, Kind::Image, true), "1 imagen");
        assert_eq!(counted(34, Kind::Image, false), "34 cosas");
        assert_eq!(counted(0, Kind::Any, true), "0 cosas");
    }

    fn at(spot: Spot, p: &str) -> Place {
        Place { spot, path: p.into() }
    }

    #[test]
    fn where_he_was_has_no_double_no_place_no_network_and_four_at_most() {
        let places = [at(Spot::Latest, ""), at(Spot::Downloads, r"C:\me\Downloads"), at(Spot::Drive, r"C:\")];
        let v = |l: &[&str]| l.iter().map(PathBuf::from).collect::<Vec<_>>();
        let net = |p: &Path| p.starts_with(r"\\nas\x") || p.starts_with(r"Z:\");
        let got = been(&v(&[r"C:\work\A", r"C:\", r"\\nas\x\media"]), &v(&[r"c:\WORK\a\", r"C:\me\downloads", r"Z:\m", r"C:\b", "", r"C:\c", r"C:\d", r"C:\e"]), &places, net);
        assert_eq!(got.iter().map(|p| p.path.to_string_lossy().into_owned()).collect::<Vec<_>>(), [r"C:\work\A", r"C:\b", r"C:\c", r"C:\d"]);
        assert!(got.iter().all(|p| p.spot == Spot::Been));
    }

    #[test]
    fn a_folder_belongs_to_the_deepest_place_it_is_in() {
        let places = [at(Spot::Latest, ""), at(Spot::Pictures, r"C:\me\Pictures"), at(Spot::Drive, r"C:\"), at(Spot::Been, r"C:\me\Pictures\trip")];
        assert_eq!(place_of(&places, Path::new(r"c:\me\pictures\2026")), Some(1));
        assert_eq!(place_of(&places, Path::new(r"C:\me\Pictures\trip\1")), Some(3));
        assert_eq!(place_of(&places, Path::new(r"C:\me\PicturesOld")), Some(2));
        assert_eq!(place_of(&places, Path::new(r"D:\x")), None);
    }

    #[test]
    fn the_line_tells_a_path_from_a_name() {
        let path = |p: &str| Said::Path(PathBuf::from(p));
        assert_eq!(said("  "), Said::Nothing);
        assert_eq!(said(r#""C:\Users\me\a b.png""#), path(r"C:\Users\me\a b.png"));
        assert_eq!(said("c:/x/y"), path(r"c:\x\y"));
        assert_eq!(said("D:"), path(r"D:\"));
        assert_eq!(said(r"\\nas\media"), path(r"\\nas\media"));
        assert_eq!(said("\r\nC:\\a.png\r\nC:\\b.png"), path(r"C:\a.png"));
        assert_eq!(said("glaciar"), Said::Search("glaciar".into()));
        assert_eq!(said("a:b"), Said::Search("a:b".into()));
        assert_eq!(said(r"fotos\2026"), Said::Search(r"fotos\2026".into()));
        assert_eq!(said(r"\\"), Said::Search(r"\\".into()));
    }

    fn found(p: &str) -> Found {
        let p = Path::new(p);
        Found { dir: p.parent().unwrap().into(), entry: rf_core::Entry::new(&p.file_name().unwrap().to_string_lossy(), rf_core::EntryKind::File, 1, 1, 1, 0) }
    }

    #[test]
    fn the_foot_shows_what_the_button_sends() {
        let dir = Some(Path::new(r"C:\here"));
        let (a, b) = (PathBuf::from(r"C:\here\a.png"), PathBuf::from(r"C:\here\b.png"));
        let no = |_: &Path| false;
        let (one, many) = (req(Mode::Open, false, ""), req(Mode::Open, true, ""));
        // chosen in the list: the box holds the names, the answer is the selection
        let sel = [(a.clone(), false), (b.clone(), false)];
        assert_eq!(what(&many, &sel, &names_text(&[a.clone(), b.clone()]), dir, no), Send::Files(vec![a.clone(), b.clone()]));
        assert_eq!(what(&one, &sel, &names_text(&[a.clone(), b.clone()]), dir, no), Send::Files(vec![a.clone()]), "a program that takes one gets one");
        // a find of a search has a folder of its own
        let deep = PathBuf::from(r"C:\here\deep\c.png");
        assert_eq!(what(&one, &[(deep.clone(), false)], "c.png", None, no), Send::Files(vec![deep]));
        // chosen in "Lo último": whole paths of other folders, whatever folder is on screen
        let (x, y) = (found(r"D:\other\x y.png"), found(r"E:\z.png"));
        assert_eq!(what(&one, &[], &whole_paths(std::slice::from_ref(&x)), dir, no), Send::Files(vec![x.path()]));
        assert_eq!(what(&many, &[], &whole_paths(&[x.clone(), y.clone()]), None, no), Send::Files(vec![x.path(), y.path()]));
        // nothing chosen, or only a folder: nothing is sent
        assert_eq!(what(&one, &[], "", dir, no), Send::Nothing);
        assert_eq!(what(&one, &[(PathBuf::from(r"C:\here\sub"), true)], "", dir, no), Send::Nothing);
        // after the kind changed: what no longer fits went, and the foot with it
        let left = crate::nx_mini::latest::fitting(&[x.clone(), found(r"C:\q\d.pdf")], "*.pdf");
        assert_eq!(what(&many, &[], &whole_paths(&left), dir, no), Send::Files(vec![PathBuf::from(r"C:\q\d.pdf")]));
        assert_eq!(what(&one, &[], "", dir, no), Send::Nothing);
    }

    #[test]
    fn a_folder_and_a_save_show_what_is_sent_too() {
        let dir = Path::new(r"C:\here");
        let sub = PathBuf::from(r"C:\here\sub");
        let f = req(Mode::Folder, false, "");
        assert_eq!(what(&f, &[], "", Some(dir), |_| true), Send::Folder(dir.into()));
        assert_eq!(what(&f, &[(sub.clone(), true)], "sub", Some(dir), |_| true), Send::Folder(sub.clone()));
        assert_eq!(what(&f, &[], "sub", Some(dir), |_| true), Send::Folder(sub));
        assert_eq!(what(&f, &[], "gone", Some(dir), |_| false), Send::Folder(dir.into()));
        assert_eq!(what(&f, &[], "", None, |_| true), Send::Nothing);
        let s = req(Mode::Save, false, "");
        assert_eq!(what(&s, &[], "a.png", Some(dir), |_| true), Send::Files(vec![dir.join("a.png")]));
        assert_eq!(what(&s, &[], " ", Some(dir), |_| true), Send::Nothing);
        assert_eq!(what(&s, &[], "a.png", None, |_| true), Send::Nothing);
        // a program that takes a folder from its Open window: the folder on screen, until a file is chosen
        let both = Request { folder_label: "Select Folder".into(), ..req(Mode::Open, false, "") };
        assert_eq!(what(&both, &[], "", Some(dir), |_| true), Send::Folder(dir.into()));
        assert_eq!(what(&both, &[(dir.join("a.png"), false)], "a.png", Some(dir), |_| true), Send::Files(vec![dir.join("a.png")]));
    }

    #[test]
    fn how_long_ago() {
        in_spanish();
        let min = 60_000;
        assert_eq!(ago(10, 20).as_deref(), Some("ahora mismo"));
        assert_eq!(ago(0, 2 * min).as_deref(), Some("hace 2 min"));
        assert_eq!(ago(0, 61 * min).as_deref(), Some("hace 1 h"));
        assert_eq!(ago(0, 50 * 60 * min).as_deref(), Some("hace 2 d"));
        assert_eq!(ago(0, 8 * 1440 * min), None);
    }
}
