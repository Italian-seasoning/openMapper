//! GTFS feeds: the timetable a transit agency publishes, a zip of CSV files (agency, stops,
//! routes, trips, stop times, calendar). Read here for the GTFS import (Map menu): the stops
//! that lie on the map, the routes through them and their trips of a day, worked out into
//! stops to put down, trips with their running times and departures for the tours.
//!
//! All of it is plain data: [`apply`] puts a [`Plan`] onto the map.

pub mod apply;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use glam::DVec2;

// ------------------------------------------------------------------------------ CSV

/// The records of a CSV text, one after the other: fields split at commas, a quoted field
/// keeping its commas and line breaks, `""` in it a quote. A record ends at a line break
/// (LF or CRLF); blank lines are none.
pub struct Records<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Records<'a> {
    pub fn new(text: &'a str) -> Records<'a> {
        // (a byte order mark is no part of the first column's name)
        Records { s: text.strip_prefix('\u{feff}').unwrap_or(text), i: 0 }
    }
}

impl Iterator for Records<'_> {
    type Item = Vec<String>;

    fn next(&mut self) -> Option<Vec<String>> {
        let b = self.s.as_bytes();
        loop {
            if self.i >= b.len() {
                return None;
            }
            let mut fields = Vec::new();
            let mut cur = String::new();
            let mut quoted = false;
            let mut start = self.i;
            // (the bytes looked at are all ASCII: the slices between them are whole characters)
            loop {
                if self.i >= b.len() {
                    cur.push_str(&self.s[start..]);
                    fields.push(cur);
                    break;
                }
                let c = b[self.i];
                if quoted {
                    if c == b'"' {
                        cur.push_str(&self.s[start..self.i]);
                        if b.get(self.i + 1) == Some(&b'"') {
                            cur.push('"');
                            self.i += 2;
                        } else {
                            quoted = false;
                            self.i += 1;
                        }
                        start = self.i;
                    } else {
                        self.i += 1;
                    }
                    continue;
                }
                match c {
                    b'"' => {
                        cur.push_str(&self.s[start..self.i]);
                        quoted = true;
                        self.i += 1;
                        start = self.i;
                    }
                    b',' => {
                        cur.push_str(&self.s[start..self.i]);
                        fields.push(std::mem::take(&mut cur));
                        self.i += 1;
                        start = self.i;
                    }
                    b'\r' | b'\n' => {
                        cur.push_str(&self.s[start..self.i]);
                        fields.push(cur);
                        self.i += if c == b'\r' && b.get(self.i + 1) == Some(&b'\n') { 2 } else { 1 };
                        break;
                    }
                    _ => self.i += 1,
                }
            }
            if fields.len() == 1 && fields[0].trim().is_empty() {
                continue;
            }
            return Some(fields);
        }
    }
}

/// A CSV file's columns by name, and its records after the header.
struct Table<'a> {
    cols: HashMap<String, usize>,
    rows: Records<'a>,
}

impl<'a> Table<'a> {
    fn new(text: &'a str) -> Table<'a> {
        let mut rows = Records::new(text);
        let cols = rows.next().unwrap_or_default().into_iter().enumerate().map(|(i, c)| (c.trim().to_lowercase(), i)).collect();
        Table { cols, rows }
    }

    fn col(&self, name: &str) -> Option<usize> {
        self.cols.get(name).copied()
    }
}

/// A record's field (trimmed; empty when the file has no such column).
fn field(row: &[String], col: Option<usize>) -> &str {
    col.and_then(|c| row.get(c)).map(|s| s.trim()).unwrap_or("")
}

// ------------------------------------------------------------------------------ dates and times

/// Days from 1 January 1970 of a date.
pub fn day_of(y: i32, m: u32, d: u32) -> i32 {
    // (Howard Hinnant's days_from_civil)
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i32 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i32 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date (year, month, day) of a day from 1 January 1970.
pub fn date_of(z: i32) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i32::from(m <= 2), m, d)
}

/// The day of the week: 0 Monday … 6 Sunday.
pub fn weekday(day: i32) -> usize {
    // (1 January 1970 was a Thursday)
    (day + 3).rem_euclid(7) as usize
}

