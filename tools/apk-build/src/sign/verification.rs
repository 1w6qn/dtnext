use super::*;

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

pub(super) fn verify_v2_block(value: &[u8], content_digest: &[u8; 32]) -> Result<SchemeInfo> {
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
    let certificate_items =
        parse_len_prefixed_items(certificates).context("parse v2 certificates")?;
    ensure!(
        !certificate_items.is_empty(),
        "v2 signer does not contain any certificates"
    );
    let signature_pairs = parse_id_value_pairs(signatures).context("parse v2 signatures")?;

    let certificate =
        parse_certificate(certificate_items[0]).context("parse v2 signer certificate")?;
    let spki = certificate_spki_der(&certificate)?;
    ensure!(
        public_key == spki.as_slice(),
        "v2 signer public key does not match its certificate"
    );
    verify_digest_and_signature(
        &digest_pairs,
        &signature_pairs,
        content_digest,
        &spki,
        &signed_data,
    )?;

    Ok(SchemeInfo {
        signers: 1,
        cert_sha256: hex::encode(Sha256::digest(certificate_items[0])),
        algorithms: digest_pairs.iter().map(|(algo, _)| *algo).collect(),
    })
}

pub(super) fn verify_v3_block(value: &[u8], content_digest: &[u8; 32]) -> Result<SchemeInfo> {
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
    let certificate_items =
        parse_len_prefixed_items(certificates).context("parse v3 certificates")?;
    ensure!(
        !certificate_items.is_empty(),
        "v3 signer does not contain any certificates"
    );
    let signature_pairs = parse_id_value_pairs(signatures).context("parse v3 signatures")?;

    let certificate =
        parse_certificate(certificate_items[0]).context("parse v3 signer certificate")?;
    let spki = certificate_spki_der(&certificate)?;
    ensure!(
        public_key == spki.as_slice(),
        "v3 signer public key does not match its certificate"
    );
    verify_digest_and_signature(
        &digest_pairs,
        &signature_pairs,
        content_digest,
        &spki,
        &signed_data,
    )?;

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
    let mut signature_algos: Vec<u32> = signature_pairs.iter().map(|(algo, _)| *algo).collect();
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
        verify_sha256_rsa(spki, signed_data, signature).context("verify signer signature")?;
        verified = true;
    }
    ensure!(
        verified,
        "signer has no supported signature (RSASSA-PKCS1-v1_5-SHA256 / 0x0103)"
    );
    Ok(())
}
