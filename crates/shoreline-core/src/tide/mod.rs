//! Data pasut: seri waktu (UTC) dan penyedia (provider) yang bisa dipilih.

pub mod file;
pub mod harmonic;
pub mod ioc;
pub mod uhslc;

use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};

use crate::config::{TideConfig, TideProviderConfig};
use crate::runlog::RunLog;

/// Satu nilai tinggi muka air.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidePoint {
    pub time_utc: DateTime<Utc>,
    pub height_m: f64,
}

/// Seri pasut beserta metadata asal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TideSeries {
    pub provider: String,
    /// "observasi" atau "prediksi"
    pub kind: String,
    pub station: String,
    pub datum: String,
    pub points: Vec<TidePoint>,
    pub notes: Vec<String>,
}

impl TideSeries {
    pub fn sort_dedup(&mut self) {
        self.points.sort_by_key(|p| p.time_utc);
        self.points.dedup_by_key(|p| p.time_utc);
    }

    /// Ambil ulang menjadi seri jam-jaman tepat (rata-rata nilai dalam ±30 menit
    /// dari jam bulat). Data asli 1 menit / 15 menit menjadi per jam.
    pub fn to_hourly(&self) -> TideSeries {
        use std::collections::BTreeMap;
        let mut buckets: BTreeMap<i64, (f64, usize)> = BTreeMap::new();
        for p in &self.points {
            if !p.height_m.is_finite() {
                continue;
            }
            let ts = p.time_utc.timestamp();
            let hour = (ts + 1800).div_euclid(3600);
            let e = buckets.entry(hour).or_insert((0.0, 0));
            e.0 += p.height_m;
            e.1 += 1;
        }
        let points = buckets
            .into_iter()
            .map(|(h, (s, n))| TidePoint {
                time_utc: Utc.timestamp_opt(h * 3600, 0).unwrap(),
                height_m: s / n as f64,
            })
            .collect();
        TideSeries { points, ..self.clone() }
    }

    /// Interpolasi linear tinggi pada waktu t. None jika celah > `max_gap`.
    pub fn at(&self, t: DateTime<Utc>, max_gap: Duration) -> Option<f64> {
        let idx = self.points.partition_point(|p| p.time_utc <= t);
        if idx == 0 || idx > self.points.len() {
            return None;
        }
        let a = &self.points[idx - 1];
        if a.time_utc == t {
            return Some(a.height_m);
        }
        let b = self.points.get(idx)?;
        if b.time_utc - a.time_utc > max_gap {
            return None;
        }
        let w = (t - a.time_utc).num_milliseconds() as f64 / (b.time_utc - a.time_utc).num_milliseconds() as f64;
        Some(a.height_m + w * (b.height_m - a.height_m))
    }
}

/// Rentang waktu permintaan data (UTC, inklusif awal, eksklusif akhir).
pub fn year_range(start_year: i32, end_year: i32) -> (DateTime<Utc>, DateTime<Utc>) {
    let s = NaiveDate::from_ymd_opt(start_year, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap().and_utc();
    let e = NaiveDate::from_ymd_opt(end_year + 1, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap().and_utc();
    (s, e)
}

/// Ambil seri pasut sesuai konfigurasi penyedia.
pub fn fetch(cfg: &TideConfig, start: DateTime<Utc>, end: DateTime<Utc>, cache_dir: Option<std::path::PathBuf>, log: &mut RunLog) -> anyhow::Result<TideSeries> {
    let mut s = match &cfg.provider {
        TideProviderConfig::File(f) => file::load(f, log)?,
        TideProviderConfig::Ioc(c) => ioc::fetch_cached(c, start, end, cache_dir.map(|d| d.join("ioc")), log)?,
        TideProviderConfig::Uhslc(c) => uhslc::fetch(c, start, end, log)?,
        TideProviderConfig::Harmonic(c) => {
            let txt = std::fs::read_to_string(&c.constants_file)
                .map_err(|e| anyhow::anyhow!("gagal membaca {}: {e}", c.constants_file.display()))?;
            let set: harmonic::HarmonicSet = serde_json::from_str(&txt)?;
            let unknown = set.unknown_names();
            let mut notes = vec![format!("Prediksi harmonik dari konstanta: {}", set.source)];
            if !unknown.is_empty() {
                notes.push(format!("Konstituen diabaikan (belum didukung): {}", unknown.join(", ")));
            }
            let step = Duration::minutes(c.step_minutes.unwrap_or(60) as i64);
            let mut t = start;
            let mut points = Vec::new();
            while t < end {
                points.push(TidePoint { time_utc: t, height_m: set.predict(t) });
                t += step;
            }
            log.source(
                "pasut",
                &format!("prediksi harmonik ({})", set.source),
                &c.constants_file.display().to_string(),
            );
            TideSeries {
                provider: "harmonic".into(),
                kind: "prediksi".into(),
                station: c.station_name.clone().unwrap_or_else(|| "titik model".into()),
                datum: c.datum.clone().unwrap_or_else(|| "MSL model (Z0)".into()),
                points,
                notes,
            }
        }
    };
    s.sort_dedup();
    s.points.retain(|p| p.time_utc >= start && p.time_utc < end && p.height_m.is_finite());
    Ok(s)
}
