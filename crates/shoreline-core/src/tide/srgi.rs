//! Prediksi pasut SRGI BIG lewat tautan unduh "Prediksi" publik di halaman stasiun
//! (`/tides_data/prediksi/download/series`), tanpa login. Satu permintaan per
//! `chunk_days` hari, berurutan dengan jeda, hasil di-cache (gzip).
//! Jika situs menolak, meminta login, atau memunculkan captcha: berhenti dan lapor.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, NaiveDateTime, Utc};

use super::{TidePoint, TideSeries};
use crate::config::SrgiConfig;
use crate::http;
use crate::runlog::RunLog;

fn url_for(cfg: &SrgiConfig, s: chrono::NaiveDate, e: chrono::NaiveDate) -> String {
    format!(
        "{}/series?station={}&start_date={}&end_date={}&timezone=UTC&datum={}&source=harmonic&interval_minutes=1",
        cfg.base_url.trim_end_matches('/'),
        cfg.station.to_lowercase(),
        s.format("%Y-%m-%d"),
        e.format("%Y-%m-%d"),
        cfg.datum
    )
}

/// Ambil satu potongan; Err berisi alasan jika situs menolak / minta login / captcha.
fn get_chunk(url: &str) -> anyhow::Result<String> {
    let resp = match http::agent().get(url).call() {
        Ok(r) => r,
        Err(ureq::Error::Status(code, _)) => anyhow::bail!("SRGI menolak permintaan (HTTP {code}); berhenti"),
        Err(e) => return Err(e.into()),
    };
    let ctype = resp.content_type().to_string();
    let body = resp.into_string()?;
    let low = body.to_lowercase();
    if !ctype.contains("csv") || low.contains("captcha") || low.contains("<html") || low.contains("sign in") || low.contains("harap login") {
        anyhow::bail!("SRGI tidak mengembalikan CSV (content-type {ctype}); kemungkinan minta login/captcha; berhenti");
    }
    Ok(body)
}

/// Parse CSV prediksi SRGI: baris data `"2017-01-01 00:00:00","... UTC",-0.415`.
pub fn parse_csv(body: &str, out: &mut Vec<TidePoint>) -> usize {
    let mut n = 0;
    for line in body.lines() {
        let f: Vec<&str> = line.split(',').map(|x| x.trim().trim_matches('"')).collect();
        if f.len() < 3 {
            continue;
        }
        if let (Ok(t), Ok(h)) = (NaiveDateTime::parse_from_str(f[0], "%Y-%m-%d %H:%M:%S"), f[f.len() - 1].parse::<f64>()) {
            out.push(TidePoint { time_utc: t.and_utc(), height_m: h });
            n += 1;
        }
    }
    n
}

fn cache_path(dir: &Path, cfg: &SrgiConfig, s: chrono::NaiveDate, e: chrono::NaiveDate) -> PathBuf {
    dir.join(format!("srgi_{}_{}_{}_{}.csv.gz", cfg.station.to_lowercase(), cfg.datum, s.format("%Y%m%d"), e.format("%Y%m%d")))
}

pub fn fetch(cfg: &SrgiConfig, start: DateTime<Utc>, end: DateTime<Utc>, cache_dir: Option<PathBuf>, log: &mut RunLog) -> anyhow::Result<TideSeries> {
    let dir = cache_dir.unwrap_or_else(|| PathBuf::from("cache"));
    std::fs::create_dir_all(&dir)?;
    let first = start.date_naive();
    let last = (end - Duration::seconds(1)).date_naive();
    let mut chunks = Vec::new();
    let mut s = first;
    while s <= last {
        let e = (s + Duration::days(cfg.chunk_days as i64 - 1)).min(last);
        chunks.push((s, e));
        s = e + Duration::days(1);
    }
    let mut minute_points = Vec::new();
    let mut downloaded = 0;
    for (i, (s, e)) in chunks.iter().enumerate() {
        let cp = cache_path(&dir, cfg, *s, *e);
        let body = if let Ok(f) = std::fs::File::open(&cp) {
            let mut b = String::new();
            flate2::read::GzDecoder::new(f).read_to_string(&mut b)?;
            b
        } else {
            if downloaded > 0 {
                std::thread::sleep(std::time::Duration::from_secs_f64(cfg.delay_seconds));
            }
            let url = url_for(cfg, *s, *e);
            let b = get_chunk(&url).map_err(|err| {
                log.warn(&format!("SRGI {s}..{e}: {err}"));
                err
            })?;
            downloaded += 1;
            let mut g = flate2::write::GzEncoder::new(std::fs::File::create(&cp)?, flate2::Compression::default());
            g.write_all(b.as_bytes())?;
            g.finish()?;
            eprintln!("  SRGI {}/{}: {s}..{e}", i + 1, chunks.len());
            b
        };
        let n = parse_csv(&body, &mut minute_points);
        let expected = ((*e - *s).num_days() + 1) * 1440;
        if n as i64 != expected {
            log.warn(&format!("SRGI {s}..{e}: {n} baris, seharusnya {expected}"));
        }
    }
    let n_min = minute_points.len();
    // seri jam-jaman: nilai sesaat tepat di jam bulat (prediksi, tidak dirata-rata)
    let points: Vec<TidePoint> = minute_points.into_iter().filter(|p| p.time_utc.timestamp() % 3600 == 0).collect();
    log.source(
        "pasut",
        &format!("Prediksi pasut SRGI BIG stasiun {} (tautan unduh Prediksi publik, datum {}, UTC)", cfg.station.to_uppercase(), cfg.datum),
        &format!("{}/series", cfg.base_url),
    );
    log.param("pasut.srgi.potongan_hari", cfg.chunk_days);
    log.param("pasut.srgi.jeda_detik", cfg.delay_seconds);
    Ok(TideSeries {
        provider: "srgi_prediksi".into(),
        kind: "prediksi".into(),
        station: format!("{} (SRGI BIG)", cfg.station.to_uppercase()),
        datum: cfg.datum.clone(),
        points,
        notes: vec![
            format!(
                "Prediksi harmonik SRGI BIG, {} permintaan × {} hari ({} diunduh baru, sisanya dari cache), {} titik per menit.",
                chunks.len(),
                cfg.chunk_days,
                downloaded,
                n_min
            ),
            "Nilai jam-jaman = nilai prediksi tepat pada menit :00 (tidak dirata-rata).".into(),
        ],
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn parse_srgi_csv() {
        let body = "Direktorat Sistem Referensi Geospasial\nStation Name: RMBG\nDatum : MSL\n\ntimestamp_utc,timestamp_local,predicted_height_m\n\"2017-01-01 00:00:00\",\"2017-01-01 00:00:00 UTC\",-0.415\n\"2017-01-01 00:01:00\",\"2017-01-01 00:01:00 UTC\",-0.416\n";
        let mut v = Vec::new();
        assert_eq!(super::parse_csv(body, &mut v), 2);
        assert!((v[0].height_m + 0.415).abs() < 1e-9);
    }
}
