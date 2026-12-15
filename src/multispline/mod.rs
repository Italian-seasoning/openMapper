//! Several splines side by side at once (a pavement, the road, a tram track, the road again, a
//! pavement): a set's layout says which spline types lie in it, from left to right across the
//! way it is drawn, and how far apart. The set is drawn along one line and every row is laid as
//! a parallel curve of it: OMSI's splines are straights and arcs of one radius, and the
//! parallel of an arc is an arc round the same centre, its radius the offset more or less
//! (`geom`). Layouts are kept by name in the content folder. The splines already on the map
//! are made parallel to one of them by `align`.

pub mod align;
pub mod geom;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::i18n::tr;

/// One spline type of a set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    /// The spline type (its path in the content, as a tile names it).
    pub file: String,
    /// Half the width it draws (m), noted when the type was chosen: the gaps between edges
    /// are counted from it.
    #[serde(default)]
    pub half: f64,
    /// How far it lies from the row before it (m), between their edges or their centre lines
    /// as the layout says. The first row's is not used.
    #[serde(default)]
    pub gap: f64,
    /// Laid mirrored (a pavement's kerb turned to face the road on the other side).
    #[serde(default)]
    pub mirror: bool,
    /// Runs against the way the set is drawn (the other carriageway, the other track).
    #[serde(default)]
    pub reverse: bool,
}

/// What a row's gap measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Between {
    /// The free space between a row's edge and the next one's.
    #[default]
    Edges,
    /// The distance between their centre lines.
    Centres,
}

/// Which line of the set is the one drawn with the mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Guide {
    /// The middle of the whole set, from its left edge to its right edge.
    #[default]
    Middle,
    /// The centre line of a row.
    Row(usize),
}

/// A set of splines laid side by side.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub rows: Vec<Row>,
    #[serde(default)]
    pub between: Between,
    #[serde(default)]
    pub guide: Guide,
}

impl Layout {
    /// Each row's centre line from the first's, left to right (m).
    fn centres(&self) -> Vec<f64> {
        let mut out: Vec<f64> = Vec::with_capacity(self.rows.len());
        for (i, r) in self.rows.iter().enumerate() {
            let x = match i {
                0 => 0.0,
                _ => {
                    let p = &self.rows[i - 1];
                    out[i - 1]
                        + match self.between {
                            Between::Edges => p.half + r.gap + r.half,
                            Between::Centres => r.gap,
                        }
                }
            };
            out.push(x);
        }
        out
    }

    /// Each row's centre line, metres to the right of the line drawn (negative: left).
    pub fn offsets(&self) -> Vec<f64> {
        let c = self.centres();
        let (Some(first), Some(last)) = (self.rows.first(), self.rows.last()) else { return c };
        let guide = match self.guide {
            Guide::Row(i) if i < c.len() => c[i],
            _ => (-first.half + c[c.len() - 1] + last.half) * 0.5,
        };
        c.iter().map(|x| x - guide).collect()
    }

    /// From the left edge of the first row to the right edge of the last (m).
    pub fn width(&self) -> f64 {
        let c = self.centres();
        match (self.rows.first(), self.rows.last()) {
            (Some(f), Some(l)) => c[c.len() - 1] + l.half + f.half,
            _ => 0.0,
        }
    }

    /// Every gap the same.
    pub fn set_all_gaps(&mut self, gap: f64) {
        for r in self.rows.iter_mut().skip(1) {
            r.gap = gap;
        }
    }

    /// The gaps made equal so the set is `total` wide: from outer edge to outer edge when the
    /// gaps are between edges, from the first centre line to the last when between centres.
    pub fn spread(&mut self, total: f64) -> Result<(), &'static str> {
        let n = self.rows.len();
        if n < 2 {
            return Err(tr("A set needs two rows or more", "В наборе нужно два ряда или больше"));
        }
        let taken = match self.between {
            Between::Edges => self.rows.iter().map(|r| r.half * 2.0).sum::<f64>(),
            Between::Centres => 0.0,
        };
        let gap = (total - taken) / (n - 1) as f64;
        if gap < 0.0 {
            return Err(tr("The rows alone are wider than that", "Одни только ряды уже шире этого"));
        }
        self.set_all_gaps(gap);
        Ok(())
    }

    /// The guide after the rows changed: a row that is no longer there is the middle again.
    pub fn fix_guide(&mut self) {
        if let Guide::Row(i) = self.guide {
            if i >= self.rows.len() {
                self.guide = Guide::Middle;
            }
        }
    }
}

/// The layouts kept by name (`openMapper\spline_sets.json` of the content folder).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Saved {
    #[serde(default)]
    pub layouts: Vec<Layout>,
}

impl Saved {
    fn path(content: &Path) -> PathBuf {
        content.join("openMapper").join("spline_sets.json")
    }

    pub fn load(content: &Path) -> Saved {
        std::fs::read_to_string(Self::path(content)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, content: &Path) -> std::io::Result<()> {
        let p = Self::path(content);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        crate::doc::safe::write_atomic(&p, serde_json::to_string_pretty(self).map_err(std::io::Error::other)?.as_bytes())
    }

    /// Keep `layout` under its name, in place of one of that name (case aside).
    pub fn put(&mut self, layout: Layout) {
        match self.layouts.iter_mut().find(|l| l.name.eq_ignore_ascii_case(&layout.name)) {
            Some(l) => *l = layout,
            None => self.layouts.push(layout),
        }
        self.layouts.sort_by_key(|l| l.name.to_lowercase());
    }

    pub fn remove(&mut self, name: &str) {
        self.layouts.retain(|l| !l.name.eq_ignore_ascii_case(name));
    }
}
