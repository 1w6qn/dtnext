use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub(crate) fn read_token(path: &Path) -> io::Result<String> {
    let mut text = String::new();
    File::open(path)?.take(1025).read_to_string(&mut text)?;
    let token = text.trim();
    if text.len() > 1024 || token.len() < 32 || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid admin token: expected at least 32 printable ASCII characters without spaces (file limit 1024 bytes)",
        ));
    }
    Ok(token.to_owned())
}

pub struct TokenFile {
    path: PathBuf,
    token: String,
}

impl TokenFile {
    pub fn load_or_create(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        match read_token(&path) {
            Ok(token) => return Ok(Self { path, token }),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        fs::create_dir_all(dir)?;
        let token = rand_hex::<32>();
        let mut staged = tempfile::NamedTempFile::new_in(dir)?;
        writeln!(staged, "{token}")?;
        staged.as_file().sync_all()?;
        let token = match staged.persist_noclobber(&path) {
            Ok(_) => {
                tracing::info!(path = %path.display(), "admin token generated");
                token
            }
            Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => read_token(&path)?,
            Err(err) => return Err(err.error),
        };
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
