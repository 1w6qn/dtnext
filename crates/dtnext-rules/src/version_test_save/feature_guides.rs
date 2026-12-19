//! Complete eligible permanent feature introductions in the authored full template.

use std::collections::BTreeMap;

use dtnext_data::{Package, Record};
use dtnext_rules_core::tables::{RLV2_TABLE, SANDBOX_TABLE, UNIEQUIP_TABLE};
use dtnext_state::PlayerState;

use crate::{story_review, RuleError};

const TRIGGER_ENUM: &str = "enum__Torappu_StoryData_Trigger_TriggerType";

struct Capabilities {
    advanced_module: bool,
    upgraded_module: bool,
    furniture: bool,
    credit: bool,
    mainline: bool,
    episode_ten: bool,
    hologram: bool,
    stronghold: bool,
    contingency: bool,
    annihilation_sweep: bool,
    mode_entries: BTreeMap<String, String>,
    rooms: std::collections::BTreeMap<String, i64>,
}

impl Capabilities {
    fn read(state: &mut PlayerState, package: &Package, now: i64) -> Self {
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
        let hologram = !crate::recal_rune::RecalRuneTables::load(package)
            .playable_seasons(state, now).is_empty();
        let stronghold = crate::autochess::AutoChessData::load(package)
            .filter(|data| !data.is_legacy())
            .and_then(|data| {
                let (activity, version) = data.active_version(now)?;
                let season = data.season(activity, version)?;
                let id = season.pointer("/trainingData/trainingConstData/trainingModeId")?.as_str()?;
                state.get_i64(&["autochessPerm", "trainingModeFin", id])
            }).is_some_and(|state| state > 0);
        let contingency = state.get_i64(&["tower", "outer", "hasTowerPass"])
            .is_some_and(|state| state > 0);
        let annihilation_sweep = state.get(&["campaignsV2", "sweepMaxKills"])
            .as_ref().and_then(serde_json::Value::as_object)
            .is_some_and(|stages| stages.iter().any(|(id, score)| {
                let earned = score.as_i64().unwrap_or_default();
                earned > 0 && crate::campaign::campaign_max_kills(package, id)
                    .is_ok_and(|cap| cap > 0 && earned >= cap)
            }));
        Self {
            hologram,
            stronghold,
            contingency,
            annihilation_sweep,
            mode_entries: published_mode_entries(state, package, now),
            advanced_module,
            upgraded_module,
            furniture: state.object_keys(&["building", "furniture"]).is_some_and(|keys| !keys.is_empty()),
            credit: state.get_i64(&["status", "socialPoint"]).is_some() && rooms.get("DORMITORY").is_some(),
            mainline: state.get_i64(&["dungeon", "stages", "main_01-10", "state"])
                .is_some_and(|state| state >= 2),
            episode_ten: state.get_i64(&["dungeon", "stages", "main_10-01", "state"])
                .is_some_and(|state| state >= 2),
            rooms,
        }
    }

    fn room(&self, name: &str, level: i64) -> bool {
        self.rooms.get(name).is_some_and(|&n| n >= level)
    }

    fn supports(&self, id: &str, trigger: &str, key: &str) -> bool {
        if trigger == "CUSTOM_OPERATION"
            && self.mode_entries.get(id).is_some_and(|expected| expected == key)
        {
            return true;
        }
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
                "building_touch_meeting" => matches!(id,
                    "obt/guide/bd/meeting_intro_v2_np" | "obt/guide/bd/meeting_intro_v2_op")
                    && self.room("MEETING", 1),
                "building_in_private" => self.room("PRIVATE", 1),
                "building_control_lv4_upgrade_or_building" => self.room("CONTROL", 4),
                "building_enter_trade_lv3" => self.room("TRADING", 3),
                "building_control_lv3_enter_manu" => self.room("CONTROL", 3) && self.room("MANUFACTURE", 1),
                _ => false,
            };
        }
        if id.starts_with("obt/guide/train/") {
            return (trigger, key) == ("CUSTOM_OPERATION", "squad_allow_modify");
        }
        if id.starts_with("obt/guide/misc/") && trigger == "CUSTOM_OPERATION" {
            return matches!((id, key),
                ("obt/guide/misc/assist_char", "squad_allow_assist")
                | ("obt/guide/misc/auto_battle", "stage_allow_autobattle"));
        }
        if id.starts_with("obt/guide/stage/") && trigger == "CUSTOM_OPERATION" {
            return self.mainline && matches!((id, key),
                ("obt/guide/stage/stagepage_v2_intro", "stagepage_intro")
                | ("obt/guide/stage/chapter3in1", "mix_story_intro")
                | ("obt/guide/stage/stage_mainline_intro", "six_star_stage_intro"));
        }
        if trigger == "CUSTOM_OPERATION" {
            match (id, key) {
                ("obt/guide/recalrune/guide_recal_rune_intro", "recal_rune_intro") => return self.hologram,
                ("activities/autochess/Guide/guide_auto_chess_single_mode_selection", "auto_chess_single_mode_selection")
                | ("activities/autochess/Guide/guide_auto_chess_deploy_home", "auto_chess_deploy_home") =>
                    return self.stronghold,
                ("Obt/Guide/LEGION/legion_tower_entry", "introduce_legion_first_tower_entry") =>
                    return self.contingency,
                ("obt/guide/camp/camp_sweep", "intro_camp_sweep") => return self.annihilation_sweep,
                _ => {}
            }
        }
        self.episode_ten && (id, trigger, key) ==
            ("obt/guide/l10-0/battle_notebook_intro", "CUSTOM_OPERATION", "mainline_ep10")
    }
}

