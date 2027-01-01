//! nx: Halo's "Más": the Explorer's own right-click menu handed to Nitro as data. The menu is built and filled by the very
//! code that shows it (ctx_menu.rs), into a `MenuView` that never gets a window (`fluent_menu::show_ex` stops there), and
//! each change of it goes out as a whole new revision. The wire is product/halo/CONTRACT.md in Nitro.
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, OnceLock, mpsc};

use gpui::{App, Entity, Hsla, Pixels, Point, RenderImage, Rgba, Subscription, point, px};
use serde_json::{Value, json};

use crate::fluent_menu::{Item, MenuIcon, MenuView, Run, Sub, expand_sides};
use crate::t;

/// One message, and what a menu may hold: the app's door refuses more.
const MESSAGE: usize = 64 * 1024;
const PER_MESSAGE: usize = 128;
const MESSAGES: usize = 32;
const ROWS: usize = 1500;
const DEPTH: usize = 6;
const ICON: usize = 8192;

/// A place no menu opens at says that this one is only for the list, and for which opening: it travels with the menu
/// through the wait for the shell's items, so a menu asked for by an older opening can never answer a newer one.
const NOWHERE: f32 = -1.0e7;
pub(crate) fn nowhere(opening: u32) -> Point<Pixels> { point(px(NOWHERE), px(opening as f32)) }
pub(crate) fn hidden(pos: Point<Pixels>) -> Option<u32> { (pos.x == px(NOWHERE)).then(|| f32::from(pos.y) as u32) }

#[derive(Default)]
pub(crate) struct Rows {
    /// A row keeps its id through the revisions: (the row it is in, its name, which of that name) -> id.
    ids: HashMap<(u32, String, usize), u32>,
    /// What each row of the last revision runs. A row that is off, or gone, has nothing here.
    runs: HashMap<u32, Run>,
    rev: u32,
}

pub(crate) struct Listed {
    view: Entity<MenuView>,
    rows: Rows,
    pub(crate) watch: Option<Subscription>,
}

impl Listed {
    pub(crate) fn new(view: Entity<MenuView>) -> Self { Listed { view, rows: Rows::default(), watch: None } }
    pub(crate) fn run_of(&self, row: u32) -> Option<Run> { self.rows.runs.get(&row).cloned() }
    /// The menu as it stands now, as the messages of one revision.
    pub(crate) fn messages(&mut self, context: &str, cx: &App) -> Vec<Vec<u8>> {
        let view = self.view.read(cx);
        let rows = self.rows.read(view.root.clone(), &|item| view.sub_items(item), &|icon| picture(icon, cx));
        self.rows.rev += 1;
        pack(context, self.rows.rev, rows)
    }
}

fn clean(text: &str, most: usize) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(most).collect::<String>().trim().to_string()
}

/// The part of the menu a row is, for the places that open the list there.
fn part(item: &Item) -> Option<&'static str> {
    match item {
        Item::Sub { items: Sub::Pending { key, .. }, .. } => ["openwith", "sendto", "new"].into_iter().find(|part| part == key),
        Item::Sub { label, .. } | Item::Action { label, .. } => [("layout", t!("Sayfa düzeni")), ("sort", t!("Sırala")), ("group", t!("Gruplandır")), ("open", t!("Yeni sekmede aç")), ("convert", t!("Dönüştür"))]
            .into_iter().find(|(_, name)| *name == label.as_ref()).map(|(part, _)| part),
        _ => None,
    }
}

