//! The scatter brush's settings: what the plant brush sows (a palette of any objects, each
//! picked as often as its weight says), how each item stands (turned, scaled, tilted, on the
//! slope), where it may not go (`ground`), and the presets that keep a brush under a name.
//! The sowing itself is `crate::plants`.

pub mod ground;
pub mod line;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::i18n::tr;
use crate::plants::Rng;

/// What the brush on Clear takes away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EraseScope {
    /// Only the palette's objects.
    Palette,
    /// Trees (anything with a tree card) and the palette's objects.
    #[default]
    Plants,
    /// Every object, but those the map needs whole: start points, objects others hang on,
    /// and objects with traffic paths (stops, car parks).
    Everything,
}

/// How the brush sows and clears, kept between runs and in its presets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// How often each of the palette is picked against the others (its file, lowercased; 1
    /// when not set).
    pub weights: BTreeMap<String, f32>,
    /// 0..1: the outer share of the circle where it sows sparser and clears slower.
    pub falloff: f32,
    /// 0.05..1: how fast it fills (or clears) while held; 1 clears at once.
    pub flow: f32,
    /// Each item turned at random this far (degrees) either way of the heading; 180: any way.
    pub turn: f64,
    /// Each item scaled at random between these (copies of its type, in steps of 0.1).
    pub scale_min: f64,
    pub scale_max: f64,
    /// Each item leant at random up to this far (degrees).
    pub tilt: f64,
    /// Tilted with the ground's slope (else upright).
    pub follow_slope: bool,
    /// Not on roads (nor this much more round them, m).
    pub avoid_roads: bool,
    pub road_gap: f64,
    /// Not in water.
    pub avoid_water: bool,
    /// Not on other objects (nor this much round their ground plan, m).
    pub avoid_objects: bool,
    pub object_gap: f64,
    /// Only on these ground textures (their files); none: on any.
    pub grounds: Vec<String>,
    /// Not where the ground is steeper than this (degrees; 90: anywhere).
    pub max_slope: f64,
    /// Only between these heights (m).
    pub height_limit: bool,
    pub height_lo: f64,
    pub height_hi: f64,
    /// What Clear takes away.
    pub erase: EraseScope,
    /// Along a line: rows this far either side of it (0: on it), on both sides or the right
    /// one only, each item shifted sideways at random up to `line_jitter`, turned along it.
    pub line_offset: f64,
    pub line_both: bool,
    pub line_jitter: f64,
    pub line_face: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            weights: BTreeMap::new(),
            falloff: 0.3,
            flow: 0.5,
            turn: 180.0,
            scale_min: 1.0,
            scale_max: 1.0,
            tilt: 0.0,
            follow_slope: false,
            // (a tree on a road or in a lake is never wanted: these start on)
            avoid_roads: true,
            road_gap: 1.0,
            avoid_water: true,
            avoid_objects: false,
            object_gap: 1.0,
            grounds: Vec::new(),
            max_slope: 90.0,
            height_limit: false,
            height_lo: 0.0,
            height_hi: 100.0,
            erase: EraseScope::Plants,
            line_offset: 0.0,
            line_both: true,
            line_jitter: 0.0,
            line_face: true,
        }
    }
}

impl Options {
    /// The weight of one of the palette.
    pub fn weight(&self, file: &str) -> f32 {
        self.weights.get(&file.to_lowercase()).copied().unwrap_or(1.0)
    }

    pub fn set_weight(&mut self, file: &str, w: f32) {
        let key = file.to_lowercase();
        if (w - 1.0).abs() < 1e-4 {
            self.weights.remove(&key);
        } else {
            self.weights.insert(key, w.clamp(0.0, 100.0));
        }
    }

