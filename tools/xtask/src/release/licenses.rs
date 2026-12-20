use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) fn third_party(packages: &[Value]) -> Result<BTreeMap<String, &str>> {
    let mut licenses = BTreeMap::new();
    for pkg in packages {
        let name = pkg["name"].as_str().context("缺少包名")?;
        if pkg["source"].is_null() && name != "proc-macro-error2" {
            continue;
        }
        let version = pkg["version"].as_str().context("缺少包版本")?;
        let license = pkg["license"]
            .as_str()
            .filter(|s| !s.is_empty())
            .with_context(|| format!("缺少许可声明 {name} {version}"))?;
        licenses.insert(format!("{name}/{version}"), license);
    }
    Ok(licenses)
}
