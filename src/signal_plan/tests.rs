use super::*;
use crate::signal_conflicts as sc;

/// A crossroads: north, east, south, west (headings out), a zebra crossing on each arm.
fn cross(walks: bool) -> Layout {
    let outs = vec![0.0, 90.0, 180.0, 270.0];
    let walks = if walks { (0..4).map(|i| (i, 9.0)).collect() } else { Vec::new() };
    Layout { outs, ways: None, walks, left_hand: false }
}

/// The plan the check finds nothing wrong with.
fn clean(plan: &Plan, outs: &[f64]) -> Vec<String> {
    let streams = sc::plan_streams(plan, outs);
    let found = sc::check(&plan.program(), &streams, &sc::conflicts(&streams));
    found.iter().map(|f| sc::describe(f, &streams)).collect()
}

#[test]
fn a_plan_is_kept_by_its_template_and_times() {
    let c = Choice { template: Template::ProtectedTurn, times: Times { greens: vec![30.0, 8.5, 20.0], yellow: 3.0, all_red: 2.0, red_yellow: 1.0 } };
    assert_eq!(c.words(), " plan=turn/3/2/1/30,8.5,20");
    assert_eq!(Choice::read(c.words().trim().strip_prefix("plan=").unwrap()), Some(c));
    assert_eq!(Choice::read("nonsense/1/2"), None);
}

#[test]
fn a_crossroads_gets_two_phases_and_each_light_runs_the_whole_cycle() {
    let l = cross(true);
    let c = propose(&l).unwrap();
    assert_eq!(c.template, Template::TwoPhase);
    let plan = build(&c, &l).unwrap();
    // the main road, the side roads, a light for the pedestrians of each arm
    assert_eq!(plan.groups.len(), 6);
    assert_eq!(plan.stages.len(), 2);
    let program = plan.program();
    let (_, cycle) = plan.stage_starts();
    assert_eq!(program.cycle, Some(cycle as f32));
    for light in &program.lights {
        let sum: f32 = light.phases.iter().map(|p| p.duration).sum();
        assert!((sum - cycle as f32).abs() < 1e-3, "{} runs {sum} of {cycle}", light.name);
    }
    // (the main road green from the start, the side roads red then)
    assert_eq!(program.lights[0].phases[0].state, GREEN);
    assert_eq!(program.lights[1].phases[0].state, RED);
    // the pedestrians crossing a side road go with the main road, and the other way round
    let (a, b) = main_road(&l.outs);
    for (k, stage) in plan.stages.iter().enumerate() {
        for g in stage.iter().filter(|g| plan.groups[**g].kind == GroupKind::Walk) {
            let arm = plan.movements[plan.groups[*g].movements[0]].from;
            assert_eq!(k == 0, arm != a && arm != b, "{}", plan.groups[*g].name);
        }
    }
    assert!(clean(&plan, &l.outs).is_empty(), "{:?}", clean(&plan, &l.outs));
    // (the file's text, as a junction writes it)
    let text = plan.program_text();
    assert!(text.starts_with(&format!("[traffic_lights_group]\n{}\n", cycle)), "{text}");
    assert_eq!(text.matches("[traffic_light]").count(), 6);
}

#[test]
fn a_left_turn_with_a_lane_of_its_own_gets_a_phase_of_its_own() {
    let mut l = cross(false);
    // from the south: lane 0 straight on and right (east), lane 1 left (west) only; the others
    // as they come
    let mut ways = vec![(2, 0, 0), (2, 0, 1), (2, 1, 3)];
    for i in [0, 1, 3] {
        for j in (0..4).filter(|j| *j != i) {
            ways.push((i, 0, j));
        }
    }
    l.ways = Some(ways);
    let ms = movements(&l);
    let left = ms.iter().find(|m| m.from == 2 && m.to == Some(3)).unwrap();
    assert_eq!(left.turn, Turn::Left);
    assert!(left.own_lane);
    assert!(!ms.iter().find(|m| m.from == 2 && m.to == Some(0)).unwrap().own_lane);
    let c = propose(&l).unwrap();
    assert_eq!(c.template, Template::ProtectedTurn);
    let plan = build(&c, &l).unwrap();
    assert_eq!(plan.stages.len(), 3);
    let turning = plan.groups.iter().position(|g| g.kind == GroupKind::Turn).unwrap();
    assert_eq!(plan.light_of(2, 3), Some(turning));
    assert_ne!(plan.light_of(2, 0), Some(turning));
    assert_ne!(plan.light_of(2, 1), Some(turning));
    assert!(clean(&plan, &l.outs).is_empty(), "{:?}", clean(&plan, &l.outs));
}

