//! Hand-made street networks for the junction stage's tests: every shape of junction the
//! layout has to handle, built in one place (shared with the check against the app's own
//! junction plan).
#![allow(dead_code)]

use openmapper_roadnet::geom::{self, V2};
use openmapper_roadnet::input::{Input, Point, Region};
use openmapper_roadnet::section::{Markings, Median, Section, Side, Surface};
use openmapper_roadnet::streets::{Merge, Ring, SNode, Sidewalk, Street, StreetNet};
use openmapper_roadnet::topo::Kind;

/// A network being made: nodes by point, streets between them.
#[derive(Default)]
pub struct Net {
    pub net: StreetNet,
    pub sections: Vec<Section>,
    pub input: Input,
}

pub fn v(x: f64, y: f64) -> V2 {
    V2::new(x, y)
}

/// A point `d` metres from `p` along heading `h`.
pub fn out(p: V2, h: f64, d: f64) -> V2 {
    p + geom::dir(h) * d
}

/// The usual section of a kind (2+2 lanes on main roads, 1+1 on streets, a yard's drive).
pub fn section_of(kind: Kind) -> Section {
    let side = |sidewalk: f64, verge: f64| Side { shoulder: 0.0, kerb: 0.15, verge, verge_surface: Surface::Grass, sidewalk, sidewalk_surface: Surface::PavingStones };
    let (lanes, w, sw, verge) = match kind.class() {
        0 => (2, 3.5, 3.5, 1.5),
        1 => (1, 3.25, 2.25, 0.0),
        _ => (1, 2.75, 0.0, 0.0),
    };
    Section { lanes_fwd: lanes, lanes_back: lanes, lane_width: w, median: Median::None, median_width: 0.0, sides: [side(sw, verge), side(sw, verge)], surface: Surface::Asphalt, markings: Markings::default(), style: format!("{kind:?}") }
}

impl Net {
    pub fn new() -> Net {
        Net { input: Input { region: Region::CentralEurope, seed: 7, ..Default::default() }, ..Default::default() }
    }

    /// A node at `p` (the same node when one is already there).
    pub fn node(&mut self, p: V2) -> usize {
        if let Some(i) = self.net.nodes.iter().position(|n| (n.at - p).length() < 1e-6) {
            return i;
        }
        self.net.nodes.push(SNode { at: p, graph: vec![self.net.nodes.len()], ..Default::default() });
        self.net.nodes.len() - 1
    }

    /// A street along `pts` (its ends made nodes).
    pub fn street(&mut self, pts: &[V2], kind: Kind) -> usize {
        let sec = section_of(kind);
        self.street_with(pts, kind, sec)
    }

    pub fn street_with(&mut self, pts: &[V2], kind: Kind, sec: Section) -> usize {
        let from = self.node(pts[0]);
        let to = self.node(*pts.last().unwrap());
        let id = self.net.streets.len();
        self.net.streets.push(Street {
            from,
            to,
            axis: pts.to_vec(),
            kind,
            link: false,
            oneway: sec.lanes_back == 0,
            divided: (sec.median_width > 0.0).then_some(sec.median_width + sec.lane_width * sec.lanes_fwd as f64),
            lanes: None,
            width: None,
            sidewalk: [Sidewalk::Unknown; 2],
            ring: None,
            layer: 0,
            bridge: false,
            tunnel: false,
            lit: None,
            surface: "asphalt".into(),
            maxspeed: None,
            name: format!("street {id}"),
            ways: vec![id as i64 + 1],
            tags: Default::default(),
        });
        self.sections.push(sec);
        id
    }

    /// A straight street from `p` out along heading `h` for `len` m (with a node every 10 m,
    /// jittered a little as OSM's are).
    pub fn arm(&mut self, p: V2, h: f64, len: f64, kind: Kind) -> usize {
        let n = (len / 10.0).ceil().max(1.0) as usize;
        let pts: Vec<V2> = (0..=n).map(|k| {
            let q = out(p, h, len * k as f64 / n as f64);
            if k == 0 || k == n { q } else { q + geom::right(h) * (0.3 * ((k * 7 % 5) as f64 - 2.0) / 2.0) }
        }).collect();
        self.street(&pts, kind)
    }

