//! Prediksi dan analisis harmonik pasut.
//!
//! Konvensi: fase `g` adalah keterlambatan fase Greenwich (derajat, terhadap UTC),
//! seperti yang dipakai model pasut global (FES, TPXO, EOT) dan tabel konstanta
//! harmonik. Argumen astronomis V0 dan koreksi nodal (f, u) mengikuti rumus
//! pendekatan Schureman (1958) / Doodson yang umum di buku teks pasut.
//! Akurasi koreksi nodal ini cukup untuk prediksi tingkat sentimeter; untuk
//! konstituen minor dipakai pendekatan (lihat tabel `CONSTITUENTS`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

const DEG: f64 = std::f64::consts::PI / 180.0;

/// Argumen astronomis dasar pada waktu t (derajat).
#[derive(Debug, Clone, Copy)]
pub struct Astro {
    /// Sudut jam matahari rata-rata (T = 15*UT + 180)
    pub t: f64,
    /// Bujur rata-rata bulan
    pub s: f64,
    /// Bujur rata-rata matahari
    pub h: f64,
    /// Bujur perigee bulan
    pub p: f64,
    /// Bujur simpul naik bulan
    pub n: f64,
    /// Bujur perihelion matahari
    pub p1: f64,
}

pub fn astro(t: DateTime<Utc>) -> Astro {
    let jd = t.timestamp() as f64 / 86400.0 + 2440587.5;
    let tc = (jd - 2451545.0) / 36525.0;
    let ut_hours = (jd + 0.5).fract() * 24.0;
    Astro {
        t: 15.0 * ut_hours + 180.0,
        s: 218.3164477 + 481267.88123421 * tc,
        h: 280.46646 + 36000.76983 * tc,
        p: 83.3532465 + 4069.0137287 * tc,
        n: 125.04452 - 1934.136261 * tc,
        p1: 282.93735 + 1.71946 * tc,
    }
}

/// Kelompok koreksi nodal.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Nodal {
    None,
    M2,
    O1,
    K1,
    K2,
    Mf,
    Mm,
    J1,
    Oo1,
    M2Sq, // f=fM2^2
    M2Cu, // f=fM2^3
}

/// Definisi konstituen: koefisien (T, s, h, p, p1) + fase tambahan, laju (deg/jam), nodal.
struct Def {
    name: &'static str,
    k: [f64; 5],
    extra: f64,
    nodal: Nodal,
}

