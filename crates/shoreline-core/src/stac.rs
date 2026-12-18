//! Katalog Sentinel-2 L2A: STAC API (Earth Search, dll.) atau item STAC statis
//! langsung dari bucket S3 publik `sentinel-cogs` (AWS Open Data, gratis).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Datelike, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::CatalogConfig;
use crate::geo::{self, Aoi};
use crate::http;
use crate::runlog::RunLog;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asset {
    pub href: String,
    pub transform: Option<[f64; 6]>,
    pub shape: Option<[u32; 2]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub datetime: DateTime<Utc>,
    pub tile: String,
    pub platform: String,
    pub tile_cloud_pct: Option<f64>,
    pub nodata_pct: Option<f64>,
    pub processing_baseline: Option<String>,
    pub boa_offset_applied: Option<bool>,
    pub epsg: Option<u32>,
    pub bbox: [f64; 4],
    pub self_href: Option<String>,
    pub assets: BTreeMap<String, Asset>,
}

impl Item {
    pub fn from_stac(v: &Value, self_href: Option<String>) -> Option<Item> {
        let p = &v["properties"];
        let dt = DateTime::parse_from_rfc3339(p["datetime"].as_str()?).ok()?.with_timezone(&Utc);
        let tile = match (p["mgrs:utm_zone"].as_u64(), p["mgrs:latitude_band"].as_str(), p["mgrs:grid_square"].as_str()) {
            (Some(z), Some(b), Some(g)) => format!("{z}{b}{g}"),
            _ => p["s2:mgrs_tile"].as_str().or(p["grid:code"].as_str()).unwrap_or("").trim_start_matches("MGRS-").to_string(),
        };
        let bb = v["bbox"].as_array()?;
        let bbox = [bb.first()?.as_f64()?, bb.get(1)?.as_f64()?, bb.get(2)?.as_f64()?, bb.get(3)?.as_f64()?];
        let mut assets = BTreeMap::new();
        if let Some(obj) = v["assets"].as_object() {
            for (k, a) in obj {
                let Some(href) = a["href"].as_str() else { continue };
                let transform = a["proj:transform"].as_array().and_then(|t| {
                    let f: Vec<f64> = t.iter().filter_map(|x| x.as_f64()).collect();
                    (f.len() >= 6).then(|| [f[0], f[1], f[2], f[3], f[4], f[5]])
                });
                let shape = a["proj:shape"].as_array().and_then(|s| Some([s.first()?.as_u64()? as u32, s.get(1)?.as_u64()? as u32]));
                assets.insert(k.to_lowercase(), Asset { href: href.to_string(), transform, shape });
            }
        }
        Some(Item {
            id: v["id"].as_str()?.to_string(),
            datetime: dt,
            tile,
            platform: p["platform"].as_str().unwrap_or("").to_string(),
            tile_cloud_pct: p["eo:cloud_cover"].as_f64(),
            nodata_pct: p["s2:nodata_pixel_percentage"].as_f64(),
            processing_baseline: p["s2:processing_baseline"].as_str().map(String::from),
            boa_offset_applied: p["earthsearch:boa_offset_applied"].as_bool(),
            epsg: p["proj:epsg"].as_u64().map(|e| e as u32).or_else(|| {
                p["proj:code"].as_str().and_then(|c| c.trim_start_matches("EPSG:").parse().ok())
            }),
            bbox,
            self_href,
            assets,
        })
    }

    pub fn intersects(&self, b: [f64; 4]) -> bool {
        !(self.bbox[2] < b[0] || self.bbox[0] > b[2] || self.bbox[3] < b[1] || self.bbox[1] > b[3])
    }
}

/// Cari item pada rentang tahun.
pub fn search(cfg: &CatalogConfig, aoi: &Aoi, start_year: i32, end_year: i32, log: &mut RunLog) -> anyhow::Result<Vec<Item>> {
    let bbox = aoi.bbox();
    let mut items = match cfg {
        CatalogConfig::StacApi { url, collection } => search_api(url, collection, bbox, start_year, end_year, log)?,
        CatalogConfig::S3Static { bucket_url, prefix } => search_s3(bucket_url, prefix, aoi, start_year, end_year, log)?,
    };
    items.retain(|i| i.intersects(bbox) && i.datetime.year() >= start_year && i.datetime.year() <= end_year);
    Ok(dedup(items))
}

/// Satu akuisisi bisa muncul lebih dari sekali (pemrosesan ulang: _0, _1, ...;
/// jam metadata bisa berbeda beberapa menit). Kunci: (petak, satelit, tanggal UTC).
/// Dipilih: baseline pemrosesan tertinggi, lalu nodata terkecil, lalu id terbesar.
pub fn dedup(items: Vec<Item>) -> Vec<Item> {
    let mut best: BTreeMap<(String, String, chrono::NaiveDate), Item> = BTreeMap::new();
    for it in items {
        let key = (it.tile.clone(), it.platform.to_lowercase(), it.datetime.date_naive());
        let better = match best.get(&key) {
            None => true,
            Some(cur) => {
                let pb = |x: &Item| x.processing_baseline.clone().unwrap_or_default();
                let nd = |x: &Item| x.nodata_pct.unwrap_or(100.0);
                (pb(&it), -nd(&it), it.id.clone()).partial_cmp(&(pb(cur), -nd(cur), cur.id.clone())) == Some(std::cmp::Ordering::Greater)
            }
        };
        if better {
            best.insert(key, it);
        }
    }
    let mut out: Vec<Item> = best.into_values().collect();
    out.sort_by_key(|i| (i.datetime, i.tile.clone()));
    out
}

