//! Penulis ESRI Shapefile sederhana (PolyLine / Point) + DBF + PRJ, cukup untuk
//! DSAS (ArcGIS) dan QGIS. Koordinat dalam proyeksi UTM (meter).

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

#[derive(Debug, Clone)]
pub enum Field {
    /// teks, lebar maksimum
    Text(String, u8),
    /// numerik: lebar, desimal
    Num(String, u8, u8),
}
impl Field {
    fn name(&self) -> &str {
        match self {
            Field::Text(n, _) | Field::Num(n, _, _) => n,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Val {
    T(String),
    N(Option<f64>),
}
impl From<&str> for Val {
    fn from(s: &str) -> Self {
        Val::T(s.into())
    }
}
impl From<String> for Val {
    fn from(s: String) -> Self {
        Val::T(s)
    }
}
impl From<f64> for Val {
    fn from(v: f64) -> Self {
        Val::N(if v.is_finite() { Some(v) } else { None })
    }
}
impl From<Option<f64>> for Val {
    fn from(v: Option<f64>) -> Self {
        Val::N(v.filter(|x| x.is_finite()))
    }
}
impl From<i64> for Val {
    fn from(v: i64) -> Self {
        Val::N(Some(v as f64))
    }
}

pub enum Geom {
    /// beberapa bagian (part), masing-masing daftar titik
    Line(Vec<Vec<[f64; 2]>>),
    Point([f64; 2]),
}

pub struct Layer {
    pub fields: Vec<Field>,
    pub features: Vec<(Geom, Vec<Val>)>,
}

impl Layer {
    pub fn new(fields: Vec<Field>) -> Self {
        Layer { fields, features: Vec::new() }
    }
    pub fn push(&mut self, g: Geom, vals: Vec<Val>) {
        assert_eq!(vals.len(), self.fields.len(), "jumlah atribut tidak cocok");
        self.features.push((g, vals));
    }

    /// Tulis `<base>.shp/.shx/.dbf/.prj/.cpg`.
    pub fn write(&self, base: &Path, epsg: u32) -> anyhow::Result<()> {
        if let Some(d) = base.parent() {
            std::fs::create_dir_all(d)?;
        }
        let is_point = matches!(self.features.first().map(|f| &f.0), Some(Geom::Point(_)));
        let shp_type: i32 = if is_point { 1 } else { 3 };
        // isi record
        let mut recs: Vec<Vec<u8>> = Vec::new();
        let mut bb = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for (g, _) in &self.features {
            let mut r = Vec::new();
            match g {
                Geom::Point(p) => {
                    anyhow::ensure!(is_point, "campuran tipe geometri");
                    r.extend(1i32.to_le_bytes());
                    r.extend(p[0].to_le_bytes());
                    r.extend(p[1].to_le_bytes());
                    bb = [bb[0].min(p[0]), bb[1].min(p[1]), bb[2].max(p[0]), bb[3].max(p[1])];
                }
                Geom::Line(parts) => {
                    anyhow::ensure!(!is_point, "campuran tipe geometri");
                    let pts: Vec<&[f64; 2]> = parts.iter().flatten().collect();
                    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
                    for p in &pts {
                        b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
                    }
                    if pts.is_empty() {
                        b = [0.0; 4];
                    }
                    bb = [bb[0].min(b[0]), bb[1].min(b[1]), bb[2].max(b[2]), bb[3].max(b[3])];
                    r.extend(3i32.to_le_bytes());
                    for v in b {
                        r.extend(v.to_le_bytes());
                    }
                    r.extend((parts.len() as i32).to_le_bytes());
                    r.extend((pts.len() as i32).to_le_bytes());
                    let mut idx = 0i32;
                    for p in parts {
                        r.extend(idx.to_le_bytes());
                        idx += p.len() as i32;
                    }
                    for p in pts {
                        r.extend(p[0].to_le_bytes());
                        r.extend(p[1].to_le_bytes());
                    }
                }
            }
            recs.push(r);
        }
        if self.features.is_empty() {
            bb = [0.0; 4];
        }
        let header = |len_words: i32| -> Vec<u8> {
            let mut h = Vec::with_capacity(100);
            h.extend(9994i32.to_be_bytes());
            h.extend([0u8; 20]);
            h.extend(len_words.to_be_bytes());
            h.extend(1000i32.to_le_bytes());
            h.extend(shp_type.to_le_bytes());
            for v in bb {
                h.extend(v.to_le_bytes());
            }
            h.extend([0u8; 32]); // Z, M range
            h
        };
        let shp_len: usize = 100 + recs.iter().map(|r| 8 + r.len()).sum::<usize>();
        let mut shp = BufWriter::new(File::create(base.with_extension("shp"))?);
        let mut shx = BufWriter::new(File::create(base.with_extension("shx"))?);
        shp.write_all(&header((shp_len / 2) as i32))?;
        shx.write_all(&header(((100 + 8 * recs.len()) / 2) as i32))?;
        let mut off = 100usize;
        for (i, r) in recs.iter().enumerate() {
            shp.write_all(&((i + 1) as i32).to_be_bytes())?;
            shp.write_all(&((r.len() / 2) as i32).to_be_bytes())?;
            shp.write_all(r)?;
            shx.write_all(&((off / 2) as i32).to_be_bytes())?;
            shx.write_all(&((r.len() / 2) as i32).to_be_bytes())?;
            off += 8 + r.len();
        }
        shp.flush()?;
        shx.flush()?;
        self.write_dbf(&base.with_extension("dbf"))?;
        std::fs::write(base.with_extension("prj"), prj_utm(epsg)?)?;
        std::fs::write(base.with_extension("cpg"), "UTF-8")?;
        Ok(())
    }

    fn write_dbf(&self, path: &Path) -> anyhow::Result<()> {
        let mut w = BufWriter::new(File::create(path)?);
        let nf = self.fields.len();
        let rec_len: u16 = 1 + self.fields.iter().map(|f| match f {
            Field::Text(_, l) => *l as u16,
            Field::Num(_, l, _) => *l as u16,
        }).sum::<u16>();
        let hdr_len = 32 + 32 * nf as u16 + 1;
        w.write_all(&[0x03, 126, 12, 18])?; // versi, tanggal (YY-MM-DD)
        w.write_all(&(self.features.len() as u32).to_le_bytes())?;
        w.write_all(&hdr_len.to_le_bytes())?;
        w.write_all(&rec_len.to_le_bytes())?;
        w.write_all(&[0u8; 20])?;
        for f in &self.fields {
            let mut name = [0u8; 11];
            let nb = f.name().as_bytes();
            anyhow::ensure!(nb.len() <= 10, "nama kolom DBF maks 10 karakter: {}", f.name());
            name[..nb.len()].copy_from_slice(nb);
            w.write_all(&name)?;
            let (t, l, d) = match f {
                Field::Text(_, l) => (b'C', *l, 0),
                Field::Num(_, l, d) => (b'N', *l, *d),
            };
            w.write_all(&[t])?;
            w.write_all(&[0u8; 4])?;
            w.write_all(&[l, d])?;
            w.write_all(&[0u8; 14])?;
        }
        w.write_all(&[0x0D])?;
        for (_, vals) in &self.features {
            w.write_all(b" ")?;
            for (f, v) in self.fields.iter().zip(vals) {
                let s = match (f, v) {
                    (Field::Text(_, l), Val::T(s)) => {
                        let mut b: Vec<u8> = s.as_bytes().iter().take(*l as usize).cloned().collect();
                        b.resize(*l as usize, b' ');
                        b
                    }
                    (Field::Num(_, l, d), Val::N(x)) => {
                        let txt = match x {
                            Some(x) => format!("{:>w$.p$}", x, w = *l as usize, p = *d as usize),
                            None => " ".repeat(*l as usize),
                        };
                        anyhow::ensure!(txt.len() == *l as usize, "nilai terlalu lebar untuk {}: {txt}", f.name());
                        txt.into_bytes()
                    }
                    _ => anyhow::bail!("tipe atribut tidak cocok untuk {}", f.name()),
                };
                w.write_all(&s)?;
            }
        }
        w.write_all(&[0x1A])?;
        w.flush()?;
        Ok(())
    }
}

/// WKT ESRI untuk WGS 84 / UTM (EPSG 326xx utara, 327xx selatan).
pub fn prj_utm(epsg: u32) -> anyhow::Result<String> {
    let (zone, south) = match epsg {
        32601..=32660 => (epsg - 32600, false),
        32701..=32760 => (epsg - 32700, true),
        _ => anyhow::bail!("EPSG {epsg} bukan UTM WGS84"),
    };
    let cm = -183.0 + 6.0 * zone as f64;
    Ok(format!(
        "PROJCS[\"WGS_1984_UTM_Zone_{zone}{h}\",GEOGCS[\"GCS_WGS_1984\",DATUM[\"D_WGS_1984\",SPHEROID[\"WGS_1984\",6378137.0,298.257223563]],PRIMEM[\"Greenwich\",0.0],UNIT[\"Degree\",0.0174532925199433]],PROJECTION[\"Transverse_Mercator\"],PARAMETER[\"False_Easting\",500000.0],PARAMETER[\"False_Northing\",{fn_}],PARAMETER[\"Central_Meridian\",{cm}],PARAMETER[\"Scale_Factor\",0.9996],PARAMETER[\"Latitude_Of_Origin\",0.0],UNIT[\"Meter\",1.0]]",
        h = if south { "S" } else { "N" },
        fn_ = if south { "10000000.0" } else { "0.0" },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn write_read_sizes() {
        let dir = std::env::temp_dir().join("shp_test_shoreline");
        let mut l = Layer::new(vec![Field::Text("DATE_".into(), 10), Field::Num("UNCY".into(), 8, 2)]);
        l.push(Geom::Line(vec![vec![[0.0, 0.0], [10.0, 5.0]], vec![[20.0, 0.0], [30.0, 1.0], [40.0, 2.0]]]), vec!["07/28/2018".into(), 11.2.into()]);
        l.push(Geom::Line(vec![vec![[1.0, 1.0], [2.0, 2.0]]]), vec!["01/01/2019".into(), Val::N(None)]);
        let base = dir.join("uji");
        l.write(&base, 32749).unwrap();
        let shp = std::fs::read(base.with_extension("shp")).unwrap();
        let len_words = i32::from_be_bytes(shp[24..28].try_into().unwrap()) as usize;
        assert_eq!(len_words * 2, shp.len());
        let shx = std::fs::read(base.with_extension("shx")).unwrap();
        assert_eq!(shx.len(), 100 + 16);
        let dbf = std::fs::read(base.with_extension("dbf")).unwrap();
        let n = u32::from_le_bytes(dbf[4..8].try_into().unwrap());
        assert_eq!(n, 2);
        let hl = u16::from_le_bytes(dbf[8..10].try_into().unwrap()) as usize;
        let rl = u16::from_le_bytes(dbf[10..12].try_into().unwrap()) as usize;
        assert_eq!(dbf.len(), hl + 2 * rl + 1);
    }
}

/// Baca shapefile PolyLine/Point sederhana + DBF (untuk membaca hasil DSAS).
/// Mengembalikan (titik-titik tiap fitur, atribut tiap fitur sebagai teks).
pub fn read(base: &Path) -> anyhow::Result<(Vec<Vec<[f64; 2]>>, Vec<std::collections::BTreeMap<String, String>>)> {
    let shp = std::fs::read(base.with_extension("shp"))?;
    anyhow::ensure!(shp.len() >= 100 && i32::from_be_bytes(shp[0..4].try_into()?) == 9994, "bukan file .shp");
    let mut geoms = Vec::new();
    let mut off = 100usize;
    while off + 8 <= shp.len() {
        let len = i32::from_be_bytes(shp[off + 4..off + 8].try_into()?) as usize * 2;
        let rec = &shp[off + 8..(off + 8 + len).min(shp.len())];
        let t = i32::from_le_bytes(rec[0..4].try_into()?);
        let rd = |i: usize| -> f64 { f64::from_le_bytes(rec[i..i + 8].try_into().unwrap()) };
        let pts = match t {
            1 | 11 | 21 => vec![[rd(4), rd(12)]],
            3 | 13 | 23 | 5 | 15 | 25 => {
                let np = i32::from_le_bytes(rec[40..44].try_into()?) as usize;
                let nparts = i32::from_le_bytes(rec[36..40].try_into()?) as usize;
                let base = 44 + 4 * nparts;
                (0..np).map(|k| [rd(base + 16 * k), rd(base + 16 * k + 8)]).collect()
            }
            _ => Vec::new(),
        };
        geoms.push(pts);
        off += 8 + len;
    }
    let dbf = std::fs::read(base.with_extension("dbf"))?;
    let n = u32::from_le_bytes(dbf[4..8].try_into()?) as usize;
    let hl = u16::from_le_bytes(dbf[8..10].try_into()?) as usize;
    let rl = u16::from_le_bytes(dbf[10..12].try_into()?) as usize;
    let mut fields = Vec::new();
    let mut p = 32;
    while p + 32 <= hl && dbf[p] != 0x0D {
        let name = String::from_utf8_lossy(&dbf[p..p + 11]).trim_end_matches('\0').trim().to_string();
        fields.push((name, dbf[p + 16] as usize));
        p += 32;
    }
    let mut attrs = Vec::new();
    for r in 0..n {
        let mut o = hl + r * rl + 1;
        let mut m = std::collections::BTreeMap::new();
        for (name, w) in &fields {
            let end = (o + w).min(dbf.len());
            m.insert(name.clone(), String::from_utf8_lossy(&dbf[o.min(end)..end]).trim().to_string());
            o += w;
        }
        attrs.push(m);
    }
    Ok((geoms, attrs))
}

#[cfg(test)]
mod read_tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let dir = std::env::temp_dir().join("shp_rt_shoreline");
        let mut l = Layer::new(vec![Field::Num("TransectID".into(), 8, 0), Field::Num("LRR".into(), 10, 3)]);
        l.push(Geom::Line(vec![vec![[1.0, 2.0], [3.0, 4.0]]]), vec![7i64.into(), (-1.25).into()]);
        l.write(&dir.join("rt"), 32749).unwrap();
        let (g, a) = read(&dir.join("rt")).unwrap();
        assert_eq!(g[0], vec![[1.0, 2.0], [3.0, 4.0]]);
        assert_eq!(a[0]["TransectID"], "7");
        assert_eq!(a[0]["LRR"], "-1.250");
    }
}
