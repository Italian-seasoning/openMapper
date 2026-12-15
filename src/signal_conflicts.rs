//! Which streams through a signalled crossing must not go at the same time, and whether its
//! light program keeps them apart.
//!
//! A *stream* is a way through the crossing as a line on the ground, with the light it waits
//! at: a vehicle's from its stop line to where it leaves, or the pedestrians' across a
//! carriageway. Two streams *conflict* where their lines cross (crossing), where they end in
//! one lane (merging), or where pedestrians cross a vehicle's way. Some conflicts lights
//! usually let go together because one side gives way: a turn across the oncoming traffic
//! against that traffic (opposing), and a turning vehicle against the pedestrians on the road
//! it turns into - these are *permitted*. Streams coming in by one arm never conflict: they
//! leave the same stop line together.
//!
//! The check then reads the program: two conflicting streams that may go at the same moment
//! (green, or a light that is dark, as openOMSI lets traffic go on both), too little time
//! between one stream's green ending and a conflicting one's starting (the intergreen), and a
//! stream whose light is never green.
//!
//! The streams come from a junction's plan ([`plan_streams`]: drawn on a ring round its
//! middle, the arms where they run out) or from any crossing object's own paths
//! ([`object_streams`]: each path that waits at a light, followed on along the paths it leads
//! into until the next light).

use glam::DVec2;

use crate::crossing_edit::Crossing;
use crate::i18n::tr;
use crate::roads;
use crate::signal_plan::{Plan, Turn};

/// A way through a crossing.
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    /// Its line on the ground, in the way it is driven or walked.
    pub line: Vec<DVec2>,
    /// The streams of one approach leave one stop line (pedestrians: their own each).
    pub approach: usize,
    pub walk: bool,
    pub light: Option<usize>,
    pub title: String,
}

impl Stream {
    fn heading_at_start(&self) -> f64 {
        self.line.windows(2).find(|w| (w[1] - w[0]).length() > 1e-6).map(|w| roads::heading_of(w[1] - w[0])).unwrap_or(0.0)
    }

    fn heading_at_end(&self) -> f64 {
        self.line.windows(2).rev().find(|w| (w[1] - w[0]).length() > 1e-6).map(|w| roads::heading_of(w[1] - w[0])).unwrap_or(0.0)
    }

    /// How far it turns, right positive (degrees).
    fn turn(&self) -> f64 {
        (self.heading_at_end() - self.heading_at_start() + 540.0).rem_euclid(360.0) - 180.0
    }

    fn length(&self) -> f64 {
        self.line.windows(2).map(|w| (w[1] - w[0]).length()).sum()
    }
}

/// How two streams meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Crossing,
    Merging,
    /// A turn across the oncoming traffic against that traffic.
    Opposing,
    Pedestrian,
}

/// Two streams that must not go at the same time, or only with one of them giving way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Conflict {
    pub a: usize,
    pub b: usize,
    pub kind: Kind,
    /// One of them gives way, so lights may let both go.
    pub permitted: bool,
}

/// Something the program does wrong.
#[derive(Debug, Clone, PartialEq)]
pub enum Finding {
    /// Conflicting streams may go at the same time: from `at` s into the cycle, `secs` s of it
    /// in all. `shared`: they wait at one light, so no program can keep them apart.
    Together { a: usize, b: usize, at: f32, secs: f32, shared: bool },
    /// Only `gap` s from stream `a`'s green ending (at `at`) to the conflicting `b`'s
    /// starting, where `need` s are wanted.
    Intergreen { a: usize, b: usize, at: f32, gap: f32, need: f32 },
    /// Stream `a`'s light never lets it go.
    NeverGreen { a: usize },
}

/// Two lines that meet this close to their ends touch rather than cross (m).
const END: f64 = 1.0;
/// Lines that end this close end in one lane (m).
const SAME_LANE: f64 = 1.2;
/// Approaches whose ways in differ by this little from opposite face each other (degrees).
const OPPOSITE: f64 = 35.0;
/// The program is read in steps of this many seconds.
const STEP: f32 = 0.25;
/// The least time from a vehicle stream's green ending to a conflicting one's starting (s).
pub const VEHICLE_CLEARING: f64 = 4.0;
/// How fast pedestrians are taken to clear a crossing (m/s).
const WALK_SPEED: f64 = 1.2;

/// The least time from a stream's green ending to a conflicting one's starting (s): a
/// vehicle's [`VEHICLE_CLEARING`]; pedestrians', the time to walk the crossing less the two
/// seconds traffic takes to reach them, at least as long as a vehicle's.
pub fn clearing(length: f64, walk: bool) -> f64 {
    if walk {
        (length / WALK_SPEED - 2.0).max(VEHICLE_CLEARING)
    } else {
        VEHICLE_CLEARING
    }
}

