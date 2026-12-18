//! 形艺特辑和签到唯一奖励共用的图鉴查询与存档初始化。

use crate::character::{SKINS_CONTAINER, SKIN_TABLE};
use crate::tables::{DISPLAY_META_CLASS as CLASS, DISPLAY_META_TABLE as TABLE};
use crate::RuleError;
use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

pub fn meta(package: &Package) -> Result<Record<'_>, RuleError> {
    package
        .root_record(TABLE, CLASS)
        .ok_or_else(|| RuleError::internal("内容包缺少形艺特辑展示配置"))
}

pub fn magazine_data(package: &Package) -> Result<Record<'_>, RuleError> {
    meta(package)?
        .table("MagazineLeafData")
        .ok_or_else(|| RuleError::internal("内容包缺少特辑封面配置"))
}

pub fn flag(value: &Value) -> Option<bool> {
    value.as_bool().or_else(|| match value.as_i64() {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    })
}

pub fn initialize(state: &mut PlayerState) -> Result<(), RuleError> {
    let defaults = json!({
        "firstRewards": false, "leafMap": {}, "magazineSquad": [],
        "collectionRewards": {}, "stickerMap": {}, "offlineList": {},
    });
    let Some(mut gallery) = state.get(&["gallery"]) else {
        state.set_value(&["gallery"], defaults)?;
        return Ok(());
    };
    let object = gallery
        .as_object_mut()
        .ok_or_else(|| RuleError::internal("gallery 存档必须是对象"))?;
    for (name, value) in defaults.as_object().expect("literal object") {
        object.entry(name.clone()).or_insert_with(|| value.clone());
    }
    if object.get("firstRewards").and_then(flag).is_none()
        || !object.get("magazineSquad").is_some_and(Value::is_array)
        || ["leafMap", "collectionRewards", "stickerMap", "offlineList"]
            .iter()
            .any(|name| !object.get(*name).is_some_and(Value::is_object))
    {
        return Err(RuleError::internal("gallery 存档字段形状无效"));
    }
    state.set_value(&["gallery"], gallery)?;
    Ok(())
}

pub fn leaf_definition<'a>(package: &'a Package, id: &str, now: i64) -> Result<Record<'a>, RuleError> {
    let leaf = magazine_data(package)?
        .dict_record("LeafMap", id)
        .ok_or_else(|| RuleError::bad_request(format!("未知特辑封面：{id}")))?;
    if leaf.i64("StartTime").unwrap_or(0) > now {
        return Err(RuleError::bad_request("特辑封面尚未开放"));
    }
    Ok(leaf)
}

pub fn item_definition<'a>(package: &'a Package, ty: &str, id: &str) -> Option<Record<'a>> {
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
        "CHAR_SKIN" => package.record(SKIN_TABLE, SKINS_CONTAINER, id),
        _ => None,
    }
}
