//! Klien HTTP bersama (ureq, rustls + sertifikat sistem, proxy dari env).

use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;

static AGENT: OnceLock<ureq::Agent> = OnceLock::new();

pub fn agent() -> &'static ureq::Agent {
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .try_proxy_from_env(true)
            .timeout_connect(Duration::from_secs(30))
            .timeout_read(Duration::from_secs(120))
            .user_agent(concat!("shoreline-acq/", env!("CARGO_PKG_VERSION")))
            .build()
    })
}

fn with_retry<T>(mut f: impl FnMut() -> anyhow::Result<T>) -> anyhow::Result<T> {
    let mut last = None;
    for i in 0..4 {
        match f() {
            Ok(v) => return Ok(v),
            Err(e) => {
                // jangan ulang untuk 4xx
                let s = e.to_string();
                if s.contains("status code 4") {
                    return Err(e);
                }
                last = Some(e);
                std::thread::sleep(Duration::from_millis(500 * (1 << i)));
            }
        }
    }
    Err(last.unwrap())
}

pub fn get_string(url: &str) -> anyhow::Result<String> {
    with_retry(|| Ok(agent().get(url).call()?.into_string()?))
}

pub fn get_json(url: &str) -> anyhow::Result<serde_json::Value> {
    with_retry(|| Ok(agent().get(url).call()?.into_json()?))
}

pub fn post_json(url: &str, body: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
    with_retry(|| Ok(agent().post(url).send_json(body.clone())?.into_json()?))
}

/// Ambil rentang byte [start, start+len).
pub fn get_range(url: &str, start: u64, len: u64) -> anyhow::Result<Vec<u8>> {
    with_retry(|| {
        let resp = agent().get(url).set("Range", &format!("bytes={}-{}", start, start + len - 1)).call()?;
        let mut buf = Vec::with_capacity(len as usize);
        resp.into_reader().take(len).read_to_end(&mut buf)?;
        Ok(buf)
    })
}

pub fn download_to(url: &str, path: &std::path::Path) -> anyhow::Result<u64> {
    with_retry(|| {
        let resp = agent().get(url).call()?;
        let tmp = path.with_extension("part");
        let mut f = std::fs::File::create(&tmp)?;
        let n = std::io::copy(&mut resp.into_reader(), &mut f)?;
        std::fs::rename(&tmp, path)?;
        Ok(n)
    })
}
