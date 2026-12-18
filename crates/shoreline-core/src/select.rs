//! Pemilihan satu citra per tahun: pasut saat akuisisi paling dekat dengan
//! rata-rata tahunan (acuan MSL), lalu awan AOI paling kecil di dalam toleransi.
//! Hasilnya menjadi daftar persetujuan (approved.json) beserta alasannya.

use std::collections::BTreeMap;

use chrono::Datelike;

use crate::pipeline::{Acquisition, Project};
use crate::table::Table;

pub struct Pick {
    pub year: i32,
    pub chosen: Option<Acquisition>,
    pub n_candidates: usize,
    pub reason: String,
}

pub fn choose(acqs: &[Acquisition], tol: f64, prefer_cloud: f64, months: &[u32]) -> Vec<Pick> {
    let mut by: BTreeMap<i32, Vec<&Acquisition>> = BTreeMap::new();
    for a in acqs {
        by.entry(a.datetime_utc.year()).or_default().push(a);
    }
    let mut out = Vec::new();
    for (y, list) in by {
        let all_tide: Vec<&&Acquisition> = list.iter().filter(|a| a.diff_annual_m.is_some()).collect();
        let in_season: Vec<&&Acquisition> = all_tide.iter().copied().filter(|a| months.is_empty() || months.contains(&a.datetime_utc.month())).collect();
        let season_ok = !in_season.is_empty();
        let with_tide = if season_ok { in_season } else { all_tide };
        if with_tide.is_empty() {
            out.push(Pick { year: y, chosen: None, n_candidates: list.len(), reason: "tidak ada citra dengan data pasut".into() });
            continue;
        }
        let best = with_tide.iter().map(|a| a.diff_annual_m.unwrap().abs()).fold(f64::MAX, f64::min);
        let mut pool: Vec<&&Acquisition> = with_tide.iter().copied().filter(|a| a.diff_annual_m.unwrap().abs() <= best + tol).collect();
        pool.sort_by(|a, b| {
            a.cloud_aoi_pct
                .partial_cmp(&b.cloud_aoi_pct)
                .unwrap()
                .then(a.diff_annual_m.unwrap().abs().partial_cmp(&b.diff_annual_m.unwrap().abs()).unwrap())
        });
        let c = (*pool[0]).clone();
        let d = c.diff_annual_m.unwrap();
        let season = if months.is_empty() {
            String::new()
        } else if season_ok {
            format!("{} kandidat di bulan pilihan {:?}; ", with_tide.len(), months)
        } else {
            format!("tidak ada kandidat di bulan pilihan {:?}, dipakai semua bulan; ", months)
        };
        let reason = format!(
            "{season}|selisih| terkecil di tahun ini {:.3} m; {} citra dalam toleransi {:.2} m, dipilih awan AOI terkecil ({:.2}%{}); selisih terpilih {:+.3} m",
            best,
            pool.len(),
            tol,
            c.cloud_aoi_pct,
            if c.cloud_aoi_pct <= prefer_cloud { format!(", memenuhi opsi ketat <{prefer_cloud}%") } else { format!(", TIDAK memenuhi opsi ketat <{prefer_cloud}%") },
            d
        );
        out.push(Pick { year: y, chosen: Some(c), n_candidates: list.len(), reason });
    }
    out
}

pub fn run(p: &Project) -> anyhow::Result<Table> {
    let cfg = &p.cfg.analysis;
    let acqs: Vec<Acquisition> = p.load_state("acquisitions.json")?;
    let picks = choose(&acqs, cfg.tide_tolerance_m, cfg.prefer_cloud_pct, &cfg.prefer_months);
    let tzn = p.cfg.project.local_tz_name.to_lowercase();
    let mut t = Table::new(
        "05a_citra_terpilih_per_tahun",
        "Satu citra per tahun: musim sama, pasut terdekat rata-rata tahunan (MSL), lalu awan terkecil",
        &[
            ("tahun", 0),
            ("jumlah_kandidat", 0),
            ("id_citra", 0),
            ("tanggal", 0),
            ("jam_utc", 0),
            (&format!("jam_{tzn}"), 0),
            ("awan_aoi_pct", 2),
            ("pasut_m", 4),
            ("rata_tahunan_m", 4),
            ("selisih_m", 4),
            ("fase_pasut", 0),
            ("alasan", 0),
        ],
    );
    let mut ids = Vec::new();
    for pk in &picks {
        match &pk.chosen {
            Some(a) => {
                ids.push(a.id.clone());
                t.push(vec![
                    (pk.year as i64).into(),
                    pk.n_candidates.into(),
                    a.id.clone().into(),
                    a.datetime_utc.format("%Y-%m-%d").to_string().into(),
                    a.datetime_utc.format("%H:%M:%S").to_string().into(),
                    a.datetime_utc.with_timezone(&p.tz()).format("%H:%M:%S").to_string().into(),
                    a.cloud_aoi_pct.into(),
                    a.tide_m.into(),
                    a.annual_mean_m.into(),
                    a.diff_annual_m.into(),
                    a.tide_stage.clone().into(),
                    pk.reason.clone().into(),
                ]);
            }
            None => t.push(vec![(pk.year as i64).into(), pk.n_candidates.into(), "".into(), "".into(), "".into(), "".into(), crate::table::Cell::Empty, crate::table::Cell::Empty, crate::table::Cell::Empty, crate::table::Cell::Empty, "".into(), pk.reason.clone().into()]),
        }
    }
    let mut log = p.load_log();
    log.param("pilih.kriteria", format!("bulan pilihan {:?} (musim sama), lalu min |pasut − rata tahunan|, lalu awan AOI terkecil dalam toleransi {} m", cfg.prefer_months, cfg.tide_tolerance_m));
    log.info(&format!("Pemilihan otomatis 1 citra/tahun (atas delegasi user): {}", ids.join(", ")));
    p.save_state("approved.json", &ids)?;
    p.save_log(&log)?;
    t.notes.push("Kandidat = citra lolos sortir awan AOI (tabel 03/04). Acuan MSL = rata-rata tahunan dari seri pasut utama (tabel 02).".into());
    t.notes.push("Daftar ini disimpan sebagai daftar persetujuan (approved.json) untuk langkah NDWI+Otsu.".into());
    p.save_table(&t)?;
    Ok(t)
}
