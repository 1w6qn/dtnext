use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::{main_entry_cleared, stage_cleared};
use dtnext_rules_core::equipment;
use dtnext_rules_core::tables::{RLV2_TABLE, SANDBOX_TABLE};
use crate::mission::progress::operator_profiles;
use crate::story_review;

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
    fn read(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<Self> {
        let mut rooms = BTreeMap::<String, i64>::new();
        for (_, slot) in state.object_rows(&["building", "roomSlots"]).into_iter().flatten() {
            if slot.get_i64("state") != Some(2) { continue; }
            let Some(room) = slot.get_str("roomId") else { continue };
            let Some(level) = slot.get_i64("level").filter(|&n| n > 0) else { continue };
            rooms.entry(room.into_owned()).and_modify(|n| *n = (*n).max(level)).or_insert(level);
        }
        let mut advanced_module = false;
        let mut upgraded_module = false;
        if let Some(roster) = state.object_rows(&["troop", "chars"]) {
            for profile in roster.flat_map(|(_, operator)| operator_profiles(operator)) {
                let Some(entries) = profile.data.member("equip") else { continue };
                for (id, owned) in entries.entries() {
                    let Some(level) = owned.get_i64("level") else { continue; };
                    let Some((info, row)) = equipment::lookup(package, id) else { continue; };
                    if level < 1 || info.char_id != profile.base_id.as_ref() || info.template_id != profile.id()
                        || !equipment::selectable(&owned.to_value())
                        || row.bool("IsSpecialEquip") == Some(true)
                        || row.enum_name("Type", "enum__Torappu_UniEquipType")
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
        let hologram = !crate::recal_rune::RecalRuneTables::load(package)?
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
                let earned = score.i64_or_zero();
                earned > 0 && crate::campaign::campaign_max_kills(package, id)
                    .is_ok_and(|cap| cap > 0 && earned >= cap)
            }));
        Ok(Self {
            hologram,
            stronghold,
            contingency,
            annihilation_sweep,
            mode_entries: published_mode_entries(state, package, now),
            advanced_module,
            upgraded_module,
            furniture: state.object_keys(&["building", "furniture"]).is_some_and(|keys| !keys.is_empty()),
            credit: state.get_i64(&["status", "socialPoint"]).is_some() && rooms.get("DORMITORY").is_some(),
            mainline: main_entry_cleared(state),
            episode_ten: stage_cleared(state, "main_10-01"),
            rooms,
        })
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
        // 同名活动引导可能复用触发键，须同时核对作用域。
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

fn published_mode_entries(state: &mut PlayerState, package: &Package, now: i64) -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    let released = |value: Option<i64>| value.is_some_and(|start| start > 0 && start <= now);
    let rogue_unlocked = package.rogue_root()
        .and_then(|root| root.table("Constant")?.str("RogueSystemUnlockStage"))
        .is_some_and(|stage| stage_cleared(state, stage));
    if rogue_unlocked {
        for topic in package.keys(RLV2_TABLE, "Topics").unwrap_or_default() {
            let Some(number) = topic.strip_prefix("rogue_").filter(|n| {
                !n.is_empty() && !n.starts_with('0') && n.bytes().all(|byte| byte.is_ascii_digit())
            }) else { continue; };
            if !released(package.rogue_topic(&topic).and_then(|row| row.i64("StartTime")))
                || package.rogue_detail(&topic).is_none()
            {
                continue;
            }
            result.insert(format!("Obt/Roguelike/RO{number}/level_rogue{number}_entry"),
                format!("{topic}_ro_entry"));
        }
    }
    if let Some(root) = package.root(SANDBOX_TABLE) {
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
        // 无助战分支已写共享标记，不能把互斥的助战分支也标成已读。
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

pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    settle(state, package, now).map(drop)
}

pub(crate) fn settle(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<usize> {
    let capabilities = Capabilities::read(state, package, now)?;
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
