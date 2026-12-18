//! Langkah 5: NDWI (McFeeters) + ambang Otsu untuk citra yang disetujui.
//! Hasil: GeoTIFF potongan band hijau & NIR, NDWI (float32), masker air (uint8).

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use tiff::encoder::{TiffEncoder, colortype};
use tiff::tags::Tag;

use crate::cloud::epsg_utm;
use crate::cog::{self, Window};
use crate::geo::{self, Aoi};
use crate::pipeline::{Candidate, Project};
use crate::stac::Item;
use crate::table::Table;

/// Ambang Otsu pada nilai dalam [lo, hi] dengan `bins` kelas histogram.
pub fn otsu(values: &[f32], lo: f32, hi: f32, bins: usize) -> Option<f32> {
    let mut hist = vec![0f64; bins];
    let mut n = 0f64;
    for &v in values {
        if v.is_finite() && v >= lo && v <= hi {
            let b = (((v - lo) / (hi - lo)) * (bins as f32 - 1.0)).round() as usize;
            hist[b.min(bins - 1)] += 1.0;
            n += 1.0;
        }
    }
    if n < 2.0 {
        return None;
    }
    let total_mean: f64 = hist.iter().enumerate().map(|(i, h)| i as f64 * h).sum::<f64>() / n;
    let (mut w0, mut sum0, mut best, mut best_t) = (0.0, 0.0, -1.0, 0usize);
    for (t, h) in hist.iter().enumerate() {
        w0 += h / n;
        sum0 += t as f64 * h / n;
        let w1 = 1.0 - w0;
        if w0 <= 0.0 || w1 <= 0.0 {
            continue;
        }
        let m0 = sum0 / w0;
        let m1 = (total_mean - sum0) / w1;
        let between = w0 * w1 * (m0 - m1).powi(2);
        if between > best {
            best = between;
            best_t = t;
        }
    }
    Some(lo + (best_t as f32 + 0.5) / bins as f32 * (hi - lo))
}

fn utm_bounds(aoi: &Aoi, zone: u32, south: bool) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in &aoi.polygons {
        for c in &p.rings[0] {
            let (x, y) = geo::to_utm(c[0], c[1], zone, south);
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
    }
    b
}

fn read_asset(item: &Item, key: &str, overview: usize, b: [f64; 4]) -> anyhow::Result<Window> {
    let a = item.assets.get(key).ok_or_else(|| anyhow::anyhow!("aset {key} tidak ada di {}", item.id))?;
    let tr = a.transform.ok_or_else(|| anyhow::anyhow!("aset {key} tanpa proj:transform"))?;
    let shape = a.shape.unwrap_or([10980, 10980]);
    cog::read_window(&a.href, tr, (shape[1], shape[0]), overview, b, Some(0.0))
}

/// Ambil ulang (nearest) jendela `src` ke grid `dst`.
fn resample_to(src: &Window, dst: &Window) -> Vec<f32> {
    let mut out = vec![f32::NAN; dst.width * dst.height];
    for r in 0..dst.height {
        for c in 0..dst.width {
            let (x, y) = dst.center(c, r);
            let sc = ((x - src.x0) / src.pixel).floor();
            let sr = ((src.y0 - y) / src.pixel).floor();
            if sc >= 0.0 && sr >= 0.0 && (sc as usize) < src.width && (sr as usize) < src.height {
                out[r * dst.width + c] = src.get(sc as usize, sr as usize);
            }
        }
    }
    out
}

/// Tulis GeoTIFF satu band dengan georeferensi (EPSG UTM).
fn write_geotiff_f32(path: &Path, w: &Window, data: &[f32], epsg: u32) -> anyhow::Result<()> {
    let mut enc = TiffEncoder::new(BufWriter::new(File::create(path)?))?;
    let mut img = enc.new_image::<colortype::Gray32Float>(w.width as u32, w.height as u32)?;
    geotags(img.encoder(), w, epsg, Some("nan"))?;
    img.write_data(data)?;
    Ok(())
}

fn write_geotiff_u8(path: &Path, w: &Window, data: &[u8], epsg: u32) -> anyhow::Result<()> {
    let mut enc = TiffEncoder::new(BufWriter::new(File::create(path)?))?;
    let mut img = enc.new_image::<colortype::Gray8>(w.width as u32, w.height as u32)?;
    geotags(img.encoder(), w, epsg, Some("255"))?;
    img.write_data(data)?;
    Ok(())
}

fn write_geotiff_u16(path: &Path, w: &Window, data: &[u16], epsg: u32) -> anyhow::Result<()> {
    let mut enc = TiffEncoder::new(BufWriter::new(File::create(path)?))?;
    let mut img = enc.new_image::<colortype::Gray16>(w.width as u32, w.height as u32)?;
    geotags(img.encoder(), w, epsg, Some("0"))?;
    img.write_data(data)?;
    Ok(())
}

