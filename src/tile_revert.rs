//! One tile put back as it was last saved: its objects, roads, ground, painting and water read
//! again from the map's files, the rest of the map left as it is, as one step that can be
//! undone. Before the map is first saved its files are the ones it was copied from.

use std::collections::BTreeSet;

use crate::doc::sync::{self, Changes};
use crate::doc::{Document, Sel, TileKey};
use crate::editor::Editor;
use crate::history::History;
use crate::i18n::tr;

/// The tile has changes and a saved file to go back to.
pub fn can_revert(doc: &Document, k: TileKey) -> bool {
    let changed = doc.tiles.get(&k).map(|t| t.dirty).unwrap_or(false);
    changed && sync::read_dir(doc).map(|d| d.join(crate::doc::save::file_of(doc, k)).is_file()).unwrap_or(false)
}

/// Tile `k` read again from the saved files (one undo step). Whether it was.
pub fn revert(doc: &mut Document, hist: &mut History, k: TileKey) -> bool {
    let Some(dir) = sync::read_dir(doc).filter(|_| can_revert(doc, k)) else { return false };
    hist.begin(tr("Tile back as saved", "Тайл как был сохранён"));
    hist.touch_tile(doc, k);
    let done = sync::reload(doc, &dir, &Changes { tiles: BTreeSet::from([k]), ..Default::default() }, true);
    if done.tiles.contains(&k) && doc.tiles.contains_key(&k) {
        hist.commit();
        true
    } else {
        hist.cancel();
        false
    }
}

impl Editor {
    /// Tile `k` back as it was last saved; what was selected on it is let go.
    pub fn revert_tile(&mut self, k: TileKey) {
        let Some(doc) = self.doc.as_mut() else { return };
        if !revert(doc, &mut self.history, k) {
            self.error(tr("The tile has no saved file to go back to", "У тайла нет сохранённого файла, к которому можно вернуться"));
            return;
        }
        let on_it = |s: &Sel| match *s {
            Sel::Object(t, _) | Sel::Attached(t, _) | Sel::Spline(t, _) => t == k,
        };
        if self.selection().iter().any(on_it) {
            self.select(None);
        }
        self.toast(format!("{} {}, {}", tr("Tile back as saved:", "Тайл как был сохранён:"), k.0, k.1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::tests::{sample_map, scratch};

    #[test]
    fn a_tile_goes_back_as_saved_and_comes_again_with_undo() {
        let _map = crate::doc::one_map();
        let roots = scratch("tile-revert");
        let mut doc = sample_map(&roots);
        crate::doc::save(&mut doc).unwrap();
        let k = *doc.tiles.keys().next().unwrap();
        let other = *doc.tiles.keys().nth(1).unwrap();
        assert!(!can_revert(&doc, k), "nothing changed yet");
        let id = |t: TileKey| 950 + t.0 as i64 * 10 + t.1 as i64;
        for t in [k, other] {
            let td = doc.tiles.get_mut(&t).unwrap();
            td.tile.objects.push(omsi_map::MapObject { file: "Sceneryobjects\\mine.sco".into(), id: id(t), pos: [1.0, 1.0, 0.0], ..Default::default() });
            td.terrain.heights[0] += 5.0;
            td.touch_content();
            td.touch_terrain();
        }
        let raised = doc.tiles[&k].terrain.heights[0];
        let mut hist = History::default();
        assert!(can_revert(&doc, k));
        assert!(revert(&mut doc, &mut hist, k));
        assert!(doc.object(k, id(k)).is_none() && !doc.tiles[&k].dirty);
        assert_eq!(doc.tiles[&k].terrain.heights[0], raised - 5.0);
        // the other tile keeps its change
        assert!(doc.object(other, id(other)).is_some());
        hist.undo(&mut doc);
        assert!(doc.object(k, id(k)).is_some());
        assert_eq!(doc.tiles[&k].terrain.heights[0], raised);
        let _ = std::fs::remove_dir_all(&roots.content);
    }
}
