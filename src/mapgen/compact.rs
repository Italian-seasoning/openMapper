//! Resolve short slip roads around one intersection before fitting independent
//! junctions. A chain of short streets alone is not a junction.
use crate::street_model::{Network, union_root};
use glam::DVec2;
use std::collections::{BTreeMap, HashMap};

pub(super) fn compact(
    net: &mut Network,
    protected: &std::collections::HashSet<i64>,
    origins: &mut Vec<(usize, DVec2)>,
) -> usize {
    let mut degree = vec![0; net.nodes.len()];
    let mut blocked = vec![false; net.nodes.len()];
    let mut lengths = Vec::new();
    for s in &net.streets {
        lengths.push(s.axis.windows(2).map(|p| p[0].distance(p[1])).sum::<f64>());
        let keep = s.ring || s.ways.iter().any(|id| protected.contains(id));
        for n in s.ends {
            degree[n] += 1;
            blocked[n] |= keep;
        }
    }
    let mut roots: Vec<_> = (0..degree.len()).collect();
    for (s, len) in net.streets.iter().zip(&lengths) {
        let [a, b] = s.ends;
        if s.class < 2
            && *len < 46.0
            && degree[a] >= 3
            && degree[b] >= 3
            && !blocked[a]
            && !blocked[b]
        {
            let (x, y) = (union_root(&mut roots, a), union_root(&mut roots, b));
            roots[x] = y;
        }
    }
    let mut groups = BTreeMap::<usize, Vec<usize>>::new();
    for n in 0..roots.len() {
        let r = union_root(&mut roots, n);
        roots[n] = r;
        groups.entry(r).or_default().push(n);
    }
    let mut replace = HashMap::new();
    let mut count = 0;
    for (&r, nodes) in groups.iter().filter(|(_, ns)| (3..=12).contains(&ns.len())) {
        let centre = nodes.iter().map(|&n| net.nodes[n]).sum::<DVec2>() / nodes.len() as f64;
        if nodes.iter().any(|&n| net.nodes[n].distance(centre) > 75.0) {
            continue;
        }
        let mut internal = 0;
        let mut one_way = 0;
        let mut external = 0;
        let mut invalid = false;
        for (s, &len) in net.streets.iter().zip(&lengths) {
            match s.ends.map(|n| roots[n] == r) {
                [true, true] => {
                    internal += 1;
                    one_way += usize::from(s.oneway);
                    invalid |= len > 100.0 || s.ends[0] == s.ends[1] || s.class >= 2;
                }
                [false, false] => {}
                _ => external += 1,
            }
        }
        // Multiple connected islands with insufficient space for separate
        // approaches. Never swallow a block of ordinary two-way streets.
        if invalid
            || internal <= nodes.len()
            || one_way * 3 < internal * 2
            || !(3..=8).contains(&external)
        {
            continue;
        }
        for &n in nodes {
            origins.push((r, net.nodes[n]));
            replace.insert(n, (r, centre));
        }
        count += 1;
    }
    if count == 0 {
        return 0;
    }
    // Diverging parallel approaches need room for both road widths and
    // sidewalks before bending back onto their original alignments.
    let mut bends = HashMap::new();
    for (i, s) in net.streets.iter().enumerate() {
        for side in 0..2 {
            let Some(&(r, c)) = replace.get(&s.ends[side]) else {
                continue;
            };
            let far = net.nodes[s.ends[1 - side]];
            if roots[s.ends[1 - side]] == r || far.distance(c) < 95. {
                continue;
            }
            let dir = (far - c).normalize();
            for t in net.streets.iter().filter(|t| t.width > s.width) {
                for j in 0..2 {
                    if roots[t.ends[j]] != r || roots[t.ends[1 - j]] == r {
                        continue;
                    }
                    let main = (net.nodes[t.ends[1 - j]] - c).normalize_or_zero();
                    if main.dot(dir) > 0.93 && main.perp_dot(dir).abs() > 0.01 {
                        bends.insert(
                            (i, side),
                            c + main * 46. + main.perp() * dir.dot(main.perp()).signum() * 29.,
                        );
                    }
                }
            }
        }
    }
    let mut ids = vec![None; net.streets.len()];
    for (i, mut s) in std::mem::take(&mut net.streets).into_iter().enumerate() {
        if replace.contains_key(&s.ends[0]) && roots[s.ends[0]] == roots[s.ends[1]] {
            continue;
        }
        for side in 0..2 {
            let Some(&(r, centre)) = replace.get(&s.ends[side]) else {
                continue;
            };
            if side == 1 {
                s.axis.reverse();
            }
            let reach = centre.distance(s.axis[0]) + 20.0;
            let last = s.axis.len() - 1;
            let keep = s
                .axis
                .iter()
                .position(|q| q.distance(centre) > reach)
                .unwrap_or(last);
            s.axis.drain(..keep);
            if let Some(&bend) = bends.get(&(i, side)) {
                s.axis.insert(0, bend);
            }
            s.axis.insert(0, centre);
            s.ends[side] = r;
            net.nodes[r] = centre;
            if side == 1 {
                s.axis.reverse();
            }
        }
        ids[i] = Some(net.streets.len());
        net.streets.push(s);
    }
    net.crossings.retain_mut(|c| {
        ids[c.0].is_some_and(|i| {
            c.0 = i;
            true
        })
    });
    net.sidewalks.retain_mut(|s| {
        ids[s.1].is_some_and(|i| {
            s.1 = i;
            true
        })
    });
    count
}

