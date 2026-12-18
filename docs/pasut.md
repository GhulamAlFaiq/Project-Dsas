# Sumber data pasut: riset dan keputusan

Diperiksa 18 Desember 2026 untuk stasiun **RMBG – Rembang** (SRGI BIG, lat −6,63276, lon 111,548).

## Ringkasan keputusan (Rembang, 2017–2026) – diperbarui 18-12-2026 malam

| Kebutuhan | Sumber dipakai | Alasan |
|---|---|---|
| Seri jam-jaman 2017–2026 di Rembang (**acuan utama**) | **Prediksi SRGI BIG stasiun RMBG** (provider `srgi_prediksi`) | Prediksi resmi BIG untuk stasiun itu sendiri. Diambil lewat tautan unduh "Prediksi" publik di halaman stasiun, **tanpa login**. |
| Pembanding | **Prediksi EOT20** di titik RMBG (provider `harmonic`) | Model global terbuka, independen dari BIG. Tabel `01b_banding_pasut`. |
| Cadangan bila unduhan otomatis ditolak | Folder CSV SRGI yang diunduh manual (provider `file`, `paths = ["folder"]`) | Semua CSV digabung, duplikat dibuang, celah tanggal (termasuk di awal/akhir rentang) dilaporkan. |
| Pembanding observasi | IOC SLSMF Semarang (`sema`) | Lihat di bawah; tidak dipakai sebagai acuan Rembang. |

### Tautan unduh Prediksi SRGI (temuan pengguna, dicek ulang)
Tab "Prediksi Pasut" di `https://srgi.big.go.id/tides/rmbg` punya tautan unduh biasa (GET, tanpa token,
tanpa login):
`https://srgi.big.go.id/tides_data/prediksi/download/series?station=rmbg&start_date=2017-01-01&end_date=2017-01-30&timezone=UTC&datum=MSL&source=harmonic&interval_minutes=1`
- Uji 1 bulan (18-12-2026): HTTP 200, `text/csv`, 43 200 baris per menit (30 hari), −0,660 s/d +0,669 m,
  rata-rata −0,0008 m. Sama dengan file yang diunduh pengguna lewat browser.
- Pilihan "1 Bulan" di situs = 30 hari (tanggal akhir = mulai + 29). Aplikasi memotong 2017-01-01 s/d
  2026-12-31 per 30 hari tanpa celah (122 permintaan), berurutan, jeda 3 detik, cache gzip di
  `output/cache/srgi/`.
- Aturan: aplikasi tidak login, tidak melewati captcha/pembatasan. Jika respons bukan CSV, HTTP
  4xx/5xx, atau berisi halaman login/captcha, proses **berhenti** dan melapor.
- Bagian "Data Prediksi" yang lain (formulir dengan tujuan penggunaan + Syarat & Ketentuan, Non-Standard
  Request) memang meminta login; itu tidak dipakai.
- Uji Januari 2017: SRGI vs EOT20 (jam bulat) RMS selisih 0,030 m, maks 0,078 m, korelasi 0,997.

## Temuan per sumber

### SRGI BIG – halaman `srgi.big.go.id/tides/rmbg`
- "Download Water Level Data: **Tidak tersedia**" untuk RMBG.
- Prakiraan Pasang Surut: kategori *Non-Standard Request*, **harus login**, formulir tujuan penggunaan + persetujuan Syarat & Ketentuan; unduhan web maksimum **3 hari**, lebih dari itu harus menghubungi BIG (srgi@big.go.id / info@big.go.id).
- Aplikasi **tidak** mengotomatiskan login atau formulir. User login sendiri, mengekspor file, lalu aplikasi membacanya (`tide.provider.type = "file"`).
- Ketersediaan data observasi RMBG (dari endpoint publik ketersediaan data yang dipakai halaman itu sendiri, persentase harian rata-rata):

  | Tahun | 2017–2021 | 2022 | 2023 | 2024 | 2025 | 2026 (s.d. Mei) |
  |---|---|---|---|---|---|---|
  | Ketersediaan | **0 %** | 11,7 % | 87,8 % | 95,5 % | 57,9 % | 53,2 % |

  Artinya observasi RMBG baru ada sejak akhir 2022. Untuk 2017–2021 tidak ada observasi; prediksi wajib dipakai.

### IOC Sea Level Station Monitoring Facility
- Tidak ada stasiun Rembang. Terdekat: **Semarang `sema`** (129 km), **Surabaya `sura`** (146 km), Prigi (selatan Jawa, tidak relevan).
- `sema`: sensor `rad`, `prs`, `pr2` (1 menit) tersedia kontinu 2017–2026. Sensor `bat` = tegangan baterai (bukan muka air) – aplikasi mengabaikannya.
- Data mentah tanpa QC, datum = nol sensor. Aplikasi melakukan despike sederhana (median per jam + MAD).