impl Rows {
    /// Level by level, so that a huge submenu never costs a row of the list itself.
    fn read(&mut self, root: Rc<Vec<Item>>, sub: &dyn Fn(&Item) -> Option<Rc<Vec<Item>>>, icon: &dyn Fn(&MenuIcon) -> Option<String>) -> Vec<Value> {
        self.runs.clear();
        let mut out = Vec::new();
        let mut levels = VecDeque::from([(0u32, 0usize, root)]);
        while let Some((parent, depth, items)) = levels.pop_front() {
            let mut names: HashMap<String, usize> = HashMap::new();
            for item in expand_sides((*items).clone()) {
                if out.len() >= ROWS { return out; }
                let (label, picture, hint, enabled, checked) = match &item {
                    Item::Separator => { out.push(json!({"in": parent, "line": true})); continue; }
                    Item::Action { label, icon, hint, enabled, checked, .. } => (label, icon, hint, *enabled, *checked),
                    Item::Sub { label, icon, hint, .. } => (label, icon, hint, depth + 1 < DEPTH, false),
                    // (`expand_sides` made two rows of it)
                    Item::Pair { .. } => continue,
                };
                let name = clean(label, 200);
                if name.is_empty() { continue; }
                let nth = names.entry(name.clone()).and_modify(|n| *n += 1).or_insert(0);
                let fresh = self.ids.len() as u32 + 1;
                let id = *self.ids.entry((parent, name.clone(), *nth)).or_insert(fresh);
                let mut row = json!({"id": id, "in": parent, "name": name});
                if let Some(icon) = icon(picture).filter(|icon| icon.len() <= ICON) { row["icon"] = icon.into(); }
                if let Some(hint) = hint { row["hint"] = clean(hint, 40).into(); }
                if checked { row["checked"] = true.into(); }
                if !enabled { row["off"] = true.into(); }
                if parent == 0 && let Some(part) = part(&item) { row["at"] = part.into(); }
                match &item {
                    Item::Action { run, .. } if enabled => { self.runs.insert(id, run.clone()); }
                    Item::Sub { .. } if enabled => {
                        row["more"] = true.into();
                        if let Some(inside) = sub(&item) { levels.push_back((id, depth + 1, inside)); }
                    }
                    _ => {}
                }
                out.push(row);
            }
        }
        out
    }
}

/// One revision in messages within the door's bounds. Pictures go first when it would need too many.
fn pack(context: &str, rev: u32, mut rows: Vec<Value>) -> Vec<Vec<u8>> {
    let mut groups = group(&rows);
    if groups.len() > MESSAGES {
        for row in &mut rows { if let Some(row) = row.as_object_mut() { row.remove("icon"); } }
        groups = group(&rows);
        groups.truncate(MESSAGES);
    }
    let parts = groups.len();
    groups.into_iter().enumerate()
        .map(|(part, rows)| json!({"v": 1, "type": "halo:rows", "context": context, "rev": rev, "part": part, "parts": parts, "rows": rows}).to_string().into_bytes())
        .collect()
}

fn group(rows: &[Value]) -> Vec<&[Value]> {
    let (mut out, mut from, mut size) = (Vec::new(), 0, 0);
    for (at, row) in rows.iter().enumerate() {
        let bytes = row.to_string().len() + 1;
        // (512: the envelope round the rows)
        if at > from && (size + bytes > MESSAGE - 512 || at - from == PER_MESSAGE) {
            out.push(&rows[from..at]);
            (from, size) = (at, 0);
        }
        size += bytes;
    }
    out.push(&rows[from..]);
    out
}

fn data(kind: &str, bytes: &[u8]) -> String { format!("data:image/{kind};base64,{}", crate::hyperdownload::base64(bytes)) }

fn hex(colour: Hsla) -> String {
    let c: Rgba = colour.into();
    let part = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}", part(c.r), part(c.g), part(c.b))
}

