use super::*;

/// A road 8 m wide, a lane each way 2 m either side of its line; with `median`, 14 m wide, its
/// lanes 3.5 m out and a median 2 m wide and 15 cm high between them.
fn road(median: bool) -> SplineModel {
    let lane = |x: f32, direction: i32| omsi_scenery::PathDef { kind: 0, start: [x, 0.0, 0.0], width: 3.0, direction, ..Default::default() };
    let pt = |x: f32, z: f32| omsi_scenery::SplineProfilePoint { x, z, ..Default::default() };
    let profile = |a, b| omsi_scenery::SplineProfile { texture: 0, points: vec![a, b] };
    let (profiles, paths) = if median {
        (vec![profile(pt(-7.0, 0.0), pt(-1.0, 0.0)), profile(pt(-1.0, 0.15), pt(1.0, 0.15)), profile(pt(1.0, 0.0), pt(7.0, 0.0))], vec![lane(3.5, 0), lane(-3.5, 1)])
    } else {
        (vec![profile(pt(-4.0, 0.0), pt(4.0, 0.0))], vec![lane(2.0, 0), lane(-2.0, 1)])
    };
    SplineModel { def: omsi_scenery::Spline { profiles, paths, ..Default::default() }, materials: Vec::new(), half_width: if median { 7.0 } else { 4.0 } }
}

/// A map with four roads of type `model` out of (100, 100) (north, east, south, west), each
/// starting `from[i]` m out and running 40 m on: the map, its assets, its content folder and the
/// arms.
fn crossroads(name: &str, model: SplineModel, turn: f64, from: [f64; 4]) -> (Document, Assets, PathBuf, Vec<Arm>) {
    let roots = crate::doc::tests::scratch(name);
    let content = roots.content.clone();
    std::fs::create_dir_all(content.join("Sceneryobjects")).unwrap();
    let mut doc = crate::selection::tests::flat_map(1);
    doc.dir = content.join("maps").join(name);
    let mut assets = Assets::new(roots.omsi.clone(), content.clone());
    assets.splines.insert("splines\\road.sli".into(), crate::assets::Slot::Ready(Arc::new(model)));
    let mut arms = Vec::new();
    for (i, rel) in [0.0, 90.0, 180.0, 270.0].into_iter().enumerate() {
        let out = roads::norm_deg(turn + rel);
        let p = CENTRE + roads::dir(out) * from[i];
        crate::selection::tests::add_spline(&mut doc, (0, 0), i as i64 + 1, p.x, p.y, out, 40.0, 0, 0);
        arms.push(Arm { key: (0, 0), id: i as i64 + 1, at_end: false });
    }
    (doc, assets, content, arms)
}

const CENTRE: DVec2 = DVec2::new(100.0, 100.0);

/// A `[path]` of a junction's file: where it starts (in the object's frame), its kind and blinker.
#[derive(Debug)]
struct Written {
    start: DVec2,
    end: DVec2,
    kind: i32,
    blinker: i32,
}

/// The junction object `id`'s options, `[path]`s and `[splinehelper]`s (where each lies).
fn written(doc: &Document, content: &Path, id: i64) -> (Options, Vec<Written>, Vec<DVec2>) {
    let file = doc.tiles[&(0, 0)].tile.objects.iter().find(|o| o.id == id).unwrap().file.clone();
    let path = omsi_cfg::resolve_path(content, &file);
    let text = omsi_cfg::decode_text(&std::fs::read(&path).unwrap()).replace('\r', "");
    let lines: Vec<&str> = text.lines().collect();
    let (mut paths, mut helpers) = (Vec::new(), Vec::new());
    let num = |s: &str| s.trim().parse::<f64>().unwrap();
    for (i, l) in lines.iter().enumerate() {
        match l.trim() {
            "[path]" => {
                let v: Vec<f64> = lines[i + 1..i + 13].iter().map(|s| num(s)).collect();
                let start = DVec2::new(v[0], v[1]);
                let seg = Seg { start, heading: v[3], radius: v[4], length: v[5] };
                paths.push(Written { start, end: seg.point(seg.length), kind: v[8] as i32, blinker: v[11] as i32 });
            }
            "[splinehelper]" => helpers.push(DVec2::new(num(lines[i + 2]), num(lines[i + 4]))),
            _ => {}
        }
    }
    (Options::parse(&text), paths, helpers)
}

fn near(a: DVec2, b: DVec2) -> bool {
    (a - b).length() < 0.15
}

/// Options naming no turning lane write their line as before; those naming some read back.
#[test]
fn turning_lanes_are_kept_in_the_options_line() {
    assert!(!Options::default().line().contains("turns"));
    let o = Options { turns: vec![TurnLane::lane(90.0), TurnLane { out: 270.0, taper: 45.0, storage: 12.0 }, TurnLane::island(0.0)], ..Options::default() };
    assert!(o.line().ends_with(" turns=90.0/30/30,270.0/45/12,0.0/0/0"), "{}", o.line());
    assert_eq!(Options::parse(&o.line()).turns, o.turns);
    // (lengths out of reach are brought within it)
    let back = Options::parse(&format!("{OPTIONS_TAG} lights=0 turns=10.0/2/900"));
    assert_eq!(back.turns, vec![TurnLane { out: 10.0, taper: *TAPERS.start(), storage: *STORAGES.end() }]);
}

