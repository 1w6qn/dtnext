use std::collections::BTreeSet;

use dtnext_data::record::rows as entries;
use dtnext_data::{List, Package, Record};
use dtnext_rules_core::character::{SKINS_CONTAINER, SKIN_TABLE};
use dtnext_rules_core::tables::{
    BUILDING_TABLE, HANDBOOK_STAGE_CONTAINER, HANDBOOK_TABLE, DISPLAY_META_CLASS,
    DISPLAY_META_TABLE, MEDAL_CONTAINER, MEDAL_TABLE,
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

fn complete_operator_addons(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    owned: &BTreeSet<&str>,
) -> Result<(), RuleError> {
    for &character in owned {
        if let Some(handbook) = package.record(HANDBOOK_TABLE, "HandbookDict", character) {
            for group in entries(handbook.list("HandbookAvgList")) {
                let Some(id) = group.str("StorySetId").filter(|id| !id.is_empty()) else {
                    continue;
                };
                if group.i64("StoryGetTime").unwrap_or(0) > now {
                    continue;
                }
                let path = ["troop", "addon", character, "story", id];
                let mut story = state
                    .get(&path)
                    .filter(Value::is_object)
                    .unwrap_or_else(|| json!({}));
                if story["fts"].as_i64().unwrap_or(0) <= 0 {
                    story["fts"] = json!(now);
                }
                if story.get("rts").is_none() {
                    story["rts"] = json!(now);
                }
                state.set_value(&path, story)?;
            }
        }

        let Some(stage) = package.record(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER, character)
        else {
            continue;
        };
        let Some(id) = stage.str("StageId").filter(|id| !id.is_empty()) else {
            continue;
        };
        if stage.i64("StageGetTime").unwrap_or(0) > now {
            continue;
        }
        let path = ["troop", "addon", character, "stage", id];
        let mut progress = state
            .get(&path)
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        for (field, minimum) in [("state", 3), ("startTimes", 1), ("completeTimes", 1)] {
            if progress[field].as_i64().unwrap_or(0) < minimum {
                progress[field] = json!(minimum);
            }
        }
        for (field, fallback) in [("fts", now), ("rts", now), ("startTime", 2)] {
            if progress[field].as_i64().is_none() {
                progress[field] = json!(fallback);
            }
        }
        state.set_value(&path, progress)?;
    }
    Ok(())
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

fn complete_medals(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let mut keys = package
        .keys(MEDAL_TABLE, MEDAL_CONTAINER)
        .unwrap_or_default();
    keys.sort();
    for id in keys {
        let path = ["medal", "medals", &id];
        let finished = ["medal", "medals", &id, "fts"];
        if state.get_i64(&finished).unwrap_or(0) > 0 {
            continue;
        }
        if state.get(&path).is_some_and(|entry| entry.is_object()) {
            state.set_i64(&finished, now)?;
        } else {
            state.set_value(&path, json!({"id":id,"val":[],"fts":now,"rts":-1}))?;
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
    complete_display(state, package, now)
}

pub(super) fn complete_collections(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let now = now.max(1);
    let characters = state.get(&["troop", "chars"]).unwrap_or_default();
    let owned = characters
        .as_object()
        .into_iter()
        .flat_map(|characters| characters.values())
        .filter_map(|character| character.get("charId")?.as_str())
        .collect();
    complete_operator_addons(state, package, now, &owned)?;
    complete_costumes(state, package, now, &owned)?;
    complete_furniture(state, package, now)?;
    complete_display(state, package, now)?;
    for id in package
        .keys("enemy_handbook_table", "EnemyData")
        .unwrap_or_default()
    {
        let path = ["dexNav", "enemy", "enemies", &id];
        if !state.contains(&path)
            && package
                .record("enemy_handbook_table", "EnemyData", &id)
                .is_some_and(|enemy| enemy.bool("HideInHandbook") != Some(true))
        {
            state.set_i64(&path, 1)?;
        }
    }
    complete_medals(state, package, now)
}


/// Explicit local-maintenance only. It raises owned operators' legal numerical
/// growth without changing assignments, favorites, selected equipment, trust,
/// records, or ongoing specialty work.
pub(super) fn max_owned_growth(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    if !crate::is_managed_maxed_sandbox(state) {
        return Err(RuleError::bad_request("Only a verified managed sandbox can use growth maintenance"));
    }
    let desired = super::maxed_roster(package, now)?
        .into_iter().collect::<std::collections::BTreeMap<_,_>>();
    let mut draft = state.fork();
    let Some(Value::Object(chars)) = draft.get(&["troop","chars"]) else {
        return Err(RuleError::internal("Missing owned roster"));
    };
    let mut changed = 0;
    for (inst, old) in chars {
        let Some(target) = old["charId"].as_str().and_then(|id| desired.get(id)) else { continue };
        let mut next = old.clone();
        // Growth rank is lexicographic: promotion resets the ordinary level scale.
        let grade = |x: &Value| Some((x["evolvePhase"].as_i64()?,x["level"].as_i64()?));
        if let (Some(have), Some(want)) = (grade(&old),grade(target)) {
            if have < want {
                next["evolvePhase"] = target["evolvePhase"].clone();
                next["level"] = target["level"].clone();
                next["exp"] = target["exp"].clone();
            }
        }
        for key in ["potentialRank","mainSkillLvl"] { raise_growth_number(&mut next,target,key); }
        max_growth_profile(&mut next,target);
        if let (Some(existing),Some(additions)) = (next["tmpl"].as_object_mut(),target["tmpl"].as_object()) {
            for (id,profile) in existing {
                if let Some(limit)=additions.get(id) { max_growth_profile(profile,limit); }
            }
        }
        if next != old {
            draft.set_value(&["troop","chars",&inst],next)?;
            changed+=1;
        }
    }
    if changed > 0 { *state=draft; }
    Ok(changed)
}

fn raise_growth_number(row: &mut Value, desired: &Value, key: &str) {
    if let Some(value)=desired[key].as_i64() {
        if row[key].as_i64().is_some_and(|old|old<value) { row[key]=json!(value); }
    }
}

fn max_growth_profile(profile: &mut Value, desired: &Value) {
    if let (Some(known),Some(limits))=(profile["skills"].as_array_mut(),desired["skills"].as_array()) {
        for skill in known {
            let Some(id)=skill["skillId"].as_str() else { continue };
            let Some(limit)=limits.iter().find(|x|x["skillId"]==id) else { continue };
            if skill["state"]==0 && skill["completeUpgradeTime"].as_i64().is_some_and(|time| time<=0) {
                raise_growth_number(skill,limit,"unlock");
                raise_growth_number(skill,limit,"specializeLevel");
            }
        }
    }
    if let (Some(known),Some(limits))=(profile["equip"].as_object_mut(),desired["equip"].as_object()) {
        for (id,want) in limits {
            let Some(have)=known.get_mut(id) else {
                known.insert(id.clone(),want.clone());
                continue;
            };
            if have.is_object() && want["locked"]==0 {
                if have["hide"]==1 && want["hide"]==0 {have["hide"]=json!(0);}
                if have["locked"]==1 {have["locked"]=json!(0);}
                raise_growth_number(have,want,"level");
            }
        }
    }
}