/// A row's picture as a small data image: the menu's line icons as SVG in the list's white, the programs' own as PNG.
fn picture(icon: &MenuIcon, cx: &App) -> Option<String> {
    let line = |name: &rf_ui::IconName, colour: &str| {
        let svg = cx.asset_source().load(name.path()).ok()??;
        Some(data("svg+xml", std::str::from_utf8(&svg).ok()?.replace("currentColor", colour).as_bytes()))
    };
    match icon {
        MenuIcon::None => None,
        MenuIcon::Lucide(name) => line(name, "#ffffff"),
        MenuIcon::Tinted(name, colour) => line(name, &hex(*colour)),
        MenuIcon::Image(image) => drawn(image),
        MenuIcon::Mask(mask) => {
            let white: Vec<u8> = mask.bgra.chunks_exact(4).flat_map(|px| [255, 255, 255, px[3]]).collect();
            png(mask.width, mask.height, white)
        }
        MenuIcon::Dot(colour) => {
            Some(data("svg+xml", format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="6" fill="{}"/></svg>"#, hex(*colour)).as_bytes()))
        }
    }
}

fn drawn(image: &Arc<RenderImage>) -> Option<String> {
    let size = image.size(0);
    // (GPUI keeps a picture as BGRA)
    let rgba = image.as_bytes(0)?.chunks_exact(4).flat_map(|px| [px[2], px[1], px[0], px[3]]).collect();
    png(u32::from(size.width), u32::from(size.height), rgba)
}

fn png(width: u32, height: u32, rgba: Vec<u8>) -> Option<String> {
    let mut image = image::RgbaImage::from_raw(width, height, rgba)?;
    if width.max(height) > 32 { image = image::imageops::thumbnail(&image, 32.min(width), 32.min(height)); }
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).ok()?;
    Some(data("png", &bytes.into_inner()))
}

/// One thread sends, in order, so a busy app never holds the Explorer's own thread. After an answer other than 1 the rest
/// of that opening is dropped: its menu is over.
pub(crate) fn post(context: &str, messages: Vec<Vec<u8>>, reply: isize) {
    static OUT: OnceLock<mpsc::Sender<(String, Vec<Vec<u8>>, isize)>> = OnceLock::new();
    let out = OUT.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(String, Vec<Vec<u8>>, isize)>();
        std::thread::spawn(move || {
            let mut over = String::new();
            while let Ok((context, messages, reply)) = rx.recv() {
                for mut bytes in messages {
                    if over == context { break; }
                    if crate::nx_halo::to_door(&mut bytes, reply, 2000) != Some(1) { over = context.clone(); }
                }
            }
        });
        tx
    });
    let _ = out.send((context.to_string(), messages, reply));
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_ui::IconName as L;

    fn row(name: &str) -> Item { Item::action(name.to_string(), MenuIcon::None, |_, _| {}) }
    fn read(rows: &mut Rows, items: Vec<Item>, late: Option<Vec<Item>>) -> Vec<Value> {
        let late = late.map(Rc::new);
        rows.read(Rc::new(items), &|item| match item {
            Item::Sub { items: Sub::Items(inside), .. } => Some(inside.clone()),
            Item::Sub { .. } => late.clone(),
            _ => None,
        }, &|_| None)
    }
    fn named<'a>(rows: &'a [Value], name: &str) -> &'a Value { rows.iter().find(|row| row["name"] == name).unwrap() }

    #[test]
    fn a_menu_becomes_rows_with_what_is_inside_them() {
        let mut rows = Rows::default();
        let out = read(&mut rows, vec![
            row("Cut").hint("Ctrl+X"), Item::Separator, row("Paste").enabled(false), row("Hidden items").checked(true),
            row("Terminal").side(L::ShieldCheck, "As administrator", true, |_, _| {}),
            Item::sub("Compress", MenuIcon::None, vec![Item::sub("Deeper", MenuIcon::None, vec![row("ZIP")])]),
        ], None);
        assert_eq!(out[0], json!({"id": 1, "in": 0, "name": "Cut", "hint": "Ctrl+X"}));
        assert_eq!(out[1], json!({"in": 0, "line": true}));
        assert_eq!((&named(&out, "Paste")["off"], &named(&out, "Hidden items")["checked"]), (&json!(true), &json!(true)));
        assert_eq!(named(&out, "As administrator")["in"], 0, "a row's side button is a row of its own");
        let (compress, deeper) = (named(&out, "Compress"), named(&out, "Deeper"));
        assert_eq!((&compress["more"], &deeper["in"], &named(&out, "ZIP")["in"]), (&json!(true), &compress["id"], &deeper["id"]));
        let id = |name: &str| named(&out, name)["id"].as_u64().unwrap() as u32;
        assert!(["Cut", "ZIP", "As administrator"].iter().all(|name| rows.runs.contains_key(&id(name))));
        assert!(["Paste", "Compress"].iter().all(|name| !rows.runs.contains_key(&id(name))), "off or a submenu: nothing to run");
    }

    #[test]
    fn late_rows_join_and_ids_stay() {
        let mut rows = Rows::default();
        let menu = || vec![row("Open"), row("Open"), Item::Sub { hint: None, mnemonic: None, label: "Open with".into(), icon: MenuIcon::None, items: Sub::Pending { key: "openwith", fallback: None }, click: None }];
        let first = read(&mut rows, menu(), Some(vec![row("Loading…").enabled(false)]));
        assert_ne!(first[0]["id"], first[1]["id"], "two rows of one name are two rows");
        assert_eq!(first[2]["at"], "openwith");
        let mut longer = menu();
        longer.insert(0, row("New here"));
        let second = read(&mut rows, longer, Some(vec![row("Paint")]));
        assert_eq!((&second[1]["id"], &second[2]["id"], &second[3]["id"]), (&first[0]["id"], &first[1]["id"], &first[2]["id"]));
        assert_eq!(named(&second, "Paint")["in"], first[2]["id"]);
        // A row that went away runs nothing any more.
        let gone = named(&second, "Paint")["id"].as_u64().unwrap() as u32;
        assert!(rows.runs.contains_key(&gone));
        read(&mut rows, menu(), None);
        assert!(!rows.runs.contains_key(&gone));
    }

    #[test]
    fn a_huge_menu_stays_in_bounds_and_keeps_its_own_rows() {
        let many = (0..3000).map(|n| row(&format!("{n} {}", "\u{7}\"界".repeat(200)))).collect();
        let mut rows = Rows::default();
        let mut out = read(&mut rows, vec![Item::sub("Move to", MenuIcon::None, many), row("Last")], None);
        assert_eq!(out.len(), ROWS);
        assert_eq!(out[1]["name"], "Last", "the list's own rows come before what is inside them");
        assert!(out.iter().all(|row| row["name"].as_str().unwrap().chars().count() <= 200 && !row["name"].as_str().unwrap().contains('\u{7}')));
        for row in &mut out { row["icon"] = "x".repeat(ICON).into(); }
        let messages = pack("id", 4, out);
        assert!(messages.len() <= MESSAGES && messages.iter().all(|bytes| bytes.len() <= MESSAGE));
        let parts: Vec<Value> = messages.iter().map(|bytes| serde_json::from_slice(bytes).unwrap()).collect();
        assert!(parts.iter().enumerate().all(|(at, part)| part["part"] == at && part["parts"] == parts.len() && part["rev"] == 4 && part["rows"].as_array().unwrap().len() <= PER_MESSAGE));
        assert_eq!(parts.iter().map(|part| part["rows"].as_array().unwrap().len()).sum::<usize>(), ROWS, "its pictures go, no row does");
        assert_eq!(pack("id", 1, Vec::new()).len(), 1, "an empty menu still says so");
    }

    #[test]
    fn a_hidden_menu_knows_its_opening() {
        assert_eq!(hidden(nowhere(0)), Some(0));
        assert_eq!(hidden(nowhere(1_048_575)), Some(1_048_575));
        assert_eq!(hidden(point(px(-4000.), px(12.))), None);
    }

    #[test]
    fn pictures_are_small_data_images() {
        let small = png(2, 1, vec![255; 8]).unwrap();
        assert!(small.starts_with("data:image/png;base64,iVBOR"));
        assert!(png(256, 256, vec![90; 256 * 256 * 4]).unwrap().len() < ICON);
        assert!(png(3, 3, vec![0; 4]).is_none());
    }
}
