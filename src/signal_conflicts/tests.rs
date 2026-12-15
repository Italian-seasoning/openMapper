use super::*;
use crate::crossing_edit::Path;
use crate::signal_plan::{build, propose, Choice, Layout, Template, Times};
use omsi_scenery::{TrafficLight, TrafficLightPhase};

/// A crossroads (north, east, south, west) with a zebra crossing on each arm, and its
/// two-phase plan.
fn crossroads() -> (crate::signal_plan::Plan, Vec<f64>) {
    let l = Layout { outs: vec![0.0, 90.0, 180.0, 270.0], ways: None, walks: (0..4).map(|i| (i, 9.0)).collect(), left_hand: false };
    (build(&propose(&l).unwrap(), &l).unwrap(), l.outs)
}

fn find<'a>(streams: &[Stream], cs: &'a [Conflict], a: &str, b: &str) -> Option<&'a Conflict> {
    let at = |t: &str| streams.iter().position(|s| s.title == t).unwrap_or_else(|| panic!("no {t}"));
    let (i, j) = (at(a), at(b));
    cs.iter().find(|c| (c.a, c.b) == (i.min(j), i.max(j)))
}

#[test]
fn the_conflicts_of_a_crossroads() {
    let (plan, outs) = crossroads();
    let streams = plan_streams(&plan, &outs);
    let cs = conflicts(&streams);
    // straight on across one another
    let c = find(&streams, &cs, "Road 1 → 3", "Road 2 → 4").expect("north-south crosses east-west");
    assert_eq!((c.kind, c.permitted), (Kind::Crossing, false));
    // a left turn against the oncoming straight on gives way
    let c = find(&streams, &cs, "Road 1 → 2", "Road 3 → 1").expect("the left turn crosses the oncoming");
    assert_eq!((c.kind, c.permitted), (Kind::Opposing, true));
    // two ways into one road from either side: merging
    let c = find(&streams, &cs, "Road 2 → 4", "Road 1 → 4").expect("they end in one lane");
    assert_eq!((c.kind, c.permitted), (Kind::Merging, false));
    // pedestrians: the straight on through them is a conflict, the turn into their road gives way
    let c = find(&streams, &cs, "Road 1 → 3", "Walk across road 1").expect("into the crossing it passes");
    assert_eq!((c.kind, c.permitted), (Kind::Pedestrian, false));
    let c = find(&streams, &cs, "Road 1 → 4", "Walk across road 4").expect("the right turn into road 4");
    assert_eq!((c.kind, c.permitted), (Kind::Pedestrian, true));
    // one approach's ways leave one stop line: no conflict
    assert!(find(&streams, &cs, "Road 1 → 2", "Road 1 → 3").is_none());
    // and its plan keeps them apart
    assert!(check(&plan.program(), &streams, &cs).is_empty());
}

#[test]
fn the_check_finds_streams_green_together_short_intergreens_and_none_never_green() {
    let (plan, outs) = crossroads();
    let streams = plan_streams(&plan, &outs);
    let cs = conflicts(&streams);
    // the side roads' light made green all the time: with the main road's
    let mut p = plan.program();
    p.lights[1].phases = vec![TrafficLightPhase { state: 6, duration: p.cycle.unwrap() }];
    let found = check(&p, &streams, &cs);
    assert!(found.iter().any(|f| matches!(f, Finding::Together { shared: false, .. })), "{found:?}");
    // no time between: yellow 1 s, no all red, no red and yellow
    let tight = build(&Choice { template: Template::TwoPhase, times: Times { greens: vec![30.0, 20.0], yellow: 1.0, all_red: 0.0, red_yellow: 0.0 } }, &Layout { outs: outs.clone(), ..Default::default() }).unwrap();
    let ts = plan_streams(&tight, &outs);
    let found = check(&tight.program(), &ts, &conflicts(&ts));
    let short: Vec<&Finding> = found.iter().filter(|f| matches!(f, Finding::Intergreen { .. })).collect();
    assert!(!short.is_empty(), "{found:?}");
    if let Finding::Intergreen { gap, need, .. } = short[0] {
        assert!((gap - 1.0).abs() < 0.01 && *need == VEHICLE_CLEARING as f32, "{gap} {need}");
    }
    // a light red all round
    let mut p = plan.program();
    p.lights[0].phases = vec![TrafficLightPhase { state: 0, duration: p.cycle.unwrap() }];
    let found = check(&p, &streams, &cs);
    assert!(found.iter().any(|f| matches!(f, Finding::NeverGreen { a } if streams[*a].light == Some(0))), "{found:?}");
    // (each said once a pair of lights, in words)
    assert!(found.iter().all(|f| !describe(f, &streams).is_empty()));
    assert!(marks(&found[0], &streams, p.cycle_len()).iter().all(|(_, a, b)| a <= b));
}

