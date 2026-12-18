//! Persentase awan di dalam AOI dari band SCL (Scene Classification Layer).

use serde::{Deserialize, Serialize};

use crate::cog;
use crate::geo::{self, Aoi};
use crate::stac::Item;

/// Kelas SCL Sentinel-2 L2A
pub fn scl_class_name(c: u8) -> &'static str {
    match c {
        0 => "no data",
        1 => "saturated/defective",
        2 => "dark area",
        3 => "cloud shadow",
        4 => "vegetation",
        5 => "not vegetated",
        6 => "water",
        7 => "unclassified",
        8 => "cloud medium prob.",
        9 => "cloud high prob.",
        10 => "thin cirrus",
        11 => "snow/ice",
        _ => "?",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AoiCloud {
    /// piksel AOI (pusat piksel di dalam poligon)
    pub aoi_pixels: usize,
    /// piksel AOI dengan data (SCL != 0)
    pub valid_pixels: usize,
    pub cloud_pixels: usize,
    /// % piksel AOI yang berdata
    pub valid_pct: f64,
    /// % awan terhadap piksel berdata
    pub cloud_pct: f64,
    pub water_pct: f64,
    pub pixel_size_m: f64,
    pub bytes_fetched: u64,
    /// jumlah per kelas 0..11
    pub class_counts: [usize; 12],
}

pub fn aoi_cloud(item: &Item, aoi: &Aoi, cloud_classes: &[u8], overview: usize) -> anyhow::Result<AoiCloud> {
    let a = item.assets.get("scl").ok_or_else(|| anyhow::anyhow!("item {} tidak punya aset SCL", item.id))?;
    let transform = a.transform.ok_or_else(|| anyhow::anyhow!("SCL tanpa proj:transform"))?;
    let shape = a.shape.unwrap_or([5490, 5490]);
    let epsg = item.epsg.ok_or_else(|| anyhow::anyhow!("item tanpa EPSG"))?;
    let (zone, south) = epsg_utm(epsg)?;
    // batas AOI dalam UTM
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in &aoi.polygons {
        for c in &p.rings[0] {
            let (x, y) = geo::to_utm(c[0], c[1], zone, south);
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
    }
    let win = cog::read_window(&a.href, [transform[0], transform[1], transform[2], transform[3], transform[4], transform[5]], (shape[1], shape[0]), overview, b, Some(0.0))?;
    let mut counts = [0usize; 12];
    let mut aoi_px = 0usize;
    // grid sejajar jendela, menutupi seluruh batas AOI (termasuk bagian di luar petak)
    let px = win.pixel;
    let c_start = ((b[0] - win.x0) / px).floor() as i64;
    let c_end = ((b[2] - win.x0) / px).ceil() as i64;
    let r_start = ((win.y0 - b[3]) / px).floor() as i64;
    let r_end = ((win.y0 - b[1]) / px).ceil() as i64;
    for r in r_start..r_end {
        for c in c_start..c_end {
            let x = win.x0 + (c as f64 + 0.5) * px;
            let y = win.y0 - (r as f64 + 0.5) * px;
            let (lon, lat) = geo::from_utm(x, y, zone, south);
            if !aoi.contains(lon, lat) {
                continue;
            }
            aoi_px += 1;
            let inside = c >= 0 && r >= 0 && (c as usize) < win.width && (r as usize) < win.height;
            let v = if inside { win.get(c as usize, r as usize) } else { 0.0 };
            let cls = if v.is_finite() { v as usize } else { 0 };
            if cls < 12 {
                counts[cls] += 1;
            }
        }
    }
    let valid: usize = counts[1..].iter().sum();
    let cloud: usize = cloud_classes.iter().filter(|&&c| (c as usize) < 12).map(|&c| counts[c as usize]).sum();
    let expected = aoi_px;
    Ok(AoiCloud {
        aoi_pixels: expected,
        valid_pixels: valid,
        cloud_pixels: cloud,
        valid_pct: if expected > 0 { 100.0 * valid as f64 / expected as f64 } else { 0.0 },
        cloud_pct: if valid > 0 { 100.0 * cloud as f64 / valid as f64 } else { 100.0 },
        water_pct: if valid > 0 { 100.0 * counts[6] as f64 / valid as f64 } else { 0.0 },
        pixel_size_m: win.pixel,
        bytes_fetched: win.bytes_fetched,
        class_counts: counts,
    })
}

pub fn epsg_utm(epsg: u32) -> anyhow::Result<(u32, bool)> {
    match epsg {
        32601..=32660 => Ok((epsg - 32600, false)),
        32701..=32760 => Ok((epsg - 32700, true)),
        _ => anyhow::bail!("EPSG {epsg} bukan UTM WGS84"),
    }
}
