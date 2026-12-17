//! Explicit repository commands. Installing a blob never starts Lua or contacts the game.
use super::{
    catalog::fetch_bytes,
    lua_package::{metadata, Bundle},
};
use anyhow::{ensure, Context, Result};
use clap::{Args, Subcommand};
use dtnext_plugins::{catalog as sign, repository as repo};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

const RECORD_LIMIT: usize = repo::OBJECT_LIMIT + 4096;
const MAX_PACKAGES: usize = 128;
const STORE_LIMIT: usize = MAX_PACKAGES * (RECORD_LIMIT + 128) + 1024;
const STORE_FILE: &str = ".dtnext-plugin-state.json";

#[derive(Args)]
pub struct Origin {
    #[arg(long)]
    server: String,
    #[arg(long)]
    public_key: PathBuf,
}

#[derive(Args)]
pub struct Download {
    #[command(flatten)]
    origin: Origin,
    id: String,
    #[arg(long)]
    version: Option<String>,
    #[arg(long)]
    store: PathBuf,
}

#[derive(Subcommand)]
pub enum Command {
    /// 校验并打包目录；打印可写入索引的版本记录。
    Pack {
        package: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// 对仓库索引离线签名；不会上传或部署。
    Sign {
        index: PathBuf,
        #[arg(long)]
        private_key: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// 查询并验证已签名索引。
    List(Origin),
    /// 校验并安装插件和依赖到本地仓库；不执行。
    Install(Download),
    /// 以同一签名发布者的新版本更新插件和所需依赖；不执行。
    Update(Download),
    /// 移除插件和不再使用的自动依赖；不卸载运行中的实例。
    Uninstall {
        id: String,
        #[arg(long)]
        store: PathBuf,
        /// 允许同时移除依赖此插件的其他插件。
        #[arg(long)]
        cascade: bool,
    },
    /// 查看已安装包的元数据。
    Installed {
        id: String,
        #[arg(long)]
        store: PathBuf,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Installed {
    publisher: String,
    generation: u64,
    index_sha256: String,
    artifact_sha256: String,
    bundle: Bundle,
    #[serde(default = "explicit_install")]
    explicit: bool,
}

fn explicit_install() -> bool {
    true
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Store {
    format: u32,
    packages: BTreeMap<String, Installed>,
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    sign::read_limited(File::open(path)?, limit).map_err(anyhow::Error::msg)
}

fn create(path: &Path) -> Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("cannot create {}", path.display()))
}

fn json_output<T: Serialize>(value: T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}

fn signed_index(origin: &Origin) -> Result<repo::Verified> {
    let pin = sign::raw_public_key(&origin.public_key).map_err(anyhow::Error::msg)?;
    let bytes = fetch_bytes(&origin.server, repo::INDEX, sign::ENVELOPE_LIMIT)?;
    repo::verify(&bytes, &pin, sign::now().map_err(anyhow::Error::msg)?).map_err(anyhow::Error::msg)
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

    fn info(&self) -> Result<serde_json::Value> {
        let mut info = self.bundle.info()?;
        info["explicit"] = self.explicit.into();
        Ok(info)
    }
}

fn read_snapshot(store: &Path) -> Result<Option<Store>> {
    metadata(store, true)?;
    let path = store.join(STORE_FILE);
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    metadata(&path, false)?;
    let state: Store = dtnext_json::from_slice(&read(&path, STORE_LIMIT)?)?;
    ensure!(state.format == 1, "unknown plugin store format");
    ensure!(
        state.packages.len() <= MAX_PACKAGES,
        "plugin store exceeds 128 installed packages"
    );
    Ok(Some(state))
}

fn installed(store: &Path, id: &str) -> Result<Installed> {
    ensure!(repo::local_id(id), "invalid local plugin id");
    if let Some(mut state) = read_snapshot(store)? {
        let entry = state
            .packages
            .remove(id)
            .with_context(|| format!("plugin is not installed: {id}"))?;
        entry.validate(id)?;
        return Ok(entry);
    }
    read_record(&store.join(format!("{id}.json")), id)
}

pub fn installed_bundle(store: &Path, id: &str) -> Result<Bundle> {
    Ok(installed(store, id)?.bundle)
}

struct RemoveOnDrop(PathBuf);
impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn lock(store: &Path) -> Result<RemoveOnDrop> {
    metadata(store, true)?;
    let path = store.join(".dtnext-plugin.lock");
    create(&path).context("plugin store is busy or has a stale lock")?;
    Ok(RemoveOnDrop(path))
}

impl Store {
    fn load(store: &Path) -> Result<Self> {
        if let Some(state) = read_snapshot(store)? {
            for (id, package) in &state.packages {
                ensure!(repo::local_id(id), "invalid plugin id in store");
                package
                    .validate(id)
                    .with_context(|| format!("check installed {id}"))?;
            }
            return Ok(state);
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
            ensure!(
                packages.len() < MAX_PACKAGES,
                "plugin store exceeds 128 installed packages"
            );
            let mut entry = read_record(&store.join(name.as_os_str()), id)
                .with_context(|| format!("check installed {id}"))?;
            entry.explicit = true;
            packages.insert(id.into(), entry);
        }
        Ok(Self {
            format: 1,
            packages,
        })
    }

    fn save(&self, store: &Path) -> Result<()> {
        let data = serde_json::to_vec(self)?;
        ensure!(data.len() <= STORE_LIMIT, "oversized plugin store");
        let pending = store.join(".dtnext-plugin-state.pending");
        let mut file = create(&pending)?;
        let _cleanup = RemoveOnDrop(pending.clone());
        let written = file.write_all(&data).and_then(|_| file.sync_all());
        drop(file);
        written?;
        fs::rename(&pending, store.join(STORE_FILE)).context("commit plugin store transaction")
    }
}

struct DependencyNode {
    version: String,
    requires: repo::Dependencies,
}

impl From<&Bundle> for DependencyNode {
    fn from(bundle: &Bundle) -> Self {
        Self {
            version: bundle.version().into(),
            requires: bundle.dependencies().clone(),
        }
    }
}

fn validate_graph(graph: &BTreeMap<String, DependencyNode>) -> Result<()> {
    fn visit<'a>(
        id: &'a str,
        graph: &'a BTreeMap<String, DependencyNode>,
        visiting: &mut BTreeSet<&'a str>,
        complete: &mut BTreeSet<&'a str>,
    ) -> Result<()> {
        if complete.contains(id) {
            return Ok(());
        }
        ensure!(
            visiting.insert(id),
            "cyclic installed plugin dependency at {id}"
        );
        for (name, version) in &graph[id].requires {
            let node = graph
                .get(name)
                .with_context(|| format!("{id} requires installed {name} {version}"))?;
            ensure!(
                node.version == *version,
                "{id} requires {name} {version}, found {}",
                node.version
            );
            visit(name, graph, visiting, complete)?;
        }
        visiting.remove(id);
        complete.insert(id);
        Ok(())
    }
    ensure!(
        graph.len() <= MAX_PACKAGES,
        "plugin store exceeds 128 installed packages"
    );
    let (mut visiting, mut complete) = (BTreeSet::new(), BTreeSet::new());
    for id in graph.keys() {
        visit(id, graph, &mut visiting, &mut complete)?;
    }
    Ok(())
}

fn live_packages(
    graph: &BTreeMap<String, DependencyNode>,
    roots: impl IntoIterator<Item = String>,
) -> BTreeSet<String> {
    let mut pending: Vec<_> = roots.into_iter().collect();
    let mut live = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if live.insert(id.clone()) {
            if let Some(node) = graph.get(&id) {
                pending.extend(node.requires.keys().cloned());
            }
        }
    }
    live
}

fn graph(store: &Store) -> BTreeMap<String, DependencyNode> {
    store
        .packages
        .iter()
        .map(|(id, p)| (id.clone(), DependencyNode::from(&p.bundle)))
        .collect()
}

struct Plan<'a> {
    store: &'a Store,
    index: &'a repo::Verified,
    selected: BTreeMap<String, String>,
    downloads: BTreeMap<String, &'a repo::Release>,
}

