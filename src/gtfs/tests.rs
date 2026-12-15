use std::collections::{HashMap, HashSet};

use glam::DVec2;

use super::*;

/// A tiny feed: bus 10 through three stops on a straight street, there and back on
/// weekdays (once coming from far away), and tram 1 on Saturdays.
fn files() -> HashMap<String, String> {
    let mut f = HashMap::new();
    f.insert("agency.txt".into(), "\u{feff}agency_id,agency_name\r\nA,\"Town Transport, Ltd\"\r\n".into());
    f.insert(
        "stops.txt".into(),
        "stop_id,stop_name,stop_lat,stop_lon,location_type\nS1,\"Main \"\"Square\"\"\",0.000,0.0,0\nS2,Market,0.001,0.0,\nS3,Station,0.002,0.0,0\nFAR,Elsewhere,10.0,10.0,0\nST,A station,0.0,0.0,1\n".into(),
    );
    f.insert("routes.txt".into(), "route_id,route_short_name,route_long_name,route_type\nR10,10,Square - Station,3\nT1,1,Tram,0\n".into());
    f.insert("calendar.txt".into(), "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\nWK,1,1,1,1,1,0,0,20260105,20260118\nSA,0,0,0,0,0,1,0,20260105,20260118\n".into());
    // (Monday 12 January has no weekday service, but an extra one)
    f.insert("calendar_dates.txt".into(), "service_id,date,exception_type\nWK,20260112,2\nXX,20260112,1\n".into());
    f.insert("trips.txt".into(), "route_id,service_id,trip_id,trip_headsign,block_id\nR10,WK,a,Station,\nR10,WK,b,Square,\nR10,WK,c,Station,\nT1,SA,t,Station,\nR10,XX,x,Station,\n".into());
    f.insert(
        "stop_times.txt".into(),
        [
            "trip_id,arrival_time,departure_time,stop_id,stop_sequence",
            "a,08:00:00,08:00:00,S1,1",
            "a,,,S2,2",
            "a,08:10:00,08:10:00,S3,3",
            "b,08:20:00,08:20:00,S3,1",
            "b,08:25:00,08:25:00,S2,2",
            "b,08:30:00,08:30:00,S1,3",
            // (listed out of order, coming from far away, and past midnight)
            "c,24:10:00,24:10:00,S2,3",
            "c,23:00:00,23:00:00,FAR,1",
            "c,24:00:00,24:00:00,S1,2",
            "c,24:20:00,24:20:00,S3,4",
            "t,10:00:00,10:00:00,S1,1",
            "t,10:06:00,10:06:00,S3,2",
            "x,07:00:00,07:00:00,S1,1",
            "x,07:10:00,07:10:00,S3,2",
        ]
        .join("\r\n"),
    );
    f
}

fn feed() -> Feed {
    Feed::read(&files(), |lat, _| lat < 1.0).unwrap()
}

/// Metres east and north of (0, 0), near enough.
fn place(s: &Stop) -> Option<DVec2> {
    (s.lat < 1.0).then(|| DVec2::new(s.lon * 111_000.0, s.lat * 111_000.0))
}

#[test]
fn gtfs_csv_keeps_quotes_commas_and_line_breaks() {
    let rows: Vec<Vec<String>> = Records::new("\u{feff}a,b,c\r\n1,\"x, y\",\"say \"\"hi\"\"\"\r\n\r\n2,\"two\nlines\",\n3").collect();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0], vec!["a", "b", "c"]);
    assert_eq!(rows[1], vec!["1", "x, y", "say \"hi\""]);
    assert_eq!(rows[2], vec!["2", "two\nlines", ""]);
    assert_eq!(rows[3], vec!["3"]);
}

#[test]
fn gtfs_dates_and_times() {
    assert_eq!(day_of(1970, 1, 1), 0);
    assert_eq!(weekday(0), 3);
    let d = parse_date("20260107").unwrap();
    assert_eq!(date_of(d), (2026, 1, 7));
    assert_eq!(weekday(d), 2);
    assert_eq!(parse_date("2024-02-29").map(date_text).as_deref(), Some("2024-02-29"));
    assert_eq!(parse_date("2024-13-01"), None);
    assert_eq!(parse_time("25:10:00"), Some(25 * 3600 + 600));
    assert_eq!(parse_time(" 7:05:30"), Some(7 * 3600 + 330));
    assert_eq!(parse_time(""), None);
}

