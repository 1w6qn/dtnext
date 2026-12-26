mod autochess;
mod bench;

pub(crate) use autochess::autochess_schema;
pub(crate) use bench::bench_multi;

use anyhow::{Context, Result};
use serde_json::Value;
use std::{fs, path::Path};

fn read_json(path: &Path) -> Result<Value> {
    let text = fs::read_to_string(path).with_context(|| path.display().to_string())?;
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .with_context(|| path.display().to_string())
}
