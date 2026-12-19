//! Complete eligible permanent feature introductions in the authored full template.

use dtnext_data::{Package, Record};
use dtnext_rules_core::tables::UNIEQUIP_TABLE;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::{story_review, RuleError};

const TRIGGER_ENUM: &str = "enum__Torappu_StoryData_Trigger_TriggerType";

struct Capabilities {
    advanced_module: bool,
    upgraded_module: bool,
    furniture: bool,
    credit: bool,
    rooms: std::collections::BTreeMap<String, i64>,
}

impl Capabilities {
    fn read(state: &mut PlayerState, package: &Package) -> Self {
        let mut rooms = std::collections::BTreeMap::<String, i64>::new();
        if let Some(slots) = state.get(&["building", "roomSlots"]) {
            for slot in slots.as_object().into_iter().flat_map(|rows| rows.values()) {
                if slot["state"].as_i64() != Some(2) { continue; }
                let Some(room) = slot["roomId"].as_str() else { continue; };
                let Some(level) = slot["level"].as_i64().filter(|&n| n > 0) else { continue; };
                rooms.entry(room.to_owned()).and_modify(|n| *n = (*n).max(level)).or_insert(level);
            }
        }
        let mut advanced_module = false;
        let mut upgraded_module = false;
        if let Some(roster) = state.get(&["troop", "chars"]) {
            for operator in roster.as_object().into_iter().flat_map(|rows| rows.values()) {
                for (id, owned) in operator["equip"].as_object().into_iter().flatten() {
                    let (Some(level), Some(row)) = (owned["level"].as_i64(),
                        package.record(UNIEQUIP_TABLE, "EquipDict", id)) else { continue; };
                    if level < 1 || owned["hide"].as_i64() != Some(0) || owned["locked"].as_i64() != Some(0)
                        || row.bool("IsSpecialEquip") == Some(true)
                        || row.i64("Type").and_then(|n| package.enum_name("enum__Torappu_UniEquipType", n))
                            != Some("ADVANCED")
                    {
                        continue;
                    }
                    advanced_module = true;
                    upgraded_module |= level > 1;
                }
                if advanced_module && upgraded_module { break; }
            }
        }
        Self {
            advanced_module,
            upgraded_module,
            furniture: state.object_keys(&["building", "furniture"]).is_some_and(|keys| !keys.is_empty()),
            credit: state.get_i64(&["status", "socialPoint"]).is_some() && rooms.get("DORMITORY").is_some(),
            rooms,
        }
    }

    fn room(&self, name: &str, level: i64) -> bool {
        self.rooms.get(name).is_some_and(|&n| n >= level)
    }

    fn supports(&self, id: &str, trigger: &str, key: &str) -> bool {
        // Use the stable trigger and scope together: an unrelated activity
        // sharing a key must not be treated as an account feature guide.
        if id.starts_with("obt/guide/equip/") && trigger == "CUSTOM_OPERATION" {
            return match key {
                "uniequip_sys_intro" => self.advanced_module,
                "uniequip_lvlup_sys_intro" => self.upgraded_module,
                _ => false,
            };
        }
        if id.starts_with("obt/guide/shop/") {
            return match (trigger, key) {
                ("PAGE_LOADED", "shop") => true,
                ("STORY_FINISH_OR_PAGE_LOADED", "obt/guide/shop/0_main_and_extraqc|shop") => self.furniture,
                ("STORY_FINISH_OR_PAGE_LOADED", "obt/guide/shop/1_furni|shop") => self.credit,
                _ => false,
            };
        }
        if id.starts_with("obt/guide/bd/") && trigger == "CUSTOM_OPERATION" {
            return match key {
                "building_touch_control" => self.room("CONTROL", 1),
                "building_touch_dorm" => self.room("DORMITORY", 1),
                "building_enter_workshop" => self.room("WORKSHOP", 1),
                "building_enter_recycle" => self.room("RECYCLE", 1),
                "building_touch_hr" => self.room("HIRE", 1),
                "building_enter_trade_lv3" => self.room("TRADING", 3),
                "building_control_lv3_enter_manu" => self.room("CONTROL", 3) && self.room("MANUFACTURE", 1),
                _ => false,
            };
        }
        false
    }
}

fn eligible(row: &Record<'_>, id: &str, package: &Package, capabilities: &Capabilities) -> bool {
    if row.bool("NeedCommit") != Some(true) || row.bool("Disabled") == Some(true)
        || row.bool("Repeatable") == Some(true) || row.i64("SetProgress") != Some(-1)
    {
        return false;
    }
    if row.table("Condition").is_none_or(|condition| {
        condition.i64("MaxProgress") != Some(-1)
            || condition.list("ExcludedFlags").is_some_and(|flags| !flags.is_empty())
    }) {
        return false;
    }
    row.table("Trigger").is_some_and(|data| {
        let Some(kind) = data.i64("Type").and_then(|ty| package.enum_name(TRIGGER_ENUM, ty)) else { return false; };
        let Some(key) = data.str("Key") else { return false; };
        capabilities.supports(id, kind, key)
    })
}