#[test]
fn gtfs_feed_is_read() {
    let f = feed();
    assert_eq!(f.agencies, vec!["Town Transport, Ltd"]);
    // (the station is no stop)
    assert_eq!(f.stops.len(), 4);
    assert_eq!(f.stops[0].name, "Main \"Square\"");
    assert!(!f.stops[3].near);
    assert_eq!(f.routes[1].kind, Kind::Tram);
    assert_eq!(Kind::of(700), Kind::Bus);
    assert_eq!(Kind::of(800), Kind::Trolleybus);
    // trip c: sorted, the far stop a gap at its start
    let c = &f.trips[2];
    assert_eq!(c.calls.iter().map(|c| c.stop).collect::<Vec<_>>(), vec![GAP, 0, 1, 2]);
    // the calendar and its exceptions
    let wed = parse_date("20260107").unwrap();
    let mon12 = parse_date("20260112").unwrap();
    let sat = parse_date("20260110").unwrap();
    // (calendar.txt's in order, then those of calendar_dates.txt alone)
    let (wk, xx) = (0, 2);
    assert!(f.services[wk].runs_on(wed));
    assert!(!f.services[wk].runs_on(mon12));
    assert!(!f.services[wk].runs_on(sat));
    assert!(f.services[xx].runs_on(mon12));
    assert!(!f.services[xx].runs_on(wed));
    // (the busiest weekday is the first with all three trips)
    assert_eq!(f.busiest(|d| d < 5).map(date_text).as_deref(), Some("2026-01-05"));
    assert_eq!(f.busiest(|d| d == 5).map(date_text).as_deref(), Some("2026-01-10"));
}

#[test]
fn gtfs_plan_puts_a_stop_each_way_and_times_from_the_feed() {
    let f = feed();
    let wed = parse_date("20260107").unwrap();
    let choice = Choice { routes: HashSet::from([0]), days: vec![Day { date: wed, mask: MON_FRI }], exact: true };
    let p = plan(&f, &choice, place);
    assert_eq!(p.lines.len(), 1);
    assert_eq!(p.lines[0].name, "10");
    // S1, S2, S3 northwards and S3, S2, S1 southwards: six stops, one each side
    assert_eq!(p.stops.len(), 6);
    // (the far stop is no part of it: its call was dropped when the feed was read)
    assert_eq!(p.outside, 0);
    let north: Vec<&PlanStop> = p.stops.iter().filter(|s| s.travel.y > 0.0).collect();
    assert_eq!(north.len(), 3);
    // trips a and c share their way; b goes back
    assert_eq!(p.patterns.len(), 2);
    assert_eq!(p.departures.len(), 3);
    let a = &p.patterns[0];
    // (Market's time, left out, is guessed halfway)
    assert_eq!(a.profiles[0], vec![0.0, 5.0, 10.0]);
    // trip c starts at S1 past midnight: 24:00
    let starts: Vec<f32> = p.departures.iter().map(|d| d.start).collect();
    assert_eq!(starts, vec![480.0, 500.0, 1440.0]);
    assert_eq!(p.departures[0].end, 490.0);
}

#[test]
fn gtfs_headway_spreads_the_departures_evenly() {
    let f = feed();
    let wed = parse_date("20260107").unwrap();
    let choice = Choice { routes: HashSet::from([0]), days: vec![Day { date: wed, mask: MON_FRI }], exact: false };
    let p = plan(&f, &choice, place);
    let north: Vec<f32> = p.departures.iter().filter(|d| d.pattern == 0).map(|d| d.start).collect();
    // (08:00 and 24:00: two, the first and the last)
    assert_eq!(north, vec![480.0, 1440.0]);
    assert_eq!(p.patterns[0].profiles.len(), 1);
}

#[test]
fn gtfs_tours_follow_a_bus_there_and_back() {
    let f = feed();
    let wed = parse_date("20260107").unwrap();
    let choice = Choice { routes: HashSet::from([0]), days: vec![Day { date: wed, mask: MON_FRI }], exact: true };
    let p = plan(&f, &choice, place);
    // a (08:00-08:10 to the station), b (08:20 back), c (24:00 from the square): one bus
    let t = tours(&p, 0, 0, 3.0, 400.0);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].len(), 3);
    // with no time to turn at the station b needs a second bus
    let t = tours(&p, 0, 0, 15.0, 400.0);
    assert_eq!(t.len(), 2);
}

#[test]
fn gtfs_tram_on_saturdays_only() {
    let f = feed();
    let sat = parse_date("20260110").unwrap();
    let choice = Choice { routes: HashSet::from([0, 1]), days: vec![Day { date: sat, mask: SATURDAY }], exact: true };
    let p = plan(&f, &choice, place);
    assert_eq!(p.lines.len(), 1);
    assert_eq!(p.lines[0].name, "1");
    assert_eq!(p.departures.len(), 1);
}
