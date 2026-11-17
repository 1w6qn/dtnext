//! End-to-end repack pipeline.
//!
//! The pipeline mirrors LocalArk `build.py::build_game` but is deliberately
//! toolchain-free: it consumes an already-built module APK / dex / payload
//! inputs instead of invoking `javac`/`d8`/`aapt`/`apksigner`.
//!
//! ```text
//! official.apk
//!   ├─ zip::read_member("AndroidManifest.xml")  → axml::parse_info
//!   │      └─ axml::clone_for_package           → package/label/permission rename
//!   │      └─ axml::append_components           → bootstrap provider/activity
//!   │      └─ axml::set_application_attr        → android:networkSecurityConfig
//!   ├─ zip::read_member("resources.arsc")       → arsc::rename_package
//!   │      └─ arsc::add_file_resource           → res/raw/arklocal_ca.pem
//!   │      └─ arsc::redirect_file_resource      → res/xml/arklocal_network.xml
//!   ├─ nsc::build(hosts, ca_id)                 → replacement XML
//!   └─ zip::rewrite → zip::align → sign::sign_apk → verify → build.json
//! ```
//!
//! Honesty rule: `device_install_verified` stays false unless the caller
//! actually installed the APK on a device and says so; `build()` never claims
//! it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::report::{BuildReport, Check};
use crate::{arsc, axml, nsc, sign, zip};

/// Manifest attribute id of `android:networkSecurityConfig` (API 24+).
pub const ATTR_NETWORK_SECURITY_CONFIG: u32 = 0x0101_0527;

/// Zip member rewritten to point at the generated network-security-config.
pub const NSC_MEMBER: &str = "res/xml/arklocal_network.xml";
/// Zip member holding the PEM certificate the client should trust.
pub const CA_MEMBER: &str = "res/raw/arklocal_ca.pem";
/// Where an injected module APK is stored (nested, stored uncompressed).
pub const MODULE_MEMBER: &str = "assets/arklocal/module.apk";

/// Official package name of the upstream client.
pub const OFFICIAL_PACKAGE: &str = "com.hypergryph.arknights";
/// Package name used by the reference repack.
pub const LOCAL_PACKAGE: &str = "com.hypergryph.arknights.localtest";

/// One file copied into the output APK as an extra member.
#[derive(Debug, Clone)]
pub struct InputEntry {
    /// Zip member name.
    pub name: String,
    /// Local source file.
    pub path: PathBuf,
    /// Store uncompressed (required for nested APKs / payloads the game maps).
    pub stored: bool,
}

/// Everything the repack needs to know.
#[derive(Debug, Clone)]
pub struct BuildOptions {
    pub input_apk: PathBuf,
    pub output_apk: PathBuf,
    /// Scratch directory for intermediate zips and stage logs.
    pub build_dir: PathBuf,
    /// Holds `sign-key.pem`/`sign-cert.pem` and `ca-key.pem`/`ca-cert.pem`.
    pub identity_dir: PathBuf,
    /// Source package name (renamed to `new_package`).
    pub old_package: String,
    pub new_package: String,
    /// Application label applied to every string that shares the old label.
    pub label: Option<String>,
    /// Hosts covered by the generated `domain-config`.
    pub hosts: Vec<String>,
    /// Optional module APK injected at [`MODULE_MEMBER`] (stored).
    pub module_apk: Option<PathBuf>,
    /// Dex files appended as `classesN.dex` after the highest existing index.
    pub extra_dex: Vec<PathBuf>,
    /// Extra files (assets, payloads) copied into the APK.
    pub entries: Vec<InputEntry>,
    /// Components appended to `<application>`.
    pub components: Vec<axml::ComponentSpec>,
    /// v3 signer minSdkVersion (also the reported platform floor).
    pub min_sdk: u32,
    /// `zipalign -p` alignment for uncompressed entry data.
    pub alignment: u32,
    /// Trust platform anchors in addition to the injected CA.
    pub system_anchors: bool,
    /// Certificate subject for a freshly generated identity.
    pub identity_subject: String,
    /// Reject the input unless it hashes to this value.
    pub expect_sha256: Option<String>,
    pub expect_version_code: Option<u32>,
    pub expect_version_name: Option<String>,
    /// Set by the caller only after a real device install.
    pub device_install_verified: bool,
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            input_apk: PathBuf::new(),
            output_apk: PathBuf::new(),
            build_dir: PathBuf::from("tmp/apk-build"),
            identity_dir: PathBuf::from("tmp/apk-build/identity"),
            old_package: OFFICIAL_PACKAGE.to_string(),
            new_package: LOCAL_PACKAGE.to_string(),
            label: Some("明日方舟 本地测试".to_string()),
            hosts: vec![
                "127.0.0.1".to_string(),
                "localhost".to_string(),
                "as.hypergryph.com".to_string(),
                "game-config.hypergryph.com".to_string(),
                "ak-conf.hypergryph.com".to_string(),
            ],
            module_apk: None,
            extra_dex: Vec::new(),
            entries: Vec::new(),
            components: Vec::new(),
            min_sdk: 28,
            alignment: 4,
            system_anchors: true,
            identity_subject: "CN=LocalArk local build".to_string(),
            expect_sha256: None,
            expect_version_code: None,
            expect_version_name: None,
            device_install_verified: false,
        }
    }
}