const CONSTITUENTS: &[Def] = &[
    Def { name: "SA", k: [0.0, 0.0, 1.0, 0.0, 0.0], extra: 0.0, nodal: Nodal::None },
    Def { name: "SSA", k: [0.0, 0.0, 2.0, 0.0, 0.0], extra: 0.0, nodal: Nodal::None },
    Def { name: "MM", k: [0.0, 1.0, 0.0, -1.0, 0.0], extra: 0.0, nodal: Nodal::Mm },
    Def { name: "MF", k: [0.0, 2.0, 0.0, 0.0, 0.0], extra: 0.0, nodal: Nodal::Mf },
    Def { name: "2Q1", k: [1.0, -4.0, 1.0, 2.0, 0.0], extra: 90.0, nodal: Nodal::O1 },
    Def { name: "Q1", k: [1.0, -3.0, 1.0, 1.0, 0.0], extra: 90.0, nodal: Nodal::O1 },
    Def { name: "RHO1", k: [1.0, -3.0, 3.0, -1.0, 0.0], extra: 90.0, nodal: Nodal::O1 },
    Def { name: "O1", k: [1.0, -2.0, 1.0, 0.0, 0.0], extra: 90.0, nodal: Nodal::O1 },
    Def { name: "P1", k: [1.0, 0.0, -1.0, 0.0, 0.0], extra: 90.0, nodal: Nodal::None },
    Def { name: "S1", k: [1.0, 0.0, 0.0, 0.0, 0.0], extra: 180.0, nodal: Nodal::None },
    Def { name: "K1", k: [1.0, 0.0, 1.0, 0.0, 0.0], extra: -90.0, nodal: Nodal::K1 },
    Def { name: "J1", k: [1.0, 1.0, 1.0, -1.0, 0.0], extra: -90.0, nodal: Nodal::J1 },
    Def { name: "OO1", k: [1.0, 2.0, 1.0, 0.0, 0.0], extra: -90.0, nodal: Nodal::Oo1 },
    Def { name: "2N2", k: [2.0, -4.0, 2.0, 2.0, 0.0], extra: 0.0, nodal: Nodal::M2 },
    Def { name: "MU2", k: [2.0, -4.0, 4.0, 0.0, 0.0], extra: 0.0, nodal: Nodal::M2 },
    Def { name: "N2", k: [2.0, -3.0, 2.0, 1.0, 0.0], extra: 0.0, nodal: Nodal::M2 },
    Def { name: "NU2", k: [2.0, -3.0, 4.0, -1.0, 0.0], extra: 0.0, nodal: Nodal::M2 },
    Def { name: "M2", k: [2.0, -2.0, 2.0, 0.0, 0.0], extra: 0.0, nodal: Nodal::M2 },
    Def { name: "L2", k: [2.0, -1.0, 2.0, -1.0, 0.0], extra: 180.0, nodal: Nodal::M2 },
    Def { name: "T2", k: [2.0, 0.0, -1.0, 0.0, 1.0], extra: 0.0, nodal: Nodal::None },
    Def { name: "S2", k: [2.0, 0.0, 0.0, 0.0, 0.0], extra: 0.0, nodal: Nodal::None },
    Def { name: "K2", k: [2.0, 0.0, 2.0, 0.0, 0.0], extra: 0.0, nodal: Nodal::K2 },
    Def { name: "MN4", k: [4.0, -5.0, 4.0, 1.0, 0.0], extra: 0.0, nodal: Nodal::M2Sq },
    Def { name: "M4", k: [4.0, -4.0, 4.0, 0.0, 0.0], extra: 0.0, nodal: Nodal::M2Sq },
    Def { name: "MS4", k: [4.0, -2.0, 2.0, 0.0, 0.0], extra: 0.0, nodal: Nodal::M2 },
    Def { name: "M6", k: [6.0, -6.0, 6.0, 0.0, 0.0], extra: 0.0, nodal: Nodal::M2Cu },
];

// laju (deg/jam) bujur dasar
const RATE_T: f64 = 15.0;
const RATE_S: f64 = 0.549_016_5;
const RATE_H: f64 = 0.041_068_6;
const RATE_P: f64 = 0.004_641_8;
const RATE_P1: f64 = 0.000_001_96;

fn def(name: &str) -> Option<&'static Def> {
    let up = name.to_ascii_uppercase();
    CONSTITUENTS.iter().find(|d| d.name == up)
}

pub fn known_constituents() -> Vec<&'static str> {
    CONSTITUENTS.iter().map(|d| d.name).collect()
}

/// Laju sudut konstituen (derajat per jam).
pub fn speed(name: &str) -> Option<f64> {
    def(name).map(|d| d.k[0] * RATE_T + d.k[1] * RATE_S + d.k[2] * RATE_H + d.k[3] * RATE_P + d.k[4] * RATE_P1)
}

fn nodal_fu(kind: Nodal, n_deg: f64) -> (f64, f64) {
    let n = n_deg * DEG;
    let (s1, c1, s2, c2, s3) = (n.sin(), n.cos(), (2.0 * n).sin(), (2.0 * n).cos(), (3.0 * n).sin());
    let m2 = (1.0 - 0.037 * c1, -2.1 * s1);
    match kind {
        Nodal::None => (1.0, 0.0),
        Nodal::M2 => m2,
        Nodal::M2Sq => (m2.0 * m2.0, 2.0 * m2.1),
        Nodal::M2Cu => (m2.0.powi(3), 3.0 * m2.1),
        Nodal::O1 => (1.009 + 0.187 * c1 - 0.015 * c2, 10.8 * s1 - 1.3 * s2 + 0.2 * s3),
        Nodal::K1 => (1.006 + 0.115 * c1 - 0.009 * c2, -8.9 * s1 + 0.7 * s2),
        Nodal::K2 => (1.024 + 0.286 * c1 + 0.008 * c2, -17.7 * s1 + 0.7 * s2),
        Nodal::Mf => (1.043 + 0.414 * c1, -23.7 * s1 + 2.7 * s2 - 0.4 * s3),
        Nodal::Mm => (1.0 - 0.130 * c1, 0.0),
        Nodal::J1 => (1.013 + 0.168 * c1 - 0.017 * c2, -12.9 * s1 + 1.3 * s2),
        Nodal::Oo1 => (1.160 + 0.664 * c1 + 0.088 * c2, -36.68 * s1 + 4.02 * s2),
    }
}

