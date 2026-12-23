# Map generator: a whole map from OpenStreetMap, LiDAR and terrain data

The generator replaces the old OSM import (one way = one road, buildings fitted one by one, trees
sown in outlines). It reads every source as **evidence**, builds one **plan** of the map a mapper
would draw from it, shows the plan, and lays it in one undo step. Everything heavy runs on a
background thread on plain data; the editor is touched only to lay the finished plan.

```
sources ──► Evidence ──► interpret ──► Plan ──► preview ──► lay (one undo step) ──► map check
 OSM (Overpass / .osm / .json, cached)        roads · junctions · buildings · vegetation ·
 LiDAR surface (crate::lidar::Surface)        water · stops · terrain
 terrain heights (AWS Terrarium), imagery
```

## Modules (`src/mapgen/`)

| File | What it does |
| --- | --- |
| `mod.rs` | `Options`, `Evidence`, `Plan`, `Progress`; `interpret(&Evidence, &Options, &Catalogue, &Progress) -> Plan` (pure, threaded); `lay(&mut Editor, &mut Assets, &Plan) -> Report` |
| `osm.rs` | One Overpass query for everything the generator uses (highways, railways, buildings, landuse / natural / leisure, single trees and tree rows, water, PT stops), multipolygon relations assembled into rings; `.osm` XML and Overpass JSON files read the same way; answers cached on disk by bbox |
| `roads.rs` | OSM ways and points → the input of the road network designer (`crates/roadnet`, see [roadnet.md](roadnet.md)), which plans the whole network at once: topology, streets, cross-sections and styles, junction and roundabout layouts, fitted axes, bridge heights, lamps, street trees, furniture. The plan is checked before anything is laid |
| `buildings.rs` | footprints → `BuildingPlan` (height, roof, use, catalogue model or a made one) |
| `green.rs` | woods, parks, scrub, grass, rows, single trees and LiDAR canopy → `TreePlan`s |
| `furniture.rs` | the design's lamps, street trees and furniture given the installation's models; fences and walls |
| `ground.rs` | land use → the ground painted (grass, forest floor, fields, sand, gravel) |
| `catalogue.rs` | what the installation offers, read once from the `Library`: road types with their widths and lanes, buildings with their sizes, trees with their heights |
| `ui_mapgen.rs` (in `src/`) | the window: sources, what to make, preview, Generate |

## Smart readings of OSM

OSM draws a network for navigation. The generator reads it as a road designer would:

* **Divided roads.** Two carriageways running opposite each other 6–40 m apart are one divided road
  (a four-lane highway, not two roads): one-way pairs as tagged, motorways and trunk roads
  (implicitly one-way in OSM), and two ways of the same `name` / `ref` running side by side even where
  their ends do not line up (they are cut at the cross streets). The median is the distance between
  them less the carriageways; LiDAR or imagery confirm it.
* **Lanes.** `lanes`, `lanes:forward` / `lanes:backward`, `width`, `turn:lanes`; else the class and
  whether the road is divided (motorway 2+2, trunk divided 2+2, primary 2+2 in towns, 1+1 out of town,
  residential 1+1, service one lane). A LiDAR or imagery measure of the carriageway wins over a guess,
  never over a tag.
* **Sidewalks** drawn as separate footways beside a road are taken into the road's cross-section
  (`street_model`), `sidewalk=*` tags give them where none are drawn; crossings become zebras.
* **Slip roads, roundabouts, dual-carriageway junctions** are kept as such (merges and diverges, one
  plate across both carriageways).
* **Noise**: nodes within 1.5 m merged, pieces under 2 m dropped, axes fitted as tangent-continuous
  straights and arcs (`street_model::fit_g1`).

## Buildings