    /// One of `mix`, each as often as its weight says (all at weight 0: evenly).
    pub fn pick<'a>(&self, mix: &'a [String], rng: &mut Rng) -> Option<&'a String> {
        if mix.is_empty() {
            return None;
        }
        let total: f32 = mix.iter().map(|m| self.weight(m).max(0.0)).sum();
        if total <= 0.0 {
            return mix.get((rng.next() * mix.len() as f64) as usize % mix.len());
        }
        let mut x = rng.next() as f32 * total;
        for m in mix {
            x -= self.weight(m).max(0.0);
            if x < 0.0 {
                return Some(m);
            }
        }
        mix.iter().rev().find(|m| self.weight(m) > 0.0)
    }

    /// How much of a spot `d` from the middle of a circle of radius `r` counts: 1 within its
    /// core, easing to 0 at its rim over the falloff.
    pub fn strength_at(&self, d: f64, r: f64) -> f64 {
        let f = (self.falloff as f64).clamp(0.0, 1.0);
        if f <= 1e-6 || r <= 0.0 {
            return 1.0;
        }
        let core = r * (1.0 - f);
        if d <= core {
            return 1.0;
        }
        let x = (1.0 - (d - core) / (r - core)).clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    }

    /// A random size for the next item: between the two, in steps of 0.1 (each size is a
    /// copy of the type's file: steps keep them few).
    pub fn random_scale(&self, rng: &mut Rng) -> f64 {
        let (lo, hi) = (self.scale_min.min(self.scale_max), self.scale_min.max(self.scale_max));
        let s = lo + (hi - lo) * rng.next();
        ((s * 10.0).round() / 10.0).clamp(0.1, 10.0)
    }

    /// A random heading about `base` (degrees).
    pub fn random_heading(&self, base: f64, rng: &mut Rng) -> f64 {
        let h = if self.turn >= 179.999 { rng.next() * 360.0 } else { base + (rng.next() * 2.0 - 1.0) * self.turn.max(0.0) };
        h.rem_euclid(360.0)
    }

    /// The heading, pitch and bank of an item at `at`: turned, on the slope if it follows
    /// it, leant at random.
    pub fn rotation(&self, heading: f64, ground: &dyn Fn(glam::DVec2) -> f64, at: glam::DVec2, rng: &mut Rng) -> [f64; 3] {
        let mut rot = if self.follow_slope { crate::editor::lean_rotation(heading, ground, at) } else { [heading, 0.0, 0.0] };
        if self.tilt > 0.0 {
            rot[1] += (rng.next() * 2.0 - 1.0) * self.tilt;
            rot[2] += (rng.next() * 2.0 - 1.0) * self.tilt;
        }
        rot
    }
}

/// The file an item was made from: a scaled copy counts as its type (`name_scaled_…`), so the
/// brush knows its own items at any size.
pub fn kind_of(file: &str) -> String {
    crate::scaled::base_of(file).0.to_lowercase()
}

/// Is `file` (or the type it is a scaled copy of) one of `mix`.
pub fn in_mix(file: &str, mix: &[String]) -> bool {
    let k = kind_of(file);
    mix.iter().any(|m| m.eq_ignore_ascii_case(file) || m.to_lowercase() == k)
}

/// A brush kept under a name: its palette and all its settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    #[serde(default)]
    pub mix: Vec<String>,
    #[serde(default = "default_spacing")]
    pub spacing: f64,
    #[serde(default = "default_radius")]
    pub radius: f32,
    #[serde(default)]
    pub opts: Options,
}

fn default_spacing() -> f64 {
    6.0
}

fn default_radius() -> f32 {
    25.0
}

/// Put `p` in the list: in place of one of the same name (any case), else at the end in
/// name order.
pub fn keep_preset(list: &mut Vec<Preset>, p: Preset) {
    match list.iter_mut().find(|q| q.name.trim().eq_ignore_ascii_case(p.name.trim())) {
        Some(q) => *q = p,
        None => {
            list.push(p);
            list.sort_by_key(|q| q.name.to_lowercase());
        }
    }
}