#[test]
fn a_t_junction_turning_into_its_side_road_gets_three_phases() {
    // a main road north-south, the side road east: coming from the north the turn into it is
    // across the traffic from the south
    let mut l = Layout { outs: vec![0.0, 90.0, 180.0], ways: None, walks: vec![(1, 8.0)], left_hand: false };
    assert!(Template::TeeThree.fits(&l));
    let mut ways = vec![(0, 0, 2), (0, 1, 1), (2, 0, 0), (2, 0, 1), (1, 0, 0), (1, 0, 2)];
    ways.sort();
    l.ways = Some(ways);
    let c = propose(&l).unwrap();
    assert_eq!(c.template, Template::TeeThree);
    let plan = build(&c, &l).unwrap();
    assert_eq!(plan.stages.len(), 3);
    // (the turn's own light, green only in the second stage; the straight on beside it in both)
    let turn = plan.light_of(0, 1).unwrap();
    let on = plan.light_of(0, 2).unwrap();
    assert_eq!(plan.groups[turn].kind, GroupKind::Turn);
    assert_eq!(plan.stages.iter().filter(|s| s.contains(&turn)).count(), 1);
    assert_eq!(plan.stages.iter().filter(|s| s.contains(&on)).count(), 2);
    assert!(clean(&plan, &l.outs).is_empty(), "{:?}", clean(&plan, &l.outs));
    // where traffic keeps left the turn across is the other main arm's
    let lh = Layout { left_hand: true, ways: None, ..l.clone() };
    let plan = build(&Choice { template: Template::TeeThree, ..c }, &lh).unwrap();
    let turn = plan.groups.iter().position(|g| g.kind == GroupKind::Turn).unwrap();
    assert_eq!(plan.light_of(2, 1), Some(turn));
}

#[test]
fn a_crossing_on_request_holds_the_vehicles_green_until_someone_asks() {
    let l = Layout { outs: vec![90.0, 270.0], ways: None, walks: vec![(0, 14.0)], left_hand: false };
    assert!(!Template::TwoPhase.fits(&l));
    let c = propose(&l).unwrap();
    assert_eq!(c.template, Template::OnRequest);
    // (all red long enough for 14 m on foot)
    assert!(c.times.yellow + c.times.all_red + c.times.red_yellow >= sc::clearing(14.0, true), "{c:?}");
    let plan = build(&c, &l).unwrap();
    assert_eq!(plan.groups.iter().map(|g| g.kind).collect::<Vec<_>>(), [GroupKind::Vehicles, GroupKind::Walk]);
    let program = plan.program();
    // the clock stops in the vehicles' green while nobody asks at the pedestrians' light
    assert_eq!(program.stops.len(), 1);
    let [light, at, if_request] = program.stops[0];
    assert_eq!((light, if_request), (1.0, 1.0));
    assert!(at > 0.0 && at < plan.times.greens[0] as f32);
    assert_eq!(program.phase_at(0, at).map(|p| program.lights[0].phases[p].state), Some(GREEN));
    assert!(plan.program_text().contains("[traffic_light_stop]\n1\n"));
    assert!(clean(&plan, &l.outs).is_empty(), "{:?}", clean(&plan, &l.outs));
}

#[test]
fn a_template_that_does_not_fit_falls_back() {
    let l = cross(false);
    // (no T here, no turn of its own: still a plan)
    let plan = build(&Choice { template: Template::TeeThree, times: Times { greens: vec![], yellow: 3.0, all_red: 2.0, red_yellow: 2.0 } }, &l).unwrap();
    assert_eq!(plan.template, Template::TwoPhase);
    assert!(!Template::OnRequest.fits(&l));
    // two arms and no crossing: nothing to signal
    assert!(build(&Choice { template: Template::OnRequest, times: plan.times.clone() }, &Layout { outs: vec![0.0, 180.0], ..Default::default() }).is_none());
}