/// A path of a crossing object: straight from `from` to `to`, a roadway's or a footway's.
fn path(from: DVec2, to: DVec2, kind: i32, light: Option<i32>) -> Path {
    let mut p = Path::default();
    p.v[0] = from.x as f32;
    p.v[1] = from.y as f32;
    p.v[3] = roads::heading_of(to - from) as f32;
    p.v[5] = (to - from).length() as f32;
    p.v[8] = kind as f32;
    p.light = light;
    p
}

#[test]
fn an_objects_own_paths_are_followed_from_their_lights() {
    // north-south and east-west through the middle, each in two pieces, the first waiting at
    // its light; a footpath across the north arm with a light of its own
    let mut c = Crossing::default();
    c.paths.push(path(DVec2::new(1.5, -20.0), DVec2::new(1.5, 0.0), 0, Some(0)));
    c.paths.push(path(DVec2::new(1.5, 0.0), DVec2::new(1.5, 20.0), 0, None));
    c.paths.push(path(DVec2::new(-20.0, -1.5), DVec2::new(0.0, -1.5), 0, Some(1)));
    c.paths.push(path(DVec2::new(0.0, -1.5), DVec2::new(20.0, -1.5), 0, None));
    c.paths.push(path(DVec2::new(-5.0, 12.0), DVec2::new(5.0, 12.0), 1, Some(2)));
    let light = |name: &str, phases: &[(i32, f32)]| TrafficLight { name: name.into(), phases: phases.iter().map(|(s, d)| TrafficLightPhase { state: *s, duration: *d }).collect(), approach_dist: None };
    // both roads green from 0 to 20: a clash; the pedestrians green when north-south is not
    c.lights = vec![light("NS", &[(6, 20.0), (9, 3.0), (0, 17.0)]), light("EW", &[(6, 20.0), (9, 3.0), (0, 17.0)]), light("Walk", &[(0, 26.0), (6, 10.0), (0, 4.0)])];
    c.cycle = Some(40.0);
    let streams = object_streams(&c);
    assert_eq!(streams.len(), 3);
    assert!((line_len(&streams[0].line) - 40.0).abs() < 0.5, "followed on into the next piece");
    let cs = conflicts(&streams);
    assert_eq!(cs.len(), 2, "{cs:?}");
    let found = check(&c, &streams, &cs);
    assert!(found.iter().any(|f| matches!(f, Finding::Together { a: 0, b: 1, at, .. } if *at < 1.0)), "{found:?}");
    // (the pedestrians never green with north-south, but only 4 s from their green ending to its
    // starting, where 10 m on foot want more)
    assert!(!found.iter().any(|f| matches!(f, Finding::Together { b: 2, .. } | Finding::Together { a: 2, .. })), "{found:?}");
    assert!(found.iter().any(|f| matches!(f, Finding::Intergreen { a: 2, b: 0, gap, .. } if (gap - 4.0).abs() < 0.01)), "{found:?}");
    // its text, as the map check reads it
    let dir = std::env::temp_dir().join(format!("om-signal-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("crossing.sco");
    std::fs::write(&file, format!("[friendlyname]\nX\n\n{}", c.section())).unwrap();
    let words = file_findings(&file);
    assert_eq!(words.len(), found.len(), "{words:?}");
    std::fs::write(&file, "[friendlyname]\nno lights\n").unwrap();
    assert!(file_findings(&file).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