    pub fn signals_at(&mut self, p: V2) {
        self.input.points.push(Point { id: 900 + self.input.points.len() as i64, at: p, tags: [("highway".to_string(), "traffic_signals".to_string())].into_iter().collect() });
    }

    pub fn crossing_at(&mut self, p: V2) {
        self.input.points.push(Point { id: 800 + self.input.points.len() as i64, at: p, tags: [("highway".to_string(), "crossing".to_string())].into_iter().collect() });
    }
}

/// A main road east–west through a street running south from it.
pub fn t_junction() -> Net {
    let mut n = Net::new();
    let c = v(0.0, 0.0);
    n.arm(c, 90.0, 120.0, Kind::Secondary);
    n.arm(c, 270.0, 120.0, Kind::Secondary);
    n.arm(c, 183.0, 100.0, Kind::Residential);
    n
}

/// Two streets crossing at a slant (70°), signals by the node.
pub fn skewed_x() -> Net {
    let mut n = Net::new();
    let c = v(0.0, 0.0);
    n.arm(c, 2.0, 100.0, Kind::Primary);
    n.arm(c, 181.0, 100.0, Kind::Primary);
    n.arm(c, 72.0, 100.0, Kind::Tertiary);
    n.arm(c, 250.0, 100.0, Kind::Tertiary);
    n.signals_at(v(6.0, 5.0));
    n
}

/// Five streets meeting at a star.
pub fn star5() -> Net {
    let mut n = Net::new();
    let c = v(0.0, 0.0);
    for (h, k) in [(0.0, Kind::Residential), (75.0, Kind::Residential), (140.0, Kind::Tertiary), (215.0, Kind::Residential), (290.0, Kind::Service)] {
        n.arm(c, h, 90.0, k);
    }
    n
}

/// A main road north–south with two side streets 10 m apart (`same_side`: both east, else
/// one east one west): they must be one junction.
pub fn two_ts(same_side: bool) -> Net {
    let mut n = Net::new();
    let (a, b) = (v(0.0, 5.0), v(0.0, -5.0));
    n.arm(a, 0.0, 100.0, Kind::Secondary);
    n.street(&[a, b], Kind::Secondary);
    n.arm(b, 180.0, 100.0, Kind::Secondary);
    n.arm(a, 90.0, 80.0, Kind::Residential);
    n.arm(b, if same_side { 90.0 } else { 270.0 }, 80.0, Kind::Residential);
    n
}

/// A divided avenue (two carriageways of two lanes, a 4 m grass median) east–west crossed
/// by a street, with lights and a crossing on the avenue.
pub fn divided_cross() -> Net {
    let mut n = Net::new();
    let c = v(0.0, 0.0);
    let mut av = section_of(Kind::Primary);
    av.median = Median::Grass;
    av.median_width = 4.0;
    for h in [90.0, 270.0] {
        let pts = [c, out(c, h, 60.0), out(c, h, 150.0)];
        n.street_with(&pts, Kind::Primary, av.clone());
    }
    n.arm(c, 0.0, 100.0, Kind::Residential);
    n.arm(c, 178.0, 100.0, Kind::Residential);
    n.signals_at(v(-8.0, 8.0));
    n.crossing_at(v(18.0, 0.0));
    n
}

/// A roundabout of axis radius `r` with arms at `headings` (each street's last stretch
/// straight to the centre from the ring's outer edge, as `streets` makes them); `skew`
/// turns the streets' outer parts (they come in at a slant, then run at the centre).
pub fn roundabout(r: f64, headings: &[f64], skew: f64) -> Net {
    let mut n = Net::new();
    let c = v(0.0, 0.0);
    let node = n.node(c);
    n.net.rings.push(Ring { centre: c, radius: r, lanes: 1, kind: Kind::Tertiary, node, ways: vec![99] });
    // (the ring's own streets: two halves)
    let half = |a: f64, b: f64| -> Vec<V2> { (0..=12).map(|k| c + geom::dir(a + (b - a) * k as f64 / 12.0) * r).collect() };
    for (a, b) in [(0.0, 180.0), (180.0, 360.0)] {
        let pts = half(a, b);
        let s = n.street(&pts, Kind::Tertiary);
        n.net.streets[s].ring = Some(0);
        n.net.streets[s].oneway = true;
    }
    let edge = r + 3.25 + 2.0;
    for (i, &h) in headings.iter().enumerate() {
        let p = out(c, h, edge);
        let kind = if i % 2 == 0 { Kind::Secondary } else { Kind::Residential };
        let far = out(p, h + skew, 90.0);
        let pts = [c, p, out(p, h + skew, 30.0), out(p, h + skew, 60.0), far];
        n.street(&pts, kind);
    }
    n
}

