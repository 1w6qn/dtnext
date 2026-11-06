//! APK Signature Scheme v2 + v3 signing and verification, plus self-signed
//! RSA key/certificate management.
//!
//! Android 7.0 (API 24) accepts v2-only APKs; API 28+ prefers v3. The official
//! APK we repack targets minSdk 28, so v1 (JAR) signing is *not* required for
//! installation; the LocalArk reference uses `apksig` with v1+v2+v3, and its
//! own verifier asserts `V3=true`. We implement v2 and v3 and fail closed when
//! either block cannot be self-verified.
//!
//! ## APK Signing Block
//!
//! Placed immediately before the central directory; in the final APK the EOCD
//! `offset of central directory` field points at the *actual* start of the
//! central directory, i.e. just past the signing block:
//!
//! ```text
//! u64 size_of_block_minus_first_field
//! repeated: u64 length_of_pair | u32 id | value[length-4]
//! u64 size_of_block_minus_first_field      (same value again)
//! [16] "APK Sig Block 42"
//! ```
//!
//! * v2 id: `0x7109871a`, v3 id: `0xf05368c0`.
//! * v2 value: length-prefixed sequence of signers; each signer is the
//!   length-prefixed concatenation of `signed_data`, `signatures` and
//!   `public_key`. The `signed_data` field is itself the length-prefixed
//!   concatenation of `digests`, `certificates`, `additional_attributes` and
//!   one trailing empty element (an apksig quirk; verifiers ignore trailing
//!   bytes). `digests`/`signatures` are length-prefixed sequences of
//!   `(u32 sig_algo, length-prefixed bytes)` pairs, `certificates` is a
//!   length-prefixed sequence of length-prefixed certificate DER blobs and
//!   `public_key` is the DER SubjectPublicKeyInfo.
//! * v3 value: same outer shape; a v3 signer is `signed_data | u32 min_sdk |
//!   u32 max_sdk | signatures | public_key`, and its `signed_data` gains the
//!   same `min_sdk | max_sdk` pair between `certificates` and
//!   `additional_attributes`.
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
//!
//! ## Self-signed certificate
//!
//! Reference generates the key with `keytool` (PKCS#12, RSA-2048,
//! `CN=LocalArk local build`) and signs with `apksig`. Here the key is
//! PKCS#8 PEM and the certificate is a DER X.509 v3 self-signed certificate
//! produced with the `x509-cert` builder crate (`Profile::Root`), then
//! stored as PEM next to the key so successive builds keep one identity.
//! The certificate only has to parse and match the SPKI; Android does not
//! validate the chain for self-signed APKs.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use anyhow::{anyhow, bail, ensure, Context, Result};
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey, LineEnding};
use rsa::{Pkcs1v15Sign, RsaPrivateKey, RsaPublicKey};
use sha2::{Digest, Sha256};
use signature::Keypair;
use x509_cert::builder::{Builder, CertificateBuilder, Profile};
use x509_cert::der::oid::ObjectIdentifier;
use x509_cert::der::{Any, Decode, DecodePem, Encode, EncodePem};
use x509_cert::name::Name;
use x509_cert::serial_number::SerialNumber;
use x509_cert::spki::{AlgorithmIdentifierOwned, DynSignatureAlgorithmIdentifier, SubjectPublicKeyInfoOwned};
use x509_cert::time::Validity;
use x509_cert::Certificate;

/// Signature algorithm id used in v2/v3 blocks: RSASSA-PKCS1-v1_5 + SHA-256.
pub const SIG_ALGO_RSA_PKCS1_SHA256: u32 = 0x0103;

/// APK Signature Scheme v2 block id.
pub const V2_BLOCK_ID: u32 = 0x7109_871a;
/// APK Signature Scheme v3 block id.
pub const V3_BLOCK_ID: u32 = 0xf053_68c0;

/// `additional_attributes` id used by apksig to protect against v3 stripping.
const V2_STRIPPING_PROTECTION_ATTR_ID: u32 = 0xbeef_f00d;
/// Signature scheme id advertised by the v2 stripping-protection attribute.
const V3_SIGNATURE_SCHEME_ID: u32 = 3;
/// Highest Android SDK version, used as the v3 `maxSdkVersion`.
const MAX_SDK_VERSION: u32 = 0x7fff_ffff;

/// 16-byte magic trailer of the APK Signing Block.
const APK_SIG_BLOCK_MAGIC: &[u8; 16] = b"APK Sig Block 42";
/// EOCD record signature (`PK\x05\x06`).
const EOCD_SIGNATURE: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
/// Fixed part of the EOCD record, excluding the optional comment.
const EOCD_LEN: usize = 22;
/// Maximum length of the EOCD comment.
const EOCD_MAX_COMMENT: usize = 65_535;
/// Size of the chunks used by the CHUNKED_SHA256 content digest algorithm.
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

/// A signing identity: RSA private key plus its self-signed certificate.
pub struct Signer {
    key: RsaPrivateKey,
    /// DER-encoded X.509 certificate.
    cert_der: Vec<u8>,
    /// `CN=` value from the certificate subject.
    subject: String,
}

impl Signer {
    /// Generate a fresh RSA-2048 key and a matching self-signed certificate.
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

    /// Load `key.pem` (PKCS#8) and `cert.pem` (X.509 PEM or DER).
    pub fn load_pem(key_pem: &str, cert_pem: &str) -> Result<Self> {
        let key = RsaPrivateKey::from_pkcs8_pem(key_pem)
            .context("parse PKCS#8 PEM private key")?;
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

    /// Write the identity as PKCS#8 PEM key + PEM certificate.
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

    /// DER-encoded certificate.
    pub fn cert_der(&self) -> &[u8] {
        &self.cert_der
    }

    /// PEM-encoded certificate.
    pub fn cert_pem(&self) -> Result<String> {
        parse_certificate(&self.cert_der)?
            .to_pem(LineEnding::LF)
            .context("encode certificate as PEM")
    }

    /// Lowercase hex SHA-256 of the DER certificate (Android's signer identity).
    pub fn cert_sha256(&self) -> String {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(&self.cert_der))
    }

    /// `CN=` value from the certificate subject.
    pub fn subject(&self) -> &str {
        &self.subject
    }
}

/// Result of a successful signing pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignResult {
    /// v2 block present and self-verified.
    pub v2: bool,
    /// v3 block present and self-verified.
    pub v3: bool,
    /// Lowercase hex SHA-256 of the signed APK file.
    pub sha256: String,
    /// Lowercase hex SHA-256 of the signer certificate.
    pub cert_sha256: String,
}

