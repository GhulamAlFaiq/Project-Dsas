//! IOC Sea Level Station Monitoring Facility (VLIZ/IOC-UNESCO). Data observasi
//! mentah (belum QC), gratis untuk riset. API:
//! service.php?query=data&code=XXXX&timestart=YYYY-MM-DD&timestop=YYYY-MM-DD&format=json

use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use serde::Deserialize;

use super::{TidePoint, TideSeries};
use crate::config::IocConfig;
use crate::http;
use crate::runlog::RunLog;

/// Kode sensor muka air IOC (urutan prioritas). Sensor lain (bat, wls status, dll.) diabaikan.
pub const SEA_LEVEL_SENSORS: &[&str] = &["rad", "prs", "pr1", "pr2", "enc", "flt", "bub", "ras", "pwl", "aqu", "stp"];

#[derive(Deserialize)]
struct Row {
    slevel: Option<f64>,
    stime: String,
    sensor: Option<String>,
}

/// Ambil satu potongan, memakai cache gzip bila ada. Potongan yang mencakup
/// 3 hari terakhir tidak di-cache (data masih bisa bertambah).
fn cached_get(dir: Option<&std::path::Path>, code: &str, t: DateTime<Utc>, t2: DateTime<Utc>, url: &str) -> anyhow::Result<String> {
    use std::io::{Read, Write};
    let path = dir.map(|d| d.join(format!("{code}_{}_{}.json.gz", t.format("%Y%m%d%H"), t2.format("%Y%m%d%H"))));
    if let Some(p) = &path {
        if let Ok(f) = std::fs::File::open(p) {
            let mut s = String::new();
            flate2::read::GzDecoder::new(f).read_to_string(&mut s)?;
            return Ok(s);
        }
    }
    let body = http::get_string(url)?;
    let complete = t2 < Utc::now() - Duration::days(3);
    if let (Some(p), true) = (&path, complete) {
        if body.trim_start().starts_with('[') {
            let mut e = flate2::write::GzEncoder::new(std::fs::File::create(p)?, flate2::Compression::default());
            e.write_all(body.as_bytes())?;
            e.finish()?;
        }
    }
    Ok(body)
}

pub fn fetch(cfg: &IocConfig, start: DateTime<Utc>, end: DateTime<Utc>, log: &mut RunLog) -> anyhow::Result<TideSeries> {
    fetch_cached(cfg, start, end, None, log)
}

