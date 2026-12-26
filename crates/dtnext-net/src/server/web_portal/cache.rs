use super::{Catalog, Fault};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::SystemTime,
};

struct Snapshot {
    stamp: (SystemTime, u64),
    catalog: Arc<Catalog>,
}

pub(super) struct CatalogCache {
    root: PathBuf,
    current: RwLock<Option<Snapshot>>,
    reload: tokio::sync::Mutex<()>,
}
impl CatalogCache {
    fn stamp(dir: &Path) -> anyhow::Result<(SystemTime, u64)> {
        let meta = std::fs::metadata(dir.join("manifest.json"))?;
        Ok((meta.modified()?, meta.len()))
    }
    pub(super) fn new(dir: &Path) -> Self {
        Self {
            root: dir.to_owned(),
            current: Default::default(),
            reload: Default::default(),
        }
    }
    fn snapshot(&self, stamp: Option<(SystemTime, u64)>) -> Option<Arc<Catalog>> {
        let guard = self.current.read().ok()?;
        let data = guard.as_ref()?;
        stamp
            .map_or(true, |s| s == data.stamp)
            .then(|| data.catalog.clone())
    }
    pub(super) async fn get(&self, refresh: bool) -> Result<Arc<Catalog>, Fault> {
        let unavailable = (503, "本地频道资源不可用，请重新导入");
        if !refresh {
            if let Some(data) = self.snapshot(None) {
                return Ok(data);
            }
        }
        let stamp = Self::stamp(&self.root).map_err(|_| unavailable)?;
        if let Some(cached) = self.snapshot(Some(stamp)) {
            return Ok(cached);
        }
        let _update = self.reload.lock().await;
        let stamp = Self::stamp(&self.root).map_err(|_| unavailable)?;
        if let Some(cached) = self.snapshot(Some(stamp)) {
            return Ok(cached);
        }
        let root = self.root.clone();
        let catalog = Arc::new(
            tokio::task::spawn_blocking(move || Catalog::load(&root))
                .await
                .map_err(|_| unavailable)?
                .map_err(|_| unavailable)?,
        );
        *self.current.write().map_err(|_| unavailable)? = Some(Snapshot {
            stamp,
            catalog: catalog.clone(),
        });
        Ok(catalog)
    }
}
