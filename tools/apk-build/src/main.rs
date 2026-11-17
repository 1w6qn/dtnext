//! `apk-build` CLI: repack an official APK into a local-test APK, then verify
//! the result and emit `<output>.build.json`.
//!
//! ```text
//! apk-build keygen --out-dir tmp/apk-build/identity
//! apk-build build --input official.apk --output dist/LocalArklike.apk \
//!     --expect-sha256 241ef... --expect-version-code 210 \
//!     --module-apk module.apk --dex classes7.dex \
//!     --stored assets/arklocal/payload.zip=payload.zip
//! apk-build verify --apk dist/LocalArklike.apk --report dist/LocalArklike.apk.build.json
//! apk-build inspect --apk dist/LocalArklike.apk
//! ```

use std::path::PathBuf;

use anyhow::Result;
use clap::{Args, Parser, Subcommand};

use apk_build::build::{self, BuildOptions, InputEntry};
use apk_build::{arsc, axml, report, sign, zip};

#[derive(Parser)]
#[command(
    name = "apk-build",
    version,
    about = "Repack an Arknights APK into a local-test APK"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Generate (or overwrite) a signing identity in PEM form.
    Keygen(KeygenArgs),
    /// Repack an APK and write `<output>.build.json`.
    Build(BuildArgs),
    /// Verify signatures, alignment and manifest identity; compare a report.
    Verify(VerifyArgs),
    /// Print manifest/resources/signature facts about an APK.
    Inspect(InspectArgs),
}

#[derive(Args)]
struct KeygenArgs {
    /// Directory for `sign-key.pem`, `sign-cert.pem`, `ca-key.pem`, `ca-cert.pem`.
    #[arg(long, default_value = "tmp/apk-build/identity")]
    out_dir: PathBuf,
    /// Certificate subject for the signing identity.
    #[arg(long, default_value = "CN=LocalArk local build")]
    subject: String,
    /// Overwrite an existing identity.
    #[arg(long)]
    force: bool,
}

#[derive(Args)]
struct BuildArgs {
    /// Official client APK.
    #[arg(long)]
    input: PathBuf,
    /// Output APK path.
    #[arg(long)]
    output: PathBuf,
    /// Scratch directory for intermediate zips.
    #[arg(long, default_value = "tmp/apk-build")]
    build_dir: PathBuf,
    /// Directory holding the PEM identities.
    #[arg(long, default_value = "tmp/apk-build/identity")]
    identity_dir: PathBuf,
    /// Source package name.
    #[arg(long, default_value = build::OFFICIAL_PACKAGE)]
    old_package: String,
    /// Destination package name.
    #[arg(long, default_value = build::LOCAL_PACKAGE)]
    new_package: String,
    /// Application label applied to the shared label string (omit to keep).
    #[arg(long, default_value = "明日方舟 本地测试")]
    label: String,
    /// Hosts covered by the generated `domain-config` (repeatable; replaces the
    /// default list when given).
    #[arg(long = "host")]
    hosts: Vec<String>,
    /// Module APK injected at `assets/arklocal/module.apk` (stored).
    #[arg(long)]
    module_apk: Option<PathBuf>,
    /// Dex file appended as the next `classesN.dex` (repeatable).
    #[arg(long = "dex")]
    dex: Vec<PathBuf>,
    /// Extra deflated member, `NAME=PATH` (repeatable).
    #[arg(long = "asset")]
    asset: Vec<String>,
    /// Extra stored member, `NAME=PATH` (repeatable).
    #[arg(long = "stored")]
    stored: Vec<String>,
    /// Bootstrap provider class appended to `<application>` (repeatable).
    #[arg(long = "provider")]
    provider: Vec<String>,
    /// Bootstrap activity class appended to `<application>` (repeatable).
    #[arg(long = "activity")]
    activity: Vec<String>,
    /// Required input APK sha256; the build aborts when it does not match.
    #[arg(long)]
    expect_sha256: Option<String>,
    /// Required `android:versionCode`, recorded as a check.
    #[arg(long)]
    expect_version_code: Option<u32>,
    /// Required `android:versionName`, recorded as a check.
    #[arg(long)]
    expect_version_name: Option<String>,
    /// v3 signer minSdkVersion.
    #[arg(long, default_value_t = 28)]
    min_sdk: u32,
    /// `zipalign -p` alignment for stored data.
    #[arg(long, default_value_t = 4)]
    alignment: u32,
    /// Do not trust platform anchors in the base-config.
    #[arg(long)]
    no_system_anchors: bool,
    /// Set only after installing the output on a real device.
    #[arg(long)]
    device_install_verified: bool,
}