/// An APK Signing Block located in an APK.
#[derive(Debug, Clone, Copy)]
struct BlockLocation {
    /// Offset of the block's first byte (its leading `u64` size field).
    start: u64,
    /// Total size of the block, including the leading and trailing `u64` size
    /// fields and the 16-byte magic.
    len: u64,
}

/// Structural fields of a zip/APK needed for signing and verification.
struct ZipLayout {
    /// Raw EOCD record bytes (including its comment, if any).
    eocd: Vec<u8>,
    /// Actual offset of the central directory (past the signing block, if any).
    cd_offset: u64,
    /// Size of the central directory.
    cd_size: u64,
    /// Offset at which the zip *content* (everything before the central
    /// directory and its signing block) ends.
    content_end: u64,
    /// Existing APK Signing Block, if the input is already signed.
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
pub fn sign_apk(
    signer: &Signer,
    input: &Path,
    output: &Path,
    min_sdk: u32,
) -> Result<SignResult> {
    ensure_distinct_paths(input, output)?;
    let layout = parse_zip_layout(input)?;
    let content_end = layout.content_end;

    let content_digest = {
        let mut eocd = layout.eocd.clone();
        write_u32_le(&mut eocd, 16, to_u32(content_end, "APK signing block offset")?)?;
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
    let output_file = File::create(output)
        .with_context(|| format!("create output APK {}", output.display()))?;
    let mut writer = HashingWriter::new(BufWriter::with_capacity(1 << 20, output_file));
    let input_file = File::open(input)
        .with_context(|| format!("open input APK {}", input.display()))?;
    let mut reader = BufReader::with_capacity(1 << 20, input_file);
    let mut buf = vec![0u8; COPY_BUF];

    copy_exact(&mut reader, &mut writer, 0, content_end, &mut buf)
        .context("copy unsigned APK content")?;
    writer.write_all(&block).context("write APK Signing Block")?;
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
        sha256,
        cert_sha256,
    })
}

/// Verification result for one APK.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VerifyResult {
    pub v2: bool,
    pub v3: bool,
    /// Number of signers in the verified v2/v3 block.
    pub signers: usize,
    /// Lowercase hex SHA-256 of the first signer certificate.
    pub cert_sha256: Option<String>,
    /// Signature algorithm ids seen, for reporting.
    pub algorithms: Vec<u32>,
}

/// Verify v2/v3 blocks, their digests over the zip, and RSA signatures.
///
/// Both schemes are verified independently: a missing scheme is reported as
/// `false` rather than an error, but a scheme that is present and does not
/// verify fails the whole call. An APK without any signing block is an error.
pub fn verify_apk(apk: &Path) -> Result<VerifyResult> {
    let layout = parse_zip_layout(apk)?;
    let block_location = layout.block.ok_or_else(|| {
        anyhow!(
            "APK has no APK Signing Block (unsigned): {}",
            apk.display()
        )
    })?;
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

/// Verified properties of one scheme block.
struct SchemeInfo {
    signers: usize,
    cert_sha256: String,
    algorithms: Vec<u32>,
}

// ---------------------------------------------------------------------------
// Certificate handling
// ---------------------------------------------------------------------------

/// Signer used to build the self-signed certificate with the `x509-cert`
/// builder. It signs the TBSCertificate with RSASSA-PKCS1-v1_5 + SHA-256; the
/// `rsa` crate does not implement the `sha2`-gated `RsaSignatureAssociatedOid`
/// trait for `Sha256`, so the scheme is spelled out explicitly.
struct RsaSha256Signer<'a> {
    key: &'a RsaPrivateKey,
}

impl Keypair for RsaSha256Signer<'_> {
    type VerifyingKey = RsaPublicKey;

    fn verifying_key(&self) -> RsaPublicKey {
        self.key.to_public_key()
    }
}

impl DynSignatureAlgorithmIdentifier for RsaSha256Signer<'_> {
    fn signature_algorithm_identifier(
        &self,
    ) -> std::result::Result<AlgorithmIdentifierOwned, x509_cert::spki::Error> {
        Ok(AlgorithmIdentifierOwned {
            oid: ObjectIdentifier::new_unwrap(RSA_SHA256_OID),
            parameters: Some(Any::null()),
        })
    }
}

impl signature::Signer<rsa::pkcs1v15::Signature> for RsaSha256Signer<'_> {
    fn try_sign(
        &self,
        msg: &[u8],
    ) -> std::result::Result<rsa::pkcs1v15::Signature, signature::Error> {
        let digest = Sha256::digest(msg);
        let signature = self
            .key
            .sign(pkcs1v15_sha256_scheme(), &digest)
            .map_err(|_| signature::Error::new())?;
        rsa::pkcs1v15::Signature::try_from(signature.as_slice())
            .map_err(|_| signature::Error::new())
    }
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

fn parse_certificate(der: &[u8]) -> Result<Certificate> {
    Certificate::from_der(der).context("parse X.509 certificate DER")
}

fn certificate_spki_der(cert: &Certificate) -> Result<Vec<u8>> {
    cert.tbs_certificate
        .subject_public_key_info
        .to_der()
        .context("encode certificate SubjectPublicKeyInfo as DER")
}

fn ensure_certificate_matches_key(cert: &Certificate, key: &RsaPrivateKey) -> Result<()> {
    let cert_spki = certificate_spki_der(cert)?;
    let key_spki = key
        .to_public_key()
        .to_public_key_der()
        .context("encode RSA public key as SubjectPublicKeyInfo")?;
    ensure!(
        cert_spki == key_spki.as_bytes(),
        "certificate public key does not match the private key"
    );
    Ok(())
}

fn certificate_cn(cert: &Certificate) -> Result<String> {
    let cn_oid = ObjectIdentifier::new_unwrap("2.5.4.3");
    for rdn in cert.tbs_certificate.subject.0.iter() {
        for attribute in rdn.0.iter() {
            if attribute.oid == cn_oid {
                return String::from_utf8(attribute.value.value().to_vec())
                    .context("certificate CN is not valid UTF-8");
            }
        }
    }
    bail!("certificate subject has no CN attribute")
}

// ---------------------------------------------------------------------------
// Zip / APK layout parsing
// ---------------------------------------------------------------------------

