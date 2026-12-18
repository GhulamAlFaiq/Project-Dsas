//! Langkah 6: ekstraksi garis pantai (vektor) dari NDWI + masker Otsu.
//!
//! 1. Laut = komponen air terhubung terbesar (atau yang menyentuh sisi laut yang
//!    dipilih) setelah bukaan morfologi kecil, agar tambak/kolam/sungai sempit
//!    tidak ikut laut. Pulau kecil di laut (kapal, bagan, derau) diisi.
//! 2. Garis = kontur NDWI pada ambang Otsu (marching squares, subpiksel) di atas
//!    medan yang sudah dibersihkan; kontur putus di awan/nodata.
//! 3. Simpan per tahun: GeoJSON (WGS84) + satu shapefile gabungan siap DSAS
//!    (UTM, kolom DATE_ "MM/DD/YYYY" dan UNCY ketidakpastian).

use std::collections::HashMap;
use std::collections::VecDeque;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use chrono::{DateTime, Datelike, Utc};
use serde::{Deserialize, Serialize};
use tiff::decoder::{Decoder, DecodingResult, Limits};

use crate::cloud::epsg_utm;
use crate::config::AnalysisConfig;
use crate::geo;
use crate::pipeline::{Acquisition, Project};
use crate::shp::{Field, Geom, Layer};
use crate::table::Table;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shoreline {
    pub year: i32,
    pub image_id: String,
    pub datetime_utc: DateTime<Utc>,
    pub decimal_year: f64,
    pub epsg: u32,
    pub uncertainty_m: f64,
    pub tide_m: Option<f64>,
    pub diff_msl_m: Option<f64>,
    pub otsu_threshold: f64,
    /// polilinea dalam koordinat UTM (m)
    pub lines: Vec<Vec<[f64; 2]>>,
}

impl Shoreline {
    pub fn length_m(&self) -> f64 {
        self.lines.iter().map(|l| polyline_len(l)).sum()
    }
    pub fn dsas_date(&self) -> String {
        self.datetime_utc.format("%m/%d/%Y").to_string()
    }
}

pub fn decimal_year(t: DateTime<Utc>) -> f64 {
    let y = t.year();
    let s = chrono::NaiveDate::from_ymd_opt(y, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap().and_utc();
    let e = chrono::NaiveDate::from_ymd_opt(y + 1, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap().and_utc();
    y as f64 + (t - s).num_seconds() as f64 / (e - s).num_seconds() as f64
}

pub fn polyline_len(l: &[[f64; 2]]) -> f64 {
    l.windows(2).map(|w| ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt()).sum()
}

// ---------------- raster ----------------

pub struct Grid {
    pub w: usize,
    pub h: usize,
    pub x0: f64,
    pub y0: f64,
    pub px: f64,
}
impl Grid {
    pub fn xy(&self, c: f64, r: f64) -> [f64; 2] {
        [self.x0 + (c + 0.5) * self.px, self.y0 - (r + 0.5) * self.px]
    }
}

fn read_tif(path: &Path) -> anyhow::Result<DecodingResult> {
    let mut d = Decoder::new(BufReader::new(File::open(path)?))?.with_limits(Limits::unlimited());
    Ok(d.read_image()?)
}

/// Label komponen 4-terhubung dari `sel`; kembalikan (label per piksel, ukuran per label). Label 0 = bukan.
pub fn label(sel: &[bool], w: usize, h: usize) -> (Vec<u32>, Vec<usize>) {
    let mut lab = vec![0u32; sel.len()];
    let mut sizes = vec![0usize];
    let mut q = VecDeque::new();
    for s in 0..sel.len() {
        if !sel[s] || lab[s] != 0 {
            continue;
        }
        let id = sizes.len() as u32;
        let mut n = 0;
        lab[s] = id;
        q.push_back(s);
        while let Some(i) = q.pop_front() {
            n += 1;
            let (r, c) = (i / w, i % w);
            let mut nb = [usize::MAX; 4];
            if r > 0 {
                nb[0] = i - w;
            }
            if r + 1 < h {
                nb[1] = i + w;
            }
            if c > 0 {
                nb[2] = i - 1;
            }
            if c + 1 < w {
                nb[3] = i + 1;
            }
            for j in nb {
                if j != usize::MAX && sel[j] && lab[j] == 0 {
                    lab[j] = id;
                    q.push_back(j);
                }
            }
        }
        sizes.push(n);
    }
    (lab, sizes)
}

/// Erosi (min) biner dengan jendela persegi radius r, dipisah baris/kolom.
fn erode(a: &[bool], w: usize, h: usize, r: usize) -> Vec<bool> {
    if r == 0 {
        return a.to_vec();
    }
    let mut t = vec![false; a.len()];
    for y in 0..h {
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(r), (x + r).min(w - 1));
            t[y * w + x] = (x0..=x1).all(|xx| a[y * w + xx]);
        }
    }
    let mut o = vec![false; a.len()];
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(r), (y + r).min(h - 1));
        for x in 0..w {
            o[y * w + x] = (y0..=y1).all(|yy| t[yy * w + x]);
        }
    }
    o
}

