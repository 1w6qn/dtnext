//! Explicit repository commands. Installing a blob never starts Lua or contacts the game.
use super::{
    catalog::fetch_bytes,
    lua_package::{metadata, Bundle},
};
use anyhow::{ensure, Context, Result};
use clap::{Args, Subcommand};
use dtnext_core::{plugin_catalog as sign, plugin_repository as repo};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

const RECORD_LIMIT: usize = repo::OBJECT_LIMIT + 4096;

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
    /// 校验并安装到指定本地仓库；不执行。
    Install(Download),
    /// 以同一签名发布者的新版本更新本地仓库；不执行。
    Update(Download),
    /// 移除本地已安装文件；不卸载正在游戏中运行的实例。
    Uninstall {
        id: String,
        #[arg(long)]
        store: PathBuf,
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

fn record_path(store: &Path, id: &str) -> Result<PathBuf> {
    ensure!(repo::local_id(id), "invalid local plugin id");
    metadata(store, true)?;
    Ok(store.join(format!("{id}.json")))
}

fn installed(store: &Path, id: &str) -> Result<Installed> {
    let path = record_path(store, id)?;
    metadata(&path, false)?;
    let state: Installed = serde_json::from_slice(&read(&path, RECORD_LIMIT)?)?;
    state.bundle.validate()?;
    state.bundle.check_id(id)?;
    ensure!(
        repo::valid_hash(&state.publisher)
            && repo::valid_hash(&state.index_sha256)
            && state.generation > 0
            && state.bundle.digest()? == state.artifact_sha256,
        "corrupt installed plugin record"
    );
    Ok(state)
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
    let path = store.join(".dtnext-plugin.lock");
    create(&path).context("plugin store is busy or has a stale lock")?;
    Ok(RemoveOnDrop(path))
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

fn store_graph(store: &Path) -> Result<BTreeMap<String, DependencyNode>> {
    let mut graph = BTreeMap::new();
    for entry in fs::read_dir(store)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".json"))
            .filter(|id| repo::local_id(id))
        else {
            continue;
        };
        ensure!(
            graph.len() < 128,
            "plugin store exceeds 128 installed packages"
        );
        let state = installed(store, id)
            .with_context(|| format!("check installed dependencies for {id}"))?;
        graph.insert(id.into(), DependencyNode::from(&state.bundle));
    }
    Ok(graph)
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
        graph.len() <= 128,
        "plugin store exceeds 128 installed packages"
    );
    let (mut visiting, mut complete) = (BTreeSet::new(), BTreeSet::new());
    for id in graph.keys() {
        visit(id, graph, &mut visiting, &mut complete)?;
    }
    Ok(())
}

fn save(args: Download, update: bool) -> Result<()> {
    ensure!(repo::local_id(&args.id), "invalid local plugin id");
    if let Some(v) = &args.version {
        ensure!(repo::version(v).is_some(), "invalid requested version");
    }
    let index = signed_index(&args.origin)?;
    let r = index
        .index
        .releases
        .iter()
        .filter(|r| r.id == args.id && args.version.as_ref().is_none_or(|v| r.version == *v))
        .max_by_key(|r| repo::version(&r.version))
        .context("plugin or version is not in the signed index")?;
    let artifact = fetch_bytes(
        &args.origin.server,
        &format!("{}{}", repo::OBJECTS, r.sha256),
        r.bytes,
    )?;
    r.verify_bytes(&artifact).map_err(anyhow::Error::msg)?;
    let bundle: Bundle = serde_json::from_slice(&artifact).context("invalid Lua bundle")?;
    bundle.validate()?;
    bundle.check_id(&r.id)?;
    ensure!(
        bundle.version() == r.version
            && bundle.dependencies() == &r.dependencies
            && bundle.digest()? == r.sha256,
        "artifact is not the declared canonical bundle"
    );
    if !update {
        match fs::create_dir(&args.store) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    let path = record_path(&args.store, &args.id)?;
    let _lock = lock(&args.store)?;
    if update {
        let previous = installed(&args.store, &args.id)?;
        ensure!(
            previous.publisher == index.publisher,
            "plugin publisher does not match installed publisher"
        );
        ensure!(
            index.index.generation > previous.generation
                || (index.index.generation == previous.generation
                    && index.digest == previous.index_sha256),
            "repository index replay or generation conflict"
        );
        ensure!(
            repo::version(&r.version) > repo::version(previous.bundle.version()),
            "installed version is already as new or newer"
        );
    } else {
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => anyhow::bail!("plugin already installed; use update"),
            Err(e) => return Err(e.into()),
        }
    }
    let mut graph = store_graph(&args.store)?;
    graph.insert(args.id.clone(), DependencyNode::from(&bundle));
    validate_graph(&graph)?;
    let state = Installed {
        publisher: index.publisher,
        generation: index.index.generation,
        index_sha256: index.digest,
        artifact_sha256: r.sha256.clone(),
        bundle,
    };
    let data = serde_json::to_vec(&state)?;
    ensure!(data.len() <= RECORD_LIMIT, "oversized installed record");
    let pending = args.store.join(format!(".{}.pending", args.id));
    let mut file = create(&pending)?;
    let _cleanup = RemoveOnDrop(pending.clone());
    let written = file.write_all(&data).and_then(|_| file.sync_all());
    drop(file);
    written?;
    fs::rename(&pending, &path).context("commit installed plugin record")?;
    json_output(state.bundle.info()?)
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
        Command::Uninstall { id, store } => {
            let path = record_path(&store, &id)?;
            let _lock = lock(&store)?;
            let graph = store_graph(&store)?;
            ensure!(graph.contains_key(&id), "plugin is not installed: {id}");
            if let Some((dependant, _)) = graph.iter().find(|(_, n)| n.requires.contains_key(&id)) {
                anyhow::bail!("cannot uninstall {id}: required by {dependant}");
            }
            fs::remove_file(path)?;
            json_output(
                serde_json::json!({"id":id,"uninstalled":true,"runningInstanceUnchanged":true}),
            )
        }
        Command::Installed { id, store } => json_output(installed(&store, &id)?.bundle.info()?),
    }
}
