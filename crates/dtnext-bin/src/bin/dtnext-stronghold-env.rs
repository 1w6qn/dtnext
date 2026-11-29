use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Parser;
use dtnext_rules::autochess::preparation_lab::PreparationLab;
use serde_json::{json, Value};

#[derive(Parser)]
#[command(about = "DoctorateNext 规程休整期离线训练环境（JSONL）")]
struct Args {
    #[arg(long)]
    package: PathBuf,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let package = dtnext_data::Package::open(&args.package)
        .with_context(|| format!("无法读取内容包 {}", args.package.display()))?;
    let mut lab = PreparationLab::new(&package)?;
    let stdin = io::stdin();
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    for line in stdin.lock().lines() {
        let line = line?;
        anyhow::ensure!(line.len() <= 4096, "训练请求超过 4096 字节");
        let result = serde_json::from_str(&line)
            .map_err(anyhow::Error::from)
            .and_then(|request| command(&mut lab, &request));
        let response = match result {
            Ok(value) => json!({"ok": true, "value": value}),
            Err(error) => json!({"ok": false, "error": error.to_string()}),
        };
        serde_json::to_writer(&mut stdout, &response)?;
        stdout.write_all(b"\n")?;
        stdout.flush()?;
    }
    Ok(())
}

fn command(lab: &mut PreparationLab, request: &Value) -> Result<Value> {
    match request["op"].as_str() {
        Some("describe") => Ok(lab.describe()),
        Some("reset") => Ok(lab.reset(request["seed"].as_u64().context("缺少有效 seed")?)?),
        Some("step") => {
            let action = request["action"].as_u64().context("缺少有效 action")?;
            Ok(lab.step(usize::try_from(action)?)?)
        }
        _ => anyhow::bail!("未知训练请求"),
    }
}
