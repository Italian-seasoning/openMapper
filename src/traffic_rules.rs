//! The Traffic rules tool: who goes first at openMapper's own junctions, and a speed limit or
//! an overtaking ban put on a road with one click.
//!
//! The right of way is what the stock maps' crossings carry: `[rule] priority` on the paths of
//! the junction object, 192 on the main road's ways straight on and round the kerb, 64 on every
//! way out of a side road, the rest left at openOMSI's and Omsi.exe's 128 (a left turn off the
//! main road still waits for the traffic coming the other way). A junction made by openMapper
//! gets them from its main road (the arms without a stop line); a sign set by hand on an arm
//! is kept in the junction's own options line, by the arm's heading out of it, so it is there
//! again when the junction is made again for roads that moved.
//!
//! A speed limit (`[rule] speedlimit`, km/h) and an overtaking ban (`[rule] overtaking_prohib`, a
//! switch) go on every lane for cars of a road piece, or of the whole road.

use glam::{DVec2, DVec3};
use omsi_map::MapRule;

use crate::assets::Assets;
use crate::doc::{tile_origin, Document, Sel, TileKey};
use crate::editor::{is_own_junction, Editor};
use crate::i18n::tr;
use crate::library::Library;
use crate::path_rules::{Change, Pick, Rule, Which};
use crate::roads;

/// The priority of the main road's ways, of a side road's, and of a path with no rule.
pub const MAIN_PRIORITY: f64 = 192.0;
pub const GIVE_WAY_PRIORITY: f64 = 64.0;
pub const PLAIN_PRIORITY: f64 = 128.0;

/// The rule of an overtaking ban.
pub const OVERTAKING: &str = "overtaking_prohib";

/// Arms whose headings out of a junction differ by less are one arm (degrees), as its crossings'.
const SAME_ARM: f64 = 20.0;

/// What an arm of a junction says to the traffic coming in by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmSign {
    /// A priority road: its ways straight on and round the kerb go first.
    Priority,
    /// Give way: every way in by it waits for the others.
    GiveWay,
    /// No sign: its paths keep no priority rule (who comes first goes first).
    Plain,
}

impl ArmSign {
    pub const ALL: [ArmSign; 3] = [ArmSign::Priority, ArmSign::GiveWay, ArmSign::Plain];

    fn code(self) -> char {
        match self {
            ArmSign::Priority => 'p',
            ArmSign::GiveWay => 'g',
            ArmSign::Plain => 'n',
        }
    }

    fn of_code(c: &str) -> Option<ArmSign> {
        ArmSign::ALL.into_iter().find(|s| c.len() == 1 && c.starts_with(s.code()))
    }

    pub fn label(self) -> &'static str {
        match self {
            ArmSign::Priority => tr("Priority road", "Главная дорога"),
            ArmSign::GiveWay => tr("Give way", "Уступите дорогу"),
            ArmSign::Plain => tr("No sign", "Без знака"),
        }
    }

    /// As short as the panel's tiles say it.
    pub fn short(self) -> &'static str {
        match self {
            ArmSign::Priority => tr("Main", "Главная"),
            ArmSign::GiveWay => tr("Give way", "Уступи"),
            ArmSign::Plain => tr("None", "Нет"),
        }
    }
}

/// The signs set by hand as the options line keeps them: `heading:p,heading:g`.
pub fn signs_text(signs: &[(f64, ArmSign)]) -> String {
    signs.iter().map(|(h, s)| format!("{h:.1}:{}", s.code())).collect::<Vec<_>>().join(",")
}

/// Read them back (what is not understood is left out).
pub fn parse_signs(v: &str) -> Vec<(f64, ArmSign)> {
    v.split(',')
        .filter_map(|x| {
            let (h, s) = x.split_once(':')?;
            Some((h.parse::<f64>().ok().filter(|h| h.is_finite())?, ArmSign::of_code(s)?))
        })
        .collect()
}

fn same_arm(a: f64, b: f64) -> bool {
    (roads::norm_deg(a - b + 180.0) - 180.0).abs() < SAME_ARM
}

/// The sign set by hand on the arm going out along `out`, if any.
pub fn sign_at(signs: &[(f64, ArmSign)], out: f64) -> Option<ArmSign> {
    signs.iter().find(|(h, _)| same_arm(*h, out)).map(|(_, s)| *s)
}

/// The arm going out along `out` given `sign` by hand (None: it goes back to what the main
/// road gives it).
pub fn set_sign(signs: &mut Vec<(f64, ArmSign)>, out: f64, sign: Option<ArmSign>) {
    signs.retain(|(h, _)| !same_arm(*h, out));
    if let Some(s) = sign {
        signs.push((roads::norm_deg(out), s));
    }
}

/// The sign of each arm (headings out `outs`): the one set by hand, else a priority road for
/// the main road's arms (`main`) and give way for the others; no sign without a main road,
/// nor where something else rules (`auto_off`: traffic lights, a fork).
pub fn arm_signs(main: &[bool], outs: &[f64], signs: &[(f64, ArmSign)], auto_off: bool) -> Vec<ArmSign> {
    let any_main = !auto_off && main.iter().any(|m| *m);
    outs.iter()
        .enumerate()
        .map(|(i, out)| {
            sign_at(signs, *out).unwrap_or(match (any_main, main.get(i).copied().unwrap_or(false)) {
                (false, _) => ArmSign::Plain,
                (true, true) => ArmSign::Priority,
                (true, false) => ArmSign::GiveWay,
            })
        })
        .collect()
}

/// The arms that go on with no stop line: a priority road set by hand, or the main road's arm
/// where nothing is set by hand on it.
pub fn through(main: &[bool], outs: &[f64], signs: &[(f64, ArmSign)]) -> Vec<bool> {
    outs.iter()
        .enumerate()
        .map(|(i, out)| match sign_at(signs, *out) {
            Some(s) => s == ArmSign::Priority,
            None => main.get(i).copied().unwrap_or(false),
        })
        .collect()
}

