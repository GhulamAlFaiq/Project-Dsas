//! Langkah 7–9: baseline, transek, laju perubahan garis pantai (definisi DSAS:
//! SCE, NSM, EPR, LRR, WLR), hindcast (latih/uji) dan prediksi Kalman.
//!
//! Angka resmi skripsi tetap dari DSAS (ArcGIS); modul ini dipakai sebagai
//! pembanding/validasi, dan semua lapisan diekspor dalam bentuk siap DSAS.
//! Jarak diukur dari baseline (di darat) ke arah laut: jarak lebih besar =
//! garis pantai lebih ke laut; laju positif = akresi, negatif = abrasi.

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;

use serde::{Deserialize, Serialize};
use tiff::decoder::{Decoder, DecodingResult, Limits};

use crate::cloud::epsg_utm;
use crate::config::AnalysisConfig;
use crate::geo;
use crate::pipeline::Project;
use crate::shoreline::{Shoreline, polyline_len};
use crate::shp::{Field, Geom, Layer, Val};
use crate::table::{Cell, Table};

// ---------------- statistik ----------------

fn ln_gamma(x: f64) -> f64 {
    // Lanczos (g=7, n=9)
    const C: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    if x < 0.5 {
        return (std::f64::consts::PI / (std::f64::consts::PI * x).sin()).ln() - ln_gamma(1.0 - x);
    }
    let x = x - 1.0;
    let mut a = C[0];
    let t = x + 7.5;
    for (i, c) in C.iter().enumerate().skip(1) {
        a += c / (x + i as f64);
    }
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + a.ln()
}

/// Fungsi beta tak lengkap teregularisasi I_x(a,b) (pecahan berlanjut).
fn betai(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let bt = (ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln()).exp();
    let cf = |a: f64, b: f64, x: f64| -> f64 {
        let (qab, qap, qam) = (a + b, a + 1.0, a - 1.0);
        let (mut c, mut d) = (1.0, 1.0 - qab * x / qap);
        if d.abs() < 1e-300 {
            d = 1e-300;
        }
        d = 1.0 / d;
        let mut h = d;
        for m in 1..300 {
            let m = m as f64;
            let m2 = 2.0 * m;
            let aa = m * (b - m) * x / ((qam + m2) * (a + m2));
            d = 1.0 + aa * d;
            d = if d.abs() < 1e-300 { 1e-300 } else { d };
            c = 1.0 + aa / c;
            c = if c.abs() < 1e-300 { 1e-300 } else { c };
            d = 1.0 / d;
            h *= d * c;
            let aa = -(a + m) * (qab + m) * x / ((a + m2) * (qap + m2));
            d = 1.0 + aa * d;
            d = if d.abs() < 1e-300 { 1e-300 } else { d };
            c = 1.0 + aa / c;
            c = if c.abs() < 1e-300 { 1e-300 } else { c };
            d = 1.0 / d;
            let del = d * c;
            h *= del;
            if (del - 1.0).abs() < 1e-12 {
                break;
            }
        }
        h
    };
    if x < (a + 1.0) / (a + b + 2.0) { bt * cf(a, b, x) / a } else { 1.0 - bt * cf(b, a, 1.0 - x) / b }
}

/// Nilai kritis t dua sisi: P(|T| > t) = 1 - conf.
pub fn t_crit(df: f64, conf: f64) -> f64 {
    let alpha = 1.0 - conf;
    // P(|T|>t) = I_{df/(df+t²)}(df/2, 1/2)
    let tail = |t: f64| betai(df / 2.0, 0.5, df / (df + t * t));
    let (mut lo, mut hi) = (0.0, 1000.0);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if tail(mid) > alpha { lo = mid } else { hi = mid }
    }
    0.5 * (lo + hi)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Regression {
    pub slope: f64,
    pub intercept: f64,
    pub r2: f64,
    /// galat baku estimasi (m)
    pub se_est: f64,
    /// galat baku kemiringan (m/tahun)
    pub se_slope: f64,
    /// selang kepercayaan kemiringan (±, m/tahun)
    pub ci: f64,
}

/// Regresi linear (berbobot bila `w` diberikan) posisi terhadap waktu.
pub fn regress(t: &[f64], y: &[f64], w: Option<&[f64]>, conf: f64) -> Option<Regression> {
    let n = t.len();
    if n < 2 {
        return None;
    }
    let ones = vec![1.0; n];
    let w = w.unwrap_or(&ones);
    let sw: f64 = w.iter().sum();
    let tm = t.iter().zip(w).map(|(a, b)| a * b).sum::<f64>() / sw;
    let ym = y.iter().zip(w).map(|(a, b)| a * b).sum::<f64>() / sw;
    let sxx: f64 = (0..n).map(|i| w[i] * (t[i] - tm).powi(2)).sum();
    if sxx <= 0.0 {
        return None;
    }
    let sxy: f64 = (0..n).map(|i| w[i] * (t[i] - tm) * (y[i] - ym)).sum();
    let slope = sxy / sxx;
    let intercept = ym - slope * tm;
    let sse: f64 = (0..n).map(|i| w[i] * (y[i] - intercept - slope * t[i]).powi(2)).sum();
    let sst: f64 = (0..n).map(|i| w[i] * (y[i] - ym).powi(2)).sum();
    let r2 = if sst > 0.0 { 1.0 - sse / sst } else { 1.0 };
    let (se_est, se_slope, ci) = if n > 2 {
        let s = (sse / (n as f64 - 2.0)).sqrt();
        let ss = s / sxx.sqrt();
        (s, ss, t_crit(n as f64 - 2.0, conf) * ss)
    } else {
        (f64::NAN, f64::NAN, f64::NAN)
    };
    Some(Regression { slope, intercept, r2, se_est, se_slope, ci })
}

/// Filter Kalman posisi–laju (model kecepatan konstan dengan percepatan acak).
#[derive(Debug, Clone, Copy)]
pub struct Kalman {
    pub t: f64,
    pub x: [f64; 2],
    pub p: [[f64; 2]; 2],
    pub q: f64,
}
impl Kalman {
    pub fn new(t: f64, pos: f64, pos_var: f64, rate: f64, rate_var: f64, q: f64) -> Self {
        Kalman { t, x: [pos, rate], p: [[pos_var, 0.0], [0.0, rate_var]], q }
    }
    pub fn predict(&mut self, t: f64) {
        let dt = t - self.t;
        if dt == 0.0 {
            return;
        }
        let [x0, x1] = self.x;
        self.x = [x0 + dt * x1, x1];
        let p = self.p;
        // F P F'
        let a = p[0][0] + dt * (p[1][0] + p[0][1]) + dt * dt * p[1][1];
        let b = p[0][1] + dt * p[1][1];
        let c = p[1][1];
        let q = self.q;
        let adt = dt.abs();
        self.p = [[a + q * adt.powi(3) / 3.0, b + q * dt * adt / 2.0], [b + q * dt * adt / 2.0, c + q * adt]];
        self.t = t;
    }
    pub fn update(&mut self, z: f64, r: f64) {
        let s = self.p[0][0] + r;
        let k = [self.p[0][0] / s, self.p[1][0] / s];
        let y = z - self.x[0];
        self.x = [self.x[0] + k[0] * y, self.x[1] + k[1] * y];
        let p = self.p;
        self.p = [[(1.0 - k[0]) * p[0][0], (1.0 - k[0]) * p[0][1]], [p[1][0] - k[1] * p[0][0], p[1][1] - k[1] * p[0][1]]];
    }
}

