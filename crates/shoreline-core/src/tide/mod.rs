//! Data pasut: seri waktu (UTC) dan penyedia (provider) yang bisa dipilih.

pub mod file;
pub mod harmonic;
pub mod ioc;
pub mod srgi;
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
        // seri prediksi: ambil nilai sesaat tepat di jam bulat bila tersedia
        if self.kind == "prediksi" {
            let exact: Vec<TidePoint> = self.points.iter().filter(|p| p.time_utc.timestamp() % 3600 == 0 && p.height_m.is_finite()).cloned().collect();
            if exact.len() * 2 >= self.points.len() / 60 && !exact.is_empty() {
                let mut s = TideSeries { points: exact, ..self.clone() };
                s.notes.push("Nilai jam-jaman = nilai prediksi sesaat tepat pada menit :00.".into());
                return s;
            }
        }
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
    fetch_provider(&cfg.provider, start, end, cache_dir, log)
}

pub fn fetch_provider(
    prov: &TideProviderConfig,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    cache_dir: Option<std::path::PathBuf>,
    log: &mut RunLog,
) -> anyhow::Result<TideSeries> {
    let mut s = match prov {
        TideProviderConfig::SrgiPrediksi(c) => srgi::fetch(c, start, end, cache_dir.map(|d| d.join("srgi")), log)?,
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

/// QC seri jam-jaman observasi: buang nilai yang menyimpang dari median bergerak
/// 7 hari lebih dari max(min_abs_m, k*1.4826*MAD). Kembalikan (jumlah dibuang, catatan
/// lompatan datum: perubahan median bulanan > jump_m).
pub fn qc_hourly(s: &mut TideSeries, k: f64, min_abs_m: f64, jump_m: f64) -> (usize, Vec<String>) {
    use std::collections::BTreeMap;
    let n0 = s.points.len();
    if n0 < 48 {
        return (0, vec![]);
    }
    let win = 84usize; // ±3.5 hari
    let vals: Vec<f64> = s.points.iter().map(|p| p.height_m).collect();
    let mut med = vec![0.0; n0];
    for i in 0..n0 {
        let a = i.saturating_sub(win);
        let b = (i + win + 1).min(n0);
        let mut w: Vec<f64> = vals[a..b].to_vec();
        w.sort_by(|x, y| x.partial_cmp(y).unwrap());
        med[i] = w[w.len() / 2];
    }
    let mut abs: Vec<f64> = vals.iter().zip(&med).map(|(v, m)| (v - m).abs()).collect();
    abs.sort_by(|x, y| x.partial_cmp(y).unwrap());
    let thr = (k * 1.4826 * abs[abs.len() / 2]).max(min_abs_m);
    let mut keep = vals.iter().zip(&med).map(|(v, m)| (v - m).abs() <= thr);
    s.points.retain(|_| keep.next().unwrap());
    // lompatan datum
    let mut monthly: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for p in &s.points {
        monthly.entry(p.time_utc.format("%Y-%m").to_string()).or_default().push(p.height_m);
    }
    let meds: Vec<(String, f64)> = monthly
        .into_iter()
        .filter(|(_, v)| v.len() > 24 * 7)
        .map(|(k, mut v)| {
            v.sort_by(|x, y| x.partial_cmp(y).unwrap());
            (k, v[v.len() / 2])
        })
        .collect();
    let mut jumps = Vec::new();
    for w in meds.windows(2) {
        let d = w[1].1 - w[0].1;
        if d.abs() > jump_m {
            jumps.push(format!("Kemungkinan lompatan datum {} → {}: {:+.2} m (median bulanan)", w[0].0, w[1].0, d));
        }
    }
    (n0 - s.points.len(), jumps)
}

/// Celah dalam seri jam-jaman terhadap rentang [start, end): termasuk bagian
/// yang hilang di awal dan akhir. (awal celah, akhir celah, jumlah jam hilang).
pub fn hourly_gaps(s: &TideSeries, start: DateTime<Utc>, end: DateTime<Utc>) -> Vec<(DateTime<Utc>, DateTime<Utc>, i64)> {
    let mut out = Vec::new();
    let Some(first) = s.points.first() else {
        return vec![(start, end, (end - start).num_hours())];
    };
    if first.time_utc > start {
        out.push((start, first.time_utc, (first.time_utc - start).num_hours()));
    }
    for w in s.points.windows(2) {
        let h = (w[1].time_utc - w[0].time_utc).num_minutes();
        if h > 60 {
            out.push((w[0].time_utc, w[1].time_utc, h / 60 - 1));
        }
    }
    let last = s.points.last().unwrap().time_utc;
    let last_expected = end - Duration::hours(1);
    if last < last_expected {
        out.push((last, end, (last_expected - last).num_hours()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gaps_include_edges() {
        let (s, e) = year_range(2020, 2020);
        let pts = (5..100).filter(|h| *h != 50).map(|h| TidePoint { time_utc: s + Duration::hours(h), height_m: 0.0 }).collect();
        let ts = TideSeries { provider: "x".into(), kind: "prediksi".into(), station: "x".into(), datum: "x".into(), points: pts, notes: vec![] };
        let g = hourly_gaps(&ts, s, e);
        assert_eq!(g.len(), 3);
        assert_eq!(g[0].2, 5);
        assert_eq!(g[1].2, 1);
    }
}
