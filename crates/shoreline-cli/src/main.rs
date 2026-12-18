use std::path::PathBuf;

use clap::{Parser, Subcommand};
use shoreline_core::pipeline::Project;
use shoreline_core::table::Table;
use shoreline_core::tide::{file, harmonic};

#[derive(Parser)]
#[command(name = "shoreline-acq", version, about = "Pengambilan data garis pantai: pasut, katalog Sentinel-2, sortir awan AOI, NDWI+Otsu")]
struct Cli {
    /// File konfigurasi proyek (TOML)
    #[arg(short, long, default_value = "shoreline.toml")]
    config: PathBuf,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Langkah 1: ambil data pasut, simpan seri jam-jaman
    Tide,
    /// Langkah 2: rata-rata tahunan dari data jam-jaman
    Annual,
    /// Langkah 3: katalog Sentinel-2 L2A + awan di AOI (SCL)
    Catalog,
    /// Langkah 4: pasut saat akuisisi vs rata-rata tahunan
    Compare,
    /// Langkah 1–4 berurutan + ekspor
    Run,
    /// Setujui citra (id dipisah koma) atau --all
    Approve {
        #[arg(long, value_delimiter = ',')]
        ids: Vec<String>,
        #[arg(long)]
        all: bool,
    },
    /// Langkah 5: NDWI + Otsu untuk citra yang disetujui, simpan GeoTIFF
    Water,
    /// Pilih 1 citra per tahun (pasut terdekat rata-rata tahunan, lalu awan terkecil) -> daftar persetujuan
    Select,
    /// Langkah 6: ekstraksi garis pantai (vektor) dari NDWI+Otsu -> shapefile siap DSAS
    Shoreline,
    /// Langkah 7-9: baseline, transek, NSM/EPR/LRR/WLR, hindcast, prediksi Kalman
    Dsas,
    /// Alur pengolahan final: select -> water -> shoreline -> dsas -> export
    Final,
    /// Bandingkan shapefile transek hasil DSAS asli dengan statistik aplikasi (tabel 11)
    BandingDsas {
        /// path shapefile transek DSAS (tanpa/dengan .shp)
        shp: PathBuf,
        #[arg(long, default_value_t = 30.0)]
        jarak_maks: f64,
    },
    /// Ekspor semua tabel ke CSV + Excel
    Export,
    /// Tampilkan tabel tersimpan
    Show { name: String, #[arg(long, default_value_t = 40)] rows: usize },
    /// Prediksi dari JSON konstanta harmonik (CSV ke stdout, waktu UTC)
    Predict {
        constants: PathBuf,
        /// awal, mis. 2023-01-01T00:00:00Z
        #[arg(long)]
        start: String,
        #[arg(long, default_value_t = 48)]
        hours: i64,
    },
    /// Analisis harmonik dari file observasi -> JSON konstanta
    Analyse {
        /// File CSV observasi (waktu, tinggi)
        input: PathBuf,
        #[arg(long, default_value_t = 0.0)]
        utc_offset: f64,
        #[arg(long, default_value = "m")]
        unit: String,
        #[arg(short, long)]
        output: PathBuf,
    },
}

fn print_table(t: &Table, max_rows: usize) {
    println!("\n== {} ==", t.title);
    println!("{}", t.columns.join(" | "));
    let n = t.rows.len();
    for (i, r) in t.rows.iter().enumerate() {
        if n > max_rows && i == max_rows / 2 {
            println!("... ({} baris lain) ...", n - max_rows);
        }
        if n > max_rows && i >= max_rows / 2 && i < n - max_rows / 2 {
            continue;
        }
        let cells: Vec<String> = r.iter().enumerate().map(|(j, c)| c.to_text(*t.decimals.get(j).unwrap_or(&3))).collect();
        println!("{}", cells.join(" | "));
    }
    for note in &t.notes {
        println!("  * {note}");
    }
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    if let Cmd::Analyse { input, utc_offset, unit, output } = &cli.cmd {
        let fc = shoreline_core::config::FileTideConfig {
            paths: vec![input.clone()],
            time_column: None,
            height_column: None,
            time_format: None,
            utc_offset_hours: *utc_offset,
            unit: unit.clone(),
            station: None,
            datum: None,
            kind: None,
            delimiter: None,
        };
        let mut log = shoreline_core::runlog::RunLog::new();
        let s = file::load(&fc, &mut log)?;
        let times: Vec<_> = s.points.iter().map(|p| p.time_utc).collect();
        let hs: Vec<_> = s.points.iter().map(|p| p.height_m).collect();
        let (set, rep) = harmonic::analyse(&times, &hs, None, &format!("analisis harmonik {}", input.display()))?;
        std::fs::write(output, serde_json::to_string_pretty(&set)?)?;
        println!("{} titik, {:.1} hari, RMS residu {:.3} m, {} konstituen -> {}", rep.n_points, rep.span_days, rep.rms_residual_m, set.constituents.len(), output.display());
        return Ok(());
    }
    if let Cmd::Predict { constants, start, hours } = &cli.cmd {
        let set: harmonic::HarmonicSet = serde_json::from_str(&std::fs::read_to_string(constants)?)?;
        let t0 = chrono::DateTime::parse_from_rfc3339(start)?.with_timezone(&chrono::Utc);
        println!("waktu_utc,tinggi_m");
        for h in 0..*hours {
            let t = t0 + chrono::Duration::hours(h);
            println!("{},{:.5}", t.format("%Y-%m-%dT%H:%M:%SZ"), set.predict(t));
        }
        return Ok(());
    }
    let p = Project::open(&cli.config)?;
    match cli.cmd {
        Cmd::Tide => print_table(&p.step_tide()?, 20),
        Cmd::Annual => print_table(&p.step_annual()?, 40),
        Cmd::Catalog => print_table(&p.step_catalog()?, 60),
        Cmd::Compare => print_table(&p.step_compare()?, 200),
        Cmd::Run => {
            print_table(&p.step_tide()?, 10);
            print_table(&p.step_annual()?, 40);
            print_table(&p.step_catalog()?, 60);
            print_table(&p.step_compare()?, 200);
            println!("\nEkspor: {}", p.export()?.display());
        }
        Cmd::Approve { ids, all } => {
            let v = p.approve(&ids, all)?;
            println!("{} citra disetujui", v.len());
        }
        Cmd::Water => {
            let t = shoreline_core::water::run(&p)?;
            print_table(&t, 100);
        }
        Cmd::Select => print_table(&shoreline_core::select::run(&p)?, 40),
        Cmd::Shoreline => print_table(&shoreline_core::shoreline::run(&p)?, 40),
        Cmd::Dsas => {
            for t in shoreline_core::dsas::run(&p)? {
                if !t.name.ends_with("transek") && t.name != "07_transek_laju" && t.name != "10_prediksi_transek" && t.name != "08a_ringkasan_per_km" {
                    print_table(&t, 30);
                }
            }
        }
        Cmd::Final => {
            print_table(&shoreline_core::select::run(&p)?, 40);
            print_table(&shoreline_core::water::run(&p)?, 40);
            print_table(&shoreline_core::shoreline::run(&p)?, 40);
            for t in shoreline_core::dsas::run(&p)? {
                if ["08_ringkasan_laju", "08b_kelas_laju", "09_hindcast", "10a_ringkasan_prediksi"].contains(&t.name.as_str()) {
                    print_table(&t, 30);
                }
            }
            println!("\nEkspor: {}", p.export()?.display());
        }
        Cmd::BandingDsas { shp, jarak_maks } => print_table(&shoreline_core::dsas::compare_dsas(&p, &shp.with_extension(""), jarak_maks)?, 20),
        Cmd::Export => println!("{}", p.export()?.display()),
        Cmd::Show { name, rows } => {
            let path = p.out.join("state").join(format!("table_{name}.json"));
            print_table(&Table::read_json(&path)?, rows);
        }
        Cmd::Analyse { .. } | Cmd::Predict { .. } => unreachable!(),
    }
    Ok(())
}