impl<'a> Plan<'a> {
    fn resolve(&mut self, id: &str, version: &str) -> Result<()> {
        if let Some(other) = self.selected.get(id) {
            ensure!(
                other == version,
                "conflicting exact versions for {id}: {other} and {version}"
            );
            return Ok(());
        }
        ensure!(
            self.selected.len() < MAX_PACKAGES,
            "too many plugin dependencies"
        );
        self.selected.insert(id.into(), version.into());

        let release = self
            .index
            .index
            .releases
            .iter()
            .find(|r| r.id == id && r.version == version);
        let requires = if let Some(old) = self.store.packages.get(id) {
            ensure!(
                old.publisher == self.index.publisher,
                "plugin publisher does not match installed publisher: {id}"
            );
            let current = old.bundle.version();
            if current == version {
                ensure!(
                    release.is_none_or(|r| r.sha256 == old.artifact_sha256),
                    "signed index changes the artifact for installed {id} {version}"
                );
                old.bundle.dependencies()
            } else {
                ensure!(
                    repo::version(version) > repo::version(current),
                    "{id} requires {version}, but {current} is installed; automatic downgrade is not allowed"
                );
                let r = release.with_context(|| {
                    format!("required {id} {version} is not in the signed index")
                })?;
                self.downloads.insert(id.into(), r);
                &r.dependencies
            }
        } else {
            let r = release
                .with_context(|| format!("required {id} {version} is not in the signed index"))?;
            self.downloads.insert(id.into(), r);
            &r.dependencies
        };
        for (dep, required) in requires {
            self.resolve(dep, required)
                .with_context(|| format!("{id} {version} requires {dep} {required}"))?;
        }
        Ok(())
    }
}

