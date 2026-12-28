//! Explicit repository commands. Installing a blob never starts Lua or contacts the game.
mod plan;
mod store;

use super::{catalog::fetch_bytes, lua_package::Bundle};
use anyhow::{ensure, Context, Result};
use clap::{Args, Subcommand};
use dtnext_plugins::{catalog as sign, repository as repo};
use plan::Action;
use serde::Serialize;
use std::{
    io::Write,
    path::{Path, PathBuf},
};
use store::{create, installed, read, Installed, Transaction};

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

pub fn installed_bundle(store: &Path, id: &str) -> Result<Bundle> {
    Ok(installed(store, id)?.bundle)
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

fn install(args: Download, action: Action) -> Result<()> {
    ensure!(repo::local_id(&args.id), "invalid local plugin id");
    if let Some(v) = &args.version {
        ensure!(repo::version(v).is_some(), "invalid requested version");
    }
    let index = signed_index(&args.origin)?;
    let mut transaction = Transaction::open(&args.store, action == Action::Install)?;
    let plan = plan::install(
        &transaction.packages,
        &index,
        &args.id,
        args.version.as_deref(),
        action,
    )?;

    let mut changed = Vec::new();
    for replacement in plan.downloads {
        let release = replacement.release;
        let record = fetch_record(&args.origin, &index, release, replacement.explicit)
            .with_context(|| format!("download {} {}", release.id, release.version))?;
        let old = transaction.packages.insert(release.id.clone(), record);
        changed.push(serde_json::json!({
            "id": release.id,
            "version": release.version,
            "previousVersion": old.as_ref().map(|p| p.bundle.version()),
            "explicit": replacement.explicit,
        }));
    }
    let target = transaction
        .packages
        .get_mut(&args.id)
        .context("resolved package is missing")?;
    if plan.promoted {
        target.explicit = true;
    }
    let mut output = target.info()?;
    output["changed"] = changed.into();
    output["promoted"] = plan.promoted.into();
    output["removed"] = serde_json::to_value(&plan.removed)?;
    transaction.commit(&plan.removed)?;
    json_output(output)
}

fn uninstall(id: String, store: PathBuf, cascade: bool) -> Result<()> {
    ensure!(repo::local_id(&id), "invalid local plugin id");
    let transaction = Transaction::open(&store, false)?;
    let removed = plan::uninstall(&transaction.packages, &id, cascade)?;
    transaction.commit(&removed)?;
    json_output(serde_json::json!({
        "id": id,
        "uninstalled": true,
        "removed": removed,
        "runningInstanceUnchanged": true,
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
        Command::Install(args) => install(args, Action::Install),
        Command::Update(args) => install(args, Action::Update),
        Command::Uninstall { id, store, cascade } => uninstall(id, store, cascade),
        Command::Installed { id, store } => json_output(installed(&store, &id)?.info()?),
    }
}
