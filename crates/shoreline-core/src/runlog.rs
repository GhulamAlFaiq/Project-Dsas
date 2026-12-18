//! Log sumber data, parameter, dan peringatan untuk dokumentasi laporan.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceEntry {
    pub step: String,
    pub description: String,
    pub location: String,
    pub accessed_utc: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RunLog {
    pub app_version: String,
    pub started_utc: Option<DateTime<Utc>>,
    pub sources: Vec<SourceEntry>,
    pub parameters: Vec<(String, String)>,
    pub warnings: Vec<String>,
    pub messages: Vec<String>,
}

impl RunLog {
    pub fn new() -> Self {
        RunLog { app_version: env!("CARGO_PKG_VERSION").into(), started_utc: Some(Utc::now()), ..Default::default() }
    }
    pub fn source(&mut self, step: &str, desc: &str, loc: &str) {
        self.sources.push(SourceEntry {
            step: step.into(),
            description: desc.into(),
            location: loc.into(),
            accessed_utc: Utc::now(),
        });
    }
    pub fn param(&mut self, k: &str, v: impl ToString) {
        self.parameters.push((k.into(), v.to_string()));
    }
    pub fn warn(&mut self, m: &str) {
        eprintln!("PERINGATAN: {m}");
        self.warnings.push(m.into());
    }
    pub fn info(&mut self, m: &str) {
        eprintln!("{m}");
        self.messages.push(m.into());
    }
}