fn fetch_record(
    origin: &Origin,
    index: &repo::Verified,
    r: &repo::Release,
    explicit: bool,
) -> Result<Installed> {
    let artifact = fetch_bytes(
        &origin.server,
        &format!("{}{}", repo::OBJECTS, r.sha256),
        r.bytes,
    )?;
    r.verify_bytes(&artifact).map_err(anyhow::Error::msg)?;
    let bundle: Bundle = dtnext_json::from_slice(&artifact).context("invalid Lua bundle")?;
    bundle.validate()?;
    bundle.check_id(&r.id)?;
    ensure!(
        bundle.version() == r.version
            && bundle.dependencies() == &r.dependencies
            && serde_json::to_vec(&bundle)? == artifact,
        "artifact is not the declared canonical bundle"
    );
    Ok(Installed {
        publisher: index.publisher.clone(),
        generation: index.index.generation,
        index_sha256: index.digest.clone(),
        artifact_sha256: r.sha256.clone(),
        bundle,
        explicit,
    })
}

fn remove_orphans(state: &mut Store, live: &BTreeSet<String>) -> Vec<String> {
    let mut removed = Vec::new();
    state.packages.retain(|id, _| {
        if live.contains(id) {
            true
        } else {
            removed.push(id.clone());
            false
        }
    });
    removed
}