pub fn fetch_cached(
    cfg: &IocConfig,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    cache_dir: Option<std::path::PathBuf>,
    log: &mut RunLog,
) -> anyhow::Result<TideSeries> {
    if let Some(d) = &cache_dir {
        std::fs::create_dir_all(d)?;
    }
    let end = end.min(Utc::now());
    // daftar potongan waktu
    let mut chunks = Vec::new();
    let mut t = start;
    while t < end {
        let t2 = (t + Duration::days(cfg.chunk_days as i64)).min(end);
        chunks.push((t, t2));
        t = t2;
    }
    eprintln!("IOC {}: {} permintaan ({} hari/permintaan)", cfg.code, chunks.len(), cfg.chunk_days);
    let done = std::sync::atomic::AtomicUsize::new(0);
    let results = crate::stac::parallel_map(&chunks, 4, |(t, t2)| {
        let url = format!(
            "{}?query=data&code={}&timestart={}&timestop={}&format=json",
            cfg.base_url,
            cfg.code,
            t.format("%Y-%m-%dT%H:%M:%S"),
            t2.format("%Y-%m-%dT%H:%M:%S")
        );
        let r = cached_get(cache_dir.as_deref(), &cfg.code, *t, *t2, &url).and_then(|b| Ok(serde_json::from_str::<Vec<Row>>(&b)?));
        let k = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        if k % 25 == 0 {
            eprintln!("  IOC {k}/{}", chunks.len());
        }
        (*t, *t2, r)
    });
    let mut points = Vec::new();
    let mut sensor_used = cfg.sensor.clone();
    let mut failed = 0;
    for (t, t2, r) in results {
        match r {
            Ok(rows) => {
                if sensor_used.is_none() {
                    // sensor muka air menurut prioritas; 'bat' (baterai) dll. bukan muka air
                    let present: Vec<&str> = rows.iter().filter_map(|r| r.sensor.as_deref()).collect();
                    sensor_used = SEA_LEVEL_SENSORS.iter().find(|s| present.contains(s)).map(|s| s.to_string());
                }
                for r in rows {
                    if r.sensor.as_deref() != sensor_used.as_deref() {
                        continue;
                    }
                    if let (Some(h), Ok(ts)) = (r.slevel, NaiveDateTime::parse_from_str(&r.stime, "%Y-%m-%d %H:%M:%S")) {
                        points.push(TidePoint { time_utc: ts.and_utc(), height_m: h });
                    }
                }
            }
            Err(e) => {
                failed += 1;
                log.warn(&format!("IOC {} {}..{}: {e}", cfg.code, t.date_naive(), t2.date_naive()));
            }
        }
    }
    let mut notes = vec![
        "IOC SLSMF: data mentah tanpa kontrol kualitas; datum = nol sensor (bukan MSL).".to_string(),
        format!("Sensor: {}", sensor_used.clone().unwrap_or_else(|| "-".into())),
    ];
    if failed > 0 {
        notes.push(format!("{failed} permintaan gagal"));
    }
    if cfg.despike_mad_k > 0.0 {
        let n0 = points.len();
        despike(&mut points, cfg.despike_mad_k);
        notes.push(format!("Despike median±{}·MAD: {} titik dibuang", cfg.despike_mad_k, n0 - points.len()));
    }
    log.source("pasut", &format!("IOC SLSMF stasiun {}", cfg.code), &cfg.base_url);
    Ok(TideSeries {
        provider: "ioc".into(),
        kind: "observasi".into(),
        station: cfg.code.clone(),
        datum: "nol sensor IOC".into(),
        points,
        notes,
    })
}

/// Buang spike: residu terhadap median per jam (diinterpolasi linear) yang
/// melebihi k * 1.4826 * MAD global residu. O(n log n), cocok untuk data 1 menit.
pub fn despike(points: &mut Vec<TidePoint>, k: f64) {
    use std::collections::BTreeMap;
    if points.len() < 10 {
        return;
    }
    points.sort_by_key(|p| p.time_utc);
    let mut by_hour: BTreeMap<i64, Vec<f64>> = BTreeMap::new();
    for p in points.iter() {
        by_hour.entry(p.time_utc.timestamp().div_euclid(3600)).or_default().push(p.height_m);
    }
    let med: BTreeMap<i64, f64> = by_hour
        .into_iter()
        .map(|(h, mut v)| {
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            (h * 3600 + 1800, v[v.len() / 2])
        })
        .collect();
    let base = |ts: i64| -> f64 {
        let before = med.range(..=ts).next_back();
        let after = med.range(ts..).next();
        match (before, after) {
            (Some((t0, v0)), Some((t1, v1))) if t1 > t0 => v0 + (v1 - v0) * (ts - t0) as f64 / (t1 - t0) as f64,
            (Some((_, v)), _) | (_, Some((_, v))) => *v,
            _ => f64::NAN,
        }
    };
    let resid: Vec<f64> = points.iter().map(|p| p.height_m - base(p.time_utc.timestamp())).collect();
    let mut abs: Vec<f64> = resid.iter().filter(|r| r.is_finite()).map(|r| r.abs()).collect();
    if abs.is_empty() {
        return;
    }
    abs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mad = abs[abs.len() / 2].max(0.005);
    let thr = k * 1.4826 * mad;
    let mut it = resid.iter();
    points.retain(|_| it.next().map(|r| r.abs() <= thr).unwrap_or(true));
}
