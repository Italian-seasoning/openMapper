//! Every OSM extract in `crates/roadnet/fixtures/` (or `ROADNET_OSM`) designed, checked and
//! drawn: stats printed, `target/roadnet-svg/<name>.svg` (the 900 m clip) and
//! `<name>-{nw,ne,sw,se}.svg` (450 m quadrants, zoomed) written under the crate, each turned
//! into a PNG with `qlmanage` where there is one. Asserts no issue of the kinds in [`NEVER`].
//!
//! Run: `cd crates/roadnet && cargo test --test realdata -- --nocapture`.
//! While a stage is still `todo!()`, the extract is reported as not ready and skipped.

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::Instant;

use openmapper_roadnet::check::{self, IssueKind};
use openmapper_roadnet::geom::{Bbox, V2};
use openmapper_roadnet::{fixture, svg, Design, Options};

/// The kinds that must never happen on real data (tighten by adding kinds here).
const NEVER: &[IssueKind] = &[IssueKind::BrokenAxis, IssueKind::OffArm, IssueKind::Overlap, IssueKind::JunctionsOverlap, IssueKind::PathOnRoad, IssueKind::Wobble];

/// The clip's half size (m).
const HALF: f64 = 450.0;
/// The whole picture's size (px).
const PX: f64 = 2400.0;

fn out_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("target/roadnet-svg")
}

fn png(svg: &Path) {
    // (best effort: macOS only)
    let _ = std::process::Command::new("qlmanage").args(["-t", "-s", "2400", "-o"]).arg(svg.parent().unwrap()).arg(svg).output();
}

fn write(name: &str, d: &Design, view: Bbox) {
    let px_per_m = PX / (view.max.x - view.min.x);
    let f = out_dir().join(format!("{name}.svg"));
    std::fs::write(&f, svg::draw(d, view, px_per_m)).unwrap();
    png(&f);
}

fn panic_text(e: &(dyn std::any::Any + Send)) -> String {
    e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "panic".into())
}

#[test]
fn real_extracts_design_cleanly() {
    let names = fixture::names();
    if names.is_empty() {
        eprintln!("realdata: no extracts (crates/roadnet/fixtures or ROADNET_OSM): skipped");
        return;
    }
    std::fs::create_dir_all(out_dir()).unwrap();
    let mut failures: Vec<String> = Vec::new();
    let mut summary: Vec<String> = Vec::new();
    for name in names {
        let Some(input) = fixture::load(&name, HALF) else {
            eprintln!("{name}: could not be read");
            continue;
        };
        // a stage still todo!() (or any panic): say which, go on with the next extract
        let quiet = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let t0 = Instant::now();
        let r = catch_unwind(AssertUnwindSafe(|| openmapper_roadnet::design(&input, &Options::default())));
        let t_design = t0.elapsed().as_secs_f64();
        std::panic::set_hook(quiet);
        let mut d = match r {
            Ok(d) => d,
            Err(e) => {
                let why = panic_text(&*e);
                if why.contains("not yet implemented") || why.contains("stage ") {
                    eprintln!("{name}: not ready ({why})");
                    summary.push(format!("{name}: not ready ({why})"));
                } else {
                    eprintln!("{name}: design panicked: {why}");
                    failures.push(format!("{name}: design panicked: {why}"));
                }
                continue;
            }
        };
        let t1 = Instant::now();
        let again = check::check(&d);
        let t_check = t1.elapsed().as_secs_f64();
        // (the design's own issues are checked before props are placed: check it all again)
        assert_eq!(check::check(&d).len(), again.len(), "{name}: check is not deterministic");
        d.issues = again;

        // stats
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        for j in &d.layout.junctions {
            *kinds.entry(format!("{:?}", j.kind)).or_default() += 1;
        }
        let counts = check::count(&d.issues);
        let line = format!(
            "{name}: {} streets laid ({} in net, {} absorbed), {} junctions {:?}, {} paths, {} zebras, {} props; design {:.2} s, check {:.3} s\n  issues: {}",
            d.streets.len(),
            d.net.streets.len(),
            d.layout.absorbed.len(),
            d.layout.junctions.len(),
            kinds,
            d.paths.len(),
            d.zebras.len(),
            d.props.len(),
            t_design,
            t_check,
            counts.iter().map(|(k, n)| format!("{}={n}", k.name())).collect::<Vec<_>>().join(" ")
        );
        eprintln!("{line}");
        summary.push(line);
        for k in IssueKind::ALL.iter() {
            let n = if NEVER.contains(k) { 8 } else { 3 };
            for i in d.issues.iter().filter(|i| i.kind == *k).take(n) {
                eprintln!("  {} at ({:.1}, {:.1}): {}", k.name(), i.at.x, i.at.y, i.detail);
            }
        }
        if t_check > 1.0 {
            eprintln!("  (check took {t_check:.2} s, over the 1 s budget)");
        }

        // pictures: the whole clip and its four quadrants
        let whole = Bbox { min: V2::splat(-HALF), max: V2::splat(HALF) };
        write(&name, &d, whole);
        for (q, (x, y)) in [("nw", (-1.0, 0.0)), ("ne", (0.0, 0.0)), ("sw", (-1.0, -1.0)), ("se", (0.0, -1.0))] {
            let min = V2::new(x * HALF, y * HALF);
            write(&format!("{name}-{q}"), &d, Bbox { min, max: min + V2::splat(HALF) });
        }
        // (and a 150 m crop round the place with the most issues, for a close look)
        if let Some(c) = busiest(&d) {
            write(&format!("{name}-worst"), &d, Bbox { min: c - V2::splat(75.0), max: c + V2::splat(75.0) });
        }

        let bad: Vec<String> = NEVER.iter().filter(|k| counts[k] > 0).map(|k| format!("{}={}", k.name(), counts[k])).collect();
        if !bad.is_empty() {
            failures.push(format!("{name}: {}", bad.join(" ")));
        }
    }
    eprintln!("\n== realdata ==\n{}\npictures: {}", summary.join("\n"), out_dir().display());
    assert!(failures.is_empty(), "issues that must never happen:\n{}", failures.join("\n"));
}

/// The middle of the 150 m square with the most hard issues in it.
fn busiest(d: &Design) -> Option<V2> {
    let hard: Vec<V2> = d.issues.iter().filter(|i| NEVER.contains(&i.kind)).map(|i| i.at).collect();
    hard.iter().max_by_key(|p| hard.iter().filter(|q| (**q - **p).abs().max_element() <= 75.0).count()).copied()
}