/// Whether a light in this state lets its traffic go, as openOMSI reads it: green, green and
/// yellow, and dark.
pub fn allows_go(state: i32) -> bool {
    matches!(state, 6..=8) || state >= 12
}

/// Where two lines cross, and how far along each (m): the first such point, none within
/// [`END`] of either line's ends.
fn cross(a: &[DVec2], b: &[DVec2]) -> Option<(DVec2, f64, f64)> {
    let (la, lb) = (line_len(a), line_len(b));
    let mut sa = 0.0;
    for wa in a.windows(2) {
        let (p, r) = (wa[0], wa[1] - wa[0]);
        let mut sb = 0.0;
        for wb in b.windows(2) {
            let (q, s) = (wb[0], wb[1] - wb[0]);
            let rxs = r.perp_dot(s);
            if rxs.abs() > 1e-12 {
                let t = (q - p).perp_dot(s) / rxs;
                let u = (q - p).perp_dot(r) / rxs;
                if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
                    let (da, db) = (sa + r.length() * t, sb + s.length() * u);
                    if da > END && da < la - END && db > END && db < lb - END {
                        return Some((p + r * t, da, db));
                    }
                }
            }
            sb += s.length();
        }
        sa += r.length();
    }
    None
}

fn line_len(l: &[DVec2]) -> f64 {
    l.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

/// Whether two approaches face each other (their ways in nearly opposite).
fn opposite(a: &Stream, b: &Stream) -> bool {
    let d = (a.heading_at_start() - b.heading_at_start() + 540.0).rem_euclid(360.0) - 180.0;
    (d.abs() - 180.0).abs() <= OPPOSITE
}

/// The conflicts between streams.
pub fn conflicts(streams: &[Stream]) -> Vec<Conflict> {
    let mut out = Vec::new();
    for i in 0..streams.len() {
        for j in i + 1..streams.len() {
            let (a, b) = (&streams[i], &streams[j]);
            if a.walk && b.walk || (!a.walk && !b.walk && a.approach == b.approach) {
                continue;
            }
            if a.walk || b.walk {
                let (car, foot) = if a.walk { (b, a) } else { (a, b) };
                let Some((_, along, _)) = cross(&car.line, &foot.line) else { continue };
                // (a turn gives way to the pedestrians on the road it turns into; those it
                // passes before it turns it does not)
                let leaving = along > car.length() * 0.5;
                out.push(Conflict { a: i, b: j, kind: Kind::Pedestrian, permitted: leaving && car.turn().abs() > 30.0 });
                continue;
            }
            let (ea, eb) = (a.line.last().copied().unwrap_or_default(), b.line.last().copied().unwrap_or_default());
            let kind = if (ea - eb).length() <= SAME_LANE {
                Kind::Merging
            } else if cross(&a.line, &b.line).is_some() {
                Kind::Crossing
            } else {
                continue;
            };
            // (between approaches facing each other a turn gives way: one across the oncoming
            // traffic crosses it, and one that does not meets none but the other's turn across)
            let gives_way = opposite(a, b) && (a.turn().abs() > 30.0 || b.turn().abs() > 30.0);
            out.push(Conflict { a: i, b: j, kind: if gives_way { Kind::Opposing } else { kind }, permitted: gives_way });
        }
    }
    out
}

/// Whether each light lets its traffic go, step by step round the cycle.
fn go_table(program: &Crossing) -> Vec<Vec<bool>> {
    let cycle = program.cycle_len();
    let steps = ((cycle / STEP).ceil() as usize).max(1);
    (0..program.lights.len())
        .map(|l| {
            let segs = program.segments(l);
            (0..steps)
                .map(|k| {
                    let t = (k as f32 + 0.5) * cycle / steps as f32;
                    // (a light with no program shows green in openOMSI)
                    segs.iter().find(|s| t >= s.start && t < s.end).map(|s| allows_go(s.state)).unwrap_or(segs.is_empty())
                })
                .collect()
        })
        .collect()
}

/// What the program does wrong with these streams and conflicts: each pair of lights named
/// once for each kind of finding.
pub fn check(program: &Crossing, streams: &[Stream], conflicts: &[Conflict]) -> Vec<Finding> {
    let go = go_table(program);
    let steps = go.first().map(|g| g.len()).unwrap_or(1);
    let dt = program.cycle_len() / steps as f32;
    let mut out = Vec::new();
    let mut named: Vec<(u8, usize, usize)> = Vec::new();
    let mut once = |tag: u8, x: usize, y: usize| {
        if named.contains(&(tag, x, y)) {
            false
        } else {
            named.push((tag, x, y));
            true
        }
    };
    let light = |s: usize| streams[s].light.filter(|l| *l < go.len());
    for s in 0..streams.len() {
        if let Some(l) = light(s) {
            if !go[l].iter().any(|g| *g) && once(0, l, l) {
                out.push(Finding::NeverGreen { a: s });
            }
        }
    }
    for c in conflicts.iter().filter(|c| !c.permitted) {
        let (Some(la), Some(lb)) = (light(c.a), light(c.b)) else { continue };
        let both: Vec<usize> = (0..steps).filter(|k| go[la][*k] && go[lb][*k]).collect();
        if let Some(first) = both.first() {
            let (x, y) = (la.min(lb), la.max(lb));
            if once(1, x, y) {
                out.push(Finding::Together { a: c.a, b: c.b, at: *first as f32 * dt, secs: both.len() as f32 * dt, shared: la == lb });
            }
            continue;
        }
        // the time from one's green ending to the other's starting, both ways round
        for (from, to, sf) in [(la, lb, c.a), (lb, la, c.b)] {
            let need = clearing(streams[sf].length(), streams[sf].walk) as f32;
            for k in 0..steps {
                let prev = (k + steps - 1) % steps;
                if !(go[from][prev] && !go[from][k]) {
                    continue;
                }
                // (on round the cycle until the other goes, unless this one goes again first)
                let mut n = 0;
                while n < steps && !go[to][(k + n) % steps] && !go[from][(k + n) % steps] {
                    n += 1;
                }
                if n < steps && go[to][(k + n) % steps] {
                    let gap = n as f32 * dt;
                    if gap + 0.01 < need && once(2, from, to) {
                        out.push(Finding::Intergreen { a: if from == la { c.a } else { c.b }, b: if from == la { c.b } else { c.a }, at: k as f32 * dt, gap, need });
                    }
                }
            }
        }
    }
    out
}

/// A finding in words.
pub fn describe(f: &Finding, streams: &[Stream]) -> String {
    let t = |i: usize| streams.get(i).map(|s| s.title.clone()).unwrap_or_default();
    match f {
        Finding::Together { a, b, secs, shared: false, .. } => tr("{a} and {b} go at the same time, {s} s a cycle", "{a} и {b} едут одновременно, {s} с за цикл").replace("{a}", &t(*a)).replace("{b}", &t(*b)).replace("{s}", &format!("{secs:.0}")),
        Finding::Together { a, b, shared: true, .. } => tr("{a} and {b} cross on one light", "{a} и {b} пересекаются на одном светофоре").replace("{a}", &t(*a)).replace("{b}", &t(*b)),
        Finding::Intergreen { a, b, gap, need, .. } => tr("Only {s} s from {a} to {b} (at least {n} s)", "Только {s} с от {a} до {b} (нужно не меньше {n} с)").replace("{a}", &t(*a)).replace("{b}", &t(*b)).replace("{s}", &format!("{gap:.1}")).replace("{n}", &format!("{need:.1}")),
        Finding::NeverGreen { a } => tr("{a} is never green", "{a} никогда не горит зелёным").replace("{a}", &t(*a)),
    }
}

/// The lights a finding is about, and the stretch of the cycle it is about (s): what the
/// timeline marks.
pub fn marks(f: &Finding, streams: &[Stream], cycle: f32) -> Vec<(usize, f32, f32)> {
    let light = |i: usize| streams.get(i).and_then(|s| s.light);
    match f {
        Finding::Together { a, b, at, secs, .. } => [light(*a), light(*b)].into_iter().flatten().map(|l| (l, *at, (*at + secs).min(cycle))).collect(),
        Finding::Intergreen { a, b, at, gap, .. } => [light(*a), light(*b)].into_iter().flatten().map(|l| (l, *at, (*at + gap.max(0.5)).min(cycle))).collect(),
        Finding::NeverGreen { a } => light(*a).map(|l| (l, 0.0, cycle)).into_iter().collect(),
    }
}

/// Room round a junction's middle its streams are drawn on (m): the ring the arms end on, the
/// width of a lane, and how far the streams run on beyond the ring.
const RING: f64 = 10.0;
const LANE: f64 = 1.75;
const STUB: f64 = 6.0;

/// A plan's movements as streams, the junction's arms running out along `outs`: each way from
/// the side of its arm traffic comes in on to the side of the other traffic leaves on, the
/// pedestrians across an arm a little out from the ring.
pub fn plan_streams(plan: &Plan, outs: &[f64]) -> Vec<Stream> {
    let side_in = |i: usize| if plan.left_hand { roads::right(outs[i]) } else { -roads::right(outs[i]) };
    let at = |i: usize, r: f64, lateral: DVec2| roads::dir(outs[i]) * r + lateral * LANE;
    let lights = plan.lights_of_movements();
    plan.movements
        .iter()
        .enumerate()
        .filter(|(_, m)| m.from < outs.len() && m.to.is_none_or(|t| t < outs.len()))
        .map(|(n, m)| {
            let line = match (m.turn, m.to) {
                (Turn::Walk, _) | (_, None) => {
                    let (c, r) = (roads::dir(outs[m.from]) * (RING + 3.0), roads::right(outs[m.from]) * (m.length.max(2.0 * LANE + 1.0) / 2.0));
                    vec![c - r, c + r]
                }
                (_, Some(j)) => vec![at(m.from, RING + STUB, side_in(m.from)), at(m.from, RING, side_in(m.from)), at(j, RING, -side_in(j)), at(j, RING + STUB, -side_in(j))],
            };
            Stream { line, approach: m.from, walk: m.turn == Turn::Walk, light: lights[n], title: m.title() }
        })
        .collect()
}

/// A crossing object's own streams: each path that waits at a light, on along the paths it
/// leads into (each way it branches) until a path that waits at another light, or the paths
/// end. Pedestrians' paths are followed along footways, the others along roadways and rails.
pub fn object_streams(c: &Crossing) -> Vec<Stream> {
    // (each path as it is gone along: a path driven against its line is turned round)
    let lines: Vec<Vec<DVec2>> = c.paths.iter().map(|p| {
        let mut l: Vec<DVec2> = p.points(1.0).into_iter().map(|q| q.truncate()).collect();
        if p.direction() == 1 {
            l.reverse();
        }
        l
    }).collect();
    let walk = |i: usize| c.paths[i].kind() == 1;
    let mut out: Vec<Stream> = Vec::new();
    for (i, p) in c.paths.iter().enumerate() {
        let Some(l) = p.light.filter(|l| *l >= 0).map(|l| l as usize) else { continue };
        let name = c.lights.get(l).map(|x| x.name.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("{} {l}", tr("Light", "Светофор")));
        let mut found: Vec<Vec<DVec2>> = Vec::new();
        // (depth first along the paths, each way it branches, a path once on a way)
        let mut todo: Vec<(Vec<usize>, Vec<DVec2>)> = vec![(vec![i], lines[i].clone())];
        while let Some((seen, line)) = todo.pop() {
            if found.len() >= 16 {
                break;
            }
            let end = line.last().copied().unwrap_or_default();
            let next: Vec<usize> = (0..c.paths.len())
                .filter(|q| !seen.contains(q) && walk(*q) == walk(i) && lines[*q].first().is_some_and(|s| (*s - end).length() < 0.3))
                .filter(|q| c.paths[*q].light.is_none_or(|l| l < 0))
                .collect();
            if next.is_empty() || line_len(&line) > 200.0 || seen.len() > 24 {
                found.push(line);
                continue;
            }
            for q in next {
                let mut l = line.clone();
                l.extend(lines[q].iter().skip(1));
                let mut s = seen.clone();
                s.push(q);
                todo.push((s, l));
            }
        }
        for line in found {
            out.push(Stream { line, approach: 0, walk: walk(i), light: Some(l), title: format!("{} {i} ({name})", tr("Path", "Путь")) });
        }
    }
    // (streams starting side by side, the same way, come in by one approach)
    let mut heads: Vec<(DVec2, f64)> = Vec::new();
    for s in &mut out {
        let (p, h) = (s.line.first().copied().unwrap_or_default(), s.heading_at_start());
        let same = heads.iter().position(|(q, g)| (*q - p).length() < 8.0 && ((h - g + 540.0).rem_euclid(360.0) - 180.0).abs() < 30.0);
        s.approach = match same {
            Some(k) => k,
            None => {
                heads.push((p, h));
                heads.len() - 1
            }
        };
    }
    out
}

/// What is wrong with the light program of the object file at `path`, in words: nothing when
/// it has no lights. For the map check.
pub fn file_findings(path: &std::path::Path) -> Vec<String> {
    let Ok(bytes) = std::fs::read(path) else { return Vec::new() };
    let text = omsi_cfg::decode_text(&bytes);
    if !text.to_lowercase().contains("[traffic_light]") {
        return Vec::new();
    }
    let sheet = crate::crossing_edit::Sheet::parse(&text);
    let streams = object_streams(&sheet.crossing);
    let found = check(&sheet.crossing, &streams, &conflicts(&streams));
    found.iter().map(|f| describe(f, &streams)).collect()
}

#[cfg(test)]
mod tests;