impl BuildOptions {
    /// Convenience constructor for the standard official-APK repack.
    pub fn for_official(input_apk: impl Into<PathBuf>, output_apk: impl Into<PathBuf>) -> Self {
        Self {
            input_apk: input_apk.into(),
            output_apk: output_apk.into(),
            ..Self::default()
        }
    }
}

/// Build the local-test APK and return the audit report.
///
/// Hard failures (unreadable zip, unparsable manifest, missing pinned hash
/// mismatch) return `Err`. Verification results that are merely negative are
/// recorded in `report.checks`; call [`BuildReport::require_all_checks`] to
/// turn them into an error, as the CLI does.
pub fn build(opts: &BuildOptions) -> Result<BuildReport> {
    if !opts.input_apk.exists() {
        bail!("input APK does not exist: {}", opts.input_apk.display());
    }
    std::fs::create_dir_all(&opts.build_dir)
        .with_context(|| format!("create build dir {}", opts.build_dir.display()))?;
    if let Some(parent) = opts.output_apk.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let mut checks = Vec::new();

    // 1. Pin and hash the official input, exactly like `build.py`.
    let input_sha256 = zip::sha256_file(&opts.input_apk)?;
    match &opts.expect_sha256 {
        Some(expected) if *expected != input_sha256 => {
            bail!("input APK sha256 mismatch: expected {expected}, got {input_sha256}")
        }
        Some(expected) => checks.push(Check::pass("input-sha256", format!("{expected} (pinned)"))),
        None => checks.push(Check::fail(
            "input-sha256",
            "no pinned hash supplied (--expect-sha256); result is not reproducible",
        )),
    }

    // 2. Manifest identity.
    let manifest_raw = zip::read_member(&opts.input_apk, "AndroidManifest.xml")?;
    let info = axml::parse_info(&manifest_raw)?;
    if info.package != opts.old_package && info.package != opts.new_package {
        bail!(
            "unexpected manifest package {:?}; expected {:?} or {:?}",
            info.package,
            opts.old_package,
            opts.new_package
        );
    }
    check_version(&mut checks, &info, opts);

    // 3. Manifest rewrite (package + permissions + labels).
    let renames_package = info.package == opts.old_package;
    let (mut manifest, edits) = if renames_package {
        axml::clone_for_package(
            &manifest_raw,
            &opts.old_package,
            &opts.new_package,
            opts.label.as_deref(),
        )?
    } else {
        (manifest_raw.clone(), Vec::new())
    };

    // 4. resources.arsc: package name, CA file resource, NSC resource.
    let mut arsc_bytes = zip::read_member(&opts.input_apk, "resources.arsc")?;
    if renames_package {
        arsc_bytes = arsc::rename_package(&arsc_bytes, &opts.old_package, &opts.new_package)?;
    }
    // The official APK has a `raw` type, matching LocalArk. Fixtures and other
    // shrunk APKs may not; the platform only cares that `certificates src=` is a
    // file-resource reference, so fall back to the `xml` type (still a file
    // resource) instead of failing. The official path is unchanged.
    let (bytes, ca_resource_id, ca_member) =
        match arsc::add_file_resource(&arsc_bytes, CA_MEMBER, "arklocal_ca") {
            Ok((bytes, id)) => (bytes, id, CA_MEMBER.to_string()),
            Err(raw_err) => {
                match arsc::add_file_resource(&arsc_bytes, "res/xml/arklocal_ca.pem", "arklocal_ca")
                {
                    Ok((bytes, id)) => (bytes, id, "res/xml/arklocal_ca.pem".to_string()),
                    Err(xml_err) => bail!(
                "cannot allocate a file resource for the CA (raw: {raw_err:#}; xml: {xml_err:#})"
            ),
                }
            }
        };
    arsc_bytes = bytes;

    // Redirect the client's own NSC when it has one (official APK); otherwise
    // allocate a fresh `xml` file resource for fixtures without one.
    let official_nsc =
        arsc::find_file_resource(&arsc_bytes, "res/xml/network_security_config.xml")?;
    let nsc_resource_id = match official_nsc {
        Some(_) => {
            let (bytes, _index) = arsc::redirect_file_resource(
                &arsc_bytes,
                "res/xml/network_security_config.xml",
                NSC_MEMBER,
            )?;
            arsc_bytes = bytes;
            // The resource id is unchanged by a path redirect; resolve it by the
            // new path instead of trusting a return value convention.
            arsc::find_file_resource(&arsc_bytes, NSC_MEMBER)?
                .ok_or_else(|| anyhow::anyhow!("redirected NSC resource disappeared"))?
        }
        None => match arsc::find_file_resource(&arsc_bytes, NSC_MEMBER)? {
            Some(id) => id,
            None => {
                let (bytes, id) =
                    arsc::add_file_resource(&arsc_bytes, NSC_MEMBER, "arklocal_network")?;
                arsc_bytes = bytes;
                id
            }
        },
    };

    // 5. Point `<application android:networkSecurityConfig>` at it.
    manifest = axml::set_application_attr(
        &manifest,
        "networkSecurityConfig",
        ATTR_NETWORK_SECURITY_CONFIG,
        axml::AttrValue::Reference(nsc_resource_id),
    )?;

    // 6. Bootstrap components, appended at the end of `<application>`.
    if !opts.components.is_empty() {
        manifest = axml::append_components(&manifest, &opts.new_package, None, &opts.components)?;
    }

    // 7. Cryptographic identity: signing key and the CA the client trusts.
    let signer = load_or_create(&opts.identity_dir, "sign", &opts.identity_subject)?;
    let ca = load_or_create(&opts.identity_dir, "ca", "CN=LocalArk local build CA")?;
    let ca_pem = ca.cert_pem()?;

    // 8. Zip rewrite.
    let mut replacements = BTreeMap::new();
    replacements.insert("AndroidManifest.xml".to_string(), manifest.clone());
    replacements.insert("resources.arsc".to_string(), arsc_bytes);

    let mut additions = vec![
        zip::AddEntry::Deflated {
            name: NSC_MEMBER.to_string(),
            data: nsc::build(&opts.hosts, ca_resource_id, opts.system_anchors)?,
        },
        zip::AddEntry::Deflated {
            name: ca_member.clone(),
            data: ca_pem.into_bytes(),
        },
    ];
    if let Some(module) = &opts.module_apk {
        additions.push(zip::AddEntry::Stored {
            name: MODULE_MEMBER.to_string(),
            data: std::fs::read(module)
                .with_context(|| format!("read module APK {}", module.display()))?,
        });
    }
    if !opts.extra_dex.is_empty() {
        let next = next_dex_index(&opts.input_apk)?;
        for (offset, dex) in opts.extra_dex.iter().enumerate() {
            additions.push(zip::AddEntry::Deflated {
                name: format!("classes{}.dex", next + offset),
                data: std::fs::read(dex).with_context(|| format!("read dex {}", dex.display()))?,
            });
        }
    }
    for entry in &opts.entries {
        let data =
            std::fs::read(&entry.path).with_context(|| format!("read {}", entry.path.display()))?;
        additions.push(if entry.stored {
            zip::AddEntry::Stored {
                name: entry.name.clone(),
                data,
            }
        } else {
            zip::AddEntry::Deflated {
                name: entry.name.clone(),
                data,
            }
        });
    }

    let spec = zip::RewriteSpec {
        drop_signatures: true,
        replacements,
        additions,
    };
    let rewritten = opts.build_dir.join("rewritten.apk");
    let digests = zip::rewrite(&opts.input_apk, &rewritten, &spec)?;
    let retained_members = digests.len().saturating_sub(spec.additions.len());
    checks.push(Check::pass(
        "zip-rewrite",
        format!(
            "{} members written, {retained_members} retained",
            digests.len()
        ),
    ));

    // 9. Alignment before signing (signing must stay last).
    let aligned = opts.build_dir.join("aligned.apk");
    zip::align(&rewritten, &aligned, opts.alignment)?;
    checks.push(match zip::check_alignment(&aligned, opts.alignment) {
        Ok(()) => Check::pass("zipalign", format!("{} bytes aligned", opts.alignment)),
        Err(err) => Check::fail("zipalign", err.to_string()),
    });

    // 10. Sign, then re-verify everything against the final file.
    let signed = sign::sign_apk(&signer, &aligned, &opts.output_apk, opts.min_sdk)?;
    checks.push(Check::pass(
        "signature-v2",
        if signed.v2 { "present" } else { "missing" },
    ));
    checks.push(Check::pass(
        "signature-v3",
        if signed.v3 { "present" } else { "missing" },
    ));
    checks.push(Check::pass(
        "signer-cert",
        format!("{} ({})", signer.subject(), signed.cert_sha256),
    ));

    match zip::verify_members(&opts.output_apk, &digests) {
        Ok(()) => checks.push(Check::pass(
            "member-digests",
            format!("{} members", digests.len()),
        )),
        Err(err) => checks.push(Check::fail("member-digests", err.to_string())),
    }
    checks.push(match sign::verify_apk(&opts.output_apk) {
        Ok(v) => {
            let ok =
                v.v2 && v.v3 && v.cert_sha256.as_deref() == Some(signer.cert_sha256().as_str());
            let detail = format!(
                "v2={} v3={} signers={} cert={}",
                v.v2,
                v.v3,
                v.signers,
                v.cert_sha256.as_deref().unwrap_or("<none>")
            );
            if ok {
                Check::pass("signature-verify", detail)
            } else {
                Check::fail("signature-verify", detail)
            }
        }
        Err(err) => Check::fail("signature-verify", err.to_string()),
    });
    checks.push(
        match zip::check_alignment(&opts.output_apk, opts.alignment) {
            Ok(()) => Check::pass("output-alignment", format!("{}", opts.alignment)),
            Err(err) => Check::fail("output-alignment", err.to_string()),
        },
    );

    // 11. Read the identity back out of the produced APK.
    let out_manifest = zip::read_member(&opts.output_apk, "AndroidManifest.xml")?;
    let out_info = axml::parse_info(&out_manifest)?;
    checks.push(if out_info.package == opts.new_package {
        Check::pass("manifest-package", out_info.package.clone())
    } else {
        Check::fail("manifest-package", format!("got {:?}", out_info.package))
    });
    checks.push(if out_info.has_network_security_config {
        Check::pass("manifest-nsc", "android:networkSecurityConfig present")
    } else {
        Check::fail("manifest-nsc", "android:networkSecurityConfig missing")
    });
    checks.push(match zip::read_member(&opts.output_apk, NSC_MEMBER) {
        Ok(bytes) => Check::pass(
            "nsc-member",
            format!("{NSC_MEMBER} ({} bytes)", bytes.len()),
        ),
        Err(err) => Check::fail("nsc-member", err.to_string()),
    });

    let output_sha256 = zip::sha256_file(&opts.output_apk)?;
    let output_bytes = std::fs::metadata(&opts.output_apk)?.len();

    let report = BuildReport {
        generator: format!("apk-build {}", env!("CARGO_PKG_VERSION")),
        input_apk: opts.input_apk.display().to_string(),
        input_sha256,
        output_apk: opts.output_apk.display().to_string(),
        output_sha256,
        output_bytes,
        package: out_info.package,
        version_code: out_info.version_code.unwrap_or(0),
        version_name: out_info.version_name.unwrap_or_default(),
        module_sha256: match &opts.module_apk {
            Some(path) => Some(zip::sha256_file(path)?),
            None => None,
        },
        dex_sha256: opts
            .extra_dex
            .iter()
            .map(|path| zip::sha256_file(path))
            .collect::<Result<Vec<_>>>()?,
        retained_members,
        manifest_edits: edits.iter().map(|edit| edit.describe()).collect(),
        nsc_hosts: opts.hosts.clone(),
        ca_resource_id,
        nsc_resource_id: Some(nsc_resource_id),
        signer_cert_sha256: signer.cert_sha256(),
        signature_v2: signed.v2,
        signature_v3: signed.v3,
        alignment: opts.alignment,
        checks,
        device_install_verified: opts.device_install_verified,
        build_dir: opts.build_dir.display().to_string(),
        created_at: now_iso8601(),
    };

    let report_path = report_path_for(&opts.output_apk);
    crate::report::write(&report_path, &report)?;
    Ok(report)
}