fn save(args: Download, update: bool) -> Result<()> {
    ensure!(repo::local_id(&args.id), "invalid local plugin id");
    if let Some(v) = &args.version {
        ensure!(repo::version(v).is_some(), "invalid requested version");
    }
    let index = signed_index(&args.origin)?;
    if !update {
        match fs::create_dir(&args.store) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    let _lock = lock(&args.store)?;
    let mut state = Store::load(&args.store)?;
    for (id, old) in &state.packages {
        if old.publisher == index.publisher {
            ensure!(
                index.index.generation > old.generation
                    || (index.index.generation == old.generation
                        && index.digest == old.index_sha256),
                "repository index replay or generation conflict with installed {id}"
            );
        }
    }

    let previous = state.packages.get(&args.id);
    let version = match (update, previous) {
        (true, None) => anyhow::bail!("plugin is not installed: {}", args.id),
        (false, Some(old)) => {
            ensure!(!old.explicit, "plugin already installed; use update");
            ensure!(
                args.version.as_ref().is_none_or(|v| v == old.bundle.version()),
                "dependency is installed at {}; install without --version to keep it, or use update",
                old.bundle.version()
            );
            old.bundle.version().to_owned()
        }
        _ => {
            let r = index
                .index
                .releases
                .iter()
                .filter(|r| {
                    r.id == args.id && args.version.as_ref().is_none_or(|v| r.version == *v)
                })
                .max_by_key(|r| repo::version(&r.version))
                .context("plugin or version is not in the signed index")?;
            if let Some(old) = previous {
                ensure!(
                    repo::version(&r.version) > repo::version(old.bundle.version()),
                    "installed version is already as new or newer"
                );
            }
            r.version.clone()
        }
    };
    let explicit = !update || previous.is_some_and(|p| p.explicit);
    let mut plan = Plan {
        store: &state,
        index: &index,
        selected: BTreeMap::new(),
        downloads: BTreeMap::new(),
    };
    plan.resolve(&args.id, &version)?;

    let mut prospective = graph(&state);
    for (id, r) in &plan.downloads {
        prospective.insert(
            id.clone(),
            DependencyNode {
                version: r.version.clone(),
                requires: r.dependencies.clone(),
            },
        );
    }
    let roots = state
        .packages
        .iter()
        .filter(|(_, p)| p.explicit)
        .map(|(id, _)| id.clone())
        .chain(explicit.then(|| args.id.clone()));
    let live = live_packages(&prospective, roots);
    ensure!(
        live.contains(&args.id),
        "automatic plugin no longer has an installed dependant"
    );
    prospective.retain(|id, _| live.contains(id));
    validate_graph(&prospective)?;

    let mut records = BTreeMap::new();
    let mut changed = Vec::new();
    for (id, r) in plan.downloads {
        let old = state.packages.get(&id);
        let keep = old.is_some_and(|p| p.explicit) || (id == args.id && explicit);
        let record = fetch_record(&args.origin, &index, r, keep)
            .with_context(|| format!("download {id} {}", r.version))?;
        changed.push(serde_json::json!({
            "id": id, "version": r.version, "previousVersion": old.map(|p| p.bundle.version()), "explicit": keep
        }));
        records.insert(id, record);
    }
    state.packages.extend(records);
    let target = state
        .packages
        .get_mut(&args.id)
        .context("resolved package is missing")?;
    let promoted = explicit && !update && target.explicit != explicit;
    target.explicit = explicit;
    let mut output = target.info()?;
    output["changed"] = serde_json::to_value(changed)?;
    output["promoted"] = promoted.into();
    output["removed"] = serde_json::to_value(remove_orphans(&mut state, &live))?;
    state.save(&args.store)?;
    json_output(output)
}

fn uninstall(id: String, store: PathBuf, cascade: bool) -> Result<()> {
    ensure!(repo::local_id(&id), "invalid local plugin id");
    let _lock = lock(&store)?;
    let mut state = Store::load(&store)?;
    let mut remaining = graph(&state);
    ensure!(remaining.contains_key(&id), "plugin is not installed: {id}");
    let mut remove = BTreeSet::from([id.clone()]);
    loop {
        let mut added = false;
        for (other, node) in &remaining {
            if !remove.contains(other) && node.requires.keys().any(|dep| remove.contains(dep)) {
                ensure!(cascade, "cannot uninstall {id}: required by {other}; use --cascade to remove dependants too");
                remove.insert(other.clone());
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    remaining.retain(|name, _| !remove.contains(name));
    let roots = state
        .packages
        .iter()
        .filter(|(name, p)| p.explicit && remaining.contains_key(*name))
        .map(|(name, _)| name.clone());
    let live = live_packages(&remaining, roots);
    remaining.retain(|name, _| live.contains(name));
    validate_graph(&remaining)?;
    let removed = remove_orphans(&mut state, &live);
    state.save(&store)?;
    json_output(serde_json::json!({
        "id":id,"uninstalled":true,"removed":removed,"runningInstanceUnchanged":true
    }))
}

pub fn run(command: Command) -> Result<()> {
    match command {
        Command::Pack { package, output } => {
            let bundle = Bundle::load(&package)?;
            let data = serde_json::to_vec(&bundle)?;
            create(&output)?.write_all(&data)?;
            json_output(repo::Release {
                id: bundle.id().into(),
                version: bundle.version().into(),
                sha256: sign::sha256(&data),
                bytes: data.len(),
                dependencies: bundle.dependencies().clone(),
            })
        }
        Command::Sign {
            index,
            private_key,
            output,
        } => {
            let bytes = repo::sign(
                &read(&index, 32 * 1024)?,
                &read(&private_key, 256)?,
                sign::now().map_err(anyhow::Error::msg)?,
            )
            .map_err(anyhow::Error::msg)?;
            create(&output)?.write_all(&bytes)?;
            Ok(())
        }
        Command::List(origin) => json_output(signed_index(&origin)?.index),
        Command::Install(args) => save(args, false),
        Command::Update(args) => save(args, true),
        Command::Uninstall { id, store, cascade } => uninstall(id, store, cascade),
        Command::Installed { id, store } => json_output(installed(&store, &id)?.info()?),
    }
}