/// Jalankan Kalman pada pengamatan (t, y, u) yang terurut; laju awal dari LRR pengamatan yang sama.
pub fn kalman_fit(obs: &[(f64, f64, f64)], q: f64, conf: f64) -> Option<Kalman> {
    if obs.len() < 2 {
        return None;
    }
    let t: Vec<f64> = obs.iter().map(|o| o.0).collect();
    let y: Vec<f64> = obs.iter().map(|o| o.1).collect();
    let reg = regress(&t, &y, None, conf)?;
    let rate_var = if reg.se_slope.is_finite() { reg.se_slope.powi(2).max(0.01) } else { 1.0 };
    let mut k = Kalman::new(obs[0].0, obs[0].1, obs[0].2.powi(2), reg.slope, rate_var, q);
    for o in &obs[1..] {
        k.predict(o.0);
        k.update(o.1, o.2.powi(2));
    }
    Some(k)
}

// ---------------- geometri ----------------

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
fn norm(a: [f64; 2]) -> f64 {
    (a[0] * a[0] + a[1] * a[1]).sqrt()
}

/// Resample polilinea pada jarak tetap.
pub fn resample(l: &[[f64; 2]], step: f64) -> Vec<[f64; 2]> {
    let mut out = vec![l[0]];
    let mut carry = 0.0;
    for w in l.windows(2) {
        let d = norm(sub(w[1], w[0]));
        if d == 0.0 {
            continue;
        }
        let mut s = step - carry;
        while s <= d {
            let f = s / d;
            out.push([w[0][0] + f * (w[1][0] - w[0][0]), w[0][1] + f * (w[1][1] - w[0][1])]);
            s += step;
        }
        carry = d - (s - step);
    }
    if norm(sub(*out.last().unwrap(), *l.last().unwrap())) > step * 0.25 {
        out.push(*l.last().unwrap());
    }
    out
}

/// Rata-rata bergerak (jendela 2k+1 titik, menyempit di ujung).
fn smooth(p: &[[f64; 2]], k: usize) -> Vec<[f64; 2]> {
    let n = p.len();
    (0..n)
        .map(|i| {
            let kk = k.min(i).min(n - 1 - i);
            let (a, b) = (i - kk, i + kk);
            let m = (b - a + 1) as f64;
            let s = p[a..=b].iter().fold([0.0, 0.0], |s, q| [s[0] + q[0], s[1] + q[1]]);
            [s[0] / m, s[1] / m]
        })
        .collect()
}

/// Normal satuan kiri (rotasi +90°) dari arah garis di tiap titik.
fn left_normals(p: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let n = p.len();
    (0..n)
        .map(|i| {
            let a = p[i.saturating_sub(1)];
            let b = p[(i + 1).min(n - 1)];
            let d = sub(b, a);
            let l = norm(d).max(1e-9);
            [-d[1] / l, d[0] / l]
        })
        .collect()
}

fn seg_intersect(p: [f64; 2], r: [f64; 2], q: [f64; 2], s: [f64; 2]) -> Option<f64> {
    // p + t r = q + u s ; kembalikan t di [0,1]
    let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
    let rxs = cross(r, s);
    if rxs.abs() < 1e-12 {
        return None;
    }
    let qp = sub(q, p);
    let t = cross(qp, s) / rxs;
    let u = cross(qp, r) / rxs;
    if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) { Some(t) } else { None }
}

struct SegIndex {
    cell: f64,
    map: HashMap<(i64, i64), Vec<([f64; 2], [f64; 2])>>,
}
impl SegIndex {
    fn new(lines: &[Vec<[f64; 2]>], cell: f64) -> Self {
        let mut map: HashMap<(i64, i64), Vec<_>> = HashMap::new();
        for l in lines {
            for w in l.windows(2) {
                let (x0, x1) = (w[0][0].min(w[1][0]), w[0][0].max(w[1][0]));
                let (y0, y1) = (w[0][1].min(w[1][1]), w[0][1].max(w[1][1]));
                for cx in (x0 / cell).floor() as i64..=(x1 / cell).floor() as i64 {
                    for cy in (y0 / cell).floor() as i64..=(y1 / cell).floor() as i64 {
                        map.entry((cx, cy)).or_default().push((w[0], w[1]));
                    }
                }
            }
        }
        SegIndex { cell, map }
    }
    /// semua parameter t∈[0,1] perpotongan segmen a→b
    fn hits(&self, a: [f64; 2], b: [f64; 2]) -> Vec<f64> {
        let mut out = Vec::new();
        let r = sub(b, a);
        let (x0, x1) = (a[0].min(b[0]), a[0].max(b[0]));
        let (y0, y1) = (a[1].min(b[1]), a[1].max(b[1]));
        let mut seen = std::collections::HashSet::new();
        for cx in (x0 / self.cell).floor() as i64..=(x1 / self.cell).floor() as i64 {
            for cy in (y0 / self.cell).floor() as i64..=(y1 / self.cell).floor() as i64 {
                if let Some(v) = self.map.get(&(cx, cy)) {
                    for (q, s) in v {
                        let key = (q[0].to_bits(), q[1].to_bits(), s[0].to_bits(), s[1].to_bits());
                        if !seen.insert(key) {
                            continue;
                        }
                        if let Some(t) = seg_intersect(a, r, *q, sub(*s, *q)) {
                            out.push(t);
                        }
                    }
                }
            }
        }
        out
    }
}

