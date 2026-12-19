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
        // Template ownership is not a timed purchase or activity receipt.
        // Normal acquisitions remain the source of furnitureTs for medals.
    }
    Ok(())
}

fn complete_display(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let Some(root) = package.root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS) else {
        return Ok(());
    };
    // Materialize the complete ordinary layout before creating its skin
    // children; an existing partial card would skip default initialization.
    crate::home::initialize_starter_appearance(state, package, now)?;
    crate::business_card::initialize_default(state, package, now)?;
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
    if let Some(data) = root.table("MagazineLeafData") {
        let pages = dict_entries(data.list("LeafMap"))
            .filter(|(id, leaf)| {
                leaf.str("LeafId") == Some(*id)
                    && leaf.str("Name").is_some_and(|name| !name.trim().is_empty())
                    && leaf.str("Approach").is_some_and(|text| !text.trim().is_empty())
                    && leaf.i64("StartTime").unwrap_or(0) <= now
            })
            .filter(|(id, _)| !state.contains(&["gallery", "leafMap", id]))
            .map(|(id, _)| RewardBundle::new(id.to_owned(), 1, "MAGAZINE_LEAF"))
            .collect::<Vec<_>>();
        crate::grant::gallery::grant_bundles(state, package, now, &pages)?;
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
    settle_gallery_first_rewards(state, package, root, now)
}


fn settle_gallery_first_rewards(
    state: &mut PlayerState,
    package: &Package,
    root: Record<'_>,
    now: i64,
) -> Result<(), RuleError> {
    use crate::progression::gallery::first_rewards;

    if root
        .table("MagazineLeafData")
        .and_then(|data| data.table("ConstData"))
        .and_then(|data| data.list("SysUnlockRewards"))
        .is_some_and(|list| !list.is_empty())
    {
        let mut draft = state.fork();
        first_rewards(&mut draft, package, now)?;
        *state = draft;
    }

    Ok(())
}

fn settle_gallery_rewards(
    state: &mut PlayerState,
    package: &Package,
    root: Record<'_>,
    now: i64,
) -> Result<usize, RuleError> {
    use crate::progression::gallery::collection_rewards;

    let Some(collect) = root.table("ArtGalleryCollectData") else {
        return Ok(0);
    };
    let mut count = 0;
    let mut pending: BTreeSet<_> = dict_entries(collect.list("CollectionSets"))
        .filter(|(_, set)| set.i64("StartTime").unwrap_or(0) <= now)
        .flat_map(|(set_id, set)| {
            dict_entries(set.list("MissionList")).map(move |(mission_id, _)| (set_id, mission_id))
        })
        .collect();
    // A normal collection prize may itself satisfy another open set.
    loop {
        let mut waiting = BTreeSet::new();
        let mut settled = false;
        for (set_id, mission_id) in pending {
            let mut draft = state.fork();
            match collection_rewards(&mut draft, package, now, Some(set_id), Some(mission_id)) {
                Ok(result) => {
                    if result["rewards"].as_array().is_some_and(|items| !items.is_empty()) {
                        count += 1;
                        settled = true;
                    }
                    *state = draft;
                }
                Err(RuleError::BadRequest(_)) => {
                    waiting.insert((set_id, mission_id));
                }
                Err(error) => return Err(error),
            }
        }
        if !settled || waiting.is_empty() {
            return Ok(count);
        }
        pending = waiting;
    }
}

