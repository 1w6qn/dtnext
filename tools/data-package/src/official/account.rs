//! 官服只读抓取：当前开放卡池详情与指定关卡的战斗录像。

use std::io::{Cursor, Read as _};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use dtnext_data::Package;
use serde_json::{Map, Value, json};

use super::{Session, client, resources, storage};

/// 导出内容包里此刻开放的各卡池详情，写入 `out/gacha/gacha_detail_table.json`。
pub(crate) fn pools(session_path: &Path, package_path: &Path, out: &Path) -> Result<Value> {
    let package = Package::open(package_path)
        .with_context(|| format!("打开内容包失败：{}", package_path.display()))?;
    let open = resources::open_pools(&package)?;
    if open.is_empty() {
        bail!("内容包里此刻没有开放的卡池；请确认本机资源版本与官服一致");
    }
    let client = client(Duration::from_secs(30))?;
    let mut session = Session::open(session_path)?;
    let mut details = Map::new();
    let mut listed = Vec::new();
    for pool in &open {
        eprintln!("DTNEXT-PHASE 正在读取卡池 {}…", pool.name);
        details.insert(
            pool.id.clone(),
            resources::pool_detail(&client, &mut session, &pool.id)?,
        );
        listed.push(json!({
            "poolId": pool.id,
            "name": pool.name,
            "openTs": pool.open,
            "endTs": pool.end,
        }));
    }
    let path = out.join("gacha").join("gacha_detail_table.json");
    storage::write_json(&path, &json!({ "details": details }))?;
    Ok(json!({
        "kind": "pools",
        "count": listed.len(),
        "pools": listed,
        "path": path.display().to_string(),
    }))
}

/// 导出指定关卡的官服录像：原生 ZIP 与其中的 Journal JSON 各存一份。
pub(crate) fn replay(
    session_path: &Path,
    input: &str,
    package: Option<&Path>,
    out: &Path,
) -> Result<Value> {
    let stage = input.trim();
    if stage.is_empty()
        || stage.len() > 120
        || !stage
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'#'))
    {
        bail!("请输入关卡编号或 stageId");
    }
    let stage = resolve_stage(stage, package)?;
    let client = client(Duration::from_secs(60))?;
    let mut session = Session::open(session_path)?;
    eprintln!("DTNEXT-PHASE 正在向官服请求录像…");
    let value = session.post(
        &client,
        "/quest/getBattleReplay",
        json!({ "stageId": stage }),
    )?;
    let encoded = value
        .get("battleReplay")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .context("该关卡在官服没有可用录像；需要先在官服三星通关")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .context("官服录像不是有效 base64")?;
    if bytes.len() < 4 || &bytes[..2] != b"PK" {
        bail!("官服录像不是可识别的原生 ZIP");
    }
    let journal = read_entry(&bytes, "default_entry")?;
    let record: Value = dtnext_json::from_slice(&journal).context("录像内容不是可检查的 JSON")?;
    let squad = record["journal"]["squad"]
        .as_array()
        .map(Vec::len)
        .unwrap_or_default();
    let zip_path = out.join("BattleReplay.zip");
    let json_path = out.join("replay.json");
    storage::write_bytes(&zip_path, &bytes)?;
    storage::write_bytes(&json_path, &journal)?;
    Ok(json!({
        "kind": "replay",
        "stage": stage,
        "bytes": bytes.len(),
        "squad": squad,
        "nativeFile": zip_path.display().to_string(),
        "journalFile": json_path.display().to_string(),
    }))
}

fn read_entry(bytes: &[u8], name: &str) -> Result<Vec<u8>> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).context("录像 ZIP 无法打开")?;
    let mut found = None;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).context("录像 ZIP 条目无法读取")?;
        if entry.name() == name {
            found = Some(index);
            break;
        }
    }
    let index = found.with_context(|| format!("录像缺少 {name}"))?;
    let entry = archive.by_index(index)?;
    if entry.size() > LIMIT {
        bail!("录像 {name} 超过 16 MiB");
    }
    let mut content = Vec::new();
    entry
        .take(LIMIT + 1)
        .read_to_end(&mut content)
        .context("读取录像条目失败")?;
    if content.len() as u64 > LIMIT {
        bail!("录像 {name} 超过 16 MiB");
    }
    Ok(content)
}

fn resolve_stage(input: &str, package: Option<&Path>) -> Result<String> {
    let mainline = input.split_once('-').and_then(|(chapter, stage)| {
        ((1..=2).contains(&chapter.len())
            && (1..=2).contains(&stage.len())
            && chapter
                .bytes()
                .chain(stage.bytes())
                .all(|byte| byte.is_ascii_digit()))
        .then(|| format!("main_{chapter:0>2}-{stage:0>2}"))
    });
    if let Some(path) = package {
        let package = Package::open(path).context("无法打开关卡内容包")?;
        let record = |id: &str| package.record("stage_table", "Stages", id);
        if record(input).is_some() {
            return Ok(input.to_owned());
        }
        // 常规主线与特殊难度共用显示编号。优先选已确认的普通关，显式 ID 仍优先。
        if let Some(id) = mainline.as_ref().filter(|id| {
            record(id)
                .and_then(|stage| stage.str("Code"))
                .is_some_and(|code| code.eq_ignore_ascii_case(input))
        }) {
            return Ok(id.clone());
        }
        let mut matches = package
            .keys("stage_table", "Stages")
            .unwrap_or_default()
            .into_iter()
            .filter(|id| {
                record(id)
                    .and_then(|row| row.str("Code"))
                    .is_some_and(|code| code.eq_ignore_ascii_case(input))
            });
        if let Some(id) = matches.next() {
            if matches.next().is_some() {
                bail!("关卡编号 {input} 对应多个关卡，请从录像列表点选或输入 stageId");
            }
            return Ok(id);
        }
    }
    // 无匹配索引时保留既有主线映射；其余输入按原生 ID 处理。
    Ok(mainline.unwrap_or_else(|| input.to_owned()))
}
