//! 玩家加载期的保守修复：只处理明确登记的结构、类型与悬空引用。
//!
//! 不把其他玩家/种子的进度当默认值；未知字段与合法可空字段保持原样。
//! 调用方先持久化冻结的分区 patch，再发布候选态。被替换的原值保存在
//! `dnExt.saveRepair.originals`，不下发客户端。文件字节损坏不属于本模块。

mod references;

use std::sync::OnceLock;

use anyhow::{bail, Context, Result};
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

/// 经核对的必要结构。空字典不携带条目模板，不能凭空生成资产/任务/通关记录。
/// 形状依据 docs/data/02-player-state.md 与真实官服存档；可空业务字段不登记。
const DEFAULTS: &str = r#"{
  "status": {
    "nickName":"Doctor", "nickNumber":"0001", "level":1, "exp":0,
    "socialPoint":0, "gachaTicket":0, "tenGachaTicket":0, "instantFinishTicket":0,
    "hggShard":0, "lggShard":0, "recruitLicense":0, "buyApRemainTimes":0,
    "ap":0, "maxAp":135, "androidDiamond":0, "iosDiamond":0, "diamondShard":0,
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

/// 一个冻结的修复结果；重放直接应用 patch，不依赖更新后的内容表或修复算法。
pub struct RepairPlan {
    pub partitions: Map<String, Value>,
    pub paths: Vec<String>,
}

impl RepairPlan {
    pub fn is_empty(&self) -> bool {
        self.partitions.is_empty()
    }

    pub fn payload(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(
            &json!({"version":1,"partitions":self.partitions}),
        )?)
    }

    pub fn apply(&self, state: &mut PlayerState) -> Result<()> {
        for (key, value) in &self.partitions {
            state.restore_partition(key, value.clone())?;
        }
        Ok(())
    }
}

fn compatible(value: &Value, default: &Value) -> bool {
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
            && value
                .get("charId")
                .and_then(Value::as_str)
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
    let Some(dungeon) = root.get("dungeon").and_then(Value::as_object) else {
        return;
    };
    let Some(stages) = dungeon.get("stages").and_then(Value::as_object) else {
        return;
    };
    let legacy = dungeon.get("battleReplays").and_then(Value::as_object);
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
    let Some(birthday) = status.get("birthday").filter(|value| !value.is_null()) else {
        return;
    };
    let month = birthday["month"].as_i64();
    let day = birthday["day"].as_i64();
    if !month.zip(day).is_some_and(|(month, day)| crate::birthday::valid_birthday(month, day)) {
        // A null birthday is unbound; a non-null invalid date makes the PC home screen throw.
        status.insert("birthday".into(), Value::Null);
    }
}

