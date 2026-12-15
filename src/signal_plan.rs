//! Signal plans for openMapper's junctions: which streams through a junction go together, in
//! which order, and for how long. A junction's arms and the ways through them (every lane to
//! every other arm, or the ways chosen by hand: see [`crate::junction::Link`]) are its
//! *movements*; a plan puts them into *groups*, one traffic light each (a group of the main
//! road, of the side roads, a protected turn with its own arrow head, the pedestrians on a
//! zebra crossing), and the groups into *stages* that follow one another round the cycle.
//! Between two stages the groups stopping show yellow, then every light is red for a moment
//! (all red), then the groups starting show red and yellow: the times of all three, and each
//! stage's green, are the plan's.
//!
//! A plan is kept in the junction's options as its template and its times only (see
//! [`Choice`]): the groups are worked out again from the arms whenever the plate is made, so a
//! road moved a little keeps its plan. [`propose`] picks the template that fits a junction.

use std::fmt::Write as _;

use omsi_scenery::{TrafficLight, TrafficLightPhase};

use crate::crossing_edit::Crossing;
use crate::i18n::tr;
use crate::roads;

/// The phase states a plan writes (the game's own codes: see `aspect_name` in the crossing
/// editor).
pub const RED: i32 = 0;
pub const RED_YELLOW: i32 = 3;
pub const GREEN: i32 = 6;
pub const YELLOW: i32 = 9;

/// The ready-made plans.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Template {
    /// The main road, then the side roads; the turns give way to what they cross.
    TwoPhase,
    /// The main road straight on, then its turns across the oncoming traffic on an arrow of
    /// their own, then the side roads.
    ProtectedTurn,
    /// A T junction: the main road both ways, then the arm turning into the side road with its
    /// straight on, then the side road.
    TeeThree,
    /// A pedestrian crossing that turns red for the vehicles only when somebody asks: the
    /// vehicles are held green until then.
    OnRequest,
}

impl Template {
    pub const ALL: [Template; 4] = [Template::TwoPhase, Template::ProtectedTurn, Template::TeeThree, Template::OnRequest];

    /// The word the options line keeps it by.
    fn word(self) -> &'static str {
        match self {
            Template::TwoPhase => "two",
            Template::ProtectedTurn => "turn",
            Template::TeeThree => "tee",
            Template::OnRequest => "request",
        }
    }

    fn from_word(w: &str) -> Option<Template> {
        Template::ALL.into_iter().find(|t| t.word() == w)
    }

    pub fn name(self) -> &'static str {
        match self {
            Template::TwoPhase => tr("Two phases", "Две фазы"),
            Template::ProtectedTurn => tr("Two phases and a turning phase", "Две фазы и фаза поворота"),
            Template::TeeThree => tr("Three phases (T junction)", "Три фазы (Т-образный перекрёсток)"),
            Template::OnRequest => tr("Crossing on request", "Переход по вызову"),
        }
    }

    /// Whether it can be laid on this junction.
    pub fn fits(self, l: &Layout) -> bool {
        let n = l.outs.len();
        match self {
            Template::TwoPhase => n >= 3,
            Template::ProtectedTurn => n >= 3 && main_turns(l).next().is_some(),
            Template::TeeThree => n == 3 && tee(l).is_some(),
            Template::OnRequest => !l.walks.is_empty(),
        }
    }
}

/// The times of a plan (s).
#[derive(Debug, Clone, PartialEq)]
pub struct Times {
    /// Each stage's green, in order.
    pub greens: Vec<f64>,
    pub yellow: f64,
    pub all_red: f64,
    pub red_yellow: f64,
}

impl Times {
    /// From the end of one stage's green to the start of the next one's.
    pub fn between(&self) -> f64 {
        self.yellow + self.all_red + self.red_yellow
    }
}

/// What a junction's options keep of its plan: the template and the times.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub template: Template,
    pub times: Times,
}

