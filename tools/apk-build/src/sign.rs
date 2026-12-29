//! Android 7.0 (API 24) accepts v2-only APKs; API 28+ prefers v3. The official
//! APK we repack targets minSdk 28, so v1 (JAR) signing is *not* required for
//! installation; the LocalArk reference uses `apksig` with v1+v2+v3, and its
//! own verifier asserts `V3=true`. We implement v2 and v3 and fail closed when
//! either block cannot be self-verified.
//! * Signature algorithm id 0x0103 = RSASSA-PKCS1-v1_5 with SHA-256. The
//!   signature is computed over the *value bytes* of `signed_data` (i.e.
//!   without that field's outer 4-byte length prefix).
//! * Content digest (CHUNKED_SHA256, used by 0x0103) is computed over three
//!   logical segments of the APK: (1) all bytes before the signing block
//!   (local file headers, compressed data and data descriptors as stored),
//!   (2) the raw central directory, (3) the EOCD with its CD-offset field
//!   rewritten to the start of the signing block. Each segment is split into
//!   1 MiB chunks; every chunk hash is
//!   `SHA-256(0xa5 || u32le(chunk_len) || chunk)`, and the final digest is
//!   `SHA-256(0x5a || u32le(total_chunk_count) || concat(chunk_hashes))`.

mod certificate;
mod digest;
mod encoding;
mod layout;
mod verification;

use certificate::{
    certificate_cn, certificate_spki_der, ensure_certificate_matches_key, parse_certificate,
    RsaSha256Signer,
};
use digest::{compute_chunked_digest, copy_exact, HashingWriter};
use encoding::{build_signing_block, build_v2_block_value, build_v3_block_value, to_u32};
use layout::{parse_signing_block_pairs, parse_zip_layout, read_signing_block};
use verification::{verify_v2_block, verify_v3_block};

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use anyhow::{anyhow, bail, ensure, Context, Result};
use rsa::pkcs8::{
    DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey, LineEnding,
};
use rsa::{Pkcs1v15Sign, RsaPrivateKey, RsaPublicKey};
use sha2::{Digest, Sha256};
use signature::Keypair;
use x509_cert::builder::{Builder, CertificateBuilder, Profile};
use x509_cert::der::oid::ObjectIdentifier;
use x509_cert::der::{Any, Decode, DecodePem, Encode, EncodePem};
use x509_cert::name::Name;
use x509_cert::serial_number::SerialNumber;
use x509_cert::spki::{
    AlgorithmIdentifierOwned, DynSignatureAlgorithmIdentifier, SubjectPublicKeyInfoOwned,
};
use x509_cert::time::Validity;
use x509_cert::Certificate;

/// Signature algorithm id used in v2/v3 blocks: RSASSA-PKCS1-v1_5 + SHA-256.
pub const SIG_ALGO_RSA_PKCS1_SHA256: u32 = 0x0103;

pub const V2_BLOCK_ID: u32 = 0x7109_871a;
pub const V3_BLOCK_ID: u32 = 0xf053_68c0;

/// `additional_attributes` id used by apksig to protect against v3 stripping.
const V2_STRIPPING_PROTECTION_ATTR_ID: u32 = 0xbeef_f00d;
/// Signature scheme id advertised by the v2 stripping-protection attribute.
const V3_SIGNATURE_SCHEME_ID: u32 = 3;
/// Highest Android SDK version, used as the v3 `maxSdkVersion`.
const MAX_SDK_VERSION: u32 = 0x7fff_ffff;

const APK_SIG_BLOCK_MAGIC: &[u8; 16] = b"APK Sig Block 42";
const EOCD_SIGNATURE: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
const EOCD_LEN: usize = 22;
const EOCD_MAX_COMMENT: usize = 65_535;
const CHUNK_SIZE: usize = 1024 * 1024;
/// Refuse to load APK Signing Blocks larger than this (defensive bound).
const MAX_SIGNING_BLOCK_LEN: u64 = 64 * 1024 * 1024;
/// apksig allows at most 10 signers per scheme block; enforce the same bound.
const MAX_SIGNERS: usize = 16;
/// Amortisation buffer for streaming copies between files.
const COPY_BUF: usize = 256 * 1024;
/// Validity of the generated self-signed identity (50 years).
const CERT_VALIDITY_SECS: u64 = 50 * 365 * 24 * 60 * 60;
/// Serial number of the generated self-signed identity ("LARK"-ish constant).
const CERT_SERIAL: u32 = 0x4c41_524b;
/// `id-rsassa-pkcs1-v1_5-with-sha256` OID.
const RSA_SHA256_OID: &str = "1.2.840.113549.1.1.11";
/// DER prefix of the SHA-256 DigestInfo structure used with RSASSA-PKCS1-v1_5.
const SHA256_DIGEST_INFO_PREFIX: [u8; 19] = [
    0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05,
    0x00, 0x04, 0x20,
];