#[derive(Args)]
struct VerifyArgs {
    /// APK to verify.
    #[arg(long)]
    apk: PathBuf,
    /// `<output>.build.json` to compare hashes against.
    #[arg(long)]
    report: Option<PathBuf>,
}

#[derive(Args)]
struct InspectArgs {
    /// APK to inspect.
    #[arg(long)]
    apk: PathBuf,
}

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    match Cli::parse().command {
        Command::Keygen(args) => keygen(args),
        Command::Build(args) => run_build(args),
        Command::Verify(args) => run_verify(args),
        Command::Inspect(args) => inspect(args),
    }
}

fn keygen(args: KeygenArgs) -> Result<()> {
    std::fs::create_dir_all(&args.out_dir)?;
    let signer = write_identity(&args.out_dir, "sign", &args.subject, args.force)?;
    let ca = write_identity(
        &args.out_dir,
        "ca",
        "CN=LocalArk local build CA",
        args.force,
    )?;
    println!("signer: {} {}", signer.subject(), signer.cert_sha256());
    println!("ca:     {} {}", ca.subject(), ca.cert_sha256());
    println!("identity directory: {}", args.out_dir.display());
    Ok(())
}

fn write_identity(
    dir: &std::path::Path,
    stem: &str,
    subject: &str,
    force: bool,
) -> Result<sign::Signer> {
    let key_path = dir.join(format!("{stem}-key.pem"));
    let cert_path = dir.join(format!("{stem}-cert.pem"));
    if !force && key_path.exists() && cert_path.exists() {
        let key_pem = std::fs::read_to_string(&key_path)?;
        let cert_pem = std::fs::read_to_string(&cert_path)?;
        return sign::Signer::load_pem(&key_pem, &cert_pem);
    }
    let signer = sign::Signer::generate(subject)?;
    signer.save_pem(&key_path, &cert_path)?;
    Ok(signer)
}

fn run_build(args: BuildArgs) -> Result<()> {
    let mut entries = Vec::new();
    for spec in &args.asset {
        let (name, path) = split_entry(spec)?;
        entries.push(InputEntry {
            name,
            path,
            stored: false,
        });
    }
    for spec in &args.stored {
        let (name, path) = split_entry(spec)?;
        entries.push(InputEntry {
            name,
            path,
            stored: true,
        });
    }

    // Bootstrap components, mirroring LocalArk's provider/activity pair. The
    // provider gets the reference authorities/initOrder; the activity gets the
    // reference theme reference (0x01030010).
    let mut components = Vec::new();
    for class in &args.provider {
        components.push(axml::ComponentSpec {
            kind: axml::ComponentKind::Provider,
            name: class.clone(),
            exported: false,
            authorities: Some(format!("{}.arklocal.bootstrap", args.new_package)),
            init_order: Some(1999),
            theme: None,
        });
    }
    for class in &args.activity {
        components.push(axml::ComponentSpec {
            kind: axml::ComponentKind::Activity,
            name: class.clone(),
            exported: false,
            authorities: None,
            init_order: None,
            theme: Some(0x0103_0010),
        });
    }

    let mut opts = BuildOptions {
        input_apk: args.input,
        output_apk: args.output,
        build_dir: args.build_dir,
        identity_dir: args.identity_dir,
        old_package: args.old_package,
        new_package: args.new_package,
        label: Some(args.label),
        module_apk: args.module_apk,
        extra_dex: args.dex,
        entries,
        components,
        min_sdk: args.min_sdk,
        alignment: args.alignment,
        system_anchors: !args.no_system_anchors,
        expect_sha256: args.expect_sha256,
        expect_version_code: args.expect_version_code,
        expect_version_name: args.expect_version_name,
        device_install_verified: args.device_install_verified,
        ..BuildOptions::default()
    };
    if !args.hosts.is_empty() {
        opts.hosts = args.hosts;
    }

    let built = build::build(&opts)?;
    println!("{}", serde_json::to_string_pretty(&built)?);
    let report_path = build::report_path_for(&opts.output_apk);
    println!("report: {}", report_path.display());
    if let Err(err) = built.require_all_checks() {
        eprintln!("warning: {err:#}");
        std::process::exit(1);
    }
    Ok(())
}