impl Choice {
    /// The options line's word: `plan=two/3/2/2/30,20` (template, yellow, all red,
    /// red-yellow, the greens).
    pub fn words(&self) -> String {
        let t = &self.times;
        let g: Vec<String> = t.greens.iter().map(|g| num(*g)).collect();
        format!(" plan={}/{}/{}/{}/{}", self.template.word(), num(t.yellow), num(t.all_red), num(t.red_yellow), g.join(","))
    }

    /// The choice an options line's `plan=` names.
    pub fn read(v: &str) -> Option<Choice> {
        let mut it = v.split('/');
        let template = Template::from_word(it.next()?)?;
        let mut n = || it.next().and_then(|x| x.parse::<f64>().ok());
        let (yellow, all_red, red_yellow) = (n()?, n()?, n()?);
        let greens = it.next().map(|g| g.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default();
        Some(Choice { template, times: Times { greens, yellow, all_red, red_yellow } })
    }
}

fn num(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r:.1}") }
}

/// A junction as a plan sees it.
#[derive(Debug, Clone, Default)]
pub struct Layout {
    /// The arms' headings out of the junction (degrees).
    pub outs: Vec<f64>,
    /// The ways chosen by hand (arm in, lane in counted from the right, arm out); None: every
    /// lane to every other arm, as the junction joins them itself.
    pub ways: Option<Vec<(usize, usize, usize)>>,
    /// The arms with a zebra crossing, and how long each crossing is (m).
    pub walks: Vec<(usize, f64)>,
    pub left_hand: bool,
}

/// Which way a movement turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    Straight,
    Right,
    Left,
    /// Pedestrians crossing an arm.
    Walk,
}

/// One stream through the junction: from an arm to another, or across an arm on foot.
#[derive(Debug, Clone, PartialEq)]
pub struct Movement {
    pub from: usize,
    /// The arm it leaves by (none for pedestrians).
    pub to: Option<usize>,
    pub turn: Turn,
    /// It has a lane of its own coming in (no other movement leaves from that lane).
    pub own_lane: bool,
    /// A crossing's length (pedestrians).
    pub length: f64,
}

impl Movement {
    /// It turns across the oncoming traffic (left where traffic keeps right).
    pub fn across(&self, left_hand: bool) -> bool {
        matches!((self.turn, left_hand), (Turn::Left, false) | (Turn::Right, true))
    }

    /// Its name in the interface (arms counted from 1).
    pub fn title(&self) -> String {
        match (self.turn, self.to) {
            (Turn::Walk, _) | (_, None) => tr("Walk across road {}", "Пешеходы через дорогу {}").replacen("{}", &(self.from + 1).to_string(), 1),
            (_, Some(to)) => format!("{} {} → {}", tr("Road", "Дорога"), self.from + 1, to + 1),
        }
    }
}

/// The turn from heading `from` to heading `to`, right positive (degrees).
fn signed_turn(from: f64, to: f64) -> f64 {
    (to - from + 540.0).rem_euclid(360.0) - 180.0
}

/// The movements through a junction: every way in (a pair of arms once, whatever lanes it
/// takes), then the pedestrians on each zebra crossing.
pub fn movements(l: &Layout) -> Vec<Movement> {
    let n = l.outs.len();
    let mut out = Vec::new();
    let turn_of = |i: usize, j: usize| {
        let t = signed_turn(roads::norm_deg(l.outs[i] + 180.0), l.outs[j]);
        (t.abs() <= 150.0).then_some(if t > 30.0 { Turn::Right } else if t < -30.0 { Turn::Left } else { Turn::Straight })
    };
    for i in 0..n {
        for j in (0..n).filter(|j| *j != i) {
            let own = match &l.ways {
                Some(w) => {
                    if !w.iter().any(|x| x.0 == i && x.2 == j) {
                        continue;
                    }
                    // (a lane of its own: none of the lanes it leaves from leads anywhere else)
                    let lanes: Vec<usize> = w.iter().filter(|x| x.0 == i && x.2 == j).map(|x| x.1).collect();
                    !w.iter().any(|x| x.0 == i && x.2 != j && lanes.contains(&x.1))
                }
                None => false,
            };
            // (a way chosen by hand is taken whichever way it turns; the junction's own leave
            // out the turns back)
            let turn = match (turn_of(i, j), &l.ways) {
                (Some(t), _) => t,
                (None, Some(_)) => if l.left_hand { Turn::Right } else { Turn::Left },
                (None, None) => continue,
            };
            out.push(Movement { from: i, to: Some(j), turn, own_lane: own, length: 0.0 });
        }
    }
    for (a, len) in &l.walks {
        out.push(Movement { from: *a, to: None, turn: Turn::Walk, own_lane: false, length: *len });
    }
    out
}

