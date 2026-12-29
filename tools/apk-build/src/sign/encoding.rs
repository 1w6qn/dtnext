use super::*;

pub(super) fn to_u32(value: u64, what: &str) -> Result<u32> {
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

pub(super) fn build_v2_block_value(
    cert_der: &[u8],
    spki: &[u8],
    content_digest: &[u8; 32],
    key: &RsaPrivateKey,
) -> Result<Vec<u8>> {
    let digests = encode_id_value_pairs(&[(SIG_ALGO_RSA_PKCS1_SHA256, content_digest.to_vec())])?;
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

pub(super) fn build_v3_block_value(
    cert_der: &[u8],
    spki: &[u8],
    content_digest: &[u8; 32],
    key: &RsaPrivateKey,
    min_sdk: u32,
    max_sdk: u32,
) -> Result<Vec<u8>> {
    let digests = encode_id_value_pairs(&[(SIG_ALGO_RSA_PKCS1_SHA256, content_digest.to_vec())])?;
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

pub(super) fn build_signing_block(pairs: &[(u32, Vec<u8>)]) -> Result<Vec<u8>> {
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
