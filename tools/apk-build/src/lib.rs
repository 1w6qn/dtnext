//! Based on LocalArk `build.py` r49.

pub mod arsc;
pub mod axml;
pub mod build;
pub mod nsc;
pub mod report {
    //! Build checks cannot establish device installation. Report it separately.

    use std::path::Path;

    use anyhow::{Context, Result};
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Check {
        /// Stable check name, e.g. `signature-v3`, `member-digests`, `manifest-package`.
        pub name: String,
        pub ok: bool,
        pub detail: String,
    }

    impl Check {
        pub fn pass(name: impl Into<String>, detail: impl Into<String>) -> Self {
            Self {
                name: name.into(),
                ok: true,
                detail: detail.into(),
            }
        }

        pub fn fail(name: impl Into<String>, detail: impl Into<String>) -> Self {
            Self {
                name: name.into(),
                ok: false,
                detail: detail.into(),
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct BuildReport {
        pub generator: String,
        pub input_apk: String,
        pub input_sha256: String,
        pub output_apk: String,
        pub output_sha256: String,
        pub output_bytes: u64,
        pub package: String,
        pub version_code: u32,
        pub version_name: String,
        pub module_sha256: Option<String>,
        pub dex_sha256: Vec<String>,
        pub retained_members: usize,
        pub manifest_edits: Vec<String>,
        pub nsc_hosts: Vec<String>,
        pub ca_resource_id: u32,
        pub nsc_resource_id: Option<u32>,
        pub signer_cert_sha256: String,
        pub signature_v2: bool,
        pub signature_v3: bool,
        pub alignment: u32,
        pub checks: Vec<Check>,
        pub device_install_verified: bool,
        pub build_dir: String,
        pub created_at: String,
    }

    impl BuildReport {
        pub fn require_all_checks(&self) -> Result<()> {
            let failed: Vec<&Check> = self.checks.iter().filter(|check| !check.ok).collect();
            if failed.is_empty() {
                return Ok(());
            }
            let detail = failed
                .iter()
                .map(|check| format!("{}: {}", check.name, check.detail))
                .collect::<Vec<_>>()
                .join("; ");
            anyhow::bail!("build checks failed: {detail}")
        }
    }

    pub fn write(path: &Path, report: &BuildReport) -> Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let mut json = serde_json::to_string_pretty(report).context("serialize build report")?;
        json.push('\n');
        std::fs::write(path, json).with_context(|| format!("write report {}", path.display()))
    }

    pub fn read(path: &Path) -> Result<BuildReport> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read report {}", path.display()))?;
        serde_json::from_slice(text.as_bytes()).with_context(|| format!("parse report {}", path.display()))
    }
}
pub mod sign;
pub mod zip;