pub struct Signer {
    key: RsaPrivateKey,
    cert_der: Vec<u8>,
    subject: String,
}

impl Signer {
    pub fn generate(subject: &str) -> Result<Self> {
        let mut rng = rsa::rand_core::OsRng;
        let key = RsaPrivateKey::new(&mut rng, 2048).context("generate RSA-2048 private key")?;
        let subject_name = Name::from_str(subject)
            .with_context(|| format!("parse certificate subject {subject:?} as an X.509 name"))?;
        let spki = SubjectPublicKeyInfoOwned::from_key(key.to_public_key())
            .context("build SubjectPublicKeyInfo for generated RSA key")?;
        let validity = Validity::from_now(Duration::from_secs(CERT_VALIDITY_SECS))
            .context("compute self-signed certificate validity")?;
        let cert_signer = RsaSha256Signer { key: &key };
        let certificate = CertificateBuilder::new(
            Profile::Root,
            SerialNumber::from(CERT_SERIAL),
            validity,
            subject_name,
            spki,
            &cert_signer,
        )
        .context("create self-signed certificate")?
        .build::<rsa::pkcs1v15::Signature>()
        .context("sign self-signed certificate")?;
        let cert_der = certificate
            .to_der()
            .context("encode self-signed certificate as DER")?;
        let cert = parse_certificate(&cert_der)?;
        ensure_certificate_matches_key(&cert, &key)?;
        let subject = certificate_cn(&cert)?;
        Ok(Self {
            key,
            cert_der,
            subject,
        })
    }

    pub fn load_pem(key_pem: &str, cert_pem: &str) -> Result<Self> {
        let key = RsaPrivateKey::from_pkcs8_pem(key_pem).context("parse PKCS#8 PEM private key")?;
        let cert = if cert_pem.contains("-----BEGIN CERTIFICATE-----") {
            Certificate::from_pem(cert_pem.as_bytes()).context("parse PEM certificate")?
        } else {
            Certificate::from_der(cert_pem.trim().as_bytes()).context("parse DER certificate")?
        };
        let cert_der = cert
            .to_der()
            .context("re-encode loaded certificate as DER")?;
        let cert = parse_certificate(&cert_der)?;
        ensure_certificate_matches_key(&cert, &key)?;
        let subject = certificate_cn(&cert)?;
        Ok(Self {
            key,
            cert_der,
            subject,
        })
    }