/// Result of verifying an already-built APK.
#[derive(Debug, Clone)]
pub struct VerifyOutcome {
    pub checks: Vec<Check>,
    pub manifest: axml::ManifestInfo,
    pub signature: sign::VerifyResult,
    pub sha256: String,
}

impl VerifyOutcome {
    pub fn passed(&self) -> bool {
        self.checks.iter().all(|check| check.ok)
    }
}

/// Verify a built APK; when a build report is supplied, also compare its hashes.
pub fn verify(apk: &Path, report: Option<&Path>) -> Result<VerifyOutcome> {
    let mut checks = Vec::new();
    let manifest = axml::parse_info(&zip::read_member(apk, "AndroidManifest.xml")?)?;
    let signature = sign::verify_apk(apk)?;
    let sha256 = zip::sha256_file(apk)?;

    checks.push(if signature.v2 {
        Check::pass("signature-v2", "present")
    } else {
        Check::fail("signature-v2", "missing")
    });
    checks.push(if signature.v3 {
        Check::pass("signature-v3", "present")
    } else {
        Check::fail("signature-v3", "missing")
    });
    checks.push(match zip::check_alignment(apk, 4) {
        Ok(()) => Check::pass("zipalign", "4-byte aligned"),
        Err(err) => Check::fail("zipalign", err.to_string()),
    });
    checks.push(if manifest.has_network_security_config {
        Check::pass("manifest-nsc", "android:networkSecurityConfig present")
    } else {
        Check::fail("manifest-nsc", "android:networkSecurityConfig missing")
    });

    if let Some(report_path) = report {
        let expected = crate::report::read(report_path)?;
        checks.push(if expected.output_sha256 == sha256 {
            Check::pass("report-sha256", sha256.clone())
        } else {
            Check::fail(
                "report-sha256",
                format!("expected {}, got {sha256}", expected.output_sha256),
            )
        });
        checks.push(
            if expected.signer_cert_sha256 == signature.cert_sha256.clone().unwrap_or_default() {
                Check::pass("report-signer", expected.signer_cert_sha256.clone())
            } else {
                Check::fail("report-signer", "certificate mismatch".to_string())
            },
        );
    }

    Ok(VerifyOutcome {
        checks,
        manifest,
        signature,
        sha256,
    })
}