fn seed_operator_archives(
    state: &mut PlayerState, package: &Package, now: i64, owned: &BTreeSet<&str>,
) -> Result<(), RuleError> {
    use dtnext_rules_core::tables::{DATA_UNLOCK_TYPE_ENUM, HANDBOOK_TABLE};
    for character in owned {
        let Some(handbook) = package.record(HANDBOOK_TABLE, "HandbookDict", character) else { continue };
        for group in entries(handbook.list("HandbookAvgList")) {
            let Some(id) = group.str("StorySetId").filter(|id| !id.is_empty()) else { continue };
            if group.i64("StoryGetTime").is_some_and(|time| time > now) { continue; }
            if entries(group.list("UnlockParam")).any(|condition| {
                !condition.i64("UnlockType").and_then(|kind| package.enum_name(DATA_UNLOCK_TYPE_ENUM, kind))
                    .is_some_and(|kind| matches!(kind, "NONE" | "AWAKE" | "FAVOR"))
            }) {
                continue;
            }
            let path = ["troop", "addon", character, "story", id];
            if state.contains(&path) { continue; }
            let mut unlock = state.fork();
            match crate::addon_story_unlock(&mut unlock, package, now, character, id) {
                Ok(_) => {
                    // Keep only the normal archive unlock. Do not enqueue
                    // its optional notification or synthesize story playback.
                    if let Some(record) = unlock.get(&path) {
                        state.set_value(&path, record)?;
                    }
                }
                Err(RuleError::BadRequest(_)) => {}
                Err(error) => return Err(error),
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


fn settle_team_collection_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    use crate::account::checkin::{HANDBOOK_INFO_TABLE, TEAM_MISSION_CONTAINER, team_collection_reward};

    let mut ids = package.keys(HANDBOOK_INFO_TABLE, TEAM_MISSION_CONTAINER).unwrap_or_default();
    ids.sort_unstable();
    let mut count = 0;
    for id in ids {
        // The ordinary rule counts only actual roster favor and writes an
        // ordinary claim receipt only after successfully granting the reward.
        if !team_collection_reward(state, package, now, &id)?.is_empty() {
            count += 1;
        }
    }
    Ok(count)
}

/// Reuse the ordinary claim routes without granting starter entitlements or
/// touching the underlying collection or favor progress.
pub(crate) fn settle_earned_collection_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(usize, usize), RuleError> {
    let mut draft = state.fork();
    let gallery_count = if let Some(root) = package.root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS) {
        settle_gallery_rewards(&mut draft, package, root, now)?
    } else {
        0
    };
    let team_count = settle_team_collection_rewards(&mut draft, package, now)?;
    *state = draft;
    Ok((gallery_count, team_count))
}

pub(super) fn seed_standard_entitlements(
    state: &mut PlayerState, package: &Package, now: i64,
) -> Result<(), RuleError> {
    let characters = state.get(&["troop", "chars"]).unwrap_or_default();
    let owned = characters.as_object().into_iter().flat_map(|rows| rows.values())
        .filter_map(|character| character.get("charId")?.as_str()).collect();
    complete_costumes(state, package, now, &owned)?;
    seed_operator_archives(state, package, now, &owned)?;
    complete_furniture(state, package)?;
    seed_enemy_handbook(state, package)?;
    complete_display(state, package, now)?;
    settle_earned_collection_rewards(state, package, now).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE with the real CN 2.8.01 e79 data"]
    fn maxed_template_settles_eligible_collection_rewards_once() {
        let path = std::env::var_os("DTNEXT_REGRESSION_PACKAGE").expect("real e79 package");
        let package = Package::open(path).unwrap();
        let now = 1_797_650_000;
        let mut full = crate::save_template(crate::SaveTemplate::Maxed, Some(&package), now).unwrap();
        let mut beginner = crate::save_template(crate::SaveTemplate::NewPlayer, Some(&package), now).unwrap();
        assert_eq!(full.get(&["gallery", "firstRewards"]), Some(json!(true)));
        let collected = full.object_keys(&["gallery", "collectionRewards"]).unwrap();
        assert!(!collected.is_empty());
        assert_ne!(beginner.get(&["gallery", "firstRewards"]), Some(json!(true)));
        assert!(beginner.object_keys(&["gallery", "collectionRewards"]).unwrap_or_default().is_empty());
        let team = full.object_keys(&["collectionReward", "team"]).unwrap();
        assert!(!team.is_empty());
        assert!(beginner.object_keys(&["collectionReward", "team"]).unwrap_or_default().is_empty());
        let before = full.storage_bytes();
        assert_eq!(settle_earned_collection_rewards(&mut full, &package, now).unwrap(), (0, 0));
        assert_eq!(full.storage_bytes(), before);
        println!("native collection rewards: gallery={} team={}", collected.len(), team.len());
    }
}