    pub fn save_pem(&self, key_path: &Path, cert_path: &Path) -> Result<()> {
        for path in [key_path, cert_path] {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent).with_context(|| {
                        format!("create directory for identity file {}", path.display())
                    })?;
                }
            }
        }
        let key_pem = self
            .key
            .to_pkcs8_pem(LineEnding::LF)
            .context("encode private key as PKCS#8 PEM")?;
        fs::write(key_path, key_pem.as_bytes())
            .with_context(|| format!("write private key {}", key_path.display()))?;
        let cert_pem = self.cert_pem()?;
        fs::write(cert_path, cert_pem.as_bytes())
            .with_context(|| format!("write certificate {}", cert_path.display()))?;
        Ok(())
    }

    pub fn cert_der(&self) -> &[u8] {
        &self.cert_der
    }

    pub fn cert_pem(&self) -> Result<String> {
        parse_certificate(&self.cert_der)?
            .to_pem(LineEnding::LF)
            .context("encode certificate as PEM")
    }

    pub fn cert_sha256(&self) -> String {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(&self.cert_der))
    }

    pub fn subject(&self) -> &str {
        &self.subject
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignResult {
    pub v2: bool,
    pub v3: bool,
    pub signers: usize,
    pub sha256: String,
    pub cert_sha256: String,
}

#[derive(Debug, Clone, Copy)]
struct BlockLocation {
    start: u64,
    /// Total size of the block, including the leading and trailing `u64` size
    /// fields and the 16-byte magic.
    len: u64,
}

struct ZipLayout {
    eocd: Vec<u8>,
    cd_offset: u64,
    cd_size: u64,
    /// Offset at which the zip *content* (everything before the central
    /// directory and its signing block) ends.
    content_end: u64,
    block: Option<BlockLocation>,
}

/// Sign `input` into `output` with v2 + v3 blocks.
///
/// The input may be an already signed APK: an existing APK Signing Block is
/// stripped before the fresh one is written (the old signature is invalidated
/// by the new block anyway). `input` and `output` must be different files.
///
/// `min_sdk` is written into the v3 signer record and the v3 signed data
/// (`max_sdk` = `0x7fff_ffff`, matching the apksig reference).
pub fn sign_apk(signer: &Signer, input: &Path, output: &Path, min_sdk: u32) -> Result<SignResult> {
    ensure_distinct_paths(input, output)?;
    let layout = parse_zip_layout(input)?;
    let content_end = layout.content_end;

    let content_digest = {
        let mut eocd = layout.eocd.clone();
        write_u32_le(
            &mut eocd,
            16,
            to_u32(content_end, "APK signing block offset")?,
        )?;
        compute_chunked_digest(input, content_end, layout.cd_offset, layout.cd_size, &eocd)
            .context("compute APK content digest")?
    };

    let cert_der = signer.cert_der.clone();
    let spki = certificate_spki_der(&parse_certificate(&cert_der)?)?;
    let v2_value = build_v2_block_value(&cert_der, &spki, &content_digest, &signer.key)?;
    let v3_value = build_v3_block_value(
        &cert_der,
        &spki,
        &content_digest,
        &signer.key,
        min_sdk,
        MAX_SDK_VERSION,
    )?;
    let block = build_signing_block(&[(V2_BLOCK_ID, v2_value), (V3_BLOCK_ID, v3_value)])?;

    let new_cd_offset = content_end
        .checked_add(block.len() as u64)
        .ok_or_else(|| anyhow!("signed APK size overflow"))?;
    ensure!(
        new_cd_offset <= u32::MAX as u64,
        "signed APK is too large for a non-zip64 archive"
    );
    let output_eocd = {
        let mut eocd = layout.eocd.clone();
        write_u32_le(&mut eocd, 16, new_cd_offset as u32)?;
        eocd
    };

    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .with_context(|| format!("create output directory {}", parent.display()))?;
        }
    }
    let output_file =
        File::create(output).with_context(|| format!("create output APK {}", output.display()))?;
    let mut writer = HashingWriter::new(BufWriter::with_capacity(1 << 20, output_file));
    let input_file =
        File::open(input).with_context(|| format!("open input APK {}", input.display()))?;
    let mut reader = BufReader::with_capacity(1 << 20, input_file);
    let mut buf = vec![0u8; COPY_BUF];

    copy_exact(&mut reader, &mut writer, 0, content_end, &mut buf)
        .context("copy unsigned APK content")?;
    writer
        .write_all(&block)
        .context("write APK Signing Block")?;
    copy_exact(
        &mut reader,
        &mut writer,
        layout.cd_offset,
        layout.cd_size,
        &mut buf,
    )
    .context("copy central directory")?;
    writer
        .write_all(&output_eocd)
        .context("write end of central directory")?;
    writer.flush().context("flush signed APK")?;
    let sha256 = hex::encode(writer.finish());

    // Fail closed: never hand out an APK whose signature we cannot read back.
    let verified = verify_apk(output)
        .with_context(|| format!("self-verify signed APK {}", output.display()))?;
    ensure!(
        verified.v2 && verified.v3,
        "signed APK failed self-verification (v2={}, v3={})",
        verified.v2,
        verified.v3
    );
    let cert_sha256 = signer.cert_sha256();
    ensure!(
        verified.cert_sha256.as_deref() == Some(cert_sha256.as_str()),
        "signed APK signer certificate does not match the signing identity"
    );
    Ok(SignResult {
        v2: verified.v2,
        v3: verified.v3,
        signers: verified.signers,
        sha256,
        cert_sha256,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VerifyResult {
    pub v2: bool,
    pub v3: bool,
    pub signers: usize,
    pub cert_sha256: Option<String>,
    pub algorithms: Vec<u32>,
}

/// Verify v2/v3 blocks, their digests over the zip, and RSA signatures.
///
/// Both schemes are verified independently: a missing scheme is reported as
/// `false` rather than an error, but a scheme that is present and does not
/// verify fails the whole call. An APK without any signing block is an error.
pub fn verify_apk(apk: &Path) -> Result<VerifyResult> {
    let layout = parse_zip_layout(apk)?;
    let block_location = layout
        .block
        .ok_or_else(|| anyhow!("APK has no APK Signing Block (unsigned): {}", apk.display()))?;
    let block = read_signing_block(apk, block_location)?;
    let pairs = parse_signing_block_pairs(&block)?;
    let v2_value = pairs
        .iter()
        .find(|(id, _)| *id == V2_BLOCK_ID)
        .map(|(_, value)| value.clone());
    let v3_value = pairs
        .iter()
        .find(|(id, _)| *id == V3_BLOCK_ID)
        .map(|(_, value)| value.clone());
    if v2_value.is_none() && v3_value.is_none() {
        // A signing block that carries no v2/v3 scheme is not something we can
        // verify; treat it as unsigned rather than pretending it is signed.
        return Ok(VerifyResult::default());
    }

    let content_digest = {
        let mut eocd = layout.eocd.clone();
        write_u32_le(
            &mut eocd,
            16,
            to_u32(block_location.start, "APK signing block offset")?,
        )?;
        compute_chunked_digest(
            apk,
            block_location.start,
            layout.cd_offset,
            layout.cd_size,
            &eocd,
        )
        .context("compute APK content digest")?
    };

    let mut result = VerifyResult::default();
    let mut algorithms: BTreeSet<u32> = BTreeSet::new();
    if let Some(value) = v2_value {
        let info = verify_v2_block(&value, &content_digest)
            .context("APK Signature Scheme v2 verification failed")?;
        result.v2 = true;
        result.signers = result.signers.max(info.signers);
        result.cert_sha256 = Some(info.cert_sha256);
        algorithms.extend(info.algorithms);
    }
    if let Some(value) = v3_value {
        let info = verify_v3_block(&value, &content_digest)
            .context("APK Signature Scheme v3 verification failed")?;
        result.v3 = true;
        result.signers = result.signers.max(info.signers);
        if result.cert_sha256.is_none() {
            result.cert_sha256 = Some(info.cert_sha256);
        }
        algorithms.extend(info.algorithms);
    }
    result.algorithms = algorithms.into_iter().collect();
    Ok(result)
}

struct SchemeInfo {
    signers: usize,
    cert_sha256: String,
    algorithms: Vec<u32>,
}

fn pkcs1v15_sha256_scheme() -> Pkcs1v15Sign {
    Pkcs1v15Sign {
        hash_len: Some(32),
        prefix: SHA256_DIGEST_INFO_PREFIX.to_vec().into_boxed_slice(),
    }
}

fn sign_sha256_rsa(key: &RsaPrivateKey, data: &[u8]) -> Result<Vec<u8>> {
    let digest = Sha256::digest(data);
    key.sign(pkcs1v15_sha256_scheme(), &digest)
        .context("RSASSA-PKCS1-v1_5 SHA-256 signing failed")
}

fn verify_sha256_rsa(spki_der: &[u8], data: &[u8], signature: &[u8]) -> Result<()> {
    let key = RsaPublicKey::from_public_key_der(spki_der)
        .context("parse signer public key (SubjectPublicKeyInfo)")?;
    let digest = Sha256::digest(data);
    key.verify(pkcs1v15_sha256_scheme(), &digest, signature)
        .map_err(|_| anyhow!("RSASSA-PKCS1-v1_5 SHA-256 signature did not verify"))
}

fn ensure_distinct_paths(input: &Path, output: &Path) -> Result<()> {
    let input_abs =
        fs::canonicalize(input).with_context(|| format!("locate input APK {}", input.display()))?;
    let output_abs = if output.exists() {
        fs::canonicalize(output)
            .with_context(|| format!("locate output APK {}", output.display()))?
    } else {
        let parent = output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let parent_abs = fs::canonicalize(parent)
            .with_context(|| format!("locate output directory {}", parent.display()))?;
        match output.file_name() {
            Some(name) => parent_abs.join(name),
            None => bail!("output path {} has no file name", output.display()),
        }
    };
    ensure!(
        input_abs != output_abs,
        "refusing to sign {} in place: input and output must be different files",
        input.display()
    );
    Ok(())
}

fn read_u32_le(buf: &[u8], offset: usize) -> Result<u32> {
    let bytes = buf
        .get(offset..offset + 4)
        .ok_or_else(|| anyhow!("truncated 32-bit field at offset {offset}"))?;
    Ok(u32::from_le_bytes(bytes.try_into().expect("4 bytes")))
}

fn read_u64_le(buf: &[u8], offset: usize) -> Result<u64> {
    let bytes = buf
        .get(offset..offset + 8)
        .ok_or_else(|| anyhow!("truncated 64-bit field at offset {offset}"))?;
    Ok(u64::from_le_bytes(bytes.try_into().expect("8 bytes")))
}

fn write_u32_le(buf: &mut [u8], offset: usize, value: u32) -> Result<()> {
    let bytes = buf
        .get_mut(offset..offset + 4)
        .ok_or_else(|| anyhow!("truncated 32-bit field at offset {offset}"))?;
    bytes.copy_from_slice(&value.to_le_bytes());
    Ok(())
}
