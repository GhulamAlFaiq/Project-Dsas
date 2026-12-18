//! Membaca pasut dari file CSV/TXT (mis. ekspor SRGI BIG yang diunduh user sendiri).

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, Utc};

use super::{TidePoint, TideSeries};
use crate::config::FileTideConfig;
use crate::runlog::RunLog;

const FORMATS: &[&str] = &[
    "%Y-%m-%d %H:%M:%S",
    "%Y-%m-%d %H:%M",
    "%Y-%m-%dT%H:%M:%S",
    "%Y-%m-%dT%H:%M:%SZ",
    "%Y-%m-%dT%H:%M",
    "%Y/%m/%d %H:%M:%S",
    "%Y/%m/%d %H:%M",
    "%d/%m/%Y %H:%M:%S",
    "%d/%m/%Y %H:%M",
    "%d-%m-%Y %H:%M:%S",
    "%d-%m-%Y %H:%M",
    "%Y%m%d%H%M",
];

pub fn parse_time(s: &str, fmt: Option<&str>) -> Option<NaiveDateTime> {
    let s = s.trim().trim_matches('"');
    if let Some(f) = fmt {
        return NaiveDateTime::parse_from_str(s, f).ok();
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc).naive_utc());
    }
    for f in FORMATS {
        if let Ok(t) = NaiveDateTime::parse_from_str(s, f) {
            return Some(t);
        }
    }
    // hanya tanggal
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().and_then(|d| d.and_hms_opt(0, 0, 0))
}

fn detect_delim(sample: &str) -> u8 {
    let line = sample.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    for d in [b'\t', b';', b','] {
        if line.as_bytes().contains(&d) {
            return d;
        }
    }
    b' '
}

fn col_index(headers: &[String], spec: Option<&String>, default: usize) -> usize {
    match spec {
        None => default,
        Some(s) => s
            .parse::<usize>()
            .ok()
            .or_else(|| headers.iter().position(|h| h.trim().eq_ignore_ascii_case(s.trim())))
            .unwrap_or(default),
    }
}

pub fn load(cfg: &FileTideConfig, log: &mut RunLog) -> anyhow::Result<TideSeries> {
    let scale = match cfg.unit.as_str() {
        "m" => 1.0,
        "cm" => 0.01,
        "mm" => 0.001,
        u => anyhow::bail!("satuan tidak dikenal: {u}"),
    };
    let offset = Duration::seconds((cfg.utc_offset_hours * 3600.0) as i64);
    let mut points = Vec::new();
    let mut skipped = 0usize;
    for path in &cfg.paths {
        let txt = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("gagal membaca {}: {e}", path.display()))?;
        let delim = match cfg.delimiter.as_deref() {
            Some("\\t") | Some("tab") => b'\t',
            Some(d) if !d.is_empty() => d.as_bytes()[0],
            _ => detect_delim(&txt),
        };
        let mut rdr = csv::ReaderBuilder::new()
            .delimiter(delim)
            .has_headers(false)
            .flexible(true)
            .trim(csv::Trim::All)
            .from_reader(txt.as_bytes());
        let mut headers: Vec<String> = Vec::new();
        for rec in rdr.records() {
            let rec = rec?;
            let fields: Vec<String> = if delim == b' ' {
                rec.iter().flat_map(|f| f.split_whitespace().map(String::from).collect::<Vec<_>>()).collect()
            } else {
                rec.iter().map(String::from).collect()
            };
            if fields.is_empty() || fields[0].starts_with('#') {
                continue;
            }
            let ti = col_index(&headers, cfg.time_column.as_ref(), 0);
            let hi = col_index(&headers, cfg.height_column.as_ref(), 1);
            // tanggal dan jam di kolom terpisah ("2023-01-01" "00:00")
            let (tstr, hstr) = if cfg.time_column.is_none()
                && fields.len() >= 3
                && fields[1].contains(':')
                && parse_time(&fields[0], None).is_some()
            {
                (format!("{} {}", fields[0], fields[1]), fields.get(2).cloned())
            } else {
                (fields.get(ti).cloned().unwrap_or_default(), fields.get(hi).cloned())
            };
            let t = parse_time(&tstr, cfg.time_format.as_deref());
            let h = hstr.and_then(|h| h.replace(',', ".").parse::<f64>().ok());
            match (t, h) {
                (Some(t), Some(h)) => points.push(TidePoint { time_utc: (t - offset).and_utc(), height_m: h * scale }),
                _ => {
                    if headers.is_empty() && points.is_empty() {
                        headers = fields.clone();
                    } else {
                        skipped += 1;
                    }
                }
            }
        }
        log.source("pasut", "file lokal", &path.display().to_string());
    }
    anyhow::ensure!(!points.is_empty(), "tidak ada baris pasut yang terbaca dari file");
    let mut notes = vec![format!("Zona waktu file: UTC{:+} jam, satuan {}", cfg.utc_offset_hours, cfg.unit)];
    if skipped > 0 {
        notes.push(format!("{skipped} baris dilewati (tidak dapat dibaca)"));
    }
    Ok(TideSeries {
        provider: "file".into(),
        kind: cfg.kind.clone().unwrap_or_else(|| "observasi".into()),
        station: cfg.station.clone().unwrap_or_else(|| "file".into()),
        datum: cfg.datum.clone().unwrap_or_else(|| "sesuai file".into()),
        points,
        notes,
    })
}