/// Invoke ordinary story completion, including its configured rewards and
/// prerequisite checks. This is seed-time data, not a sync or UI override.
pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let capabilities = Capabilities::read(state, package);
    let mut pending = package.keys(story_review::STORY_TABLE, story_review::STORIES_CONTAINER)
        .unwrap_or_default().into_iter().filter(|id| {
            package.record(story_review::STORY_TABLE, story_review::STORIES_CONTAINER, id)
                .is_some_and(|row| eligible(&row, id, package, &capabilities))
        }).collect::<Vec<_>>();
    pending.sort_unstable();
    let complete = |state: &mut PlayerState, id: &str| state.get_i64(&["status", "flags", id]).is_some_and(|flag| flag > 0);
    loop {
        let before = pending.len();
        let mut blocked = Vec::new();
        for id in pending {
            if !complete(state, &id) {
                story_review::finish_story(state, Some(package), now, &id)?;
                if !complete(state, &id) { blocked.push(id); }
            }
        }
        if blocked.is_empty() || blocked.len() == before { break; }
        pending = blocked;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::version_test_save::maxed_roster;
    use serde_json::json;

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE with real CN 2.8.01 data"]
    fn ordinary_feature_guides_finish_once_and_preserve_first_rewards() {
        let path = std::env::var_os("DTNEXT_REGRESSION_PACKAGE").expect("set same-version fixture");
        let package = Package::open(std::path::Path::new(&path)).unwrap();
        let now = 1797616500;
        let roster = maxed_roster(&package, now).unwrap();
        let char = roster.into_iter().find(|(id, _)| id == "char_010_chen").unwrap().1;
        let progress = |profile: Value| {
            let data = json!({
                "status":{"level":120,"progress":30000,"flags":{"keep":1},"socialPoint":300},
                "troop":{"chars":{"1":profile}},
                "building":{"roomSlots":{
                    "c":{"roomId":"CONTROL","state":2,"level":5},
                    "t":{"roomId":"TRADING","state":2,"level":3},
                    "w":{"roomId":"WORKSHOP","state":2,"level":3},
                    "m":{"roomId":"MANUFACTURE","state":2,"level":3},
                    "d":{"roomId":"DORMITORY","state":2,"level":5}
                },"furniture":{"furn_test":{"count":1}}}
            });
            PlayerState::from_save_json(&serde_json::to_vec(&data).unwrap()).unwrap()
        };
        let mut state = progress(char);
        seed(&mut state, &package, now).unwrap();
        for id in [
            "obt/guide/equip/uniequip_intro", "obt/guide/equip/uniequip_upgrade",
            "obt/guide/shop/0_main_and_extraqc", "obt/guide/shop/1_furni", "obt/guide/shop/2_social",
            "obt/guide/bd/control_intro", "obt/guide/bd/dorm_intro", "obt/guide/bd/workshop_op",
            "obt/guide/bd/trade_lv3", "obt/guide/bd/drone_accel",
        ] {
            assert_eq!(state.get_i64(&["status", "flags", id]), Some(1), "{id}");
        }
        for id in ["Obt/Guide/LEGION/legion_tr03_end", "obt/guide/bd/meeting_intro_v2_np",
            "obt/guide/bd/drone_exchange", "obt/guide/misc/auto_battle"] {
            assert!(!state.contains(&["status","flags", id]), "{id}");
        }
        assert_eq!(state.get_i64(&["status","progress"]), Some(30000));
        assert_eq!(state.get_i64(&["status","flags","keep"]), Some(1));
        assert_eq!(state.inventory_count("mod_unlock_token"), 8);
        assert_eq!(state.inventory_count("mod_update_token_1"), 60);
        let settled = state.storage_bytes();
        seed(&mut state, &package, now + 1).unwrap();
        assert_eq!(state.storage_bytes(), settled);

        let mut no_module = progress(json!({"charId":"char_010_chen","equip":{}}));
        seed(&mut no_module, &package, now).unwrap();
        assert!(!no_module.contains(&["status","flags","obt/guide/equip/uniequip_intro"]));
        assert!(!no_module.contains(&["status","flags","obt/guide/equip/uniequip_upgrade"]));
        assert_eq!(no_module.inventory_count("mod_unlock_token"), 0);
    }
}