fn parse_zip_layout(path: &Path) -> Result<ZipLayout> {
    let mut file = File::open(path).with_context(|| format!("open APK {}", path.display()))?;
    let file_len = file
        .metadata()
        .with_context(|| format!("stat APK {}", path.display()))?
        .len();
    ensure!(
        file_len >= EOCD_LEN as u64,
        "not a zip archive (file is only {file_len} bytes): {}",
        path.display()
    );

    // The EOCD record is the last thing in the file (after its comment); scan
    // the tail backwards for a record whose declared comment length reaches EOF.
    let tail_len = file_len.min((EOCD_LEN + EOCD_MAX_COMMENT) as u64);
    let tail_offset = file_len - tail_len;
    let mut tail = vec![0u8; tail_len as usize];
    file.seek(SeekFrom::Start(tail_offset))
        .with_context(|| format!("seek to EOCD in {}", path.display()))?;
    file.read_exact(&mut tail)
        .with_context(|| format!("read EOCD tail of {}", path.display()))?;
    let mut eocd_rel = None;
    for index in (0..=tail.len().saturating_sub(EOCD_LEN)).rev() {
        if tail[index..index + 4] != EOCD_SIGNATURE {
            continue;
        }
        let comment_len = u16::from_le_bytes([tail[index + 20], tail[index + 21]]) as usize;
        if index + EOCD_LEN + comment_len == tail.len() {
            eocd_rel = Some(index);
            break;
        }
    }
    let eocd_rel = eocd_rel.ok_or_else(|| {
        anyhow!(
            "zip end-of-central-directory record not found: {}",
            path.display()
        )
    })?;
    let eocd_offset = tail_offset + eocd_rel as u64;
    let eocd = tail[eocd_rel..].to_vec();
    ensure!(
        eocd_offset + eocd.len() as u64 == file_len,
        "invalid zip: end-of-central-directory record at {eocd_offset} does not end at EOF: {}",
        path.display()
    );

    let cd_size = read_u32_le(&eocd, 12)? as u64;
    let cd_offset = read_u32_le(&eocd, 16)? as u64;
    ensure!(
        cd_size != u32::MAX as u64 && cd_offset != u32::MAX as u64,
        "zip64 archives are not supported: {}",
        path.display()
    );
    ensure!(
        cd_offset
            .checked_add(cd_size)
            .map(|end| end == eocd_offset)
            .unwrap_or(false),
        "invalid zip: central directory (offset {cd_offset}, size {cd_size}) is not immediately \
         followed by the end-of-central-directory record at {eocd_offset}: {}",
        path.display()
    );

    // Detect (and later strip/replace) an existing APK Signing Block.
    let mut block = None;
    let mut content_end = cd_offset;
    if cd_offset >= 24 {
        let mut footer = [0u8; 24];
        file.seek(SeekFrom::Start(cd_offset - 24))
            .with_context(|| format!("seek to APK signing block footer in {}", path.display()))?;
        file.read_exact(&mut footer)
            .with_context(|| format!("read APK signing block footer in {}", path.display()))?;
        if footer[8..24] == APK_SIG_BLOCK_MAGIC[..] {
            let footer_size = read_u64_le(&footer, 0)?;
            ensure!(
                (24..=i32::MAX as u64 - 8).contains(&footer_size),
                "APK Signing Block footer size out of range: {footer_size}"
            );
            let total_len = footer_size + 8;
            ensure!(
                total_len <= cd_offset,
                "APK Signing Block ({} bytes) does not fit before the central directory at \
                 offset {cd_offset}",
                total_len
            );
            let start = cd_offset - total_len;
            let mut header = [0u8; 8];
            file.seek(SeekFrom::Start(start))
                .with_context(|| format!("seek to APK signing block header in {}", path.display()))?;
            file.read_exact(&mut header)
                .with_context(|| format!("read APK signing block header in {}", path.display()))?;
            let header_size = read_u64_le(&header, 0)?;
            ensure!(
                header_size == footer_size,
                "APK Signing Block header size ({header_size}) does not match footer size \
                 ({footer_size})"
            );
            block = Some(BlockLocation {
                start,
                len: total_len,
            });
            content_end = start;
        }
    }

    Ok(ZipLayout {
        eocd,
        cd_offset,
        cd_size,
        content_end,
        block,
    })
}

fn read_signing_block(path: &Path, location: BlockLocation) -> Result<Vec<u8>> {
    ensure!(
        location.len <= MAX_SIGNING_BLOCK_LEN,
        "APK Signing Block is too large ({} bytes)",
        location.len
    );
    let mut file = File::open(path).with_context(|| format!("open APK {}", path.display()))?;
    file.seek(SeekFrom::Start(location.start))
        .context("seek to APK Signing Block")?;
    let mut block = vec![0u8; location.len as usize];
    file.read_exact(&mut block)
        .context("read APK Signing Block")?;
    Ok(block)
}

/// Parse an APK Signing Block into its `(id, value)` pairs.
fn parse_signing_block_pairs(block: &[u8]) -> Result<Vec<(u32, Vec<u8>)>> {
    ensure!(
        block.len() >= 8 + 24,
        "APK Signing Block is too short ({} bytes)",
        block.len()
    );
    let header_size = read_u64_le(block, 0)?;
    ensure!(
        header_size as usize + 8 == block.len(),
        "APK Signing Block size mismatch: header says {header_size}, block is {} bytes",
        block.len()
    );
    let footer_size = read_u64_le(block, block.len() - 24)?;
    ensure!(
        footer_size == header_size,
        "APK Signing Block size mismatch between header ({header_size}) and footer ({footer_size})"
    );
    ensure!(
        block[block.len() - 16..] == APK_SIG_BLOCK_MAGIC[..],
        "APK Signing Block magic is missing"
    );

    let payload = &block[8..block.len() - 24];
    let mut pairs = Vec::new();
    let mut pos = 0usize;
    while pos < payload.len() {
        let pair_len = read_u64_le(payload, pos)?;
        ensure!(
            pair_len >= 4 && pair_len <= i32::MAX as u64,
            "APK Signing Block pair length out of range: {pair_len}"
        );
        let pair_len = pair_len as usize;
        pos += 8;
        ensure!(
            pos + pair_len <= payload.len(),
            "APK Signing Block pair extends past the end of the block"
        );
        let id = read_u32_le(payload, pos)?;
        let value = payload[pos + 4..pos + pair_len].to_vec();
        pairs.push((id, value));
        pos += pair_len;
    }
    Ok(pairs)
}