// Only the exact first-entry cutscenes of already accessible modes qualify.
fn published_mode_entries(state: &mut PlayerState, package: &Package, now: i64) -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    let released = |value: Option<i64>| value.is_some_and(|start| start > 0 && start <= now);
    let rogue_unlocked = package.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
        .and_then(|root| root.table("Constant")?.str("RogueSystemUnlockStage"))
        .is_some_and(|stage| {
            state.get_i64(&["dungeon", "stages", stage, "state"]).is_some_and(|rank| rank >= 2)
        });
    if rogue_unlocked {
        for topic in package.keys(RLV2_TABLE, "Topics").unwrap_or_default() {
            let Some(number) = topic.strip_prefix("rogue_").filter(|n| {
                !n.is_empty() && !n.starts_with('0') && n.bytes().all(|byte| byte.is_ascii_digit())
            }) else { continue; };
            if !released(package.record(RLV2_TABLE, "Topics", &topic).and_then(|row| row.i64("StartTime")))
                || package.record(RLV2_TABLE, "Details", &topic).is_none()
            {
                continue;
            }
            result.insert(format!("Obt/Roguelike/RO{number}/level_rogue{number}_entry"),
                format!("{topic}_ro_entry"));
        }
    }
    if let Some(root) = package.root_record(SANDBOX_TABLE, "clz_Torappu_SandboxPermTable") {
        for topic in package.keys(SANDBOX_TABLE, "BasicInfo").unwrap_or_default() {
            let Some(number) = topic.strip_prefix("sandbox_").filter(|n| {
                !n.is_empty() && !n.starts_with('0') && n.bytes().all(|byte| byte.is_ascii_digit())
            }) else { continue; };
            let mode_initialized = ["SANDBOX_V2", "SANDBOX_V3"].into_iter().any(|version| {
                state.get(&["sandboxPerm", "template", version, &topic]).is_some_and(|save| save.is_object())
            });
            if !mode_initialized || !released(root.dict_record("BasicInfo", &topic)
                .and_then(|row| row.i64("TopicStartTime")))
            {
                continue;
            }
            result.insert(format!("Obt/SandboxPerm/{topic}/sandbox_{number}_entry"),
                format!("{topic}_ra_entry"));
        }
    }
    result
}