Height: `height` > `building:levels` (+ `roof:levels`) > LiDAR (the 80th percentile of the height
above ground inside the footprint, shrunk by 1 m from its edge) > what its kind usually is. Use from
`building=*` and the landuse around it. The catalogue model whose ground plan and height fit best
(rotated to the footprint's main axis, its front to the nearest street) is placed when its misfit is
small; otherwise a model is **made**: the footprint extruded to its height with a roof by kind
(flat for blocks and industry, gabled / hipped for houses), walls textured by use and storey height.
Made models are kept in the content folder and shared by identical footprints.

## Junctions and road markings

Generated maps are laid by `Editor::build_design` (`src/editor/design_build.rs`) exactly as
the road network designer planned them: each junction's arms (heading, offset, reach,
corners, crosswalks, stop lines, turn pockets, refuges, slip lanes) are decided first, and
every street is fitted as straights and arcs from one arm's end to the other's, so roads
are never cut back, bent or snapped afterwards. Roundabouts are made at the designed size.
Streets on bridges stand 6.5 m up per level with their approaches ramping up at 5 %;
tunnels run 7 m below the ground per level and ramp down the same way (the ground is not
opened over them, but their junctions and links stay whole). Two arms within about 30° of
each other part as a narrow Y fork. Each distinct cross-section becomes its own road type, named after
its style (three or more looks per region and class, chosen by the street's name). Painted
roads are cut into pieces a whole number of dash periods long, so the dashes run on across
the joints (they restart only where a straight meets an arc).

In the editor, the junction tools work as follows: the generator tries the standard angles first. If the approaches cannot fit, it tries the
mapped headings and layouts with minimum gaps of 45°, 35° and 25°. Each road can meet the
junction at its own offset. In the junction editor, select an arm and drag the square on
its end to move the connection while keeping its heading. Drag the circle to rotate it.
The **New** menu includes staggered, six-arm and eight-arm layouts.

A `highway=traffic_signals` node within 18 m of a junction requests signal control unless
it marks a pedestrian crossing. Signals and mini roundabouts work independently of the
**Zebra crossings** option. Streets whose source ways all specify `lane_markings=no`
keep their road surface free of lane lines.

With crossings enabled, the generator matches crossing nodes and crossing ways to nearby
roads. Within 32 m of a junction the crossing belongs to one approach. Elsewhere a mapped
crossing gets a 3.5 m strip of road with zebra markings, following the fitted curves.
This strip adds paint only. It preserves the road's existing paths. Explicitly unmarked
crossings and `crossing:markings=no` suppress nearby inferred markings.

## Street furniture and street trees

* **Street lamps** 0.6 m behind the kerb in even steps (25–35 m by class), clear of junctions,
  zebras and path mouths; both sides of a divided or wide (≥ 12 m) street, out of step, or a row
  on a wide grass median; OSM's own `highway=street_lamp` nodes replace them where mapped. The
  arm is turned over the road whatever axis the lamp model has it on (read from its bounds).
  The installation's lamp model, else openMapper's own lamp (`crate::signal_maker::street_lamp`).
* **Street trees** only in grass verges (≥ 1.5 m) and grass medians, in even steps between the
  lamps, clear of junctions, zebras and driveways.
* **Benches, bins, hydrants, bollards, post boxes, bicycle stands** where OSM has them, each turned
  to the street it stands by, with a model of the installation of that kind.
* **Fences and walls** where OSM draws them (`barrier=fence|railing|wall|retaining_wall`), with the
  installation's fence and wall decoration splines, straight from corner to corner, cut where they
  would cross a roadway and at the map's edge.

## The ground

Land use paints the ground: grass (parks, lawns, meadows, cemeteries, pitches), forest floor
(woods, scrub), fields (farmland, allotments), sand (beaches) and gravel (railway land, industrial
yards, quarries). Each kind uses a ground texture of the installation whose name says what it is
(`gras`, `wiese`, `waldboden`, `acker`, `sand`, `schotter`…) on a layer of its own; the map's own
layer of that kind is used when it has one.

## Vegetation

Woods, parks, scrub, orchards, grass, hedges and tree rows from OSM; single trees from `natural=tree`.
With LiDAR, the canopy (non-ground points 2–45 m above ground outside buildings, or classes 3–5)
gives the trees themselves: local maxima of the canopy height are trees, their heights pick the
model and its scale. Without LiDAR, woods are sown by density (forest 1 per 25 m², park 1 per 120 m²)
with leaf type from `leaf_type`. Nothing is put on roads, rails, buildings or water.

## Building parts

`building:part` areas (a church's tower, a dome, a lower wing) are made each with its own height,
`min_height` and roof, as blosm makes them; a building whose outline is at least half covered by
parts is made of its parts alone. A part with no roof shape of its own is flat; a part takes its
building's kind and colours where it has none.

## Laying

Order: terrain (LiDAR ground or terrain tiles) → water → roads and junctions (the ground follows the
roads; lit junctions and crossings made with them) → buildings → vegetation → street lamps and
furniture → the ground painted by land use → stops. Tiles missing under the plan are added. One undo step;
the map check runs after and its findings are listed in the report.

## Speed and correctness

* The plan is made on worker threads from plain data (no editor state) and is deterministic: the same
  sources and options give the same map. Unit tests cover every reading above on small made-up data.
* Overpass answers are cached (`<cache>/osm/<bbox hash>.json`), so a second run is offline.
* Each laying step is bounded: no step touches anything outside the plan's tiles.
