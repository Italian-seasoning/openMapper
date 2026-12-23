# Road network designer (`crates/roadnet`): the contract

The map generator's roads are designed by `crates/roadnet`, a pure crate (no editor, no
assets): OpenStreetMap ways in, a complete road **design** out. The app (`src/mapgen/`) only
lays what the design says. This replaces the old way of laying every street to its node and
then cutting, bending and patching it onto junction plates by trial and error: the source of
roads running into each other, gaps, "noodles", crooked junctions and wrongly turned lamps.

```text
Input ─► A topo ─► B streets ─► C section ─► D junction ─► E align ─► F check ─► G props ─► Design
         graph      streets,     cross-       arms, reach,   axes as      invariants  lamps, trees,
                    rings,       sections,    corners,       straights    (asserted   furniture,
                    divided,     styles       clusters,      + arcs       by tests)   sowing
                    paths                     roundabouts    between arms
```

**Geometry is decided before anything is laid.** Junctions are laid out first (stage D): each
arm's heading, shift and *reach* (how far out from the centre the street begins). Then each
street is fitted (stage E) to run exactly from one arm's end to the other's, tangent to both.
Nothing is ever snapped, searched for nearby, cut back or bent afterwards.

## Conventions

* World metres, x east, y north. Headings in degrees clockwise from north (`geom::dir(0) =
  (0, 1)`, `geom::dir(90) = (1, 0)`). "Right" is 90° clockwise. A `Seg`'s radius > 0 turns right.
* Sides of a street: index 0 left, 1 right, looking from its `from` node to its `to` node.
* Everything is deterministic: no `HashMap` iteration order may leak into results (sort, or use
  `BTreeMap`); randomness only through `geom::hash01(a, b, seed)`.
* No panics on any input: bad data is dropped or simplified and said in `notes`.
* `geom.rs` and `input.rs` are shared: do not change existing items there. Add helpers you need
  to your own module.

## Stage A: topology (`topo.rs`)

`topo::build(&Input) -> Graph`.

* Takes every way with `highway=*` except non-ways (`construction`, `proposed`, `planned`,
  `abandoned`, `razed`, `platform`, `corridor`, `elevator`, `raceway`, `bus_stop`, `services`,
  `rest_area`), `area=yes`, `service=parking_aisle|drive-through|emergency_access`. A
  `pedestrian`/`footway`/`service` way that buses use (`bus|psv|trolleybus=yes|designated`)
  is a road (`Busway`). `oneway=-1` turned round with its side tags swapped; motorways,
  motorway links and roundabouts are one-way.
* Nodes of the graph: way ends, OSM nodes shared by two or more ways, and where the clip cuts a
  way (`map_edge`). Ways are split there into edges. **Degree counts roads and paths
  separately**: a footway touching a road never splits the road or makes a junction of it;
  paths are split only where paths meet paths (or reach a road).
* OSM nodes of roads closer than 1 m are merged; road edges shorter than 0.5 m collapse;
  duplicate edges (same two nodes, overlapping) are kept once.
* Two road edges crossing on the plane with no shared node, both at grade (`layer` equal, no
  `bridge`/`tunnel`): a node is inserted (OSM forgot it).
* Everything outside the clip is dropped; a way across the clip's edge ends exactly on it.
* Node flags: `signals` (`highway=traffic_signals` on the node, not `crossing=traffic_signals`),
  `crossing`, `mini_roundabout`.

## Stage B: streets (`streets.rs`)

`streets::build(&Graph, &Input) -> StreetNet`.

* Road edges chain into streets through nodes where exactly two road edges meet and they agree
  (kind, link, oneway direction, layer, bridge, tunnel). Where they do not agree, two streets
  meet end to end at that node (the junction stage joins them, tangent).
* **Divided roads**: two one-way edges/chains running opposite, parallel (within 20°), 5–40 m
  apart over ≥ 60 % of the shorter's length, of the same kind (or same `name`/`ref`), are one
  street: axis down the middle, `divided = Some(distance)`. The two carriageways are cut at
  matching places (a cross street's two nodes on them are one street node, `SNode::graph`
  lists both); the cross street's piece over the median is dropped; U-turn connectors across
  the median (short ways joining the two carriageways) are dropped. Where the carriageways
  merge into one undivided road the divided street and the undivided one meet end to end.
* **Roundabouts**: a closed cycle of `junction=roundabout|circular` edges whose points lie on
  a circle (rms residual ≤ 12 % of the radius, radius 6–70 m) is a `Ring` with a new street
  node at its centre. Its own edges become streets with `ring = Some(i)` (not laid as roads).
  Every street that ran onto the ring is cut where it reaches the ring's outer edge
  (axis radius + half its width + 2 m) and continued straight to the centre node, so its
  last stretch points at the centre. Non-circular gyratories stay ordinary one-way streets.
* **Merges**: a `link` street meeting a main road at a node where the main road runs through
  and the link leaves/joins at less than 35° → `Merge`.