fn eligible(row: &Record<'_>, id: &str, package: &Package, capabilities: &Capabilities) -> bool {
    if row.bool("NeedCommit") != Some(true) || row.bool("Disabled") == Some(true)
        || row.bool("Repeatable") == Some(true) || row.i64("SetProgress") != Some(-1)
    {
        return false;
    }
    if row.table("Condition").is_none_or(|condition| {
        let exact_training_dependency = id.strip_prefix("obt/guide/train/").is_none_or(|stage| {
            condition.list("RequiredStages").is_some_and(|stages| stages.records()
                .any(|row| row.str("StageId") == Some(stage) && row.i64("MinState").is_some_and(|n| n >= 2)))
        });
        let excluded = condition.list("ExcludedFlags");
        let base_alternative = id == "obt/guide/bd/meeting_intro_v2_np";
        // The no-assist branch sets the shared authored flag, so the
        // mutually exclusive assisted alternative is never marked as read.
        let stronghold_default = id == "activities/autochess/Guide/guide_auto_chess_deploy_home"
            && excluded.as_ref().is_some_and(|flags| {
                flags.len() == 1 && flags.str(0) == Some("deploy_home_guide_done")
            })
            && row.list("SetFlags").is_some_and(|flags| {
                (0..flags.len()).any(|i| flags.str(i) == Some("deploy_home_guide_done"))
            });
        !exact_training_dependency || condition.i64("MaxProgress") != Some(-1)
            || (!base_alternative && !stronghold_default
                && excluded.is_some_and(|flags| !flags.is_empty()))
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
    settle(state, package, now).map(drop)
}

/// Complete only permanent introductions whose ordinary prerequisites are met.
pub(crate) fn settle(state: &mut PlayerState, package: &Package, now: i64) -> Result<usize, RuleError> {
    let capabilities = Capabilities::read(state, package, now);
    let mut pending = package.keys(story_review::STORY_TABLE, story_review::STORIES_CONTAINER)
        .unwrap_or_default().into_iter().filter(|id| {
            package.record(story_review::STORY_TABLE, story_review::STORIES_CONTAINER, id)
                .is_some_and(|row| eligible(&row, id, package, &capabilities))
        }).collect::<Vec<_>>();
    pending.sort_unstable();
    let complete = |state: &mut PlayerState, id: &str| state.get_i64(&["status", "flags", id]).is_some_and(|flag| flag > 0);
    let mut settled = 0;
    loop {
        let before = pending.len();
        let mut blocked = Vec::new();
        for id in pending {
            if !complete(state, &id) {
                story_review::finish_story(state, Some(package), now, &id)?;
                if complete(state, &id) { settled += 1; }
                else { blocked.push(id); }
            }
        }
        if blocked.is_empty() || blocked.len() == before { break; }
        pending = blocked;
    }
    Ok(settled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::version_test_save::maxed_roster;
    use serde_json::{json, Value};

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE with real CN 2.8.01 data"]
    fn only_published_accessible_mode_entry_cutscenes_are_finished() {
        let package = Package::open(std::env::var_os("DTNEXT_REGRESSION_PACKAGE").unwrap()).unwrap();
        let now = 1797616500;
        let unlock = package.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
            .unwrap().table("Constant").unwrap().str("RogueSystemUnlockStage").unwrap();
        let mut profile = PlayerState::default_minimal();
        let introductions = (1..=6).map(|n| format!("Obt/Roguelike/RO{n}/level_rogue{n}_entry"))
            .collect::<Vec<_>>();
        let sandbox_first = "Obt/SandboxPerm/sandbox_1/sandbox_1_entry";
        let sandbox_second = "Obt/SandboxPerm/sandbox_2/sandbox_2_entry";
        let read = |state: &mut PlayerState, story: &str| state.get_i64(&["status", "flags", story]) == Some(1);
        settle(&mut profile, &package, now).unwrap();
        assert!(introductions.iter().all(|story| !read(&mut profile, story)));
        assert!(!read(&mut profile, sandbox_first));
        assert!(!read(&mut profile, sandbox_second));
        profile.set_dungeon_stage(unlock, dtnext_state::DungeonStageField::State, 3).unwrap();
        profile.set_value(&["sandboxPerm","template","SANDBOX_V2","sandbox_1"], json!({})).unwrap();
        settle(&mut profile, &package, 0).unwrap();
        assert!(introductions.iter().all(|story| !read(&mut profile, story)));
        assert!(!read(&mut profile, sandbox_first));
        let before_mode = profile.get(&["sandboxPerm"]);
        let before_runs = profile.get(&["rlv2", "current"]);
        let before_stages = profile.get(&["dungeon","stages"]);
        settle(&mut profile, &package, now).unwrap();
        for story in introductions { assert!(read(&mut profile, &story), "{story}"); }
        assert!(read(&mut profile, sandbox_first));
        assert!(!read(&mut profile, sandbox_second));
        for optional in [
            "Obt/Roguelike/RO1/level_rogue1_ending_1",
            "Obt/Roguelike/RO4/tutorial_rogue4_d-tr",
            "Obt/SandboxPerm/sandbox_1/sandbox_1_ending_1",
            "Obt/Guide/SANDBOX_PERM/sandbox_1/sandbox_1_training_1",
            "activities/act1vautochess/level_act1vautochess_entry",
        ] { assert!(!read(&mut profile, optional), "{optional}"); }
        assert_eq!(profile.get(&["sandboxPerm"]), before_mode);
        assert_eq!(profile.get(&["rlv2", "current"]), before_runs);
        assert_eq!(profile.get(&["dungeon","stages"]), before_stages);
        profile.set_value(&["sandboxPerm","template","SANDBOX_V3","sandbox_2"], json!({})).unwrap();
        settle(&mut profile, &package, now).unwrap();
        assert!(read(&mut profile, sandbox_second));
        let done = profile.storage_bytes();
        assert_eq!(settle(&mut profile, &package, now + 1).unwrap(), 0);
        assert_eq!(profile.storage_bytes(), done);
    }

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
                "dungeon":{"stages":{
                    "tr_01":{"state":3},"tr_03":{"state":3},"tr_04":{"state":3},
                    "tr_05":{"state":3},"tr_06":{"state":3},
                    "main_01-10":{"state":3},"main_10-01":{"state":3}
                }},
                "building":{"roomSlots":{
                    "c":{"roomId":"CONTROL","state":2,"level":5},
                    "t":{"roomId":"TRADING","state":2,"level":3},
                    "w":{"roomId":"WORKSHOP","state":2,"level":3},
                    "m":{"roomId":"MANUFACTURE","state":2,"level":3},
                    "p":{"roomId":"PRIVATE","state":2,"level":3},
                    "a":{"roomId":"MEETING","state":2,"level":3},
                    "d":{"roomId":"DORMITORY","state":2,"level":5}
                },"furniture":{"furn_test":{"count":1}}}
            });
            PlayerState::from_save_json(&serde_json::to_vec(&data).unwrap()).unwrap()
        };
        let mut state = progress(char);
        use crate::recal_rune::{CRISIS_V2_CLASS, CRISIS_V2_TABLE};
        let consts = package.root_record(CRISIS_V2_TABLE, CRISIS_V2_CLASS).unwrap()
            .table("RecalRuneData").unwrap().table("ConstData").unwrap();
        let unlock = consts.list("UnlockLevelIds").unwrap().str(0).unwrap();
        state.set_dungeon_stage(unlock, dtnext_state::DungeonStageField::State, 3).unwrap();
        let stronghold = crate::autochess::AutoChessData::load(&package).unwrap();
        let (activity, version) = stronghold.active_version(now).unwrap();
        let season = stronghold.season(activity, version).unwrap();
        let training = season.pointer("/trainingData/trainingConstData/trainingModeId")
            .and_then(Value::as_str).unwrap();
        state.set_i64(&["autochessPerm", "trainingModeFin", training], 1).unwrap();
        state.set_i64(&["tower", "outer", "hasTowerPass"], 1).unwrap();
        let cap = crate::campaign::campaign_max_kills(&package, "camp_01").unwrap();
        state.set_i64(&["campaignsV2", "sweepMaxKills", "camp_01"], cap).unwrap();
        seed(&mut state, &package, now).unwrap();
        for id in [
            "obt/guide/equip/uniequip_intro", "obt/guide/equip/uniequip_upgrade",
            "obt/guide/shop/0_main_and_extraqc", "obt/guide/shop/1_furni", "obt/guide/shop/2_social",
            "obt/guide/bd/control_intro", "obt/guide/bd/dorm_intro", "obt/guide/bd/workshop_op",
            "obt/guide/bd/trade_lv3", "obt/guide/bd/drone_accel",
            "obt/guide/bd/meeting_intro_v2_np", "obt/guide/bd/private_intro",
            "obt/guide/bd/drone_exchange", "obt/guide/misc/assist_char", "obt/guide/misc/auto_battle",
            "obt/guide/stage/stagepage_v2_intro", "obt/guide/stage/chapter3in1",
            "obt/guide/stage/stage_mainline_intro", "obt/guide/l10-0/battle_notebook_intro",
            "obt/guide/train/tr_01", "obt/guide/train/tr_03", "obt/guide/train/tr_04",
            "obt/guide/train/tr_05", "obt/guide/train/tr_06",
            "obt/guide/recalrune/guide_recal_rune_intro",
            "activities/autochess/Guide/guide_auto_chess_single_mode_selection",
            "activities/autochess/Guide/guide_auto_chess_deploy_home",
            "deploy_home_guide_done", "Obt/Guide/LEGION/legion_tower_entry",
            "obt/guide/camp/camp_sweep",
        ] {
            assert_eq!(state.get_i64(&["status", "flags", id]), Some(1), "{id}");
        }
        for id in ["Obt/Guide/LEGION/legion_tr03_end", "obt/guide/bd/meeting_intro_v2_op",
            "obt/guide/bd/private_owner", "obt/guide/stage/chapter3in1_retro",
            "activities/autochess/Guide/guide_auto_chess_deploy_home_with_assist"] {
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
        let mut stage = no_module.dungeon_stage_entry("tr_05").unwrap().unwrap();
        stage.set(dtnext_state::DungeonStageField::State, 1);
        no_module.put_dungeon_stage_entry(stage).unwrap();
        seed(&mut no_module, &package, now).unwrap();
        for id in ["obt/guide/recalrune/guide_recal_rune_intro",
            "activities/autochess/Guide/guide_auto_chess_deploy_home",
            "activities/autochess/Guide/guide_auto_chess_single_mode_selection",
            "Obt/Guide/LEGION/legion_tower_entry", "obt/guide/camp/camp_sweep"] {
            assert!(!no_module.contains(&["status","flags", id]), "{id}");
        }
        assert!(!no_module.contains(&["status","flags","obt/guide/misc/assist_char"]));
        assert!(!no_module.contains(&["status","flags","obt/guide/train/tr_05"]));
        assert!(!no_module.contains(&["status","flags","obt/guide/equip/uniequip_intro"]));
        assert!(!no_module.contains(&["status","flags","obt/guide/equip/uniequip_upgrade"]));
        assert_eq!(no_module.inventory_count("mod_unlock_token"), 0);
    }
}
