//! Tabel generik + ekspor CSV dan Excel (xlsx) siap laporan.

use std::path::Path;

use rust_xlsxwriter::{Format, FormatAlign, Workbook};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Cell {
    Num(f64),
    Int(i64),
    Text(String),
    Empty,
}

impl From<f64> for Cell {
    fn from(v: f64) -> Self {
        if v.is_finite() { Cell::Num(v) } else { Cell::Empty }
    }
}
impl From<Option<f64>> for Cell {
    fn from(v: Option<f64>) -> Self {
        v.map(Cell::from).unwrap_or(Cell::Empty)
    }
}
impl From<i64> for Cell {
    fn from(v: i64) -> Self {
        Cell::Int(v)
    }
}
impl From<usize> for Cell {
    fn from(v: usize) -> Self {
        Cell::Int(v as i64)
    }
}
impl From<&str> for Cell {
    fn from(v: &str) -> Self {
        Cell::Text(v.into())
    }
}
impl From<String> for Cell {
    fn from(v: String) -> Self {
        Cell::Text(v)
    }
}

impl Cell {
    pub fn to_text(&self, decimals: usize) -> String {
        match self {
            Cell::Num(v) => format!("{:.*}", decimals, v),
            Cell::Int(i) => i.to_string(),
            Cell::Text(s) => s.clone(),
            Cell::Empty => String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Table {
    /// nama pendek (nama file / nama sheet)
    pub name: String,
    pub title: String,
    pub columns: Vec<String>,
    /// jumlah desimal per kolom numerik untuk CSV / format Excel
    pub decimals: Vec<usize>,
    pub rows: Vec<Vec<Cell>>,
    /// catatan di bawah tabel (sumber, parameter)
    pub notes: Vec<String>,
}

impl Table {
    pub fn new(name: &str, title: &str, cols: &[(&str, usize)]) -> Self {
        Table {
            name: name.into(),
            title: title.into(),
            columns: cols.iter().map(|c| c.0.to_string()).collect(),
            decimals: cols.iter().map(|c| c.1).collect(),
            rows: Vec::new(),
            notes: Vec::new(),
        }
    }

    pub fn push(&mut self, row: Vec<Cell>) {
        self.rows.push(row);
    }

    pub fn write_csv(&self, path: &Path) -> anyhow::Result<()> {
        let mut w = csv::Writer::from_path(path)?;
        w.write_record(&self.columns)?;
        for r in &self.rows {
            w.write_record(r.iter().enumerate().map(|(i, c)| c.to_text(*self.decimals.get(i).unwrap_or(&3))))?;
        }
        w.flush()?;
        Ok(())
    }

    pub fn write_json(&self, path: &Path) -> anyhow::Result<()> {
        std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    pub fn read_json(path: &Path) -> anyhow::Result<Table> {
        Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
    }
}

/// Tulis beberapa tabel ke satu workbook (satu sheet per tabel).
pub fn write_xlsx(tables: &[&Table], path: &Path) -> anyhow::Result<()> {
    let mut wb = Workbook::new();
    let bold = Format::new().set_bold();
    let header = Format::new().set_bold().set_background_color(0xDDEBF7).set_border(rust_xlsxwriter::FormatBorder::Thin).set_align(FormatAlign::Center).set_text_wrap();
    for t in tables {
        let ws = wb.add_worksheet();
        let sheet: String = t.name.chars().filter(|c| !"[]:*?/\\".contains(*c)).take(31).collect();
        ws.set_name(&sheet)?;
        ws.write_string_with_format(0, 0, &t.title, &bold)?;
        let hr = 2u32;
        for (c, name) in t.columns.iter().enumerate() {
            ws.write_string_with_format(hr, c as u16, name, &header)?;
            ws.set_column_width(c as u16, (name.len().clamp(10, 28)) as f64 + 2.0)?;
        }
        let fmts: Vec<Format> = t
            .decimals
            .iter()
            .map(|d| Format::new().set_num_format(if *d == 0 { "0".to_string() } else { format!("0.{}", "0".repeat(*d)) }))
            .collect();
        for (ri, row) in t.rows.iter().enumerate() {
            let r = hr + 1 + ri as u32;
            for (ci, cell) in row.iter().enumerate() {
                let c = ci as u16;
                match cell {
                    Cell::Num(v) => {
                        ws.write_number_with_format(r, c, *v, &fmts[ci.min(fmts.len() - 1)])?;
                    }
                    Cell::Int(v) => {
                        ws.write_number(r, c, *v as f64)?;
                    }
                    Cell::Text(s) => {
                        ws.write_string(r, c, s)?;
                    }
                    Cell::Empty => {}
                }
            }
        }
        let mut nr = hr + 2 + t.rows.len() as u32;
        for n in &t.notes {
            ws.write_string(nr, 0, n)?;
            nr += 1;
        }
        ws.set_freeze_panes(hr + 1, 0)?;
    }
    wb.save(path)?;
    Ok(())
}
