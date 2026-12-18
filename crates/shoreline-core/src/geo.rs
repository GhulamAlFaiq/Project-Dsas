//! Geometri: AOI (GeoJSON / bbox), proyeksi UTM (WGS84), ID petak MGRS.

use serde_json::Value;

use crate::config::AoiConfig;

/// Poligon dalam lon/lat: ring luar + lubang.
#[derive(Debug, Clone)]
pub struct Polygon {
    pub rings: Vec<Vec<[f64; 2]>>,
}

#[derive(Debug, Clone)]
pub struct Aoi {
    pub polygons: Vec<Polygon>,
    pub description: String,
}

impl Aoi {
    pub fn from_config(cfg: &AoiConfig) -> anyhow::Result<Aoi> {
        if let Some(p) = &cfg.geojson {
            let txt = std::fs::read_to_string(p).map_err(|e| anyhow::anyhow!("gagal membaca AOI {}: {e}", p.display()))?;
            let v: Value = serde_json::from_str(&txt)?;
            let mut polys = Vec::new();
            collect(&v, &mut polys)?;
            anyhow::ensure!(!polys.is_empty(), "GeoJSON AOI tidak berisi Polygon/MultiPolygon");
            return Ok(Aoi { polygons: polys, description: format!("GeoJSON {}", p.display()) });
        }
        if let Some(b) = cfg.bbox {
            return Ok(Aoi::from_bbox(b));
        }
        anyhow::bail!("AOI belum diisi: isi aoi.geojson atau aoi.bbox")
    }

    pub fn from_bbox(b: [f64; 4]) -> Aoi {
        let ring = vec![[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]], [b[0], b[1]]];
        Aoi { polygons: vec![Polygon { rings: vec![ring] }], description: format!("bbox {:?}", b) }
    }

    pub fn bbox(&self) -> [f64; 4] {
        let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for p in &self.polygons {
            for c in &p.rings[0] {
                b[0] = b[0].min(c[0]);
                b[1] = b[1].min(c[1]);
                b[2] = b[2].max(c[0]);
                b[3] = b[3].max(c[1]);
            }
        }
        b
    }

    pub fn contains(&self, lon: f64, lat: f64) -> bool {
        self.polygons.iter().any(|p| {
            let mut inside = in_ring(&p.rings[0], lon, lat);
            for hole in &p.rings[1..] {
                if in_ring(hole, lon, lat) {
                    inside = false;
                }
            }
            inside
        })
    }

    pub fn to_geojson(&self) -> Value {
        let coords: Vec<Value> = self.polygons.iter().map(|p| serde_json::to_value(&p.rings).unwrap()).collect();
        serde_json::json!({"type": "MultiPolygon", "coordinates": coords})
    }
}

fn collect(v: &Value, out: &mut Vec<Polygon>) -> anyhow::Result<()> {
    let parse_ring = |r: &Value| -> Vec<[f64; 2]> {
        r.as_array()
            .map(|a| a.iter().filter_map(|c| Some([c.get(0)?.as_f64()?, c.get(1)?.as_f64()?])).collect())
            .unwrap_or_default()
    };
    let parse_poly = |p: &Value| Polygon { rings: p.as_array().map(|a| a.iter().map(parse_ring).collect()).unwrap_or_default() };
    match v.get("type").and_then(|t| t.as_str()) {
        Some("FeatureCollection") => {
            for f in v["features"].as_array().into_iter().flatten() {
                collect(f, out)?;
            }
        }
        Some("Feature") => collect(&v["geometry"], out)?,
        Some("Polygon") => out.push(parse_poly(&v["coordinates"])),
        Some("MultiPolygon") => {
            for p in v["coordinates"].as_array().into_iter().flatten() {
                out.push(parse_poly(p));
            }
        }
        Some("GeometryCollection") => {
            for g in v["geometries"].as_array().into_iter().flatten() {
                collect(g, out)?;
            }
        }
        _ => {}
    }
    for p in out.iter_mut() {
        for r in p.rings.iter_mut() {
            if r.len() >= 3 && r.first() != r.last() {
                let f = r[0];
                r.push(f); // tutup ring yang tidak tertutup
            }
        }
    }
    out.retain(|p| !p.rings.is_empty() && p.rings[0].len() >= 4);
    Ok(())
}