// ---------------- struktur hasil ----------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Transect {
    pub id: usize,
    pub base_id: usize,
    /// jarak sepanjang baseline dari awal segmen baseline (m)
    pub chainage_m: f64,
    pub origin: [f64; 2],
    /// arah satuan ke laut
    pub dir: [f64; 2],
    pub length_m: f64,
    /// bersilangan dengan transek lain (dikeluarkan dari ringkasan, hindcast, prediksi)
    #[serde(default)]
    pub crossing: bool,
    /// (indeks garis pantai, jarak dari baseline)
    pub hits: Vec<(usize, f64)>,
}
impl Transect {
    pub fn at(&self, d: f64) -> [f64; 2] {
        [self.origin[0] + d * self.dir[0], self.origin[1] + d * self.dir[1]]
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Rates {
    pub n: usize,
    pub sce: f64,
    pub nsm: f64,
    pub epr: f64,
    pub eci: f64,
    pub lrr: Option<Regression>,
    pub wlr: Option<Regression>,
}

pub fn rates(obs: &[(f64, f64, f64)], cfg: &AnalysisConfig) -> Rates {
    let conf = cfg.confidence_pct / 100.0;
    let n = obs.len();
    if n < 2 {
        return Rates { n, ..Default::default() };
    }
    let (first, last) = (obs[0], obs[n - 1]);
    let ys: Vec<f64> = obs.iter().map(|o| o.1).collect();
    let ts: Vec<f64> = obs.iter().map(|o| o.0).collect();
    let ws: Vec<f64> = obs.iter().map(|o| 1.0 / o.2.powi(2)).collect();
    let sce = ys.iter().cloned().fold(f64::MIN, f64::max) - ys.iter().cloned().fold(f64::MAX, f64::min);
    let nsm = last.1 - first.1;
    let dt = last.0 - first.0;
    let (lrr, wlr) = if n >= cfg.min_shorelines { (regress(&ts, &ys, None, conf), regress(&ts, &ys, Some(&ws), conf)) } else { (None, None) };
    Rates { n, sce, nsm, epr: nsm / dt, eci: (first.2.powi(2) + last.2.powi(2)).sqrt() / dt, lrr, wlr }
}

/// Bangun baseline (di darat, sejajar garis pantai acuan yang dihaluskan) dan transek.
/// `seaward(x, y, nx, ny)` = +1 bila arah (nx,ny) dari (x,y) menuju laut, -1 bila darat, 0 tak tahu.
pub fn build_transects(
    reference: &[Vec<[f64; 2]>],
    cfg: &AnalysisConfig,
    seaward: &dyn Fn([f64; 2], [f64; 2]) -> i32,
) -> (Vec<Vec<[f64; 2]>>, Vec<Transect>) {
    let step = 10.0;
    let k = ((cfg.baseline_smooth_m / step) / 2.0).round() as usize;
    let mut baselines = Vec::new();
    let mut transects = Vec::new();
    let min_len = (cfg.baseline_smooth_m).max(3.0 * cfg.transect_spacing_m);
    for line in reference.iter().filter(|l| polyline_len(l) >= min_len) {
        let rs = resample(line, step);
        let sm = smooth(&rs, k);
        let nl = left_normals(&sm);
        // tentukan sisi laut dengan voting
        let mut vote = 0i64;
        for (p, n) in rs.iter().zip(&nl).step_by(5) {
            vote += seaward(*p, *n) as i64;
        }
        let sign = if vote >= 0 { 1.0 } else { -1.0 };
        let normals: Vec<[f64; 2]> = nl.iter().map(|n| [n[0] * sign, n[1] * sign]).collect();
        let base: Vec<[f64; 2]> = sm.iter().zip(&normals).map(|(p, n)| [p[0] - n[0] * cfg.baseline_offset_m, p[1] - n[1] * cfg.baseline_offset_m]).collect();
        let bid = baselines.len();
        // transek tiap `spacing` sepanjang baseline; arah = normal laut baseline (dihaluskan lagi)
        let bn_raw = left_normals(&base);
        let kt = ((cfg.transect_smooth_m / step) / 2.0).round() as usize;
        let bn: Vec<[f64; 2]> = smooth(&bn_raw.iter().map(|n| [n[0] * sign, n[1] * sign]).collect::<Vec<_>>(), kt)
            .into_iter()
            .map(|n| {
                let l = norm(n).max(1e-9);
                [n[0] / l, n[1] / l]
            })
            .collect();
        let mut chain = vec![0.0];
        for w in base.windows(2) {
            chain.push(chain.last().unwrap() + norm(sub(w[1], w[0])));
        }
        let total = *chain.last().unwrap();
        let mut s = cfg.transect_spacing_m / 2.0;
        let mut j = 0;
        while s < total {
            while j + 1 < chain.len() - 1 && chain[j + 1] < s {
                j += 1;
            }
            let seg = (chain[j + 1] - chain[j]).max(1e-9);
            let f = ((s - chain[j]) / seg).clamp(0.0, 1.0);
            let o = [base[j][0] + f * (base[j + 1][0] - base[j][0]), base[j][1] + f * (base[j + 1][1] - base[j][1])];
            let d = [bn[j][0] + f * (bn[j + 1][0] - bn[j][0]), bn[j][1] + f * (bn[j + 1][1] - bn[j][1])];
            let l = norm(d).max(1e-9);
            transects.push(Transect { id: transects.len() + 1, base_id: bid + 1, chainage_m: s, origin: o, dir: [d[0] / l, d[1] / l], length_m: cfg.transect_length_m, crossing: false, hits: Vec::new() });
            s += cfg.transect_spacing_m;
        }
        baselines.push(base);
    }
    (baselines, transects)
}

/// Tandai transek yang bersilangan dengan transek lain di baseline yang sama.
pub fn flag_crossings(tr: &mut [Transect]) {
    let n = tr.len();
    let mut flag = vec![false; n];
    for i in 0..n {
        let (a, b) = (tr[i].origin, tr[i].at(tr[i].length_m));
        for j in i + 1..n.min(i + 80) {
            if tr[j].base_id != tr[i].base_id {
                break;
            }
            let (c, d) = (tr[j].origin, tr[j].at(tr[j].length_m));
            if seg_intersect(a, sub(b, a), c, sub(d, c)).is_some() {
                flag[i] = true;
                flag[j] = true;
            }
        }
    }
    for (t, f) in tr.iter_mut().zip(flag) {
        t.crossing = f;
    }
}

pub fn intersect_all(transects: &mut [Transect], shorelines: &[Shoreline], seaward_most: bool) {
    for (si, s) in shorelines.iter().enumerate() {
        let idx = SegIndex::new(&s.lines, 250.0);
        for t in transects.iter_mut() {
            let b = t.at(t.length_m);
            let hits = idx.hits(t.origin, b);
            let pick = if seaward_most { hits.iter().cloned().fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.max(x)))) } else { hits.iter().cloned().fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.min(x)))) };
            if let Some(tt) = pick {
                t.hits.push((si, tt * t.length_m));
            }
        }
    }
}

fn read_mask(p: &Project, id: &str) -> anyhow::Result<(Vec<u8>, f64, f64, f64, usize, usize)> {
    let dir = p.out.join("citra").join(id);
    let info: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("info.json"))?)?;
    let g = &info["grid"];
    let mut d = Decoder::new(BufReader::new(File::open(dir.join(format!("{id}_air_otsu.tif")))?))?.with_limits(Limits::unlimited());
    let DecodingResult::U8(m) = d.read_image()? else { anyhow::bail!("masker bukan uint8") };
    Ok((m, g["x0"].as_f64().unwrap_or(0.0), g["y0"].as_f64().unwrap_or(0.0), g["pixel_m"].as_f64().unwrap_or(10.0), g["width"].as_u64().unwrap_or(0) as usize, g["height"].as_u64().unwrap_or(0) as usize))
}

fn lonlat(epsg: u32, p: [f64; 2]) -> (f64, f64) {
    let (z, s) = epsg_utm(epsg).unwrap_or((49, true));
    geo::from_utm(p[0], p[1], z, s)
}

fn class_of(r: f64) -> &'static str {
    if r < -2.0 {
        "abrasi tinggi (< -2)"
    } else if r < -1.0 {
        "abrasi sedang (-2..-1)"
    } else if r < 0.0 {
        "abrasi rendah (-1..0)"
    } else if r < 1.0 {
        "akresi rendah (0..1)"
    } else if r < 2.0 {
        "akresi sedang (1..2)"
    } else {
        "akresi tinggi (>= 2)"
    }
}
const CLASSES: [&str; 6] = ["abrasi tinggi (< -2)", "abrasi sedang (-2..-1)", "abrasi rendah (-1..0)", "akresi rendah (0..1)", "akresi sedang (1..2)", "akresi tinggi (>= 2)"];

fn signif(r: &Regression) -> &'static str {
    if !r.ci.is_finite() {
        "-"
    } else if r.slope - r.ci > 0.0 {
        "akresi signifikan"
    } else if r.slope + r.ci < 0.0 {
        "abrasi signifikan"
    } else {
        "tidak signifikan"
    }
}

fn stats(v: &[f64]) -> (f64, f64, f64, f64) {
    if v.is_empty() {
        return (f64::NAN, f64::NAN, f64::NAN, f64::NAN);
    }
    let n = v.len() as f64;
    let m = v.iter().sum::<f64>() / n;
    let sd = (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / n).sqrt();
    (m, v.iter().cloned().fold(f64::MAX, f64::min), v.iter().cloned().fold(f64::MIN, f64::max), sd)
}

