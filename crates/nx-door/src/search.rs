//! `find`: names, from the Explorer's index only (a disk is never walked for a question of the door).

use std::path::{Path, PathBuf};
use std::time::Instant;

use rf_win::indexer::{self, State};
use serde_json::json;

use crate::item::{Item, folder, one};
use crate::{Answer, Code, Sources, fail};

/// What a name that has all the words, but not as they were written, is behind one that has them so.
const APART: i32 = 100;
/// The most names under one folder that are ranked here.
const UNDER: usize = 100_000;

pub fn find(sources: &dyn Sources, words: &str, under: Option<&str>, count: usize, until: Instant) -> Answer {
    let words = words.trim();
    let Some(longest) = words.split_whitespace().max_by_key(|w| w.len()) else {
        return Err(fail(Code::BadRequest, "words must say what to look for"));
    };
    let under = under.map(folder).transpose()?;
    if !sources.index_on() {
        return Ok(json!({"items": [], "index": "off"}));
    }
    let roots = indexer::status();
    let within = |root: &Path| under.as_ref().is_none_or(|u| u.to_string_lossy().to_lowercase().starts_with(&root.to_string_lossy().to_lowercase()));
    let covered: Vec<_> = roots.iter().filter(|(root, ..)| within(root)).collect();
    // (switched on and not started yet, as in the seconds after a start: on its way)
    let building = roots.is_empty() || covered.iter().any(|(_, state, ..)| *state == State::Building);

    // `*` and `?` are the index's own patterns: every name they find is as good. Else each word must be in the name, in any order.
    let pattern = words.contains(['*', '?']);
    let (whole, each): (_, Vec<_>) = (sources.scorer(words), words.split_whitespace().map(|w| sources.scorer(w)).collect());
    let rank = |name: &str| match whole(name) {
        _ if pattern => Some(500),
        Some(score) => Some(score),
        None if each.len() < 2 => None,
        None => each.iter().map(|word| word(name)).min().flatten().map(|worst| worst - APART),
    };
    let asked = if pattern { words } else { longest };
    let mut hits: Vec<(i32, PathBuf)> = Vec::new();
    let (mut answered, mut more) = (false, false);
    // a shallower path is likelier what is meant, as in the Explorer's own search
    let placed = |score: i32, path: PathBuf| (score - path.components().count() as i32 * 4, path);
    let mut ready = covered.iter().filter(|(_, state, ..)| *state == State::Ready);
    if let Some(dir) = under.as_ref().filter(|dir| dir.parent().is_some()) {
        // (the index's own ranking keeps the best names of the whole disk and only then looks at the folder: here it is the other way
        // round. It picks the root that holds the folder by itself, so it is asked once)
        if let Some(found) = ready.next().and_then(|_| indexer::search(asked, dir, false, UNDER)) {
            answered = true;
            more = found.len() >= UNDER;
            hits.extend(found.into_iter().filter_map(|path| Some(placed(rank(&path.file_name()?.to_string_lossy())?, path))));
        }
    } else {
        for (root, ..) in ready {
            if let Some(found) = indexer::search_ranked_entries(asked, root, false, false, count, &rank) {
                answered = true;
                hits.extend(found.into_iter().map(|(score, path, _)| placed(score, path)));
            }
        }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    hits.dedup_by(|a, b| a.1 == b.1);
    let mut items = Vec::new();
    for (_, path) in hits.into_iter().take(count) {
        if Instant::now() >= until {
            more = true;
            break;
        }
        // (one that is gone since the index saw it is left out)
        if let Ok((row, volume)) = one(&path) {
            items.push(Item::new(&path, &row, volume));
        }
    }
    let index = if building { "building" } else if answered { "ready" } else { "off" };
    let mut out = json!({"items": items, "index": index});
    if more {
        out["more"] = json!(true);
    }
    Ok(out)
}