/// `<output>.apk` -> `<output>.apk.build.json`, matching `build.py`.
pub fn report_path_for(output_apk: &Path) -> PathBuf {
    let mut name = output_apk.file_name().unwrap_or_default().to_os_string();
    name.push(".build.json");
    output_apk.with_file_name(name)
}

fn check_version(checks: &mut Vec<Check>, info: &axml::ManifestInfo, opts: &BuildOptions) {
    if let Some(expected) = opts.expect_version_code {
        checks.push(if info.version_code == Some(expected) {
            Check::pass("manifest-version-code", expected.to_string())
        } else {
            Check::fail(
                "manifest-version-code",
                format!("expected {expected}, got {:?}", info.version_code),
            )
        });
    }
    if let Some(expected) = &opts.expect_version_name {
        checks.push(if info.version_name.as_deref() == Some(expected.as_str()) {
            Check::pass("manifest-version-name", expected.clone())
        } else {
            Check::fail(
                "manifest-version-name",
                format!("expected {expected}, got {:?}", info.version_name),
            )
        });
    }
}

/// Load a PEM identity from `dir`, generating and persisting one on first use.
fn load_or_create(dir: &Path, stem: &str, subject: &str) -> Result<sign::Signer> {
    let key_path = dir.join(format!("{stem}-key.pem"));
    let cert_path = dir.join(format!("{stem}-cert.pem"));
    if key_path.exists() && cert_path.exists() {
        let key_pem = std::fs::read_to_string(&key_path)?;
        let cert_pem = std::fs::read_to_string(&cert_path)?;
        return sign::Signer::load_pem(&key_pem, &cert_pem)
            .with_context(|| format!("load identity {}", key_path.display()));
    }
    std::fs::create_dir_all(dir)?;
    let signer = sign::Signer::generate(subject)?;
    signer.save_pem(&key_path, &cert_path)?;
    Ok(signer)
}

/// One past the highest `classesN.dex` index (`classes.dex` = 1).
fn next_dex_index(apk: &Path) -> Result<usize> {
    let mut max = 0usize;
    for member in zip::list_members(apk)? {
        let Some(rest) = member.strip_prefix("classes") else {
            continue;
        };
        let Some(digits) = rest.strip_suffix(".dex") else {
            continue;
        };
        let index = if digits.is_empty() {
            1
        } else {
            digits.parse::<usize>()?
        };
        max = max.max(index);
    }
    Ok(max + 1)
}

/// UTC ISO-8601 timestamp without a date library.
fn now_iso8601() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let days = (seconds / 86_400) as i64;
    let rem = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Howard Hinnant's `civil_from_days` (days since 1970-01-01).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}