/// Jalankan langkah 7–9 dan tulis tabel + shapefile.
pub fn run(p: &Project) -> anyhow::Result<Vec<Table>> {
    let cfg = &p.cfg.analysis;
    let conf = cfg.confidence_pct / 100.0;
    let shorelines: Vec<Shoreline> = p.load_state("shorelines.json")?;
    anyhow::ensure!(shorelines.len() >= 2, "minimal 2 garis pantai");
    let epsg = shorelines[0].epsg;
    let mut log = p.load_log();

    // acuan baseline: garis pantai terpanjang (paling sedikit terputus)
    let ref_i = reference_index(&shorelines, cfg.baseline_reference_year);
    let rs = &shorelines[ref_i];
    let mask = read_mask(p, &rs.image_id).ok();
    let probe = |pt: [f64; 2], n: [f64; 2]| -> i32 {
        let Some((m, x0, y0, px, w, h)) = &mask else { return dir_hint(&cfg.sea_side, n) };
        let val = |q: [f64; 2]| -> Option<u8> {
            let c = ((q[0] - x0) / px).floor();
            let r = ((y0 - q[1]) / px).floor();
            if c < 0.0 || r < 0.0 || c as usize >= *w || r as usize >= *h { None } else { Some(m[r as usize * w + c as usize]) }
        };
        let off = 60.0;
        let a = val([pt[0] + n[0] * off, pt[1] + n[1] * off]);
        let b = val([pt[0] - n[0] * off, pt[1] - n[1] * off]);
        match (a, b) {
            (Some(1), Some(0)) => 1,
            (Some(0), Some(1)) => -1,
            _ => 0,
        }
    };
    let (baselines, mut transects) = build_transects(&rs.lines, cfg, &probe);
    flag_crossings(&mut transects);
    let n_cross = transects.iter().filter(|t| t.crossing).count();
    anyhow::ensure!(!transects.is_empty(), "tidak ada transek (garis pantai acuan terlalu pendek?)");
    intersect_all(&mut transects, &shorelines, cfg.intersection != "landward");
    log.param("dsas.baseline", format!("garis pantai {} ({}) dihaluskan {} m, digeser {} m ke darat", rs.year, rs.image_id, cfg.baseline_smooth_m, cfg.baseline_offset_m));
    log.param("dsas.transek", format!("jarak {} m, panjang {} m, arah dihaluskan {} m, perpotongan {}; transek bersilangan ditandai dan tidak dipakai di ringkasan", cfg.transect_spacing_m, cfg.transect_length_m, cfg.transect_smooth_m, cfg.intersection));
    log.param("dsas.statistik", format!("SCE, NSM, EPR(+ECI), LRR(+LR2, LSE, LCI), WLR(w=1/u²; +WR2, WSE, WCI); kepercayaan {}%; min {} garis untuk regresi", cfg.confidence_pct, cfg.min_shorelines));
    log.param("dsas.kalman", format!("model posisi–laju, laju awal dari LRR, derau proses q = {} m²/th³, R = UNCY²", cfg.kalman_q));

    let obs_of = |t: &Transect, yr: Option<[i32; 2]>| -> Vec<(f64, f64, f64)> {
        let mut o: Vec<(f64, f64, f64)> = t
            .hits
            .iter()
            .filter(|(si, _)| yr.is_none_or(|r| (r[0]..=r[1]).contains(&shorelines[*si].year)))
            .map(|(si, d)| (shorelines[*si].decimal_year, *d, shorelines[*si].uncertainty_m))
            .collect();
        o.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        o
    };

    // ---------- tabel 07: statistik per transek ----------
    let ci_lbl = format!("{:.0}", cfg.confidence_pct);
    let mut t7 = Table::new(
        "07_transek_laju",
        "Laju perubahan garis pantai per transek (definisi DSAS)",
        &[
            ("transect_id", 0), ("baseline_id", 0), ("jarak_baseline_m", 0), ("lon", 6), ("lat", 6), ("n_garis", 0),
            ("SCE_m", 2), ("NSM_m", 2), ("EPR_m_th", 3), ("ECI_m_th", 3),
            ("LRR_m_th", 3), ("LR2", 3), ("LSE_m", 2), (&format!("LCI{ci_lbl}_m_th"), 3),
            ("WLR_m_th", 3), ("WR2", 3), ("WSE", 3), (&format!("WCI{ci_lbl}_m_th"), 3),
            ("kelas_LRR", 0), ("signifikansi_LRR", 0), ("bersilangan", 0),
        ],
    );
    let mut all_rates = Vec::new();
    let mut tl = Layer::new(vec![
        Field::Num("TransectID".into(), 8, 0), Field::Num("BaselineID".into(), 4, 0), Field::Num("N_GP".into(), 3, 0),
        Field::Num("SCE".into(), 10, 2), Field::Num("NSM".into(), 10, 2), Field::Num("EPR".into(), 10, 3), Field::Num("ECI".into(), 10, 3),
        Field::Num("LRR".into(), 10, 3), Field::Num("LR2".into(), 8, 3), Field::Num("LSE".into(), 10, 2), Field::Num(format!("LCI{ci_lbl}"), 10, 3),
        Field::Num("WLR".into(), 10, 3), Field::Num("WR2".into(), 8, 3), Field::Num("WSE".into(), 10, 3), Field::Num(format!("WCI{ci_lbl}"), 10, 3),
        Field::Text("KELAS".into(), 24),
        Field::Text("SILANG".into(), 5),
    ]);
    for t in &transects {
        let o = obs_of(t, None);
        let r = rates(&o, cfg);
        let (lon, lat) = lonlat(epsg, t.origin);
        let lr = r.lrr.clone();
        let wr = r.wlr.clone();
        let kelas = lr.as_ref().map(|x| class_of(x.slope)).unwrap_or("-");
        let n_ok = r.n >= 2;
        let g = |v: f64| -> Cell { if n_ok { v.into() } else { Cell::Empty } };
        t7.push(vec![
            t.id.into(), t.base_id.into(), t.chainage_m.round().into(), lon.into(), lat.into(), r.n.into(),
            g(r.sce), g(r.nsm), g(r.epr), g(r.eci),
            lr.as_ref().map(|x| x.slope).into(), lr.as_ref().map(|x| x.r2).into(), lr.as_ref().map(|x| x.se_est).into(), lr.as_ref().map(|x| x.ci).into(),
            wr.as_ref().map(|x| x.slope).into(), wr.as_ref().map(|x| x.r2).into(), wr.as_ref().map(|x| x.se_est).into(), wr.as_ref().map(|x| x.ci).into(),
            kelas.into(), lr.as_ref().map(signif).unwrap_or("-").into(), if t.crossing { "ya" } else { "tidak" }.into(),
        ]);
        let v = |x: f64| -> Val { if n_ok { x.into() } else { Val::N(None) } };
        tl.push(
            Geom::Line(vec![vec![t.origin, t.at(t.length_m)]]),
            vec![
                (t.id as i64).into(), (t.base_id as i64).into(), (r.n as i64).into(),
                v(r.sce), v(r.nsm), v(r.epr), v(r.eci),
                lr.as_ref().map(|x| x.slope).into(), lr.as_ref().map(|x| x.r2).into(), lr.as_ref().map(|x| x.se_est).into(), lr.as_ref().map(|x| x.ci).into(),
                wr.as_ref().map(|x| x.slope).into(), wr.as_ref().map(|x| x.r2).into(), wr.as_ref().map(|x| x.se_est).into(), wr.as_ref().map(|x| x.ci).into(),
                kelas.into(),
                if t.crossing { "ya" } else { "tidak" }.into(),
            ],
        );
        all_rates.push(r);
    }
    t7.notes.push("Jarak diukur dari baseline di darat ke arah laut. Nilai positif = akresi (maju ke laut), negatif = abrasi (mundur).".into());
    t7.notes.push(format!("LCI/WCI = selang kepercayaan {}% kemiringan (distribusi t, df = n−2). WLR berbobot 1/UNCY².", cfg.confidence_pct));
    t7.notes.push("Kelas LRR adalah kelas bantu (m/tahun); sesuaikan dengan klasifikasi yang dipakai di skripsi.".into());

    // ---------- tabel 07a: jarak per transek per tahun ----------
    let mut t7a = Table::new("07a_jarak_transek", "Jarak garis pantai dari baseline per transek dan tahun", &[("transect_id", 0), ("tahun", 0), ("tanggal_dsas", 0), ("tahun_desimal", 4), ("jarak_m", 2), ("ketidakpastian_m", 2)]);
    let mut pts = Layer::new(vec![Field::Num("TransectID".into(), 8, 0), Field::Num("TAHUN".into(), 4, 0), Field::Text("DATE_".into(), 10), Field::Num("JARAK_M".into(), 10, 2), Field::Num("UNCY".into(), 8, 2)]);
    for t in &transects {
        let mut h = t.hits.clone();
        h.sort_by_key(|x| x.0);
        for (si, d) in h {
            let s = &shorelines[si];
            t7a.push(vec![t.id.into(), (s.year as i64).into(), s.dsas_date().into(), s.decimal_year.into(), d.into(), s.uncertainty_m.into()]);
            pts.push(Geom::Point(t.at(d)), vec![(t.id as i64).into(), (s.year as i64).into(), s.dsas_date().into(), d.into(), s.uncertainty_m.into()]);
        }
    }

    // ---------- tabel 08: ringkasan ----------
    let used: Vec<&Rates> = all_rates.iter().zip(&transects).filter(|(_, t)| !t.crossing).map(|(r, _)| r).collect();
    let pick = |f: &dyn Fn(&Rates) -> Option<f64>| -> Vec<f64> { used.iter().map(|r| *r).filter_map(f).filter(|v| v.is_finite()).collect() };
    let nsm = pick(&|r| if r.n >= 2 { Some(r.nsm) } else { None });
    let epr = pick(&|r| if r.n >= 2 { Some(r.epr) } else { None });
    let lrr = pick(&|r| r.lrr.as_ref().map(|x| x.slope));
    let wlr = pick(&|r| r.wlr.as_ref().map(|x| x.slope));
    let sce = pick(&|r| if r.n >= 2 { Some(r.sce) } else { None });
    let mut t8 = Table::new("08_ringkasan_laju", "Ringkasan statistik perubahan garis pantai (semua transek)", &[("statistik", 0), ("jumlah_transek", 0), ("rata_rata", 3), ("minimum", 3), ("maksimum", 3), ("simpangan_baku", 3), ("pct_negatif_abrasi", 1), ("pct_positif_akresi", 1)]);
    for (name, v) in [("SCE (m)", &sce), ("NSM (m)", &nsm), ("EPR (m/th)", &epr), ("LRR (m/th)", &lrr), ("WLR (m/th)", &wlr)] {
        let (m, mn, mx, sd) = stats(v);
        let neg = 100.0 * v.iter().filter(|x| **x < 0.0).count() as f64 / v.len().max(1) as f64;
        let pos = 100.0 * v.iter().filter(|x| **x > 0.0).count() as f64 / v.len().max(1) as f64;
        t8.push(vec![name.into(), v.len().into(), m.into(), mn.into(), mx.into(), sd.into(), if name.starts_with("SCE") { Cell::Empty } else { neg.into() }, if name.starts_with("SCE") { Cell::Empty } else { pos.into() }]);
    }
    t8.notes.push(format!(
        "Total transek dibuat: {}; bersilangan (dikeluarkan dari ringkasan, hindcast, prediksi): {n_cross}; dipakai dengan ≥ {} garis pantai (LRR): {}.",
        transects.len(),
        cfg.min_shorelines,
        lrr.len()
    ));
    if shorelines.iter().all(|s| (s.uncertainty_m - shorelines[0].uncertainty_m).abs() < 1e-9) {
        t8.notes.push("Semua garis pantai memiliki UNCY sama, sehingga WLR = LRR (bobot seragam).".into());
    }
    let sig_e = used.iter().filter(|r| r.lrr.as_ref().is_some_and(|x| signif(x) == "abrasi signifikan")).count();
    let sig_a = used.iter().filter(|r| r.lrr.as_ref().is_some_and(|x| signif(x) == "akresi signifikan")).count();
    t8.notes.push(format!("LRR signifikan ({}%): abrasi {} transek, akresi {} transek.", cfg.confidence_pct, sig_e, sig_a));
    let mut t8b = Table::new("08b_kelas_laju", "Sebaran kelas laju LRR", &[("kelas_LRR_m_th", 0), ("jumlah_transek", 0), ("persen", 1), ("panjang_pantai_km", 2)]);
    for c in CLASSES {
        let n = used.iter().filter(|r| r.lrr.as_ref().is_some_and(|x| class_of(x.slope) == c)).count();
        t8b.push(vec![c.into(), n.into(), (100.0 * n as f64 / lrr.len().max(1) as f64).into(), (n as f64 * cfg.transect_spacing_m / 1000.0).into()]);
    }
    // transek ekstrem untuk dicek manual (dermaga, muara, reklamasi, tambak)
    let mut t8c = Table::new("08c_transek_ekstrem", "20 transek dengan |LRR| terbesar (perlu dicek visual)", &[("peringkat", 0), ("transect_id", 0), ("lon", 6), ("lat", 6), ("LRR_m_th", 3), ("LR2", 3), ("NSM_m", 2), ("SCE_m", 2), ("n_garis", 0)]);
    let mut ext: Vec<usize> = (0..transects.len()).filter(|&i| !transects[i].crossing && all_rates[i].lrr.is_some()).collect();
    ext.sort_by(|&a, &b| all_rates[b].lrr.as_ref().unwrap().slope.abs().partial_cmp(&all_rates[a].lrr.as_ref().unwrap().slope.abs()).unwrap());
    for (k, &i) in ext.iter().take(20).enumerate() {
        let (lon, lat) = lonlat(epsg, transects[i].origin);
        let r = &all_rates[i];
        let l = r.lrr.as_ref().unwrap();
        t8c.push(vec![(k + 1).into(), transects[i].id.into(), lon.into(), lat.into(), l.slope.into(), l.r2.into(), r.nsm.into(), r.sce.into(), r.n.into()]);
    }
    t8c.notes.push("Koordinat = titik awal transek di baseline. Periksa di citra/GIS apakah perubahan nyata (reklamasi, abrasi) atau artefak (dermaga, muara, tambak, awan).".into());
    // per km sepanjang baseline
    let mut t8a = Table::new("08a_ringkasan_per_km", "Rata-rata laju per segmen 1 km sepanjang baseline", &[("baseline_id", 0), ("km_ke", 0), ("lon_tengah", 6), ("lat_tengah", 6), ("jumlah_transek", 0), ("NSM_rata_m", 2), ("EPR_rata_m_th", 3), ("LRR_rata_m_th", 3), ("LRR_min_m_th", 3), ("LRR_maks_m_th", 3)]);
    let mut groups: std::collections::BTreeMap<(usize, i64), Vec<usize>> = Default::default();
    for (i, t) in transects.iter().enumerate().filter(|(_, t)| !t.crossing) {
        groups.entry((t.base_id, (t.chainage_m / 1000.0).floor() as i64)).or_default().push(i);
    }
    for ((b, km), ix) in groups {
        let mid = &transects[ix[ix.len() / 2]];
        let (lon, lat) = lonlat(epsg, mid.origin);
        let nsm: Vec<f64> = ix.iter().filter(|&&i| all_rates[i].n >= 2).map(|&i| all_rates[i].nsm).collect();
        let epr: Vec<f64> = ix.iter().filter(|&&i| all_rates[i].n >= 2).map(|&i| all_rates[i].epr).collect();
        let l: Vec<f64> = ix.iter().filter_map(|&i| all_rates[i].lrr.as_ref().map(|x| x.slope)).collect();
        let (lm, lmin, lmax, _) = stats(&l);
        t8a.push(vec![b.into(), (km + 1).into(), lon.into(), lat.into(), ix.len().into(), stats(&nsm).0.into(), stats(&epr).0.into(), lm.into(), lmin.into(), lmax.into()]);
    }

    // ---------- tabel 09: hindcast ----------
    let tr = cfg.train_years;
    let te = cfg.test_years;
    let mut t9a = Table::new(
        "09a_hindcast_transek",
        &format!("Hindcast per transek: latih {}–{}, uji {}–{}", tr[0], tr[1], te[0], te[1]),
        &[("transect_id", 0), ("tahun_uji", 0), ("jarak_obs_m", 2), ("prediksi_LRR_m", 2), ("selisih_LRR_m", 2), ("prediksi_KF_m", 2), ("sd_KF_m", 2), ("selisih_KF_m", 2)],
    );
    let mut res: HashMap<i32, (Vec<f64>, Vec<f64>)> = HashMap::new();
    let mut inside: HashMap<i32, (usize, usize)> = HashMap::new();
    for t in transects.iter().filter(|t| !t.crossing) {
        let train = obs_of(t, Some(tr));
        if train.len() < cfg.min_shorelines {
            continue;
        }
        let tt: Vec<f64> = train.iter().map(|o| o.0).collect();
        let yy: Vec<f64> = train.iter().map(|o| o.1).collect();
        let Some(reg) = regress(&tt, &yy, None, conf) else { continue };
        let Some(kf) = kalman_fit(&train, cfg.kalman_q, conf) else { continue };
        for o in obs_of(t, Some(te)) {
            let pl = reg.intercept + reg.slope * o.0;
            let mut k = kf;
            k.predict(o.0);
            let sd = (k.p[0][0] + o.2.powi(2)).sqrt();
            let yr = o.0.floor() as i32;
            let e = res.entry(yr).or_default();
            e.0.push(o.1 - pl);
            e.1.push(o.1 - k.x[0]);
            let z = t_crit(1e6, conf);
            let ins = inside.entry(yr).or_default();
            ins.0 += ((o.1 - k.x[0]).abs() <= z * sd) as usize;
            ins.1 += 1;
            t9a.push(vec![t.id.into(), (yr as i64).into(), o.1.into(), pl.into(), (o.1 - pl).into(), k.x[0].into(), k.p[0][0].sqrt().into(), (o.1 - k.x[0]).into()]);
        }
    }
    let mut t9 = Table::new(
        "09_hindcast",
        &format!("Uji hindcast: model dilatih {}–{}, diuji terhadap garis pantai {}–{}", tr[0], tr[1], te[0], te[1]),
        &[("tahun_uji", 0), ("jumlah_transek", 0), ("RMSE_LRR_m", 2), ("MAE_LRR_m", 2), ("MedAE_LRR_m", 2), ("bias_LRR_m", 2), ("RMSE_KF_m", 2), ("MAE_KF_m", 2), ("MedAE_KF_m", 2), ("bias_KF_m", 2), ("pct_obs_dalam_selang_KF", 1)],
    );
    let metric = |v: &[f64]| -> (f64, f64, f64, f64) {
        let n = v.len().max(1) as f64;
        let mut a: Vec<f64> = v.iter().map(|x| x.abs()).collect();
        a.sort_by(|x, y| x.partial_cmp(y).unwrap());
        let med = if a.is_empty() { f64::NAN } else { a[a.len() / 2] };
        ((v.iter().map(|x| x * x).sum::<f64>() / n).sqrt(), v.iter().map(|x| x.abs()).sum::<f64>() / n, med, v.iter().sum::<f64>() / n)
    };
    let mut years: Vec<i32> = res.keys().cloned().collect();
    years.sort();
    let (mut al, mut ak, mut ai, mut an) = (Vec::new(), Vec::new(), 0usize, 0usize);
    for y in &years {
        let (l, k) = &res[y];
        let (a, b, m1, c) = metric(l);
        let (d, e, m2, f) = metric(k);
        let (i, n) = inside[y];
        t9.push(vec![(*y as i64).into(), l.len().into(), a.into(), b.into(), m1.into(), c.into(), d.into(), e.into(), m2.into(), f.into(), (100.0 * i as f64 / n.max(1) as f64).into()]);
        al.extend(l);
        ak.extend(k);
        ai += i;
        an += n;
    }
    if !years.is_empty() {
        let (a, b, m1, c) = metric(&al);
        let (d, e, m2, f) = metric(&ak);
        t9.push(vec!["semua".into(), al.len().into(), a.into(), b.into(), m1.into(), c.into(), d.into(), e.into(), m2.into(), f.into(), (100.0 * ai as f64 / an.max(1) as f64).into()]);
    }
    t9.notes.push("MedAE = median |selisih| (tahan pencilan: dermaga, muara, tambak). RMSE peka terhadap pencilan; lihat tabel 09a per transek.".into());
    t9.notes.push("Selisih = observasi − prediksi (m, positif = garis pantai sebenarnya lebih ke laut dari prediksi).".into());
    t9.notes.push(format!("KF = filter Kalman (laju awal LRR data latih, q = {}); selang KF = ±{}% dengan varians prediksi + UNCY².", cfg.kalman_q, cfg.confidence_pct));

    // ---------- tabel 10: prediksi ----------
    let last = shorelines.iter().map(|s| s.decimal_year).fold(f64::MIN, f64::max);
    let last_year = shorelines.iter().map(|s| s.year).max().unwrap();
    let frac = last - last.floor();
    let fy = &cfg.forecast_years;
    let mut cols: Vec<(String, usize)> = vec![("transect_id".into(), 0), ("n_garis".into(), 0), (format!("jarak_{last_year}_obs_m"), 2)];
    for y in fy {
        cols.push((format!("KF_{y}_m"), 2));
        cols.push((format!("KF_{y}_sd_m"), 2));
        cols.push((format!("LRR_{y}_m"), 2));
        cols.push((format!("perubahan_{last_year}_{y}_m"), 2));
    }
    let cref: Vec<(&str, usize)> = cols.iter().map(|(a, b)| (a.as_str(), *b)).collect();
    let mut t10 = Table::new("10_prediksi_transek", "Prediksi posisi garis pantai per transek (Kalman ala DSAS; LRR sebagai pembanding)", &cref);
    let z = t_crit(1e6, conf);
    let mut fc: Vec<Vec<Option<(f64, f64)>>> = vec![vec![None; transects.len()]; fy.len()];
    let mut change: Vec<Vec<f64>> = vec![Vec::new(); fy.len()];
    for (ti, t) in transects.iter().enumerate() {
        let o = obs_of(t, None);
        if t.crossing || o.len() < cfg.min_shorelines {
            continue;
        }
        let Some(kf) = kalman_fit(&o, cfg.kalman_q, conf) else { continue };
        let lr = all_rates[ti].lrr.clone().unwrap_or_default();
        let last_obs = o.iter().rev().find(|x| x.0.floor() as i32 == last_year).map(|x| x.1);
        let mut row: Vec<Cell> = vec![t.id.into(), o.len().into(), last_obs.into()];
        for (k, y) in fy.iter().enumerate() {
            let target = *y as f64 + frac;
            let mut kk = kf;
            kk.predict(target);
            let sd = kk.p[0][0].sqrt();
            fc[k][ti] = Some((kk.x[0], sd));
            let ch = last_obs.map(|l| kk.x[0] - l);
            if let Some(c) = ch {
                change[k].push(c);
            }
            row.extend([kk.x[0].into(), sd.into(), (lr.intercept + lr.slope * target).into(), ch.into()]);
        }
        t10.push(row);
    }
    t10.notes.push(format!("Tanggal prediksi = tahun target + pecahan tahun garis pantai terakhir ({last:.3}). Selang ±{}% = ±{z:.2}·sd.", cfg.confidence_pct));
    let mut t10a = Table::new("10a_ringkasan_prediksi", "Ringkasan prediksi garis pantai", &[("tahun", 0), ("jumlah_transek", 0), ("perubahan_rata_m", 2), ("perubahan_min_m", 2), ("perubahan_maks_m", 2), ("pct_mundur", 1), ("luas_abrasi_ha", 2), ("luas_akresi_ha", 2), ("sd_rata_m", 2)]);
    for (k, y) in fy.iter().enumerate() {
        let v = &change[k];
        let (m, mn, mx, _) = stats(v);
        let ero: f64 = v.iter().filter(|x| **x < 0.0).map(|x| -x * cfg.transect_spacing_m).sum::<f64>() / 1e4;
        let acc: f64 = v.iter().filter(|x| **x > 0.0).map(|x| x * cfg.transect_spacing_m).sum::<f64>() / 1e4;
        let sds: Vec<f64> = fc[k].iter().flatten().map(|x| x.1).collect();
        t10a.push(vec![(*y as i64).into(), v.len().into(), m.into(), mn.into(), mx.into(), (100.0 * v.iter().filter(|x| **x < 0.0).count() as f64 / v.len().max(1) as f64).into(), ero.into(), acc.into(), stats(&sds).0.into()]);
    }
    t10a.notes.push(format!("Perubahan relatif terhadap garis pantai {last_year} yang teramati di transek yang sama. Luas ≈ Σ perubahan × jarak antartransek ({} m).", cfg.transect_spacing_m));

    // ---------- shapefile ----------
    let dir = p.out.join("dsas");
    std::fs::create_dir_all(&dir)?;
    let mut bl = Layer::new(vec![Field::Num("BaselineID".into(), 4, 0), Field::Num("PANJANG_M".into(), 12, 1)]);
    for (i, b) in baselines.iter().enumerate() {
        bl.push(Geom::Line(vec![b.clone()]), vec![((i + 1) as i64).into(), polyline_len(b).into()]);
    }
    bl.write(&dir.join("baseline"), epsg)?;
    tl.write(&dir.join("transek_laju"), epsg)?;
    pts.write(&dir.join("titik_potong"), epsg)?;
    for (k, y) in fy.iter().enumerate() {
        let mut l = Layer::new(vec![Field::Num("TAHUN".into(), 4, 0), Field::Text("JENIS".into(), 16), Field::Text("DATE_".into(), 10)]);
        for (jenis, f) in [("prediksi", 0.0), ("batas_darat", -z), ("batas_laut", z)] {
            let mut parts: Vec<Vec<[f64; 2]>> = Vec::new();
            let mut cur: Vec<[f64; 2]> = Vec::new();
            let mut prev: Option<&Transect> = None;
            for (ti, t) in transects.iter().enumerate() {
                let cont = prev.is_some_and(|pp| pp.base_id == t.base_id && pp.id + 1 == t.id);
                match fc[k][ti] {
                    Some((d, sd)) if cont || cur.is_empty() => cur.push(t.at(d + f * sd)),
                    Some((d, sd)) => {
                        if cur.len() > 1 {
                            parts.push(std::mem::take(&mut cur));
                        }
                        cur = vec![t.at(d + f * sd)];
                    }
                    None => {
                        if cur.len() > 1 {
                            parts.push(std::mem::take(&mut cur));
                        }
                        cur.clear();
                    }
                }
                prev = Some(t);
            }
            if cur.len() > 1 {
                parts.push(cur);
            }
            let date = shorelines.iter().max_by(|a, b| a.decimal_year.partial_cmp(&b.decimal_year).unwrap()).map(|s| s.datetime_utc.format("%m/%d/").to_string() + &y.to_string()).unwrap_or_default();
            for part in parts {
                l.push(Geom::Line(vec![part]), vec![(*y as i64).into(), jenis.into(), date.clone().into()]);
            }
        }
        l.write(&dir.join(format!("prediksi_{y}")), epsg)?;
    }
    std::fs::write(dir.join("transek.json"), serde_json::to_string(&transects)?)?;
    log.info(&format!("DSAS-app: {} baseline, {} transek, {} dengan LRR", baselines.len(), transects.len(), lrr.len()));
    log.source("dsas", "Lapisan siap DSAS/QGIS (baseline, transek, titik potong, prediksi)", &dir.display().to_string());
    p.save_log(&log)?;
    let tables = vec![t7, t7a, t8, t8a, t8b, t8c, t9, t9a, t10, t10a];
    for t in &tables {
        p.save_table(t)?;
    }
    Ok(tables)
}

