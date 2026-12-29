use super::{index, Distribution, Object};
use anyhow::{ensure, Context, Result};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex as MapMutex},
};
use tokio::{
    fs::{self, File, OpenOptions},
    io::AsyncWriteExt,
    sync::{Mutex, Semaphore},
};

// Large packs keep streaming through the existing proxy; a cache miss must not
// hold the first byte of a several-hundred-megabyte download.
const LIMIT: u64 = 64 * 1024 * 1024;

pub(super) struct Cache {
    root: PathBuf,
    locks: MapMutex<HashMap<String, Arc<Mutex<()>>>>,
    fills: Semaphore,
    downloads: Semaphore,
}

struct Fill<'a> {
    cache: &'a Cache,
    name: &'a str,
    gate: Arc<Mutex<()>>,
}

impl Drop for Fill<'_> {
    fn drop(&mut self) {
        let mut locks = self.cache.locks.lock().unwrap();
        // The map and this handle are the only owners once the last waiter leaves.
        if Arc::strong_count(&self.gate) == 2 {
            locks.remove(self.name);
        }
    }
}

pub(super) enum FetchError {
    Missing,
    Other(anyhow::Error),
}

impl From<anyhow::Error> for FetchError {
    fn from(error: anyhow::Error) -> Self {
        Self::Other(error)
    }
}

impl Cache {
    pub(super) fn new(root: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&root)?;
        Ok(Self {
            root: std::fs::canonicalize(root)?,
            locks: MapMutex::default(),
            fills: Semaphore::new(64),
            downloads: Semaphore::new(4),
        })
    }

    async fn cached(&self, file: &Path, size: u64) -> Result<Option<PathBuf>> {
        match fs::canonicalize(file).await {
            Ok(path) => {
                ensure!(path.starts_with(&self.root), "cache file escaped its root");
                let info = fs::metadata(&path).await?;
                Ok((info.is_file() && info.len() == size).then_some(path))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) async fn get(
        &self,
        source: &Distribution,
        name: &str,
        object: &Object,
        head: bool,
    ) -> Result<Option<PathBuf>, FetchError> {
        let dest = self.root.join(name);
        let found = self.cached(&dest, object.bytes).await?;
        if found.is_some() || head || object.bytes > LIMIT {
            return Ok(found);
        }
        let _fill_limit = self.fills.acquire().await.context("cache disabled")?;
        let fill = Fill {
            cache: self,
            name,
            gate: Arc::clone(self.locks.lock().unwrap()
                .entry(name.to_owned()).or_default()),
        };
        let _name = fill.gate.lock().await;
        if let Some(found) = self.cached(&dest, object.bytes).await? {
            return Ok(Some(found));
        }
        let _budget = self.downloads.acquire().await.context("cache disabled")?;
        let url = index::asset_url(source.cdn, source.platform, &object.upstream, name);
        let response = source
            .client
            .get(url)
            .header(http::header::ACCEPT_ENCODING, "identity")
            .timeout(std::time::Duration::from_secs(90))
            .send()
            .await
            .context("fetch original CDN object")?;
        if matches!(
            response.status(),
            http::StatusCode::NOT_FOUND | http::StatusCode::GONE
        ) {
            return Err(FetchError::Missing);
        }
        save(response, &dest, object.bytes).await?;
        self.cached(&dest, object.bytes).await.map_err(Into::into)
    }
}

async fn save(mut response: reqwest::Response, dest: &Path, expected: u64) -> Result<()> {
    ensure!(
        response.status() == http::StatusCode::OK && response.content_length() == Some(expected),
        "CDN object status or length mismatch"
    );
    ensure!(
        response
            .headers()
            .get(http::header::CONTENT_ENCODING)
            .is_none_or(|value| value.as_bytes().eq_ignore_ascii_case(b"identity")),
        "unexpected CDN content encoding"
    );
    let (mut file, pending) = Pending::new(dest).await?;
    let mut remaining = expected;
    while let Some(chunk) = response.chunk().await? {
        remaining = remaining
            .checked_sub(chunk.len() as u64)
            .context("oversized CDN object")?;
        file.write_all(&chunk).await?;
    }
    ensure!(remaining == 0, "incomplete CDN object");
    file.sync_all().await?;
    drop(file);
    pending.publish(dest).await
}

pub(super) struct Pending(PathBuf);

impl Pending {
    pub(super) async fn new(dest: &Path) -> Result<(File, Self)> {
        let parent = dest.parent().context("cache destination has no parent")?;
        fs::create_dir_all(parent).await?;
        let path = parent.join(format!(
            ".fill-{}-{:016x}.part",
            std::process::id(),
            rand::random::<u64>()
        ));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .await?;
        Ok((file, Self(path)))
    }

    pub(super) async fn publish(self, dest: &Path) -> Result<()> {
        fs::rename(&self.0, dest).await?;
        Ok(())
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
