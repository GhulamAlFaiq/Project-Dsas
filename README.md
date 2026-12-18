# shoreline-acq – pengambilan data garis pantai

Aplikasi untuk memangkas pekerjaan berulang dalam penyiapan data prediksi garis pantai
(DSAS, Sentinel-2): data pasut, rata-rata tahunan, katalog citra bebas awan di AOI,
pasut saat akuisisi, lalu NDWI + Otsu. Inti Rust, tampilan desktop Tauri (Windows),
dan server MCP agar Claude Code/Desktop bisa menjalankan dan menjelaskannya.

Hanya memakai sumber **gratis/publik**. Tidak ada API berbayar atau API key.

## Alur

| Langkah | Perintah CLI | Tabel keluaran (`output/tabel/*.csv` + Excel) |
|---|---|---|
| 1. Pasut jam-jaman | `shoreline-acq tide` | `01_pasut_jam` |
| 2. Rata-rata tahunan (acuan MSL per tahun) | `shoreline-acq annual` | `02_rata_tahunan` |
| 3. Katalog Sentinel-2 L2A + awan **di dalam AOI** (band SCL) | `shoreline-acq catalog` | `03_citra_lolos_sortir`, `03a_katalog_semua` |
| 4. Pasut saat akuisisi vs rata-rata tahunan | `shoreline-acq compare` | `04_pasut_saat_akuisisi` |
| Persetujuan user | `shoreline-acq approve --ids a,b` / `--all` | `state/approved.json` |
| 5. NDWI + Otsu, simpan GeoTIFF potongan AOI | `shoreline-acq water` | `05_ndwi_otsu`, `output/citra/<id>/` |
| Ekspor laporan | `shoreline-acq export` | `laporan_<proyek>.xlsx` + `00_log_sumber_parameter.csv` |

`shoreline-acq run` = langkah 1–4 + ekspor. Semua perintah memakai `-c <file.toml>`
(default `shoreline.toml` di folder saat ini).

Alat bantu pasut: `shoreline-acq analyse obs.csv -o konstanta.json` (analisis harmonik
kuadrat terkecil dari observasi) dan `shoreline-acq predict konstanta.json --start ... --hours ...`.

## Konfigurasi (dipakai untuk area/stasiun lain)

Lihat `projects/rembang/shoreline.toml`. Yang bisa diatur:
- **AOI**: GeoJSON (Polygon/MultiPolygon, EPSG:4326) atau bbox.
- **Rentang tahun**, zona waktu tampilan (WIB = UTC+7).
- **Batas awan AOI** (`max_cloud_aoi_pct`, mis. 10 atau 5), kelas SCL yang dianggap awan.
- **Penyedia pasut** (`[tide.provider] type = ...`):
  - `srgi_prediksi` – prediksi SRGI BIG per stasiun lewat tautan unduh Prediksi publik (tanpa login), per 30 hari, jeda antar permintaan, cache.
  - `file` – CSV/TXT atau **folder** CSV (mis. unduhan manual SRGI, data resmi BIG). Atur zona waktu file (UTC/WIB) dan satuan; celah tanggal dilaporkan.
  - `ioc` – IOC Sea Level Monitoring (observasi publik).
  - `uhslc` – UHSLC hourly via ERDDAP (observasi publik).
  - `harmonic` – prediksi dari konstanta harmonik JSON (model global EOT20 via `tools/eot20_point.py`, hasil `analyse`, atau literatur).
- **AOI khusus NDWI** (opsional): `[water] aoi_geojson = "..."`; kosong = pakai `[aoi]`. Langkah 3 tetap memakai `[aoi]`.
- **Pembanding pasut** (opsional): `[tide.comparison]` dengan tipe penyedia yang sama, mis. EOT20 → tabel `01b_banding_pasut` dan kolom pembanding di tabel 02 dan 04.
- **Katalog**: `stac_api` (Earth Search: `https://earth-search.aws.element84.com/v1`, koleksi `sentinel-2-l2a`) atau `s3_static` (membaca item STAC langsung dari bucket publik `sentinel-cogs` di AWS, tanpa API).

Keputusan sumber pasut untuk Rembang dan hasil risetnya: [docs/pasut.md](docs/pasut.md).

## Waktu: UTC vs WIB
Waktu akuisisi Sentinel-2 dari metadata STAC selalu **UTC** (Rembang ±02:50–03:10 UTC = 09:50–10:10 WIB).
Seri pasut disimpan dalam UTC; file input diberi `utc_offset_hours` sesuai isinya. Tabel menampilkan keduanya.

## Membangun
```bash
cargo build --release            # CLI + server MCP (target/release/shoreline-acq, shoreline-mcp)
cargo test
# Desktop (Windows: butuh WebView2, sudah ada di Windows 10/11)
cargo install tauri-cli --version "^2" --locked
cd apps/desktop/src-tauri && cargo tauri build   # installer .msi / .exe
```

## Server MCP
Lihat [docs/mcp.md](docs/mcp.md). Tools: `explain_workflow`, `show_config`, `run_step`,
`show_table`, `approve_images` (hanya atas persetujuan user), `run_water`.

## Keamanan dependensi
`cargo audit` (RustSec) dan `cargo deny check` (lisensi, sumber, advisori) dijalankan;
konfigurasi di `deny.toml`. Lihat [docs/keamanan.md](docs/keamanan.md).

## Pengolahan final (langkah 5–9)

`shoreline-acq final` menjalankan rangkaian select → NDWI+Otsu → garis pantai (shapefile siap DSAS)
→ transek + NSM/EPR/LRR/WLR → hindcast → prediksi Kalman → ekspor Excel. Lihat
[docs/pengolahan_final.md](docs/pengolahan_final.md) untuk metode dan
[docs/hasil_rembang.md](docs/hasil_rembang.md) untuk hasil Rembang.

### Windows

CLI dan server MCP bisa dikompilasi silang dari Linux:
`cargo build --release --target x86_64-pc-windows-gnu -p shoreline-acq -p shoreline-mcp`
(butuh `gcc-mingw-w64-x86-64`). Hasil kompilasi ini **belum pernah dijalankan di Windows**.
Aplikasi desktop Tauri sebaiknya dibangun langsung di Windows (`cargo tauri build`).