/// The two arms most nearly in line (the main road through the junction).
pub fn main_road(outs: &[f64]) -> (usize, usize) {
    let mut best = (0, 1, -1.0);
    for i in 0..outs.len() {
        for j in i + 1..outs.len() {
            let d = (roads::norm_deg(outs[i] - outs[j] + 180.0) - 180.0).abs();
            if d > best.2 {
                best = (i, j, d);
            }
        }
    }
    (best.0, best.1)
}

/// The main road's movements turning across the oncoming traffic.
fn main_turns(l: &Layout) -> impl Iterator<Item = Movement> + '_ {
    let (a, b) = main_road(&l.outs);
    movements(l).into_iter().filter(move |m| (m.from == a || m.from == b) && m.across(l.left_hand))
}

/// A T junction's arms: (the main arm whose turn into the side road crosses the oncoming
/// traffic, the other main arm, the side road).
fn tee(l: &Layout) -> Option<(usize, usize, usize)> {
    if l.outs.len() != 3 {
        return None;
    }
    let (a, b) = main_road(&l.outs);
    let s = (0..3).find(|i| *i != a && *i != b)?;
    let m = movements(l);
    let across = |x: usize| m.iter().any(|v| v.from == x && v.to == Some(s) && v.across(l.left_hand));
    if across(a) {
        Some((a, b, s))
    } else if across(b) {
        Some((b, a, s))
    } else {
        None
    }
}

/// What a group's light is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKind {
    Vehicles,
    /// A protected turn: its head shows an arrow.
    Turn,
    Walk,
}

/// The movements one light lets go.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// As the light is named in the object file (English, as OMSI's own files name them).
    pub name: String,
    pub kind: GroupKind,
    pub movements: Vec<usize>,
}

impl Group {
    /// Its name in the interface (a group for one arm with the arm's number after it).
    pub fn title(&self) -> String {
        let (head, arm) = match self.name.rsplit_once(' ') {
            Some((h, n)) if n.parse::<usize>().is_ok() => (h, Some(n)),
            _ => (self.name.as_str(), None),
        };
        let t = match head {
            "Main road" => tr("Main road", "Главная дорога"),
            "Main road, turning" => tr("Main road, turning", "Главная дорога, поворот"),
            "Side roads" => tr("Side roads", "Второстепенные дороги"),
            "Vehicles" => tr("Vehicles", "Транспорт"),
            "Pedestrians" => tr("Pedestrians", "Пешеходы"),
            _ => return self.name.clone(),
        };
        match arm {
            Some(n) => format!("{t} {n}"),
            None => t.to_string(),
        }
    }
}

/// A plan laid on a junction.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub template: Template,
    pub movements: Vec<Movement>,
    /// One light each, in the order the object file names them.
    pub groups: Vec<Group>,
    /// The groups green in each stage.
    pub stages: Vec<Vec<usize>>,
    pub times: Times,
    /// The cycle holds in a stage until the light named asks: (light, stage).
    pub hold: Option<(usize, usize)>,
    pub left_hand: bool,
}

