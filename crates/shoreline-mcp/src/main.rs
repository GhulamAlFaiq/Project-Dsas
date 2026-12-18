//! Server MCP (stdio) untuk shoreline-acq: Claude Code / Claude Desktop dapat
//! menjalankan langkah-langkah alur dan membaca tabel hasilnya.
//! Hanya stdout yang dipakai untuk JSON-RPC; log proses ke stderr.

use std::io::{BufRead, Write};
use std::path::PathBuf;

use serde_json::{Value, json};
use shoreline_core::pipeline::Project;
use shoreline_core::table::Table;

const PROTOCOL: &str = "2025-06-18";

const METHOD_DOC: &str = r#"shoreline-acq – alur pengambilan data garis pantai
1. tide     : ambil data pasut dari penyedia terpilih (file ekspor SRGI BIG / IOC / UHSLC / prediksi harmonik), ubah ke jam-jaman (UTC).
2. annual   : rata-rata tiap tahun dari data jam-jaman = acuan MSL per tahun; dibandingkan dengan nilai MSL web (bila diisi).
3. catalog  : katalog Sentinel-2 L2A (STAC), saring awal awan petak, lalu persentase awan DI DALAM AOI dihitung dari band SCL (kelas 3,8,9,10 default).
4. compare  : tinggi pasut saat jam akuisisi (UTC -> WIB ditampilkan) dibandingkan rata-rata tahunan; selisih dan fase (naik/turun).
   approve  : user memilih citra (wajib persetujuan user sebelum langkah 5).
5. water    : NDWI (hijau, NIR) + ambang Otsu pada citra yang disetujui; GeoTIFF potongan AOI disimpan di output/citra/.
6. shoreline: garis pantai vektor (kontur NDWI pada ambang Otsu, laut = komponen air terhubung) -> shapefile siap DSAS (DATE_, UNCY).
7. dsas     : baseline + transek 50 m, SCE/NSM/EPR/LRR/WLR, hindcast (latih/uji, RMSE), prediksi Kalman 2036/2046.
   select   : pilih otomatis 1 citra/tahun (pasut terdekat rata-rata tahunan, lalu awan terkecil) sebagai daftar persetujuan.
   export   : semua tabel ke CSV + satu file Excel, beserta log sumber & parameter.
Semua parameter (AOI, tahun, batas awan, penyedia pasut) ada di file konfigurasi TOML."#;

fn tools() -> Value {
    let cfg = json!({"type": "string", "description": "Path file konfigurasi TOML proyek (mis. projects/rembang/shoreline.toml)"});
    json!([
        {
            "name": "explain_workflow",
            "description": "Jelaskan alur kerja, metode, dan langkah shoreline-acq.",
            "inputSchema": {"type": "object", "properties": {}}
        },
        {
            "name": "show_config",
            "description": "Tampilkan isi konfigurasi proyek dan status langkah yang sudah dijalankan.",
            "inputSchema": {"type": "object", "properties": {"config": cfg}, "required": ["config"]}
        },
        {
            "name": "run_step",
            "description": "Jalankan satu langkah: tide (1), annual (2), catalog (3, bisa lama: membaca SCL tiap citra), compare (4), shoreline (6), dsas (7-9), export. select = pilih otomatis 1 citra/tahun dan MENULIS daftar persetujuan: jalankan hanya bila user setuju dengan pemilihan otomatis. Mengembalikan tabel ringkas.",
            "inputSchema": {"type": "object", "properties": {
                "config": cfg,
                "step": {"type": "string", "enum": ["tide", "annual", "catalog", "compare", "select", "shoreline", "dsas", "export"]},
                "max_rows": {"type": "integer", "default": 30}
            }, "required": ["config", "step"]}
        },
        {
            "name": "show_table",
            "description": "Baca tabel tersimpan: 01_pasut_jam, 02_rata_tahunan, 03_citra_lolos_sortir, 03a_katalog_semua, 04_pasut_saat_akuisisi, 05a_citra_terpilih_per_tahun, 05_ndwi_otsu, 06_garis_pantai, 07_transek_laju, 07a_jarak_transek, 08_ringkasan_laju, 08a_ringkasan_per_km, 08b_kelas_laju, 09_hindcast, 09a_hindcast_transek, 10_prediksi_transek, 10a_ringkasan_prediksi.",
            "inputSchema": {"type": "object", "properties": {
                "config": cfg, "name": {"type": "string"}, "max_rows": {"type": "integer", "default": 50}
            }, "required": ["config", "name"]}
        },
        {
            "name": "approve_images",
            "description": "Catat citra yang DISETUJUI USER untuk langkah 5. Hanya panggil setelah user sendiri memilih/menyetujui.",
            "inputSchema": {"type": "object", "properties": {
                "config": cfg, "ids": {"type": "array", "items": {"type": "string"}}, "all": {"type": "boolean", "default": false}
            }, "required": ["config"]}
        },
        {
            "name": "run_water",
            "description": "Langkah 5: NDWI + Otsu untuk citra yang sudah disetujui; simpan GeoTIFF ke folder output/citra.",
            "inputSchema": {"type": "object", "properties": {"config": cfg}, "required": ["config"]}
        }
    ])
}