/// The priority rules of a junction's paths, each given as (kind, arm its traffic comes in by,
/// blinker), for its arms' `signs`: on a priority road's ways straight on and round the kerb
/// (right; left where traffic keeps left) 192, on every way in by a give way arm 64.
pub fn junction_rules(paths: &[(i32, Option<usize>, i32)], signs: &[ArmSign], left_hand: bool) -> Vec<MapRule> {
    let kerb = if left_hand { 2 } else { 3 };
    let mut out = Vec::new();
    for (i, (kind, arm, blinker)) in paths.iter().enumerate() {
        let (0, Some(arm)) = (*kind, *arm) else { continue };
        let value = match signs.get(arm) {
            Some(ArmSign::Priority) if *blinker == 0 || *blinker == kerb => MAIN_PRIORITY,
            Some(ArmSign::GiveWay) => GIVE_WAY_PRIORITY,
            _ => continue,
        };
        out.push(MapRule { path_index: i as i32, kind: "priority".into(), value, extra: 0.0, kill: false });
    }
    out
}

/// The last rule of `kind` on path `path` (a `[kill_rule]` takes it away again).
pub fn rule_on(rules: &[MapRule], path: usize, kind: &str) -> Option<f64> {
    let mut v = None;
    for r in rules.iter().filter(|r| r.path_index == path as i32 && r.kind.eq_ignore_ascii_case(kind)) {
        v = if r.kill { None } else { Some(r.value) };
    }
    v
}

/// The sign an arm shows from the priority rules on the paths traffic comes in by (`paths`):
/// give way if one of them is below the plain priority, a priority road if one is above it.
pub fn shown_sign(rules: &[MapRule], paths: &[usize]) -> ArmSign {
    let values: Vec<f64> = paths.iter().filter_map(|p| rule_on(rules, *p, "priority")).collect();
    if values.iter().any(|v| *v < PLAIN_PRIORITY - 0.5) {
        ArmSign::GiveWay
    } else if values.iter().any(|v| *v > PLAIN_PRIORITY + 0.5) {
        ArmSign::Priority
    } else {
        ArmSign::Plain
    }
}

/// The paths of a junction's lanes (`lanes`, its own) that traffic coming in by the arm ending
/// at `pos` and going out along `out` starts on: lanes for cars starting across the arm's mouth
/// and heading into the junction.
pub fn mouth_paths(lanes: &[crate::lanes::Lane], pos: DVec3, out: f64) -> Vec<usize> {
    let (d, r) = (roads::dir(out), roads::right(out));
    lanes
        .iter()
        .filter(|l| l.kind == 0 && l.direction == 0 && l.pts.len() >= 2)
        .filter(|l| {
            let p = l.pts[0].truncate() - pos.truncate();
            let into = (l.pts[1] - l.pts[0]).truncate().dot(d) < 0.0;
            into && p.dot(d).abs() < 0.75 && p.dot(r).abs() < 15.0
        })
        .map(|l| l.index)
        .collect()
}

/// Which of the tool's things a click sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    RightOfWay,
    Speed,
    Overtaking,
    /// The traffic density (`[rule] trafficdensity`, times the map's own).
    Density,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::RightOfWay, Tab::Speed, Tab::Overtaking, Tab::Density];
}

/// The traffic densities offered with one click (times the map's own).
pub const DENSITIES: [f64; 6] = [0.0, 0.5, 1.0, 1.5, 2.0, 3.0];

/// The speed limits offered with one click (km/h).
pub const SPEEDS: [f64; 10] = [20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0, 120.0];

/// What the lanes are coloured by while the tool is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Colour {
    #[default]
    Speed,
    Density,
    /// Not coloured: only the signs.
    Off,
}

/// A sign dragged out of the panel onto the map, as it is drawn under the pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Item {
    Arm(Option<ArmSign>),
    Speed(f64),
    Overtaking,
    Density(f64),
    /// Takes the tab's rule away.
    Erase(Tab),
}

/// A sign drawn on an arm of one of openMapper's junctions.
#[derive(Debug, Clone)]
pub struct SignedArm {
    pub junction: i64,
    /// Where the arm meets its road (the road's end), and its heading out.
    pub pos: DVec3,
    pub out: f64,
    pub sign: ArmSign,
    /// Set by hand (else the main road gave it).
    pub by_hand: bool,
}

/// A lane for cars with its rules, for the colours.
#[derive(Debug, Clone)]
pub struct RuledLane {
    pub pts: Vec<DVec3>,
    /// The road (or object) it belongs to, and its path number there.
    pub owner: Option<Sel>,
    pub index: usize,
    pub speed: Option<f64>,
    pub density: f64,
    /// The density as a rule says it (None: the map's own).
    pub density_rule: Option<f64>,
    pub no_overtaking: bool,
    pub priority: Option<f64>,
    pub trucks: Option<f64>,
    pub no_cars: bool,
    pub bus: bool,
}

/// A sign shown on a road piece for one of its rules.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sign {
    Speed(f64),
    NoOvertaking,
    /// The traffic density (times the map's own).
    Density(f64),
    BusOnly,
    NoCars,
    /// The trucks rule (0: none).
    Trucks(f64),
}

/// The signs of a road piece's rules, side by side: each speed limit its lanes have, the
/// overtaking ban, each density, buses only (or no cars) and the trucks, one sign each.
pub fn road_signs(rules: &[MapRule]) -> Vec<Sign> {
    let mut paths: Vec<usize> = rules.iter().filter(|r| r.path_index >= 0).map(|r| r.path_index as usize).collect();
    paths.sort_unstable();
    paths.dedup();
    let values = |kind: &str| -> Vec<f64> {
        let mut v: Vec<f64> = paths.iter().filter_map(|p| rule_on(rules, *p, kind)).collect();
        v.sort_by(|a, b| a.total_cmp(b));
        v.dedup_by(|a, b| (*a - *b).abs() < 0.05);
        v
    };
    let mut out: Vec<Sign> = values("speedlimit").into_iter().map(Sign::Speed).collect();
    if !values(OVERTAKING).is_empty() {
        out.push(Sign::NoOvertaking);
    }
    out.extend(values("trafficdensity").into_iter().map(Sign::Density));
    if !values("bus").is_empty() {
        out.push(Sign::BusOnly);
    } else if !values("no_cars").is_empty() {
        out.push(Sign::NoCars);
    }
    out.extend(values("trucks").into_iter().map(Sign::Trucks));
    out
}

