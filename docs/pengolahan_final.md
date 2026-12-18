# Pengolahan final (langkah 5–9): dari citra terpilih sampai prediksi garis pantai

Branch `claude/pengolahan-final`. Perintah satu kali jalan:

```
cd projects/rembang
../../target/release/shoreline-acq final      # select -> water -> shoreline -> dsas -> export
```

Atau per langkah: `select`, `water`, `shoreline`, `dsas`, `export`.

## Diagram alir dan padanan perintah

| Tahap diagram alir | Perintah | Keluaran utama |
|---|---|---|
| Data pasut (SRGI prediksi utama, EOT20 pembanding) | `tide` | tabel 01, 01b |
| Rata-rata tahunan sebagai acuan MSL | `annual` | tabel 02 |
| Sentinel-2 L2A 2017–2026, awan < 10 % (opsi < 5 %) di AOI | `catalog` | tabel 03, 03a |
| Pasut saat akuisisi vs rata-rata tahunan | `compare` | tabel 04 |
| Satu citra per tahun, paling dekat MSL | `select` | tabel 05a, `state/approved.json` |
| NDWI (McFeeters) + ambang Otsu | `water` | tabel 05, `citra/<id>/*.tif` |
| Garis pantai per tahun (tanggal + ketidakpastian) | `shoreline` | tabel 06, `garis_pantai/garis_pantai_semua.shp` |
| Baseline + transek 50 m | `dsas` | `dsas/baseline.shp`, `dsas/transek_laju.shp` |
| NSM, EPR, LRR (+WLR, SCE) | `dsas` | tabel 07, 07a, 08, 08a, 08b |
| Hindcast: latih 2017–2023, uji 2024–2026 (RMSE) | `dsas` | tabel 09, 09a |
| Prediksi 2036 & 2046 (Kalman ala DSAS) | `dsas` | tabel 10, 10a, `dsas/prediksi_2036.shp`, `dsas/prediksi_2046.shp` |
| Tabel Bab IV | `export` | `laporan_<proyek>.xlsx` (semua tabel), CSV di `tabel/` |

## Aturan yang dipakai

**Pemilihan citra per tahun (`select`).** Dari citra yang lolos sortir awan AOI,
pertama diambil yang jatuh di bulan pilihan `prefer_months` (bawaan Juni–November,
kemarau/musim timur). Tujuannya agar musim setiap tahun sama. Alasannya: citra Maret 2026
(musim hujan) menggeser garis pantai 100–200 m ke laut di bagian barat, kemungkinan karena
air dekat pantai yang keruh terbaca sebagai darat. Kalau suatu tahun tidak punya kandidat
di bulan itu, dipakai semua bulan. Lalu dipilih yang |pasut − rata-rata tahunan| paling kecil. Citra lain yang selisihnya
masih dalam `tide_tolerance_m` (bawaan 0,05 m) dari yang terbaik ikut dipertimbangkan,
lalu dipilih yang awannya paling sedikit. Alasan tiap tahun ditulis di tabel 05a.
Tabel itu juga mencatat apakah citra memenuhi opsi ketat awan < 5 %.

**Garis pantai (`shoreline`).**
1. Laut = komponen air terhubung yang menyentuh sisi laut (`sea_side = "north"` untuk
   Rembang). Komponen ini diambil setelah bukaan morfologi radius `open_radius_px` (1 piksel),
   sehingga tambak dan kolam yang hanya tersambung lewat kanal selebar ≤ 2 piksel tidak ikut
   dihitung sebagai laut.
2. Penutupan morfologi radius `close_radius_px` (2 piksel) menghapus tonjolan darat sempit
   seperti dermaga dan jeti (lebar ≤ 40 m). Garis tertutup (pulau lepas pantai, tambak yang
   terkurung) dibuang (`drop_closed_loops`).
3. SCL Sen2Cor sering menandai jalur buih/pasir terang di garis pantai sebagai awan (kelas 8).
   Pada citra 2017-10-01, jalur selebar ±4 piksel itu memutus hampir seluruh garis pantai timur.
   Karena itu, "awan" yang lebarnya ≤ 2×`cloud_strip_px` (6 piksel) diklasifikasi ulang dengan
   ambang Otsu. Hanya gumpalan awan yang lebih besar yang tetap memutus garis.
