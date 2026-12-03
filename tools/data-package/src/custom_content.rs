mod assets;
mod native;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use clap::Subcommand;
use dtnext_data::{resources::sha256, Package, CUSTOM_CONTENT_MAX_BYTES};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const MANIFEST: &str = "custom-content.json";
const EXAMPLE_CONTENT: &str = include_str!("../../../config/custom-content.example.json");
const EXAMPLE_LEVEL: &[u8] =
    include_bytes!("../../battle-solver/examples/level_dtnext_lantern.json");
const EXAMPLE_STORY: &str = "[name=\"渡灯\"]灯还亮着。潮退之前，沿着浮标走。\n[name=\"渡灯\"]过了最后一个浮标，我在对岸等你。\n";
const UNITY_BUILDER: &[u8] = include_bytes!("../custom-content/DoctorateNextCustomBundles.cs");

#[derive(Debug, Subcommand)]
pub(super) enum Command {
    /// 将原创示例工程写入新目录，并绑定所选基础包。
    Init {
        #[arg(long)]
        package: PathBuf,
        #[arg(long)]
        project: PathBuf,
    },
    /// 显示指定容器的字段、嵌套类型及基础包哈希。
    Schema {
        #[arg(long)]
        package: PathBuf,
        #[arg(long)]
        table: String,
        #[arg(long)]
        container: String,
    },
    /// 离线校验工程中的新增记录和配套文件。
    Check {
        #[arg(long)]
        package: PathBuf,
        #[arg(long)]
        project: PathBuf,
    },
    /// 校验后导出服务端清单和客户端素材到新目录。
    Build {
        #[arg(long)]
        package: PathBuf,
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
}

#[derive(Deserialize)]
struct Manifest {
    records: Vec<Entry>,
}

#[derive(Deserialize)]
pub(super) struct Entry {
    pub(super) table: String,
    pub(super) container: String,
    pub(super) id: String,
    pub(super) fields: Value,
}

struct Project {
    base_content_hash: String,
    custom_content_sha256: String,
    manifest_bytes: Vec<u8>,
    records: Vec<Entry>,
    assets: Vec<assets::Asset>,
}

impl Project {
    fn open(package: &Path, project: &Path) -> Result<Self> {
        let root = fs::canonicalize(project)
            .with_context(|| format!("打开自定义内容工程 {}", project.display()))?;
        let path =
            fs::canonicalize(root.join(MANIFEST)).with_context(|| format!("读取 {MANIFEST}"))?;
        ensure!(
            path.starts_with(&root) && path.is_file(),
            "{MANIFEST} 必须是工程内文件"
        );
        let mut manifest_bytes = Vec::new();
        File::open(&path)?
            .take((CUSTOM_CONTENT_MAX_BYTES + 1) as u64)
            .read_to_end(&mut manifest_bytes)?;
        let package = open_package(package)?
            .with_custom_content_bytes(&manifest_bytes)
            .with_context(|| format!("校验 {}", path.display()))?;
        let json = manifest_bytes
            .strip_prefix(&[0xef, 0xbb, 0xbf])
            .unwrap_or(&manifest_bytes);
        let manifest: Manifest = serde_json::from_slice(json)?;
        let content_hash = package
            .custom_content_summary()
            .map(|(hash, _)| hash.to_owned())
            .context("自定义清单未加载")?;
        let records = manifest.records;
        let assets = assets::collect(&root, &records)?;
        Ok(Self {
            base_content_hash: package.content_hash,
            custom_content_sha256: content_hash,
            manifest_bytes,
            records,
            assets,
        })
    }

    fn report(&self) -> Value {
        let mut assets_by_kind = BTreeMap::new();
        for asset in &self.assets {
            *assets_by_kind.entry(asset.kind).or_insert(0) += 1;
        }
        json!({
            "base_content_hash": self.base_content_hash,
            "custom_content_sha256": self.custom_content_sha256,
            "records": self.records.len(),
            "assets": assets_by_kind,
        })
    }