/// A road piece with rules: where its signs stand (the middle of its line) and which.
#[derive(Debug, Clone)]
pub struct RulePiece {
    pub owner: Sel,
    pub at: DVec3,
    pub signs: Vec<Sign>,
}

/// What the tool keeps of one tile: its road pieces with rules (from the tile alone, at once)
/// and its lanes for cars (from the models, gathered a few tiles a frame).
#[derive(Debug, Clone, Default)]
pub struct TileRules {
    /// The tile's content revision this was made for.
    pub rev: u64,
    pub pieces: Vec<RulePiece>,
    pub lanes: Vec<RuledLane>,
    /// The lanes are all there (no model of the tile was still being read).
    pub lanes_done: bool,
    /// When the lanes were last gathered (a tile with models still coming is tried again later).
    pub lanes_at: Option<std::time::Instant>,
}

/// The tool's state (the tool is on while it is the editor's tool, `Tool::Traffic`).
#[derive(Debug, Clone)]
pub struct TrafficTool {
    pub tab: Tab,
    /// The sign an arm clicked gets (None: back to automatic).
    pub sign: Option<ArmSign>,
    /// The speed limit a click puts on (km/h).
    pub speed: f64,
    /// The traffic density a click puts on.
    pub density: f64,
    /// A click takes the rule away instead.
    pub erase: bool,
    /// A click sets the whole road (Shift + click does it too).
    pub whole_road: bool,
    pub colour: Colour,
    /// The speed limits (and bans) of the lanes as small signs on them.
    pub show_signs: bool,
    /// What the road under the cursor has, beside it.
    pub show_card: bool,
    /// A sign being dragged out of the panel onto the map.
    pub dragging: Option<Item>,
    /// The road piece clicked last and when (a second click soon after sets the whole road).
    pub(crate) last_click: Option<(i64, std::time::Instant)>,
    /// The signs drawn, and what they were gathered for.
    pub(crate) arms: Vec<SignedArm>,
    pub(crate) arms_for: Option<(u64, u64, [i64; 3])>,
    /// When the signs were gathered last (models arriving gather them again at most once a second).
    pub(crate) arms_at: Option<std::time::Instant>,
    /// Each tile's road pieces with rules and lanes.
    pub(crate) tiles: std::collections::HashMap<TileKey, TileRules>,
    /// The junction arm last under the cursor: its sign and whether it was set by hand (the
    /// panel ticks its tile).
    pub(crate) arm_seen: Option<(ArmSign, bool)>,
}

impl TrafficTool {
    /// What the window sets, without what was gathered for drawing (many lanes).
    pub fn settings(&self) -> TrafficTool {
        TrafficTool { tab: self.tab, sign: self.sign, speed: self.speed, density: self.density, erase: self.erase, whole_road: self.whole_road, colour: self.colour, show_signs: self.show_signs, show_card: self.show_card, dragging: self.dragging, last_click: self.last_click, ..Default::default() }
    }

    /// What a click puts down now.
    pub fn armed(&self) -> Item {
        if self.erase && self.tab != Tab::RightOfWay {
            return Item::Erase(self.tab);
        }
        match self.tab {
            Tab::RightOfWay => Item::Arm(self.sign),
            Tab::Speed => Item::Speed(self.speed),
            Tab::Overtaking => Item::Overtaking,
            Tab::Density => Item::Density(self.density),
        }
    }

    /// `item` made what a click puts down.
    pub fn arm(&mut self, item: Item) {
        self.erase = false;
        match item {
            Item::Arm(s) => (self.tab, self.sign) = (Tab::RightOfWay, s),
            Item::Speed(v) => (self.tab, self.speed) = (Tab::Speed, v),
            Item::Overtaking => self.tab = Tab::Overtaking,
            Item::Density(v) => (self.tab, self.density) = (Tab::Density, v),
            Item::Erase(t) => (self.tab, self.erase) = (t, true),
        }
    }
}

impl Default for TrafficTool {
    fn default() -> Self {
        TrafficTool { tab: Tab::default(), sign: Some(ArmSign::Priority), speed: 50.0, density: 1.0, erase: false, whole_road: false, colour: Colour::default(), show_signs: true, show_card: true, dragging: None, last_click: None, arms: Vec::new(), arms_for: None, arms_at: None, tiles: Default::default(), arm_seen: None }
    }
}

/// Where a sign stands on its arm: on the road, a few metres out from the junction.
pub fn sign_pos(a: &SignedArm) -> DVec3 {
    a.pos + (roads::dir(a.out) * 4.0).extend(0.0)
}

/// What the map is now: changes with any edit of a tile (its content's revision).
pub fn map_state(doc: &Document) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for (k, t) in &doc.tiles {
        (k, t.content_rev).hash(&mut h);
    }
    h.finish()
}

/// The road pieces of tile `k` with rules, each with its signs at the middle of its line.
fn tile_pieces(doc: &Document, k: TileKey) -> Vec<RulePiece> {
    let Some(t) = doc.tiles.get(&k) else { return Vec::new() };
    let org = tile_origin(k);
    t.tile
        .splines
        .iter()
        .filter(|s| !s.deleted && !s.rules.is_empty())
        .filter_map(|s| {
            let signs = road_signs(&s.rules);
            if signs.is_empty() {
                return None;
            }
            let at = omsi_geometry::SplineCurve::from_map(s, org).point_at(s.length * 0.5);
            Some(RulePiece { owner: Sel::Spline(k, s.id), at, signs })
        })
        .collect()
}