### UHSLC / PSMSL
- Stasiun Indonesia di UHSLC fast delivery: Cilacap, Sibolga, Prigi, dll. Tidak ada di pantai utara Jawa Tengah dekat Rembang. Penyedia UHSLC tetap tersedia untuk area lain.

### Model pasut global
| Model | Akses | Status di aplikasi |
|---|---|---|
| **EOT20** (DGFI-TUM, 2021) | Terbuka tanpa login, SEANOE doi:10.17882/79489 (zip 2,3 GB; `ocean_tides` 1,2 GB) | **Dipakai.** `tools/eot20_point.py` mengekstrak konstanta di satu titik → JSON. |
| FES2014/FES2022 (AVISO) | Perlu registrasi akun AVISO | Tidak dipakai (perlu daftar akun; user boleh mendaftar sendiri lalu ekspor konstanta ke JSON yang sama). |
| TPXO9/10 (OSU) | Perlu registrasi | Tidak dipakai, alasan sama. |
| GOT4.10c (NASA GSFC) | Publik | Belum dicek (host tidak diizinkan di sandbox). |

### Konstanta EOT20 di RMBG (hasil `tools/eot20_point.py`)
K1 43,9 cm; O1 18,9 cm; P1 13,1 cm; M2 7,7 cm; S2 2,8 cm → bilangan Formzahl F = (K1+O1)/(M2+S2) ≈ 6,0 → **tunggal (diurnal)**, sesuai karakter Laut Jawa bagian tengah.

## Validasi prediktor Rust
- Prediksi harmonik Rust (`shoreline-core::tide::harmonic`) dibandingkan dengan pyTMD 3.1.0 (konvensi koreksi nodal FES) untuk 17 konstituen EOT20, 300 jam: selisih maksimum **≤ 0,15 mm** per konstituen.
- Uji sintetis analisis harmonik: konstanta yang diketahui diperoleh kembali dengan residu < 1e-6 m.
- Validasi model EOT20 terhadap observasi IOC Semarang 2020–2021 (17 519 jam, tren linear dibuang):

  | Konstituen | Obs A (cm) | EOT20 A (cm) | Obs g (°) | EOT20 g (°) | Δg (°) |
  |---|---|---|---|---|---|
  | K1 | 21,99 | 22,68 | 247,2 | 250,2 | −3,0 |
  | O1 | 7,23 | 7,07 | 135,5 | 132,3 | 3,2 |
  | P1 | 6,84 | 6,62 | 249,0 | 261,0 | −12,0 |
  | M2 | 10,02 | 9,31 | 59,7 | 49,6 | 10,1 |
  | S2 | 8,10 | 8,06 | 308,1 | 308,9 | −0,8 |
  | N2 | 4,14 | 3,88 | 27,4 | 23,6 | 3,9 |
  | K2 | 3,44 | 2,99 | 343,9 | 339,1 | 4,9 |

  RMS selisih seri obs − EOT20: 0,126 m (komponen pasut saja 0,104 m), korelasi 0,85.
  Residu analisis harmonik observasi sendiri 0,133 m → sebagian besar selisih berasal dari
  derau data mentah IOC dan sinyal non-pasut, bukan dari model. SA/SSA tidak cocok
  (musiman lokal + tren). Kesimpulan: EOT20 layak untuk konstituen pasut utama di pantai
  utara Jawa; akurasi di Rembang sendiri belum bisa diuji tanpa observasi RMBG.
- Data IOC Semarang: tren semu +13,8 cm/tahun (2020–2021) akibat penurunan tanah;
  lompatan datum sensor −3,08 m antara 2022-07 dan 2023-02 (terdeteksi QC otomatis).

## Catatan untuk pertanyaan dosen (MSL per tahun)
- Rata-rata tahunan dari **prediksi** murni ≈ Z0 (≈ 0 terhadap MSL model) setiap tahun; prediksi tidak memuat perubahan muka laut non-pasut (musim, ENSO, tren, penurunan tanah). Yang terlihat berubah antartahun hanyalah tunggang (range) akibat siklus nodal 18,61 tahun.
- Rata-rata tahunan yang bermakna fisik butuh **observasi** (RMBG 2023–2025 dari BIG; atau pembanding IOC Semarang dengan catatan penurunan tanah).
- Konstituen SA/SSA EOT20 memuat siklus musiman rata-rata (dari altimetri), tetapi bukan variasi antartahun.