    fn export(&self, output: &Path) -> Result<()> {
        create_output(output)?;
        write_file(output, "server/custom-content.json", &self.manifest_bytes)?;

        type Rows<'a> = BTreeMap<&'a str, &'a Value>;
        let mut tables: BTreeMap<&str, BTreeMap<&str, Rows<'_>>> = BTreeMap::new();
        for entry in &self.records {
            tables
                .entry(&entry.table)
                .or_default()
                .entry(&entry.container)
                .or_default()
                .insert(&entry.id, &entry.fields);
        }
        for (table, containers) in tables {
            write_json(output, &format!("client/tables/{table}.json"), &containers)?;
        }

        let mut catalog = Vec::new();
        for asset in &self.assets {
            write_file(
                output,
                &format!("client/{}", asset.relative_path),
                &asset.bytes,
            )?;
            catalog.push(json!({
                "address": asset.address,
                "path": asset.relative_path,
                "kind": asset.kind,
                "bytes": asset.bytes.len(),
                "sha256": sha256(&asset.bytes),
            }));
        }
        for (index, records) in self.records.chunks(native::PAGE_SIZE).enumerate() {
            let path = if index == 0 {
                "client/check-native.lua".to_owned()
            } else {
                format!("client/check-native-{:03}.lua", index + 1)
            };
            write_file(output, &path, native::probe(records).as_bytes())?;
        }
        write_file(
            output,
            "client/unity/DoctorateNextCustomBundles.cs",
            UNITY_BUILDER,
        )?;
        write_json(
            output,
            "client/asset-catalog.json",
            &json!({
                "version": 1,
                "base_content_hash": self.base_content_hash,
                "custom_content_sha256": self.custom_content_sha256,
                "assets": catalog,
            }),
        )
    }
}

pub(super) fn run(command: Command) -> Result<()> {
    match command {
        Command::Init { package, project } => init(&package, &project),
        Command::Schema {
            package,
            table,
            container,
        } => schema(&package, &table, &container),
        Command::Check { package, project } => {
            let project = Project::open(&package, &project)?;
            println!("{}", project.report());
            Ok(())
        }
        Command::Build {
            package,
            project,
            output,
        } => {
            let project = Project::open(&package, &project)?;
            project
                .export(&output)
                .with_context(|| format!("导出至 {}", output.display()))?;
            println!("{}", project.report());
            Ok(())
        }
    }
}

fn init(package_path: &Path, project: &Path) -> Result<()> {
    let package = open_package(package_path)?;
    let mut content: Value = serde_json::from_str(EXAMPLE_CONTENT)?;
    content["base_content_hash"] = json!(&package.content_hash);
    let manifest = json_bytes(&content)?;
    package
        .with_custom_content_bytes(&manifest)
        .context("所选基础包不兼容示例工程")?;

    create_output(project)?;
    write_file(project, MANIFEST, &manifest)?;
    write_file(
        project,
        "levels/custom/level_dtnext_lantern.json",
        EXAMPLE_LEVEL,
    )?;
    write_file(
        project,
        "stories/custom/lantern_prologue.txt",
        EXAMPLE_STORY.as_bytes(),
    )?;
    write_json(
        project,
        "roster.json",
        &json!([{"charId":"char_9901_lantern","phase":0,"level":1}]),
    )?;
    println!("{}", json!({ "project": project }));
    Ok(())
}

fn schema(package: &Path, table: &str, container: &str) -> Result<()> {
    let package = Package::open_tables(package, &[table]).context("打开基础包")?;
    let content = package
        .table(table)
        .with_context(|| format!("基础包缺表 {table}"))?;
    let info = content
        .containers
        .get(container)
        .with_context(|| format!("基础包缺容器 {table}.{container}"))?;
    let class_name = info.class.as_deref().context("容器没有记录类型")?;
    let mut pending = vec![class_name];
    let mut visited = BTreeSet::new();
    let mut classes = BTreeMap::new();
    while let Some(name) = pending.pop() {
        if !visited.insert(name) {
            continue;
        }
        let class = package
            .class(name)
            .with_context(|| format!("基础包缺类型 {name}"))?;
        let mut fields = BTreeMap::new();
        for field in &class.fields {
            fields.insert(field.name.as_str(), field.ty.as_str());
            if let Some(nested) = field
                .class
                .as_deref()
                .filter(|nested| package.class(nested).is_some())
            {
                pending.push(nested);
            }
        }
        classes.insert(name, fields);
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "base_content_hash": package.content_hash,
            "table": table,
            "container": container,
            "record_type": class_name,
            "classes": classes,
        }))?
    );
    Ok(())
}

fn open_package(path: &Path) -> Result<Package> {
    Package::open(path).with_context(|| format!("打开基础包 {}", path.display()))
}

fn create_output(path: &Path) -> Result<()> {
    fs::create_dir(path).with_context(|| format!("创建新目录 {}（父目录须存在）", path.display()))
}

fn json_bytes(value: &impl Serialize) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn write_json(root: &Path, path: &str, value: &impl Serialize) -> Result<()> {
    write_file(root, path, &json_bytes(value)?)
}

fn write_file(root: &Path, relative: &str, bytes: &[u8]) -> Result<()> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    File::create_new(&path)
        .with_context(|| format!("创建 {}", path.display()))?
        .write_all(bytes)
        .with_context(|| format!("写入 {}", path.display()))
}