/// The lanes for cars among `lanes`, each with its rules.
fn ruled(doc: &Document, lanes: Vec<crate::lanes::Lane>) -> Vec<RuledLane> {
    lanes
        .into_iter()
        .filter(|l| l.kind == 0 && l.pts.len() >= 2)
        .map(|l| {
            let rules: &[MapRule] = match (l.spline, l.object) {
                (Some((k, id, _)), _) => doc.spline(k, id).map(|s| s.rules.as_slice()).unwrap_or(&[]),
                (None, Some((k, id))) => doc.object(k, id).map(|o| o.rules.as_slice()).unwrap_or(&[]),
                _ => &[],
            };
            let density_rule = rule_on(rules, l.index, "trafficdensity");
            RuledLane {
                owner: match (l.spline, l.object) {
                    (Some((k, id, _)), _) => Some(Sel::Spline(k, id)),
                    (None, Some((k, id))) => Some(Sel::Object(k, id)),
                    _ => None,
                },
                index: l.index,
                speed: rule_on(rules, l.index, "speedlimit"),
                density: density_rule.unwrap_or(1.0),
                density_rule,
                no_overtaking: rule_on(rules, l.index, OVERTAKING).is_some(),
                priority: rule_on(rules, l.index, "priority"),
                trucks: rule_on(rules, l.index, "trucks"),
                no_cars: rule_on(rules, l.index, "no_cars").is_some(),
                bus: rule_on(rules, l.index, "bus").is_some(),
                pts: l.pts,
            }
        })
        .collect()
}

/// What of the models has been read: changes as the roads' and objects' models arrive (the
/// lanes and the arms gathered before them were without the roads not read yet).
fn assets_state(assets: &Assets) -> u64 {
    use crate::assets::Slot;
    let ready = assets.splines.values().filter(|s| matches!(s, Slot::Ready(_))).count() + assets.objects.values().filter(|s| matches!(s, Slot::Ready(_))).count();
    (ready as u64) << 32 | (assets.rev & 0xFFFF_FFFF)
}

/// The arms of openMapper's junctions within `radius` of `p`: (tile, junction, where the arm meets
/// its road, heading out).
fn junction_arms(doc: &Document, assets: &mut Assets, p: DVec2, radius: f64) -> Vec<(TileKey, i64, DVec3, f64)> {
    let mut out = Vec::new();
    for (k, t) in &doc.tiles {
        let org = tile_origin(*k);
        for o in t.tile.objects.iter().filter(|o| is_own_junction(&o.file)) {
            if (org + DVec2::new(o.pos[0], o.pos[1]) - p).length() > radius + 60.0 {
                continue;
            }
            let Some(m) = assets.object(&o.file) else { continue };
            let helpers: Vec<[f32; 4]> = m.helpers.iter().map(|h| h.0).collect();
            let pts = crate::selection::helper_points(doc, *k, o.id, m.abs_height, &helpers);
            for a in crate::selection::arms_of(doc, &pts) {
                out.push((*k, o.id, a.pos, a.out));
            }
        }
    }
    out
}

impl Editor {
    /// The Traffic rules tool is on.
    pub fn traffic_on(&self) -> bool {
        self.tool == crate::editor::Tool::Traffic
    }

    /// A junction's options as its file has them (kept once read).
    pub fn junction_options_of(&mut self, k: TileKey, id: i64) -> crate::junction::Options {
        if let Some(o) = self.junction_options.get(&id) {
            return o.clone();
        }
        let file = self.doc.as_ref().and_then(|d| d.object(k, id)).map(|o| o.file.clone());
        let o = match (file, self.content_dir.as_ref()) {
            (Some(f), Some(c)) => crate::junction::Options::read(&omsi_cfg::resolve_path(c, &f)),
            _ => return Default::default(),
        };
        self.junction_options.insert(id, o.clone());
        o
    }

    /// The signs on the arms of openMapper's junctions within `radius` of `centre`, as their paths'
    /// rules have them, gathered again when the map changed or the view moved on.
    pub fn traffic_signs(&mut self, assets: &mut Assets, centre: DVec2, radius: f64) -> &[SignedArm] {
        let Some(doc) = self.doc.as_ref() else { return &[] };
        let step = (radius * 0.25).max(10.0);
        let place = [(centre.x / step).round() as i64, (centre.y / step).round() as i64, radius.round() as i64];
        let (map, models) = (map_state(doc), assets_state(assets));
        if let Some((m, a, p)) = self.traffic_rules.arms_for {
            // (only models arriving: gathered again once a second at most while a map is read)
            let recent = self.traffic_rules.arms_at.is_some_and(|t| t.elapsed().as_millis() < 1000);
            if m == map && p == place && (a == models || recent) {
                return &self.traffic_rules.arms;
            }
        }
        let arms = junction_arms(doc, assets, centre, radius);
        let mut out = Vec::new();
        let mut lanes_of: std::collections::HashMap<i64, Vec<crate::lanes::Lane>> = Default::default();
        for (k, id, pos, heading) in arms {
            let Some(doc) = self.doc.as_ref() else { break };
            let lanes = lanes_of.entry(id).or_insert_with(|| crate::lanes::of_one(doc, assets, Sel::Object(k, id)));
            let rules = doc.object(k, id).map(|o| o.rules.clone()).unwrap_or_default();
            let sign = shown_sign(&rules, &mouth_paths(lanes, pos, heading));
            let by_hand = sign_at(&self.junction_options_of(k, id).signs, heading).is_some();
            out.push(SignedArm { junction: id, pos, out: heading, sign, by_hand });
        }
        self.traffic_rules.arms = out;
        self.traffic_rules.arms_for = Some((map, models, place));
        self.traffic_rules.arms_at = Some(std::time::Instant::now());
        &self.traffic_rules.arms
    }

