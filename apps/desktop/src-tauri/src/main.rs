// Tampilan desktop shoreline-acq (Tauri v2). Semua logika ada di shoreline-core.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use serde_json::{Value, json};
use shoreline_core::pipeline::{Acquisition, Project};
use shoreline_core::table::Table;

fn err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(err)?
}

#[tauri::command]
async fn project_status(config: String) -> Result<Value, String> {
    blocking(move || {
        let p = Project::open(&PathBuf::from(&config)).map_err(err)?;
        let st = |f: &str| p.out.join("state").join(f).exists();
        Ok(json!({
            "name": p.cfg.project.name,
            "years": [p.cfg.project.start_year, p.cfg.project.end_year],
            "output": p.out.display().to_string(),
            "tz": p.cfg.project.local_tz_name,
            "max_cloud": p.cfg.imagery.max_cloud_aoi_pct,
            "tide_provider": serde_json::to_value(&p.cfg.tide.provider).unwrap_or(Value::Null),
            "done": {
                "tide": st("tide_hourly.json"), "annual": st("annual_means.json"),
                "catalog": st("candidates.json"), "compare": st("acquisitions.json"),
                "approved": st("approved.json"), "water": st("table_05_ndwi_otsu.json"),
                "select": st("table_05a_citra_terpilih_per_tahun.json"), "shoreline": st("shorelines.json"), "dsas": st("table_08_ringkasan_laju.json")
            },
            "approved": p.approved(),
        }))
    })
    .await
}

#[tauri::command]
async fn run_step(config: String, step: String) -> Result<Table, String> {
    blocking(move || {
        let p = Project::open(&PathBuf::from(&config)).map_err(err)?;
        match step.as_str() {
            "tide" => p.step_tide(),
            "annual" => p.step_annual(),
            "catalog" => p.step_catalog(),
            "compare" => p.step_compare(),
            "water" => shoreline_core::water::run(&p),
            "select" => shoreline_core::select::run(&p),
            "shoreline" => shoreline_core::shoreline::run(&p),
            "dsas" => shoreline_core::dsas::run(&p).and_then(|v| v.into_iter().find(|t| t.name == "08_ringkasan_laju").ok_or_else(|| anyhow_like("dsas"))),
            s => Err(anyhow_like(s)),
        }
        .map_err(err)
    })
    .await
}

fn anyhow_like(s: &str) -> shoreline_core::AnyError {
    shoreline_core::AnyError::msg(format!("langkah tidak dikenal: {s}"))
}

#[tauri::command]
async fn get_table(config: String, name: String) -> Result<Table, String> {
    blocking(move || {
        let p = Project::open(&PathBuf::from(&config)).map_err(err)?;
        Table::read_json(&p.out.join("state").join(format!("table_{name}.json"))).map_err(err)
    })
    .await
}

#[tauri::command]
async fn get_acquisitions(config: String) -> Result<Vec<Acquisition>, String> {
    blocking(move || {
        let p = Project::open(&PathBuf::from(&config)).map_err(err)?;
        p.load_state::<Vec<Acquisition>>("acquisitions.json").map_err(err)
    })
    .await
}

#[tauri::command]
async fn approve(config: String, ids: Vec<String>) -> Result<usize, String> {
    blocking(move || {
        let p = Project::open(&PathBuf::from(&config)).map_err(err)?;
        p.approve(&ids, false).map(|v| v.len()).map_err(err)
    })
    .await
}

#[tauri::command]
async fn export(config: String) -> Result<String, String> {
    blocking(move || {
        let p = Project::open(&PathBuf::from(&config)).map_err(err)?;
        p.export().map(|x| x.display().to_string()).map_err(err)
    })
    .await
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![project_status, run_step, get_table, get_acquisitions, approve, export])
        .run(tauri::generate_context!())
        .expect("gagal menjalankan aplikasi");
}
