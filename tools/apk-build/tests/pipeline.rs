//! End-to-end repack test on a real (small) APK fixture.
//!
//! The official 1.5 GB client is not in the repository, so this test uses a
//! copied fixture at `tmp/fixtures/repack-input.apk` (git-ignored). When the
//! fixture is absent the test is skipped: nothing here fakes a build.
//!
//! `APK_BUILD_FIXTURE` overrides the fixture path.
//!
//! The fixture only has to be a real Android APK with `AndroidManifest.xml` and
//! `resources.arsc`; the repack renames whatever package it finds, allocates the
//! CA/NSC file resources under the `xml` type (no `raw` type needed), adds
//! `android:networkSecurityConfig`, repacks, aligns, signs v2+v3 and verifies.

use std::path::{Path, PathBuf};

use apk_build::build::{self, BuildOptions};
use apk_build::{axml, zip};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crate lives at <root>/tools/apk-build")
        .to_path_buf()
}

fn fixture() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("APK_BUILD_FIXTURE") {
        let path = PathBuf::from(explicit);
        return path.exists().then_some(path);
    }
    let path = repo_root().join("tmp/fixtures/repack-input.apk");
    path.exists().then_some(path)
}

#[test]
fn builds_and_verifies_a_fixture_apk() {
    let Some(fixture) = fixture() else {
        eprintln!("skipping: no fixture at tmp/fixtures/repack-input.apk (set APK_BUILD_FIXTURE)");
        return;
    };

    let root = repo_root();
    let work = root.join("tmp/apk-build-test/pipeline");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();

    let input_sha256 = zip::sha256_file(&fixture).unwrap();
    let info = axml::parse_info(&zip::read_member(&fixture, "AndroidManifest.xml").unwrap())
        .expect("fixture manifest must parse");
    assert!(!info.package.is_empty());

    let module = work.join("module-placeholder.bin");
    std::fs::write(&module, b"placeholder module payload\n").unwrap();
    let dex = work.join("extra.dex");
    std::fs::write(&dex, b"dex\n035\0placeholder\n").unwrap();

    let opts = BuildOptions {
        input_apk: fixture.clone(),
        output_apk: work.join("out.apk"),
        build_dir: work.join("stage"),
        identity_dir: work.join("identity"),
        old_package: info.package.clone(),
        new_package: format!("{}.dtnext", info.package),
        label: Some("DoctorateNext local test".to_string()),
        hosts: vec!["127.0.0.1".to_string(), "localhost".to_string()],
        module_apk: Some(module),
        extra_dex: vec![dex],
        expect_sha256: Some(input_sha256),
        expect_version_code: info.version_code,
        expect_version_name: info.version_name.clone(),
        ..BuildOptions::default()
    };

    let report = build::build(&opts).expect("repack pipeline");
    report.require_all_checks().unwrap_or_else(|err| panic!("{err:#}"));

    assert_eq!(report.package, opts.new_package);
    assert_eq!(report.version_code, info.version_code.unwrap_or(0));
    assert!(report.signature_v2 && report.signature_v3);
    assert!(!report.device_install_verified, "device install is never claimed");
    assert!(report.retained_members > 10);
    assert!(opts.output_apk.exists());
    assert!(build::report_path_for(&opts.output_apk).exists());

    // The output must re-parse as the renamed package with the NSC attribute.
    let out_info =
        axml::parse_info(&zip::read_member(&opts.output_apk, "AndroidManifest.xml").unwrap()).unwrap();
    assert_eq!(out_info.package, opts.new_package);
    assert!(out_info.has_network_security_config);
    assert_eq!(out_info.version_code, info.version_code);

    // Report hash must be the hash of the signed file.
    assert_eq!(report.output_sha256, zip::sha256_file(&opts.output_apk).unwrap());

    // Independent verification entry point.
    let verified = build::verify(&opts.output_apk, Some(&build::report_path_for(&opts.output_apk)))
        .expect("verify");
    assert!(verified.passed(), "{:?}", verified.checks);
    assert_eq!(verified.manifest.package, opts.new_package);
    assert!(verified.signature.v2 && verified.signature.v3);

    // The injected payloads must survive repacking with their exact bytes.
    assert_eq!(zip::read_member(&opts.output_apk, "assets/arklocal/module.apk").unwrap(), b"placeholder module payload\n");
    assert_eq!(report.dex_sha256.len(), 1);
}

#[test]
fn verify_rejects_a_tampered_apk() {
    let Some(fixture) = fixture() else {
        eprintln!("skipping: no fixture (set APK_BUILD_FIXTURE)");
        return;
    };
    // Sign the unmodified fixture (it has its own signature block, so re-signing
    // must strip it first; sign_apk rejects inputs that already carry one).
    let root = repo_root();
    let work = root.join("tmp/apk-build-test/tamper");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();

    let stripped = work.join("stripped.apk");
    let spec = zip::RewriteSpec { drop_signatures: true, ..Default::default() };
    zip::rewrite(&fixture, &stripped, &spec).unwrap();

    let identity = work.join("identity");
    std::fs::create_dir_all(&identity).unwrap();
    let signer = apk_build::sign::Signer::generate("CN=tamper test").unwrap();
    signer
        .save_pem(&identity.join("sign-key.pem"), &identity.join("sign-cert.pem"))
        .unwrap();
    let signed = work.join("signed.apk");
    let result = apk_build::sign::sign_apk(&signer, &stripped, &signed, 28).expect("sign");
    assert!(result.v2 && result.v3);

    // Flip one byte in the central directory (covered by the v2/v3 digest) and
    // expect a verification failure rather than a panic.
    let mut bytes = std::fs::read(&signed).unwrap();
    let cd = bytes
        .windows(4)
        .position(|window| window == b"PK\x01\x02")
        .expect("central directory signature");
    bytes[cd + 10] ^= 0xff;
    let tampered = work.join("tampered.apk");
    std::fs::write(&tampered, bytes).unwrap();
    let verified = apk_build::sign::verify_apk(&tampered);
    match verified {
        Ok(outcome) => assert!(!(outcome.v2 && outcome.v3), "tampered apk must not verify"),
        Err(_) => {}
    }
}