fn in_ring(ring: &[[f64; 2]], x: f64, y: f64) -> bool {
    let mut inside = false;
    let n = ring.len();
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (ring[i][0], ring[i][1]);
        let (xj, yj) = (ring[j][0], ring[j][1]);
        if ((yi > y) != (yj > y)) && (x < (xj - xi) * (y - yi) / (yj - yi) + xi) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

// ---------------- UTM ----------------

const A: f64 = 6378137.0;
const F: f64 = 1.0 / 298.257223563;
const K0: f64 = 0.9996;

/// lon/lat (derajat) -> (easting, northing) UTM pada zona tertentu.
/// `south` = true memakai false northing 10 000 000 m (EPSG:327xx).
pub fn to_utm(lon: f64, lat: f64, zone: u32, south: bool) -> (f64, f64) {
    let e2 = F * (2.0 - F);
    let ep2 = e2 / (1.0 - e2);
    let lon0 = ((zone as f64 - 1.0) * 6.0 - 180.0 + 3.0).to_radians();
    let phi = lat.to_radians();
    let lam = lon.to_radians();
    let n = A / (1.0 - e2 * phi.sin().powi(2)).sqrt();
    let t = phi.tan().powi(2);
    let c = ep2 * phi.cos().powi(2);
    let a = phi.cos() * (lam - lon0);
    let m = A
        * ((1.0 - e2 / 4.0 - 3.0 * e2 * e2 / 64.0 - 5.0 * e2.powi(3) / 256.0) * phi
            - (3.0 * e2 / 8.0 + 3.0 * e2 * e2 / 32.0 + 45.0 * e2.powi(3) / 1024.0) * (2.0 * phi).sin()
            + (15.0 * e2 * e2 / 256.0 + 45.0 * e2.powi(3) / 1024.0) * (4.0 * phi).sin()
            - (35.0 * e2.powi(3) / 3072.0) * (6.0 * phi).sin());
    let x = K0
        * n
        * (a + (1.0 - t + c) * a.powi(3) / 6.0 + (5.0 - 18.0 * t + t * t + 72.0 * c - 58.0 * ep2) * a.powi(5) / 120.0)
        + 500000.0;
    let mut y = K0
        * (m + n
            * phi.tan()
            * (a * a / 2.0
                + (5.0 - t + 9.0 * c + 4.0 * c * c) * a.powi(4) / 24.0
                + (61.0 - 58.0 * t + t * t + 600.0 * c - 330.0 * ep2) * a.powi(6) / 720.0));
    if south {
        y += 10_000_000.0;
    }
    (x, y)
}

/// (easting, northing) UTM -> lon/lat.
pub fn from_utm(x: f64, y: f64, zone: u32, south: bool) -> (f64, f64) {
    let e2 = F * (2.0 - F);
    let ep2 = e2 / (1.0 - e2);
    let e1 = (1.0 - (1.0 - e2).sqrt()) / (1.0 + (1.0 - e2).sqrt());
    let x = x - 500000.0;
    let y = if south { y - 10_000_000.0 } else { y };
    let m = y / K0;
    let mu = m / (A * (1.0 - e2 / 4.0 - 3.0 * e2 * e2 / 64.0 - 5.0 * e2.powi(3) / 256.0));
    let phi1 = mu
        + (3.0 * e1 / 2.0 - 27.0 * e1.powi(3) / 32.0) * (2.0 * mu).sin()
        + (21.0 * e1 * e1 / 16.0 - 55.0 * e1.powi(4) / 32.0) * (4.0 * mu).sin()
        + (151.0 * e1.powi(3) / 96.0) * (6.0 * mu).sin()
        + (1097.0 * e1.powi(4) / 512.0) * (8.0 * mu).sin();
    let n1 = A / (1.0 - e2 * phi1.sin().powi(2)).sqrt();
    let t1 = phi1.tan().powi(2);
    let c1 = ep2 * phi1.cos().powi(2);
    let r1 = A * (1.0 - e2) / (1.0 - e2 * phi1.sin().powi(2)).powf(1.5);
    let d = x / (n1 * K0);
    let lat = phi1
        - (n1 * phi1.tan() / r1)
            * (d * d / 2.0 - (5.0 + 3.0 * t1 + 10.0 * c1 - 4.0 * c1 * c1 - 9.0 * ep2) * d.powi(4) / 24.0
                + (61.0 + 90.0 * t1 + 298.0 * c1 + 45.0 * t1 * t1 - 252.0 * ep2 - 3.0 * c1 * c1) * d.powi(6) / 720.0);
    let lon0 = (zone as f64 - 1.0) * 6.0 - 180.0 + 3.0;
    let lon = lon0.to_radians()
        + (d - (1.0 + 2.0 * t1 + c1) * d.powi(3) / 6.0
            + (5.0 - 2.0 * c1 + 28.0 * t1 - 3.0 * c1 * c1 + 8.0 * ep2 + 24.0 * t1 * t1) * d.powi(5) / 120.0)
            / phi1.cos();
    (lon.to_degrees(), lat.to_degrees())
}

pub fn utm_zone(lon: f64) -> u32 {
    (((lon + 180.0) / 6.0).floor() as u32 % 60) + 1
}

/// ID petak MGRS 100 km (mis. "49MEN") untuk titik lon/lat (|lat| < 84).
pub fn mgrs_tile(lon: f64, lat: f64) -> String {
    let zone = utm_zone(lon);
    let bands = "CDEFGHJKLMNPQRSTUVWX";
    let bi = (((lat + 80.0) / 8.0).floor() as usize).min(19);
    let band = bands.as_bytes()[bi] as char;
    let (e, n) = to_utm(lon, lat, zone, lat < 0.0);
    let set = (zone - 1) % 6; // 0..5
    let col_letters = ["ABCDEFGH", "JKLMNPQR", "STUVWXYZ"];
    let col = col_letters[(set % 3) as usize].as_bytes()[((e / 100000.0).floor() as usize).saturating_sub(1).min(7)] as char;
    let row_letters = "ABCDEFGHJKLMNPQRSTUV";
    let mut ri = ((n / 100000.0).floor() as i64).rem_euclid(20) as usize;
    if zone % 2 == 0 {
        ri = (ri + 5) % 20;
    }
    let row = row_letters.as_bytes()[ri] as char;
    format!("{zone}{band}{col}{row}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utm_roundtrip_and_mgrs() {
        let (e, n) = to_utm(111.548, -6.63276, 49, true);
        let (lon, lat) = from_utm(e, n, 49, true);
        assert!((lon - 111.548).abs() < 1e-7 && (lat + 6.63276).abs() < 1e-7);
        assert_eq!(mgrs_tile(111.548, -6.63276), "49MEN");
        assert_eq!(mgrs_tile(110.5, -6.9), "49MDN");
    }
}