fn dilate(a: &[bool], w: usize, h: usize, r: usize) -> Vec<bool> {
    let inv: Vec<bool> = a.iter().map(|v| !v).collect();
    erode(&inv, w, h, r).into_iter().map(|v| !v).collect()
}

/// Pilih piksel laut. `water` = air menurut Otsu, `valid` = bukan nodata.
pub fn sea_mask(water: &[bool], valid: &[bool], w: usize, h: usize, cfg: &AnalysisConfig) -> Vec<bool> {
    let r = cfg.open_radius_px;
    let core = erode(water, w, h, r);
    let (lab, sizes) = label(&core, w, h);
    let pick = choose_component(&lab, &sizes, w, h, &cfg.sea_side);
    let mut sea: Vec<bool> = lab.iter().map(|&l| l != 0 && l == pick).collect();
    // dilasi kembali, dibatasi pada piksel air
    let d = dilate(&sea, w, h, r);
    for i in 0..sea.len() {
        sea[i] = d[i] && water[i];
    }
    // ulangi pemilihan: dilasi bisa menyambung kembali kanal sempit -> ambil komponen yang memuat inti
    let (lab2, _) = label(&sea, w, h);
    let keep = lab2.iter().zip(&lab).find(|(_, l)| **l == pick && pick != 0).map(|(l2, _)| *l2).unwrap_or(0);
    for i in 0..sea.len() {
        sea[i] = keep != 0 && lab2[i] == keep;
    }
    // penutupan: tonjolan darat sempit (dermaga, jeti) dijadikan laut, hanya di piksel yang valid
    if cfg.close_radius_px > 0 {
        let c = erode(&dilate(&sea, w, h, cfg.close_radius_px), w, h, cfg.close_radius_px);
        for i in 0..sea.len() {
            if c[i] && valid[i] {
                sea[i] = true;
            }
        }
    }
    // isi pulau kecil / lubang kecil (termasuk awan kecil) yang dikelilingi laut
    let notsea: Vec<bool> = sea.iter().map(|v| !v).collect();
    let (lab3, sizes3) = label(&notsea, w, h);
    let mut touches = vec![false; sizes3.len()];
    for x in 0..w {
        touches[lab3[x] as usize] = true;
        touches[lab3[(h - 1) * w + x] as usize] = true;
    }
    for y in 0..h {
        touches[lab3[y * w] as usize] = true;
        touches[lab3[y * w + w - 1] as usize] = true;
    }
    for i in 0..sea.len() {
        let l = lab3[i] as usize;
        if l != 0 && !touches[l] && sizes3[l] < cfg.min_island_px {
            sea[i] = true;
        }
    }
    sea
}

fn choose_component(lab: &[u32], sizes: &[usize], w: usize, h: usize, side: &str) -> u32 {
    if sizes.len() <= 1 {
        return 0;
    }
    let mut score = vec![0usize; sizes.len()];
    let band_r = (h / 20).max(1);
    let band_c = (w / 20).max(1);
    match side {
        "north" | "south" | "east" | "west" => {
            for y in 0..h {
                for x in 0..w {
                    let inb = match side {
                        "north" => y < band_r,
                        "south" => y >= h - band_r,
                        "west" => x < band_c,
                        _ => x >= w - band_c,
                    };
                    if inb {
                        score[lab[y * w + x] as usize] += 1;
                    }
                }
            }
            score[0] = 0;
            if score.iter().all(|&s| s == 0) {
                score = sizes.to_vec();
            }
        }
        _ => score = sizes.to_vec(),
    }
    score[0] = 0;
    score.iter().enumerate().max_by_key(|(_, s)| **s).map(|(i, _)| i as u32).unwrap_or(0)
}

