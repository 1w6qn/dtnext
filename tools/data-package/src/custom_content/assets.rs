use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::Value;

use dtnext_data::CustomContentEntry;

const MAX_LEVEL_BYTES: u64 = 16 * 1024 * 1024;
const MAX_STORY_BYTES: u64 = 2 * 1024 * 1024;
const MAX_SUPPLIED_BYTES: u64 = 128 * 1024 * 1024;
const MAX_ASSET_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_TOTAL_ASSET_BYTES: u64 = 512 * 1024 * 1024;
const SUPPLIED_EXTENSIONS: &[&str] = &[
    "ab",
    "bundle",
    "unity3d",
    "dat",
    "png",
    "jpg",
    "jpeg",
    "webp",
    "tga",
    "dds",
    "ktx2",
    "psd",
    "atlas",
    "skel",
    "anim",
    "controller",
    "fbx",
    "obj",
    "glb",
    "gltf",
    "prefab",
    "unity",
    "mat",
    "wav",
    "ogg",
    "mp3",
];

pub(super) struct Asset {
    pub(super) address: String,
    pub(super) kind: &'static str,
    pub(super) relative_path: String,
    pub(super) bytes: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SuppliedAsset {
    address: String,
    file: String,
}

#[derive(Clone, Copy)]
enum GameAsset {
    Level,
    Story,
}

struct Collector {
    project: PathBuf,
    assets: BTreeMap<String, Asset>,
    output_paths: BTreeSet<String>,
    total_bytes: u64,
}

pub(super) fn collect(project: &Path, records: &[CustomContentEntry]) -> Result<Vec<Asset>> {
    let project = project
        .canonicalize()
        .with_context(|| format!("打开自定义内容项目 {}", project.display()))?;
    ensure!(
        project.is_dir(),
        "自定义内容项目 {} 必须是目录",
        project.display()
    );
    let mut collector = Collector {
        project,
        assets: BTreeMap::new(),
        output_paths: BTreeSet::new(),
        total_bytes: 0,
    };
    for record in records {
        collector
            .add_record(record)
            .with_context(|| format!("{}.{}[{}]", record.table, record.container, record.id))?;
    }
    if let Some(bytes) = read_project_file(
        &collector.project,
        "assets.json",
        false,
        MAX_ASSET_MANIFEST_BYTES,
    )? {
        let supplied: Vec<SuppliedAsset> =
            dtnext_json::from_slice(strip_bom(&bytes)).context("解析 assets.json")?;
        for (index, asset) in supplied.into_iter().enumerate() {
            collector
                .add_supplied(asset)
                .with_context(|| format!("assets.json[{index}]"))?;
        }
    }
    Ok(collector.assets.into_values().collect())
}

impl Collector {
    fn add_record(&mut self, record: &CustomContentEntry) -> Result<()> {
        match (record.table.as_str(), record.container.as_str()) {
            ("stage_table", "Stages") if record.fields["IsStoryOnly"] != true => {
                let id = record.fields["LevelId"]
                    .as_str()
                    .context("LevelId 必须为字符串")?;
                self.add_game_asset(GameAsset::Level, id, true)?;
            }
            ("story_table", "Stories") => {
                self.add_game_asset(GameAsset::Story, &record.id, true)?;
            }
            ("story_review_table", "StoryReviews") => {
                if let Some(entries) = record.fields["InfoUnlockDatas"].as_array() {
                    for entry in entries {
                        if let Some(id) = entry["StoryTxt"].as_str() {
                            self.add_game_asset(GameAsset::Story, id, false)?;
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn add_game_asset(&mut self, kind: GameAsset, id: &str, required: bool) -> Result<()> {
        let (name, namespace, directory, extension, limit) = match kind {
            GameAsset::Level => ("level", "Levels", "levels", "json", MAX_LEVEL_BYTES),
            GameAsset::Story => ("story", "Story", "stories", "txt", MAX_STORY_BYTES),
        };
        validate_relative_path(id, "素材 ID", true)?;
        let address = format!("GameData/{namespace}/{id}");
        if self
            .assets
            .get(&address.to_ascii_lowercase())
            .is_some_and(|asset| asset.address == address)
        {
            return Ok(());
        }
        let source = format!("{directory}/{id}.{extension}");
        validate_relative_path(&source, "素材文件", true)?;
        let Some(bytes) = read_project_file(&self.project, &source, required, limit)? else {
            return Ok(());
        };
        match kind {
            GameAsset::Level => validate_level(&bytes, id),
            GameAsset::Story => validate_story(&bytes),
        }
        .with_context(|| format!("校验 {source}"))?;
        self.insert(Asset {
            address,
            kind: name,
            relative_path: format!("assets/{source}"),
            bytes,
        })
    }

    fn add_supplied(&mut self, asset: SuppliedAsset) -> Result<()> {
        validate_relative_path(&asset.address, "素材地址", true)?;
        validate_relative_path(&asset.file, "素材文件", false)?;
        let extension = Path::new(&asset.file)
            .extension()
            .and_then(|value| value.to_str())
            .context("素材文件缺少扩展名")?
            .to_ascii_lowercase();
        ensure!(
            SUPPLIED_EXTENSIONS.contains(&extension.as_str()),
            "不支持的素材扩展名 .{extension}"
        );
        let suffix = format!(".{extension}");
        let mut relative_path = format!("assets/supplied/{}", asset.address);
        if !asset.address.to_ascii_lowercase().ends_with(&suffix) {
            relative_path.push_str(&suffix);
        }
        validate_relative_path(&relative_path, "素材输出路径", true)?;
        let bytes = read_project_file(&self.project, &asset.file, true, MAX_SUPPLIED_BYTES)?
            .context("素材文件不存在")?;
        ensure!(!bytes.is_empty(), "素材文件 {} 为空", asset.file);
        self.insert(Asset {
            address: asset.address,
            kind: "supplied",
            relative_path,
            bytes,
        })
    }

    fn insert(&mut self, asset: Asset) -> Result<()> {
        let address_key = asset.address.to_ascii_lowercase();
        if let Some(other) = self.assets.get(&address_key) {
            bail!("素材地址 {} 与 {} 冲突", asset.address, other.address);
        }
        let path_key = asset.relative_path.to_ascii_lowercase();
        let child_prefix = format!("{path_key}/");
        ensure!(
            !self.output_paths.contains(&path_key)
                && !path_key
                    .match_indices('/')
                    .any(|(i, _)| self.output_paths.contains(&path_key[..i]))
                && !self
                    .output_paths
                    .range(child_prefix.clone()..)
                    .next()
                    .is_some_and(|path| path.starts_with(&child_prefix)),
            "素材输出路径 {} 与其他素材冲突",
            asset.relative_path
        );
        let total_bytes = self.total_bytes + asset.bytes.len() as u64;
        ensure!(
            total_bytes <= MAX_TOTAL_ASSET_BYTES,
            "素材总大小超过 {MAX_TOTAL_ASSET_BYTES} 字节"
        );
        self.total_bytes = total_bytes;
        self.output_paths.insert(path_key);
        self.assets.insert(address_key, asset);
        Ok(())
    }
}

fn validate_relative_path(path: &str, label: &str, ascii_only: bool) -> Result<()> {
    ensure!(
        path.len() <= 1024
            && (!ascii_only || path.is_ascii())
            && path.split('/').all(|part| {
                !part.is_empty()
                    && part.len() <= 255
                    && !part.starts_with(' ')
                    && !part.ends_with([' ', '.'])
                    && !part.chars().any(|c| {
                        c.is_control()
                            || matches!(c, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*')
                    })
                    && !windows_device_name(part)
            }),
        "{label} {path:?} 必须使用可移植的相对路径"
    );
    Ok(())
}

fn windows_device_name(part: &str) -> bool {
    let name = part
        .split_once('.')
        .map_or(part, |(stem, _)| stem)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        name.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || name
        .strip_prefix("COM")
        .or_else(|| name.strip_prefix("LPT"))
        .is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn read_project_file(
    project: &Path,
    relative: &str,
    required: bool,
    limit: u64,
) -> Result<Option<Vec<u8>>> {
    let mut source = project.to_path_buf();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        source.push(part);
        let metadata = match fs::symlink_metadata(&source) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == ErrorKind::NotFound && !required => return Ok(None),
            Err(error) => return Err(error).with_context(|| format!("查找素材 {relative}")),
        };
        ensure!(
            !is_link(&metadata),
            "素材路径 {relative} 经过链接或重解析点"
        );
        if parts.peek().is_some() {
            ensure!(metadata.is_dir(), "素材路径 {relative} 的上级路径不是目录");
        } else {
            ensure!(metadata.is_file(), "素材路径 {relative} 必须指向普通文件");
        }
    }
    let source = source
        .canonicalize()
        .with_context(|| format!("解析素材路径 {relative}"))?;
    ensure!(
        source.starts_with(project),
        "素材路径 {relative} 超出项目目录"
    );
    let file = File::open(source).with_context(|| format!("打开素材 {relative}"))?;
    let metadata = file
        .metadata()
        .with_context(|| format!("读取素材 {relative} 的文件信息"))?;
    ensure!(metadata.is_file(), "素材路径 {relative} 必须指向普通文件");
    ensure!(
        metadata.len() <= limit,
        "素材 {relative} 大小超过 {limit} 字节"
    );
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("读取素材 {relative}"))?;
    ensure!(
        bytes.len() as u64 <= limit,
        "素材 {relative} 大小超过 {limit} 字节"
    );
    Ok(Some(bytes))
}

fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;

        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

fn validate_level(bytes: &[u8], id: &str) -> Result<()> {
    let level: Value = dtnext_json::from_slice(strip_bom(bytes)).context("解析 LevelData JSON")?;
    if let Some(level_id) = level.get("levelId") {
        ensure!(
            level_id.as_str() == Some(id),
            "levelId 必须与引用的 ID {id} 一致"
        );
    }
    let map_data = &level["mapData"];
    let tiles = map_data["tiles"]
        .as_array()
        .filter(|tiles| !tiles.is_empty())
        .context("mapData.tiles 必须为非空数组")?;
    for (index, tile) in tiles.iter().enumerate() {
        ensure!(
            tile["tileKey"]
                .as_str()
                .is_some_and(|key| !key.trim().is_empty()),
            "mapData.tiles[{index}].tileKey 必须为非空字符串"
        );
    }
    let map = map_data["map"]
        .as_array()
        .context("mapData.map 必须为数组")?;
    let width = map
        .first()
        .and_then(Value::as_array)
        .filter(|row| !row.is_empty())
        .context("mapData.map 必须包含非空行")?
        .len();
    for (row_index, row) in map.iter().enumerate() {
        let row = row
            .as_array()
            .filter(|row| row.len() == width)
            .with_context(|| format!("mapData.map[{row_index}] 必须包含 {width} 列"))?;
        for (column, tile) in row.iter().enumerate() {
            ensure!(
                tile.as_u64()
                    .is_some_and(|index| index < tiles.len() as u64),
                "mapData.map[{row_index}][{column}] 引用了无效地格索引 {tile}"
            );
        }
    }
    Ok(())
}

fn validate_story(bytes: &[u8]) -> Result<()> {
    let text = std::str::from_utf8(strip_bom(bytes)).context("剧情脚本必须使用 UTF-8")?;
    ensure!(!text.trim().is_empty(), "剧情脚本为空");
    Ok(())
}

fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes)
}
