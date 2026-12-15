use std::path::{Component, Path, PathBuf};
use std::{collections::BTreeMap, fs};

use anyhow::{bail, ensure, Context, Result};
use dtnext_data::{resources, Package, Record};
use serde_json::{value::RawValue, Map, Value};

const BATTLE_TABLES: &[&str] = &[
    "stage_table",
    "enemy_database",
    "enemy_handbook_table",
    "character_table",
    "char_patch_table",
    "skin_table",
    "skill_table",
    "range_table",
    "favor_table",
    "uniequip_table",
    "battle_equip_table",
];

fn current_package() -> Result<Package> {
    resources::OpenedRelease::current_if_present(Path::new("data/resources"))
        .context("读取当前资源发布失败，请用 --package 指定本地数据包")?
        .context("没有当前资源发布，请指定 --package")?
        .package
        .context("当前资源发布没有数据包，请指定 --package")
}

pub fn package_tables(path: Option<&Path>, tables: &[&str]) -> Result<Package> {
    match path {
        Some(path) => Package::open_tables(path, tables),
        None => current_package(),
    }
}

pub fn package(
    path: Option<&Path>,
    custom_content: Option<&Path>,
    matrix: bool,
) -> Result<Package> {
    if let Some(content) = custom_content {
        let package = match path {
            Some(path) => Package::open(path)?,
            None => current_package()?,
        };
        return package.with_custom_content(content);
    }

    let mut tables = BATTLE_TABLES.to_vec();
    if matrix {
        tables.push(crate::matrix::TABLE);
    }
    package_tables(path, &tables)
}
pub fn read_json(path: &Path) -> Result<Value> {
    read_json_with(path, |bytes| dtnext_json::from_slice(bytes))
}

fn read_json_with<T>(path: &Path, parse: impl FnOnce(&[u8]) -> serde_json::Result<T>) -> Result<T> {
    let bytes = fs::read(path).with_context(|| format!("读取 {}", path.display()))?;
    parse(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
        .with_context(|| format!("解析 {} 的 JSON", path.display()))
}

pub struct RosterInput {
    pub explicit: Option<Vec<Value>>,
    pub chars: Option<Map<String, Value>>,
}

// Snapshot envelopes borrow raw spans so large unrelated sections are never decoded.
// Selected owned payloads below use the shared SIMD decoder.
type Members<'a> = BTreeMap<String, &'a RawValue>;

fn members(raw: &RawValue) -> serde_json::Result<Members<'_>> {
    if raw.get().starts_with('{') {
        serde_json::from_str(raw.get())
    } else {
        Ok(Members::new())
    }
}

pub fn read_level(path: &Path) -> Result<(Value, String)> {
    let (mut level, hash) = read_json_with(path, |bytes| {
        Ok((dtnext_json::from_slice::<Value>(bytes)?, crate::practice::digest(bytes)))
    })?;
    // FBO 导出的矩阵按从上到下的行序扁平化，行翻转统一留给 Grid::load。
    if let Some(map) = level.pointer_mut("/mapData/map").filter(|map| map.is_object()) {
        let size = |key: &str| map[key].as_u64().and_then(|v| usize::try_from(v).ok())
            .filter(|size| *size > 0).with_context(|| format!("地图矩阵缺少有效的 {key}"));
        let (width, height) = (size("columnSize")?, size("rowSize")?);
        let Value::Array(data) = map["matrixData"].take() else {
            bail!("地图矩阵缺少 matrixData");
        };
        ensure!(width.checked_mul(height) == Some(data.len()), "地图矩阵与行列数不匹配");
        let mut cells = data.into_iter();
        *map = Value::Array((0..height).map(|_| Value::Array(cells.by_ref().take(width).collect())).collect());
    }
    Ok((level, hash))
}

pub fn read_roster(path: &Path) -> Result<(RosterInput, String)> {
    read_json_with(path, |bytes| {
        let hash = crate::practice::digest(bytes);
        let root: &RawValue = serde_json::from_slice(bytes)?;
        if root.get().starts_with('[') {
            return Ok((RosterInput {
                explicit: Some(dtnext_json::from_str(root.get())?),
                chars: None,
            }, hash));
        }
        let root = members(root)?;
        let nested_user = root.get("user").map(|raw| members(raw)).transpose()?;
        let user = nested_user.as_ref().unwrap_or(&root);
        let mut partition = user.get("troop").copied();
        if partition.is_none() {
            if let Some(data) = root.get("data") {
                let data = members(data)?;
                if data
                    .get("key")
                    .and_then(|key| dtnext_json::from_str::<String>(key.get()).ok())
                    .as_deref()
                    == Some("troop")
                {
                    partition = data.get("json").copied();
                }
            }
        }
        let troop = partition.map(members).transpose()?;
        let chars = troop
            .as_ref()
            .unwrap_or(user)
            .get("chars")
            .filter(|raw| raw.get().starts_with('{'))
            .map(|raw| dtnext_json::from_str(raw.get()))
            .transpose()?;
        let explicit = root
            .get("roster")
            .filter(|raw| raw.get().starts_with('['))
            .map(|raw| dtnext_json::from_str(raw.get()))
            .transpose()?;
        Ok((RosterInput { explicit, chars }, hash))
    })
}