/// A GTFS date, `YYYYMMDD`; a person's `YYYY-MM-DD` too.
pub fn parse_date(s: &str) -> Option<i32> {
    let s: String = s.trim().chars().filter(|c| *c != '-').collect();
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (y, m, d) = (s[..4].parse().ok()?, s[4..6].parse().ok()?, s[6..].parse().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(day_of(y, m, d))
}

/// A day as `YYYY-MM-DD`.
pub fn date_text(day: i32) -> String {
    let (y, m, d) = date_of(day);
    format!("{y:04}-{m:02}-{d:02}")
}

/// A GTFS time, `H:MM:SS` (past midnight of the service day: 25:10:00 is ten past one the
/// night after), in seconds.
pub fn parse_time(s: &str) -> Option<i32> {
    let mut p = s.trim().split(':');
    let h: i32 = p.next()?.trim().parse().ok()?;
    let m: i32 = p.next()?.trim().parse().ok()?;
    let sec: i32 = p.next().map(|x| x.trim().parse().ok()).unwrap_or(Some(0))?;
    (h >= 0 && (0..60).contains(&m) && (0..61).contains(&sec)).then_some(h * 3600 + m * 60 + sec)
}

// ------------------------------------------------------------------------------ the feed

/// What a route carries, as far as the map cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Bus,
    Trolleybus,
    Tram,
    Other,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Bus, Kind::Trolleybus, Kind::Tram, Kind::Other];

    /// Of a `route_type`: the basic ones and the extended (Europe's HVT) ones.
    pub fn of(route_type: i32) -> Kind {
        match route_type {
            3 | 700..=799 => Kind::Bus,
            11 | 800..=899 => Kind::Trolleybus,
            0 | 900..=999 => Kind::Tram,
            _ => Kind::Other,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Stop {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    /// Within the box asked for when the feed was read: only these stops' calls are kept.
    pub near: bool,
}

#[derive(Debug, Clone)]
pub struct Route {
    pub short_name: String,
    pub long_name: String,
    pub kind: Kind,
}

impl Route {
    /// What the line is called on the map: its number, else its name.
    pub fn number(&self) -> &str {
        if self.short_name.is_empty() { &self.long_name } else { &self.short_name }
    }
}

/// A trip's stop at one of the feed's stops (an index into [`Feed::stops`]), or [`GAP`]:
/// stops far from the map in between.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Call {
    pub stop: u32,
    pub seq: u32,
    /// Arrival and departure, seconds after the service day's midnight (none: the feed
    /// leaves the stop's time to be guessed).
    pub arr: Option<i32>,
    pub dep: Option<i32>,
}

/// A [`Call::stop`] standing for stops far from the map.
pub const GAP: u32 = u32::MAX;

#[derive(Debug, Clone)]
pub struct Trip {
    pub route: usize,
    pub service: usize,
    pub headsign: String,
    pub block: String,
    pub calls: Vec<Call>,
}

/// The days a service runs.
#[derive(Debug, Clone, Default)]
pub struct Service {
    /// Monday … Sunday, between `start` and `end` (days, both included).
    pub days: [bool; 7],
    pub start: i32,
    pub end: i32,
    pub added: HashSet<i32>,
    pub removed: HashSet<i32>,
}

impl Service {
    pub fn runs_on(&self, day: i32) -> bool {
        if self.removed.contains(&day) {
            return false;
        }
        self.added.contains(&day) || (day >= self.start && day <= self.end && self.days[weekday(day)])
    }
}

#[derive(Debug, Clone, Default)]
pub struct Feed {
    pub agencies: Vec<String>,
    pub stops: Vec<Stop>,
    pub routes: Vec<Route>,
    pub trips: Vec<Trip>,
    pub services: Vec<Service>,
}

/// A feed's files by their names (`stops.txt` …): a zip's, or a folder's.
pub fn files_of(path: &Path) -> Result<HashMap<String, String>, String> {
    let mut out = HashMap::new();
    let wanted = |name: &str| -> Option<String> {
        let base = name.rsplit(['/', '\\']).next().unwrap_or(name).to_lowercase();
        matches!(base.as_str(), "agency.txt" | "stops.txt" | "routes.txt" | "trips.txt" | "stop_times.txt" | "calendar.txt" | "calendar_dates.txt").then_some(base)
    };
    if path.is_dir() {
        for e in std::fs::read_dir(path).map_err(|e| e.to_string())?.flatten() {
            if let Some(base) = wanted(&e.file_name().to_string_lossy()) {
                let bytes = std::fs::read(e.path()).map_err(|e| e.to_string())?;
                out.insert(base, String::from_utf8_lossy(&bytes).into_owned());
            }
        }
    } else {
        let mut z = zip::ZipArchive::new(std::fs::File::open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        for i in 0..z.len() {
            let mut f = z.by_index(i).map_err(|e| e.to_string())?;
            let name = f.name().map(|n| n.to_string()).unwrap_or_default();
            if let Some(base) = wanted(&name) {
                let mut bytes = Vec::new();
                f.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
                out.insert(base, String::from_utf8_lossy(&bytes).into_owned());
            }
        }
    }
    for need in ["stops.txt", "routes.txt", "trips.txt", "stop_times.txt"] {
        if !out.contains_key(need) {
            return Err(format!("{need} is missing: is it a GTFS feed?"));
        }
    }
    Ok(out)
}

impl Feed {
    /// The feed of these files. Only the calls at stops `near` says yes to are kept (the
    /// others become gaps): a big city's stop times would fill the memory otherwise.
    pub fn read(files: &HashMap<String, String>, near: impl Fn(f64, f64) -> bool) -> Result<Feed, String> {
        let text = |n: &str| files.get(n).map(String::as_str).unwrap_or("");
        let mut feed = Feed::default();
        let mut t = Table::new(text("agency.txt"));
        let c = t.col("agency_name");
        feed.agencies = t.rows.by_ref().map(|r| field(&r, c).to_string()).filter(|n| !n.is_empty()).collect();

        let mut t = Table::new(text("stops.txt"));
        let (ci, cn, cla, clo, ct) = (t.col("stop_id"), t.col("stop_name"), t.col("stop_lat"), t.col("stop_lon"), t.col("location_type"));
        if ci.is_none() || cla.is_none() || clo.is_none() {
            return Err("stops.txt has no stop_id, stop_lat or stop_lon".into());
        }
        let mut stop_ix: HashMap<String, u32> = HashMap::new();
        for r in t.rows.by_ref() {
            // (stations, entrances and the like are no places a bus stops at)
            if !matches!(field(&r, ct), "" | "0") {
                continue;
            }
            let (Ok(lat), Ok(lon)) = (field(&r, cla).parse::<f64>(), field(&r, clo).parse::<f64>()) else { continue };
            stop_ix.insert(field(&r, ci).to_string(), feed.stops.len() as u32);
            feed.stops.push(Stop { name: field(&r, cn).to_string(), lat, lon, near: near(lat, lon) });
        }

        let mut t = Table::new(text("routes.txt"));
        let (ci, cs, cl, ct) = (t.col("route_id"), t.col("route_short_name"), t.col("route_long_name"), t.col("route_type"));
        let mut route_ix: HashMap<String, usize> = HashMap::new();
        for r in t.rows.by_ref() {
            route_ix.insert(field(&r, ci).to_string(), feed.routes.len());
            feed.routes.push(Route { short_name: field(&r, cs).to_string(), long_name: field(&r, cl).to_string(), kind: Kind::of(field(&r, ct).parse().unwrap_or(3)) });
        }

        let mut service_ix: HashMap<String, usize> = HashMap::new();
        let mut t = Table::new(text("calendar.txt"));
        let names = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
        let cd: Vec<Option<usize>> = names.iter().map(|n| t.col(n)).collect();
        let (ci, cs, ce) = (t.col("service_id"), t.col("start_date"), t.col("end_date"));
        for r in t.rows.by_ref() {
            let id = field(&r, ci).to_string();
            let mut days = [false; 7];
            for (d, c) in days.iter_mut().zip(&cd) {
                *d = field(&r, *c) == "1";
            }
            let s = Service { days, start: parse_date(field(&r, cs)).unwrap_or(i32::MIN), end: parse_date(field(&r, ce)).unwrap_or(i32::MAX), ..Default::default() };
            service_ix.insert(id, feed.services.len());
            feed.services.push(s);
        }
        let mut t = Table::new(text("calendar_dates.txt"));
        let (ci, cd, ce) = (t.col("service_id"), t.col("date"), t.col("exception_type"));
        for r in t.rows.by_ref() {
            let id = field(&r, ci);
            let Some(day) = parse_date(field(&r, cd)) else { continue };
            let k = match service_ix.get(id) {
                Some(k) => *k,
                None => {
                    // (a service of calendar_dates alone: it runs on the days added)
                    service_ix.insert(id.to_string(), feed.services.len());
                    feed.services.push(Service { start: 1, end: 0, ..Default::default() });
                    feed.services.len() - 1
                }
            };
            match field(&r, ce) {
                "1" => feed.services[k].added.insert(day),
                "2" => feed.services[k].removed.insert(day),
                _ => false,
            };
        }

        let mut t = Table::new(text("trips.txt"));
        let (cr, cs, ci, ch, cb) = (t.col("route_id"), t.col("service_id"), t.col("trip_id"), t.col("trip_headsign"), t.col("block_id"));
        let mut trip_ix: HashMap<String, usize> = HashMap::new();
        for r in t.rows.by_ref() {
            let (Some(route), Some(service)) = (route_ix.get(field(&r, cr)), service_ix.get(field(&r, cs))) else { continue };
            trip_ix.insert(field(&r, ci).to_string(), feed.trips.len());
            feed.trips.push(Trip { route: *route, service: *service, headsign: field(&r, ch).to_string(), block: field(&r, cb).to_string(), calls: Vec::new() });
        }

        let mut t = Table::new(text("stop_times.txt"));
        let (ci, cs, cq, ca, cd) = (t.col("trip_id"), t.col("stop_id"), t.col("stop_sequence"), t.col("arrival_time"), t.col("departure_time"));
        for r in t.rows.by_ref() {
            let Some(&k) = trip_ix.get(field(&r, ci)) else { continue };
            let Some(&s) = stop_ix.get(field(&r, cs)) else { continue };
            let seq = field(&r, cq).parse().unwrap_or(0);
            let calls = &mut feed.trips[k].calls;
            if !feed.stops[s as usize].near {
                if calls.last().map(|c| c.stop != GAP).unwrap_or(true) {
                    calls.push(Call { stop: GAP, seq, arr: None, dep: None });
                }
                continue;
            }
            calls.push(Call { stop: s, seq, arr: parse_time(field(&r, ca)), dep: parse_time(field(&r, cd)) });
        }
        for trip in &mut feed.trips {
            trip.calls.sort_by_key(|c| c.seq);
            trip.calls.dedup_by(|b, a| a.stop == GAP && b.stop == GAP);
            // (a trip that never comes near keeps nothing)
            if trip.calls.iter().all(|c| c.stop == GAP) {
                trip.calls = Vec::new();
            }
            trip.calls.shrink_to_fit();
        }
        Ok(feed)
    }

    /// The services running on a day.
    pub fn services_on(&self, day: i32) -> Vec<bool> {
        self.services.iter().map(|s| s.runs_on(day)).collect()
    }

    /// The days the feed's calendar covers (first, last), at most a year and a half of them.
    pub fn span(&self) -> Option<(i32, i32)> {
        let mut lo = i32::MAX;
        let mut hi = i32::MIN;
        for s in &self.services {
            if s.start <= s.end && s.start != i32::MIN && s.end != i32::MAX {
                lo = lo.min(s.start);
                hi = hi.max(s.end);
            }
            for d in &s.added {
                lo = lo.min(*d);
                hi = hi.max(*d);
            }
        }
        (lo <= hi).then(|| (lo, hi.min(lo + 540)))
    }

    /// How many trips coming near run on each day of the feed.
    fn trips_per_day(&self) -> Vec<(i32, usize)> {
        let Some((lo, hi)) = self.span() else { return Vec::new() };
        let mut per_service = vec![0usize; self.services.len()];
        for t in self.trips.iter().filter(|t| !t.calls.is_empty()) {
            per_service[t.service] += 1;
        }
        (lo..=hi).map(|d| (d, self.services.iter().zip(&per_service).filter(|(s, _)| s.runs_on(d)).map(|(_, n)| n).sum())).collect()
    }

    /// Of the days whose day of the week `of` says yes to, the one with the most trips (the
    /// earliest of equals): a normal day, not a holiday.
    pub fn busiest(&self, of: impl Fn(usize) -> bool) -> Option<i32> {
        self.trips_per_day().into_iter().filter(|(d, _)| of(weekday(*d))).max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map(|(d, _)| d)
    }
}

// ------------------------------------------------------------------------------ the plan

/// OMSI's days of a tour (bits 0-6 Monday…Sunday, 7 public holidays, 8 school holidays,
/// 9 school days), as the Lines window sets them.
pub const MON_FRI: i32 = 0x1f | 0x300;
pub const SATURDAY: i32 = 0x20 | 0x300;
pub const SUNDAY: i32 = 0x40 | 0x80 | 0x300;

/// A day whose trips are imported, and the days of the week its tours run on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Day {
    pub date: i32,
    pub mask: i32,
}

/// What to make of the feed.
#[derive(Debug, Clone)]
pub struct Choice {
    /// The routes (indices into [`Feed::routes`]).
    pub routes: HashSet<usize>,
    pub days: Vec<Day>,
    /// Each departure as the feed has it; else as often as on average, from the first to
    /// the last.
    pub exact: bool,
}

/// A stop to put down: one of the feed's, for the trips passing it one way (a stop served
/// both ways gets one on each side of the road).
#[derive(Debug, Clone)]
pub struct PlanStop {
    pub name: String,
    pub at: DVec2,
    /// The way the trips go on from it (world, not normalised; zero: none known).
    pub travel: DVec2,
}

#[derive(Debug, Clone)]
pub struct PlanLine {
    pub name: String,
}

/// One way through the stops of a line, with its running times.
#[derive(Debug, Clone)]
pub struct Pattern {
    pub line: usize,
    /// Its stops, indices into [`Plan::stops`].
    pub stops: Vec<usize>,
    /// Each set of running times: minutes after leaving the first stop, one for each stop
    /// (the last its arrival, the others their departure).
    pub profiles: Vec<Vec<f32>>,
    pub headsign: String,
}

#[derive(Debug, Clone)]
pub struct Departure {
    pub pattern: usize,
    pub profile: usize,
    /// Index into [`Choice::days`].
    pub day: usize,
    /// Minutes after midnight it leaves its first stop and gets to its last.
    pub start: f32,
    pub end: f32,
    pub block: String,
}

/// What the import makes: the stops, the lines, their trips and departures.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub stops: Vec<PlanStop>,
    pub lines: Vec<PlanLine>,
    pub patterns: Vec<Pattern>,
    pub departures: Vec<Departure>,
    /// Stops of the trips chosen that lie off the map.
    pub outside: usize,
}