/// The green stage `k` gets when the times name none (s): the first stage's 30, a stage of
/// vehicles 20, a turning phase 10, the pedestrians alone 12.
fn default_green(k: usize, groups: &[Group], stage: &[usize]) -> f64 {
    let has = |kind: GroupKind| stage.iter().any(|g| groups[*g].kind == kind);
    if k == 0 {
        30.0
    } else if has(GroupKind::Vehicles) {
        20.0
    } else if has(GroupKind::Turn) {
        10.0
    } else {
        12.0
    }
}

/// The plan `c` lays on junction `l` (a template that does not fit: two phases, or a crossing
/// on request where there are only two arms). None where no plan fits at all.
pub fn build(c: &Choice, l: &Layout) -> Option<Plan> {
    let template = if c.template.fits(l) {
        c.template
    } else if Template::TwoPhase.fits(l) {
        Template::TwoPhase
    } else if Template::OnRequest.fits(l) {
        Template::OnRequest
    } else {
        return None;
    };
    let ms = movements(l);
    let left_hand = l.left_hand;
    let (a, b) = main_road(&l.outs);
    let on_main = |x: usize| x == a || x == b;
    let pick = |f: &dyn Fn(&Movement) -> bool| -> Vec<usize> { (0..ms.len()).filter(|i| f(&ms[*i])).collect() };
    let group = |name: &str, kind, movements: Vec<usize>| Group { name: name.to_string(), kind, movements };
    // (pedestrians crossing an arm: one light each, green while the traffic beside them goes)
    let walk_group = |arm: usize| group(&format!("Pedestrians {}", arm + 1), GroupKind::Walk, pick(&|m| m.turn == Turn::Walk && m.from == arm));
    let walk_arms: Vec<usize> = l.walks.iter().map(|w| w.0).collect();
    let mut groups: Vec<Group> = Vec::new();
    let mut stages: Vec<Vec<usize>> = Vec::new();
    let mut hold = None;
    let add = |groups: &mut Vec<Group>, g: Group| {
        groups.push(g);
        groups.len() - 1
    };
    match template {
        Template::TwoPhase | Template::ProtectedTurn => {
            let turn = template == Template::ProtectedTurn;
            let main = add(&mut groups, group("Main road", GroupKind::Vehicles, pick(&|m| m.turn != Turn::Walk && on_main(m.from) && !(turn && m.across(left_hand)))));
            let turning = turn.then(|| add(&mut groups, group("Main road, turning", GroupKind::Turn, pick(&|m| m.turn != Turn::Walk && on_main(m.from) && m.across(left_hand)))));
            let side = add(&mut groups, group("Side roads", GroupKind::Vehicles, pick(&|m| m.turn != Turn::Walk && !on_main(m.from))));
            let mut first = vec![main];
            let mut last = vec![side];
            for w in &walk_arms {
                let g = add(&mut groups, walk_group(*w));
                // (across the main road while the side roads go, across a side road while the
                // main road goes)
                if on_main(*w) { last.push(g) } else { first.push(g) }
            }
            stages.push(first);
            if let Some(t) = turning {
                stages.push(vec![t]);
            }
            stages.push(last);
        }
        Template::TeeThree => {
            let (x, y, s) = tee(l)?;
            let from_y = add(&mut groups, group("Main road", GroupKind::Vehicles, pick(&|m| m.turn != Turn::Walk && m.from == y)));
            let x_on = add(&mut groups, group(&format!("Main road {}", x + 1), GroupKind::Vehicles, pick(&|m| m.turn != Turn::Walk && m.from == x && m.to != Some(s))));
            let x_turn = add(&mut groups, group("Main road, turning", GroupKind::Turn, pick(&|m| m.turn != Turn::Walk && m.from == x && m.to == Some(s))));
            let side = add(&mut groups, group("Side roads", GroupKind::Vehicles, pick(&|m| m.turn != Turn::Walk && m.from == s)));
            let mut first = vec![from_y, x_on];
            let mut last = vec![side];
            for w in &walk_arms {
                let g = add(&mut groups, walk_group(*w));
                if *w == s { first.push(g) } else { last.push(g) }
            }
            stages.push(first);
            stages.push(vec![x_on, x_turn]);
            stages.push(last);
        }
        Template::OnRequest => {
            let cars = add(&mut groups, group("Vehicles", GroupKind::Vehicles, pick(&|m| m.turn != Turn::Walk)));
            let walk = add(&mut groups, group("Pedestrians", GroupKind::Walk, pick(&|m| m.turn == Turn::Walk)));
            stages.push(vec![cars]);
            stages.push(vec![walk]);
            hold = Some((walk, 0));
        }
    }
    // (a group with nothing to let go has no light: a side road with no way in, a T without
    // its turn)
    let keep: Vec<bool> = groups.iter().map(|g| !g.movements.is_empty()).collect();
    let renum: Vec<Option<usize>> = keep.iter().scan(0, |n, k| Some(k.then(|| { *n += 1; *n - 1 }))).collect();
    let groups: Vec<Group> = groups.into_iter().zip(&keep).filter(|(_, k)| **k).map(|(g, _)| g).collect();
    let stages: Vec<Vec<usize>> = stages.into_iter().map(|s| s.into_iter().filter_map(|g| renum[g]).collect::<Vec<_>>()).filter(|s| !s.is_empty()).collect();
    let hold = hold.and_then(|(g, s)| Some((renum[g]?, s)));
    if groups.is_empty() || stages.is_empty() {
        return None;
    }
    let mut times = c.times.clone();
    times.greens = (0..stages.len()).map(|k| times.greens.get(k).copied().unwrap_or_else(|| default_green(k, &groups, &stages[k])).max(1.0)).collect();
    Some(Plan { template, movements: ms, groups, stages, times, hold, left_hand })
}