fn search_api(url: &str, collection: &str, bbox: [f64; 4], y0: i32, y1: i32, log: &mut RunLog) -> anyhow::Result<Vec<Item>> {
    let search_url = format!("{}/search", url.trim_end_matches('/'));
    let mut body = json!({
        "collections": [collection],
        "bbox": bbox,
        "datetime": format!("{y0}-01-01T00:00:00Z/{y1}-12-31T23:59:59Z"),
        "limit": 200,
    });
    let mut out = Vec::new();
    let mut pages = 0;
    loop {
        let resp = http::post_json(&search_url, &body)?;
        for f in resp["features"].as_array().into_iter().flatten() {
            if let Some(it) = Item::from_stac(f, None) {
                out.push(it);
            }
        }
        pages += 1;
        let next = resp["links"].as_array().and_then(|ls| ls.iter().find(|l| l["rel"] == "next").cloned());
        match next {
            Some(l) if pages < 500 => {
                if let Some(b) = l.get("body") {
                    // gabungkan body dari link next (token paging)
                    if let (Some(dst), Some(src)) = (body.as_object_mut(), b.as_object()) {
                        for (k, v) in src {
                            dst.insert(k.clone(), v.clone());
                        }
                    }
                } else if let Some(h) = l["href"].as_str() {
                    // GET paging
                    let mut nxt = http::get_json(h)?;
                    loop {
                        for f in nxt["features"].as_array().into_iter().flatten() {
                            if let Some(it) = Item::from_stac(f, None) {
                                out.push(it);
                            }
                        }
                        let n = nxt["links"].as_array().and_then(|ls| ls.iter().find(|l| l["rel"] == "next").and_then(|l| l["href"].as_str().map(String::from)));
                        match n {
                            Some(h) => nxt = http::get_json(&h)?,
                            None => break,
                        }
                    }
                    break;
                } else {
                    break;
                }
            }
            _ => break,
        }
    }
    log.source("katalog", &format!("STAC API koleksi {collection}"), url);
    Ok(out)
}

/// Petak MGRS yang menutupi AOI (sampel grid 0.02°).
pub fn tiles_for_aoi(aoi: &Aoi) -> BTreeSet<String> {
    let b = aoi.bbox();
    let mut tiles = BTreeSet::new();
    let step = 0.02;
    let mut lat = b[1];
    while lat <= b[3] + 1e-9 {
        let mut lon = b[0];
        while lon <= b[2] + 1e-9 {
            if aoi.contains(lon, lat) {
                tiles.insert(geo::mgrs_tile(lon, lat));
            }
            lon += step;
        }
        lat += step;
    }
    for c in &aoi.polygons[0].rings[0] {
        tiles.insert(geo::mgrs_tile(c[0], c[1]));
    }
    tiles
}

fn list_prefixes(bucket: &str, prefix: &str) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let mut url = format!("{bucket}/?list-type=2&delimiter=/&prefix={prefix}");
        if let Some(t) = &token {
            url.push_str(&format!("&continuation-token={}", urlenc(t)));
        }
        let xml = http::get_string(&url)?;
        for part in xml.split("<CommonPrefixes><Prefix>").skip(1) {
            if let Some(end) = part.find("</Prefix>") {
                out.push(part[..end].to_string());
            }
        }
        token = xml
            .split("<NextContinuationToken>")
            .nth(1)
            .and_then(|s| s.split("</NextContinuationToken>").next())
            .map(String::from);
        if token.is_none() {
            break;
        }
    }
    Ok(out)
}

fn urlenc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn search_s3(bucket: &str, prefix: &str, aoi: &Aoi, y0: i32, y1: i32, log: &mut RunLog) -> anyhow::Result<Vec<Item>> {
    let tiles = tiles_for_aoi(aoi);
    log.info(&format!("Petak MGRS yang menutupi AOI: {}", tiles.iter().cloned().collect::<Vec<_>>().join(", ")));
    // kumpulkan folder item
    let mut folders = Vec::new();
    for t in &tiles {
        let (zone, band, sq) = (&t[..t.len() - 3], &t[t.len() - 3..t.len() - 2], &t[t.len() - 2..]);
        for y in y0..=y1 {
            for m in 1..=12 {
                let p = format!("{prefix}/{zone}/{band}/{sq}/{y}/{m}/");
                folders.extend(list_prefixes(bucket, &p)?);
            }
        }
    }
    log.info(&format!("{} folder item ditemukan di bucket; membaca metadata STAC...", folders.len()));
    let urls: Vec<String> = folders
        .iter()
        .map(|f| {
            let name = f.trim_end_matches('/').rsplit('/').next().unwrap_or("");
            format!("{bucket}/{f}{name}.json")
        })
        .collect();
    let results = parallel_map(&urls, 8, |u| http::get_json(u).ok().and_then(|v| Item::from_stac(&v, Some(u.clone()))));
    let n_fail = results.iter().filter(|r| r.is_none()).count();
    if n_fail > 0 {
        log.warn(&format!("{n_fail} metadata item gagal dibaca dari bucket"));
    }
    log.source("katalog", "Item STAC statis Sentinel-2 L2A COG (AWS Open Data: sentinel-cogs)", &format!("{bucket}/{prefix}"));
    Ok(results.into_iter().flatten().collect())
}

/// Peta paralel sederhana dengan thread pool tetap.
pub fn parallel_map<T: Sync, R: Send>(items: &[T], workers: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, R)>> = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|s| {
        for _ in 0..workers.max(1) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= items.len() {
                    break;
                }
                let r = f(&items[i]);
                results.lock().unwrap().push((i, r));
            });
        }
    });
    let mut v = results.into_inner().unwrap();
    v.sort_by_key(|(i, _)| *i);
    v.into_iter().map(|(_, r)| r).collect()
}