    /// The tiles within `reach` of `centre` brought up to date: each tile's road pieces with
    /// rules at once when it changed, its lanes for cars (which need its models) nearest first
    /// for `budget` of this frame, so a map being read does not hold the view up.
    pub fn traffic_refresh(&mut self, assets: &mut Assets, centre: DVec2, reach: f64, budget: std::time::Duration) {
        let Some(doc) = self.doc.as_ref() else {
            self.traffic_rules.tiles.clear();
            return;
        };
        let cache = &mut self.traffic_rules.tiles;
        cache.retain(|k, _| doc.tiles.contains_key(k));
        let half = crate::doc::tile_size() * 0.5;
        let mut wanted: Vec<(f64, TileKey)> = Vec::new();
        for (k, t) in &doc.tiles {
            let c = cache.entry(*k).or_default();
            if c.rev != t.content_rev || (c.pieces.is_empty() && c.rev == 0) {
                *c = TileRules { rev: t.content_rev, pieces: tile_pieces(doc, *k), ..Default::default() };
            }
            let d = (tile_origin(*k) + DVec2::splat(half) - centre).length() - half * 1.5;
            let again = c.lanes_at.is_none_or(|at| !c.lanes_done && at.elapsed().as_millis() > 1500);
            if d < reach && again {
                wanted.push((d, *k));
            }
        }
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let start = std::time::Instant::now();
        for (_, k) in wanted {
            if start.elapsed() > budget {
                break;
            }
            let (lanes, missing) = crate::lanes::of_tile(doc, assets, k);
            let lanes = ruled(doc, lanes);
            let c = cache.entry(k).or_default();
            (c.lanes, c.lanes_done, c.lanes_at) = (lanes, !missing, Some(std::time::Instant::now()));
        }
    }

    /// The tiles the tool keeps, as `traffic_refresh` left them.
    pub fn traffic_tiles(&self) -> &std::collections::HashMap<TileKey, TileRules> {
        &self.traffic_rules.tiles
    }