fn table_text(t: &Table, max_rows: usize) -> String {
    let mut s = format!("{}\n{}\n", t.title, t.columns.join(" | "));
    let n = t.rows.len();
    for (i, r) in t.rows.iter().enumerate() {
        if n > max_rows && i >= max_rows / 2 && i < n - max_rows / 2 {
            if i == max_rows / 2 {
                s.push_str(&format!("... ({} baris lain) ...\n", n - max_rows));
            }
            continue;
        }
        let cells: Vec<String> = r.iter().enumerate().map(|(j, c)| c.to_text(*t.decimals.get(j).unwrap_or(&3))).collect();
        s.push_str(&cells.join(" | "));
        s.push('\n');
    }
    for note in &t.notes {
        s.push_str(&format!("* {note}\n"));
    }
    s.push_str(&format!("({n} baris)\n"));
    s
}

fn call_tool(name: &str, args: &Value) -> anyhow::Result<String> {
    if name == "explain_workflow" {
        return Ok(METHOD_DOC.to_string());
    }
    let cfg = PathBuf::from(args["config"].as_str().ok_or_else(|| anyhow::anyhow!("argumen 'config' wajib"))?);
    let p = Project::open(&cfg)?;
    let max_rows = args["max_rows"].as_u64().unwrap_or(30) as usize;
    match name {
        "show_config" => {
            let txt = std::fs::read_to_string(&cfg)?;
            let mut status = String::new();
            for (f, d) in [
                ("tide_hourly.json", "1 pasut"),
                ("annual_means.json", "2 rata-rata tahunan"),
                ("candidates.json", "3 katalog"),
                ("acquisitions.json", "4 perbandingan"),
                ("approved.json", "persetujuan"),
            ] {
                let ok = p.out.join("state").join(f).exists();
                status.push_str(&format!("- langkah {d}: {}\n", if ok { "sudah" } else { "belum" }));
            }
            Ok(format!("{txt}\n\nStatus (folder {}):\n{status}", p.out.display()))
        }
        "run_step" => {
            let t = match args["step"].as_str().unwrap_or("") {
                "tide" => p.step_tide()?,
                "annual" => p.step_annual()?,
                "catalog" => p.step_catalog()?,
                "compare" => p.step_compare()?,
                "select" => shoreline_core::select::run(&p)?,
                "shoreline" => shoreline_core::shoreline::run(&p)?,
                "dsas" => {
                    let ts = shoreline_core::dsas::run(&p)?;
                    let mut out = String::new();
                    for t in ts.iter().filter(|t| ["08_ringkasan_laju", "08b_kelas_laju", "09_hindcast", "10a_ringkasan_prediksi"].contains(&t.name.as_str())) {
                        out.push_str(&table_text(t, max_rows));
                        out.push('\n');
                    }
                    return Ok(out);
                }
                "export" => return Ok(format!("Diekspor ke {}", p.export()?.display())),
                s => anyhow::bail!("langkah tidak dikenal: {s}"),
            };
            Ok(table_text(&t, max_rows))
        }
        "show_table" => {
            let n = args["name"].as_str().unwrap_or("");
            let t = Table::read_json(&p.out.join("state").join(format!("table_{n}.json")))?;
            Ok(table_text(&t, args["max_rows"].as_u64().unwrap_or(50) as usize))
        }
        "approve_images" => {
            let ids: Vec<String> = args["ids"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
            let v = p.approve(&ids, args["all"].as_bool().unwrap_or(false))?;
            Ok(format!("{} citra disetujui: {}", v.len(), v.join(", ")))
        }
        "run_water" => Ok(table_text(&shoreline_core::water::run(&p)?, 100)),
        _ => anyhow::bail!("tool tidak dikenal: {name}"),
    }
}

fn handle(req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req["method"].as_str().unwrap_or("");
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": req["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "shoreline-acq", "version": env!("CARGO_PKG_VERSION")},
            "instructions": "Alat untuk pengambilan data garis pantai (pasut + Sentinel-2). Mulai dengan explain_workflow atau show_config. Jangan memanggil approve_images tanpa persetujuan eksplisit user."
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = req["params"]["name"].as_str().unwrap_or("");
            let args = req["params"].get("arguments").cloned().unwrap_or(json!({}));
            Ok(match call_tool(name, &args) {
                Ok(text) => json!({"content": [{"type": "text", "text": text}], "isError": false}),
                Err(e) => json!({"content": [{"type": "text", "text": format!("Gagal: {e:#}")}], "isError": true}),
            })
        }
        m if m.starts_with("notifications/") => return None,
        _ => Err(json!({"code": -32601, "message": format!("method tidak dikenal: {method}")})),
    };
    let id = id?; // notifikasi tanpa id: tidak dijawab
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
    })
}

fn main() -> anyhow::Result<()> {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(&line) {
            Ok(req) => handle(&req),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}})),
        };
        if let Some(r) = resp {
            writeln!(out, "{}", serde_json::to_string(&r)?)?;
            out.flush()?;
        }
    }
    Ok(())
}