/// The plan that fits a junction best, with times it passes the check with: a crossing on
/// request where there are only two arms; a T's three phases where the turn into its side road
/// has a lane of its own; a turning phase where a main road's turn has one; else two phases.
pub fn propose(l: &Layout) -> Option<Choice> {
    let own_turn = main_turns(l).any(|m| m.own_lane);
    let template = if l.outs.len() < 3 {
        Template::OnRequest
    } else if Template::TeeThree.fits(l) && tee(l).is_some_and(|(x, _, s)| movements(l).iter().any(|m| m.from == x && m.to == Some(s) && m.own_lane)) {
        Template::TeeThree
    } else if own_turn {
        Template::ProtectedTurn
    } else {
        Template::TwoPhase
    };
    let mut c = Choice { template, times: Times { greens: Vec::new(), yellow: 3.0, all_red: 2.0, red_yellow: 2.0 } };
    let plan = build(&c, l)?;
    c.template = plan.template;
    c.times.greens = plan.times.greens.clone();
    // (all red long enough for the pedestrians on the longest crossing to clear it)
    let walk = plan.movements.iter().filter(|m| m.turn == Turn::Walk).map(|m| crate::signal_conflicts::clearing(m.length, true)).fold(0.0, f64::max);
    c.times.all_red = c.times.all_red.max((walk - c.times.yellow - c.times.red_yellow).ceil());
    Some(c)
}

impl Plan {
    /// The light the movement from arm `from` to arm `to` waits at.
    pub fn light_of(&self, from: usize, to: usize) -> Option<usize> {
        let m = self.movements.iter().position(|m| m.from == from && m.to == Some(to))?;
        self.groups.iter().position(|g| g.movements.contains(&m))
    }

    /// The light of the pedestrians crossing arm `arm`.
    pub fn walk_light(&self, arm: usize) -> Option<usize> {
        let m = self.movements.iter().position(|m| m.turn == Turn::Walk && m.from == arm)?;
        self.groups.iter().position(|g| g.movements.contains(&m))
    }

    /// The light each movement waits at.
    pub fn lights_of_movements(&self) -> Vec<Option<usize>> {
        (0..self.movements.len()).map(|m| self.groups.iter().position(|g| g.movements.contains(&m))).collect()
    }