/// Garis pantai acuan baseline: tahun yang diminta, atau yang segmennya paling sedikit
/// di antara garis dengan panjang ≥ 90 % median (utuh tetapi tidak ikut mengelilingi tambak).
pub fn reference_index(s: &[Shoreline], year: Option<i32>) -> usize {
    if let Some(y) = year {
        if let Some(i) = s.iter().position(|x| x.year == y) {
            return i;
        }
    }
    let mut lens: Vec<f64> = s.iter().map(|x| x.length_m()).collect();
    lens.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let med = lens[lens.len() / 2];
    (0..s.len())
        .filter(|&i| s[i].length_m() >= 0.9 * med)
        .min_by(|&a, &b| s[a].lines.len().cmp(&s[b].lines.len()).then(s[a].length_m().partial_cmp(&s[b].length_m()).unwrap()))
        .unwrap_or(0)
}

fn dir_hint(side: &str, n: [f64; 2]) -> i32 {
    let v = match side {
        "north" => n[1],
        "south" => -n[1],
        "east" => n[0],
        "west" => -n[0],
        _ => 0.0,
    };
    if v > 0.0 { 1 } else if v < 0.0 { -1 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t_values() {
        assert!((t_crit(1.0, 0.95) - 12.706).abs() < 0.01);
        assert!((t_crit(5.0, 0.95) - 2.571).abs() < 0.005);
        assert!((t_crit(8.0, 0.95) - 2.306).abs() < 0.005);
        assert!((t_crit(1e6, 0.95) - 1.960).abs() < 0.005);
    }

    #[test]
    fn regression_known() {
        let t = [2017.0, 2018.0, 2019.0, 2020.0, 2021.0];
        let y: Vec<f64> = t.iter().map(|x| 100.0 - 2.0 * (x - 2017.0)).collect();
        let r = regress(&t, &y, None, 0.95).unwrap();
        assert!((r.slope + 2.0).abs() < 1e-9 && (r.r2 - 1.0).abs() < 1e-9);
    }

    #[test]
    fn kalman_tracks_rate() {
        let obs: Vec<(f64, f64, f64)> = (0..10).map(|i| (2017.0 + i as f64, 50.0 + 3.0 * i as f64 + if i % 2 == 0 { 2.0 } else { -2.0 }, 5.0)).collect();
        let mut k = kalman_fit(&obs, 0.5, 0.95).unwrap();
        assert!((k.x[1] - 3.0).abs() < 0.6, "{:?}", k.x);
        k.predict(2036.0);
        assert!((k.x[0] - (50.0 + 3.0 * 19.0)).abs() < 8.0, "{:?}", k.x);
        assert!(k.p[0][0].sqrt() > 5.0);
    }

    #[test]
    fn transects_on_synthetic_coast() {
        // garis pantai lurus timur–barat di y=0, laut di utara; dua tahun, mundur 20 m
        let mk = |y: f64, yr: i32| Shoreline {
            year: yr,
            image_id: format!("s{yr}"),
            datetime_utc: chrono::NaiveDate::from_ymd_opt(yr, 7, 2).unwrap().and_hms_opt(12, 0, 0).unwrap().and_utc(),
            decimal_year: yr as f64 + 0.5,
            epsg: 32749,
            uncertainty_m: 10.0,
            tide_m: None,
            diff_msl_m: None,
            otsu_threshold: 0.0,
            lines: vec![(0..=300).map(|i| [i as f64 * 10.0, y]).collect()],
        };
        let sl = vec![mk(0.0, 2017), mk(-10.0, 2018), mk(-20.0, 2019)];
        let cfg = AnalysisConfig { sea_side: "north".into(), ..Default::default() };
        let probe = |_p: [f64; 2], n: [f64; 2]| dir_hint("north", n);
        let (b, mut tr) = build_transects(&sl[0].lines, &cfg, &probe);
        assert_eq!(b.len(), 1);
        assert!(tr.len() > 50);
        intersect_all(&mut tr, &sl, true);
        let mid = &tr[tr.len() / 2];
        assert!((mid.dir[1] - 1.0).abs() < 1e-6, "{:?}", mid.dir);
        assert_eq!(mid.hits.len(), 3);
        let o: Vec<(f64, f64, f64)> = mid.hits.iter().map(|(i, d)| (sl[*i].decimal_year, *d, 10.0)).collect();
        let r = rates(&o, &cfg);
        assert!((r.nsm + 20.0).abs() < 1e-6 && (r.lrr.unwrap().slope + 10.0).abs() < 1e-6);
    }
}

/// Bandingkan statistik DSAS asli (shapefile transek hasil DSAS, berisi kolom NSM/EPR/LRR/...)
/// dengan hasil aplikasi: transek dicocokkan lewat titik awal terdekat (≤ `max_dist_m`).
pub fn compare_dsas(p: &Project, dsas_shp: &std::path::Path, max_dist_m: f64) -> anyhow::Result<Table> {
    let transects: Vec<Transect> = serde_json::from_str(&std::fs::read_to_string(p.out.join("dsas").join("transek.json"))?)?;
    let app = Table::read_json(&p.out.join("state").join("table_07_transek_laju.json"))?;
    let col = |n: &str| app.columns.iter().position(|c| c == n);
    let (geoms, attrs) = crate::shp::read(dsas_shp)?;
    anyhow::ensure!(!geoms.is_empty(), "shapefile DSAS kosong");
    let stats = [("NSM", "NSM_m"), ("EPR", "EPR_m_th"), ("LRR", "LRR_m_th"), ("WLR", "WLR_m_th"), ("SCE", "SCE_m")];
    let find_attr = |a: &std::collections::BTreeMap<String, String>, key: &str| -> Option<f64> {
        a.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).and_then(|(_, v)| v.parse::<f64>().ok())
    };
    // indeks grid titik awal transek aplikasi
    let cell = 100.0;
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, t) in transects.iter().enumerate() {
        grid.entry(((t.origin[0] / cell).floor() as i64, (t.origin[1] / cell).floor() as i64)).or_default().push(i);
    }
    let mut pairs: Vec<Vec<(f64, f64)>> = vec![Vec::new(); stats.len()];
    let mut detail = Vec::new();
    for (g, a) in geoms.iter().zip(&attrs) {
        if g.is_empty() {
            continue;
        }
        // titik awal transek DSAS = ujung yang paling dekat dengan transek aplikasi
        let mut best: Option<(f64, usize)> = None;
        for q in [g[0], *g.last().unwrap()] {
            let (cx, cy) = ((q[0] / cell).floor() as i64, (q[1] / cell).floor() as i64);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for &i in grid.get(&(cx + dx, cy + dy)).map(|v| v.as_slice()).unwrap_or(&[]) {
                        let d = norm(sub(transects[i].origin, q));
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, i));
                        }
                    }
                }
            }
        }
        let Some((d, i)) = best.filter(|b| b.0 <= max_dist_m) else { continue };
        if transects[i].crossing {
            continue;
        }
        let row = &app.rows[i];
        let mut line = vec![Cell::from(find_attr(a, "TransectID").or(find_attr(a, "TransOrder"))), transects[i].id.into(), d.into()];
        for (k, (ds, ap)) in stats.iter().enumerate() {
            let dv = find_attr(a, ds);
            let av = col(ap).and_then(|c| match &row[c] {
                Cell::Num(v) => Some(*v),
                Cell::Int(v) => Some(*v as f64),
                _ => None,
            });
            if let (Some(x), Some(y)) = (dv, av) {
                pairs[k].push((x, y));
            }
            line.push(dv.into());
            line.push(av.into());
        }
        detail.push(line);
    }
    let mut t = Table::new(
        "11_banding_dsas",
        "Perbandingan statistik DSAS asli vs aplikasi (transek dicocokkan lewat titik awal)",
        &[("statistik", 0), ("jumlah_pasangan", 0), ("rata_DSAS", 3), ("rata_aplikasi", 3), ("bias_aplikasi_minus_DSAS", 3), ("RMSE", 3), ("korelasi_r", 3)],
    );
    for (k, (ds, _)) in stats.iter().enumerate() {
        let v = &pairs[k];
        if v.is_empty() {
            t.push(vec![(*ds).into(), 0usize.into(), Cell::Empty, Cell::Empty, Cell::Empty, Cell::Empty, Cell::Empty]);
            continue;
        }
        let n = v.len() as f64;
        let mx = v.iter().map(|p| p.0).sum::<f64>() / n;
        let my = v.iter().map(|p| p.1).sum::<f64>() / n;
        let bias = my - mx;
        let rmse = (v.iter().map(|p| (p.1 - p.0).powi(2)).sum::<f64>() / n).sqrt();
        let sxy: f64 = v.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
        let sxx: f64 = v.iter().map(|p| (p.0 - mx).powi(2)).sum();
        let syy: f64 = v.iter().map(|p| (p.1 - my).powi(2)).sum();
        let r = if sxx > 0.0 && syy > 0.0 { sxy / (sxx * syy).sqrt() } else { f64::NAN };
        t.push(vec![(*ds).into(), v.len().into(), mx.into(), my.into(), bias.into(), rmse.into(), r.into()]);
    }
    t.notes.push(format!("Sumber DSAS: {} ({} transek dibaca, {} cocok ≤ {} m).", dsas_shp.display(), geoms.len(), detail.len(), max_dist_m));
    t.notes.push("Agar sebanding, jalankan DSAS dengan baseline output/dsas/baseline.shp, jarak transek dan opsi perpotongan yang sama.".into());
    let mut cols: Vec<(String, usize)> = vec![("transect_DSAS".into(), 0), ("transect_aplikasi".into(), 0), ("jarak_titik_awal_m".into(), 1)];
    for (ds, _) in &stats {
        cols.push((format!("{ds}_DSAS"), 3));
        cols.push((format!("{ds}_aplikasi"), 3));
    }
    let cref: Vec<(&str, usize)> = cols.iter().map(|(a, b)| (a.as_str(), *b)).collect();
    let mut td = Table::new("11a_banding_dsas_transek", "Perbandingan per transek DSAS vs aplikasi", &cref);
    for l in detail {
        td.push(l);
    }
    p.save_table(&t)?;
    p.save_table(&td)?;
    let mut log = p.load_log();
    log.source("banding_dsas", "Shapefile transek hasil DSAS (diekspor user)", &dsas_shp.display().to_string());
    p.save_log(&log)?;
    Ok(t)
}
