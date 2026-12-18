//! Konfigurasi proyek (TOML). Semua yang spesifik lokasi ada di sini, sehingga
//! aplikasi bisa dipakai untuk area dan stasiun lain.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub project: ProjectConfig,
    pub aoi: AoiConfig,
    pub tide: TideConfig,
    pub imagery: ImageryConfig,
    #[serde(default)]
    pub water: WaterConfig,
    #[serde(default)]
    pub analysis: AnalysisConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectConfig {
    pub name: String,
    pub start_year: i32,
    pub end_year: i32,
    /// Folder keluaran (tabel, log, citra). Relatif terhadap file konfigurasi.
    pub output_dir: PathBuf,
    /// Selisih zona waktu lokal untuk tampilan (jam), WIB = 7
    #[serde(default = "default_tz")]
    pub local_utc_offset_hours: i32,
    #[serde(default = "default_tz_name")]
    pub local_tz_name: String,
}
fn default_tz() -> i32 {
    7
}
fn default_tz_name() -> String {
    "WIB".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AoiConfig {
    /// File GeoJSON (Polygon/MultiPolygon, EPSG:4326). Jika kosong, pakai bbox.
    pub geojson: Option<PathBuf>,
    /// [min_lon, min_lat, max_lon, max_lat]
    pub bbox: Option<[f64; 4]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TideConfig {
    pub provider: TideProviderConfig,
    /// Penyedia pembanding (opsional), mis. prediksi EOT20 di samping data utama
    pub comparison: Option<TideProviderConfig>,
    /// Label pembanding untuk tabel, mis. "EOT20"
    pub comparison_label: Option<String>,
    /// Nilai MSL yang tercantum di web/sumber resmi (m), sebagai pembanding.
    pub reference_msl_web_m: Option<f64>,
    /// Keterangan asal nilai MSL web (mis. "SRGI BIG, halaman RMBG, diakses 2026-12-18")
    pub reference_msl_web_note: Option<String>,
    /// Celah maksimum (jam) untuk interpolasi saat akuisisi
    #[serde(default = "default_gap")]
    pub max_interp_gap_hours: f64,
    /// Cakupan minimum data per tahun (%) agar rata-rata tahunan dianggap sah
    #[serde(default = "default_cov")]
    pub min_year_coverage_pct: f64,
}
fn default_gap() -> f64 {
    2.0
}
fn default_cov() -> f64 {
    70.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TideProviderConfig {
    /// File ekspor (mis. dari SRGI BIG setelah user login, atau data resmi dari BIG)
    File(FileTideConfig),
    /// IOC Sea Level Station Monitoring Facility (observasi, publik)
    Ioc(IocConfig),
    /// UHSLC fast delivery hourly via ERDDAP (observasi, publik)
    Uhslc(UhslcConfig),
    /// Prediksi dari konstanta harmonik (dari model global, literatur, atau analisis)
    Harmonic(HarmonicConfig),
    /// Prediksi SRGI BIG lewat tautan unduh Prediksi publik (tanpa login)
    #[serde(rename = "srgi_prediksi")]
    SrgiPrediksi(SrgiConfig),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SrgiConfig {
    /// Kode stasiun SRGI, mis. "rmbg"
    pub station: String,
    /// "MSL", "LAT", atau "HAT"
    #[serde(default = "default_srgi_datum")]
    pub datum: String,
    #[serde(default = "default_srgi_url")]
    pub base_url: String,
    /// Panjang potongan (hari) per permintaan; tombol "1 Bulan" di situs = 30 hari
    #[serde(default = "default_srgi_chunk")]
    pub chunk_days: u32,
    /// Jeda antar permintaan (detik)
    #[serde(default = "default_srgi_delay")]
    pub delay_seconds: f64,
}
fn default_srgi_datum() -> String {
    "MSL".into()
}
fn default_srgi_url() -> String {
    "https://srgi.big.go.id/tides_data/prediksi/download".into()
}
fn default_srgi_chunk() -> u32 {
    30
}
fn default_srgi_delay() -> f64 {
    3.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileTideConfig {
    /// Satu atau beberapa file CSV/TXT
    pub paths: Vec<PathBuf>,
    /// Nama/indeks kolom waktu (default: kolom pertama)
    pub time_column: Option<String>,
    /// Nama/indeks kolom tinggi (default: kolom kedua)
    pub height_column: Option<String>,
    /// Format waktu chrono, mis. "%Y-%m-%d %H:%M:%S". Kosong = deteksi otomatis.
    pub time_format: Option<String>,
    /// Zona waktu data di file (jam terhadap UTC). Data SRGI umumnya dicek dulu: UTC atau WIB.
    pub utc_offset_hours: f64,
    /// Satuan tinggi: "m", "cm", "mm"
    #[serde(default = "default_unit")]
    pub unit: String,
    pub station: Option<String>,
    pub datum: Option<String>,
    /// "observasi" atau "prediksi"
    pub kind: Option<String>,
    /// Pemisah kolom; kosong = deteksi otomatis (, ; tab)
    pub delimiter: Option<String>,
}
fn default_unit() -> String {
    "m".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IocConfig {
    /// Kode stasiun IOC (lihat ioc-sealevelmonitoring.org/list.php)
    pub code: String,
    /// Sensor yang dipakai (rad, prs, enc, flt, ...). Kosong = sensor pertama yang ada.
    pub sensor: Option<String>,
    #[serde(default = "default_ioc_url")]
    pub base_url: String,
    /// Lompatan (hari) per permintaan; layanan membatasi jumlah baris per permintaan.
    #[serde(default = "default_chunk")]
    pub chunk_days: u32,
    /// Buang nilai di luar median ± k*MAD (pembersihan spike sederhana). 0 = nonaktif.
    #[serde(default = "default_despike")]
    pub despike_mad_k: f64,
}
fn default_ioc_url() -> String {
    "https://www.ioc-sealevelmonitoring.org/service.php".into()
}
fn default_chunk() -> u32 {
    7
}
fn default_despike() -> f64 {
    6.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UhslcConfig {
    /// ID stasiun UHSLC (angka)
    pub uhslc_id: u32,
    #[serde(default = "default_uhslc_url")]
    pub erddap_url: String,
    /// "global_hourly_fast" (fast delivery) atau "global_hourly_rqds" (research quality)
    #[serde(default = "default_uhslc_ds")]
    pub dataset: String,
}
fn default_uhslc_url() -> String {
    "https://uhslc.soest.hawaii.edu/erddap/tabledap".into()
}
fn default_uhslc_ds() -> String {
    "global_hourly_fast".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarmonicConfig {
    /// JSON `HarmonicSet` (lihat docs/pasut.md)
    pub constants_file: PathBuf,
    pub step_minutes: Option<u32>,
    pub station_name: Option<String>,
    pub datum: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageryConfig {
    pub catalog: CatalogConfig,
    /// Batas awan di dalam AOI (%), mis. 10 atau 5
    pub max_cloud_aoi_pct: f64,
    /// Saring awal berdasarkan awan petak (eo:cloud_cover) sebelum membaca SCL (%)
    #[serde(default = "default_prefilter")]
    pub tile_cloud_prefilter_pct: f64,
    /// Kelas SCL yang dihitung sebagai awan. Default: 3 (bayangan), 8, 9, 10 (cirrus)
    #[serde(default = "default_cloud_classes")]
    pub scl_cloud_classes: Vec<u8>,
    /// Tingkat overview COG untuk SCL (0=20 m, 1=40 m, 2=80 m)
    #[serde(default = "default_ov")]
    pub scl_overview_level: usize,
    /// Minimal bagian AOI yang berisi data (bukan nodata) agar citra dipakai (%)
    #[serde(default = "default_min_valid")]
    pub min_valid_aoi_pct: f64,
}
fn default_prefilter() -> f64 {
    80.0
}
fn default_cloud_classes() -> Vec<u8> {
    vec![3, 8, 9, 10]
}
fn default_ov() -> usize {
    1
}
fn default_min_valid() -> f64 {
    90.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CatalogConfig {
    /// STAC API (mis. Earth Search v1: https://earth-search.aws.element84.com/v1, koleksi sentinel-2-l2a)
    StacApi { url: String, collection: String },
    /// Membaca item STAC langsung dari bucket S3 publik sentinel-cogs (tanpa API)
    S3Static {
        #[serde(default = "default_bucket")]
        bucket_url: String,
        #[serde(default = "default_prefix")]
        prefix: String,
    },
}
fn default_bucket() -> String {
    "https://sentinel-cogs.s3.us-west-2.amazonaws.com".into()
}
fn default_prefix() -> String {
    "sentinel-s2-l2a-cogs".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WaterConfig {
    /// Band hijau dan NIR untuk NDWI (McFeeters): (G - NIR) / (G + NIR)
    pub green_asset: String,
    pub nir_asset: String,
    /// Tingkat overview (0 = 10 m penuh)
    pub overview_level: usize,
    /// AOI khusus NDWI+Otsu (GeoJSON). Kosong = pakai AOI utama ([aoi]).
    #[serde(default)]
    pub aoi_geojson: Option<PathBuf>,
}
impl Default for WaterConfig {
    fn default() -> Self {
        Self { green_asset: "green".into(), nir_asset: "nir".into(), overview_level: 0, aoi_geojson: None }
    }
}

/// Pemilihan citra per tahun, ekstraksi garis pantai, transek, laju (ala DSAS), hindcast & prediksi.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AnalysisConfig {
    /// Batas awan AOI yang diutamakan saat memilih citra per tahun (%); bila tidak ada, pakai batas langkah 3
    pub prefer_cloud_pct: f64,
    /// Bulan yang diutamakan (musim sama tiap tahun; bawaan Jun–Nov = kemarau/musim timur Jawa). Kosong = semua bulan
    pub prefer_months: Vec<u32>,
    /// Toleransi (m) selisih pasut terhadap rata-rata tahunan: di dalam toleransi, citra berawan lebih sedikit diutamakan
    pub tide_tolerance_m: f64,
    /// Arah laut dari darat: "north" | "south" | "east" | "west" | "auto" (komponen air terbesar)
    pub sea_side: String,
    /// Radius bukaan morfologi (piksel) untuk memutus kanal/tambak sempit dari laut
    pub open_radius_px: usize,
    /// Jalur "awan" SCL yang lebih sempit dari 2×nilai ini (piksel) dianggap bukan awan
    /// (Sen2Cor sering menandai buih ombak/pasir terang di garis pantai sebagai awan)
    pub cloud_strip_px: usize,
    /// Radius penutupan morfologi laut (piksel): menghapus tonjolan darat sempit (dermaga, jeti ≤ 2r piksel)
    pub close_radius_px: usize,
    /// Buang garis tertutup (pulau lepas pantai, tambak/kolam yang terkurung) dari garis pantai daratan utama
    pub drop_closed_loops: bool,
    /// Tahun garis pantai acuan baseline; kosong = otomatis (segmen paling sedikit, panjang ≥ 90 % median)
    pub baseline_reference_year: Option<i32>,
    /// Pulau/daratan kecil di laut (< piksel ini) dianggap laut (kapal, bagan, derau)
    pub min_island_px: usize,
    /// Segmen garis pantai lebih pendek dari ini (m) dibuang
    pub min_line_m: f64,
    /// Ketidakpastian posisi garis pantai (m): komponen piksel dan ko-registrasi
    pub pixel_uncertainty_m: f64,
    pub coreg_uncertainty_m: f64,
    /// Kemiringan pantai (tan β) untuk mengubah selisih pasut menjadi ketidakpastian horizontal; 0 = tidak dipakai
    pub beach_slope: f64,
    /// Jarak baseline ke arah darat dari garis pantai acuan (m)
    pub baseline_offset_m: f64,
    /// Jendela penghalusan baseline (m)
    pub baseline_smooth_m: f64,
    /// Jendela penghalusan arah transek (m); lebih besar = transek lebih sejajar, lebih jarang bersilangan
    pub transect_smooth_m: f64,
    /// Jarak antartransek (m) dan panjang transek (m)
    pub transect_spacing_m: f64,
    pub transect_length_m: f64,
    /// Perpotongan yang dipakai: "seaward" | "landward"
    pub intersection: String,
    /// Jumlah minimum garis pantai per transek untuk LRR/WLR
    pub min_shorelines: usize,
    /// Tingkat kepercayaan (%) untuk LCI/WCI
    pub confidence_pct: f64,
    /// Tahun latih & uji untuk hindcast
    pub train_years: [i32; 2],
    pub test_years: [i32; 2],
    /// Tahun prediksi
    pub forecast_years: Vec<i32>,
    /// Derau proses Kalman (m²/tahun³) untuk model posisi–laju
    pub kalman_q: f64,
}
impl Default for AnalysisConfig {
    fn default() -> Self {
        Self {
            prefer_cloud_pct: 5.0,
            prefer_months: vec![6, 7, 8, 9, 10, 11],
            tide_tolerance_m: 0.05,
            sea_side: "auto".into(),
            open_radius_px: 1,
            cloud_strip_px: 3,
            close_radius_px: 2,
            drop_closed_loops: true,
            baseline_reference_year: None,
            min_island_px: 50,
            min_line_m: 300.0,
            pixel_uncertainty_m: 10.0,
            coreg_uncertainty_m: 5.0,
            beach_slope: 0.0,
            baseline_offset_m: 300.0,
            baseline_smooth_m: 1000.0,
            transect_smooth_m: 2500.0,
            transect_spacing_m: 50.0,
            transect_length_m: 1500.0,
            intersection: "seaward".into(),
            min_shorelines: 3,
            confidence_pct: 95.0,
            train_years: [2017, 2023],
            test_years: [2024, 2026],
            forecast_years: vec![2036, 2046],
            kalman_q: 0.5,
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> anyhow::Result<(Config, PathBuf)> {
        let txt = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("gagal membaca {}: {e}", path.display()))?;
        let mut cfg: Config = toml::from_str(&txt)?;
        let base = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let fix = |p: &mut PathBuf| {
            if p.is_relative() {
                *p = base.join(&*p);
            }
        };
        fix(&mut cfg.project.output_dir);
        if let Some(g) = cfg.aoi.geojson.as_mut() {
            fix(g);
        }
        if let Some(g) = cfg.water.aoi_geojson.as_mut() {
            fix(g);
        }
        let mut provs: Vec<&mut TideProviderConfig> = vec![&mut cfg.tide.provider];
        if let Some(c) = cfg.tide.comparison.as_mut() {
            provs.push(c);
        }
        for pr in provs {
            match pr {
                TideProviderConfig::File(f) => f.paths.iter_mut().for_each(fix),
                TideProviderConfig::Harmonic(h) => fix(&mut h.constants_file),
                _ => {}
            }
        }
        anyhow::ensure!(cfg.project.start_year <= cfg.project.end_year, "start_year > end_year");
        Ok((cfg, base))
    }
}
