# Server MCP shoreline-acq

Server stdio (JSON-RPC 2.0, protokol MCP 2025-06-18), tanpa dependensi jaringan
selain sumber data yang dikonfigurasi. Log proses ditulis ke stderr.

## Claude Code
File `.mcp.json` di akar repo sudah mendaftarkan server (`target/release/shoreline-mcp`).
Bangun dulu: `cargo build --release`. Atau tambahkan manual:

```bash
claude mcp add shoreline-acq -- /path/ke/Project-Dsas/target/release/shoreline-mcp
```

## Claude Desktop (Windows)
`%APPDATA%\Claude\claude_desktop_config.json`:
```json
{
  "mcpServers": {
    "shoreline-acq": {
      "command": "C:\\path\\ke\\Project-Dsas\\target\\release\\shoreline-mcp.exe"
    }
  }
}
```

## Tools
| Tool | Fungsi |
|---|---|
| `explain_workflow` | Penjelasan alur dan metode |
| `show_config` | Isi konfigurasi + status langkah |
| `run_step` | `tide`, `annual`, `catalog`, `compare`, `select` (menulis daftar persetujuan, hanya dengan izin user), `shoreline`, `dsas`, `export` |
| `show_table` | Baca tabel tersimpan |
| `approve_images` | Catat citra yang disetujui **user** (jangan dipanggil tanpa persetujuan eksplisit) |
| `run_water` | NDWI + Otsu untuk citra yang disetujui |

Contoh perintah ke Claude: *"Pakai shoreline-acq dengan config projects/rembang/shoreline.toml,
tampilkan tabel 04 dan jelaskan citra mana yang pasutnya paling dekat dengan rata-rata tahunan."*

Pemeriksaan keamanan: NVIDIA SkillSpector (`skillspector scan crates/shoreline-mcp --no-llm`)
memberi skor 0/100, rekomendasi SAFE.