/// Marching squares pada `f` (NaN = tak ada) di level `lvl`; hasil polilinea dalam koordinat piksel (kolom, baris).
pub fn contour(f: &[f32], w: usize, h: usize, lvl: f32) -> Vec<Vec<[f64; 2]>> {
    // kunci tepi: horizontal (r,c)-(r,c+1) => 2*(r*w+c); vertikal (r,c)-(r+1,c) => 2*(r*w+c)+1
    let interp = |a: f32, b: f32| -> f64 { ((lvl - a) / (b - a)).clamp(0.0, 1.0) as f64 };
    let mut segs: Vec<(usize, usize)> = Vec::new();
    let mut pos: HashMap<usize, [f64; 2]> = HashMap::new();
    for r in 0..h.saturating_sub(1) {
        for c in 0..w.saturating_sub(1) {
            let v = [f[r * w + c], f[r * w + c + 1], f[(r + 1) * w + c + 1], f[(r + 1) * w + c]]; // tl tr br bl
            if v.iter().any(|x| !x.is_finite()) {
                continue;
            }
            let idx = (v[0] > lvl) as u8 | ((v[1] > lvl) as u8) << 1 | ((v[2] > lvl) as u8) << 2 | ((v[3] > lvl) as u8) << 3;
            if idx == 0 || idx == 15 {
                continue;
            }
            let top = 2 * (r * w + c);
            let bottom = 2 * ((r + 1) * w + c);
            let left = 2 * (r * w + c) + 1;
            let right = 2 * (r * w + c + 1) + 1;
            let mut put = |k: usize, p: [f64; 2]| {
                pos.entry(k).or_insert(p);
            };
            put(top, [c as f64 + interp(v[0], v[1]), r as f64]);
            put(bottom, [c as f64 + interp(v[3], v[2]), r as f64 + 1.0]);
            put(left, [c as f64, r as f64 + interp(v[0], v[3])]);
            put(right, [c as f64 + 1.0, r as f64 + interp(v[1], v[2])]);
            let center = (v[0] + v[1] + v[2] + v[3]) / 4.0 > lvl;
            let pairs: &[(usize, usize)] = match idx {
                1 | 14 => &[(left, top)],
                2 | 13 => &[(top, right)],
                3 | 12 => &[(left, right)],
                4 | 11 => &[(right, bottom)],
                6 | 9 => &[(top, bottom)],
                7 | 8 => &[(left, bottom)],
                5 => {
                    if center {
                        &[(left, bottom), (top, right)]
                    } else {
                        &[(left, top), (right, bottom)]
                    }
                }
                10 => {
                    if center {
                        &[(left, top), (right, bottom)]
                    } else {
                        &[(left, bottom), (top, right)]
                    }
                }
                _ => &[],
            };
            segs.extend_from_slice(pairs);
        }
    }
    // rangkai segmen
    let mut adj: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, (a, b)) in segs.iter().enumerate() {
        adj.entry(*a).or_default().push(i);
        adj.entry(*b).or_default().push(i);
    }
    let mut used = vec![false; segs.len()];
    let mut lines = Vec::new();
    let walk = |start_seg: usize, from: usize, used: &mut Vec<bool>| -> Vec<usize> {
        let mut keys = vec![from];
        let mut cur_seg = start_seg;
        let mut cur_key = from;
        loop {
            used[cur_seg] = true;
            let (a, b) = segs[cur_seg];
            let next_key = if a == cur_key { b } else { a };
            keys.push(next_key);
            cur_key = next_key;
            match adj[&cur_key].iter().find(|&&s| !used[s]) {
                Some(&s) => cur_seg = s,
                None => break,
            }
        }
        keys
    };
    // mulai dari ujung (kunci berderajat 1) dulu, lalu sisa (lingkaran tertutup)
    let mut order: Vec<usize> = (0..segs.len()).collect();
    order.sort_by_key(|&i| {
        let (a, b) = segs[i];
        let deg1 = adj[&a].len() == 1 || adj[&b].len() == 1;
        !deg1
    });
    for i in order {
        if used[i] {
            continue;
        }
        let (a, b) = segs[i];
        let from = if adj[&a].len() == 1 { a } else if adj[&b].len() == 1 { b } else { a };
        let keys = walk(i, from, &mut used);
        lines.push(keys.iter().map(|k| pos[k]).collect());
    }
    lines
}