    /// The vehicle groups with traffic coming in by arm `arm`.
    pub fn groups_at(&self, arm: usize) -> Vec<usize> {
        (0..self.groups.len()).filter(|g| self.groups[*g].kind != GroupKind::Walk && self.groups[*g].movements.iter().any(|m| self.movements[*m].from == arm)).collect()
    }

    /// Where each stage's green starts in the cycle, and the cycle (s).
    pub fn stage_starts(&self) -> (Vec<f64>, f64) {
        let mut t = 0.0;
        let mut starts = Vec::new();
        for g in &self.times.greens {
            starts.push(t);
            t += g + self.times.between();
        }
        (starts, t)
    }

    /// The program of the plan, as the crossing editor reads one: a light per group, its
    /// phases round the cycle, and the hold of a crossing on request.
    pub fn program(&self) -> Crossing {
        let t = &self.times;
        let n = self.stages.len();
        let mut lights = Vec::new();
        for (gi, g) in self.groups.iter().enumerate() {
            let walk = g.kind == GroupKind::Walk;
            let mut phases: Vec<(i32, f64)> = Vec::new();
            for k in 0..n {
                let on = self.stages[k].contains(&gi);
                let next = self.stages[(k + 1) % n].contains(&gi);
                phases.push((if on { GREEN } else { RED }, t.greens[k]));
                match (on, next) {
                    (true, true) => phases.push((GREEN, t.between())),
                    (true, false) if !walk => {
                        phases.push((YELLOW, t.yellow));
                        phases.push((RED, t.all_red + t.red_yellow));
                    }
                    (false, true) if !walk => {
                        phases.push((RED, t.yellow + t.all_red));
                        phases.push((RED_YELLOW, t.red_yellow));
                    }
                    _ => phases.push((RED, t.between())),
                }
            }
            // (one phase of a state where it runs on, none of no length)
            let mut merged: Vec<(i32, f64)> = Vec::new();
            for (s, d) in phases.into_iter().filter(|p| p.1 > 1e-6) {
                match merged.last_mut() {
                    Some(last) if last.0 == s => last.1 += d,
                    _ => merged.push((s, d)),
                }
            }
            lights.push(TrafficLight { name: g.name.clone(), phases: merged.into_iter().map(|(state, d)| TrafficLightPhase { state, duration: d as f32 }).collect(), approach_dist: None });
        }
        let (starts, cycle) = self.stage_starts();
        // (a crossing on request: the clock stops a few seconds before the vehicles' green ends
        // while nobody asks at the pedestrians' light)
        let stops = self.hold.map(|(light, stage)| [light as f32, (starts[stage] + (t.greens[stage] - 3.0).max(1.0)) as f32, 1.0]).into_iter().collect();
        Crossing { lights, cycle: Some(cycle as f32), stops, ..Default::default() }
    }

    /// The program as it goes into a junction's object file.
    pub fn program_text(&self) -> String {
        let c = self.program();
        let mut t = format!("[traffic_lights_group]\n{}\n\n", num(c.cycle.unwrap_or(0.0) as f64));
        for l in &c.lights {
            let _ = write!(t, "[traffic_light]\n{}\n\n", l.name);
            for p in &l.phases {
                let _ = write!(t, "[phase]\n{}\n{}\n\n", p.state, num(p.duration as f64));
            }
        }
        for s in &c.stops {
            let _ = write!(t, "[traffic_light_stop]\n{}\n{}\n{}\n\n", s[0], num(s[1] as f64), s[2]);
        }
        t
    }

    /// Each stage in words: the groups it lets go.
    pub fn stage_titles(&self) -> Vec<String> {
        self.stages.iter().map(|s| s.iter().map(|g| self.groups[*g].title()).collect::<Vec<_>>().join(", ")).collect()
    }
}

#[cfg(test)]
mod tests;