4. Daratan atau awan kecil di tengah laut (< `min_island_px` = 50 piksel ≈ 0,5 ha) dianggap laut.
5. Garis pantai = kontur NDWI pada nilai ambang Otsu (marching squares). Posisinya
   subpiksel karena diinterpolasi dari nilai NDWI asli. Garis diputus di awan/nodata,
   disederhanakan dengan Douglas–Peucker 0,5 m, dan segmen < `min_line_m` (300 m) dibuang.
6. Ketidakpastian per garis (kolom `UNCY`) = √(piksel² + koregistrasi² + (|Δpasut| / tan β)²).
   Bawaannya piksel 10 m dan koregistrasi 5 m. Suku pasut hanya dipakai bila `beach_slope`
   diisi, karena kemiringan pantai Rembang belum diukur.
7. `garis_pantai_semua.shp` (UTM 49S, EPSG 32749) bisa langsung dipakai DSAS. Kolomnya:
   `DATE_` (MM/DD/YYYY), `UNCY` (m), `TAHUN`, `ID_CITRA`, `PASUT_M`, `SLSH_MSL`.

**Baseline dan transek (`dsas`).** Acuan baseline adalah garis pantai dengan segmen paling
sedikit di antara garis yang panjangnya ≥ 90 % median. Acuan bisa dipaksa dengan
`baseline_reference_year`. Garis itu dihaluskan dengan rata-rata bergerak `baseline_smooth_m`
(1000 m), lalu digeser `baseline_offset_m` (300 m) ke arah darat. Sisi laut ditentukan dari
masker air citra acuan. Transek dibuat setiap `transect_spacing_m` (50 m), panjangnya
`transect_length_m` (1500 m) ke arah laut. Arah transek dihaluskan lagi sepanjang
`transect_smooth_m` (2500 m). Transek yang masih bersilangan dengan transek lain (biasanya
di tanjung atau dermaga) ditandai `SILANG = ya` dan tidak dipakai di ringkasan, hindcast,
maupun prediksi. Perpotongan yang dipakai adalah yang paling ke laut
(`intersection = "seaward"`), sama dengan pilihan di DSAS.

**Statistik (definisi DSAS v5).**
- SCE: jarak terjauh − terdekat.
- NSM: jarak garis termuda − jarak garis tertua.
- EPR = NSM / selang waktu; ECI = √(u₁² + u₂²) / selang waktu.
- LRR: kemiringan regresi kuadrat terkecil. Disertai LR2, LSE, dan LCI (selang kepercayaan
  dari distribusi t, df = n − 2).
- WLR: regresi berbobot 1/UNCY², disertai WR2, WSE, dan WCI.

Nilai positif = akresi, negatif = abrasi. Kelas laju (±1, ±2 m/tahun) hanya kelas bantu.

**Hindcast.** Untuk tiap transek, LRR dan Kalman dilatih dengan garis pantai 2017–2023,
lalu memprediksi posisi pada tanggal citra 2024, 2025, dan 2026. Tabel 09 memuat RMSE, MAE,
dan bias per tahun uji dan total, serta persentase observasi yang jatuh di dalam selang 95 % Kalman.

**Prediksi (Kalman).** Model posisi–laju (kecepatan konstan dengan percepatan acak). Laju
awal diambil dari LRR, derau pengamatan R = UNCY², dan derau proses `kalman_q` (0,5 m²/th³).
Model ini mengikuti ide Long & Plant (2012) yang dipakai fitur *forecast* DSAS v5, tetapi
**bukan salinan kode DSAS**, sehingga angkanya bisa berbeda. Prediksi dibuat untuk tanggal
yang sama dengan garis pantai terakhir pada tahun 2036 dan 2046. Hasilnya ditulis ke tabel 10
dan ke shapefile `prediksi_YYYY.shp` (garis prediksi beserta batas darat/laut ±95 %).

## Batas dan hal yang perlu dicek

- Angka resmi skripsi tetap dari DSAS. Tabel aplikasi ini adalah pembanding/validasi.
  Shapefile `garis_pantai_semua.shp` dan `baseline.shp` bisa dimasukkan langsung ke DSAS.
- Baseline otomatis bisa berlekuk di tanjung atau muara. Periksa di GIS, dan bila perlu
  gambar ulang baseline di DSAS.
- Muara sungai yang lebar (> 2 piksel) ikut terbaca sebagai laut, sehingga transek di
  muara perlu dicek dan, bila perlu, dibuang.
- Ketidakpastian koregistrasi 5 m adalah asumsi (registrasi multi-temporal Sentinel-2
  biasanya < 0,3 piksel). Ganti bila ada nilai sendiri.
