# Hasil pengolahan final: Kabupaten Rembang 2017–2026 (versi aplikasi)

Dijalankan 18-12-2026 di branch `claude/pengolahan-final`. Semua angka di bawah ini dari
`projects/rembang/output/laporan_Rembang_2017_2026.xlsx`. **Ini hasil pembanding/validasi.
Angka resmi skripsi tetap dari DSAS**: masukkan `output/garis_pantai/garis_pantai_semua.shp`
(dan bila mau `output/dsas/baseline.shp`) ke DSAS.

## 1. Citra terpilih (tabel 05a)

Satu citra per tahun. Kriterianya berurutan: bulan Jun–Nov (musim sama), pasut terdekat
dengan rata-rata tahunan (SRGI prediksi, MSL), lalu awan AOI terkecil.

| Tahun | Tanggal | Awan AOI % | Pasut − rata tahunan (m) |
|---|---|---|---|
| 2017 | 01-10-2017 | 5,29 | −0,077 |
| 2018 | 11-10-2018 | 2,72 | −0,080 |
| 2019 | 11-09-2019 | 1,09 | +0,108 |
| 2020 | 26-08-2020 | 0,40 | +0,142 |
| 2021 | 05-10-2021 | 0,02 | +0,028 |
| 2022 | 15-09-2022 | 0,59 | +0,054 |
| 2023 | 10-09-2023 | 0,00 | +0,002 |
| 2024 | 14-09-2024 | 0,37 | +0,045 |
| 2025 | 15-08-2025 | 0,63 | +0,239 |
| 2026 | 14-09-2026 | 3,98 | +0,103 |

Semua citra diakuisisi sekitar 10.00 WIB. 2025 punya selisih pasut terbesar (+0,24 m): tidak
ada citra musim kemarau yang lebih dekat MSL tahun itu. Bias hindcast 2025 (−9 m, garis pantai
teramati lebih ke darat) cocok dengan muka air yang lebih tinggi.

## 2. Garis pantai (tabel 06)

Ada 10 garis pantai dengan panjang 63–90 km per tahun (garis pantai AOI ±72 km; segmen
terputus oleh awan). Ketidakpastian per garis = 11,18 m (piksel 10 m ⊕ koregistrasi 5 m).

## 3. Laju perubahan (tabel 07, 08, 08b)

Baseline 71,7 km, 1434 transek setiap 50 m. 151 transek bersilangan dikeluarkan, sehingga
1283 transek dipakai.

| Statistik | Rata-rata | Min | Maks |
|---|---|---|---|
| NSM (m) | +10,8 | −166,6 | +335,5 |
| EPR (m/th) | +1,19 | −18,6 | +37,5 |
| LRR (m/th) | +1,04 | −13,6 | +32,7 |

- 62 % transek LRR negatif (abrasi), 38 % positif (akresi).
- LRR signifikan 95 %: abrasi di 344 transek, akresi di 176 transek.
- Abrasi > 1 m/th terjadi di 405 transek (±20 km pantai).
- Rata-rata positif ditarik oleh akresi besar di beberapa titik: Kaliori (±111,25° BT, ±25 m/th,
  R² ≈ 0,8) dan sekitar 111,39° BT. Lihat tabel 08c. Di Kaliori, citra 2026 memperlihatkan jalur
  bukan-air baru di depan tambak (dugaan mangrove/sedimentasi). Perlu cek visual atau lapangan.

## 4. Hindcast (tabel 09): latih 2017–2023, uji 2024–2026

| Tahun uji | RMSE LRR (m) | RMSE Kalman (m) | MedAE Kalman (m) | Obs. dalam selang 95 % |
|---|---|---|---|---|
| 2024 | 17,6 | 17,4 | 4,6 | 92,8 % |
| 2025 | 24,7 | 24,9 | 6,6 | 88,7 % |
| 2026 | 27,8 | 27,5 | 6,3 | 89,1 % |
| Semua | 23,8 | 23,7 | 5,8 | 90,2 % |

RMSE didominasi pencilan (muara, dermaga, tambak). Median galat sekitar 6 m, masih di bawah
satu piksel.

## 5. Prediksi (tabel 10, 10a)

| Tahun | Perubahan rata-rata vs 2026 (m) | % transek mundur | Luas abrasi (ha) | Luas akresi (ha) | sd rata-rata (m) |
|---|---|---|---|---|---|
| 2036 | +8,8 | 63,9 | 58,4 | 112,1 | 25,7 |
| 2046 | +20,9 | 62,4 | 108,8 | 236,7 | 53,6 |

Garis prediksi beserta batas ±95 % ada di `output/dsas/prediksi_2036.shp` dan `prediksi_2046.shp`.

## Yang belum diperiksa / batasan

- Hasil belum dibandingkan dengan DSAS asli (ArcGIS tidak tersedia di sini). Kalman di
  aplikasi ini mengikuti ide yang sama, tetapi bukan kode DSAS.
- Baseline dan transek otomatis belum diperiksa manual di GIS. Lihat juga `output/pratinjau/*.jpg`.
- Kemiringan pantai belum diketahui, jadi efek pasut belum masuk ke ketidakpastian.
- Jalur awan SCL di garis pantai diklasifikasi ulang (lihat `docs/pengolahan_final.md`).
  Ini keputusan metode yang perlu disebut di Bab III.
