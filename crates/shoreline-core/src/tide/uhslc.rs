//! UHSLC hourly sea level via ERDDAP (gratis, publik). sea_level dalam mm,
//! datum = nol stasiun (station zero).

use chrono::{DateTime, Utc};

use super::{TidePoint, TideSeries};
use crate::config::UhslcConfig;
use crate::http;
use crate::runlog::RunLog;

pub fn fetch(cfg: &UhslcConfig, start: DateTime<Utc>, end: DateTime<Utc>, log: &mut RunLog) -> anyhow::Result<TideSeries> {
    let url = format!(
        "{}/{}.csv?time,sea_level&uhslc_id={}&time%3E={}&time%3C{}",
        cfg.erddap_url,
        cfg.dataset,
        cfg.uhslc_id,
        start.format("%Y-%m-%dT%H:%M:%SZ"),
        end.format("%Y-%m-%dT%H:%M:%SZ")
    );
    let body = http::get_string(&url)?;
    let mut points = Vec::new();
    for line in body.lines().skip(2) {
        let mut it = line.split(',');
        let (Some(t), Some(h)) = (it.next(), it.next()) else { continue };
        let (Ok(t), Ok(h)) = (DateTime::parse_from_rfc3339(t), h.parse::<f64>()) else { continue };
        if h > -30000.0 {
            points.push(TidePoint { time_utc: t.with_timezone(&Utc), height_m: h / 1000.0 });
        }
    }
    log.source("pasut", &format!("UHSLC {} id {}", cfg.dataset, cfg.uhslc_id), &url);
    Ok(TideSeries {
        provider: "uhslc".into(),
        kind: "observasi".into(),
        station: format!("UHSLC {}", cfg.uhslc_id),
        datum: "nol stasiun UHSLC".into(),
        points,
        notes: vec![format!("Dataset {}", cfg.dataset)],
    })
}
