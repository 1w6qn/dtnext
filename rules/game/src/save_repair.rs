// 加载时只修复已登记的结构和引用。原值保存在 dnExt.saveRepair.originals，未知字段与合法空值保留。

mod references;
pub(crate) use references::repaired_skill_index;

use std::sync::OnceLock;
use anyhow::{Context, Result};
use dtnext_rules_core::character::{clear_skill_training, ProfileRef, ProfileSlot, AMIYA};
use dtnext_rules_core::prelude::*;
use dtnext_state::{STANDARD_SQUAD_COUNT, STANDARD_SQUAD_SLOTS, standard_squads};

// 空字典不携带条目模板，不能用默认值生成资产、任务或通关记录。
const DEFAULTS: &str = r#"{
  "status": {
    "nickName":"Doctor", "nickNumber":"0001", "level":1, "exp":0,
    "socialPoint":0, "gachaTicket":0, "tenGachaTicket":0, "instantFinishTicket":0,
    "hggShard":0, "lggShard":0, "classicShard":0, "classicGachaTicket":0,
    "classicTenGachaTicket":0, "recruitLicense":0, "buyApRemainTimes":0,
    "ap":0, "androidDiamond":0, "iosDiamond":0, "diamondShard":0,
    "gold":0, "practiceTicket":0, "lastRefreshTs":0, "lastApAddTime":0,
    "registerTs":0, "lastOnlineTs":0, "resume":"", "flags":{}
  },
  "inventory":{}, "consumable":{},
  "troop":{"curCharInstId":1,"curSquadCount":1,"squads":{},"chars":{}},
  "building":{"status":{},"chars":{},"roomSlots":{},"rooms":{},"furniture":{}},
  "pushFlags":{"hasGifts":0,"hasFriendRequest":0,"hasClues":0,"hasFreeLevelGP":0,"status":0},
  "skin":{"characterSkins":{},"skinTs":{}},
  "social":{"assistCharList":[]},
  "dungeon":{"stages":{},"hideStages":{},"mainlineBannedStages":[]},
  "mission":{"missions":{},"missionRewards":{"dailyPoint":0,"weeklyPoint":0,"rewards":{}},"missionGroups":{}},
  "dexNav":{"character":{},"formula":{},"enemy":{"enemies":{},"stage":{}}}
}"#;

pub struct RepairPlan {
    pub partitions: Map<String, Value>,
    pub paths: Vec<String>,
}

impl RepairPlan {
    pub fn is_empty(&self) -> bool {
        self.partitions.is_empty()
    }

    pub fn apply(&self, state: &mut PlayerState) -> Result<()> {
        for (key, value) in &self.partitions {
            state.restore_partition(key, value.clone())?;
        }
        Ok(())
    }
}

pub(super) fn schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| dtnext_json::from_str(DEFAULTS).expect("save repair schema"))
}

pub(super) fn compatible(value: &Value, default: &Value) -> bool {
    match default {
        Value::Object(_) => value.is_object(),
        Value::Array(_) => value.is_array(),
        Value::Number(number) if number.is_f64() => value.is_number(),
        Value::Number(_) => value.as_i64().is_some(),
        Value::String(_) => value.is_string(),
        Value::Bool(_) => value.is_boolean(),
        Value::Null => true,
    }
}

fn normalize(value: &mut Value, default: &Value) {
    if !compatible(value, default) {
        // 数字字符串/字符串化容器先无损转换，不能直接把有效余额清零。
        let decoded = value.as_str().and_then(|text| {
            if default.is_number() {
                text.trim()
                    .parse::<i64>()
                    .ok()
                    .map(Value::from)
                    .or_else(|| dtnext_json::from_str::<Value>(text).ok())
            } else {
                dtnext_json::from_str::<Value>(text).ok()
            }
        });
        if let Some(decoded) = decoded.filter(|decoded| compatible(decoded, default)) {
            *value = decoded;
        } else if default.is_number() {
            // 接受 JSON 的 42.0，但拒绝小数和超过精确整数范围的浮点。
            let integer = value
                .as_f64()
                .filter(|n| n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0);
            *value = integer
                .map(|n| json!(n as i64))
                .unwrap_or_else(|| default.clone());
        } else {
            *value = default.clone();
        }
    }
    if let (Some(fields), Some(defaults)) = (value.as_object_mut(), default.as_object()) {
        for (key, default) in defaults {
            if let Some(field) = fields.get_mut(key) {
                normalize(field, default);
            } else {
                fields.insert(key.clone(), default.clone());
            }
        }
    }
}