/// The presets a first run starts with: an avenue, scrub on slopes and a wood, to change or
/// throw away (palettes empty: the trees are the map maker's own choice).
pub fn starter_presets() -> Vec<Preset> {
    let wood = Options { falloff: 0.5, scale_min: 0.8, scale_max: 1.2, tilt: 3.0, ..Default::default() };
    let avenue = Options { line_offset: 4.0, line_both: true, ..Default::default() };
    let scrub = Options { falloff: 0.7, flow: 0.3, max_slope: 35.0, follow_slope: true, ..Default::default() };
    vec![
        Preset { name: tr("Avenue", "Аллея").into(), mix: Vec::new(), spacing: 10.0, radius: 25.0, opts: avenue },
        Preset { name: tr("Scrub on slopes", "Кустарник на склонах").into(), mix: Vec::new(), spacing: 3.0, radius: 15.0, opts: scrub },
        Preset { name: tr("Wood", "Лес").into(), mix: Vec::new(), spacing: 6.0, radius: 40.0, opts: wood },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_pick_as_often_as_they_say() {
        let mix = vec!["A.sco".to_string(), "B.sco".to_string(), "C.sco".to_string()];
        let mut o = Options::default();
        o.set_weight("a.sco", 3.0);
        o.set_weight("C.sco", 0.0);
        let mut rng = Rng::new(11);
        let mut n = [0usize; 3];
        for _ in 0..8000 {
            let p = o.pick(&mix, &mut rng).unwrap();
            n[mix.iter().position(|m| m == p).unwrap()] += 1;
        }
        // (A three times as often as B, C never)
        assert_eq!(n[2], 0);
        let ratio = n[0] as f64 / n[1] as f64;
        assert!((2.6..3.4).contains(&ratio), "{n:?}");
        // a weight of 1 is not kept; all at 0 picks evenly
        o.set_weight("A.sco", 1.0);
        assert!(!o.weights.contains_key("a.sco"));
        o.set_weight("a.sco", 0.0);
        o.set_weight("b.sco", 0.0);
        assert!(o.pick(&mix, &mut rng).is_some());
        assert!(o.pick(&[], &mut rng).is_none());
    }

    #[test]
    fn falloff_eases_to_the_rim() {
        let o = Options { falloff: 0.5, ..Default::default() };
        assert_eq!(o.strength_at(0.0, 10.0), 1.0);
        assert_eq!(o.strength_at(5.0, 10.0), 1.0);
        let mid = o.strength_at(7.5, 10.0);
        assert!(mid > 0.3 && mid < 0.7, "{mid}");
        assert!(o.strength_at(9.99, 10.0) < 0.01);
        assert_eq!(Options { falloff: 0.0, ..Default::default() }.strength_at(9.9, 10.0), 1.0);
    }

    #[test]
    fn sizes_come_in_steps_and_turns_in_their_range() {
        let o = Options { scale_min: 0.8, scale_max: 1.2, turn: 20.0, tilt: 5.0, ..Default::default() };
        let mut rng = Rng::new(5);
        let mut sizes = std::collections::BTreeSet::new();
        for _ in 0..500 {
            let s = o.random_scale(&mut rng);
            assert!((0.8 - 1e-9..=1.2 + 1e-9).contains(&s));
            sizes.insert((s * 10.0).round() as i64);
            let h = o.random_heading(90.0, &mut rng);
            assert!((70.0..=110.0).contains(&h), "{h}");
            let r = o.rotation(h, &|_| 0.0, glam::DVec2::ZERO, &mut rng);
            assert!(r[1].abs() <= 5.0 && r[2].abs() <= 5.0);
        }
        assert_eq!(sizes.len(), 5);
        // (any way round, across north too)
        let any = Options::default();
        let hs: Vec<f64> = (0..200).map(|_| any.random_heading(0.0, &mut rng)).collect();
        assert!(hs.iter().all(|h| (0.0..360.0).contains(h)) && hs.iter().any(|h| *h > 180.0));
    }

    #[test]
    fn a_scaled_copy_is_one_of_the_palette() {
        let mix = vec!["Sceneryobjects\\Trees\\Oak.sco".to_string()];
        assert!(in_mix("sceneryobjects\\trees\\oak.sco", &mix));
        assert!(in_mix("Sceneryobjects\\Trees\\Oak_scaled_1200_1200_1200.sco", &mix));
        assert!(!in_mix("Sceneryobjects\\Trees\\Birch.sco", &mix));
    }

    #[test]
    fn presets_are_kept_by_name_and_read_back() {
        let mut list = starter_presets();
        let n = list.len();
        let wood = list[2].name.to_lowercase();
        keep_preset(&mut list, Preset { name: wood.clone(), mix: vec!["x.sco".into()], spacing: 4.0, radius: 10.0, opts: Options::default() });
        assert_eq!(list.len(), n);
        assert_eq!(list.iter().find(|p| p.name == wood).unwrap().spacing, 4.0);
        keep_preset(&mut list, Preset { name: "Birches".into(), mix: Vec::new(), spacing: 5.0, radius: 10.0, opts: Options::default() });
        assert_eq!(list[1].name, "Birches");
        let text = serde_json::to_string(&list).unwrap();
        let back: Vec<Preset> = serde_json::from_str(&text).unwrap();
        assert_eq!(back, list);
        // (settings saved before a field was added read with its default)
        let old: Options = serde_json::from_str(r#"{"falloff":0.1}"#).unwrap();
        assert_eq!(old.falloff, 0.1);
        assert!(old.avoid_roads);
    }
}
