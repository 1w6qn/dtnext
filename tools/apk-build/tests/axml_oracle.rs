//! Byte-for-byte oracle tests against the LocalArk Python reference
//! implementations.
//!
//! The Python reference lives in `tmp/apk-ref/` (GPL-3.0, fetched from the
//! upstream repository) and is driven by `tmp/apk-oracle/oracle.py`. For each
//! case the Rust output is compared to a baked-in SHA-256 of the reference
//! output; when `python` is available the reference is re-run live and the
//! raw bytes are compared as well.
//!
//! Fixture APKs are expected under `D:\develop\kernelsu\dist` (override with
//! `APK_BUILD_FIXTURE_DIR`). When a fixture is missing the test skips that
//! case instead of failing, so the suite still works on machines without the
//! external APKs.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use apk_build::{axml, nsc};
use sha2::{Digest, Sha256};

/// Fixtures and the SHA-256 of the reference outputs for the default
/// transformation (`old` = the fixture's own package, `new` = `old + ".localtest"`,
/// `label = "明日方舟 本地测试"`).
struct Fixture {
    apk: &'static str,
    manifest_sha256: &'static str,
    clone_sha256: &'static str,
    append_sha256: &'static str,
}

const FIXTURES: [Fixture; 2] = [
    Fixture {
        apk: "KernelSU_Next_v3.4.0_33294-release.apk",
        manifest_sha256: "0f2807b3c55739aa944a99437a9cfe2ff2b69e77ae1c7a3fb7e3b8aa83c7c149",
        clone_sha256: "9d2cb99033ba3fb80ee4f75c812fd2ff731deed469834baf989bb11e44ebdbc9",
        append_sha256: "d8626c7b1655b671511a407e5372f83f676d156feb278629fd550daa172707fb",
    },
    Fixture {
        apk: "APatch_11282-release.apk",
        manifest_sha256: "a08d5303144084490a13e169af827e3a0eccf475ddfa41d13f87877a59bae45a",
        clone_sha256: "3c6cdd93ad0e223ae6a9b0cb89a9e3f85b72eec6e28ef1154e9833354e9078a6",
        append_sha256: "0a58bc1db5d61a048b6e7a2e86ea3dc3cb8a10ec33a4e709722f08bd3c97f3cf",
    },
];

const BAKED_LABEL: &str = "明日方舟 本地测试";
const CA_RESOURCE_ID: u32 = 0x7f0e_0002;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crate lives in <repo>/tools/apk-build")
        .to_path_buf()
}

fn fixture_dir() -> PathBuf {
    match std::env::var_os("APK_BUILD_FIXTURE_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(r"D:\develop\kernelsu\dist"),
    }
}