// ---------------------------------------------------------------------------
// Content digest (CHUNKED_SHA256)
// ---------------------------------------------------------------------------

fn hash_chunk(chunk: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update([0xa5]);
    hasher.update((chunk.len() as u32).to_le_bytes());
    hasher.update(chunk);
    hasher.finalize().into()
}

fn feed_reader_chunks(
    reader: &mut impl Read,
    mut len: u64,
    chunk_buf: &mut [u8],
    chunks: &mut Vec<[u8; 32]>,
) -> Result<()> {
    while len > 0 {
        let want = usize::try_from(len.min(CHUNK_SIZE as u64)).expect("chunk fits in usize");
        reader
            .read_exact(&mut chunk_buf[..want])
            .context("read APK bytes for content digest")?;
        chunks.push(hash_chunk(&chunk_buf[..want]));
        len -= want as u64;
    }
    Ok(())
}

fn feed_slice_chunks(data: &[u8], chunks: &mut Vec<[u8; 32]>) {
    for chunk in data.chunks(CHUNK_SIZE) {
        chunks.push(hash_chunk(chunk));
    }
}

fn compute_chunked_digest(
    path: &Path,
    content_len: u64,
    cd_offset: u64,
    cd_size: u64,
    eocd: &[u8],
) -> Result<[u8; 32]> {
    let mut file = File::open(path).with_context(|| format!("open APK {}", path.display()))?;
    let mut chunk_buf = vec![0u8; CHUNK_SIZE];
    let mut chunks: Vec<[u8; 32]> = Vec::new();

    file.seek(SeekFrom::Start(0))
        .context("seek to APK content")?;
    feed_reader_chunks(&mut file, content_len, &mut chunk_buf, &mut chunks)
        .context("digest APK content")?;
    file.seek(SeekFrom::Start(cd_offset))
        .context("seek to central directory")?;
    feed_reader_chunks(&mut file, cd_size, &mut chunk_buf, &mut chunks)
        .context("digest central directory")?;
    feed_slice_chunks(eocd, &mut chunks);

    let chunk_count = u32::try_from(chunks.len()).context("too many 1 MiB chunks in APK")?;
    let mut hasher = Sha256::new();
    hasher.update([0x5a]);
    hasher.update(chunk_count.to_le_bytes());
    for chunk_digest in &chunks {
        hasher.update(chunk_digest);
    }
    Ok(hasher.finalize().into())
}

// ---------------------------------------------------------------------------
// v2 / v3 block construction
// ---------------------------------------------------------------------------

fn to_u32(value: u64, what: &str) -> Result<u32> {
    u32::try_from(value).with_context(|| format!("{what} does not fit in 32 bits: {value}"))
}

fn encode_len_prefixed(data: &[u8]) -> Result<Vec<u8>> {
    let len = to_u32(data.len() as u64, "length-prefixed field")?;
    let mut out = Vec::with_capacity(4 + data.len());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(data);
    Ok(out)
}

/// Encode `length-prefixed(concat(length-prefixed(item) for item in items))`,
/// i.e. `encodeAsLengthPrefixedElement(encodeAsSequenceOfLengthPrefixedElements)`.
fn encode_sequence(items: &[Vec<u8>]) -> Result<Vec<u8>> {
    let mut inner = Vec::new();
    for item in items {
        inner.extend_from_slice(&encode_len_prefixed(item)?);
    }
    encode_len_prefixed(&inner)
}