/// A slip road diverging from a trunk road at 15° (to the right), the trunk running north.
pub fn slip_merge() -> Net {
    let mut n = Net::new();
    let c = v(0.0, 0.0);
    let mut main = section_of(Kind::Trunk);
    main.sides = [Side::default(), Side::default()];
    main.lanes_back = 0;
    main.lanes_fwd = 2;
    let mut ramp = section_of(Kind::Trunk);
    ramp.sides = [Side::default(), Side::default()];
    ramp.lanes_back = 0;
    ramp.lanes_fwd = 1;
    let a = n.street_with(&[out(c, 180.0, 150.0), out(c, 180.0, 70.0), c], Kind::Trunk, main.clone());
    let b = n.street_with(&[c, out(c, 0.0, 80.0), out(c, 0.0, 150.0)], Kind::Trunk, main);
    let r = n.street_with(&[c, out(c, 15.0, 40.0), out(c, 15.0, 40.0) + V2::new(30.0, 25.0)], Kind::Trunk, ramp);
    n.net.streets[r].link = true;
    let node = n.node(c);
    n.net.merges.push(Merge { node, main_in: a, main_out: b, ramp: r, diverge: true });
    n
}

/// A street with a dead end, joined at a bend to another street, off a T.
pub fn dead_end_and_bend() -> Net {
    let mut n = Net::new();
    let c = v(0.0, 0.0);
    n.arm(c, 90.0, 100.0, Kind::Residential);
    n.arm(c, 270.0, 100.0, Kind::Residential);
    // (south: 50 m, a node of two at a bend, 40 m on to a dead end)
    let bend = out(c, 180.0, 50.0);
    n.street(&[c, out(c, 180.0, 25.0), bend], Kind::Residential);
    n.street(&[bend, out(bend, 150.0, 20.0), out(bend, 150.0, 40.0)], Kind::Service);
    n
}

/// A wide road east–west with a branch forking off west at 22° to a pair of side streets
/// too far off to be one junction with it: the fork's plate would take the whole branch, so
/// it parts as a Y.
pub fn fork() -> Net {
    let mut n = Net::new();
    let c = v(0.0, 0.0);
    n.arm(c, 90.0, 100.0, Kind::Primary);
    n.arm(c, 270.0, 100.0, Kind::Primary);
    let d = out(c, 248.0, FORK_BRANCH);
    let e = out(d, 248.0, 14.0);
    let f = out(e, 248.0, 14.0);
    n.street(&[c, out(c, 248.0, FORK_BRANCH / 2.0), d], Kind::Primary);
    n.street(&[d, e], Kind::Primary);
    n.street(&[e, f], Kind::Primary);
    n.arm(f, 248.0, 80.0, Kind::Primary);
    n.arm(d, 158.0, 80.0, Kind::Residential);
    n.arm(e, 338.0, 80.0, Kind::Residential);
    n.arm(f, 158.0, 80.0, Kind::Residential);
    n
}

/// The fork's branch (m).
pub const FORK_BRANCH: f64 = 50.0;

/// Every scenario by name.
pub fn all() -> Vec<(&'static str, Net)> {
    vec![
        ("t", t_junction()),
        ("skewed_x", skewed_x()),
        ("star5", star5()),
        ("two_ts_opposite", two_ts(false)),
        ("two_ts_same", two_ts(true)),
        ("divided", divided_cross()),
        ("roundabout", roundabout(14.0, &[0.0, 90.0, 180.0, 270.0], 0.0)),
        ("roundabout_skewed", roundabout(18.0, &[10.0, 60.0, 170.0, 250.0, 290.0], 25.0)),
        ("merge", slip_merge()),
        ("dead_end", dead_end_and_bend()),
        ("fork", fork()),
    ]
}