* **Sidewalks**: `sidewalk=both|left|right|no|none|separate`, `sidewalk:left|right|both`,
  `sidewalk:*:width` → `Sidewalk`. A footway (`footway=sidewalk`, or an untagged footway)
  running beside a street (2–15 m off its axis, within 25° of its direction, for ≥ 70 % of its
  length) is that street's sidewalk: it is taken out of the paths and the street's side gets
  `Sidewalk::Yes(Some(width))` (width = distance − half roadway, clamped 1.5–5 m).
* **Paths**: footway/path/cycleway/steps/pedestrian edges (not sidewalks) chained through
  path nodes of degree 2 into `PathLine`s; `footway=crossing` (or a path whose middle crosses
  a road's carriageway) is `crossing = true`.
* Dropped: service roads lying along a street (≥ 70 % within the street's half width + 4 m);
  road stubs under 12 m with a free end at a junction; isolated service pieces under 35 m.
* Streets never overlap each other except at their common nodes.

## Stage C: cross-sections and styles (`section.rs`)

`section::sections(&StreetNet, &Input) -> Vec<Section>` (one per street, rings included).

* Lanes: `lanes`, `lanes:forward|backward` (divided: each carriageway's) > `width` tag /
  lane width (capped by the class: never more lanes than a road of the kind has, +1 on main
  roads) > the region's usual lanes for the kind.
* Lane widths are real: motorway 3.75, trunk/primary/secondary 3.5, tertiary 3.25–3.5,
  residential/unclassified 3.0–3.25, living street / service 2.75–3.0. Minimum kerb-to-kerb:
  service one-way 4.0 (two-way 5.5), residential 6.0, tertiary 6.5, secondary+ 7.0. **Roads
  are never narrower than a real road of their kind** (the old generator's 3.4 m-per-lane
  undivided residential streets looked like paths).
* Sides: kerb (urban 0.15; PostSoviet 0.18; rural/track 0), shoulder or parking strip, verge
  (grass between kerb and sidewalk), sidewalk (urban main 3–4.5 m, street 2–3 m, service 0–1.5;
  `Sidewalk::No` → 0; `Sidewalk::Yes(w)` → w).
* **Styles**: per region at least three looks for each class (e.g. PostSoviet avenue with grass
  median and wide verges / avenue with kerbed median / street with paving sidewalks / yard drive
  with no kerb…; CentralEurope street with parking strips / with verge and trees / old-town sett
  …). The choice is deterministic: hashed from the street's `name` (else its first way id) with
  the seed, so one named street keeps one look along its length, and neighbouring streets vary.
* Streets meeting end to end with the same name and kind get the same section (no width jumps
  along a street); a change of lanes keeps the style.
* Markings: by class and region (centre dashed/solid/double, lane dashed, edge lines on main
  roads; none on service/living/track or `lane_markings=no`; yellow centre in NorthAmerica).

## Stage D: junctions (`junction.rs`)

`junction::layout(&StreetNet, &[Section], &Input) -> Layout`.

* A junction at every street node with ≥ 3 streets, at every ring's centre node
  (`Roundabout`) and at `mini_roundabout` nodes. A node of two streets: both ends are
  `EndAt::Joined` to each other. One street: `DeadEnd`. `map_edge`: `MapEdge`.
* **Arms**: heading = the street's direction leaving the node, read robustly over its first
  10–25 m (not the first OSM segment); `shift` = 0 unless the arm's axis misses the centre (a
  complex junction). Arms sorted clockwise. `section` = the street's section as seen looking
  out along the arm (`Section::reversed()` when the street's `to` end is here).
* **Corners**: kerb radius by the two arms' classes (main–main 12–15 m, main–street 10,
  street–street 8, service 5–6, PostSoviet a little larger), smaller only where the angle
  between the arms leaves no room.
* **Reach**: from the centre to where the street begins, along the arm: past both corner
  fillets' tangent points (the kerb line of this arm against the neighbour's kerb line, filleted
  with the corner radius: the same construction as `src/cjunction/geom.rs`
  `Junction::plan()` uses, so the app's junction object never needs more than the reach given),
  past the crosswalk and stop line when there are any, +1 m; and at least far enough that the
  arm's whole band (roadway + sidewalks) clears every other arm's band.
* **Clusters**: two junctions joined by a street shorter than their two reaches + 6 m are one
  `Complex` junction (the street between them absorbed, `absorbed` lists it); centre between
  them; the outer arms keep their headings with their `shift`. Repeat until no street is too
  short. A cluster wider than 70 m is not made: its corners are made smaller instead (noted).
* **Control**: `Lights` when a signals node (graph node flag or an input point
  `highway=traffic_signals`) lies within 20 m; `Priority` when one pair of arms runs straight
  through (deflection < 35°) and outranks the rest (`Kind::rank`); else `Uncontrolled`.
  Major arms get no stop line; minor ones do.
* **Crosswalks**: an arm whose street has a crossing (node or crossing way) within reach + 10 m,
  and every arm of class ≤ 1 at `Lights`.
* **Roundabouts**: `RingLayout` from the `Ring` (outer kerb radius = axis radius + half ring
  width; ring width = lanes × 4.5 on rings under 20 m, lanes × 4.0 otherwise; flare 8–15 m;
  splitter islands on class ≤ 1 arms; grass island over 8 m). Arms radial, shift 0, reach ≥
  outer radius + flare + 4 m (+ crosswalk).
* **Merges**: `Merge` junctions for `StreetNet::merges`: reach long enough that the ramp's
  roadway has parted from the main road's (lateral separation = both half widths + 0.5 m).
* `outline`: the paved area (roadway with filleted corners, and the corner sidewalks) as a
  ring.
* **Guarantees**: no two arms of one junction overlap beyond their reach; no two junctions'
  outlines overlap; every street left between two junctions is at least 4 m long between its
  arm ends.

## Stage E: alignment (`align.rs`)

`align::fit(line, start: Option<Frame>, end: Option<Frame>, Fit) -> Vec<Seg>`.

* Straights and circular arcs, tangent-continuous at every joint (gap < 1 mm, heading break
  < 0.01°). Exactly on the given end frames.
* Follows OSM's line within `tolerance` away from the ends (where the frames force a turn the
  first/last stretch may leave it).
* No arc sharper than `min_radius` where the frames allow it; where they do not (a short street
  between two arms at odd headings), the gentlest S or C that joins them (biarc).
* **No noodles**: OSM's node noise is not followed. The line is simplified first; a straight
  stays one straight; a bend is one arc (or straight-arc-straight); never a chain of tiny
  arcs turning back and forth. Pieces ≥ `min_piece` unless the street is shorter.

## Stage F: checks (`check.rs`, `svg.rs`, `tests/realdata.rs`)

`check::check(&Design) -> Vec<Issue>` finds every `IssueKind`. `tests/realdata.rs` designs
every extract in `crates/roadnet/fixtures/` and **asserts zero issues of the kinds that must
never happen** (BrokenAxis, OffArm, Overlap, JunctionsOverlap, PathOnRoad, Wobble) and writes
`target/roadnet-svg/<name>.svg` (+ `.png` via `qlmanage -t -s 2400`) for looking at.
`svg::draw` draws roadways (by surface), kerbs, verges, sidewalks, medians, lane markings,
junction outlines and arm ends, paths, props (lamps with their facing), and issues as red
circles.

## Stage G: props (`props.rs`)

`props::street_props(&Design, &Input) -> Vec<Prop>`; `props::sow(...)`; `Keepout`.

* Placed along the **designed** axis (`geom::chain_at`), never along OSM's lines: a roadside
  thing at (street, s, side, offset) takes the street's tangent there, so it is always at the
  kerb and turned to the road.
* **Lamps** on the sidewalk (or verge) 0.5–0.8 m behind the kerb, every 25–35 m by class,
  facing the road (heading = towards the road, perpendicular to it); both sides (staggered) on
  divided or ≥ 12 m roads, else one side; on wide grass medians a central row is allowed.
  None on a junction's outline or within 6 m of an arm's end, none on a zebra, none on a
  driveway mouth. OSM's `highway=street_lamp` nodes near a street replace the street's made
  ones and are snapped to the same offset and facing.
* **Street trees** only in a verge ≥ 1.5 m (or a grass median ≥ 3 m), every 8–12 m, not
  within 10 m of a junction, not on a lamp (≥ 4 m apart).
* OSM furniture (bench, bin, post box, hydrant, bollard, bicycle stand) snapped off the
  roadway onto the sidewalk or verge, facing its street.
* `Keepout::of_design`: every street's full band (with sidewalks), every junction outline,
  every path's band. `sow` uses a Poisson-disk pattern (no grids, no clumps), deterministic.
* Nothing ever stands on a roadway or a path.

## The design (`design.rs`)

`design(&Input, &Options) -> Design` runs the stages. `fit_streets` gives each street its frames
from `Layout::ends` (a junction arm's end frame; a joined node's shared point and mean heading;
a free end OSM's point) and fits it. `cut_paths` cuts the footpaths where they run onto a street's
band or a junction's outline, so they end at the sidewalk's outer edge and never cross a
roadway (crossings are zebras). `zebras` places mid-block crossings.

## Working on the crate

* `cd crates/roadnet && cargo test` (fast: the crate has four small dependencies).
* Real extracts: `crates/roadnet/fixtures/{moscow,spandau,mkad,evry,milton}.osm` (OSM API
  `map` answers, ~1.6 km squares; Milton Keynes drives on the left). `fixture::load(name,
  half)` reads one with its middle square of `half` metres each way as the clip.
* Look at what you make: write an SVG with `svg::draw` and turn it into a PNG with
  `qlmanage -t -s 2400 -o <dir> <file.svg>`, then open the PNG.
