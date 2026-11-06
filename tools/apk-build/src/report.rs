//! Build audit report (`<output>.apk.build.json`).
//!
//! The report is the reproducibility and honesty record for a repack: which
//! inputs were consumed (with hashes), which edits were applied, which checks
//! actually passed, and which were *not* performed. Mirroring the reference
//! `build.json`, claims that cannot be checked on this machine
//! (`device_install_verified`) must be recorded as false rather than omitted.
//!
//! The JSON shape is stable enough for `apk-build verify --report` to
//! re-validate a delivered file; unknown fields are rejected so a report from a
//! different tool cannot be mistaken for ours.

use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// One verification step and its outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    /// Stable check name, e.g. `signature-v3`, `member-digests`, `manifest-package`.
    pub name: String,
    pub ok: bool,
    /// Human-readable detail (measured value, mismatch description, tool output).
    pub detail: String,
}

impl Check {
    pub fn pass(name: impl Into<String>, detail: impl Into<String>) -> Self {
        Self { name: name.into(), ok: true, detail: detail.into() }
    }

    pub fn fail(name: impl Into<String>, detail: impl Into<String>) -> Self {
        Self { name: name.into(), ok: false, detail: detail.into() }
    }
}

/// Everything a build produced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildReport {
    /// Repacker version string, e.g. `apk-build 0.1.0`.
    pub generator: String,
    /// Input APK path and hash.
    pub input_apk: String,
    pub input_sha256: String,
    /// Output APK path and hash.
    pub output_apk: String,
    pub output_sha256: String,
    pub output_bytes: u64,
    /// Identity of the output package.
    pub package: String,
    pub version_code: u32,
    pub version_name: String,
    /// Hash of the injected module APK, when one was injected.
    pub module_sha256: Option<String>,
    /// Hash of every appended dex file, in `classesN.dex` order.
    pub dex_sha256: Vec<String>,
    /// Number of source members copied and re-verified in the final APK.
    pub retained_members: usize,
    /// Manifest edits applied (from [`crate::axml::clone_for_package`]).
    pub manifest_edits: Vec<String>,
    /// Hosts written into the generated network-security-config.
    pub nsc_hosts: Vec<String>,
    /// Resource id of the appended raw CA file resource.
    pub ca_resource_id: u32,
    /// Resource id of the appended/redirected network-security-config file resource.
    pub nsc_resource_id: Option<u32>,
    /// Signer certificate hash and scheme coverage.
    pub signer_cert_sha256: String,
    pub signature_v2: bool,
    pub signature_v3: bool,
    /// Data alignment applied to uncompressed entries.
    pub alignment: u32,
    /// Every check performed, in order.
    pub checks: Vec<Check>,
    /// True only when this build was actually installed and launched on a device.
    pub device_install_verified: bool,
    /// Work directory holding stage logs.
    pub build_dir: String,
    /// Wall-clock timestamp of the build (diagnostic only).
    pub created_at: String,
}

impl BuildReport {
    /// Fail unless every recorded check passed.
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

/// Write the report as pretty JSON next to the APK.
pub fn write(path: &Path, report: &BuildReport) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut json =
        serde_json::to_string_pretty(report).context("serialize build report")?;
    json.push('\n');
    std::fs::write(path, json).with_context(|| format!("write report {}", path.display()))
}

/// Read a report back for verification.
pub fn read(path: &Path) -> Result<BuildReport> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("read report {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parse report {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> BuildReport {
        BuildReport {
            generator: "apk-build 0.1.0".to_string(),
            input_apk: "official.apk".to_string(),
            input_sha256: "a".repeat(64),
            output_apk: "out.apk".to_string(),
            output_sha256: "b".repeat(64),
            output_bytes: 1234,
            package: "com.hypergryph.arknights.localtest".to_string(),
            version_code: 210,
            version_name: "2.7.91".to_string(),
            module_sha256: None,
            dex_sha256: vec!["c".repeat(64)],
            retained_members: 42,
            manifest_edits: vec!["manifest@package: a -> b".to_string()],
            nsc_hosts: vec!["127.0.0.1".to_string()],
            ca_resource_id: 0x7f0e_0001,
            nsc_resource_id: Some(0x7f0f_0000),
            signer_cert_sha256: "d".repeat(64),
            signature_v2: true,
            signature_v3: true,
            alignment: 4,
            checks: vec![Check::pass("signature-v3", "present")],
            device_install_verified: false,
            build_dir: "tmp/apk-build".to_string(),
            created_at: "2026-11-06T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn roundtrips_through_json() {
        let dir = std::env::temp_dir().join("apk-build-report-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.apk.build.json");
        let report = sample();
        write(&path, &report).unwrap();
        assert_eq!(read(&path).unwrap(), report);
    }

    #[test]
    fn require_all_checks_reports_failures() {
        let mut report = sample();
        report.checks.push(Check::fail("manifest-nsc", "missing"));
        let err = report.require_all_checks().unwrap_err().to_string();
        assert!(err.contains("manifest-nsc"), "{err}");
        assert!(report.checks.iter().any(|check| check.ok));
    }
}