/// The feed's trips through the map on the days chosen, made into a plan. `place` says
/// where a feed stop lies on the map (none: off it, or too near its edge).
pub fn plan(feed: &Feed, choice: &Choice, place: impl Fn(&Stop) -> Option<DVec2>) -> Plan {
    let mut out = Plan::default();
    let mut placed: HashMap<usize, Option<DVec2>> = HashMap::new();
    let mut off: HashSet<usize> = HashSet::new();
    // (feed stop → its plan stops, one for each way the trips go)
    let mut ways: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut line_of: HashMap<usize, usize> = HashMap::new();
    // (line, its stops) → pattern; each pattern's runs: (day, start s, times s, block)
    let mut pattern_ix: HashMap<(usize, Vec<usize>), usize> = HashMap::new();
    let mut runs: Vec<Vec<(usize, i32, Vec<i32>, String)>> = Vec::new();
    for (di, day) in choice.days.iter().enumerate() {
        let on = feed.services_on(day.date);
        for trip in feed.trips.iter().filter(|t| on[t.service] && choice.routes.contains(&t.route) && t.calls.len() >= 2) {
            // the times, the ones left out guessed between those given
            let times = fill_times(&trip.calls);
            // the stops on the map, in runs between those off it: the longest run is the trip
            let mut best: Vec<(usize, i32)> = Vec::new();
            let mut cur: Vec<(usize, i32)> = Vec::new();
            for (c, t) in trip.calls.iter().zip(&times) {
                let at = if c.stop == GAP {
                    None
                } else {
                    let s = c.stop as usize;
                    let p = *placed.entry(s).or_insert_with(|| place(&feed.stops[s]));
                    if p.is_none() {
                        off.insert(s);
                    }
                    p
                };
                match (at, t) {
                    (Some(_), Some(t)) => {
                        if cur.last().map(|l| l.0) != Some(c.stop as usize) {
                            cur.push((c.stop as usize, *t));
                        }
                    }
                    _ => {
                        if cur.len() > best.len() {
                            best = std::mem::take(&mut cur);
                        }
                        cur.clear();
                    }
                }
            }
            if cur.len() > best.len() {
                best = cur;
            }
            if best.len() < 2 {
                continue;
            }
            // each stop of it one way: the trips going on within a quarter turn of each
            // other share it
            let pts: Vec<DVec2> = best.iter().map(|(s, _)| placed[s].unwrap()).collect();
            let mut stops = Vec::with_capacity(best.len());
            for (i, (s, _)) in best.iter().enumerate() {
                let dir = if i + 1 < pts.len() { pts[i + 1] - pts[i] } else { pts[i] - pts[i - 1] };
                let list = ways.entry(*s).or_default();
                let found = list.iter().copied().find(|k| {
                    let t = out.stops[*k].travel;
                    t.length_squared() < 1e-9 || dir.length_squared() < 1e-9 || t.normalize().dot(dir.normalize()) > 0.0
                });
                let k = match found {
                    Some(k) => k,
                    None => {
                        out.stops.push(PlanStop { name: feed.stops[*s].name.clone(), at: pts[i], travel: DVec2::ZERO });
                        list.push(out.stops.len() - 1);
                        out.stops.len() - 1
                    }
                };
                if dir.length_squared() > 1e-9 {
                    out.stops[k].travel += dir.normalize();
                }
                stops.push(k);
            }
            let line = *line_of.entry(trip.route).or_insert_with(|| {
                out.lines.push(PlanLine { name: feed.routes[trip.route].number().to_string() });
                out.lines.len() - 1
            });
            let p = *pattern_ix.entry((line, stops.clone())).or_insert_with(|| {
                out.patterns.push(Pattern { line, stops, profiles: Vec::new(), headsign: trip.headsign.clone() });
                runs.push(Vec::new());
                out.patterns.len() - 1
            });
            let start = best[0].1;
            runs[p].push((di, start, best.iter().map(|b| b.1 - start).collect(), trip.block.clone()));
        }
    }
    out.outside = off.len();
    // the running times and the departures of each pattern
    for (p, list) in runs.into_iter().enumerate() {
        let n = out.patterns[p].stops.len();
        let minutes = |v: &[i32]| -> Vec<f32> { v.iter().map(|s| (*s as f32 / 60.0).round()).collect() };
        if choice.exact {
            // (the commonest sets of times are the profiles, at most six; a departure of
            // another set takes the one nearest in all)
            let mut count: BTreeMap<Vec<i64>, usize> = BTreeMap::new();
            for r in &list {
                *count.entry(minutes(&r.2).iter().map(|m| *m as i64).collect()).or_default() += 1;
            }
            let mut sets: Vec<(Vec<i64>, usize)> = count.into_iter().collect();
            sets.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            sets.truncate(6);
            out.patterns[p].profiles = sets.iter().map(|s| s.0.iter().map(|m| *m as f32).collect()).collect();
            for (day, start, times, block) in list {
                let m = minutes(&times);
                let profile = (0..sets.len()).min_by(|a, b| distance(&out.patterns[p].profiles[*a], &m).total_cmp(&distance(&out.patterns[p].profiles[*b], &m))).unwrap_or(0);
                let s = start as f32 / 60.0;
                out.departures.push(Departure { pattern: p, profile, day, start: s, end: s + out.patterns[p].profiles[profile][n - 1], block });
            }
        } else {
            // the middle of each stop's times, and the departures evenly spread from the first
            // to the last of each day
            let mut prof = Vec::with_capacity(n);
            for i in 0..n {
                let mut v: Vec<i32> = list.iter().map(|r| r.2[i]).collect();
                v.sort();
                prof.push((v[v.len() / 2] as f32 / 60.0).round());
            }
            for i in 1..n {
                prof[i] = prof[i].max(prof[i - 1]);
            }
            let total = prof[n - 1];
            out.patterns[p].profiles = vec![prof];
            for d in 0..choice.days.len() {
                let mut starts: Vec<i32> = list.iter().filter(|r| r.0 == d).map(|r| r.1).collect();
                starts.sort();
                let Some((first, last)) = starts.first().zip(starts.last()) else { continue };
                let k = starts.len();
                let every = if k > 1 { (last - first) as f32 / (k - 1) as f32 / 60.0 } else { 0.0 };
                for j in 0..k {
                    let s = (*first as f32 / 60.0 + every * j as f32).round();
                    out.departures.push(Departure { pattern: p, profile: 0, day: d, start: s, end: s + total, block: String::new() });
                }
            }
        }
    }
    out.departures.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pattern.cmp(&b.pattern)));
    out
}