fn geotags<W: std::io::Write + std::io::Seek, K: tiff::encoder::TiffKind>(
    e: &mut tiff::encoder::DirectoryEncoder<'_, W, K>,
    w: &Window,
    epsg: u32,
    nodata: Option<&str>,
) -> anyhow::Result<()> {
    e.write_tag(Tag::Unknown(33550), &[w.pixel, w.pixel, 0.0][..])?; // ModelPixelScale
    e.write_tag(Tag::Unknown(33922), &[0.0, 0.0, 0.0, w.x0, w.y0, 0.0][..])?; // ModelTiepoint
    // GeoKeyDirectory: versi 1.1.0, 3 kunci
    let keys: [u16; 16] = [1, 1, 0, 3, 1024, 0, 1, 1, 1025, 0, 1, 1, 3072, 0, 1, epsg as u16];
    e.write_tag(Tag::Unknown(34735), &keys[..])?;
    if let Some(nd) = nodata {
        e.write_tag(Tag::Unknown(42113), nd)?; // GDAL_NODATA
    }
    Ok(())
}

pub fn run(p: &Project) -> anyhow::Result<Table> {
    let approved = p.approved();
    anyhow::ensure!(!approved.is_empty(), "belum ada citra yang disetujui (jalankan `approve`)");
    let cands: Vec<Candidate> = p.load_state("candidates.json")?;
    let wc = &p.cfg.water;
    let aoi = match &wc.aoi_geojson {
        Some(g) => Aoi::from_config(&crate::config::AoiConfig { geojson: Some(g.clone()), bbox: None })?,
        None => Aoi::from_config(&p.cfg.aoi)?,
    };
    let mut log = p.load_log();
    log.param("air.indeks", format!("NDWI McFeeters = ({g} - {n}) / ({g} + {n})", g = wc.green_asset, n = wc.nir_asset));
    log.param("air.ambang", "Otsu, 256 kelas, NDWI ∈ [-1, 1], hanya piksel AOI bebas awan (SCL)");
    log.param("air.overview", wc.overview_level);
    log.param("air.aoi", format!("{} bbox {:?}", aoi.description, aoi.bbox()));
    let img_dir = p.out.join("citra");
    std::fs::create_dir_all(&img_dir)?;
    let mut t = Table::new(
        "05_ndwi_otsu",
        "Hasil NDWI + Otsu per citra yang disetujui",
        &[("id_citra", 0), ("tanggal_utc", 0), ("ambang_otsu", 4), ("piksel_air", 0), ("piksel_darat", 0), ("piksel_dimasker", 0), ("folder", 0)],
    );
    let process = |id: &String| -> anyhow::Result<Option<Vec<crate::table::Cell>>> {
        let Some(c) = cands.iter().find(|c| &c.item.id == id) else {
            eprintln!("{id} tidak ada di katalog");
            return Ok(None);
        };
        let item = &c.item;
        let epsg = item.epsg.ok_or_else(|| anyhow::anyhow!("tanpa EPSG"))?;
        let (zone, south) = epsg_utm(epsg)?;
        let b = utm_bounds(&aoi, zone, south);
        eprintln!("NDWI {id}: membaca band...");
        let g = read_asset(item, &wc.green_asset, wc.overview_level, b)?;
        let n = read_asset(item, &wc.nir_asset, wc.overview_level, b)?;
        let scl = read_asset(item, "scl", 0, b).ok();
        // koreksi offset BOA (baseline >= 04.00, bila belum diterapkan di COG)
        let offset = match (&item.processing_baseline, item.boa_offset_applied) {
            (Some(pb), Some(false)) if pb.as_str() >= "04.00" => 1000.0,
            _ => 0.0,
        };
        let scl_r = scl.as_ref().map(|s| resample_to(s, &g));
        let n_r = resample_to(&n, &g);
        let cloud_cls = &p.cfg.imagery.scl_cloud_classes;
        let mut ndwi = vec![f32::NAN; g.width * g.height];
        let mut in_aoi = vec![false; g.width * g.height];
        let mut cloud = vec![false; g.width * g.height];
        for r in 0..g.height {
            for col in 0..g.width {
                let i = r * g.width + col;
                let (x, y) = g.center(col, r);
                let (lon, lat) = geo::from_utm(x, y, zone, south);
                if !aoi.contains(lon, lat) {
                    continue;
                }
                in_aoi[i] = true;
                let (gv, nv) = (g.data[i], n_r[i]);
                if !(gv > 0.0 && nv > 0.0) {
                    continue;
                }
                if let Some(s) = &scl_r {
                    let cls = s[i];
                    if !cls.is_finite() || cls == 0.0 || cloud_cls.contains(&(cls as u8)) {
                        cloud[i] = true;
                    }
                }
                let (gg, nn) = ((gv - offset).max(1.0), (nv - offset).max(1.0));
                ndwi[i] = (gg - nn) / (gg + nn);
            }
        }
        // Otsu hanya dari piksel bebas awan; NDWI tetap disimpan untuk piksel berawan
        // (SCL kadang menandai jalur buih/pasir di garis pantai sebagai awan; langkah 6 memakainya).
        let clear: Vec<f32> = ndwi.iter().zip(&cloud).map(|(v, c)| if *c { f32::NAN } else { *v }).collect();
        let thr = otsu(&clear, -1.0, 1.0, 256).unwrap_or(0.0);
        let mut mask = vec![255u8; ndwi.len()];
        let (mut nw, mut nl, mut nm) = (0usize, 0usize, 0usize);
        for i in 0..ndwi.len() {
            if !in_aoi[i] {
                continue;
            }
            if ndwi[i].is_finite() && !cloud[i] {
                if ndwi[i] > thr {
                    mask[i] = 1;
                    nw += 1;
                } else {
                    mask[i] = 0;
                    nl += 1;
                }
            } else {
                nm += 1;
            }
        }
        let dir = img_dir.join(id);
        std::fs::create_dir_all(&dir)?;
        let gu: Vec<u16> = g.data.iter().map(|v| v.clamp(0.0, 65535.0) as u16).collect();
        let nu: Vec<u16> = n_r.iter().map(|v| if v.is_finite() { v.clamp(0.0, 65535.0) as u16 } else { 0 }).collect();
        write_geotiff_u16(&dir.join(format!("{}_{}.tif", id, wc.green_asset)), &g, &gu, epsg)?;
        write_geotiff_u16(&dir.join(format!("{}_{}.tif", id, wc.nir_asset)), &g, &nu, epsg)?;
        write_geotiff_f32(&dir.join(format!("{id}_ndwi.tif")), &g, &ndwi, epsg)?;
        write_geotiff_u8(&dir.join(format!("{id}_air_otsu.tif")), &g, &mask, epsg)?;
        std::fs::write(
            dir.join("info.json"),
            serde_json::to_string_pretty(&serde_json::json!({
                "id": id, "datetime_utc": item.datetime, "epsg": epsg, "otsu_threshold": thr,
                "grid": {"x0": g.x0, "y0": g.y0, "pixel_m": g.pixel, "width": g.width, "height": g.height},
                "boa_offset_subtracted": offset,
                "ndwi_note": "NDWI dihitung juga di piksel yang SCL-nya awan; masker air_otsu = 255 di piksel itu", "processing_baseline": item.processing_baseline,
                "mask_values": {"1": "air", "0": "darat", "255": "nodata/awan/luar AOI"},
                "sources": item.assets.iter().filter(|(k, _)| [wc.green_asset.as_str(), wc.nir_asset.as_str(), "scl"].contains(&k.as_str())).map(|(k, a)| (k.clone(), a.href.clone())).collect::<std::collections::BTreeMap<_, _>>(),
            }))?,
        )?;
        Ok(Some(vec![
            id.clone().into(),
            item.datetime.format("%Y-%m-%d %H:%M:%S").to_string().into(),
            (thr as f64).into(),
            nw.into(),
            nl.into(),
            nm.into(),
            dir.display().to_string().into(),
        ]))
    };
    // paralel 3 citra sekaligus (unduhan HTTP Range adalah hambatan utamanya)
    for chunk in approved.chunks(3) {
        let res: Vec<anyhow::Result<Option<Vec<crate::table::Cell>>>> = std::thread::scope(|s| {
            let hs: Vec<_> = chunk.iter().map(|id| s.spawn(|| process(id))).collect();
            hs.into_iter().map(|h| h.join().unwrap_or_else(|_| Err(anyhow::anyhow!("thread panik")))).collect()
        });
        for (id, r) in chunk.iter().zip(res) {
            match r? {
                Some(row) => {
                    log.info(&format!("NDWI {id}: selesai"));
                    t.push(row)
                }
                None => log.warn(&format!("{id} tidak ada di katalog")),
            }
        }
    }
    t.notes.push("NDWI GeoTIFF berisi juga piksel yang ditandai awan oleh SCL (ambang Otsu hanya dari piksel bebas awan).".into());
    t.notes.push("Masker: 1 = air (NDWI > ambang Otsu), 0 = darat, 255 = nodata/awan/luar AOI. GeoTIFF dalam UTM (EPSG dari item).".into());
    t.notes.push("Garis pantai diekstrak dari NDWI pada ambang Otsu (langkah 6, `shoreline`); hasil siap DSAS ada di folder garis_pantai/.".into());
    t.write_csv(&p.out.join("tabel").join("05_ndwi_otsu.csv"))?;
    t.write_json(&p.out.join("state").join("table_05_ndwi_otsu.json"))?;
    log.source("air", "Band Sentinel-2 L2A COG (potongan AOI)", "lihat citra/<id>/info.json");
    p.save_log(&log)?;
    Ok(t)
}

#[cfg(test)]
mod tests {
    #[test]
    fn otsu_bimodal() {
        let mut v = vec![-0.5f32; 500];
        v.extend(vec![0.4f32; 300]);
        let t = super::otsu(&v, -1.0, 1.0, 256).unwrap();
        assert!(t > -0.5 && t < 0.4, "{t}");
    }
}
