//! A release descriptor is the signed, hash-addressed inventory. The public
//! key comes only from local administrator configuration, never the download.
use super::{get, installed, relative, resources, Candidate, Update};
use anyhow::{bail, ensure, Context, Result};
use ring::signature;
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Trust {
    public_key: String,
    signature: String,
}

fn decode<const N: usize>(value: &str) -> Result<[u8; N]> {
    ensure!(
        value.len() == 2 * N && value.bytes().all(|v| v.is_ascii_hexdigit()),
        "验签字段必须是 {} 位十六进制",
        2 * N
    );
    let mut buf = [0; N];
    for (i, v) in buf.iter_mut().enumerate() {
        *v = u8::from_str_radix(&value[i * 2..i * 2 + 2], 16)?;
    }
    Ok(buf)
}

impl Trust {
    pub(super) fn check(&self) -> Result<()> {
        decode::<32>(&self.public_key)?;
        ensure!(
            !self.signature.is_empty() && !self.signature.starts_with("http://"),
            "发布签名必须来自受信任的本地文件或 HTTPS，不能使用明文 HTTP"
        );
        Ok(())
    }

    pub(super) fn verify(
        &self,
        update: &Update,
        candidate: &Candidate,
        offline: bool,
    ) -> Result<()> {
        let signed = installed::read_file(
            &candidate.stage.path().join("release.json"),
            2 * 1024 * 1024,
        )?;
        ensure!(
            resources::sha256(&signed) == candidate.id,
            "验签前资源清单已改变"
        );
        let source = self.signature.replace("{release}", &candidate.id);
        let bytes = if source.starts_with("https://") {
            ensure!(!offline, "本机准备只读取本地签名文件，不会联网");
            get(&update.client, &source, 256, update.config.retries)?
        } else {
            if source.contains("://") {
                bail!("不支持此签名来源");
            }
            installed::read_file(&relative(&update.base, Path::new(&source)), 256)
                .with_context(|| format!("缺少发布 {} 的独立签名文件", candidate.id))?
        };
        let key = decode::<32>(&self.public_key)?;
        let sig = decode::<64>(std::str::from_utf8(&bytes)?.trim())?;
        signature::UnparsedPublicKey::new(&signature::ED25519, key)
            .verify(&signed, &sig)
            .map_err(|_| {
                anyhow::anyhow!("发布 {} 的 Ed25519 签名不匹配，没有切换资源", candidate.id)
            })?;
        Ok(())
    }
}