/// (V + u) dalam derajat dan f untuk konstituen pada waktu t.
fn vuf(d: &Def, a: &Astro) -> (f64, f64) {
    let v = d.k[0] * a.t + d.k[1] * a.s + d.k[2] * a.h + d.k[3] * a.p + d.k[4] * a.p1 + d.extra;
    let (f, u) = nodal_fu(d.nodal, a.n);
    (v + u, f)
}

/// Satu konstituen: amplitudo (meter) dan keterlambatan fase Greenwich (derajat).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Constituent {
    pub name: String,
    pub amplitude_m: f64,
    pub phase_deg: f64,
}

/// Kumpulan konstanta harmonik untuk satu titik.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarmonicSet {
    /// Keterangan asal konstanta (model, analisis, literatur)
    pub source: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// Muka air rata-rata Z0 terhadap datum seri (meter). Model global: 0 = MSL model.
    #[serde(default)]
    pub z0_m: f64,
    pub constituents: Vec<Constituent>,
}

impl HarmonicSet {
    pub fn predict(&self, t: DateTime<Utc>) -> f64 {
        let a = astro(t);
        let mut h = self.z0_m;
        for c in &self.constituents {
            if let Some(d) = def(&c.name) {
                let (vu, f) = vuf(d, &a);
                h += f * c.amplitude_m * ((vu - c.phase_deg) * DEG).cos();
            }
        }
        h
    }

    pub fn unknown_names(&self) -> Vec<String> {
        self.constituents.iter().filter(|c| def(&c.name).is_none()).map(|c| c.name.clone()).collect()
    }
}

