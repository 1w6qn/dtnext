use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub struct TokenFile {
    path: PathBuf,
    token: String,
}

impl TokenFile {
    pub fn load_or_create(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Ok(text) = std::fs::read_to_string(&path) {
            let token = text.trim().to_string();
            if token.len() >= 32 {
                return Ok(Self { path, token });
            }
            tracing::warn!(path = %path.display(), "admin token file is too short; regenerating");
        }
        let token = rand_hex::<32>();
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        std::fs::write(&path, format!("{token}\n"))?;
        tracing::info!(path = %path.display(), "admin token generated");
        Ok(Self { path, token })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// token 指纹（sha256 前 8 字节 hex）：日志/审计里只出现指纹，不出现 token。
    pub fn fingerprint(&self) -> String {
        let digest = Sha256::digest(self.token.as_bytes());
        hex::encode(&digest[..8])
    }

    /// 常量时间比较，避免按字节提前返回。
    pub fn verify(&self, given: &str) -> bool {
        let a = self.token.as_bytes();
        let b = given.as_bytes();
        if a.len() != b.len() {
            return false;
        }
        let mut diff = 0u8;
        for (x, y) in a.iter().zip(b.iter()) {
            diff |= x ^ y;
        }
        diff == 0
    }
}

pub(crate) fn rand_hex<const N: usize>() -> String {
    use rand::RngCore;
    let mut buf = [0u8; N];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    hex::encode(buf)
}
