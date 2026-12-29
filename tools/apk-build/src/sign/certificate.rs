use super::*;

/// Signer used to build the self-signed certificate with the `x509-cert`
/// builder. It signs the TBSCertificate with RSASSA-PKCS1-v1_5 + SHA-256; the
/// `rsa` crate does not implement the `sha2`-gated `RsaSignatureAssociatedOid`
/// trait for `Sha256`, so the scheme is spelled out explicitly.
pub(super) struct RsaSha256Signer<'a> {
    pub(super) key: &'a RsaPrivateKey,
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

pub(super) fn parse_certificate(der: &[u8]) -> Result<Certificate> {
    Certificate::from_der(der).context("parse X.509 certificate DER")
}

pub(super) fn certificate_spki_der(cert: &Certificate) -> Result<Vec<u8>> {
    cert.tbs_certificate
        .subject_public_key_info
        .to_der()
        .context("encode certificate SubjectPublicKeyInfo as DER")
}

pub(super) fn ensure_certificate_matches_key(cert: &Certificate, key: &RsaPrivateKey) -> Result<()> {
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

pub(super) fn certificate_cn(cert: &Certificate) -> Result<String> {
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