fn run_verify(args: VerifyArgs) -> Result<()> {
    let outcome = build::verify(&args.apk, args.report.as_deref())?;
    for check in &outcome.checks {
        println!(
            "{} {:<22} {}",
            if check.ok { "ok  " } else { "FAIL" },
            check.name,
            check.detail
        );
    }
    println!(
        "manifest: {} versionCode={:?} versionName={:?} nsc={}",
        outcome.manifest.package,
        outcome.manifest.version_code,
        outcome.manifest.version_name,
        outcome.manifest.has_network_security_config
    );
    println!(
        "signature: v2={} v3={} signers={} cert={}",
        outcome.signature.v2,
        outcome.signature.v3,
        outcome.signature.signers,
        outcome.signature.cert_sha256.as_deref().unwrap_or("<none>")
    );
    println!("sha256: {}", outcome.sha256);
    if !outcome.passed() {
        std::process::exit(1);
    }
    Ok(())
}

fn inspect(args: InspectArgs) -> Result<()> {
    let apk = &args.apk;
    let info = axml::parse_info(&zip::read_member(apk, "AndroidManifest.xml")?)?;
    println!("package:     {}", info.package);
    println!("versionCode: {:?}", info.version_code);
    println!("versionName: {:?}", info.version_name);
    println!("label:       {:?}", info.label);
    println!(
        "networkSecurityConfig: {}",
        info.has_network_security_config
    );
    println!("tags:        {}", info.tags.len());

    let arsc_bytes = zip::read_member(apk, "resources.arsc")?;
    println!("arsc packages: {:?}", arsc::package_names(&arsc_bytes)?);
    if let Some(id) = arsc::find_file_resource(&arsc_bytes, build::NSC_MEMBER)? {
        println!("nsc resource: {id:#010x}");
    }
    if let Some(id) = arsc::find_file_resource(&arsc_bytes, build::CA_MEMBER)? {
        println!("ca resource:  {id:#010x} ({})", build::CA_MEMBER);
    } else if let Some(id) = arsc::find_file_resource(&arsc_bytes, "res/xml/arklocal_ca.pem")? {
        println!("ca resource:  {id:#010x} (res/xml/arklocal_ca.pem)");
    }

    let members = zip::list_members(apk)?;
    println!("members:     {}", members.len());
    let signature = sign::verify_apk(apk)?;
    println!(
        "signature:   v2={} v3={} signers={} cert={}",
        signature.v2,
        signature.v3,
        signature.signers,
        signature.cert_sha256.as_deref().unwrap_or("<none>")
    );
    match zip::check_alignment(apk, 4) {
        Ok(()) => println!("alignment:   ok (4)"),
        Err(err) => println!("alignment:   {err:#}"),
    }
    match report::read(&build::report_path_for(apk)) {
        Ok(report) => println!("report:      {} checks", report.checks.len()),
        Err(_) => println!("report:      <none>"),
    }
    Ok(())
}

fn split_entry(spec: &str) -> Result<(String, PathBuf)> {
    let (name, path) = spec
        .split_once('=')
        .ok_or_else(|| anyhow::anyhow!("expected NAME=PATH, got {spec:?}"))?;
    if name.is_empty() || path.is_empty() {
        anyhow::bail!("expected NAME=PATH, got {spec:?}");
    }
    Ok((name.to_string(), PathBuf::from(path)))
}