/// Without a median the far half moves away by the whole lane; with a raised one, the median
/// gives up what it can and ends as a narrow island; a median alone can end as an island.
#[test]
fn a_turning_lane_is_laid_out_from_the_road_type() {
    let plain = layout(&road(false), false, false, 0.0, None, true).unwrap();
    assert_eq!((plain.x_a, plain.x_b, plain.inner), (0.0, 0.0, 2.0));
    assert_eq!((plain.width, plain.shift, plain.nose), (3.75, 3.75, None));
    assert_eq!(plain.blinker(), 2);
    assert!(layout(&road(false), false, false, 0.0, None, false).is_err());
    let median = layout(&road(true), false, false, 0.0, None, true).unwrap();
    assert_eq!((median.x_a, median.x_b), (-1.0, 1.0));
    assert!((median.shift - (3.75 + NARROWEST_ISLAND - 2.0)).abs() < 1e-9, "{}", median.shift);
    assert!((median.nose.unwrap() - NARROWEST_ISLAND * 0.5).abs() < 1e-9);
    let island = layout(&road(true), false, false, 0.0, None, false).unwrap();
    assert_eq!((island.width, island.shift, island.nose), (0.0, 0.0, Some(1.0)));
    // (a one-way road has nothing to turn out of)
    let mut one_way = road(false);
    one_way.def.paths[1].direction = 0;
    assert!(layout(&one_way, false, false, 0.0, None, true).is_err());
}

/// The arm with a turning lane reaches out to where its road now ends; its road's lanes run on to
/// the mouth, the lanes going out moved over by the lane's width, and the turning lane branches
/// off halfway along the taper to come in as a lane of its own, the only one turning left.
#[test]
fn a_turning_lane_widens_its_arm_and_comes_in_as_a_lane_of_its_own() {
    let (mut doc, mut assets, content, arms) = crossroads("turn-lane", road(false), 0.0, [70.0, 10.0, 10.0, 10.0]);
    let opts = Options { turns: vec![TurnLane::lane(0.0)], ..Options::default() };
    let id = make_with(&mut doc, &mut assets, &content, None, CENTRE.extend(0.0), &arms, &opts).unwrap();
    let (back, paths, helpers) = written(&doc, &content, id);
    assert_eq!(back.turns, vec![TurnLane::lane(0.0)]);
    // (the north road's helper where it ends, 70 m out)
    assert!(helpers.iter().any(|h| near(*h, DVec2::new(0.0, 70.0))), "{helpers:?}");
    assert!(helpers.iter().filter(|h| (h.length() - 10.0).abs() < 0.05).count() == 3, "{helpers:?}");
    let lanes: Vec<&Written> = paths.iter().filter(|p| p.kind == 0).collect();
    // the lane coming in from the north (west of the line) runs on from the road's end; the
    // lane going out leaves the mouth 3.75 m further east than the road had it
    assert!(lanes.iter().any(|p| near(p.start, DVec2::new(-2.0, 70.0)) && p.blinker == 0), "{lanes:?}");
    assert!(lanes.iter().any(|p| near(p.start, DVec2::new(5.75, 10.0)) && p.blinker == 0), "{lanes:?}");
    // the turning lane: from the lane coming in, 15 m in, to the mouth east of it
    let turning = DVec2::new(1.875, 10.0);
    assert!(lanes.iter().any(|p| near(p.start, DVec2::new(-2.0, 55.0)) && p.blinker == 2), "{lanes:?}");
    assert!(lanes.iter().any(|p| near(p.end, turning) && p.blinker == 2), "{lanes:?}");
    // through the junction from the north: the turning lane turns left only, the other lane
    // goes straight on and turns right
    let from_turning: Vec<_> = lanes.iter().filter(|p| near(p.start, turning)).collect();
    assert!(!from_turning.is_empty() && from_turning.iter().all(|p| p.blinker == 2), "{from_turning:?}");
    let from_through: Vec<_> = lanes.iter().filter(|p| near(p.start, DVec2::new(-2.0, 10.0))).collect();
    assert!(from_through.len() >= 2 && from_through.iter().all(|p| p.blinker != 2), "{from_through:?}");
    // the plate's lanes meet the roads' lanes on the map, the north road's where it now ends
    let file = doc.tiles[&(0, 0)].tile.objects.iter().find(|o| o.id == id).unwrap().file.clone();
    assets.object_wait(&file, 5000).expect("the object reads back");
    let (_, ends) = crate::lanes::near(&doc, &mut assets, CENTRE, 75.0);
    let at = |p: DVec2| ends.iter().filter(move |e| e.kind == 0 && (e.pos.truncate() - CENTRE - p).length() < 0.3).collect::<Vec<_>>();
    for p in [DVec2::new(-2.0, 70.0), DVec2::new(2.0, 70.0), DVec2::new(2.0, -10.0), DVec2::new(10.0, 2.0)] {
        let e = at(p);
        assert!(e.len() >= 2 && e.iter().all(|e| e.linked), "{p:?} {e:?}");
    }
    let _ = std::fs::remove_dir_all(&content);
}