/// Analisis harmonik kuadrat terkecil dari seri observasi (waktu UTC, tinggi m).
/// Konstituen dipilih otomatis dengan kriteria Rayleigh terhadap panjang data,
/// kecuali `names` diberikan.
pub fn analyse(
    times: &[DateTime<Utc>],
    heights: &[f64],
    names: Option<&[String]>,
    source: &str,
) -> anyhow::Result<(HarmonicSet, AnalysisReport)> {
    let pts: Vec<(DateTime<Utc>, f64)> = times
        .iter()
        .zip(heights)
        .filter(|(_, h)| h.is_finite())
        .map(|(t, h)| (*t, *h))
        .collect();
    anyhow::ensure!(pts.len() >= 24, "data terlalu sedikit untuk analisis harmonik ({} titik)", pts.len());
    let t0 = pts.first().unwrap().0;
    let t1 = pts.last().unwrap().0;
    let span_h = (t1 - t0).num_seconds() as f64 / 3600.0;

    let chosen: Vec<&'static Def> = match names {
        Some(ns) => ns.iter().filter_map(|n| def(n)).collect(),
        None => {
            // urut prioritas; masukkan jika terpisah >= 1 siklus dari semua yang sudah dipilih
            let priority = [
                "M2", "K1", "S2", "O1", "N2", "P1", "K2", "Q1", "M4", "MS4", "MN4", "M6", "2N2", "MU2",
                "NU2", "L2", "J1", "OO1", "2Q1", "RHO1", "T2", "S1", "MF", "MM", "SSA", "SA",
            ];
            let mut out: Vec<&'static Def> = Vec::new();
            for n in priority {
                let d = def(n).unwrap();
                let sp = speed(n).unwrap();
                if sp * span_h < 360.0 && sp > 0.0 {
                    continue; // tidak terpisah dari Z0
                }
                let ok = out.iter().all(|o| {
                    let so = speed(o.name).unwrap();
                    (sp - so).abs() * span_h >= 360.0
                });
                if ok {
                    out.push(d);
                }
            }
            out
        }
    };
    anyhow::ensure!(!chosen.is_empty(), "tidak ada konstituen yang dapat dipisahkan");

    let m = 1 + 2 * chosen.len();
    let mut ata = vec![0.0; m * m];
    let mut atb = vec![0.0; m];
    let mut row = vec![0.0; m];
    for (t, h) in &pts {
        let a = astro(*t);
        row[0] = 1.0;
        for (i, d) in chosen.iter().enumerate() {
            let (vu, f) = vuf(d, &a);
            row[1 + 2 * i] = f * (vu * DEG).cos();
            row[2 + 2 * i] = f * (vu * DEG).sin();
        }
        for i in 0..m {
            atb[i] += row[i] * h;
            for j in 0..m {
                ata[i * m + j] += row[i] * row[j];
            }
        }
    }
    let x = solve(&mut ata, &mut atb, m)?;
    let z0 = x[0];
    let mut cons = Vec::new();
    for (i, d) in chosen.iter().enumerate() {
        let (a, b) = (x[1 + 2 * i], x[2 + 2 * i]);
        let amp = (a * a + b * b).sqrt();
        let mut g = b.atan2(a) / DEG;
        if g < 0.0 {
            g += 360.0;
        }
        cons.push(Constituent { name: d.name.to_string(), amplitude_m: amp, phase_deg: g });
    }
    let set = HarmonicSet { source: source.to_string(), lat: None, lon: None, z0_m: z0, constituents: cons };
    // residu
    let mut ss = 0.0;
    for (t, h) in &pts {
        let r = h - set.predict(*t);
        ss += r * r;
    }
    let rms = (ss / pts.len() as f64).sqrt();
    Ok((
        set,
        AnalysisReport { n_points: pts.len(), span_days: span_h / 24.0, rms_residual_m: rms, start: t0, end: t1 },
    ))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisReport {
    pub n_points: usize,
    pub span_days: f64,
    pub rms_residual_m: f64,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

/// Eliminasi Gauss dengan pivot parsial (sistem kecil, simetris).
fn solve(a: &mut [f64], b: &mut [f64], n: usize) -> anyhow::Result<Vec<f64>> {
    for col in 0..n {
        let mut piv = col;
        for r in col + 1..n {
            if a[r * n + col].abs() > a[piv * n + col].abs() {
                piv = r;
            }
        }
        anyhow::ensure!(a[piv * n + col].abs() > 1e-12, "matriks singular pada analisis harmonik");
        if piv != col {
            for j in 0..n {
                a.swap(col * n + j, piv * n + j);
            }
            b.swap(col, piv);
        }
        for r in col + 1..n {
            let fct = a[r * n + col] / a[col * n + col];
            for j in col..n {
                a[r * n + j] -= fct * a[col * n + j];
            }
            b[r] -= fct * b[col];
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut s = b[i];
        for j in i + 1..n {
            s -= a[i * n + j] * x[j];
        }
        x[i] = s / a[i * n + i];
    }
    Ok(x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    #[test]
    fn speeds_match_reference() {
        // laju referensi (deg/jam)
        let refs = [("M2", 28.984_104_2), ("S2", 30.0), ("K1", 15.041_068_6), ("O1", 13.943_035_6), ("N2", 28.439_729_5)];
        for (n, v) in refs {
            assert!((speed(n).unwrap() - v).abs() < 1e-4, "{n}");
        }
    }

    #[test]
    fn analysis_recovers_synthetic() {
        let truth = HarmonicSet {
            source: "uji".into(),
            lat: None,
            lon: None,
            z0_m: 1.2,
            constituents: vec![
                Constituent { name: "M2".into(), amplitude_m: 0.12, phase_deg: 200.0 },
                Constituent { name: "K1".into(), amplitude_m: 0.30, phase_deg: 310.0 },
                Constituent { name: "O1".into(), amplitude_m: 0.15, phase_deg: 270.0 },
                Constituent { name: "S2".into(), amplitude_m: 0.08, phase_deg: 240.0 },
            ],
        };
        let t0 = Utc.with_ymd_and_hms(2020, 3, 1, 0, 0, 0).unwrap();
        let times: Vec<_> = (0..24 * 60).map(|i| t0 + Duration::hours(i)).collect();
        let hs: Vec<_> = times.iter().map(|t| truth.predict(*t)).collect();
        let names: Vec<String> = ["M2", "K1", "O1", "S2"].iter().map(|s| s.to_string()).collect();
        let (set, rep) = analyse(&times, &hs, Some(&names), "uji").unwrap();
        assert!(rep.rms_residual_m < 1e-6);
        assert!((set.z0_m - 1.2).abs() < 1e-6);
        let k1 = set.constituents.iter().find(|c| c.name == "K1").unwrap();
        assert!((k1.amplitude_m - 0.30).abs() < 1e-6 && (k1.phase_deg - 310.0).abs() < 1e-4);
    }
}