    /// The arm of openMapper's junctions a point is on, or near: within a few metres of the
    /// arm's road just outside the junction.
    pub fn arm_at(&self, assets: &mut Assets, p: DVec2) -> Option<(TileKey, i64, f64)> {
        let doc = self.doc.as_ref()?;
        junction_arms(doc, assets, p, 40.0)
            .into_iter()
            .map(|(k, id, pos, out)| (roads::dist_to_segment(p, pos.truncate() - roads::dir(out) * 2.0, pos.truncate() + roads::dir(out) * 14.0), (k, id, out)))
            .filter(|(d, _)| *d < 7.0)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, a)| a)
    }

    /// An arm of one of openMapper's junctions given `sign` (None: what its main road gives it):
    /// the junction is made again with it, one step of the history. False when it had it already.
    pub fn set_arm_sign(&mut self, k: TileKey, id: i64, out: f64, sign: Option<ArmSign>) -> bool {
        let opts = self.junction_options_of(k, id);
        let mut new = opts.clone();
        set_sign(&mut new.signs, out, sign);
        if new == opts {
            return false;
        }
        self.set_junction_options(id, new);
        true
    }

    /// The road pieces a click on `(k, id)` sets: that one, or the whole road of its type.
    pub fn traffic_pieces(&self, k: TileKey, id: i64, whole: bool) -> Vec<Sel> {
        if !whole {
            return vec![Sel::Spline(k, id)];
        }
        let Some(doc) = self.doc.as_ref() else { return Vec::new() };
        let file = doc.spline(k, id).map(|s| s.file.to_lowercase()).unwrap_or_default();
        self.whole_road(k, id).into_iter().filter(|s| matches!(s, Sel::Spline(k, id) if doc.spline(*k, *id).is_some_and(|s| s.file.to_lowercase() == file))).collect()
    }

    /// Rule `kind` (with `value`) put on the lanes for cars of `pieces`, or taken away (`erase`),
    /// in one step of the history. (pieces changed, lanes)
    pub fn road_rule(&mut self, lib: &Library, pieces: &[Sel], kind: &str, value: f64, erase: bool) -> (usize, usize) {
        let change = if erase { Change::Remove(Some(kind.into())) } else { Change::Set(vec![Rule { kind: kind.into(), value, extra: 0.0 }]) };
        let label = match kind {
            "speedlimit" => tr("Speed limit", "Ограничение скорости"),
            "trafficdensity" => tr("Traffic density", "Плотность трафика"),
            _ => tr("Overtaking ban", "Запрет обгона"),
        };
        let pick = Pick { which: Which::All, kinds: [true, false, false] };
        self.rules_to_roads(lib, pieces, &pick, &change, label)
    }

    /// A click of the tool at the cursor (Shift: the whole road).
    pub fn traffic_rules_click(&mut self, assets: &mut Assets, lib: &Library, shift: bool) {
        let Some(c) = self.cursor.map(|c| c.truncate()) else { return };
        self.traffic_rules_click_at(assets, lib, c, shift);
    }

    /// A click of the tool at `c` (or a sign dropped there; Shift: the whole road).
    pub fn traffic_rules_click_at(&mut self, assets: &mut Assets, lib: &Library, c: DVec2, shift: bool) {
        let t = self.traffic_rules.settings();
        match t.tab {
            Tab::RightOfWay => self.traffic_sign_at(assets, c, t.sign),
            Tab::Speed | Tab::Overtaking | Tab::Density => {
                let Some((k, id, _)) = self.road_at(c) else {
                    self.toast(tr("No road under the cursor", "Под курсором нет дороги"));
                    return;
                };
                // (a double click: the whole road, as the Select tool's)
                let double = t.last_click.is_some_and(|(at, when)| at == id && when.elapsed().as_millis() < 450);
                self.traffic_rules.last_click = if double { None } else { Some((id, std::time::Instant::now())) };
                let pieces = self.traffic_pieces(k, id, t.whole_road || shift || double);
                let (changed, lanes) = match t.tab {
                    Tab::Speed => self.road_rule(lib, &pieces, "speedlimit", t.speed, t.erase),
                    Tab::Density => self.road_rule(lib, &pieces, "trafficdensity", t.density, t.erase),
                    _ => self.road_rule(lib, &pieces, OVERTAKING, 0.0, t.erase),
                };
                if lanes == 0 {
                    self.toast(tr("This road has no lanes for cars", "У этой дороги нет полос для машин"));
                } else if changed == 0 {
                    self.toast(tr("The road has that already", "У дороги это уже есть"));
                } else {
                    self.toast(format!("{} {changed}", tr("Road pieces changed:", "Изменено кусков дороги:")));
                }
            }
        }
    }

    /// `sign` put on the arm of a junction at `p` (a click, or a sign dropped there).
    pub fn traffic_sign_at(&mut self, assets: &mut Assets, p: DVec2, sign: Option<ArmSign>) {
        match self.arm_at(assets, p) {
            Some((k, id, out)) => {
                if !self.set_arm_sign(k, id, out, sign) {
                    self.toast(tr("The arm has that sign already", "У этого въезда уже этот знак"));
                }
            }
            None => self.toast(tr("Click a road where it comes into a junction made by openMapper, or drag a sign onto it", "Кликните дорогу там, где она входит в перекрёсток, построенный openMapper, или перетащите на неё знак")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::junction::{make_with, Arm, Options};

    #[test]
    fn signs_are_written_into_the_options_line_and_read_back() {
        let signs = vec![(90.0, ArmSign::Priority), (270.26, ArmSign::GiveWay), (0.0, ArmSign::Plain)];
        assert_eq!(parse_signs(&signs_text(&signs)), vec![(90.0, ArmSign::Priority), (270.3, ArmSign::GiveWay), (0.0, ArmSign::Plain)]);
        // (the whole junction's options, as its file has them)
        let back = Options::parse(&format!("[friendlyname]\nx\nopenMapper junction: lights=0 main=30 side=20 crossings= helpers=omsi signs={}\n", signs_text(&signs)));
        assert_eq!(back.signs.len(), 3);
        assert_eq!(sign_at(&back.signs, 268.0), Some(ArmSign::GiveWay));
        assert!(Options::parse("openMapper junction: lights=1").signs.is_empty());
        assert_eq!(parse_signs("12:x,abc,5:p,nan:g"), vec![(5.0, ArmSign::Priority)]);
    }

    #[test]
    fn a_sign_set_by_hand_wins_over_the_main_road() {
        let outs = [0.0, 90.0, 270.0];
        let main = [false, true, true];
        assert_eq!(arm_signs(&main, &outs, &[], false), vec![ArmSign::GiveWay, ArmSign::Priority, ArmSign::Priority]);
        assert_eq!(arm_signs(&main, &outs, &[], true), vec![ArmSign::Plain; 3]);
        assert_eq!(arm_signs(&[false; 3], &outs, &[], false), vec![ArmSign::Plain; 3]);
        let mut signs = Vec::new();
        set_sign(&mut signs, 3.0, Some(ArmSign::Priority));
        set_sign(&mut signs, 268.0, Some(ArmSign::GiveWay));
        assert_eq!(arm_signs(&main, &outs, &signs, false), vec![ArmSign::Priority, ArmSign::Priority, ArmSign::GiveWay]);
        assert_eq!(through(&main, &outs, &signs), vec![true, true, false]);
        // (one sign on an arm: set again it is replaced; automatic takes it away)
        set_sign(&mut signs, 1.0, Some(ArmSign::Plain));
        assert_eq!(signs.len(), 2);
        set_sign(&mut signs, 359.0, None);
        assert_eq!(signs.len(), 1);
    }

    #[test]
    fn the_main_road_goes_first_straight_on_and_round_the_kerb() {
        // (paths: from arm 0 straight, right, left; from arm 1 straight; a footway; arm 2 right)
        let paths = [(0, Some(0), 0), (0, Some(0), 3), (0, Some(0), 2), (0, Some(1), 0), (1, None, 0), (0, Some(2), 3)];
        let rules = junction_rules(&paths, &[ArmSign::Priority, ArmSign::Plain, ArmSign::GiveWay], false);
        let v: Vec<(i32, f64)> = rules.iter().map(|r| (r.path_index, r.value)).collect();
        assert_eq!(v, vec![(0, MAIN_PRIORITY), (1, MAIN_PRIORITY), (5, GIVE_WAY_PRIORITY)]);
        assert!(rules.iter().all(|r| r.kind == "priority" && !r.kill));
        // (keeping left: the left turn is the one round the kerb)
        let rules = junction_rules(&paths, &[ArmSign::Priority, ArmSign::Plain, ArmSign::Plain], true);
        assert_eq!(rules.iter().map(|r| r.path_index).collect::<Vec<_>>(), vec![0, 2]);
        // and the arms show what their paths say
        assert_eq!(shown_sign(&junction_rules(&paths, &[ArmSign::GiveWay; 3], false), &[0, 1]), ArmSign::GiveWay);
        assert_eq!(shown_sign(&rules, &[0, 1, 2]), ArmSign::Priority);
        assert_eq!(shown_sign(&rules, &[3]), ArmSign::Plain);
    }

    #[test]
    fn speed_and_overtaking_rules_go_on_the_lanes_for_cars_and_come_back_from_the_file() {
        let mut ed = Editor::default();
        let mut doc = crate::selection::tests::flat_map(1);
        crate::selection::tests::add_spline(&mut doc, (0, 0), 1, 10.0, 10.0, 0.0, 50.0, 0, 2);
        crate::selection::tests::add_spline(&mut doc, (0, 0), 2, 10.0, 60.0, 0.0, 50.0, 1, 3);
        // (a footway joined on: not the same road)
        crate::selection::tests::add_spline(&mut doc, (0, 0), 3, 10.0, 110.0, 0.0, 50.0, 2, 0);
        for s in doc.tiles.get_mut(&(0, 0)).unwrap().tile.splines.iter_mut() {
            s.file = if s.id == 3 { "Splines\\walk.sli".into() } else { "Splines\\street.sli".into() };
        }
        ed.doc = Some(doc);
        let mut lib = crate::library::roads_for_tests(&[("Splines\\street.sli", 6.0), ("Splines\\walk.sli", 2.0)]);
        // (two lanes one each way, footpaths beside them)
        lib.assets[0].spline_paths = vec![(1, 2), (0, 0), (0, 1), (1, 2)];
        lib.assets[1].spline_paths = vec![(1, 2)];
        let whole = ed.traffic_pieces((0, 0), 1, true);
        assert_eq!(whole.len(), 2);
        assert_eq!(ed.road_rule(&lib, &whole, "speedlimit", 30.0, false), (2, 4));
        assert_eq!(ed.road_rule(&lib, &ed.traffic_pieces((0, 0), 2, false), OVERTAKING, 0.0, false), (1, 2));
        let doc = ed.doc.as_ref().unwrap();
        let s2 = doc.spline((0, 0), 2).unwrap();
        assert_eq!(rule_on(&s2.rules, 1, "speedlimit"), Some(30.0));
        assert_eq!(rule_on(&s2.rules, 2, OVERTAKING), Some(0.0));
        assert_eq!(rule_on(&s2.rules, 0, "speedlimit"), None);
        assert!(doc.spline((0, 0), 1).unwrap().rules.iter().all(|r| r.kind == "speedlimit"));
        // the rules as the tile's file has them, read back
        let text = crate::doc::save::tile_text(&doc.tiles[&(0, 0)].tile);
        assert!(text.contains("[rule]\n2\novertaking_prohib\n"), "{text}");
        let back = omsi_map::Tile::parse(&omsi_cfg::CfgFile::from_str("tile_0_0.map", &text));
        let b2 = back.splines.iter().find(|s| s.id == 2).unwrap();
        assert_eq!(b2.rules, s2.rules);
        // each click one step of the history; the eraser takes only its own rule away
        ed.road_rule(&lib, &[Sel::Spline((0, 0), 2)], "speedlimit", 30.0, true);
        let s2 = ed.doc.as_ref().unwrap().spline((0, 0), 2).unwrap().clone();
        assert!(s2.rules.iter().all(|r| r.kind == OVERTAKING));
        ed.undo();
        ed.undo();
        let s2 = ed.doc.as_ref().unwrap().spline((0, 0), 2).unwrap().clone();
        assert!(s2.rules.iter().all(|r| r.kind == "speedlimit"), "{:?}", s2.rules);
    }

    #[test]
    fn a_road_piece_shows_one_sign_for_each_of_its_rules() {
        let r = |p: i32, kind: &str, value: f64| MapRule { path_index: p, kind: kind.into(), value, extra: 0.0, kill: false };
        // (two lanes of 50 and one of 30, a ban on one, a density, buses only on the third)
        let rules = vec![r(0, "speedlimit", 50.0), r(1, "speedlimit", 50.0), r(2, "speedlimit", 30.0), r(1, OVERTAKING, 0.0), r(0, "trafficdensity", 1.5), r(1, "trafficdensity", 1.5), r(2, "bus", 0.0), r(2, "no_cars", 0.0)];
        assert_eq!(road_signs(&rules), vec![Sign::Speed(30.0), Sign::Speed(50.0), Sign::NoOvertaking, Sign::Density(1.5), Sign::BusOnly]);
        // (a rule taken away later is not there; no cars without buses is its own sign)
        let rules = vec![r(0, "speedlimit", 50.0), MapRule { kill: true, ..r(0, "speedlimit", 50.0) }, r(0, "no_cars", 0.0), r(0, "trucks", 0.0)];
        assert_eq!(road_signs(&rules), vec![Sign::NoCars, Sign::Trucks(0.0)]);
        assert!(road_signs(&[]).is_empty());
    }

    #[test]
    fn the_tool_is_a_tab_of_its_own_and_its_click_sets_the_density() {
        use crate::editor::Tool;
        let roots = crate::doc::tests::scratch("traffic-rules-density");
        let mut assets = Assets::new(roots.omsi.clone(), roots.content.clone());
        let mut doc = crate::selection::tests::flat_map(1);
        crate::selection::tests::add_spline(&mut doc, (0, 0), 1, 10.0, 10.0, 0.0, 50.0, 0, 0);
        doc.tiles.get_mut(&(0, 0)).unwrap().tile.splines[0].file = "Splines\\street.sli".into();
        let mut ed = Editor::default();
        ed.doc = Some(doc);
        let mut lib = crate::library::roads_for_tests(&[("Splines\\street.sli", 6.0)]);
        lib.assets[0].spline_paths = vec![(0, 0), (0, 1)];
        // (the knife and the ruler go when the tool comes on)
        ed.cutting = true;
        ed.set_tool(Tool::Traffic);
        assert!(ed.traffic_on() && !ed.cutting);
        for item in [Item::Arm(None), Item::Arm(Some(ArmSign::GiveWay)), Item::Speed(70.0), Item::Overtaking, Item::Density(0.5), Item::Erase(Tab::Speed), Item::Erase(Tab::Density)] {
            ed.traffic_rules.arm(item);
            assert_eq!(ed.traffic_rules.armed(), item);
        }
        let on_road = DVec2::new(10.0, 10.0) + roads::dir(0.0) * 25.0;
        ed.traffic_rules.arm(Item::Density(2.0));
        ed.traffic_rules_click_at(&mut assets, &lib, on_road, false);
        let rules = ed.doc.as_ref().unwrap().spline((0, 0), 1).unwrap().rules.clone();
        assert_eq!((rule_on(&rules, 0, "trafficdensity"), rule_on(&rules, 1, "trafficdensity")), (Some(2.0), Some(2.0)), "{rules:?}");
        // the speed tab's click leaves the density as it is; the density's eraser takes only it away
        ed.traffic_rules.arm(Item::Speed(40.0));
        ed.traffic_rules_click_at(&mut assets, &lib, on_road, false);
        ed.traffic_rules.arm(Item::Erase(Tab::Density));
        ed.traffic_rules_click_at(&mut assets, &lib, on_road, false);
        let rules = ed.doc.as_ref().unwrap().spline((0, 0), 1).unwrap().rules.clone();
        assert_eq!(rule_on(&rules, 0, "trafficdensity"), None);
        assert_eq!(rule_on(&rules, 1, "speedlimit"), Some(40.0));
        // the lanes the view colours know their road and their rules
        ed.traffic_refresh(&mut assets, on_road, 500.0, std::time::Duration::from_secs(5));
        let tile = &ed.traffic_tiles()[&(0, 0)];
        assert!(tile.lanes.iter().all(|l| l.owner == Some(Sel::Spline((0, 0), 1)) && l.speed == Some(40.0)));
        // (the road's signs come from its rules, without its model)
        assert_eq!(tile.pieces.len(), 1);
        assert_eq!(tile.pieces[0].signs, vec![Sign::Speed(40.0)]);
        // a right click leaves the tool
        ed.right_click();
        assert_eq!(ed.tool, Tool::Select);
        assert!(!ed.traffic_on());
    }

    fn road() -> crate::assets::SplineModel {
        let lane = |x: f32, direction: i32| omsi_scenery::PathDef { kind: 0, start: [x, 0.0, 0.0], width: 3.0, direction, ..Default::default() };
        crate::assets::SplineModel {
            def: omsi_scenery::Spline {
                profiles: vec![omsi_scenery::SplineProfile { texture: 0, points: vec![omsi_scenery::SplineProfilePoint { x: -4.0, z: 0.0, ..Default::default() }, omsi_scenery::SplineProfilePoint { x: 4.0, z: 0.0, ..Default::default() }] }],
                paths: vec![lane(2.0, 0), lane(-2.0, 1)],
                ..Default::default()
            },
            materials: Vec::new(),
            half_width: 4.0,
        }
    }

    /// The signs of a T junction's arms, as the tool reads them from its paths' rules.
    fn signs_of(ed: &mut Editor, assets: &mut Assets, centre: DVec2) -> Vec<(f64, ArmSign, bool)> {
        let mut v: Vec<(f64, ArmSign, bool)> = ed.traffic_signs(assets, centre, 50.0).iter().map(|a| (roads::norm_deg(a.out.round()), a.sign, a.by_hand)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v
    }

    #[test]
    fn a_sign_set_by_hand_stays_when_the_junction_is_made_again() {
        let roots = crate::doc::tests::scratch("traffic-rules-junction");
        let content = roots.content.clone();
        std::fs::create_dir_all(content.join("Sceneryobjects")).unwrap();
        let mut doc = crate::selection::tests::flat_map(1);
        doc.dir = content.join("maps").join("rules");
        let mut assets = Assets::new(roots.omsi.clone(), content.clone());
        assets.splines.insert("splines\\road.sli".into(), crate::assets::Slot::Ready(std::sync::Arc::new(road())));
        let centre = DVec2::new(100.0, 100.0);
        let mut arms = Vec::new();
        for (out, id) in [(0.0, 1), (90.0, 2), (270.0, 3)] {
            let p = centre + roads::dir(out) * 10.0;
            crate::selection::tests::add_spline(&mut doc, (0, 0), id, p.x, p.y, out, 30.0, 0, 0);
            arms.push(Arm { key: (0, 0), id, at_end: false });
        }
        let id = make_with(&mut doc, &mut assets, &content, None, DVec3::new(centre.x, centre.y, 0.0), &arms, &Options::default()).unwrap();
        let file = doc.tiles[&(0, 0)].tile.objects.iter().find(|o| o.id == id).unwrap().file.clone();
        assets.object_wait(&file, 5000).expect("the object reads back");
        let mut ed = Editor::default();
        ed.doc = Some(doc);
        ed.content_dir = Some(content.clone());
        // made from its main road: the road through goes first, the side road gives way
        assert_eq!(signs_of(&mut ed, &mut assets, centre), vec![(0.0, ArmSign::GiveWay, false), (90.0, ArmSign::Priority, false), (270.0, ArmSign::Priority, false)]);
        // the side road made the priority road and one arm of the road through made to give way
        let (k, j, out) = ed.arm_at(&mut assets, centre + DVec2::new(0.0, 16.0)).expect("the side road's arm");
        assert!((out - 0.0).abs() < 1.0);
        assert!(ed.set_arm_sign(k, j, out, Some(ArmSign::Priority)));
        ed.tick(&mut assets, 0.0, false);
        let at = |ed: &Editor| ed.doc.as_ref().unwrap().tiles[&(0, 0)].tile.objects.iter().find(|o| is_own_junction(&o.file)).map(|o| (o.id, o.file.clone())).unwrap();
        let (j, file) = at(&ed);
        assets.object_wait(&file, 5000).expect("the object reads back");
        assert!(ed.set_arm_sign((0, 0), j, 270.0, Some(ArmSign::GiveWay)));
        ed.tick(&mut assets, 0.0, false);
        let (j, file) = at(&ed);
        assets.object_wait(&file, 5000).expect("the object reads back");
        let want = vec![(0.0, ArmSign::Priority, true), (90.0, ArmSign::Priority, false), (270.0, ArmSign::GiveWay, true)];
        assert_eq!(signs_of(&mut ed, &mut assets, centre), want);
        // made again (as when its roads move): the signs are there again
        assert!(ed.remake_junction(j));
        ed.tick(&mut assets, 0.0, false);
        let (j2, file) = at(&ed);
        assert_ne!(j2, j);
        assets.object_wait(&file, 5000).expect("the object reads back");
        assert_eq!(signs_of(&mut ed, &mut assets, centre), want);
        // and each change was one step: undone, the junction is as the main road made it
        ed.undo();
        ed.undo();
        ed.undo();
        let (_, file) = at(&ed);
        assets.object_wait(&file, 5000).expect("the object reads back");
        assert_eq!(signs_of(&mut ed, &mut assets, centre), vec![(0.0, ArmSign::GiveWay, false), (90.0, ArmSign::Priority, false), (270.0, ArmSign::Priority, false)]);
        let _ = std::fs::remove_dir_all(&content);
    }
}
