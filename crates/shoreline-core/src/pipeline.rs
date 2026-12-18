//! Alur kerja langkah 1–4 (+5 setelah persetujuan). Setiap langkah menyimpan
//! hasilnya di folder keluaran sehingga bisa dijalankan terpisah.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, Duration, FixedOffset, Utc};
use serde::{Deserialize, Serialize};

use crate::cloud::{self, AoiCloud};
use crate::config::{Config, TideProviderConfig};
use crate::geo::Aoi;
use crate::runlog::RunLog;
use crate::stac::{self, Item};
use crate::table::{self, Cell, Table};
use crate::tide::{self, TideSeries};

pub struct Project {
    pub cfg: Config,
    pub config_path: PathBuf,
    pub out: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnnualMean {
    pub year: i32,
    pub n_hours: usize,
    pub expected_hours: usize,
    pub coverage_pct: f64,
    pub mean_m: Option<f64>,
    pub min_m: Option<f64>,
    pub max_m: Option<f64>,
    pub std_m: Option<f64>,
    pub valid: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub item: Item,
    pub cloud: Option<AoiCloud>,
    pub passed: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Acquisition {
    pub id: String,
    pub tile: String,
    pub datetime_utc: DateTime<Utc>,
    pub cloud_aoi_pct: f64,
    pub tide_m: Option<f64>,
    pub annual_mean_m: Option<f64>,
    pub diff_annual_m: Option<f64>,
    pub diff_web_msl_m: Option<f64>,
    pub tide_stage: String,
}

impl Project {
    pub fn open(config_path: &Path) -> anyhow::Result<Project> {
        let (cfg, _) = Config::load(config_path)?;
        let out = cfg.project.output_dir.clone();
        std::fs::create_dir_all(out.join("tabel"))?;
        std::fs::create_dir_all(out.join("state"))?;
        Ok(Project { cfg, config_path: config_path.to_path_buf(), out })
    }

    fn tz(&self) -> FixedOffset {
        FixedOffset::east_opt(self.cfg.project.local_utc_offset_hours * 3600).unwrap()
    }
    fn local(&self, t: DateTime<Utc>) -> String {
        t.with_timezone(&self.tz()).format("%Y-%m-%d %H:%M:%S").to_string()
    }
    fn state(&self, name: &str) -> PathBuf {
        self.out.join("state").join(name)
    }
    fn save_state<T: Serialize>(&self, name: &str, v: &T) -> anyhow::Result<()> {
        std::fs::write(self.state(name), serde_json::to_string_pretty(v)?)?;
        Ok(())
    }
    pub fn load_state<T: for<'de> Deserialize<'de>>(&self, name: &str) -> anyhow::Result<T> {
        let p = self.state(name);
        let txt = std::fs::read_to_string(&p).map_err(|_| anyhow::anyhow!("{} belum ada; jalankan langkah sebelumnya dulu", p.display()))?;
        Ok(serde_json::from_str(&txt)?)
    }
    fn save_table(&self, t: &Table) -> anyhow::Result<()> {
        t.write_csv(&self.out.join("tabel").join(format!("{}.csv", t.name)))?;
        t.write_json(&self.state(&format!("table_{}.json", t.name)))?;
        Ok(())
    }
    pub fn load_log(&self) -> RunLog {
        self.load_state("run_log.json").unwrap_or_else(|_| RunLog::new())
    }
    pub fn save_log(&self, log: &RunLog) -> anyhow::Result<()> {
        self.save_state("run_log.json", log)
    }

    fn log_params(&self, log: &mut RunLog) {
        let c = &self.cfg;
        log.param("proyek", &c.project.name);
        log.param("rentang_tahun", format!("{}–{}", c.project.start_year, c.project.end_year));
        log.param("zona_waktu_tampilan", format!("{} (UTC{:+})", c.project.local_tz_name, c.project.local_utc_offset_hours));
    }

    // ---------------- Langkah 1: pasut ----------------
    pub fn step_tide(&self) -> anyhow::Result<Table> {
        let mut log = self.load_log();
        self.log_params(&mut log);
        let (s, e) = tide::year_range(self.cfg.project.start_year, self.cfg.project.end_year);
        let provider_desc = match &self.cfg.tide.provider {
            TideProviderConfig::File(_) => "file",
            TideProviderConfig::Ioc(_) => "ioc",
            TideProviderConfig::Uhslc(_) => "uhslc",
            TideProviderConfig::Harmonic(_) => "harmonic",
        };
        log.param("pasut.penyedia", provider_desc);
        log.param("pasut.konfigurasi", serde_json::to_string(&self.cfg.tide.provider)?);
        let raw = tide::fetch(&self.cfg.tide, s, e, Some(self.out.join("cache")), &mut log)?;
        anyhow::ensure!(!raw.points.is_empty(), "penyedia pasut tidak mengembalikan data untuk {}–{}", s.date_naive(), e.date_naive());
        let mut hourly = raw.to_hourly();
        if hourly.kind == "observasi" {
            let (n, jumps) = tide::qc_hourly(&mut hourly, 8.0, 1.0, 0.3);
            hourly.notes.push(format!("QC jam-jaman: {n} nilai dibuang (menyimpang dari median bergerak 7 hari > max(1,0 m; 8·MAD))"));
            for j in &jumps {
                log.warn(j);
                hourly.notes.push(j.clone());
            }
            log.param("pasut.qc", "median bergerak 7 hari, ambang max(1,0 m; 8·1,4826·MAD), deteksi lompatan median bulanan > 0,3 m");
        }
        log.info(&format!("Pasut: {} titik mentah -> {} titik jam-jaman ({} .. {})", raw.points.len(), hourly.points.len(), hourly.points.first().unwrap().time_utc, hourly.points.last().unwrap().time_utc));
        self.save_state("tide_hourly.json", &hourly)?;
        let tzn = &self.cfg.project.local_tz_name;
        let mut t = Table::new(
            "01_pasut_jam",
            &format!("Data pasut jam-jaman – {} ({}, {})", hourly.station, hourly.kind, hourly.provider),
            &[("waktu_utc", 0), (&format!("waktu_{}", tzn.to_lowercase()), 0), ("tinggi_m", 4)],
        );
        for p in &hourly.points {
            t.push(vec![p.time_utc.format("%Y-%m-%d %H:%M:%S").to_string().into(), self.local(p.time_utc).into(), p.height_m.into()]);
        }
        t.notes.push(format!("Datum: {}", hourly.datum));
        t.notes.extend(hourly.notes.iter().cloned());
        t.notes.push("Nilai jam-jaman = rata-rata data mentah dalam ±30 menit dari jam bulat.".into());
        self.save_table(&t)?;
        self.save_log(&log)?;
        Ok(t)
    }

    // ---------------- Langkah 2: rata-rata tahunan ----------------
    pub fn step_annual(&self) -> anyhow::Result<Table> {
        let mut log = self.load_log();
        let series: TideSeries = self.load_state("tide_hourly.json")?;
        let means = annual_means(&series, self.cfg.project.start_year, self.cfg.project.end_year, self.cfg.tide.min_year_coverage_pct);
        self.save_state("annual_means.json", &means)?;
        log.param("rata_tahunan.cakupan_min_pct", self.cfg.tide.min_year_coverage_pct);
        let web = self.cfg.tide.reference_msl_web_m;
        let mut t = Table::new(
            "02_rata_tahunan",
            "Rata-rata tahunan muka air dari data jam-jaman (acuan MSL per tahun)",
            &[
                ("tahun", 0),
                ("jumlah_jam", 0),
                ("jam_seharusnya", 0),
                ("cakupan_pct", 1),
                ("rata_rata_m", 4),
                ("min_m", 3),
                ("max_m", 3),
                ("simpangan_baku_m", 4),
                ("sah", 0),
                ("msl_web_m", 4),
                ("selisih_vs_msl_web_m", 4),
            ],
        );
        for m in &means {
            t.push(vec![
                (m.year as i64).into(),
                m.n_hours.into(),
                m.expected_hours.into(),
                m.coverage_pct.into(),
                m.mean_m.into(),
                m.min_m.into(),
                m.max_m.into(),
                m.std_m.into(),
                (if m.valid { "ya" } else { "tidak (cakupan kurang)" }).into(),
                web.into(),
                m.mean_m.zip(web).map(|(a, b)| a - b).into(),
            ]);
        }
        // rata-rata keseluruhan
        let all: Vec<f64> = series.points.iter().map(|p| p.height_m).collect();
        if !all.is_empty() {
            let mean = all.iter().sum::<f64>() / all.len() as f64;
            t.push(vec![
                "semua".into(),
                all.len().into(),
                Cell::Empty,
                Cell::Empty,
                mean.into(),
                Cell::Empty,
                Cell::Empty,
                Cell::Empty,
                Cell::Empty,
                web.into(),
                web.map(|w| mean - w).into(),
            ]);
        }
        t.notes.push(format!("Seri: {} – {} ({}), datum {}", series.provider, series.station, series.kind, series.datum));
        t.notes.push(format!(
            "Tahun dianggap sah jika cakupan data ≥ {:.0}% dari jam dalam setahun.",
            self.cfg.tide.min_year_coverage_pct
        ));
        if let Some(n) = &self.cfg.tide.reference_msl_web_note {
            t.notes.push(format!("MSL web: {n}"));
        } else if web.is_none() {
            t.notes.push("MSL web belum diisi (tide.reference_msl_web_m di konfigurasi).".into());
        }
        if series.kind == "prediksi" {
            t.notes.push("Catatan: seri prediksi tidak memuat perubahan muka laut non-pasut (musim, ENSO, tren); rata-rata tahunannya hampir konstan.".into());
        }
        self.save_table(&t)?;
        self.save_log(&log)?;
        Ok(t)
    }

    // ---------------- Langkah 3: katalog + awan AOI ----------------
    pub fn step_catalog(&self) -> anyhow::Result<Table> {
        let mut log = self.load_log();
        let aoi = Aoi::from_config(&self.cfg.aoi)?;
        let im = &self.cfg.imagery;
        log.param("aoi", &aoi.description);
        log.param("aoi.bbox", format!("{:?}", aoi.bbox()));
        log.param("citra.katalog", serde_json::to_string(&im.catalog)?);
        log.param("citra.awan_aoi_maks_pct", im.max_cloud_aoi_pct);
        log.param("citra.saring_awal_awan_petak_pct", im.tile_cloud_prefilter_pct);
        log.param("citra.kelas_awan_scl", format!("{:?}", im.scl_cloud_classes));
        log.param("citra.overview_scl", im.scl_overview_level);
        log.param("citra.min_valid_aoi_pct", im.min_valid_aoi_pct);
        let items = stac::search(&im.catalog, &aoi, self.cfg.project.start_year, self.cfg.project.end_year, &mut log)?;
        log.info(&format!("Katalog: {} item Sentinel-2 L2A (setelah buang duplikat)", items.len()));
        let todo: Vec<&Item> = items.iter().filter(|i| i.tile_cloud_pct.unwrap_or(0.0) <= im.tile_cloud_prefilter_pct).collect();
        log.info(&format!("{} item lolos saring awal awan petak ≤ {}%; menghitung awan di AOI dari SCL...", todo.len(), im.tile_cloud_prefilter_pct));
        let done = std::sync::atomic::AtomicUsize::new(0);
        let n = todo.len();
        let clouds = stac::parallel_map(&todo, 6, |it| {
            let r = cloud::aoi_cloud(it, &aoi, &im.scl_cloud_classes, im.scl_overview_level);
            let k = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if k % 20 == 0 || k == n {
                eprintln!("  SCL {k}/{n}");
            }
            (it.id.clone(), r)
        });
        let cmap: BTreeMap<String, anyhow::Result<AoiCloud>> = clouds.into_iter().collect();
        let mut cands = Vec::new();
        let mut bytes = 0u64;
        for it in &items {
            let (cloud, passed, reason) = match cmap.get(&it.id) {
                None => (None, false, format!("awan petak {:.1}% > saring awal", it.tile_cloud_pct.unwrap_or(f64::NAN))),
                Some(Err(e)) => (None, false, format!("gagal baca SCL: {e}")),
                Some(Ok(c)) => {
                    bytes += c.bytes_fetched;
                    if c.valid_pct < im.min_valid_aoi_pct {
                        (Some(c.clone()), false, format!("AOI berdata hanya {:.1}%", c.valid_pct))
                    } else if c.cloud_pct >= im.max_cloud_aoi_pct {
                        (Some(c.clone()), false, format!("awan AOI {:.2}% ≥ {}%", c.cloud_pct, im.max_cloud_aoi_pct))
                    } else {
                        (Some(c.clone()), true, "lolos".into())
                    }
                }
            };
            cands.push(Candidate { item: it.clone(), cloud, passed, reason });
        }
        log.info(&format!(
            "Lolos sortir: {} dari {} (data SCL diunduh {:.1} MB)",
            cands.iter().filter(|c| c.passed).count(),
            cands.len(),
            bytes as f64 / 1e6
        ));
        self.save_state("candidates.json", &cands)?;
        let t = self.catalog_table(&cands, false);
        self.save_table(&t)?;
        self.save_table(&self.catalog_table(&cands, true))?;
        self.save_log(&log)?;
        Ok(t)
    }

    fn catalog_table(&self, cands: &[Candidate], all: bool) -> Table {
        let tzn = self.cfg.project.local_tz_name.to_lowercase();
        let (name, title) = if all {
            ("03a_katalog_semua", "Katalog Sentinel-2 L2A lengkap beserta alasan sortir")
        } else {
            ("03_citra_lolos_sortir", "Daftar citra Sentinel-2 L2A setelah sortir awan di AOI")
        };
        let mut t = Table::new(
            name,
            title,
            &[
                ("no", 0),
                ("id_citra", 0),
                ("petak", 0),
                ("satelit", 0),
                ("waktu_akuisisi_utc", 0),
                (&format!("waktu_akuisisi_{tzn}"), 0),
                ("awan_petak_pct", 2),
                ("awan_aoi_pct", 2),
                ("aoi_berdata_pct", 1),
                ("air_aoi_pct", 1),
                ("baseline", 0),
                ("status", 0),
            ],
        );
        let mut no = 0;
        for c in cands.iter().filter(|c| all || c.passed) {
            no += 1;
            t.push(vec![
                (no as i64).into(),
                c.item.id.clone().into(),
                c.item.tile.clone().into(),
                c.item.platform.clone().into(),
                c.item.datetime.format("%Y-%m-%d %H:%M:%S").to_string().into(),
                self.local(c.item.datetime).into(),
                c.item.tile_cloud_pct.into(),
                c.cloud.as_ref().map(|x| x.cloud_pct).into(),
                c.cloud.as_ref().map(|x| x.valid_pct).into(),
                c.cloud.as_ref().map(|x| x.water_pct).into(),
                c.item.processing_baseline.clone().unwrap_or_default().into(),
                c.reason.clone().into(),
            ]);
        }
        let im = &self.cfg.imagery;
        t.notes.push(format!(
            "Awan AOI = piksel SCL kelas {:?} / piksel AOI berdata, overview SCL tingkat {} (resolusi {} m). Batas lolos < {}%.",
            im.scl_cloud_classes,
            im.scl_overview_level,
            20 << im.scl_overview_level,
            im.max_cloud_aoi_pct
        ));
        t
    }

    // ---------------- Langkah 4: pasut saat akuisisi ----------------
    pub fn step_compare(&self) -> anyhow::Result<Table> {
        let mut log = self.load_log();
        let series: TideSeries = self.load_state("tide_hourly.json")?;
        let means: Vec<AnnualMean> = self.load_state("annual_means.json")?;
        let cands: Vec<Candidate> = self.load_state("candidates.json")?;
        let gap = Duration::minutes((self.cfg.tide.max_interp_gap_hours * 60.0) as i64);
        let web = self.cfg.tide.reference_msl_web_m;
        let mut acqs = Vec::new();
        for c in cands.iter().filter(|c| c.passed) {
            let t = c.item.datetime;
            let h = series.at(t, gap);
            let am = means.iter().find(|m| m.year == t.year()).and_then(|m| m.mean_m);
            let before = series.at(t - Duration::minutes(30), gap);
            let after = series.at(t + Duration::minutes(30), gap);
            let stage = match (before, after) {
                (Some(b), Some(a)) if a - b > 0.005 => "naik (pasang)".to_string(),
                (Some(b), Some(a)) if b - a > 0.005 => "turun (surut)".to_string(),
                (Some(_), Some(_)) => "dekat puncak/lembah".to_string(),
                _ => "-".to_string(),
            };
            acqs.push(Acquisition {
                id: c.item.id.clone(),
                tile: c.item.tile.clone(),
                datetime_utc: t,
                cloud_aoi_pct: c.cloud.as_ref().map(|x| x.cloud_pct).unwrap_or(f64::NAN),
                tide_m: h,
                annual_mean_m: am,
                diff_annual_m: h.zip(am).map(|(a, b)| a - b),
                diff_web_msl_m: h.zip(web).map(|(a, b)| a - b),
                tide_stage: stage,
            });
        }
        let missing = acqs.iter().filter(|a| a.tide_m.is_none()).count();
        if missing > 0 {
            log.warn(&format!("{missing} citra tidak punya data pasut pada waktu akuisisi (celah > {} jam)", self.cfg.tide.max_interp_gap_hours));
        }
        log.param("banding.celah_interpolasi_maks_jam", self.cfg.tide.max_interp_gap_hours);
        self.save_state("acquisitions.json", &acqs)?;
        let tzn = self.cfg.project.local_tz_name.to_lowercase();
        let mut t = Table::new(
            "04_pasut_saat_akuisisi",
            "Tinggi pasut saat akuisisi citra vs rata-rata tahunan",
            &[
                ("no", 0),
                ("id_citra", 0),
                ("tanggal", 0),
                ("jam_utc", 0),
                (&format!("jam_{tzn}"), 0),
                ("awan_aoi_pct", 2),
                ("pasut_saat_akuisisi_m", 4),
                ("rata_tahunan_m", 4),
                ("selisih_vs_tahunan_m", 4),
                ("msl_web_m", 4),
                ("selisih_vs_msl_web_m", 4),
                ("fase_pasut", 0),
            ],
        );
        for (i, a) in acqs.iter().enumerate() {
            t.push(vec![
                ((i + 1) as i64).into(),
                a.id.clone().into(),
                a.datetime_utc.format("%Y-%m-%d").to_string().into(),
                a.datetime_utc.format("%H:%M:%S").to_string().into(),
                a.datetime_utc.with_timezone(&self.tz()).format("%H:%M:%S").to_string().into(),
                a.cloud_aoi_pct.into(),
                a.tide_m.into(),
                a.annual_mean_m.into(),
                a.diff_annual_m.into(),
                web.into(),
                a.diff_web_msl_m.into(),
                a.tide_stage.clone().into(),
            ]);
        }
        t.notes.push(format!(
            "Waktu akuisisi dari metadata STAC (UTC). {} = UTC{:+}. Pasut diinterpolasi linear dari seri jam-jaman ({} – {}).",
            self.cfg.project.local_tz_name, self.cfg.project.local_utc_offset_hours, series.provider, series.station
        ));
        t.notes.push("Selisih positif = muka air saat akuisisi lebih tinggi dari rata-rata tahunannya.".into());
        self.save_table(&t)?;
        self.save_log(&log)?;
        Ok(t)
    }

    // ---------------- Persetujuan ----------------
    pub fn approve(&self, ids: &[String], all: bool) -> anyhow::Result<Vec<String>> {
        let acqs: Vec<Acquisition> = self.load_state("acquisitions.json")?;
        let chosen: Vec<String> = if all {
            acqs.iter().map(|a| a.id.clone()).collect()
        } else {
            for id in ids {
                anyhow::ensure!(acqs.iter().any(|a| &a.id == id), "id {id} tidak ada di daftar langkah 4");
            }
            ids.to_vec()
        };
        self.save_state("approved.json", &chosen)?;
        let mut log = self.load_log();
        log.info(&format!("Disetujui user: {} citra", chosen.len()));
        self.save_log(&log)?;
        Ok(chosen)
    }

    pub fn approved(&self) -> Vec<String> {
        self.load_state("approved.json").unwrap_or_default()
    }

    // ---------------- Ekspor ----------------
    pub fn export(&self) -> anyhow::Result<PathBuf> {
        let log = self.load_log();
        let mut tables = Vec::new();
        for n in ["01_pasut_jam", "02_rata_tahunan", "03_citra_lolos_sortir", "03a_katalog_semua", "04_pasut_saat_akuisisi", "05_ndwi_otsu"] {
            if let Ok(t) = Table::read_json(&self.state(&format!("table_{n}.json"))) {
                tables.push(t);
            }
        }
        let lt = log_table(&log);
        lt.write_csv(&self.out.join("tabel").join("00_log_sumber_parameter.csv"))?;
        let mut refs: Vec<&Table> = vec![&lt];
        refs.extend(tables.iter());
        let path = self.out.join(format!("laporan_{}.xlsx", sanitize(&self.cfg.project.name)));
        table::write_xlsx(&refs, &path)?;
        std::fs::write(self.out.join("log_proses.json"), serde_json::to_string_pretty(&log)?)?;
        Ok(path)
    }
}

pub fn annual_means(series: &TideSeries, y0: i32, y1: i32, min_cov: f64) -> Vec<AnnualMean> {
    let mut by: BTreeMap<i32, Vec<f64>> = BTreeMap::new();
    for p in &series.points {
        by.entry(p.time_utc.year()).or_default().push(p.height_m);
    }
    (y0..=y1)
        .map(|y| {
            let v = by.remove(&y).unwrap_or_default();
            let (s, e) = tide::year_range(y, y);
            let expected = ((e - s).num_hours().max(0)) as usize;
            let n = v.len();
            let cov = if expected > 0 { 100.0 * n as f64 / expected as f64 } else { 0.0 };
            let (mean, min, max, std) = if n > 0 {
                let m = v.iter().sum::<f64>() / n as f64;
                let sd = (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / n as f64).sqrt();
                (Some(m), v.iter().cloned().reduce(f64::min), v.iter().cloned().reduce(f64::max), Some(sd))
            } else {
                (None, None, None, None)
            };
            AnnualMean { year: y, n_hours: n, expected_hours: expected, coverage_pct: cov, mean_m: mean, min_m: min, max_m: max, std_m: std, valid: cov >= min_cov }
        })
        .collect()
}

pub fn log_table(log: &RunLog) -> Table {
    let mut t = Table::new("00_log", "Log sumber data dan parameter", &[("jenis", 0), ("butir", 0), ("nilai", 0), ("waktu_akses_utc", 0)]);
    t.push(vec!["aplikasi".into(), "versi shoreline-acq".into(), log.app_version.clone().into(), Cell::Empty]);
    for s in &log.sources {
        t.push(vec!["sumber".into(), format!("{}: {}", s.step, s.description).into(), s.location.clone().into(), s.accessed_utc.format("%Y-%m-%d %H:%M:%S").to_string().into()]);
    }
    // parameter terakhir per kunci
    let mut seen = BTreeMap::new();
    for (k, v) in &log.parameters {
        seen.insert(k.clone(), v.clone());
    }
    for (k, v) in seen {
        t.push(vec!["parameter".into(), k.into(), v.into(), Cell::Empty]);
    }
    for w in &log.warnings {
        t.push(vec!["peringatan".into(), Cell::Empty, w.clone().into(), Cell::Empty]);
    }
    for m in &log.messages {
        t.push(vec!["catatan".into(), Cell::Empty, m.clone().into(), Cell::Empty]);
    }
    t
}

fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}
