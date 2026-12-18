# Pemeriksaan keamanan dependensi (18 Desember 2026)

## Alat
| Alat | Asal | Dipakai untuk |
|---|---|---|
| `cargo audit` 0.x | RustSec (resmi Rust) | Advisori keamanan crate di `Cargo.lock` |
| `cargo deny` | EmbarkStudios | Advisori, lisensi, sumber registri, duplikat |
| `pip-audit` | PyPA | Paket Python alat bantu (`tools/`, validasi) |
| **NVIDIA SkillSpector** 2.14.0 | NVIDIA (github.com/NVIDIA/skillspector, Apache-2.0, dari PyPI) | Pemindai skill/plugin/MCP agen AI. Ada dan dipakai dalam mode statis `--no-llm` (tanpa API berbayar). Catatan: alat ini untuk skill/MCP, bukan untuk crate/npm; untuk crate tetap memakai cargo-audit/deny. |

## Hasil
- `cargo audit` (456 crate termasuk Tauri): **0 kerentanan**. 2 peringatan *unmaintained* (bukan kerentanan):
  - `chrono` (RUSTSEC-2026-0543) – dipakai luas; kandidat migrasi: `jiff`. Diabaikan sementara di `deny.toml` dengan alasan tertulis.
  - `rustls-pemfile` (RUSTSEC-2025-0134) – dependensi tidak langsung dari `ureq` 2.
- `cargo deny check`: advisories ok, bans ok, licenses ok (MIT/Apache/BSD/ISC/Zlib/MPL/Unicode), sources ok (hanya crates.io).
- `pip-audit` (pyTMD 3.1.0, h5py, numpy; SkillSpector dan dependensinya): **No known vulnerabilities found**.
- SkillSpector pada `crates/shoreline-mcp`: skor **0/100, severity LOW, rekomendasi SAFE**, "No security issues detected".

## Crate langsung
serde, serde_json, anyhow, thiserror, csv, rust_xlsxwriter, tiff, chrono, toml, ureq 2 (rustls + sertifikat sistem), flate2, clap, tauri 2, tauri-plugin-dialog 2. Semua dari crates.io, pemelihara mapan, lisensi permisif.

Frontend desktop: HTML/JS polos tanpa paket npm (tidak ada `node_modules`).

## Cara mengulang
```bash
cargo install cargo-audit cargo-deny --locked
cargo audit && cargo deny check
```
