use anyhow::{bail, Context, Result};
use flate2::read::GzDecoder;
use serde_json::Value;
use std::{io::Read, sync::OnceLock};

fn unpack(data: &[u8]) -> Result<Value, String> {
    let mut bytes = Vec::new();
    GzDecoder::new(data)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

// 各任务按需共享内置表，避免每个账号都加载一份战斗数据。
pub(crate) fn table(name: &str) -> Result<&'static Value> {
    macro_rules! tables {
        ($($id:literal),+ $(,)?) => {
            match name {
                $($id => {
                    static TABLE: OnceLock<Result<Value, String>> = OnceLock::new();
                    TABLE.get_or_init(|| {
                        let data = include_bytes!(concat!("../tables/", $id, ".json.gz"));
                        unpack(&data[..])
                    }).as_ref().map_err(|e| anyhow::anyhow!("{e}")).with_context(|| format!("读取内置表 {name}"))
                },)+
                _ => bail!("缺少内置表 {name}"),
            }
        }
    }
    tables!(
        "activities",
        "base-skills",
        "building",
        "character_table",
        "climb-tower",
        "drop-rates",
        "drops",
        "enemies",
        "gacha_table",
        "gamedata_const",
        "item_table",
        "leveling",
        "ranges",
        "roguelike",
        "roguelike-battles",
        "skills",
        "stage-availability",
        "stage-battles",
        "stage-drops",
        "stages",
        "template-shops",
        "tower-battles",
        "trust-points",
        "blackstream-constructs",
        "extraRewardRules",
        "periodRewardRules",
        "uniequips",
        "v5-skills",
    )
}
