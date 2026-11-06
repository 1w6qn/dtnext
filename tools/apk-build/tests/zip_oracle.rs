//! End-to-end oracle for `apk_build::zip`.
//!
//! Runs the real repack recipe against the checked-in KernelSU fixture:
//!
//! 1. `rewrite` with a different-length `AndroidManifest.xml`, a mutated
//!    `resources.arsc`, one stored and one deflated addition, `drop_signatures`.
//! 2. `align(4)` + `check_alignment`.
//! 3. Independent parsing of the central directory and local headers to locate
//!    every member payload and confirm `data_offset % 4 == 0`, without trusting
//!    the module's own parser.
//!
//! Artifacts (`rewritten.apk`, `aligned.apk`, `tampered.apk`, and a JSON plan
//! describing the expected members) are written to `tmp/zip-oracle` (or
//! `$APK_ZIP_ORACLE_DIR`) so `tmp/zip_oracle.py` can verify them with Python's
//! standard library only.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use apk_build::zip::{self, AddEntry, MemberDigest, RewriteSpec};
use sha2::{Digest, Sha256};

const ALIGNMENT: u32 = 4;
const FIXTURE: &str = r"D:\develop\kernelsu\dist\KernelSU_Next_v3.4.0_33294-release.apk";
const MANIFEST: &str = "AndroidManifest.xml";
const RESOURCES: &str = "resources.arsc";
const STORED_ADDITION: &str = "assets/test.bin";
const DEFLATED_ADDITION: &str = "assets/test.txt";

const SIG_LOCAL: u32 = 0x0403_4b50;
const SIG_CENTRAL: u32 = 0x0201_4b50;
const SIG_EOCD: u32 = 0x0605_4b50;