/// A junction made again when its roads have moved (here all turned a little) lays its turning
/// lane again on the same arm, named by the arm's heading as it now is.
#[test]
fn a_turning_lane_is_laid_again_when_the_junction_is_made_again() {
    let opts = Options { turns: vec![TurnLane { out: 90.0, taper: 20.0, storage: 15.0 }], ..Options::default() };
    let (mut doc, mut assets, content, arms) = crossroads("turn-lane-again", road(false), 0.0, [10.0, 45.0, 10.0, 10.0]);
    let id = make_with(&mut doc, &mut assets, &content, None, CENTRE.extend(0.0), &arms, &opts).unwrap();
    let (first, paths, _) = written(&doc, &content, id);
    assert!(paths.iter().any(|p| p.blinker == 2));
    let (mut doc, mut assets, content2, arms) = crossroads("turn-lane-again-turned", road(false), 6.0, [10.0, 45.0, 10.0, 10.0]);
    let id = make_with(&mut doc, &mut assets, &content2, None, CENTRE.extend(0.0), &arms, &first).unwrap();
    let (again, paths, helpers) = written(&doc, &content2, id);
    assert_eq!(again.turns.len(), 1);
    assert!((again.turns[0].out - 96.0).abs() < 0.05 && again.turns[0].taper == 20.0 && again.turns[0].storage == 15.0, "{:?}", again.turns);
    assert!(helpers.iter().any(|h| (h.length() - 45.0).abs() < 0.05), "{helpers:?}");
    // (the turning lane's mouth 10 m out along 96°, 1.875 m to its side)
    let mouth = roads::dir(96.0) * 10.0 + roads::right(96.0) * 1.875;
    let turning: Vec<_> = paths.iter().filter(|p| p.kind == 0 && (p.end - mouth).length() < 0.15).collect();
    assert!(turning.len() == 1 && turning[0].blinker == 2, "{mouth:?} {paths:?}");
    // a junction asked for none is as it was without the option
    let (mut doc, mut assets, content3, arms) = crossroads("turn-lane-none", road(false), 0.0, [10.0, 10.0, 10.0, 10.0]);
    let id = make_with(&mut doc, &mut assets, &content3, None, CENTRE.extend(0.0), &arms, &Options::default()).unwrap();
    let (none, paths, _) = written(&doc, &content3, id);
    assert!(none.turns.is_empty() && !paths.iter().any(|p| p.kind == 0 && p.start.length() > 10.5));
    for c in [content, content2, content3] {
        let _ = std::fs::remove_dir_all(&c);
    }
}

/// Asking for a turning lane cuts its road back by the lane's length; giving it up carries the
/// road on again by as much, a piece of its own type; a road too short keeps no lane.
#[test]
fn a_roads_end_moves_with_its_turning_lane() {
    let (mut doc, mut assets, content, mut arms) = crossroads("turn-lane-fit", road(false), 0.0, [10.0, 10.0, 10.0, 10.0]);
    let mut touched = Vec::new();
    let mut new = vec![TurnLane { out: 0.0, taper: 20.0, storage: 10.0 }];
    let problems = fit_roads(&mut doc, &mut assets, &mut arms, &[], &mut new, &mut |_, k| touched.push(k));
    assert!(problems.is_empty() && new.len() == 1 && !touched.is_empty(), "{problems:?}");
    let s = doc.spline(arms[0].key, arms[0].id).unwrap().clone();
    assert!((s.length - 10.0).abs() < 0.01 && (s.pos[1] - 140.0).abs() < 0.01, "{s:?}");
    // given up: the road comes back to the junction, its new piece linked to it
    let old = new.clone();
    let mut none = Vec::new();
    fit_roads(&mut doc, &mut assets, &mut arms, &old, &mut none, &mut |_, _| {});
    let piece = doc.spline(arms[0].key, arms[0].id).unwrap().clone();
    assert!(piece.id != s.id && (piece.length - 30.0).abs() < 0.01 && (piece.pos[1] - 110.0).abs() < 0.01 && piece.next_id == s.id, "{piece:?}");
    assert_eq!(doc.spline(s_key(&doc, s.id), s.id).unwrap().prev_id, piece.id);
    assert!((piece.tex_offset - (s.tex_offset - 30.0)).abs() < 1e-9);
    // a lane longer than the road there is to cut: none
    let mut long = vec![TurnLane { out: 90.0, taper: 30.0, storage: 30.0 }];
    let problems = fit_roads(&mut doc, &mut assets, &mut arms, &[], &mut long, &mut |_, _| {});
    assert!(problems.len() == 1 && long.is_empty(), "{problems:?} {long:?}");
    assert!((doc.spline(arms[1].key, arms[1].id).unwrap().length - 40.0).abs() < 1e-9);
    let _ = std::fs::remove_dir_all(&content);
}

fn s_key(doc: &Document, id: i64) -> TileKey {
    doc.find_spline(id).unwrap().0
}
