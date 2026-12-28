use crate::tables::DISPLAY_META_TABLE as TABLE;
use crate::prelude::*;

pub fn meta(package: &Package) -> RuleResult<Record<'_>> {
    package.root(TABLE).or_internal("内容包缺少形艺特辑展示配置")
}

pub fn magazine_data(package: &Package) -> RuleResult<Record<'_>> {
    meta(package)?.table("MagazineLeafData").or_internal("内容包缺少特辑封面配置")
}

pub fn flag(value: &Value) -> Option<bool> {
    value.as_bool().or_else(|| match value.as_i64() {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    })
}

pub fn initialize(state: &mut PlayerState) -> RuleResult {
    const KEYS: [&str; 6] = ["firstRewards", "leafMap", "magazineSquad", "collectionRewards", "stickerMap", "offlineList"];
    let mut missing = Vec::new();
    for key in KEYS {
        let Some(row) = state.object_row(&["gallery", key]) else {
            missing.push(key);
            continue;
        };
        let valid = match key {
            "firstRewards" => row.as_bool().is_some() || matches!(row.as_i64(), Some(0 | 1)),
            "magazineSquad" => row.is_array(),
            _ => row.is_object(),
        };
        RuleError::internal_if(!valid, "gallery 存档字段形状无效")?;
    }
    for key in missing {
        let default = match key {
            "firstRewards" => Value::Bool(false),
            "magazineSquad" => json!([]),
            _ => json!({}),
        };
        state.set_value_with_delta_root(&["gallery"], &[key], default)?;
    }
    Ok(())
}

pub fn leaf_definition<'a>(package: &'a Package, id: &str, now: i64) -> RuleResult<Record<'a>> {
    let leaf = magazine_data(package)?
        .dict_record("LeafMap", id)
        .ok_or_else(|| RuleError::bad_request(format!("未知特辑封面：{id}")))?;
    RuleError::reject_if(leaf.require_i64("StartTime")? > now, "特辑封面尚未开放")?;
    Ok(leaf)
}

pub fn item_definition<'a>(package: &'a Package, ty: &str, id: &str) -> Option<Record<'a>> {
    if ty == "AUTOCHESS_SKIN" {
        return package.root(crate::tables::ACTIVITY_TABLE)?
            .table("AutoChessData")?.dict_record("SkinDataDict", id);
    }
    let root = meta(package).ok()?;
    match ty {
        "HOME_THEME" => root
            .table("HomeBackgroundData")?
            .list("ThemeList")?
            .find_by_str("Id", id),
        "HOME_BACKGROUND" => root
            .table("HomeBackgroundData")?
            .list("HomeBgDataList")?
            .find_by_str("BgId", id),
        "NAME_CARD_SKIN" => root.table("NameCardV2Data")?.dict_record("SkinData", id),
        "PLAYER_AVATAR" => root
            .table("PlayerAvatarData")?
            .list("AvatarList")?
            .find_by_str("AvatarId", id),
        "STICKER" => root.table("StickerData")?.dict_record("StickerMap", id),
        "CHAR_SKIN" => package.skin(id),
        _ => None,
    }
}