/// Douglas–Peucker
pub fn simplify(pts: &[[f64; 2]], tol: f64) -> Vec<[f64; 2]> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    keep[pts.len() - 1] = true;
    let mut stack = vec![(0usize, pts.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let (p, q) = (pts[a], pts[b]);
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let l = (dx * dx + dy * dy).sqrt();
        let mut best = (0.0, 0usize);
        for i in a + 1..b {
            let d = if l == 0.0 {
                ((pts[i][0] - p[0]).powi(2) + (pts[i][1] - p[1]).powi(2)).sqrt()
            } else {
                ((pts[i][0] - p[0]) * dy - (pts[i][1] - p[1]) * dx).abs() / l
            };
            if d > best.0 {
                best = (d, i);
            }
        }
        if best.0 > tol {
            keep[best.1] = true;
            stack.push((a, best.1));
            stack.push((best.1, b));
        }
    }
    pts.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

/// Ekstraksi garis pantai dari NDWI + masker untuk satu citra.
pub fn extract(ndwi: &[f32], mask: &[u8], g: &Grid, thr: f32, cfg: &AnalysisConfig) -> (Vec<Vec<[f64; 2]>>, usize) {
    let (w, h) = (g.w, g.h);
    // awan SCL: hanya gumpalan yang lolos bukaan morfologi yang tetap dianggap awan;
    // jalur sempit (mis. buih di garis pantai) diklasifikasi ulang dengan ambang Otsu.
    let cloud: Vec<bool> = mask.iter().zip(ndwi).map(|(&m, v)| m == 255 && v.is_finite()).collect();
    let r = cfg.cloud_strip_px;
    let kept = dilate(&erode(&cloud, w, h, r), w, h, r);
    let valid: Vec<bool> = (0..mask.len()).map(|i| (mask[i] != 255 || cloud[i]) && !kept[i]).collect();
    let water: Vec<bool> = (0..mask.len()).map(|i| valid[i] && if mask[i] == 255 { ndwi[i] > thr } else { mask[i] == 1 }).collect();
    let sea = sea_mask(&water, &valid, w, h, cfg);
    let n_sea = sea.iter().filter(|v| **v).count();
    let d = 1e-3f32;
    let f: Vec<f32> = (0..ndwi.len())
        .map(|i| {
            if sea[i] {
                if ndwi[i].is_finite() { ndwi[i].max(thr + d) } else { thr + d }
            } else if valid[i] && ndwi[i].is_finite() {
                ndwi[i].min(thr - d)
            } else {
                f32::NAN
            }
        })
        .collect();
    let lines = contour(&f, w, h, thr)
        .into_iter()
        .map(|l| l.iter().map(|p| g.xy(p[0], p[1])).collect::<Vec<_>>())
        .filter(|l| !(cfg.drop_closed_loops && l.len() > 2 && l.first() == l.last()))
        .map(|l| simplify(&l, 0.5))
        .filter(|l| polyline_len(l) >= cfg.min_line_m)
        .collect();
    (lines, n_sea)
}

#[derive(Deserialize)]
struct InfoGrid {
    x0: f64,
    y0: f64,
    pixel_m: f64,
    width: usize,
    height: usize,
}
#[derive(Deserialize)]
struct Info {
    epsg: u32,
    otsu_threshold: f64,
    datetime_utc: DateTime<Utc>,
    grid: InfoGrid,
}

pub fn shoreline_uncertainty(cfg: &AnalysisConfig, diff_msl: Option<f64>) -> f64 {
    let tide_h = if cfg.beach_slope > 0.0 { diff_msl.map(|d| d.abs() / cfg.beach_slope).unwrap_or(0.0) } else { 0.0 };
    (cfg.pixel_uncertainty_m.powi(2) + cfg.coreg_uncertainty_m.powi(2) + tide_h.powi(2)).sqrt()
}

pub fn run(p: &Project) -> anyhow::Result<Table> {
    let cfg = &p.cfg.analysis;
    let approved = p.approved();
    anyhow::ensure!(!approved.is_empty(), "belum ada citra yang disetujui");
    let acqs: Vec<Acquisition> = p.load_state("acquisitions.json")?;
    let mut log = p.load_log();
    log.param("garis.laut", format!("komponen air terhubung ({}) setelah bukaan r={} px; pulau < {} px diisi", cfg.sea_side, cfg.open_radius_px, cfg.min_island_px));
    log.param("garis.metode", "kontur NDWI pada ambang Otsu (marching squares subpiksel), Douglas-Peucker 0,5 m");
    log.param("garis.panjang_min_m", cfg.min_line_m);
    log.param("garis.penutupan_r_px", cfg.close_radius_px);
    log.param("garis.buang_garis_tertutup", cfg.drop_closed_loops);
    log.param("garis.jalur_awan_scl_px", cfg.cloud_strip_px);
    log.param(
        "garis.ketidakpastian",
        format!("sqrt(piksel {}² + koregistrasi {}² + (|Δpasut|/tanβ)²), tanβ = {}", cfg.pixel_uncertainty_m, cfg.coreg_uncertainty_m, if cfg.beach_slope > 0.0 { cfg.beach_slope.to_string() } else { "tidak dipakai".into() }),
    );
    let dir = p.out.join("garis_pantai");
    std::fs::create_dir_all(&dir)?;
    let mut all = Vec::new();
    let mut t = Table::new(
        "06_garis_pantai",
        "Garis pantai hasil ekstraksi per citra",
        &[
            ("tahun", 0),
            ("id_citra", 0),
            ("tanggal_dsas", 0),
            ("tahun_desimal", 4),
            ("ambang_otsu", 4),
            ("piksel_laut", 0),
            ("jumlah_segmen", 0),
            ("panjang_total_km", 3),
            ("pasut_m", 3),
            ("selisih_rata_tahunan_m", 3),
            ("ketidakpastian_m", 2),
        ],
    );
    for id in &approved {
        let idir = p.out.join("citra").join(id);
        let info: Info = serde_json::from_str(&std::fs::read_to_string(idir.join("info.json")).map_err(|_| anyhow::anyhow!("{id}: info.json belum ada, jalankan `water` dulu"))?)?;
        let DecodingResult::F32(ndwi) = read_tif(&idir.join(format!("{id}_ndwi.tif")))? else { anyhow::bail!("{id}: NDWI bukan float32") };
        let DecodingResult::U8(mask) = read_tif(&idir.join(format!("{id}_air_otsu.tif")))? else { anyhow::bail!("{id}: masker bukan uint8") };
        let g = Grid { w: info.grid.width, h: info.grid.height, x0: info.grid.x0, y0: info.grid.y0, px: info.grid.pixel_m };
        anyhow::ensure!(ndwi.len() == g.w * g.h && mask.len() == g.w * g.h, "{id}: ukuran raster tidak cocok");
        let (lines, n_sea) = extract(&ndwi, &mask, &g, info.otsu_threshold as f32, cfg);
        let a = acqs.iter().find(|a| &a.id == id);
        let diff = a.and_then(|a| a.diff_annual_m);
        let s = Shoreline {
            year: info.datetime_utc.year(),
            image_id: id.clone(),
            datetime_utc: info.datetime_utc,
            decimal_year: decimal_year(info.datetime_utc),
            epsg: info.epsg,
            uncertainty_m: shoreline_uncertainty(cfg, diff),
            tide_m: a.and_then(|a| a.tide_m),
            diff_msl_m: diff,
            otsu_threshold: info.otsu_threshold,
            lines,
        };
        log.info(&format!("garis pantai {} ({id}): {} segmen, {:.1} km", s.year, s.lines.len(), s.length_m() / 1000.0));
        write_geojson(&dir.join(format!("garis_pantai_{}.geojson", s.year)), &[&s])?;
        t.push(vec![
            (s.year as i64).into(),
            id.clone().into(),
            s.dsas_date().into(),
            s.decimal_year.into(),
            s.otsu_threshold.into(),
            n_sea.into(),
            s.lines.len().into(),
            (s.length_m() / 1000.0).into(),
            s.tide_m.into(),
            s.diff_msl_m.into(),
            s.uncertainty_m.into(),
        ]);
        all.push(s);
    }
    all.sort_by(|a, b| a.datetime_utc.cmp(&b.datetime_utc));
    let epsg = all.first().map(|s| s.epsg).unwrap_or(32749);
    anyhow::ensure!(all.iter().all(|s| s.epsg == epsg), "citra berbeda zona UTM; belum didukung");
    shoreline_layer(&all).write(&dir.join("garis_pantai_semua"), epsg)?;
    write_geojson(&dir.join("garis_pantai_semua.geojson"), &all.iter().collect::<Vec<_>>())?;
    p.save_state("shorelines.json", &all)?;
    t.notes.push(format!("Shapefile gabungan siap DSAS: {}/garis_pantai_semua.shp (EPSG:{epsg}); kolom DATE_ (MM/DD/YYYY) dan UNCY (m).", dir.display()));
    t.notes.push("GeoJSON per tahun dalam WGS84 (EPSG:4326) untuk QGIS/peta cepat.".into());
    t.notes.push("Ketidakpastian: gabungan akar-kuadrat komponen piksel, koregistrasi, dan (opsional) pasut/kemiringan; lihat log parameter garis.ketidakpastian.".into());
    p.save_table(&t)?;
    p.save_log(&log)?;
    Ok(t)
}

pub fn shoreline_layer(all: &[Shoreline]) -> Layer {
    let mut l = Layer::new(vec![
        Field::Num("TAHUN".into(), 4, 0),
        Field::Text("DATE_".into(), 10),
        Field::Num("UNCY".into(), 8, 2),
        Field::Text("ID_CITRA".into(), 40),
        Field::Num("PASUT_M".into(), 8, 3),
        Field::Num("SLSH_MSL".into(), 8, 3),
        Field::Num("PANJANG_M".into(), 12, 1),
    ]);
    for s in all {
        for line in &s.lines {
            l.push(
                Geom::Line(vec![line.clone()]),
                vec![
                    (s.year as i64).into(),
                    s.dsas_date().into(),
                    s.uncertainty_m.into(),
                    s.image_id.clone().into(),
                    s.tide_m.into(),
                    s.diff_msl_m.into(),
                    polyline_len(line).into(),
                ],
            );
        }
    }
    l
}

pub fn write_geojson(path: &Path, all: &[&Shoreline]) -> anyhow::Result<()> {
    let mut feats = Vec::new();
    for s in all {
        let (zone, south) = epsg_utm(s.epsg)?;
        let coords: Vec<Vec<[f64; 2]>> = s
            .lines
            .iter()
            .map(|l| l.iter().map(|p| {
                let (lon, lat) = geo::from_utm(p[0], p[1], zone, south);
                [(lon * 1e7).round() / 1e7, (lat * 1e7).round() / 1e7]
            }).collect())
            .collect();
        feats.push(serde_json::json!({
            "type": "Feature",
            "properties": {"tahun": s.year, "DATE_": s.dsas_date(), "UNCY": s.uncertainty_m, "id_citra": s.image_id, "pasut_m": s.tide_m, "selisih_msl_m": s.diff_msl_m},
            "geometry": {"type": "MultiLineString", "coordinates": coords}
        }));
    }
    std::fs::write(path, serde_json::to_string(&serde_json::json!({"type": "FeatureCollection", "features": feats}))?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contour_straight_coast() {
        // laut di utara (baris kecil), garis pantai di baris 10.5 + sedikit kemiringan
        let (w, h) = (60, 30);
        let mut ndwi = vec![0f32; w * h];
        let mut mask = vec![0u8; w * h];
        for r in 0..h {
            for c in 0..w {
                let edge = 10.5 + c as f32 * 0.05;
                let v = ((edge - r as f32) * 0.2).clamp(-0.6, 0.6);
                ndwi[r * w + c] = v;
                mask[r * w + c] = if v > 0.0 { 1 } else { 0 };
            }
        }
        // tambak (air) terpisah di darat
        for r in 20..24 {
            for c in 10..15 {
                ndwi[r * w + c] = 0.5;
                mask[r * w + c] = 1;
            }
        }
        let g = Grid { w, h, x0: 0.0, y0: 0.0, px: 10.0 };
        let cfg = AnalysisConfig { min_line_m: 100.0, ..Default::default() };
        let (lines, _) = extract(&ndwi, &mask, &g, 0.0, &cfg);
        assert_eq!(lines.len(), 1, "{lines:?}");
        // titik-titik di garis harus di y ≈ -(edge+0.5)*10
        for p in &lines[0] {
            let c = p[0] / 10.0 - 0.5;
            let expect = -((10.5 + c * 0.05) + 0.5) * 10.0;
            assert!((p[1] - expect).abs() < 0.6, "{p:?} vs {expect}");
        }
    }

    #[test]
    fn decimal_year_mid() {
        let t = chrono::NaiveDate::from_ymd_opt(2021, 7, 2).unwrap().and_hms_opt(12, 0, 0).unwrap().and_utc();
        assert!((decimal_year(t) - 2021.5).abs() < 0.001);
    }
}