/// Leave enough of each approach inside the map to fit a junction. Only
/// adjust clipped approaches with room to reconnect to the next node.
pub(super) fn edge(
    net: &mut Network,
    clip: (DVec2, DVec2),
    protected: &std::collections::HashSet<i64>,
    origins: &mut Vec<(usize, DVec2)>,
) {
    let margin = DVec2::splat(19.);
    if (clip.1 - clip.0).min_element() < 50. {
        return;
    }
    for n in 0..net.nodes.len() {
        let p = net.nodes[n];
        if p != p.clamp(clip.0, clip.1) {
            continue;
        }
        let q = p.clamp(clip.0 + margin, clip.1 - margin);
        if p.distance(q) < 5. {
            continue;
        }
        let arms: Vec<_> = net.streets.iter().filter(|s| s.ends.contains(&n)).collect();
        if arms.len() < 3
            || arms.iter().any(|s| {
                s.ring
                    || s.class >= 2
                    || s.ways.iter().any(|w| protected.contains(w))
                    || net.nodes[s.ends[usize::from(s.ends[0] == n)]].distance(p) < 28.
            })
        {
            continue;
        }
        if !arms.iter().any(|s| {
            let far = net.nodes[s.ends[usize::from(s.ends[0] == n)]];
            far != far.clamp(clip.0, clip.1)
        }) {
            continue;
        }
        let mut shift = DVec2::ZERO;
        for s in &arms {
            let far = net.nodes[s.ends[usize::from(s.ends[0] == n)]];
            if (far - p).dot(q - p) > 0.
                && far.distance(p) < 65.
                && net
                    .streets
                    .iter()
                    .any(|t| !t.oneway && s.oneway && t.ends.iter().any(|&i| net.nodes[i] == far))
            {
                let d = (q - p).normalize();
                let side = (far - p).reject_from_normalized(d);
                shift = -side.normalize_or_zero() * 14.;
            }
        }
        let q = (q + shift).clamp(clip.0 + margin, clip.1 - margin);
        if arms
            .iter()
            .any(|s| net.nodes[s.ends[usize::from(s.ends[0] == n)]].distance(q) < 25.)
        {
            continue;
        }
        origins.push((n, p));
        net.nodes[n] = q;
        for s in net.streets.iter_mut().filter(|s| s.ends.contains(&n)) {
            let reverse = s.ends[1] == n;
            if reverse {
                s.axis.reverse()
            }
            let keep = s
                .axis
                .iter()
                .position(|v| v.distance(p) > 38.)
                .unwrap_or(s.axis.len() - 1);
            s.axis.drain(..keep);
            s.axis.insert(0, q);
            if reverse {
                s.axis.reverse()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::street_model::Street;

    fn network(points: &[(f64, f64)], edges: &[[usize; 2]]) -> Network {
        let nodes: Vec<_> = points.iter().map(|&(x, y)| DVec2::new(x, y)).collect();
        let streets = edges
            .iter()
            .enumerate()
            .map(|(i, &ends)| Street {
                ways: vec![i as i64],
                name: String::new(),
                class: 1,
                oneway: true,
                median: 0.,
                width: 3.4,
                sidewalk: [None; 2],
                axis: ends.map(|n| nodes[n]).to_vec(),
                ends,
                link: false,
                lanes: None,
                ring: false,
            })
            .collect();
        Network {
            nodes,
            streets,
            ..Default::default()
        }
    }

    #[test]
    fn two_islands_remap_the_approaches_but_keep_bridges_and_two_way_blocks() {
        let mut net = network(
            &[
                (0., 0.),
                (20., 0.),
                (20., 20.),
                (0., 20.),
                (-100., 0.),
                (120., 0.),
                (20., 120.),
                (-100., 20.),
            ],
            &[
                [0, 1],
                [1, 2],
                [2, 3],
                [3, 0],
                [0, 2],
                [4, 0],
                [1, 5],
                [6, 2],
                [3, 7],
            ],
        );
        let mut ordinary = net.clone();
        for s in &mut ordinary.streets {
            s.oneway = false;
        }
        assert_eq!(compact(&mut ordinary, &Default::default(), &mut vec![]), 0);
        assert_eq!(compact(&mut net, &[4].into(), &mut vec![]), 0);
        net.crossings = vec![(7, DVec2::new(20., 80.))];
        net.sidewalks = vec![(12, 8, 0, 3.)];
        let mut origins = vec![];
        assert_eq!(compact(&mut net, &Default::default(), &mut origins), 1);
        assert_eq!(origins.len(), 4);
        assert_eq!(net.streets.len(), 4);
        assert_eq!(net.crossings[0].0, 2);
        assert_eq!(net.sidewalks[0].1, 3);
        for s in net.streets {
            assert!(s.ends.contains(&origins[0].0));
            assert_eq!(s.axis[0], net.nodes[s.ends[0]]);
            assert_eq!(*s.axis.last().unwrap(), net.nodes[s.ends[1]]);
        }
    }

    #[test]
    fn clipped_junction_keeps_space_for_its_approaches() {
        let mut net = network(
            &[
                (50., 6.),
                (74., -15.),
                (40., -26.),
                (36., 50.),
                (88., 160.),
                (32., 100.),
            ],
            &[[1, 0], [2, 0], [0, 3], [0, 4], [3, 5]],
        );
        net.streets[4].oneway = false;
        let mut origins = vec![];
        edge(
            &mut net,
            (DVec2::ZERO, DVec2::splat(200.)),
            &Default::default(),
            &mut origins,
        );
        assert_eq!(origins, vec![(0, DVec2::new(50., 6.))]);
        assert!(net.nodes[0].y >= 18. && net.nodes[0].distance(net.nodes[3]) > 40.);
        for s in &net.streets[..4] {
            assert!(s.axis.contains(&net.nodes[0]));
        }
    }
}