fn pointer_segment(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn repair_records(root: &mut Map<String, Value>) {
    // 非对象/无身份记录不能构造一个假干员。移出客户端视图，diff 将原记录完整隔离到备份。
    let chars = root
        .get_mut("troop")
        .and_then(|v| v.get_mut("chars"))
        .and_then(Value::as_object_mut)
        .unwrap();
    chars.retain(|key, value| {
        key.parse::<i64>().is_ok_and(|id| id > 0)
            && value.field_str("charId")
                .is_some_and(|id| !id.is_empty())
    });
    let character_defaults = json!({"favorPoint":0.0,"potentialRank":0,"mainSkillLvl":1,
        "level":1,"exp":0,"evolvePhase":0,"gainTime":0});
    for character in chars.values_mut() {
        normalize(character, &character_defaults);
        repair_profile(character);
        if let Some(templates) = character.get_mut("tmpl").filter(|v| !v.is_null()) {
            normalize(templates, &json!({}));
            if let Some(templates) = templates.as_object_mut() {
                templates.retain(|_, profile| profile.is_object());
                for profile in templates.values_mut() {
                    repair_profile(profile);
                }
            }
        }
    }
    // 暂借整张干员表，保留 chars 键的位置，跨分区核对后原位放回。
    let roster = std::mem::take(chars);
    let building = root
        .get_mut("building")
        .and_then(Value::as_object_mut)
        .unwrap();
    if let Some(chars) = building.get_mut("chars").and_then(Value::as_object_mut) {
        chars.retain(|inst, value| roster.contains_key(inst) && value.is_object());
        let defaults = json!({"lastApAddTime":0,"ap":0.0,"roomSlotId":"",
            "index":-1,"changeScale":0.0,"workTime":0,"privateRooms":[]});
        for (inst, character) in chars {
            normalize(character, &defaults);
            character
                .as_object_mut()
                .unwrap()
                .insert("charId".into(), roster[inst]["charId"].clone());
        }
    }
    if let Some(slots) = building.get_mut("roomSlots").and_then(Value::as_object_mut) {
        // 空房间的 roomId 可以为 null；不能把合法空槽位当成坏记录删除。
        slots.retain(|_, slot| slot.is_object());
        for slot in slots.values_mut() {
            let room = slot
                .as_object_mut()
                .unwrap()
                .entry("roomId")
                .or_insert(Value::Null);
            if !room.is_null() && !room.is_string() {
                *room = Value::Null;
            }
            normalize(
                slot,
                &json!({"level":0,"state":0,"charInstIds":[],"completeConstructTime":0}),
            );
            for inst in slot["charInstIds"].as_array_mut().unwrap() {
                normalize(inst, &json!(-1));
                if inst.as_i64().is_some_and(|id| id <= 0)
                    || !roster.contains_key(&inst.to_string())
                {
                    *inst = json!(-1);
                }
            }
        }
    }
    if let Some(rooms) = building.get_mut("rooms").and_then(Value::as_object_mut) {
        for rooms_by_type in rooms.values_mut() {
            normalize(rooms_by_type, &json!({}));
        }
    }
    root.get_mut("troop").unwrap()["chars"] = Value::Object(roster);
}

fn repair_replay_flags(root: &mut Map<String, Value>) {
    let hidden = root
        .get("dnExt")
        .and_then(|ext| ext.pointer("/battle/replays"))
        .and_then(Value::as_object);
    let dungeon = some_or!(root.field_object("dungeon"), return);
    let stages = some_or!(dungeon.field_object("stages"), return);
    let legacy = dungeon.field_object("battleReplays");
    let has_replay = |map: Option<&Map<String, Value>>, id: &str| {
        map.and_then(|map| map.get(id))
            .and_then(Value::as_str)
            .is_some_and(|replay| !replay.trim().is_empty())
    };
    let dangling: Vec<_> = stages
        .iter()
        .filter(|(id, stage)| {
            stage["hasBattleReplay"].as_i64() == Some(1)
                && !has_replay(hidden, id)
                && !has_replay(legacy, id)
        })
        .map(|(id, _)| id.clone())
        .collect();
    if let Some(dungeon) = root.get_mut("dungeon") {
        for id in dangling {
            dungeon["stages"][id]["hasBattleReplay"] = json!(0);
        }
    }
}

fn repair_birthday(status: &mut Map<String, Value>) {
    let birthday = some_or!(status.get("birthday").filter(|value| !value.is_null()), return);
    let month = birthday["month"].as_i64();
    let day = birthday["day"].as_i64();
    if !month.zip(day).is_some_and(|(month, day)| crate::birthday::valid_birthday(month, day)) {
        // A null birthday is unbound; a non-null invalid date makes the PC home screen throw.
        status.insert("birthday".into(), Value::Null);
    }
}

fn repair_completed_training(root: &mut Map<String, Value>) {
    struct CompletedTraining {
        slot: String,
        inst: String,
        profile: ProfileSlot<String>,
        skill: usize,
    }

    let rooms = some_or!(root["building"].pointer("/rooms/TRAINING").and_then(Value::as_object), return);
    let candidates: Vec<_> = rooms.iter().filter_map(|(slot, room)| {
        let trainee = &room["trainee"];
        if trainee["state"].as_i64() != Some(2) {
            return None;
        }
        let inst = trainee["charInstId"].as_i64().filter(|id| *id > 0)?.to_string();
        let skill = usize::try_from(trainee["targetSkill"].as_i64()?).ok()?;
        let character = root["troop"]["chars"][&inst].as_object()?;
        let profile = ProfileRef::active(character)?;
        let level = profile.skills()?.get(skill)?.field_i64("specializeLevel")?;
        (level == 3).then(|| CompletedTraining {
            slot: slot.clone(), inst, profile: profile.slot.to_owned_slot(), skill,
        })
    }).collect();
    for CompletedTraining { slot, inst, profile, skill } in candidates {
        let Some(operator) = root.get_mut("troop").and_then(|troop| troop["chars"][&inst].as_object_mut()) else {
            continue;
        };
        let Some(data) = profile.data_mut(operator) else { continue };
        clear_skill_training(&mut data["skills"][skill]);

        let room = &mut root.get_mut("building").unwrap()["rooms"]["TRAINING"][&slot];
        room["trainee"]["state"] = json!(3);
        room["trainee"]["targetSkill"] = json!(-1);
        if let Some(trainer) = room.get_mut("trainer").and_then(Value::as_object_mut) {
            trainer.insert("state".into(), json!(3));
        }
        if let Some(building) = root.get_mut("dnExt").and_then(|ext| ext.get_mut("building")) {
            for key in ["trainingMaxPoint", "trainingWisdomPlan"] {
                if let Some(entries) = building.get_mut(key).and_then(Value::as_object_mut) {
                    entries.remove(&slot);
                }
            }
        }
    }
}

fn repair_profile(profile: &mut Value) {
    static PROFILE: OnceLock<Value> = OnceLock::new();
    static SKILL: OnceLock<Value> = OnceLock::new();
    let defaults = PROFILE.get_or_init(|| json!({"skills":[],"equip":{},"defaultSkillIndex":-1}));
    normalize(profile, defaults);
    if let Some(equip) = profile.get_mut("currentEquip") {
        if !equip.is_null() && !equip.is_string() {
            *equip = Value::Null;
        }
    }
    let skills = profile["skills"].as_array_mut().unwrap();
    skills.retain(|skill| {
        skill.field_str("skillId")
            .is_some_and(|id| !id.is_empty())
    });
    let defaults = SKILL.get_or_init(|| {
        json!({"unlock":0,"state":0,"specializeLevel":0,"completeUpgradeTime":-1})
    });
    for skill in skills {
        if let Some(unlock) = skill.get_mut("unlock").filter(|v| v.is_boolean()) {
            *unlock = json!(if unlock.as_bool() == Some(true) { 1 } else { 0 });
        }
        normalize(skill, defaults);
    }
    if let Some(equips) = profile.get_mut("equip").and_then(Value::as_object_mut) {
        equips.retain(|_, equip| equip.is_object());
    }
}

fn changes(before: Option<&Value>, after: &Value, path: &str, out: &mut Map<String, Value>) -> bool {
    if before == Some(after) {
        return false;
    }
    if let (Some(old), Some(new)) = (before.and_then(Value::as_object), after.as_object()) {
        for (key, value) in new {
            changes(
                old.get(key),
                value,
                &format!("{path}/{}", pointer_segment(key)),
                out,
            );
        }
        for (key, value) in old {
            if !new.contains_key(key) {
                out.insert(
                    format!("{path}/{}", pointer_segment(key)),
                    json!({"existed":true,"value":value}),
                );
            }
        }
    } else {
        out.insert(
            path.to_string(),
            json!({"existed":before.is_some(),"value":before}),
        );
    }
    true
}

fn repair_home(root: &mut Map<String, Value>, package: &Package) -> Result<()> {
    let registered = root["status"]["registerTs"].i64_or_zero();
    let unlock = registered.max(1);
    // Only the now-invalid placeholders from the package-free seed can be replaced.
    if let Some((bg, theme)) = crate::home::starter_appearance(package) {
        for (part, assets, placeholder, default, placeholder_known) in [
            ("background", "bgs", "bg_black", bg, crate::home::background_known(package, "bg_black")),
            ("homeTheme", "themes", "default", theme, crate::home::theme_known(package, "default")),
        ] {
            if placeholder_known { continue; }
            let Some(section) = root.get_mut(part).and_then(Value::as_object_mut) else { continue };
            if section.get("selected").and_then(Value::as_str) != Some(placeholder) { continue; }
            normalize(section.entry(assets).or_insert_with(|| json!({})), &json!({}));
            let entry = &mut section.get_mut(assets).unwrap()[default];
            normalize(entry, &json!({}));
            if entry["unlock"].i64_or_zero() <= 0 {
                entry.as_object_mut().unwrap().remove("conditions");
                entry["unlock"] = json!(unlock);
            }
            section.insert("selected".into(), json!(default));
        }
    }

    let minimal = root.get("dnExt").and_then(|ext| ext.pointer("/gacha/freshOriginV3")).and_then(Value::as_i64) == Some(1)
        && registered == 1_700_000_000
        && root["status"]["mainStageProgress"] == "main_00-01"
        && root["status"]["secretary"] == AMIYA
        && root["troop"]["chars"].as_object().is_some_and(Map::is_empty)
        && root["dexNav"]["character"].as_object().is_some_and(Map::is_empty);
    if minimal {
        let basis = json!({"troop":root["troop"], "dexNav":root["dexNav"]});
        let mut starter = PlayerState::from_save_json(&serde_json::to_vec(&basis)?)?;
        if crate::char_grant::seed_history_roster(&mut starter, package, unlock, [AMIYA].into_iter())? == 1 {
            let new: Value = dtnext_json::from_slice(&starter.storage_bytes())?;
            for key in ["troop", "dexNav"] {
                root.insert(key.into(), new[key].clone());
            }
        }
    }
    Ok(())
}

fn read_snapshot(state: &mut PlayerState) -> Result<Value> {
    // Full saves contain floating-point state. Decode once with the canonical serde
    // reader rather than constructing a SIMD tape that must then fall back for floats.
    serde_json::from_slice(&state.storage_bytes()).context("decode player for repair")
}

pub fn reconcile_import(
    state: &mut PlayerState,
    package: Option<&Package>,
    uid: &str,
    official_capture: Option<i64>,
) -> Result<()> {
    let has_tickets = state.get_i64(&["status", dtnext_state::WalletCurrency::PracticeTicket.status_field()]).is_some();
    prepare(state, package, uid)?.apply(state)?;
    crate::rlv2::sync_private_records(state)?;
    let last = dtnext_rules_core::mission::last_refresh_ts(state);
    if last > 0 {
        let day = crate::reset::game_day_key(last);
        crate::reset::record_import_day(state, day)?;
        if has_tickets {
            dtnext_rules_core::item::practice::record_imported_day(state, day)?;
        }
    }
    if let Some((pkg, at)) = package.zip(official_capture) {
        dtnext_rules_core::item::record_imported_ap_period(state, pkg)?;
        dtnext_rules_core::backflow::resume_period(state, pkg, at)?;
    }
    if let Some((pkg, at)) = package.zip(official_capture.or((last > 0).then_some(last))) {
        crate::open_server::v3::reconcile_imported_progress(state, pkg, at)?;
    }
    Ok(())
}

pub fn prepare(
    state: &mut PlayerState,
    package: Option<&Package>,
    uid: &str,
) -> Result<RepairPlan> {
    let original = read_snapshot(state)?;
    plan(state, package, uid, &original)
}

/// 账号只影响 status.uid 和原值备份。原 UID 本人不会生成该备份，不能共用其他账号的模板。
pub struct InitialSnapshot {
    pub snapshot: Value,
    pub seed_uid: Option<String>,
}

pub fn initial_snapshot(
    state: &mut PlayerState,
    package: Option<&Package>,
    uid: &str,
) -> Result<InitialSnapshot> {
    let mut snapshot = read_snapshot(state)?;
    let seed_uid = snapshot.pointer("/status/uid").and_then(Value::as_str).map(str::to_owned);
    let repair = plan(state, package, uid, &snapshot)?;
    for (key, value) in repair.partitions {
        PlayerState::validate_restored_partition(&key, &value)?;
        snapshot[key] = value;
    }
    Ok(InitialSnapshot { snapshot, seed_uid })
}

fn plan(
    state: &mut PlayerState,
    package: Option<&Package>,
    uid: &str,
    original: &Value,
) -> Result<RepairPlan> {
    let schema = schema();
    let before = original.as_object().context("player state must be an object")?;
    let mut repaired = Value::Object(
        before.iter()
            .filter(|(key, _)| {
                schema.get(*key).is_some()
                    || matches!(key.as_str(), "rlv2" | "roguelike" | "dnExt" | "background" | "homeTheme")
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    );
    normalize(&mut repaired, schema);
    if let Some(package) = package {
        if let Some(current) = repaired.pointer_mut("/rlv2/current") {
            if current["game"]["theme"] == "rogue_6" && current["player"]["state"] == "WAIT_MOVE" {
                let cursor = current["player"]["cursor"].clone();
                crate::rlv2::reveal_walkable_from_cursor(state, current, &cursor);
            }
            crate::rlv2::repair_recruit_skills(state, package, current);
            crate::rlv2::repair_empty_stashed_ticket_choices(package, current);
            crate::rlv2::repair_rogue_6_shop_prices(package, current);
            if let Some(ext) = crate::rlv2::repair_pending_reward_tickets(state, package, current)? {
                repaired["dnExt"] = ext;
            }
        }
    }
    let duel_snapshot = original.pointer("/dnExt/rlv2/battle");
    if repaired
        .pointer_mut("/rlv2/current")
        .is_some_and(|current| crate::rlv2::repair_duel_node(current, duel_snapshot))
    {
        if let Some(rlv2) = repaired.pointer_mut("/dnExt/rlv2").and_then(Value::as_object_mut) {
            rlv2.remove("battle");
        }
    }
    for path in [
        "/roguelike/current/initialRewards/relic/items",
        "/roguelike/current/initialRewards/recruit/items",
    ] {
        let items = some_or!(repaired.pointer_mut(path), continue);
        if let Some(options) = items.as_object_mut() {
            *items = Value::Array(std::mem::take(options).into_values().collect());
        }
    }
    let root = repaired
        .as_object_mut()
        .context("player state must be an object")?;
    // UID 属于账号与分片，不能相信导入模板或损坏字段中的 UID。
    let status = root.get_mut("status").and_then(Value::as_object_mut).unwrap();
    status.insert("uid".into(), json!(uid));
    if !status.get("maxAp").and_then(Value::as_i64).is_some_and(|value| value > 0) {
        let stored_numeric = status.get("maxAp").and_then(Value::as_str)
            .and_then(|text| text.trim().parse::<i64>().ok()).filter(|&ap| ap > 0);
        let authored = || {
            let (package, level) = package.zip(status.get("level").and_then(Value::as_i64))?;
            dtnext_rules_core::gamedata::player_levels(package).as_ref().as_ref()?.max_ap(level)
        };
        if let Some(ap) = stored_numeric.or_else(authored) {
            status.insert("maxAp".into(), json!(ap));
        }
    }
    repair_birthday(status);
    if let Some(values) = root.get_mut("inventory").and_then(Value::as_object_mut) {
        for count in values.values_mut() {
            normalize(count, &json!(0));
            if count.as_i64().is_some_and(|n| n < 0) {
                *count = json!(0);
            }
        }
    }
    if let Some(troop) = root.get_mut("troop").and_then(Value::as_object_mut) {
        let count = troop["curSquadCount"].as_u64().unwrap_or(0);
        if count < STANDARD_SQUAD_COUNT as u64 {
            troop.insert("curSquadCount".into(), json!(STANDARD_SQUAD_COUNT));
        }
        if let Some(squads) = troop.get_mut("squads").and_then(Value::as_object_mut) {
            for (id, squad) in standard_squads() {
                squads.entry(id).or_insert(squad);
            }
            let empty_squad = json!({"name": "", "slots": vec![Value::Null; STANDARD_SQUAD_SLOTS]});
            for squad in squads.values_mut() {
                normalize(squad, &empty_squad);
            }
        }
    }
    // 已存在的动态字典只修容器，绝不从内容表播种资产或推进活动/任务。
    if let Some(items) = root.get_mut("consumable").and_then(Value::as_object_mut) {
        for instances in items.values_mut() {
            normalize(instances, &json!({}));
        }
    }
    if let Some(themes) = root
        .get_mut("rlv2")
        .and_then(|rlv2| rlv2.get_mut("outer"))
        .and_then(Value::as_object_mut)
    {
        for (theme_id, theme) in themes {
            if let Some(package) = package {
                crate::rlv2::repair_ending_progress(package, theme_id, theme);
            }
            if let Some(grades) = theme
                .pointer_mut("/challenge/grade")
                .and_then(Value::as_object_mut)
            {
                // 客户端用非空枚举解码；未解锁的缺失条目不承载进度。
                grades.retain(|_, grade| !grade.is_null());
            }
        }
    }
    if let Some(social) = root.get_mut("social").and_then(Value::as_object_mut) {
        if !social.get("medalBoardList").is_some_and(Value::is_array) {
            let list = crate::social_ops::legacy_medal_board_list(social);
            social.insert("medalBoardList".into(), Value::Array(list));
        }
    }
    repair_records(root);
    if let Some(package) = package {
        repair_home(root, package)?;
    }
    references::repair(root, package);
    repair_completed_training(root);
    repair_replay_flags(root);
    let mut originals = Map::new();
    // dnExt 还要接收修复备份，写完后才能判断是否需要提交。
    root.retain(|key, value| {
        changes(before.get(key), value, &format!("/{}", pointer_segment(key)), &mut originals)
            || key == "dnExt"
    });
    if originals.is_empty() {
        return Ok(RepairPlan {
            partitions: Map::new(),
            paths: Vec::new(),
        });
    }
    let paths = originals.keys().cloned().collect();
    // 备份本身损坏时也保留原值；不以空对象无声覆盖服务端隐藏状态。
    let ext = root.entry("dnExt").or_insert_with(|| json!({}));
    if !ext.is_object() {
        originals.insert("/dnExt".into(), json!({"existed":true,"value":ext}));
        *ext = json!({});
    }
    let archive = ext
        .as_object_mut()
        .unwrap()
        .entry("saveRepair")
        .or_insert_with(|| json!({"version":1,"originals":{}}));
    if archive.field_i64("version") != Some(1)
        || !archive.get("originals").is_some_and(Value::is_object)
    {
        originals.insert(
            "/dnExt/saveRepair".into(),
            json!({"existed":true,"value":archive}),
        );
        *archive = json!({"version":1,"originals":{}});
    }
    let saved = archive
        .get_mut("originals")
        .unwrap()
        .as_object_mut()
        .unwrap();
    for (path, before) in originals {
        saved.entry(path).or_insert(before);
    }
    let mut partitions = std::mem::take(root);
    partitions.retain(|key, value| key != "dnExt" || before.get(key) != Some(value));
    Ok(RepairPlan { partitions, paths })
}