fn repair_completed_training(root: &mut Map<String, Value>) {
    let Some(rooms) = root["building"].pointer("/rooms/TRAINING").and_then(Value::as_object) else {
        return;
    };
    let candidates: Vec<_> = rooms.iter().filter_map(|(slot, room)| {
        let trainee = &room["trainee"];
        if trainee["state"].as_i64() != Some(2) {
            return None;
        }
        let inst = trainee["charInstId"].as_i64().filter(|id| *id > 0)?.to_string();
        let skill = usize::try_from(trainee["targetSkill"].as_i64()?).ok()?;
        let character = root["troop"]["chars"][&inst].as_object()?;
        let (_, template, profile) = dtnext_rules_core::character::active_profile(character)?;
        let level = profile.get("skills")?.get(skill)?.get("specializeLevel")?.as_i64()?;
        (level == 3).then(|| (slot.clone(), inst, template, skill))
    }).collect();
    for (slot, inst, template, skill_index) in candidates {
        let Some(troop) = root.get_mut("troop") else { continue };
        let character = &mut troop["chars"][&inst];
        let profile = match template {
            Some(template) => &mut character["tmpl"][&template],
            None => character,
        };
        let skill = &mut profile["skills"][skill_index];
        skill["state"] = json!(0);
        skill["completeUpgradeTime"] = json!(-1);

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
        skill
            .get("skillId")
            .and_then(Value::as_str)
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
    use crate::char_rotation::{DEFAULT_BACKGROUND, DEFAULT_THEME};
    let registered = root["status"]["registerTs"].as_i64().unwrap_or(0);
    let unlock = registered.max(1);

    // These two placeholders came from the minimal seed, not from player selections.
    if root.get("background").and_then(|b| b.get("selected")).and_then(Value::as_str) == Some("bg_black")
        && !crate::home::background_known(package, "bg_black")
        && crate::home::background_known(package, DEFAULT_BACKGROUND)
    {
        let background = root.get_mut("background").unwrap().as_object_mut().unwrap();
        normalize(background.entry("bgs").or_insert_with(|| json!({})), &json!({}));
        background["bgs"].as_object_mut().unwrap().entry(DEFAULT_BACKGROUND.to_owned())
            .or_insert_with(|| json!({"unlock": unlock}));
        background.insert("selected".into(), json!(DEFAULT_BACKGROUND));
    }
    if root.get("homeTheme").and_then(|t| t.get("selected")).and_then(Value::as_str) == Some("default")
        && !crate::home::theme_known(package, "default")
        && crate::home::theme_known(package, DEFAULT_THEME)
    {
        let theme = root.get_mut("homeTheme").unwrap().as_object_mut().unwrap();
        normalize(theme.entry("themes").or_insert_with(|| json!({})), &json!({}));
        theme["themes"].as_object_mut().unwrap().entry(DEFAULT_THEME.to_owned())
            .or_insert_with(|| json!({"unlock": unlock}));
        theme.insert("selected".into(), json!(DEFAULT_THEME));
    }

    const AMIYA: &str = "char_002_amiya";
    let minimal = root.get("dnExt").and_then(|ext| ext.pointer("/gacha/freshOriginV3")).and_then(Value::as_i64) == Some(1)
        && registered == 1_700_000_000
        && root["status"]["mainStageProgress"] == "main_00-01"
        && root["status"]["secretary"] == AMIYA
        && root["troop"]["chars"].as_object().is_some_and(Map::is_empty)
        && root["dexNav"]["character"].as_object().is_some_and(Map::is_empty);
    if minimal {
        // Build the initial secretary from this release without a recruitment award.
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
    dtnext_json::from_slice(&state.storage_bytes()).context("decode player for repair")
}

/// 在 JSON 副本上规划，不触碰原状态或其脏位；无 IO、无隐式时钟和随机数。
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
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    let schema = SCHEMA.get_or_init(|| dtnext_json::from_str(DEFAULTS).expect("save repair schema"));
    let before = original.as_object().context("player state must be an object")?;
    // 按存档顺序复制必要结构和可选修复分区，其他分区留在原快照中。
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
            crate::rlv2::repair_rl06_shop_prices(package, current);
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
        let Some(items) = repaired.pointer_mut(path) else {
            continue;
        };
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
        if count < dtnext_state::STANDARD_SQUAD_COUNT as u64 {
            troop.insert("curSquadCount".into(), json!(dtnext_state::STANDARD_SQUAD_COUNT));
        }
        if let Some(squads) = troop.get_mut("squads").and_then(Value::as_object_mut) {
            if let Value::Object(defaults) = dtnext_state::standard_squads() {
                for (id, squad) in defaults {
                    squads.entry(id).or_insert(squad);
                }
            }
            for squad in squads.values_mut() {
                normalize(squad, &json!({"name":"","slots":vec![Value::Null; 12]}));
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
    if archive.get("version").and_then(Value::as_i64) != Some(1)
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

/// 在加载候选态中重放；调用方必须传播错误，拒绝发布未恢复的玩家。
pub fn replay(state: &mut PlayerState, payload: &[u8]) -> Result<()> {
    let value: Value = dtnext_json::from_slice(payload)?;
    if value.get("version").and_then(Value::as_i64) != Some(1) {
        bail!("unsupported save repair version");
    }
    let partitions = value
        .get("partitions")
        .and_then(Value::as_object)
        .context("missing save repair partitions")?;
    for (key, value) in partitions {
        // 单个顶层键路径始终非空，不经过损坏子树的惰性解析；保留其它重放脏位。
        state.restore_partition(key, value.clone())?;
    }
    Ok(())
}
