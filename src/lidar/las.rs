//! ASPRS LAS point clouds, versions 1.0 to 1.4, point formats 0 to 10: the header, the
//! variable length records (where the coordinate system is) and the points, read straight
//! from the file. A LAZ file is the same with its points compressed; those go through the
//! `laz` crate's decompressor.

use std::io::{Read, Seek, SeekFrom};

use anyhow::{bail, Context};

use super::Point;

/// What the public header block says.
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub version: (u8, u8),
    pub header_size: u16,
    pub offset_to_points: u32,
    pub vlr_count: u32,
    /// The point data format (0..=10), the compression bits taken off.
    pub format: u8,
    /// The points are LAZ-compressed.
    pub compressed: bool,
    pub record_len: u16,
    pub count: u64,
    pub scale: [f64; 3],
    pub offset: [f64; 3],
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub evlr_start: u64,
    pub evlr_count: u32,
}

/// A variable length record (or an extended one, LAS 1.4).
#[derive(Debug, Clone, PartialEq)]
pub struct Vlr {
    pub user: String,
    pub record: u16,
    pub data: Vec<u8>,
}

/// A LAS file's header and records, the points still in the file.
#[derive(Debug, Clone)]
pub struct LasFile {
    pub header: Header,
    pub vlrs: Vec<Vlr>,
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

fn i32_at(b: &[u8], o: usize) -> i32 {
    i32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

fn u64_at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

fn f64_at(b: &[u8], o: usize) -> f64 {
    f64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

fn text(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

/// The smallest record each point format has.
fn min_record_len(format: u8) -> usize {
    match format {
        0 => 20,
        1 => 28,
        2 => 26,
        3 => 34,
        4 => 57,
        5 => 63,
        6 => 30,
        7 => 36,
        8 => 38,
        9 => 59,
        _ => 67,
    }
}

/// Read the header and the records (VLRs and, in LAS 1.4, EVLRs).
pub fn read<R: Read + Seek>(r: &mut R) -> anyhow::Result<LasFile> {
    r.seek(SeekFrom::Start(0))?;
    let mut b = vec![0u8; 227];
    r.read_exact(&mut b).context("too short for a LAS header")?;
    if &b[0..4] != b"LASF" {
        bail!("not a LAS file (no LASF signature)");
    }
    let version = (b[24], b[25]);
    let header_size = u16_at(&b, 94);
    // (the rest of a 1.3 / 1.4 header)
    if header_size as usize > b.len() {
        let mut more = vec![0u8; header_size as usize - b.len()];
        r.read_exact(&mut more)?;
        b.extend(more);
    }
    let raw_format = b[104];
    let format = raw_format & 0x3f;
    if format > 10 {
        bail!("point data format {format} is not one LAS defines");
    }
    let record_len = u16_at(&b, 105);
    if (record_len as usize) < min_record_len(format) {
        bail!("point records of {record_len} bytes are too short for format {format}");
    }
    let legacy = u32_at(&b, 107) as u64;
    let rd = |o| f64_at(&b, o);
    let mut h = Header {
        version,
        header_size,
        offset_to_points: u32_at(&b, 96),
        vlr_count: u32_at(&b, 100),
        format,
        compressed: raw_format & 0x80 != 0,
        record_len,
        count: legacy,
        scale: [rd(131), rd(139), rd(147)],
        offset: [rd(155), rd(163), rd(171)],
        max: [rd(179), rd(195), rd(211)],
        min: [rd(187), rd(203), rd(219)],
        evlr_start: 0,
        evlr_count: 0,
    };
    if version >= (1, 4) && b.len() >= 255 {
        h.evlr_start = u64_at(&b, 235);
        h.evlr_count = u32_at(&b, 243);
        let n = u64_at(&b, 247);
        if n > 0 {
            h.count = n;
        }
    }
    if h.scale.iter().any(|s| *s == 0.0 || !s.is_finite()) {
        bail!("the header's scale is zero");
    }
    let mut vlrs = Vec::new();
    r.seek(SeekFrom::Start(header_size as u64))?;
    for _ in 0..h.vlr_count.min(10_000) {
        let mut v = [0u8; 54];
        if r.read_exact(&mut v).is_err() {
            break;
        }
        let len = u16_at(&v, 20) as usize;
        let mut data = vec![0u8; len];
        r.read_exact(&mut data)?;
        vlrs.push(Vlr { user: text(&v[2..18]), record: u16_at(&v, 18), data });
    }
    if h.evlr_start > 0 && r.seek(SeekFrom::Start(h.evlr_start)).is_ok() {
        for _ in 0..h.evlr_count.min(10_000) {
            let mut v = [0u8; 60];
            if r.read_exact(&mut v).is_err() {
                break;
            }
            let len = u64_at(&v, 20);
            let (user, record) = (text(&v[2..18]), u16_at(&v, 18));
            // (only the small records are kept: a coordinate system, not a waveform packet)
            if len > 1 << 20 {
                r.seek(SeekFrom::Current(len as i64))?;
                continue;
            }
            let mut data = vec![0u8; len as usize];
            r.read_exact(&mut data)?;
            vlrs.push(Vlr { user, record, data });
        }
    }
    Ok(LasFile { header: h, vlrs })
}

/// One point record made a point; None for a point marked withheld.
pub fn decode(rec: &[u8], h: &Header) -> Option<Point> {
    let x = i32_at(rec, 0) as f64 * h.scale[0] + h.offset[0];
    let y = i32_at(rec, 4) as f64 * h.scale[1] + h.offset[1];
    let z = i32_at(rec, 8) as f64 * h.scale[2] + h.offset[2];
    let intensity = u16_at(rec, 12);
    let (class, withheld) = if h.format < 6 { (rec[15] & 0x1f, rec[15] & 0x80 != 0) } else { (rec[16], rec[15] & 0x04 != 0) };
    (!withheld).then_some(Point { x, y, z, intensity, class })
}

impl LasFile {
    /// The LASzip record of a compressed file.
    fn laz_vlr(&self) -> anyhow::Result<laz::LazVlr> {
        let v = self.vlrs.iter().find(|v| v.user == "laszip encoded" && v.record == 22204).context("a LAZ file without its LASzip record")?;
        laz::LazVlr::from_buffer(&v.data).map_err(|e| anyhow::anyhow!("LASzip record: {e}"))
    }

    /// Every point (up to `limit` of them, every `every`-th) handed to `f`, in the file's
    /// order. `f` gives back false to stop early.
    pub fn points<R: Read + Seek + Send>(&self, mut r: R, every: u64, limit: Option<u64>, f: &mut dyn FnMut(Point) -> bool) -> anyhow::Result<()> {
        let h = &self.header;
        let len = h.record_len as usize;
        let total = limit.map(|l| l.min(h.count)).unwrap_or(h.count);
        let every = every.max(1);
        r.seek(SeekFrom::Start(h.offset_to_points as u64))?;
        const CHUNK: u64 = 50_000;
        let mut buf = vec![0u8; len * CHUNK as usize];
        let mut done = 0u64;
        if h.compressed {
            let mut d = laz::LasZipDecompressor::new(r, self.laz_vlr()?).map_err(|e| anyhow::anyhow!("LAZ: {e}"))?;
            while done < total {
                let n = (total - done).min(CHUNK);
                let part = &mut buf[..n as usize * len];
                d.decompress_many(part).context("LAZ points")?;
                for (i, rec) in part.chunks_exact(len).enumerate() {
                    if (done + i as u64) % every == 0 && let Some(p) = decode(rec, h) && !f(p) {
                        return Ok(());
                    }
                }
                done += n;
            }
        } else {
            while done < total {
                let n = (total - done).min(CHUNK);
                let part = &mut buf[..n as usize * len];
                r.read_exact(part).context("the file ends before its points do")?;
                for (i, rec) in part.chunks_exact(len).enumerate() {
                    if (done + i as u64) % every == 0 && let Some(p) = decode(rec, h) && !f(p) {
                        return Ok(());
                    }
                }
                done += n;
            }
        }
        Ok(())
    }

    /// The GeoTIFF keys (`LASF_Projection` 34735), the ASCII parameters (34737) and the
    /// well-known text (2112), whichever the file has.
    pub fn georef_records(&self) -> (Option<Vec<u16>>, Option<String>, Option<String>) {
        let find = |rec: u16| self.vlrs.iter().find(|v| v.user == "LASF_Projection" && v.record == rec);
        let keys = find(34735).map(|v| v.data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect());
        let ascii = find(34737).map(|v| String::from_utf8_lossy(&v.data).to_string());
        let wkt = find(2112).map(|v| text(&v.data));
        (keys, ascii, wkt)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A LAS file in memory: version, point format, the points as (x, y, z, intensity,
    /// class) and the GeoTIFF keys' projected system (0: none).
    pub(crate) fn synth(minor: u8, format: u8, pts: &[(f64, f64, f64, u16, u8)], epsg: u16) -> Vec<u8> {
        let header_size: u16 = match minor {
            0..=2 => 227,
            3 => 235,
            _ => 375,
        };
        let record_len = min_record_len(format) as u16;
        let keys: Vec<u16> = if epsg > 0 { vec![1, 1, 0, 2, 1024, 0, 1, 1, 3072, 0, 1, epsg] } else { Vec::new() };
        let vlr_len = if keys.is_empty() { 0 } else { 54 + keys.len() * 2 };
        let offset = header_size as usize + vlr_len;
        let mut b = vec![0u8; offset];
        b[0..4].copy_from_slice(b"LASF");
        b[24] = 1;
        b[25] = minor;
        b[94..96].copy_from_slice(&header_size.to_le_bytes());
        b[96..100].copy_from_slice(&(offset as u32).to_le_bytes());
        b[100..104].copy_from_slice(&(if keys.is_empty() { 0u32 } else { 1 }).to_le_bytes());
        b[104] = format;
        b[105..107].copy_from_slice(&record_len.to_le_bytes());
        let legacy = if format < 6 { pts.len() as u32 } else { 0 };
        b[107..111].copy_from_slice(&legacy.to_le_bytes());
        let scale: [f64; 3] = [0.01, 0.01, 0.001];
        let off: [f64; 3] = [500_000.0, 5_800_000.0, 0.0];
        for i in 0..3 {
            b[131 + i * 8..139 + i * 8].copy_from_slice(&scale[i].to_le_bytes());
            b[155 + i * 8..163 + i * 8].copy_from_slice(&off[i].to_le_bytes());
        }
        for k in 0..3 {
            let v = || pts.iter().map(|p| [p.0, p.1, p.2][k]);
            let o = 179 + k * 16;
            b[o..o + 8].copy_from_slice(&v().fold(f64::MIN, f64::max).to_le_bytes());
            b[o + 8..o + 16].copy_from_slice(&v().fold(f64::MAX, f64::min).to_le_bytes());
        }
        if minor >= 4 {
            b[247..255].copy_from_slice(&(pts.len() as u64).to_le_bytes());
        }
        if !keys.is_empty() {
            let v = header_size as usize;
            b[v + 2..v + 2 + 15].copy_from_slice(b"LASF_Projection");
            b[v + 18..v + 20].copy_from_slice(&34735u16.to_le_bytes());
            b[v + 20..v + 22].copy_from_slice(&((keys.len() * 2) as u16).to_le_bytes());
            for (i, k) in keys.iter().enumerate() {
                b[v + 54 + i * 2..v + 56 + i * 2].copy_from_slice(&k.to_le_bytes());
            }
        }
        for p in pts {
            let mut rec = vec![0u8; record_len as usize];
            rec[0..4].copy_from_slice(&(((p.0 - off[0]) / scale[0]).round() as i32).to_le_bytes());
            rec[4..8].copy_from_slice(&(((p.1 - off[1]) / scale[1]).round() as i32).to_le_bytes());
            rec[8..12].copy_from_slice(&(((p.2 - off[2]) / scale[2]).round() as i32).to_le_bytes());
            rec[12..14].copy_from_slice(&p.3.to_le_bytes());
            if format < 6 {
                rec[15] = p.4 & 0x1f;
            } else {
                rec[16] = p.4;
            }
            b.extend(rec);
        }
        b
    }

    #[test]
    fn lidar_las_header_and_points_of_format_1() {
        let pts = [(500_010.25, 5_800_020.5, 34.567, 120, 2), (500_011.0, 5_800_021.0, 36.0, 80, 5), (500_012.0, 5_800_019.0, 34.0, 200, 2)];
        let bytes = synth(2, 1, &pts, 25833);
        let mut c = std::io::Cursor::new(bytes);
        let f = read(&mut c).unwrap();
        assert_eq!(f.header.version, (1, 2));
        assert_eq!(f.header.format, 1);
        assert_eq!(f.header.count, 3);
        assert!(!f.header.compressed);
        assert!((f.header.min[0] - 500_010.25).abs() < 1e-9 && (f.header.max[2] - 36.0).abs() < 1e-9);
        let (keys, _, _) = f.georef_records();
        assert_eq!(keys.as_deref().map(|k| k[11]), Some(25833));
        let mut got = Vec::new();
        f.points(c, 1, None, &mut |p| {
            got.push(p);
            true
        })
        .unwrap();
        assert_eq!(got.len(), 3);
        assert!((got[0].x - 500_010.25).abs() < 1e-6 && (got[0].y - 5_800_020.5).abs() < 1e-6 && (got[0].z - 34.567).abs() < 1e-6);
        assert_eq!((got[1].intensity, got[1].class), (80, 5));
        assert_eq!(got[2].class, 2);
    }

    #[test]
    fn lidar_las_1_4_format_6_and_withheld_points() {
        let pts = [(500_001.0, 5_800_001.0, 10.0, 1, 2), (500_002.0, 5_800_002.0, 11.0, 2, 6)];
        let mut bytes = synth(4, 6, &pts, 0);
        // the second point withheld (format 6: the flags byte)
        let n = bytes.len();
        bytes[n - 30 + 15] |= 0x04;
        let mut c = std::io::Cursor::new(bytes);
        let f = read(&mut c).unwrap();
        assert_eq!((f.header.version, f.header.format, f.header.count, f.header.header_size), ((1, 4), 6, 2, 375));
        let mut got = Vec::new();
        f.points(c, 1, None, &mut |p| {
            got.push(p);
            true
        })
        .unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].class, 2);
    }

    #[test]
    fn lidar_las_rejects_what_is_not_las() {
        let mut c = std::io::Cursor::new(vec![0u8; 400]);
        assert!(read(&mut c).is_err());
    }
}
