use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use dtnext_data::{resources, Package, Record};
use serde_json::Value;

pub fn package(path: Option<&Path>) -> Result<Package> {
    let root = match path {
        Some(path) => path.to_path_buf(),
        None => resources::load_current(Path::new("data/resources"))
            .context("读取当前资源发布失败，可用 --package 指定本机内容包")?
            .package_path()
            .context("当前资源发布没有内容包，请指定 --package")?,
    };
    Package::open(root)
}

pub fn read_json(path: &Path) -> Result<Value> {
    let bytes = fs::read(path).with_context(|| format!("读取 {}", path.display()))?;
    serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
        .with_context(|| format!("解析 {} 的 JSON", path.display()))
}

pub struct StageInfo {
    pub id: String,
    pub code: String,
    pub name: String,
    pub level_id: String,
    pub difficulty: u64,
    pub squad_limit: usize,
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
        ordinary(stage) || (exact_native && stage.str("StageId") == Some(label)),
        "特殊难度需在原生模式下给出完整 stageId：{label}"
    );
    ensure!(
        stage.bool("IsStoryOnly") != Some(true),
        "{label} 是剧情关卡"
    );
    ensure!(
        stage.bool("IsPredefined") != Some(true),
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
