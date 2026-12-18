//! Pembaca Cloud-Optimized GeoTIFF lewat HTTP Range: hanya ubin (tile) yang
//! memotong jendela AOI yang diunduh, pada tingkat overview yang dipilih.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};

use tiff::decoder::{Decoder, DecodingResult, Limits};

use crate::http;

const BLOCK: u64 = 512 * 1024;

/// Read + Seek di atas HTTP Range dengan cache blok.
pub struct HttpReader {
    url: String,
    pos: u64,
    len: u64,
    cache: HashMap<u64, Vec<u8>>,
    pub bytes_fetched: u64,
}

impl HttpReader {
    pub fn open(url: &str) -> anyhow::Result<Self> {
        let resp = http::agent().head(url).call()?;
        let len: u64 = resp
            .header("Content-Length")
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| anyhow::anyhow!("Content-Length tidak ada: {url}"))?;
        Ok(HttpReader { url: url.into(), pos: 0, len, cache: HashMap::new(), bytes_fetched: 0 })
    }
    fn block(&mut self, idx: u64) -> std::io::Result<&Vec<u8>> {
        if !self.cache.contains_key(&idx) {
            let start = idx * BLOCK;
            let n = BLOCK.min(self.len.saturating_sub(start));
            let data = http::get_range(&self.url, start, n).map_err(std::io::Error::other)?;
            self.bytes_fetched += data.len() as u64;
            if self.cache.len() > 256 {
                self.cache.clear();
            }
            self.cache.insert(idx, data);
        }
        Ok(&self.cache[&idx])
    }
}

impl Read for HttpReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.len || buf.is_empty() {
            return Ok(0);
        }
        let idx = self.pos / BLOCK;
        let off = (self.pos % BLOCK) as usize;
        let pos = self.pos;
        let blk = self.block(idx)?;
        let n = (blk.len() - off).min(buf.len());
        buf[..n].copy_from_slice(&blk[off..off + n]);
        self.pos = pos + n as u64;
        Ok(n)
    }
}

impl Seek for HttpReader {
    fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
        let np = match p {
            SeekFrom::Start(s) => s as i64,
            SeekFrom::End(e) => self.len as i64 + e,
            SeekFrom::Current(c) => self.pos as i64 + c,
        };
        if np < 0 {
            return Err(std::io::Error::other("seek negatif"));
        }
        self.pos = np as u64;
        Ok(self.pos)
    }
}

/// Jendela raster hasil baca (satu band), dalam koordinat proyeksi item.
#[derive(Debug, Clone)]
pub struct Window {
    pub width: usize,
    pub height: usize,
    /// koordinat kiri-atas jendela (sudut piksel)
    pub x0: f64,
    pub y0: f64,
    pub pixel: f64,
    pub data: Vec<f32>,
    pub nodata: Option<f32>,
    pub bytes_fetched: u64,
}

impl Window {
    pub fn get(&self, col: usize, row: usize) -> f32 {
        self.data[row * self.width + col]
    }
    /// Pusat piksel (x, y)
    pub fn center(&self, col: usize, row: usize) -> (f64, f64) {
        (self.x0 + (col as f64 + 0.5) * self.pixel, self.y0 - (row as f64 + 0.5) * self.pixel)
    }
}

/// Baca jendela [xmin,ymin,xmax,ymax] (koordinat proyeksi) dari COG.
/// `transform` = proj:transform resolusi penuh [a, b, c, d, e, f] (GDAL order: px, 0, x0, 0, -py, y0).
pub fn read_window(
    url: &str,
    transform: [f64; 6],
    full_size: (u32, u32),
    overview: usize,
    bounds: [f64; 4],
    nodata: Option<f32>,
) -> anyhow::Result<Window> {
    let reader = HttpReader::open(url)?;
    let mut dec = Decoder::new(reader)?.with_limits(Limits::unlimited());
    // pilih overview
    let mut level = 0;
    while level < overview && dec.more_images() {
        dec.next_image()?;
        level += 1;
    }
    let (w, h) = dec.dimensions()?;
    let scale = full_size.0 as f64 / w as f64;
    let px = transform[0] * scale;
    let (ox, oy) = (transform[2], transform[5]);
    let c0 = (((bounds[0] - ox) / px).floor().max(0.0) as usize).min(w as usize);
    let c1 = (((bounds[2] - ox) / px).ceil().max(0.0) as usize).min(w as usize);
    let r0 = (((oy - bounds[3]) / px).floor().max(0.0) as usize).min(h as usize);
    let r1 = (((oy - bounds[1]) / px).ceil().max(0.0) as usize).min(h as usize);
    anyhow::ensure!(c1 > c0 && r1 > r0, "jendela di luar citra");
    let (ww, wh) = (c1 - c0, r1 - r0);
    let mut out = vec![nodata.unwrap_or(f32::NAN); ww * wh];
    let (tw, th) = dec.chunk_dimensions();
    let (tw, th) = (tw as usize, th as usize);
    let tiles_across = (w as usize).div_ceil(tw);
    for tr in r0 / th..=(r1 - 1) / th {
        for tc in c0 / tw..=(c1 - 1) / tw {
            let idx = (tr * tiles_across + tc) as u32;
            let (dw, dh) = dec.chunk_data_dimensions(idx);
            let chunk = dec.read_chunk(idx)?;
            let vals: Vec<f32> = match chunk {
                DecodingResult::U8(v) => v.into_iter().map(|x| x as f32).collect(),
                DecodingResult::U16(v) => v.into_iter().map(|x| x as f32).collect(),
                DecodingResult::I16(v) => v.into_iter().map(|x| x as f32).collect(),
                DecodingResult::F32(v) => v,
                _ => anyhow::bail!("tipe data COG belum didukung"),
            };
            // ukuran baris di buffer chunk = lebar data chunk (tiff crate memotong ubin tepi)
            let stride = vals.len() / (dh as usize).max(1);
            for rr in 0..dh as usize {
                let gr = tr * th + rr;
                if gr < r0 || gr >= r1 {
                    continue;
                }
                for cc in 0..dw as usize {
                    let gc = tc * tw + cc;
                    if gc < c0 || gc >= c1 {
                        continue;
                    }
                    out[(gr - r0) * ww + (gc - c0)] = vals[rr * stride + cc];
                }
            }
        }
    }
    let fetched = dec.inner().bytes_fetched;
    Ok(Window {
        width: ww,
        height: wh,
        x0: ox + c0 as f64 * px,
        y0: oy - r0 as f64 * px,
        pixel: px,
        data: out,
        nodata,
        bytes_fetched: fetched,
    })
}