/// Extract `AndroidManifest.xml` from a fixture APK, or `None` when the APK is
/// not present on this machine.
fn read_manifest(apk: &Path) -> Option<Vec<u8>> {
    if !apk.is_file() {
        eprintln!("[skip] fixture not found: {}", apk.display());
        return None;
    }
    let file = fs::File::open(apk).expect("open fixture apk");
    let mut archive = zip::ZipArchive::new(file).expect("read fixture apk as zip");
    let mut entry = archive
        .by_name("AndroidManifest.xml")
        .expect("fixture apk must contain AndroidManifest.xml");
    let mut raw = Vec::new();
    entry.read_to_end(&mut raw).expect("read manifest entry");
    Some(raw)
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The component set the reference implementation appends.
fn bootstrap_components(package: &str) -> Vec<axml::ComponentSpec> {
    vec![
        axml::ComponentSpec {
            kind: axml::ComponentKind::Provider,
            name: "com.codex.arklocal.bootstrap.BootstrapProvider".to_string(),
            exported: false,
            authorities: Some(format!("{package}.arklocal.bootstrap")),
            init_order: Some(1999),
            theme: None,
        },
        axml::ComponentSpec {
            kind: axml::ComponentKind::Activity,
            name: "com.codex.arklocal.bootstrap.ExportActivity".to_string(),
            exported: false,
            authorities: None,
            init_order: None,
            theme: Some(0x0103_0010),
        },
    ]
}

// ---------------------------------------------------------------------------
// Live Python reference harness
// ---------------------------------------------------------------------------

fn python_executable() -> Option<String> {
    if let Some(explicit) = std::env::var_os("APK_BUILD_PYTHON") {
        return Some(explicit.to_string_lossy().into_owned());
    }
    let output = Command::new("python").arg("--version").output().ok()?;
    output.status.success().then(|| "python".to_string())
}

fn oracle_script() -> Option<PathBuf> {
    let script = repo_root().join("tmp/apk-oracle/oracle.py");
    script.is_file().then_some(script)
}

/// Scratch directory for one live-oracle case.
fn oracle_workdir(name: &str) -> PathBuf {
    let dir = repo_root().join("tmp/oracle-rust").join(name);
    fs::create_dir_all(&dir).expect("create oracle scratch dir");
    dir
}

fn run_oracle(args: &[String]) {
    let python = python_executable().expect("checked by caller");
    let script = oracle_script().expect("checked by caller");
    let output = Command::new(&python)
        .arg(&script)
        .args(args)
        .output()
        .expect("spawn python oracle");
    assert!(
        output.status.success(),
        "python oracle {args:?} failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Whether live oracle comparison is possible.
fn live_oracle_available() -> bool {
    if std::env::var_os("APK_BUILD_ORACLE_OFFLINE").is_some() {
        return false;
    }
    let available = python_executable().is_some() && oracle_script().is_some();
    if !available {
        eprintln!("[skip] live python oracle unavailable; baked SHA-256 only");
    }
    available
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn clone_and_append_match_python_reference() {
    let live = live_oracle_available();

    for fixture in &FIXTURES {
        let path = fixture_dir().join(fixture.apk);
        let Some(raw) = read_manifest(&path) else {
            continue;
        };
        assert_eq!(
            sha256_hex(&raw),
            fixture.manifest_sha256,
            "{}: fixture manifest bytes changed",
            fixture.apk
        );

        let info = axml::parse_info(&raw).expect("parse fixture manifest");
        let old = info.package.clone();
        let new = format!("{old}.localtest");

        let (cloned, edits) =
            axml::clone_for_package(&raw, &old, &new, Some(BAKED_LABEL)).expect("clone");
        assert_eq!(
            sha256_hex(&cloned),
            fixture.clone_sha256,
            "{}: clone_for_package differs from the Python reference",
            fixture.apk
        );
        assert!(
            edits
                .iter()
                .any(|edit| edit.tag == "manifest" && edit.attribute == "package"),
            "clone must report the package edit"
        );
        assert!(
            edits
                .iter()
                .any(|edit| edit.tag == "application" && edit.attribute == "label"),
            "clone must report the application label edit"
        );

        let cloned_info = axml::parse_info(&cloned).expect("parse cloned manifest");
        assert_eq!(cloned_info.package, new);
        assert_eq!(cloned_info.label.as_deref(), Some(BAKED_LABEL));

        let appended = axml::append_components(&cloned, &new, None, &bootstrap_components(&new))
            .expect("append components");
        assert_eq!(
            sha256_hex(&appended),
            fixture.append_sha256,
            "{}: append_components differs from the Python reference",
            fixture.apk
        );
        let appended_info = axml::parse_info(&appended).expect("parse appended manifest");
        assert_eq!(appended_info.package, new);
        assert!(
            appended_info.tags.iter().any(|tag| tag == "provider"),
            "appended manifest must contain the bootstrap provider"
        );
        assert_eq!(
            axml::application_attr(&appended, "networkSecurityConfig").unwrap(),
            axml::application_attr(&cloned, "networkSecurityConfig").unwrap(),
            "append must not touch android:networkSecurityConfig"
        );

        if !live {
            continue;
        }

        let workdir = oracle_workdir(&fixture.apk.replace(".apk", ""));
        let workdir_arg = workdir.to_string_lossy().into_owned();
        run_oracle(&[
            "extract".to_string(),
            path.to_string_lossy().into_owned(),
            workdir_arg.clone(),
        ]);
        let raw_path = workdir.join("manifest.raw");
        // The extracted manifest must be the one we analyzed.
        assert_eq!(fs::read(&raw_path).expect("python extracted manifest"), raw);

        run_oracle(&[
            "clone".to_string(),
            raw_path.to_string_lossy().into_owned(),
            workdir_arg.clone(),
            old.clone(),
            new.clone(),
            BAKED_LABEL.to_string(),
        ]);
        let cloned_path = workdir.join("manifest.cloned.label");
        let python_cloned = fs::read(&cloned_path).expect("python cloned manifest");
        assert_eq!(
            python_cloned, cloned,
            "{}: clone bytes differ from the live Python reference",
            fixture.apk
        );

        // Compare the reported edit list too.
        let edits_json = fs::read_to_string(workdir.join("manifest.cloned.label.edits.json"))
            .expect("python edits json");
        let expected_edits: serde_json::Value =
            serde_json::from_str(&edits_json).expect("edits json parses");
        let expected_edits = expected_edits.as_array().expect("edits json is an array");
        assert_eq!(expected_edits.len(), edits.len(), "edit count");
        for (expected, actual) in expected_edits.iter().zip(edits.iter()) {
            assert_eq!(expected["tag"].as_str().unwrap(), actual.tag);
            assert_eq!(expected["attribute"].as_str().unwrap(), actual.attribute);
            assert_eq!(expected["before"].as_str(), actual.before.as_deref());
            assert_eq!(expected["after"].as_str(), actual.after.as_deref());
        }

        run_oracle(&[
            "append".to_string(),
            cloned_path.to_string_lossy().into_owned(),
            workdir_arg.clone(),
            new.clone(),
        ]);
        let python_appended =
            fs::read(workdir.join("manifest.appended")).expect("python appended manifest");
        assert_eq!(
            python_appended, appended,
            "{}: append bytes differ from the live Python reference",
            fixture.apk
        );
    }
}

#[test]
fn append_with_label_matches_python_reference() {
    // The label branch rewrites every attribute that shares the application
    // label's typed value, so it is worth an oracle case of its own.
    let live = live_oracle_available();
    let Some(raw) = read_manifest(&fixture_dir().join(FIXTURES[0].apk)) else {
        return;
    };
    let info = axml::parse_info(&raw).unwrap();
    let old = info.package;
    let new = format!("{old}.localtest");
    let (cloned, _) = axml::clone_for_package(&raw, &old, &new, Some(BAKED_LABEL)).unwrap();

    let appended = axml::append_components(&cloned, &new, Some("本地测试"), &bootstrap_components(&new))
        .expect("append with label");
    assert_eq!(
        sha256_hex(&appended),
        "0c2b1cd7a3ebe702b6150e54e828627d041dd2b9be7c766c8776e64f17a75e10",
        "append_components(app_label) differs from the Python reference"
    );
    assert_eq!(
        axml::application_attr(&appended, "label").unwrap(),
        Some(axml::AttrValue::String("本地测试".to_string()))
    );

    if !live {
        return;
    }
    let workdir = oracle_workdir("append-label");
    let workdir_arg = workdir.to_string_lossy().into_owned();
    let cloned_path = workdir.join("manifest.cloned.label");
    fs::write(&cloned_path, &cloned).expect("write cloned manifest");
    run_oracle(&[
        "append".to_string(),
        cloned_path.to_string_lossy().into_owned(),
        workdir_arg,
        new,
        "本地测试".to_string(),
    ]);
    let python_appended =
        fs::read(workdir.join("manifest.appended_label")).expect("python appended manifest");
    assert_eq!(python_appended, appended);
}

#[test]
fn nsc_matches_python_reference() {
    let live = live_oracle_available();
    let cases: [(&str, &[&str], bool, &str); 4] = [
        (
            "default",
            &[],
            false,
            "3241049db03db5f4fcfe2f886e6b244716db47221d546d7d0107d60b8861055d",
        ),
        (
            "default",
            &[],
            true,
            "72373d88814f0717b88b8fe16e48e8e2663484a823ba1440a060e5555ed411d8",
        ),
        (
            "custom",
            &["127.0.0.1", "localhost", "as.hypergryph.com"],
            false,
            "55bbc25610434c827fb263f85448d653b1870b17d610056799c512dd220310b1",
        ),
        (
            "custom",
            &["127.0.0.1", "localhost", "as.hypergryph.com"],
            true,
            "e125c8975d2d8845ddf35234b852237fa1b0a1132d793d2a2547ddb3b36e7462",
        ),
    ];

    for (which, hosts, system_anchors, expected_sha) in cases {
        let host_list: Vec<String> = hosts.iter().map(|host| host.to_string()).collect();
        let document = nsc::build(&host_list, CA_RESOURCE_ID, system_anchors).expect("build nsc");
        assert_eq!(
            sha256_hex(&document),
            expected_sha,
            "nsc ({which}, system_anchors={system_anchors}) differs from the Python reference"
        );

        if !live {
            continue;
        }
        let workdir = oracle_workdir(&format!("nsc-{which}-{system_anchors}"));
        let mut args = vec![
            "nsc".to_string(),
            workdir.to_string_lossy().into_owned(),
            which.to_string(),
            system_anchors.to_string(),
        ];
        args.extend(hosts.iter().map(|host| host.to_string()));
        run_oracle(&args);
        let python_document = fs::read(
            workdir.join(format!("nsc.{which}.{system_anchors}.xml")),
        )
        .expect("python nsc document");
        assert_eq!(
            python_document, document,
            "nsc ({which}, system_anchors={system_anchors}) differs from the live Python reference"
        );
    }
}

/// Compare with the reference files the Lead generated in `tmp/oracle-ksu/`.
#[test]
fn lead_reference_files_match() {
    let dir = repo_root().join("tmp/oracle-ksu");
    let Some(raw) = read_manifest(&fixture_dir().join(FIXTURES[0].apk)) else {
        return;
    };

    let clone_path = dir.join("manifest_clone.bin");
    if clone_path.is_file() {
        let (cloned, _) = axml::clone_for_package(
            &raw,
            "com.rifsxd.ksunext",
            "com.rifsxd.ksunext.dtnext",
            Some(BAKED_LABEL),
        )
        .unwrap();
        assert_eq!(
            cloned,
            fs::read(&clone_path).unwrap(),
            "tmp/oracle-ksu/manifest_clone.bin"
        );

        let appended_path = dir.join("manifest_appended.bin");
        if appended_path.is_file() {
            let appended = axml::append_components(
                &cloned,
                "com.rifsxd.ksunext.dtnext",
                Some("明日方舟"),
                &bootstrap_components("com.rifsxd.ksunext.dtnext"),
            )
            .unwrap();
            assert_eq!(
                appended,
                fs::read(&appended_path).unwrap(),
                "tmp/oracle-ksu/manifest_appended.bin"
            );
        }
    }

    let nsc_path = dir.join("nsc.bin");
    if nsc_path.is_file() {
        let hosts: Vec<String> = [
            "127.0.0.1",
            "localhost",
            "as.hypergryph.com",
            "game-config.hypergryph.com",
            "ak-conf.hypergryph.com",
        ]
        .iter()
        .map(|host| host.to_string())
        .collect();
        let document = nsc::build(&hosts, CA_RESOURCE_ID, true).unwrap();
        assert_eq!(
            document,
            fs::read(&nsc_path).unwrap(),
            "tmp/oracle-ksu/nsc.bin"
        );
    }
}

// ---------------------------------------------------------------------------
// set_application_attr on real manifests
// ---------------------------------------------------------------------------

#[test]
fn set_network_security_config_on_real_manifest() {
    for fixture in &FIXTURES {
        let Some(raw) = read_manifest(&fixture_dir().join(fixture.apk)) else {
            continue;
        };

        // Both fixtures already carry android:networkSecurityConfig, so this
        // first checks the overwrite branch on the untouched document.
        let info = axml::parse_info(&raw).unwrap();
        assert!(
            info.has_network_security_config,
            "{}: expected the fixture to already have android:networkSecurityConfig",
            fixture.apk
        );
        let overwritten = axml::set_application_attr(
            &raw,
            "networkSecurityConfig",
            axml::ATTR_NETWORK_SECURITY_CONFIG,
            axml::AttrValue::Reference(0x7f0e_0002),
        )
        .unwrap();
        assert_eq!(
            overwritten.len(),
            raw.len(),
            "{}: overwriting an existing attribute must not resize the document",
            fixture.apk
        );
        assert_eq!(
            axml::application_attr(&overwritten, "networkSecurityConfig").unwrap(),
            Some(axml::AttrValue::Reference(0x7f0e_0002))
        );

        // Strip the attribute, then exercise the add branch.
        let stripped = strip_application_attribute(&raw, "networkSecurityConfig")
            .expect("fixture has android:networkSecurityConfig to strip");
        let stripped_info = axml::parse_info(&stripped).unwrap();
        assert!(!stripped_info.has_network_security_config);
        assert_eq!(
            axml::application_attr(&stripped, "networkSecurityConfig").unwrap(),
            None
        );

        let added = axml::set_application_attr(
            &stripped,
            "networkSecurityConfig",
            axml::ATTR_NETWORK_SECURITY_CONFIG,
            axml::AttrValue::Reference(0x7f0e_0001),
        )
        .unwrap();
        assert_eq!(
            added.len(),
            stripped.len() + 20,
            "{}: adding one attribute adds exactly 20 bytes",
            fixture.apk
        );
        let added_info = axml::parse_info(&added).unwrap();
        assert!(added_info.has_network_security_config);
        assert_eq!(
            axml::application_attr(&added, "networkSecurityConfig").unwrap(),
            Some(axml::AttrValue::Reference(0x7f0e_0001))
        );
        // The result of the add branch can be overwritten in place again, and
        // parse_info still sees a well-formed document.
        let again = axml::set_application_attr(
            &added,
            "networkSecurityConfig",
            axml::ATTR_NETWORK_SECURITY_CONFIG,
            axml::AttrValue::Reference(0x7f0e_0002),
        )
        .unwrap();
        assert_eq!(again.len(), added.len());
        assert_eq!(
            axml::application_attr(&again, "networkSecurityConfig").unwrap(),
            Some(axml::AttrValue::Reference(0x7f0e_0002))
        );
        assert_eq!(axml::parse_info(&again).unwrap().package, info.package);
    }
}

// ---------------------------------------------------------------------------
// Test-local AXML reader used only to strip an attribute from a real manifest
// (the crate intentionally has no delete operation).
// ---------------------------------------------------------------------------

fn read_u16_at(raw: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([raw[at], raw[at + 1]])
}

fn read_u32_at(raw: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([raw[at], raw[at + 1], raw[at + 2], raw[at + 3]])
}

fn write_u16_at(raw: &mut [u8], at: usize, value: u16) {
    raw[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn write_u32_at(raw: &mut [u8], at: usize, value: u32) {
    raw[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// Decode one UTF-8 string-pool length prefix (1 or 2 bytes, high bit marker).
fn read_len8(raw: &[u8], at: usize) -> (usize, usize) {
    let first = raw[at];
    if first & 0x80 == 0 {
        (first as usize, at + 1)
    } else {
        (
            (((first & 0x7f) as usize) << 8) | raw[at + 1] as usize,
            at + 2,
        )
    }
}

/// Decode the single string pool of `raw` (`utf8` flag selects the encoding).
fn decode_pool(raw: &[u8]) -> Vec<String> {
    let mut pool_at = 8;
    let mut pool = None;
    while pool_at < raw.len() {
        let kind = read_u16_at(raw, pool_at);
        let size = read_u32_at(raw, pool_at + 4) as usize;
        if kind == 0x0001 {
            pool = Some(pool_at);
            break;
        }
        pool_at += size;
    }
    let pool_at = pool.expect("document has a string pool");
    let count = read_u32_at(raw, pool_at + 8) as usize;
    let flags = read_u32_at(raw, pool_at + 16);
    let strings_start = read_u32_at(raw, pool_at + 20) as usize;
    let utf8 = flags & 0x100 != 0;
    let mut strings = Vec::with_capacity(count);
    for index in 0..count {
        let at = pool_at + strings_start + read_u32_at(raw, pool_at + 28 + 4 * index) as usize;
        if utf8 {
            let (_units, at) = read_len8(raw, at);
            let (length, at) = read_len8(raw, at);
            strings.push(String::from_utf8(raw[at..at + length].to_vec()).unwrap());
        } else {
            let first = read_u16_at(raw, at);
            let (units, at) = if first & 0x8000 == 0 {
                (first as usize, at + 2)
            } else {
                let second = read_u16_at(raw, at + 2);
                (((((first & 0x7fff) as usize) << 16) | second as usize), at + 4)
            };
            let units: Vec<u16> = raw[at..at + units * 2]
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            strings.push(String::from_utf16(&units).unwrap());
        }
    }
    strings
}

/// Remove one attribute from the `application` start element, shrinking the
/// chunk and the document header accordingly. Test-only helper.
fn strip_application_attribute(raw: &[u8], attribute: &str) -> Option<Vec<u8>> {
    let strings = decode_pool(raw);
    let mut offset = 8;
    while offset < raw.len() {
        let kind = read_u16_at(raw, offset);
        let size = read_u32_at(raw, offset + 4) as usize;
        if kind == 0x0102 {
            let tag = &strings[read_u32_at(raw, offset + 20) as usize];
            if tag == "application" {
                let attribute_start = read_u16_at(raw, offset + 24) as usize;
                let attribute_size = read_u16_at(raw, offset + 26) as usize;
                let count = read_u16_at(raw, offset + 28) as usize;
                for slot in 0..count {
                    let at = offset + 16 + attribute_start + attribute_size * slot;
                    let name = &strings[read_u32_at(raw, at + 4) as usize];
                    if name == attribute {
                        let mut out = raw.to_vec();
                        out.drain(at..at + attribute_size);
                        write_u32_at(&mut out, offset + 4, (size - attribute_size) as u32);
                        write_u16_at(&mut out, offset + 28, (count - 1) as u16);
                        write_u32_at(&mut out, 4, (raw.len() - attribute_size) as u32);
                        return Some(out);
                    }
                }
            }
        }
        offset += size;
    }
    None
}
