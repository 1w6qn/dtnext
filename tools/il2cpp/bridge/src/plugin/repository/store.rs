use super::super::lua_package::{metadata, Bundle};
use anyhow::{ensure, Context, Result};
use dtnext_plugins::{catalog as sign, repository as repo};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

const RECORD_LIMIT: usize = repo::OBJECT_LIMIT + 4096;
pub(super) const MAX_PACKAGES: usize = 128;
const STORE_LIMIT: usize = MAX_PACKAGES * (RECORD_LIMIT + 128) + 1024;
const STORE_FILE: &str = ".dtnext-plugin-state.json";

pub(super) type Packages = BTreeMap<String, Installed>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Installed {
    pub(super) publisher: String,
    pub(super) generation: u64,
    pub(super) index_sha256: String,
    pub(super) artifact_sha256: String,
    pub(super) bundle: Bundle,
    #[serde(default = "explicit_install")]
    pub(super) explicit: bool,
}

fn explicit_install() -> bool {
    true
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    format: u32,
    packages: Packages,
}

pub(super) fn check_capacity(count: usize) -> Result<()> {
    ensure!(
        count <= MAX_PACKAGES,
        "plugin store exceeds {MAX_PACKAGES} installed packages"
    );
    Ok(())
}

pub(super) fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    sign::read_limited(File::open(path)?, limit).map_err(anyhow::Error::msg)
}

pub(super) fn create(path: &Path) -> Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("cannot create {}", path.display()))
}

fn read_record(path: &Path, id: &str) -> Result<Installed> {
    metadata(path, false)?;
    let state: Installed = dtnext_json::from_slice(&read(path, RECORD_LIMIT)?)?;
    state.validate(id)?;
    Ok(state)
}

impl Installed {
    fn validate(&self, id: &str) -> Result<()> {
        self.bundle.validate()?;
        self.bundle.check_id(id)?;
        ensure!(
            repo::valid_hash(&self.publisher)
                && repo::valid_hash(&self.index_sha256)
                && self.generation > 0
                && self.bundle.digest()? == self.artifact_sha256,
            "corrupt installed plugin record"
        );
        Ok(())
    }

    pub(super) fn info(&self) -> Result<serde_json::Value> {
        let mut info = self.bundle.info()?;
        info["explicit"] = self.explicit.into();
        Ok(info)
    }
}

fn read_snapshot(store: &Path) -> Result<Option<Packages>> {
    metadata(store, true)?;
    let path = store.join(STORE_FILE);
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    metadata(&path, false)?;
    let state: Snapshot = dtnext_json::from_slice(&read(&path, STORE_LIMIT)?)?;
    ensure!(state.format == 1, "unknown plugin store format");
    check_capacity(state.packages.len())?;
    Ok(Some(state.packages))
}

pub(super) fn installed(store: &Path, id: &str) -> Result<Installed> {
    ensure!(repo::local_id(id), "invalid local plugin id");
    if let Some(mut packages) = read_snapshot(store)? {
        let entry = packages
            .remove(id)
            .with_context(|| format!("plugin is not installed: {id}"))?;
        entry.validate(id)?;
        return Ok(entry);
    }
    read_record(&store.join(format!("{id}.json")), id)
}

fn load(store: &Path) -> Result<Packages> {
    if let Some(packages) = read_snapshot(store)? {
        for (id, package) in &packages {
            ensure!(repo::local_id(id), "invalid plugin id in store");
            package
                .validate(id)
                .with_context(|| format!("check installed {id}"))?;
        }
        return Ok(packages);
    }
    let mut packages = BTreeMap::new();
    for entry in fs::read_dir(store)? {
        let name = entry?.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|n| n.strip_suffix(".json"))
            .filter(|id| repo::local_id(id))
        else {
            continue;
        };
        check_capacity(packages.len() + 1)?;
        let mut entry = read_record(&store.join(name.as_os_str()), id)
            .with_context(|| format!("check installed {id}"))?;
        entry.explicit = true;
        packages.insert(id.into(), entry);
    }
    Ok(packages)
}

struct RemoveOnDrop(PathBuf);
impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) struct Transaction<'a> {
    store: &'a Path,
    pub(super) packages: Packages,
    _lock: RemoveOnDrop,
}

impl<'a> Transaction<'a> {
    pub(super) fn open(store: &'a Path, create_if_missing: bool) -> Result<Self> {
        if create_if_missing {
            match fs::create_dir(store) {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
        metadata(store, true)?;
        let path = store.join(".dtnext-plugin.lock");
        create(&path).context("plugin store is busy or has a stale lock")?;
        let lock = RemoveOnDrop(path);
        Ok(Self {
            store,
            packages: load(store)?,
            _lock: lock,
        })
    }

    pub(super) fn commit(mut self, removed: &[String]) -> Result<()> {
        for id in removed {
            self.packages.remove(id);
        }
        let data = serde_json::to_vec(&Snapshot {
            format: 1,
            packages: self.packages,
        })?;
        ensure!(data.len() <= STORE_LIMIT, "oversized plugin store");
        let pending = self.store.join(".dtnext-plugin-state.pending");
        let mut file = create(&pending)?;
        let _cleanup = RemoveOnDrop(pending.clone());
        let written = file.write_all(&data).and_then(|_| file.sync_all());
        drop(file);
        written?;
        fs::rename(&pending, self.store.join(STORE_FILE)).context("commit plugin store transaction")
    }
}
