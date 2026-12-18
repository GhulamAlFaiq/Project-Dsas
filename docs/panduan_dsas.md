# Panduan: hasil aplikasi → DSAS → banding kembali

Angka resmi skripsi berasal dari DSAS (USGS Digital Shoreline Analysis System, add-in ArcGIS).
Aplikasi ini menyiapkan input DSAS dan bisa membandingkan hasil DSAS dengan hitungannya sendiri.

## 1. Input untuk DSAS

| File | Isi | Kolom penting |
|---|---|---|
| `output/garis_pantai/garis_pantai_semua.shp` | 10 garis pantai 2017–2026, UTM 49S (EPSG 32749) | `DATE_` (teks MM/DD/YYYY), `UNCY` (m) |
| `output/dsas/baseline.shp` | baseline otomatis (300 m ke arah darat, dihaluskan 1 km) | `BaselineID` |

Langkah umum (nama menu bisa berbeda antara DSAS v5/ArcMap dan v6/ArcGIS Pro, jadi ikuti
manual DSAS versi yang dipakai):

1. Impor kedua shapefile ke file geodatabase. DSAS butuh feature class di geodatabase.
2. Garis pantai: pilih kolom tanggal `DATE_` dan kolom ketidakpastian `UNCY`.
3. Baseline: pakai `baseline.shp`, atau gambar sendiri dan perbaiki bagian yang berlekuk
   di tanjung/muara. Posisi baseline di darat, jadi arah transek ke laut.
4. Transek: jarak 50 m. Pakai panjang transek dan penghalusan yang masuk akal (aplikasi
   memakai 1500 m dan 2500 m). Perpotongan: *seaward*, sama dengan aplikasi.
5. Hitung statistik NSM, EPR, LRR, WLR, dan SCE (kepercayaan 95 %). Untuk prediksi
   10/20 tahun, pakai fitur *forecast* DSAS (Kalman).
6. Ekspor transek beserta tabel lajunya ke shapefile, misalnya `dsas_rates.shp`.

## 2. Banding dengan aplikasi

```
cd projects/rembang
../../target/release/shoreline-acq banding-dsas path/ke/dsas_rates.shp --jarak-maks 30
../../target/release/shoreline-acq export
```

Transek DSAS dicocokkan dengan transek aplikasi lewat titik awal terdekat (≤ 30 m).
Hasilnya masuk ke tabel `11_banding_dsas` (bias, RMSE, korelasi per statistik) dan
`11a_banding_dsas_transek` (per transek), serta ke file Excel.

Uji mandiri: shapefile transek aplikasi sendiri dimasukkan sebagai "DSAS". Hasilnya
1283 pasangan, bias 0, r = 1,000. Uji ini hanya membuktikan pencocokan dan pembacaan
berjalan benar. Uji dengan file DSAS asli belum dilakukan.
