use std::collections::BTreeSet;

use dtnext_data::record::rows as entries;
use dtnext_data::{List, Package, Record};
use dtnext_rules_core::character::{SKINS_CONTAINER, SKIN_TABLE};
use dtnext_rules_core::tables::{
    BUILDING_TABLE, DISPLAY_META_CLASS, DISPLAY_META_TABLE,
};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::grant::grant_reward;
use crate::RuleError;

fn dict_entries(list: Option<List<'_>>) -> impl Iterator<Item = (&str, Record<'_>)> {
    entries(list).filter_map(|entry| {
        let id = entry.str("Key").filter(|id| !id.is_empty())?;
        Some((id, entry.table("Value")?))
    })
}

fn complete_costumes(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    owned: &BTreeSet<&str>,
) -> Result<(), RuleError> {
    let mut keys = package.keys(SKIN_TABLE, SKINS_CONTAINER).unwrap_or_default();
    keys.sort();
    for id in keys {
        let Some(skin) = package.record(SKIN_TABLE, SKINS_CONTAINER, &id) else {
            continue;
        };
        let Some(display) = skin.table("DisplaySkin") else {
            continue;
        };
        // 默认立绘和召唤物使用独立的原生所有权规则，只有可收藏的时装进入持有表。
        if skin.bool("IsBuySkin") != Some(true)
            || !skin
                .str("CharId")
                .is_some_and(|character| owned.contains(character))
            || display.i64("GetTime").unwrap_or(0) > now
            || state.get_i64(&["skin", "characterSkins", &id]).unwrap_or(0) > 0
        {
            continue;
        }
        grant_reward(
            state,
            Some(package),
            now,
            &RewardBundle::new(id, 1, "CHAR_SKIN"),
        )?;
    }
    Ok(())
}

fn complete_furniture(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let catalog = package
        .root_record(BUILDING_TABLE, "clz_Torappu_BuildingData")
        .and_then(|root| root.table("CustomData"))
        .and_then(|data| data.list("Furnitures"));
    for (id, furniture) in dict_entries(catalog) {
        let minimum = furniture.i64("Quantity").unwrap_or(1).max(1);
        let path = ["building", "furniture", id, "count"];
        let count = state.get_i64(&path).unwrap_or(0);
        if count >= minimum {
            continue;
        }
        state.set_i64(&path, minimum)?;
        let in_use = ["building", "furniture", id, "inUse"];
        if !state.contains(&in_use) {
            state.set_i64(&in_use, 0)?;
        }
        let timestamp = ["building", "solution", "furnitureTs", id];
        if !state.contains(&timestamp) {
            state.set_i64(&timestamp, now)?;
        }
    }
    Ok(())
}

fn complete_display(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let Some(root) = package.root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS) else {
        return Ok(());
    };
    if let Some(data) = root.table("HomeBackgroundData") {
        for (list, id_field, time_field, section, key) in [
            ("HomeBgDataList", "BgId", "BgStartTime", "background", "bgs"),
            ("ThemeList", "Id", "StartTime", "homeTheme", "themes"),
        ] {
            for entry in entries(data.list(list)) {
                let Some(id) = entry.str(id_field).filter(|id| !id.is_empty()) else {
                    continue;
                };
                let path = [section, key, id, "unlock"];
                if entry.i64(time_field).unwrap_or(0) <= now
                    && state.get_i64(&path).unwrap_or(0) <= 0
                {
                    state.set_i64(&path, now)?;
                }
            }
        }
    }
    if let Some(data) = root.table("PlayerAvatarData") {
        for entry in entries(data.list("AvatarList")) {
            let Some(id) = entry.str("AvatarId").filter(|id| !id.is_empty()) else {
                continue;
            };
            // 助理头像通过助理获得，不使用头像收藏的持有记录。
            if entry.i64("AvatarType") != Some(1)
                && entry.i64("AvatarStartTs").unwrap_or(0) <= now
                && !state.contains(&["avatar", "avatar_icon", id])
            {
                grant_reward(
                    state,
                    Some(package),
                    now,
                    &RewardBundle::new(id, 1, "PLAYER_AVATAR"),
                )?;
            }
        }
    }
    if let Some(data) = root.table("NameCardV2Data") {
        for (id, entry) in dict_entries(data.list("SkinData")) {
            if entry.i64("SkinStartTime").unwrap_or(0) > now {
                continue;
            }
            let path = ["nameCardStyle", "skin", "state", id, "unlock"];
            let unlocked = state
                .get(&path)
                .is_some_and(|value| value == true || value == 1);
            if !unlocked {
                state.set_value(&path, json!(true))?;
                let progress = ["nameCardStyle", "skin", "state", id, "progress"];
                if !state.contains(&progress) {
                    state.set_value(&progress, Value::Null)?;
                }
            }
        }
        if let Some(default) = data
            .table("Consts")
            .and_then(|data| data.str("DefaultNameCardSkinId"))
        {
            let selected = ["nameCardStyle", "skin", "selected"];
            if !state.contains(&selected) && !default.is_empty() {
                state.set_value(&selected, json!(default))?;
            }
        }
    }
    if let Some(data) = root.table("StickerData") {
        for (id, _) in dict_entries(data.list("StickerMap")) {
            let path = ["gallery", "stickerMap", id];
            if !state.contains(&path) {
                state.set_i64(&path, now)?;
            }
        }
    }
    if let Some(data) = root.table("EmoticonData") {
        for (_, theme) in dict_entries(data.list("EmoticonThemeTypeDict")) {
            if let Some(id) = theme.str("ItemId").filter(|id| !id.is_empty()) {
                grant_reward(
                    state,
                    Some(package),
                    now,
                    &RewardBundle::new(id, 1, "EMOTICON_SET"),
                )?;
            }
        }
    }
    Ok(())
}

fn seed_enemy_handbook(state: &mut PlayerState, package: &Package) -> Result<(), RuleError> {
    // The handbook flag marks an enemy as known independently of kills and
    // per-stage encounters. Do not synthesize either form of battle history.
    for id in package.keys("enemy_handbook_table", "EnemyData").unwrap_or_default() {
        let path = ["dexNav", "enemy", "enemies", &id];
        if !state.contains(&path)
            && package
                .record("enemy_handbook_table", "EnemyData", &id)
                .is_some_and(|enemy| enemy.bool("HideInHandbook") != Some(true))
        {
            state.set_i64(&path, 1)?;
        }
    }
    Ok(())
}

pub(super) fn seed_standard_entitlements(
    state: &mut PlayerState, package: &Package, now: i64,
) -> Result<(), RuleError> {
    let characters = state.get(&["troop", "chars"]).unwrap_or_default();
    let owned = characters.as_object().into_iter().flat_map(|rows| rows.values())
        .filter_map(|character| character.get("charId")?.as_str()).collect();
    complete_costumes(state, package, now, &owned)?;
    complete_furniture(state, package, now)?;
    seed_enemy_handbook(state, package)?;
    complete_display(state, package, now)
}