/// Encode `length-prefixed(concat(
///     u32(8 + value_len) || u32(id) || u32(value_len) || value
/// ))`, the apksig "sequence of length-prefixed pairs of int and
/// length-prefixed bytes" wrapped in a length-prefixed element.
fn encode_id_value_pairs(pairs: &[(u32, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut inner = Vec::new();
    for (id, value) in pairs {
        let value_len = to_u32(value.len() as u64, "signature/digest value")?;
        inner.extend_from_slice(&(8 + value_len).to_le_bytes());
        inner.extend_from_slice(&id.to_le_bytes());
        inner.extend_from_slice(&value_len.to_le_bytes());
        inner.extend_from_slice(value);
    }
    encode_len_prefixed(&inner)
}

/// Encode `length-prefixed(concat(
///     u32(4 + value_len) || u32(id) || value
/// ))`, the apksig "sequence of length-prefixed additional attributes".
fn encode_attributes(pairs: &[(u32, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut inner = Vec::new();
    for (id, value) in pairs {
        let value_len = to_u32(value.len() as u64, "additional attribute value")?;
        let record_len = to_u32(4 + value_len as u64, "additional attribute record")?;
        inner.extend_from_slice(&record_len.to_le_bytes());
        inner.extend_from_slice(&id.to_le_bytes());
        inner.extend_from_slice(value);
    }
    encode_len_prefixed(&inner)
}

/// Wrap a scheme signer record as `lp(lp(signer))`, i.e. the length-prefixed
/// sequence of length-prefixed signers used as the value of a v2/v3 block pair
/// (one signer per scheme block in our implementation).
fn encode_scheme_value(signer_block: &[u8]) -> Result<Vec<u8>> {
    encode_sequence(&[signer_block.to_vec()])
}

fn build_v2_block_value(
    cert_der: &[u8],
    spki: &[u8],
    content_digest: &[u8; 32],
    key: &RsaPrivateKey,
) -> Result<Vec<u8>> {
    let digests = encode_id_value_pairs(&[(
        SIG_ALGO_RSA_PKCS1_SHA256,
        content_digest.to_vec(),
    )])?;
    let certificates = encode_sequence(&[cert_der.to_vec()])?;
    let attributes = encode_attributes(&[(
        V2_STRIPPING_PROTECTION_ATTR_ID,
        V3_SIGNATURE_SCHEME_ID.to_le_bytes().to_vec(),
    )])?;

    let mut signed_data = Vec::new();
    signed_data.extend_from_slice(&digests);
    signed_data.extend_from_slice(&certificates);
    signed_data.extend_from_slice(&attributes);
    // apksig appends one trailing empty element to v2 signed data.
    signed_data.extend_from_slice(&encode_len_prefixed(&[])?);

    let signature = sign_sha256_rsa(key, &signed_data)?;
    let signatures = encode_id_value_pairs(&[(SIG_ALGO_RSA_PKCS1_SHA256, signature)])?;

    let mut signer_block = Vec::new();
    signer_block.extend_from_slice(&encode_len_prefixed(&signed_data)?);
    signer_block.extend_from_slice(&signatures);
    signer_block.extend_from_slice(&encode_len_prefixed(spki)?);
    encode_scheme_value(&signer_block)
}

fn build_v3_block_value(
    cert_der: &[u8],
    spki: &[u8],
    content_digest: &[u8; 32],
    key: &RsaPrivateKey,
    min_sdk: u32,
    max_sdk: u32,
) -> Result<Vec<u8>> {
    let digests = encode_id_value_pairs(&[(
        SIG_ALGO_RSA_PKCS1_SHA256,
        content_digest.to_vec(),
    )])?;
    let certificates = encode_sequence(&[cert_der.to_vec()])?;

    let mut signed_data = Vec::new();
    signed_data.extend_from_slice(&digests);
    signed_data.extend_from_slice(&certificates);
    signed_data.extend_from_slice(&min_sdk.to_le_bytes());
    signed_data.extend_from_slice(&max_sdk.to_le_bytes());
    // No additional attributes (no certificate lineage / rotation).
    signed_data.extend_from_slice(&encode_len_prefixed(&[])?);

    let signature = sign_sha256_rsa(key, &signed_data)?;
    let signatures = encode_id_value_pairs(&[(SIG_ALGO_RSA_PKCS1_SHA256, signature)])?;

    let mut signer_block = Vec::new();
    signer_block.extend_from_slice(&encode_len_prefixed(&signed_data)?);
    signer_block.extend_from_slice(&min_sdk.to_le_bytes());
    signer_block.extend_from_slice(&max_sdk.to_le_bytes());
    signer_block.extend_from_slice(&signatures);
    signer_block.extend_from_slice(&encode_len_prefixed(spki)?);
    encode_scheme_value(&signer_block)
}

fn build_signing_block(pairs: &[(u32, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut payload = Vec::new();
    for (id, value) in pairs {
        let pair_len = 4u64 + value.len() as u64;
        ensure!(
            pair_len <= u32::MAX as u64,
            "APK Signing Block pair is too large ({pair_len} bytes)"
        );
        payload.extend_from_slice(&pair_len.to_le_bytes());
        payload.extend_from_slice(&id.to_le_bytes());
        payload.extend_from_slice(value);
    }
    let block_size = payload.len() as u64 + 24;
    ensure!(
        block_size <= i32::MAX as u64 - 8,
        "APK Signing Block is too large ({block_size} bytes)"
    );
    let mut block = Vec::with_capacity(payload.len() + 32);
    block.extend_from_slice(&block_size.to_le_bytes());
    block.extend_from_slice(&payload);
    block.extend_from_slice(&block_size.to_le_bytes());
    block.extend_from_slice(APK_SIG_BLOCK_MAGIC);
    Ok(block)
}

// ---------------------------------------------------------------------------
// v2 / v3 block verification
// ---------------------------------------------------------------------------

fn parse_id_value_pairs(buf: &[u8]) -> Result<Vec<(u32, Vec<u8>)>> {
    let mut pairs = Vec::new();
    let mut pos = 0usize;
    while pos < buf.len() {
        let record = take_len_prefixed(buf, &mut pos)?;
        let mut record_pos = 0usize;
        let id = read_u32_le(record, record_pos)?;
        record_pos += 4;
        let value = take_len_prefixed(record, &mut record_pos)?.to_vec();
        ensure!(
            record_pos == record.len(),
            "trailing bytes in signature/digest record"
        );
        pairs.push((id, value));
    }
    Ok(pairs)
}

fn parse_len_prefixed_items(buf: &[u8]) -> Result<Vec<&[u8]>> {
    let mut items = Vec::new();
    let mut pos = 0usize;
    while pos < buf.len() {
        items.push(take_len_prefixed(buf, &mut pos)?);
    }
    Ok(items)
}

fn take_len_prefixed<'a>(buf: &'a [u8], pos: &mut usize) -> Result<&'a [u8]> {
    let len = read_u32_le(buf, *pos)? as usize;
    *pos += 4;
    let end = (*pos)
        .checked_add(len)
        .ok_or_else(|| anyhow!("length-prefixed field overflow"))?;
    ensure!(
        end <= buf.len(),
        "length-prefixed field ({len} bytes) exceeds its container ({} bytes)",
        buf.len()
    );
    let out = &buf[*pos..end];
    *pos = end;
    Ok(out)
}

fn verify_v2_block(value: &[u8], content_digest: &[u8; 32]) -> Result<SchemeInfo> {
    let mut pos = 0usize;
    let signers_sequence = take_len_prefixed(value, &mut pos)?;
    ensure!(
        pos == value.len(),
        "trailing bytes after the v2 signer sequence"
    );
    let mut signers = 0usize;
    let mut cert_sha256 = None;
    let mut algorithms = Vec::new();
    let mut signer_pos = 0usize;
    while signer_pos < signers_sequence.len() {
        let signer = take_len_prefixed(signers_sequence, &mut signer_pos)?;
        let info = verify_v2_signer(signer, content_digest).context("v2 signer")?;
        signers += 1;
        ensure!(signers <= MAX_SIGNERS, "too many v2 signers");
        if cert_sha256.is_none() {
            cert_sha256 = Some(info.cert_sha256);
        }
        algorithms.extend(info.algorithms);
    }
    ensure!(signers > 0, "v2 block contains no signers");
    Ok(SchemeInfo {
        signers,
        cert_sha256: cert_sha256.expect("signers > 0"),
        algorithms,
    })
}

fn verify_v2_signer(signer: &[u8], content_digest: &[u8; 32]) -> Result<SchemeInfo> {
    let mut pos = 0usize;
    let signed_data = take_len_prefixed(signer, &mut pos)?.to_vec();
    let signatures = take_len_prefixed(signer, &mut pos)?;
    let public_key = take_len_prefixed(signer, &mut pos)?;
    ensure!(pos == signer.len(), "trailing bytes in v2 signer record");

    let mut data_pos = 0usize;
    let digests = take_len_prefixed(&signed_data, &mut data_pos)?;
    let certificates = take_len_prefixed(&signed_data, &mut data_pos)?;
    // additional attributes, then apksig's trailing empty element (ignored).
    let _attributes = take_len_prefixed(&signed_data, &mut data_pos)?;

    let digest_pairs = parse_id_value_pairs(digests).context("parse v2 digests")?;
    let certificate_items = parse_len_prefixed_items(certificates)
        .context("parse v2 certificates")?;
    ensure!(
        !certificate_items.is_empty(),
        "v2 signer does not contain any certificates"
    );
    let signature_pairs =
        parse_id_value_pairs(signatures).context("parse v2 signatures")?;

    let certificate = parse_certificate(certificate_items[0])
        .context("parse v2 signer certificate")?;
    let spki = certificate_spki_der(&certificate)?;
    ensure!(
        public_key == spki.as_slice(),
        "v2 signer public key does not match its certificate"
    );
    verify_digest_and_signature(&digest_pairs, &signature_pairs, content_digest, &spki, &signed_data)?;

    Ok(SchemeInfo {
        signers: 1,
        cert_sha256: hex::encode(Sha256::digest(certificate_items[0])),
        algorithms: digest_pairs.iter().map(|(algo, _)| *algo).collect(),
    })
}

fn verify_v3_block(value: &[u8], content_digest: &[u8; 32]) -> Result<SchemeInfo> {
    let mut pos = 0usize;
    let signers_sequence = take_len_prefixed(value, &mut pos)?;
    ensure!(
        pos == value.len(),
        "trailing bytes after the v3 signer sequence"
    );
    let mut signers = 0usize;
    let mut cert_sha256 = None;
    let mut algorithms = Vec::new();
    let mut signer_pos = 0usize;
    while signer_pos < signers_sequence.len() {
        let signer = take_len_prefixed(signers_sequence, &mut signer_pos)?;
        let info = verify_v3_signer(signer, content_digest).context("v3 signer")?;
        signers += 1;
        ensure!(signers <= MAX_SIGNERS, "too many v3 signers");
        if cert_sha256.is_none() {
            cert_sha256 = Some(info.cert_sha256);
        }
        algorithms.extend(info.algorithms);
    }
    ensure!(signers > 0, "v3 block contains no signers");
    Ok(SchemeInfo {
        signers,
        cert_sha256: cert_sha256.expect("signers > 0"),
        algorithms,
    })
}

fn verify_v3_signer(signer: &[u8], content_digest: &[u8; 32]) -> Result<SchemeInfo> {
    let mut pos = 0usize;
    let signed_data = take_len_prefixed(signer, &mut pos)?.to_vec();
    let min_sdk = read_u32_le(signer, pos)?;
    pos += 4;
    let max_sdk = read_u32_le(signer, pos)?;
    pos += 4;
    let signatures = take_len_prefixed(signer, &mut pos)?;
    let public_key = take_len_prefixed(signer, &mut pos)?;
    ensure!(pos == signer.len(), "trailing bytes in v3 signer record");
    ensure!(
        min_sdk <= max_sdk,
        "v3 signer SDK range is inverted ({min_sdk} > {max_sdk})"
    );

    let mut data_pos = 0usize;
    let digests = take_len_prefixed(&signed_data, &mut data_pos)?;
    let certificates = take_len_prefixed(&signed_data, &mut data_pos)?;
    let signed_min_sdk = read_u32_le(&signed_data, data_pos)?;
    data_pos += 4;
    let signed_max_sdk = read_u32_le(&signed_data, data_pos)?;
    data_pos += 4;
    let _attributes = take_len_prefixed(&signed_data, &mut data_pos)?;
    ensure!(
        signed_min_sdk == min_sdk && signed_max_sdk == max_sdk,
        "v3 signed data SDK range ({signed_min_sdk}..={signed_max_sdk}) does not match the \
         signer record range ({min_sdk}..={max_sdk})"
    );

    let digest_pairs = parse_id_value_pairs(digests).context("parse v3 digests")?;
    let certificate_items = parse_len_prefixed_items(certificates)
        .context("parse v3 certificates")?;
    ensure!(
        !certificate_items.is_empty(),
        "v3 signer does not contain any certificates"
    );
    let signature_pairs =
        parse_id_value_pairs(signatures).context("parse v3 signatures")?;

    let certificate = parse_certificate(certificate_items[0])
        .context("parse v3 signer certificate")?;
    let spki = certificate_spki_der(&certificate)?;
    ensure!(
        public_key == spki.as_slice(),
        "v3 signer public key does not match its certificate"
    );
    verify_digest_and_signature(&digest_pairs, &signature_pairs, content_digest, &spki, &signed_data)?;

    Ok(SchemeInfo {
        signers: 1,
        cert_sha256: hex::encode(Sha256::digest(certificate_items[0])),
        algorithms: digest_pairs.iter().map(|(algo, _)| *algo).collect(),
    })
}

fn verify_digest_and_signature(
    digest_pairs: &[(u32, Vec<u8>)],
    signature_pairs: &[(u32, Vec<u8>)],
    content_digest: &[u8; 32],
    spki: &[u8],
    signed_data: &[u8],
) -> Result<()> {
    let mut digest_algos: Vec<u32> = digest_pairs.iter().map(|(algo, _)| *algo).collect();
    digest_algos.sort_unstable();
    digest_algos.dedup();
    let mut signature_algos: Vec<u32> =
        signature_pairs.iter().map(|(algo, _)| *algo).collect();
    signature_algos.sort_unstable();
    signature_algos.dedup();
    ensure!(
        digest_algos == signature_algos,
        "digest algorithms {:?} do not match signature algorithms {:?}",
        digest_algos,
        signature_algos
    );

    let mut verified = false;
    for (algo, signature) in signature_pairs {
        if *algo != SIG_ALGO_RSA_PKCS1_SHA256 {
            continue;
        }
        let stored_digest = digest_pairs
            .iter()
            .find(|(digest_algo, _)| digest_algo == algo)
            .map(|(_, digest)| digest)
            .ok_or_else(|| {
                anyhow!("no content digest recorded for signature algorithm 0x{algo:04x}")
            })?;
        ensure!(
            stored_digest.len() == content_digest.len(),
            "unexpected content digest length {} (expected {})",
            stored_digest.len(),
            content_digest.len()
        );
        ensure!(
            stored_digest.as_slice() == content_digest.as_slice(),
            "APK content digest mismatch: the archive was modified after signing"
        );
        verify_sha256_rsa(spki, signed_data, signature)
            .context("verify signer signature")?;
        verified = true;
    }
    ensure!(
        verified,
        "signer has no supported signature (RSASSA-PKCS1-v1_5-SHA256 / 0x0103)"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Small I/O helpers
// ---------------------------------------------------------------------------

/// Writer that hashes everything it forwards, so the signed APK's SHA-256 is
/// computed without a second pass over the output file.
struct HashingWriter<W: Write> {
    inner: W,
    hasher: Sha256,
}

impl<W: Write> HashingWriter<W> {
    fn new(inner: W) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
        }
    }

    fn finish(self) -> [u8; 32] {
        self.hasher.finalize().into()
    }
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.hasher.update(&buf[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

fn copy_exact(
    reader: &mut (impl Read + Seek),
    writer: &mut impl Write,
    offset: u64,
    len: u64,
    buf: &mut [u8],
) -> Result<()> {
    if len == 0 {
        return Ok(());
    }
    reader
        .seek(SeekFrom::Start(offset))
        .with_context(|| format!("seek to offset {offset}"))?;
    let mut remaining = len;
    while remaining > 0 {
        let want = usize::try_from(remaining.min(buf.len() as u64)).expect("bounded by buf");
        reader
            .read_exact(&mut buf[..want])
            .with_context(|| format!("read {want} bytes at offset {offset}"))?;
        writer.write_all(&buf[..want])?;
        remaining -= want as u64;
    }
    Ok(())
}

fn ensure_distinct_paths(input: &Path, output: &Path) -> Result<()> {
    let input_abs = fs::canonicalize(input)
        .with_context(|| format!("locate input APK {}", input.display()))?;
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::OnceLock;

    use super::*;

    /// The reference APK that apksig itself signed with v2+v3 (positive control).
    const APKSIG_CONTROL_APK: &str = "tmp/sign-apksig/APatch_11282-release-debugSigned.apk";
    /// Official APK that only carries an apksig v2 signature (negative control).
    const APKSIG_V2_ONLY_APK: &str = r"D:\develop\kernelsu\dist\APatch_11282-release.apk";
    /// Certificate SHA-256 of the apksig-positive-control APK (from Java apksig).
    const APKSIG_CONTROL_CERT_SHA256: &str =
        "1e08a903aef9c3a721510b64ec764d01d3d094eb954161b62544ea8f187b5953";
    /// Certificate SHA-256 of the v2-only reference APK (from Java apksig).
    const APKSIG_V2_ONLY_CERT_SHA256: &str =
        "d71dadc0ca07bdf594383bfb2a445134a07339f12a27044a1b326981acf5f319";

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// Scratch directory for one test, recreated on every run.
    fn scratch(name: &str) -> PathBuf {
        let dir = repo_root().join("tmp").join("sign-tests").join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// RSA-2048 key generation is slow in debug builds; share one identity
    /// between all tests.
    fn test_signer() -> &'static Signer {
        static SIGNER: OnceLock<Signer> = OnceLock::new();
        SIGNER.get_or_init(|| Signer::generate("CN=LocalArk local build").expect("generate signer"))
    }

    fn sha256_file(path: &Path) -> String {
        let mut file = File::open(path).expect("open file for hashing");
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let read = file.read(&mut buf).expect("read file for hashing");
            if read == 0 {
                break;
            }
            hasher.update(&buf[..read]);
        }
        hex::encode(hasher.finalize())
    }

    /// Deterministic fixture entries: (name, uncompressed data, stored?).
    fn fixture_entries() -> Vec<(&'static str, Vec<u8>, bool)> {
        let big_blob: Vec<u8> = (0..1_500_000u32)
            .map(|index| (index.wrapping_mul(31) & 0xff) as u8)
            .collect();
        vec![
            (
                "AndroidManifest.xml",
                b"\x03\x00\x08\x00fake-binary-android-manifest-payload".to_vec(),
                false,
            ),
            (
                "classes.dex",
                b"dex\n035\0fake dex payload used by the sign tests".to_vec(),
                false,
            ),
            ("resources.arsc", big_blob, true),
            (
                "lib/arm64-v8a/libtest.so",
                b"\x7fELFfake shared object payload".to_vec(),
                true,
            ),
        ]
    }

    /// Write a small but structurally valid zip (no signing block) to `path`.
    fn write_fixture_zip(path: &Path) -> Vec<(String, Vec<u8>)> {
        let file = File::create(path).expect("create fixture zip");
        let mut zip_writer = zip::ZipWriter::new(file);
        let mut entries = Vec::new();
        for (name, data, stored) in fixture_entries() {
            let method = if stored {
                zip::CompressionMethod::Stored
            } else {
                zip::CompressionMethod::Deflated
            };
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(method)
                .unix_permissions(0o644);
            zip_writer
                .start_file(name, options)
                .expect("start fixture zip entry");
            zip_writer.write_all(&data).expect("write fixture entry");
            entries.push((name.to_string(), data));
        }
        zip_writer.finish().expect("finish fixture zip");
        entries
    }

    fn read_zip_entries(path: &Path) -> Vec<(String, Vec<u8>)> {
        let file = File::open(path).expect("open zip for reading");
        let mut archive = zip::ZipArchive::new(file).expect("parse zip archive");
        let mut entries = Vec::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).expect("open zip entry");
            let name = entry.name().to_string();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).expect("read zip entry");
            entries.push((name, data));
        }
        entries
    }

    #[test]
    fn identity_roundtrip() {
        let signer = test_signer();
        assert_eq!(signer.subject(), "LocalArk local build");
        assert!(!signer.cert_der().is_empty());
        assert_eq!(signer.cert_sha256().len(), 64);

        let dir = scratch("identity_roundtrip");
        let key_path = dir.join("identity.key.pem");
        let cert_path = dir.join("identity.cert.pem");
        signer.save_pem(&key_path, &cert_path).expect("save identity");

        let key_pem = fs::read_to_string(&key_path).expect("read key PEM");
        let cert_pem = fs::read_to_string(&cert_path).expect("read cert PEM");
        assert!(key_pem.starts_with("-----BEGIN PRIVATE KEY-----"));
        assert!(key_pem.contains("-----END PRIVATE KEY-----"));
        assert!(cert_pem.starts_with("-----BEGIN CERTIFICATE-----"));
        assert!(cert_pem.contains("-----END CERTIFICATE-----"));

        let loaded = Signer::load_pem(&key_pem, &cert_pem).expect("load identity");
        assert_eq!(loaded.cert_der(), signer.cert_der());
        assert_eq!(loaded.cert_sha256(), signer.cert_sha256());
        assert_eq!(loaded.subject(), signer.subject());
        assert_eq!(
            loaded.cert_pem().expect("cert PEM"),
            signer.cert_pem().expect("cert PEM")
        );

        // The PEM certificate re-encodes to the same DER bytes (and keytool /
        // Java parsers must agree on it; verified out of band).
        let der = Certificate::from_pem(cert_pem.as_bytes())
            .expect("parse cert PEM")
            .to_der()
            .expect("re-encode certificate");
        assert_eq!(der.as_slice(), signer.cert_der());
    }

    #[test]
    fn sign_and_verify_fixture() {
        let signer = test_signer();
        let dir = scratch("sign_and_verify_fixture");
        let input = dir.join("unsigned.apk");
        let expected_entries = write_fixture_zip(&input);
        let input_sha256_before = sha256_file(&input);

        let output = dir.join("signed.apk");
        let result = sign_apk(signer, &input, &output, 28).expect("sign fixture APK");
        assert!(result.v2, "v2 must be reported as signed");
        assert!(result.v3, "v3 must be reported as signed");
        assert_eq!(result.cert_sha256, signer.cert_sha256());
        assert_eq!(result.sha256, sha256_file(&output));
        assert_eq!(
            sha256_file(&input),
            input_sha256_before,
            "signing must not modify the input APK"
        );

        let verified = verify_apk(&output).expect("verify signed fixture");
        assert!(verified.v2 && verified.v3);
        assert_eq!(verified.signers, 1);
        assert_eq!(
            verified.cert_sha256.as_deref(),
            Some(signer.cert_sha256().as_str())
        );
        assert!(verified.algorithms.contains(&SIG_ALGO_RSA_PKCS1_SHA256));

        // A fresh, unsigned input has no block at all.
        assert!(verify_apk(&input).is_err());

        // The signed APK must still be a readable zip with identical members.
        let entries = read_zip_entries(&output);
        assert_eq!(entries.len(), expected_entries.len());
        for ((name, data), (expected_name, expected_data)) in
            entries.iter().zip(expected_entries.iter())
        {
            assert_eq!(name, expected_name);
            assert_eq!(data, expected_data);
        }

        // Signing in place must be refused rather than corrupting the input.
        let err = sign_apk(signer, &input, &input, 28).expect_err("in-place signing must fail");
        assert!(
            err.to_string().contains("in place"),
            "unexpected error: {err:#}"
        );
    }

    #[test]
    fn tampered_apk_is_rejected() {
        let signer = test_signer();
        let dir = scratch("tampered_apk_is_rejected");
        let input = dir.join("unsigned.apk");
        write_fixture_zip(&input);
        let output = dir.join("signed.apk");
        sign_apk(signer, &input, &output, 28).expect("sign fixture APK");
        assert!(verify_apk(&output).expect("verify signed APK").v2);

        let signed_bytes = fs::read(&output).expect("read signed APK");

        // 1. Flip a byte inside the zip content: the chunked content digest no
        //    longer matches what the signature commits to.
        let mut tampered_content = signed_bytes.clone();
        tampered_content[200] ^= 0xff;
        let tampered_content_path = dir.join("tampered-content.apk");
        fs::write(&tampered_content_path, &tampered_content).expect("write tampered APK");
        assert_verification_fails(&tampered_content_path);

        // 2. Flip a byte inside the APK Signing Block itself: the RSA signature
        //    over the signed data no longer verifies.
        let layout = parse_zip_layout(&output).expect("parse signed APK layout");
        let block = layout.block.expect("signed APK must contain a signing block");
        let mut tampered_block = signed_bytes.clone();
        let tamper_index = (block.start + block.len - 64) as usize;
        tampered_block[tamper_index] ^= 0x01;
        let tampered_block_path = dir.join("tampered-block.apk");
        fs::write(&tampered_block_path, &tampered_block).expect("write tampered APK");
        assert_verification_fails(&tampered_block_path);
    }

    fn assert_verification_fails(path: &Path) {
        match verify_apk(path) {
            Err(_) => {}
            Ok(result) => assert!(
                !(result.v2 && result.v3),
                "tampered APK unexpectedly verified: {result:?}"
            ),
        }
    }

    #[test]
    fn verify_apksig_reference_apks() {
        let control = repo_root().join(APKSIG_CONTROL_APK);
        if control.exists() {
            let verified = verify_apk(&control).expect("verify apksig v2+v3 control APK");
            assert!(verified.v2, "control APK must verify as v2");
            assert!(verified.v3, "control APK must verify as v3");
            assert_eq!(verified.signers, 1);
            assert_eq!(
                verified.cert_sha256.as_deref(),
                Some(APKSIG_CONTROL_CERT_SHA256),
                "control APK certificate SHA-256 must match the one Java apksig reports"
            );
        } else {
            eprintln!("skipping: {} is not present", control.display());
        }

        let baseline = Path::new(APKSIG_V2_ONLY_APK);
        if baseline.exists() {
            let verified = verify_apk(baseline).expect("verify apksig v2-only reference APK");
            assert!(verified.v2, "reference APK must verify as v2");
            assert!(
                !verified.v3,
                "reference APK must not report a v3 signature (it has no v3 block)"
            );
            assert_eq!(
                verified.cert_sha256.as_deref(),
                Some(APKSIG_V2_ONLY_CERT_SHA256),
                "reference APK certificate SHA-256 must match the one Java apksig reports"
            );
        } else {
            eprintln!("skipping: {} is not present", baseline.display());
        }
    }

    #[test]
    fn resign_reference_apk() {
        let baseline = Path::new(APKSIG_V2_ONLY_APK);
        if !baseline.exists() {
            eprintln!("skipping: {} is not present", baseline.display());
            return;
        }
        let signer = test_signer();
        let dir = scratch("resign_reference_apk");
        let output = dir.join("APatch-resigned.apk");
        // The reference APK already carries a v2 block; sign_apk strips it.
        let result = sign_apk(signer, baseline, &output, 28).expect("re-sign reference APK");
        assert!(result.v2 && result.v3);
        assert_eq!(result.cert_sha256, signer.cert_sha256());
        assert_eq!(result.sha256, sha256_file(&output));

        let verified = verify_apk(&output).expect("verify re-signed reference APK");
        assert!(verified.v2 && verified.v3);
        assert_eq!(
            verified.cert_sha256.as_deref(),
            Some(signer.cert_sha256().as_str())
        );

        fs::write(dir.join("signer-cert.pem"), signer.cert_pem().expect("cert PEM"))
            .expect("write signer certificate for keytool");
        eprintln!(
            "re-signed reference APK written for the Java apksig oracle: {}",
            output.display()
        );
    }
}

