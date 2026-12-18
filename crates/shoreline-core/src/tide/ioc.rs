//! IOC Sea Level Station Monitoring Facility (VLIZ/IOC-UNESCO). Data observasi
//! mentah (belum QC), gratis untuk riset. API:
//! service.php?query=data&code=XXXX&timestart=YYYY-MM-DD&timestop=YYYY-MM-DD&format=json

use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use serde::Deserialize;

use super::{TidePoint, TideSeries};
use crate::config::IocConfig;
use crate::http;
use crate::runlog::RunLog;

#[derive(Deserialize)]
struct Row {
    slevel: Option<f64>,
    stime: String,
    sensor: Option<String>,
}

pub fn fetch(cfg: &IocConfig, start: DateTime<Utc>, end: DateTime<Utc>, log: &mut RunLog) -> anyhow::Result<TideSeries> {
    let mut points = Vec::new();
    let mut sensor_used = cfg.sensor.clone();
    let mut t = start;
    let mut failed = 0;
    while t < end {
        let t2 = (t + Duration::days(cfg.chunk_days as i64)).min(end);
        let url = format!(
            "{}?query=data&code={}&timestart={}&timestop={}&format=json",
            cfg.base_url,
            cfg.code,
            t.format("%Y-%m-%dT%H:%M:%S"),
            t2.format("%Y-%m-%dT%H:%M:%S")
        );
        match http::get_string(&url) {
            Ok(body) => {
                let rows: Vec<Row> = serde_json::from_str(&body).unwrap_or_default();
                if sensor_used.is_none() {
                    sensor_used = rows.iter().find_map(|r| r.sensor.clone());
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
        t = t2;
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

/// Buang spike: nilai yang menyimpang > k*MAD dari median bergerak 1 hari.
pub fn despike(points: &mut Vec<TidePoint>, k: f64) {
    if points.len() < 10 {
        return;
    }
    points.sort_by_key(|p| p.time_utc);
    let n = points.len();
    let mut keep = vec![true; n];
    let win = Duration::hours(12);
    let mut lo = 0;
    let mut hi = 0;
    for i in 0..n {
        let t = points[i].time_utc;
        while points[lo].time_utc < t - win {
            lo += 1;
        }
        while hi < n && points[hi].time_utc <= t + win {
            hi += 1;
        }
        let mut w: Vec<f64> = points[lo..hi].iter().map(|p| p.height_m).collect();
        w.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let med = w[w.len() / 2];
        let mut dev: Vec<f64> = w.iter().map(|v| (v - med).abs()).collect();
        dev.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mad = dev[dev.len() / 2].max(0.01);
        // pasut sendiri bervariasi; MAD jendela 24 jam sudah mencakup ayunan pasut
        if (points[i].height_m - med).abs() > k * mad * 1.4826 {
            keep[i] = false;
        }
    }
    let mut it = keep.iter();
    points.retain(|_| *it.next().unwrap());
}