pub struct StageInfo {
    pub id: String,
    pub code: String,
    pub name: String,
    pub level_id: String,
    pub difficulty: u64,
    pub squad_limit: usize,
    pub matrix: Option<crate::matrix::Selection>,
}

fn ordinary(record: Record<'_>) -> bool {
    record.i64("Difficulty") == Some(1) && matches!(record.i64("DiffGroup").unwrap_or(0), 0 | 2)
}

pub fn resolve_stage(pkg: &Package, label: &str, exact_native: bool) -> Result<StageInfo> {
    let record = |id: &str| pkg.record("stage_table", "Stages", id);
    let stage = if let Some(stage) = record(label) {
        stage
    } else {
        let ids = pkg
            .keys("stage_table", "Stages")
            .context("内容包缺少 stage_table.Stages 索引")?;
        let matches: Vec<_> = ids
            .iter()
            .filter_map(|id| record(id))
            .filter(|r| {
                ordinary(*r) && r.str("Code").is_some_and(|s| s.eq_ignore_ascii_case(label))
            })
            .collect();
        match matches.as_slice() {
            [stage] => *stage,
            [] => bail!("内容包中没有普通关卡 {label}，可使用 stageId 或关卡编号"),
            _ => bail!(
                "关卡编号 {label} 对应多个普通关卡，请使用 stageId：{}",
                matches
                    .iter()
                    .filter_map(|r| r.str("StageId"))
                    .collect::<Vec<_>>()
                    .join("、")
            ),
        }
    };
    ensure!(
        ordinary(stage) || (stage.str("StageId") == Some(label)
            && (exact_native || matches!(stage.i64("Difficulty"), Some(1 | 2)))),
        "特殊难度需在原生模式下给出完整 stageId：{label}"
    );
    ensure!(
        stage.bool("IsStoryOnly") != Some(true),
        "{label} 是剧情关卡"
    );
    ensure!(
        stage.bool("IsPredefined") != Some(true)
            && !(stage.i64("Difficulty") == Some(2) && stage.bool("IsHardPredefined") == Some(true)),
        "{label} 使用关卡固定编队，当前求解器仅支持生成自有干员的部署及技能操作"
    );
    let level_id = stage
        .str("LevelId")
        .filter(|id| !id.is_empty())
        .context("关卡没有 LevelId")?;
    let slots = stage.i64("MaxSlot").unwrap_or(-1);
    Ok(StageInfo {
        id: stage.str("StageId").context("缺少 StageId")?.to_owned(),
        code: stage.str("Code").unwrap_or(label).to_owned(),
        name: stage.str("Name").unwrap_or("").to_owned(),
        level_id: level_id.to_owned(),
        difficulty: stage
            .i64("Difficulty")
            .and_then(|n| n.try_into().ok())
            .context("缺少关卡难度掩码")?,
        squad_limit: if slots < 0 {
            12
        } else {
            slots.min(12) as usize
        },
        matrix: None,
    })
}

pub fn level_path(root: &Path, level_id: &str) -> Result<PathBuf> {
    let relative = format!("{}.json", level_id.to_ascii_lowercase());
    let path = Path::new(&relative);
    ensure!(
        path.components()
            .all(|part| matches!(part, Component::Normal(_))),
        "无效的 LevelId {level_id}"
    );
    let flat = relative.replace('/', "__");
    if root.is_file() {
        let name = root.file_name().and_then(|v| v.to_str()).unwrap_or("");
        ensure!(
            path.file_name()
                .and_then(|v| v.to_str())
                .is_some_and(|n| name.eq_ignore_ascii_case(n))
                || name.eq_ignore_ascii_case(&flat),
            "关卡 {level_id} 与文件名 {name} 不匹配"
        );
        return Ok(root.to_owned());
    }
    [
        root.join(&relative),
        root.join(format!("{level_id}.json")),
        root.join(flat),
    ]
    .into_iter()
    .find(|p| p.is_file())
    .with_context(|| {
        format!(
            "在 {} 找不到 {relative}，请向 --levels 传入解包的 levels 目录或该关卡 JSON",
            root.display()
        )
    })
}