#[derive(Debug, Clone)]
struct ParsedEntry {
    name: String,
    flags: u16,
    method: u16,
    crc32: u32,
    comp_size: u64,
    uncomp_size: u64,
    local_offset: u64,
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn find_eocd(bytes: &[u8]) -> usize {
    let last = bytes.len().checked_sub(22).expect("file too small");
    let first = last.saturating_sub(65_535);
    for offset in (first..=last).rev() {
        if read_u32(bytes, offset) == SIG_EOCD {
            return offset;
        }
    }
    panic!("no end-of-central-directory record");
}

/// Parse the central directory without using `apk_build::zip` at all.
fn parse_central_directory(bytes: &[u8]) -> Vec<ParsedEntry> {
    let eocd = find_eocd(bytes);
    assert_eq!(read_u16(bytes, eocd + 4), 0, "multi-disk archive");
    assert_eq!(read_u16(bytes, eocd + 6), 0, "multi-disk archive");
    let count = read_u16(bytes, eocd + 10) as usize;
    assert_ne!(count, u16::MAX as usize, "unexpected ZIP64 archive");
    let cd_offset = read_u32(bytes, eocd + 16) as usize;
    let cd_size = read_u32(bytes, eocd + 12) as usize;
    assert_eq!(cd_offset + cd_size, eocd, "central directory size mismatch");

    let mut entries = Vec::with_capacity(count);
    let mut offset = cd_offset;
    for _ in 0..count {
        assert_eq!(read_u32(bytes, offset), SIG_CENTRAL, "bad central header");
        let flags = read_u16(bytes, offset + 8);
        let method = read_u16(bytes, offset + 10);
        let crc32 = read_u32(bytes, offset + 16);
        let comp_size = read_u32(bytes, offset + 20) as u64;
        let uncomp_size = read_u32(bytes, offset + 24) as u64;
        let name_len = read_u16(bytes, offset + 28) as usize;
        let extra_len = read_u16(bytes, offset + 30) as usize;
        let comment_len = read_u16(bytes, offset + 32) as usize;
        let local_offset = read_u32(bytes, offset + 42) as u64;
        assert_ne!(comp_size, u32::MAX as u64, "unexpected ZIP64 size");
        assert_ne!(uncomp_size, u32::MAX as u64, "unexpected ZIP64 size");
        let name = String::from_utf8(bytes[offset + 46..offset + 46 + name_len].to_vec())
            .expect("non UTF-8 member name");
        entries.push(ParsedEntry {
            name,
            flags,
            method,
            crc32,
            comp_size,
            uncomp_size,
            local_offset,
        });
        offset += 46 + name_len + extra_len + comment_len;
    }
    entries
}

/// Offset of the payload via the local file header (authoritative for
/// `zipalign`): `lfh_offset + 30 + name_len + extra_len`.
fn data_offset(bytes: &[u8], entry: &ParsedEntry) -> u64 {
    let lfh = entry.local_offset as usize;
    assert_eq!(
        read_u32(bytes, lfh),
        SIG_LOCAL,
        "member {:?}: bad local header signature",
        entry.name
    );
    let flags = read_u16(bytes, lfh + 6);
    assert_eq!(
        flags & 0x0008,
        0,
        "member {:?}: unexpected data descriptor",
        entry.name
    );
    let local_crc = read_u32(bytes, lfh + 14);
    let local_comp = read_u32(bytes, lfh + 18) as u64;
    let local_uncomp = read_u32(bytes, lfh + 22) as u64;
    assert_eq!(local_crc, entry.crc32, "member {:?}: crc mismatch", entry.name);
    assert_eq!(
        local_comp, entry.comp_size,
        "member {:?}: compressed size mismatch",
        entry.name
    );
    assert_eq!(
        local_uncomp, entry.uncomp_size,
        "member {:?}: uncompressed size mismatch",
        entry.name
    );
    let name_len = read_u16(bytes, lfh + 26) as usize;
    let extra_len = read_u16(bytes, lfh + 28) as usize;
    let local_name = String::from_utf8(bytes[lfh + 30..lfh + 30 + name_len].to_vec())
        .expect("non UTF-8 local name");
    assert_eq!(local_name, entry.name, "local/central name mismatch");
    (lfh + 30 + name_len + extra_len) as u64
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn is_signature_member(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper == "META-INF/MANIFEST.MF"
        || (upper.starts_with("META-INF/")
            && [".SF", ".RSA", ".DSA", ".EC"]
                .iter()
                .any(|suffix| upper.ends_with(suffix)))
}

fn oracle_dir() -> PathBuf {
    match std::env::var_os("APK_ZIP_ORACLE_DIR") {
        Some(value) => PathBuf::from(value),
        None => Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("tmp")
            .join("zip-oracle"),
    }
}

fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn write_plan(
    path: &Path,
    fixture: &Path,
    rewritten: &Path,
    aligned: &Path,
    source_count: usize,
    dropped: &[String],
    digests: &[MemberDigest],
    methods: &HashMap<String, u16>,
    replacements: &[(&str, &[u8], usize)],
    misaligned_fixture: usize,
) {
    let mut plan = String::new();
    plan.push_str("{\n");
    plan.push_str(&format!("  \"fixture\": {},\n", json_string(&fixture.display().to_string())));
    plan.push_str(&format!(
        "  \"rewritten\": {},\n",
        json_string(&rewritten.display().to_string())
    ));
    plan.push_str(&format!("  \"aligned\": {},\n", json_string(&aligned.display().to_string())));
    plan.push_str(&format!("  \"alignment\": {ALIGNMENT},\n"));
    plan.push_str(&format!("  \"source_count\": {source_count},\n"));
    plan.push_str(&format!("  \"misaligned_fixture\": {misaligned_fixture},\n"));

    plan.push_str("  \"dropped\": [");
    for (index, name) in dropped.iter().enumerate() {
        if index > 0 {
            plan.push_str(", ");
        }
        plan.push_str(&json_string(name));
    }
    plan.push_str("],\n");

    plan.push_str("  \"replacements\": [");
    for (index, (name, payload, original_size)) in replacements.iter().enumerate() {
        if index > 0 {
            plan.push_str(", ");
        }
        plan.push_str(&format!(
            "{{\"name\": {}, \"sha256\": {}, \"size\": {}, \"original_size\": {}}}",
            json_string(name),
            json_string(&sha256_hex(payload)),
            payload.len(),
            original_size
        ));
    }
    plan.push_str("],\n");

    plan.push_str("  \"members\": [\n");
    for (index, digest) in digests.iter().enumerate() {
        let method = methods.get(&digest.name).copied().unwrap_or(u16::MAX);
        plan.push_str(&format!(
            "    {{\"name\": {}, \"sha256\": {}, \"size\": {}, \"stored\": {}, \"method\": {}}}{}\n",
            json_string(&digest.name),
            json_string(&digest.sha256),
            digest.size,
            digest.stored,
            method,
            if index + 1 == digests.len() { "" } else { "," }
        ));
    }
    plan.push_str("  ]\n");
    plan.push_str("}\n");
    fs::write(path, plan).expect("write oracle plan");
}

#[test]
fn zip_oracle_against_kernelsu_fixture() {
    let fixture = Path::new(FIXTURE);
    if !fixture.exists() {
        eprintln!(
            "SKIP: fixture {} not found; rewrite/align oracle not exercised",
            fixture.display()
        );
        return;
    }

    let dir = oracle_dir();
    fs::create_dir_all(&dir).unwrap();
    let rewritten = dir.join("rewritten.apk");
    let aligned = dir.join("aligned.apk");
    let tampered = dir.join("tampered.apk");
    let plan_path = dir.join("rewrite_plan.json");

    let source_names = zip::list_members(fixture).unwrap();
    assert_eq!(source_names.len(), 546, "unexpected fixture member count");

    let manifest_original = zip::read_member(fixture, MANIFEST).unwrap();
    let resources_original = zip::read_member(fixture, RESOURCES).unwrap();
    assert!(!manifest_original.is_empty());
    assert!(!resources_original.is_empty());

    // A real replacement with a deliberately different length, like a patched
    // binary manifest would be.
    let mut manifest_new = manifest_original.clone();
    manifest_new.truncate((manifest_new.len() / 2).max(1));
    manifest_new.extend_from_slice(&[0xAB; 13]);
    assert_ne!(manifest_new.len(), manifest_original.len());

    // Same length, different content: exercises the "re-encode, keep method"
    // path for the stored manifest case.
    let mut resources_new = resources_original.clone();
    let last = resources_new.len() - 1;
    resources_new[last] ^= 0xFF;
    assert_eq!(resources_new.len(), resources_original.len());
    assert_ne!(resources_new, resources_original);

    let stored_payload = b"apk-build zip oracle stored payload\x00\x01\x02\xff".to_vec();
    let deflated_payload = b"apk-build zip oracle deflated payload; ".repeat(64);

    for addition in [STORED_ADDITION, DEFLATED_ADDITION] {
        assert!(
            !source_names.iter().any(|name| name == addition),
            "fixture already contains {addition}"
        );
    }

    let mut replacements = BTreeMap::new();
    replacements.insert(MANIFEST.to_string(), manifest_new.clone());
    replacements.insert(RESOURCES.to_string(), resources_new.clone());
    let spec = RewriteSpec {
        drop_signatures: true,
        replacements,
        additions: vec![
            AddEntry::Stored {
                name: STORED_ADDITION.to_string(),
                data: stored_payload.clone(),
            },
            AddEntry::Deflated {
                name: DEFLATED_ADDITION.to_string(),
                data: deflated_payload.clone(),
            },
        ],
    };

    eprintln!("oracle dir: {}", dir.display());
    let digests = zip::rewrite(fixture, &rewritten, &spec).unwrap();

    let dropped: Vec<String> = source_names
        .iter()
        .filter(|name| is_signature_member(name))
        .cloned()
        .collect();
    let mut expected_names: Vec<String> = source_names
        .iter()
        .filter(|name| !is_signature_member(name))
        .cloned()
        .collect();
    expected_names.push(STORED_ADDITION.to_string());
    expected_names.push(DEFLATED_ADDITION.to_string());

    let digest_names: Vec<&str> = digests.iter().map(|digest| digest.name.as_str()).collect();
    assert_eq!(digest_names, expected_names);
    let output_names = zip::list_members(&rewritten).unwrap();
    assert_eq!(output_names, expected_names);
    assert_eq!(output_names.len(), source_names.len() - dropped.len() + 2);

    for name in &dropped {
        assert!(
            !output_names.iter().any(|candidate| candidate == name),
            "signature member {name} survived drop_signatures"
        );
    }
    assert!(!output_names.iter().any(|name| name == "META-INF/MANIFEST.MF"));

    let by_name: HashMap<&str, &MemberDigest> =
        digests.iter().map(|digest| (digest.name.as_str(), digest)).collect();

    // Every copied member must keep its exact payload; replaced members must
    // hold the new bytes.
    for name in &source_names {
        if dropped.iter().any(|dropped_name| dropped_name == name) {
            continue;
        }
        let payload = zip::read_member(&rewritten, name).unwrap();
        let digest = by_name[name.as_str()];
        assert_eq!(digest.size, payload.len() as u64, "size of {name}");
        assert_eq!(digest.sha256, sha256_hex(&payload), "sha256 of {name}");

        let original = zip::read_member(fixture, name).unwrap();
        match name.as_str() {
            MANIFEST => {
                assert_eq!(payload, manifest_new);
                assert_ne!(payload.len(), manifest_original.len());
                assert_ne!(payload, original);
            }
            RESOURCES => {
                assert_eq!(payload, resources_new);
                assert_ne!(payload, original);
            }
            _ => assert_eq!(payload, original, "copied member {name} changed"),
        }
    }
    assert_eq!(
        zip::read_member(&rewritten, STORED_ADDITION).unwrap(),
        stored_payload
    );
    assert_eq!(
        zip::read_member(&rewritten, DEFLATED_ADDITION).unwrap(),
        deflated_payload
    );

    // Independent parse of the rewritten archive: method numbers and offsets
    // come from the bytes, not from the module's parser.
    let rewritten_bytes = fs::read(&rewritten).unwrap();
    let rewritten_entries = parse_central_directory(&rewritten_bytes);
    assert_eq!(rewritten_entries.len(), expected_names.len());
    let methods: HashMap<String, u16> = rewritten_entries
        .iter()
        .map(|entry| (entry.name.clone(), entry.method))
        .collect();
    for (index, entry) in rewritten_entries.iter().enumerate() {
        assert_eq!(entry.name, expected_names[index]);
        assert_eq!(entry.flags & 0x0008, 0, "{}: data descriptor", entry.name);
        assert_eq!(entry.crc32, {
            // Local headers must agree with the central directory.
            let lfh = entry.local_offset as usize;
            read_u32(&rewritten_bytes, lfh + 14)
        });
        let offset = data_offset(&rewritten_bytes, entry);
        assert!(
            offset + entry.comp_size <= rewritten_bytes.len() as u64,
            "{}: payload out of bounds",
            entry.name
        );
    }
    assert_eq!(methods[STORED_ADDITION], 0, "stored addition must be stored");
    assert_eq!(methods[DEFLATED_ADDITION], 8, "deflated addition must deflate");
    for digest in &digests {
        let method = methods[&digest.name];
        assert_eq!(
            digest.stored,
            method == 0,
            "{}: stored flag disagrees with method {method}",
            digest.name
        );
    }

    zip::verify_members(&rewritten, &digests).unwrap();

    // Align the unsigned archive as a second pass and check it independently.
    zip::align(&rewritten, &aligned, ALIGNMENT).unwrap();
    zip::check_alignment(&aligned, ALIGNMENT).unwrap();
    zip::verify_members(&aligned, &digests).unwrap();

    let aligned_bytes = fs::read(&aligned).unwrap();
    let aligned_entries = parse_central_directory(&aligned_bytes);
    assert_eq!(aligned_entries.len(), expected_names.len());
    let mut previous_offset = None;
    let mut deflated_checked = 0usize;
    for (index, entry) in aligned_entries.iter().enumerate() {
        assert_eq!(entry.name, expected_names[index]);
        let offset = data_offset(&aligned_bytes, entry);
        assert_eq!(
            offset % u64::from(ALIGNMENT),
            0,
            "{}: payload starts at unaligned offset {offset}",
            entry.name
        );
        assert!(
            offset + entry.comp_size <= aligned_bytes.len() as u64,
            "{}: payload out of bounds",
            entry.name
        );
        if index > 0 {
            assert!(
                offset > previous_offset.unwrap(),
                "{}: payload offset went backwards",
                entry.name
            );
        }
        previous_offset = Some(offset);
        if entry.method == 8 {
            deflated_checked += 1;
        }
    }
    assert!(deflated_checked > 0, "expected deflated members to align too");

    // Alignment must not change any payload.
    for name in &expected_names {
        assert_eq!(
            zip::read_member(&aligned, name).unwrap(),
            zip::read_member(&rewritten, name).unwrap(),
            "align changed payload of {name}"
        );
    }

    // The untouched fixture is a genuine negative example: real-world zips are
    // not 4-byte aligned, and our checker must say so.
    let fixture_bytes = fs::read(fixture).unwrap();
    let fixture_entries = parse_central_directory(&fixture_bytes);
    assert_eq!(fixture_entries.len(), source_names.len());
    let misaligned_fixture = fixture_entries
        .iter()
        .filter(|entry| data_offset(&fixture_bytes, entry) % u64::from(ALIGNMENT) != 0)
        .count();
    assert!(
        misaligned_fixture > 0,
        "fixture unexpectedly already aligned"
    );
    let error = zip::check_alignment(fixture, ALIGNMENT).unwrap_err();
    eprintln!("fixture check_alignment error: {error}");

    // Tamper with one stored byte: verification of the post-build archive must
    // fail, which is the whole point of MemberDigest.
    let stored_entry = aligned_entries
        .iter()
        .find(|entry| entry.method == 0 && entry.comp_size > 0)
        .expect("fixture has stored members");
    let stored_offset = data_offset(&aligned_bytes, stored_entry) as usize;
    let mut tampered_bytes = aligned_bytes.clone();
    tampered_bytes[stored_offset] ^= 0xFF;
    fs::write(&tampered, &tampered_bytes).unwrap();
    let error = zip::verify_members(&tampered, &digests).unwrap_err();
    eprintln!("tamper detected: {error}");

    // Hand the expected state to the Python oracle.
    let replacements_meta: Vec<(&str, &[u8], usize)> = vec![
        (MANIFEST, manifest_new.as_slice(), manifest_original.len()),
        (RESOURCES, resources_new.as_slice(), resources_original.len()),
    ];
    write_plan(
        &plan_path,
        fixture,
        &rewritten,
        &aligned,
        source_names.len(),
        &dropped,
        &digests,
        &methods,
        &replacements_meta,
        misaligned_fixture,
    );

    eprintln!("source members: {}", source_names.len());
    eprintln!("dropped signature members: {}", dropped.len());
    eprintln!("rewritten members: {}", digests.len());
    eprintln!(
        "aligned members: {} (all payload offsets % {ALIGNMENT} == 0, {deflated_checked} deflated)",
        aligned_entries.len()
    );
    eprintln!(
        "first aligned payload offsets: {:?}",
        aligned_entries
            .iter()
            .take(5)
            .map(|entry| data_offset(&aligned_bytes, entry))
            .collect::<Vec<_>>()
    );
    eprintln!("fixture misaligned members: {misaligned_fixture}/{}", fixture_entries.len());
    eprintln!("plan: {}", plan_path.display());
    eprintln!("python oracle: python tmp\\zip_oracle.py");
}