/// How far apart two sets of times are.
fn distance(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum()
}

/// Each call's time (its departure, the last its arrival), the ones the feed leaves out
/// guessed between the ones before and after it by their order; a gap has none.
fn fill_times(calls: &[Call]) -> Vec<Option<i32>> {
    let n = calls.len();
    let mut t: Vec<Option<i32>> = calls.iter().enumerate().map(|(i, c)| if c.stop == GAP { None } else if i + 1 == n { c.arr.or(c.dep) } else { c.dep.or(c.arr) }).collect();
    let known: Vec<usize> = (0..n).filter(|i| t[*i].is_some()).collect();
    for w in known.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (ta, tb) = (t[a].unwrap(), t[b].unwrap());
        for i in a + 1..b {
            if calls[i].stop != GAP {
                t[i] = Some(ta + (tb - ta) * (i - a) as i32 / (b - a) as i32);
            }
        }
    }
    t
}

/// The departures of a line on a day put into tours, each a list of indices into
/// `departures` one after the other: those with the same block in one (as the feed says a
/// vehicle runs them); else each into the first tour free by then (`turn` minutes after its
/// last trip) whose last trip ended within `reach` metres of where it starts, or a new one.
pub fn tours(plan: &Plan, line: usize, day: usize, turn: f32, reach: f64) -> Vec<Vec<usize>> {
    let mut list: Vec<usize> = (0..plan.departures.len()).filter(|i| plan.departures[*i].day == day && plan.patterns[plan.departures[*i].pattern].line == line).collect();
    list.sort_by(|a, b| plan.departures[*a].start.total_cmp(&plan.departures[*b].start));
    let first_at = |d: &Departure| plan.stops[plan.patterns[d.pattern].stops[0]].at;
    let last_at = |d: &Departure| plan.stops[*plan.patterns[d.pattern].stops.last().unwrap()].at;
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut blocks: HashMap<&str, usize> = HashMap::new();
    for i in list {
        let d = &plan.departures[i];
        if !d.block.is_empty() {
            if let Some(&k) = blocks.get(d.block.as_str()) {
                let last = &plan.departures[*out[k].last().unwrap()];
                if last.end <= d.start {
                    out[k].push(i);
                    continue;
                }
            }
        }
        let free = out.iter().position(|t| {
            let last = &plan.departures[*t.last().unwrap()];
            (last.block.is_empty() || d.block.is_empty() || last.block == d.block) && last.end + turn <= d.start && (last_at(last) - first_at(d)).length() <= reach
        });
        let k = match free {
            Some(k) if d.block.is_empty() => {
                out[k].push(i);
                k
            }
            _ => {
                out.push(vec![i]);
                out.len() - 1
            }
        };
        if !d.block.is_empty() {
            blocks.insert(d.block.as_str(), k);
        }
    }
    out
}
