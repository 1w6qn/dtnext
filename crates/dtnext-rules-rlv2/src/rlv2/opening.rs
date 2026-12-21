use dtnext_rules_core::prelude::*;
use crate::rlv2::common::RunState;
use crate::rlv2::pools::{PoolKind, RunPoolConfig};
use dtnext_rules_core::random::SeededRng;
use super::content::{band_ref_rows, relic_buffs, vec_strings};
use super::random::{pick_pool_n, pool_index};
use super::{
    blackstream_progress, caerula_progress, development, jiyuan_copper, mode_id, sami_chaos, seed,
    training_effects, RLV2_DETAILS, RLV2_MODULES, RLV2_TABLE,
};

pub(super) fn band_options(ids: impl IntoIterator<Item = String>) -> Value {
    Value::Object(ids.into_iter().enumerate()
        .map(|(index, id)| (index.to_string(), json!({"id":id,"count":1})))
        .collect())
}

pub(super) fn recruit_groups(init: &Record<'_>, random: bool) -> Vec<String> {
    vec_strings(init, "InitialRecruitGroup").into_iter()
        .filter(|id| random || id != "recruit_group_random")
        .collect()
}

pub(super) fn number_steps(events: &mut [Value], step_first: bool) {
    let total = events.len();
    for (index, event) in events.iter_mut().enumerate() {
        event["index"] = json!(format!("e_{index}"));
        if let Some(body) = event["content"].as_object_mut().and_then(|map| map.values_mut().next()) {
            let step = json!([index + 1, total]);
            if step_first {
                body.as_object_mut().expect("opening event").shift_insert(0, "step".into(), step);
            } else {
                body["step"] = step;
            }
        }
    }
}

#[derive(Default)]
pub(super) struct OpeningEvents(Vec<Value>);

impl OpeningEvents {
    pub(super) fn push(&mut self, kind: &str, field: &str, body: Value) {
        self.0.push(super::pending_event(kind, self.0.len() as i64, json!({(field):body})));
    }

    pub(super) fn mode_relics(&mut self, ids: &[impl serde::Serialize]) {
        if !ids.is_empty() {
            self.push("GAME_INIT_MODE_RELIC", "initModeRelic", json!({"items":ids}));
        }
    }

    pub(super) fn bands(&mut self, items: Value) {
        self.push("GAME_INIT_RELIC", "initRelic", json!({"items":items}));
    }

    pub(super) fn gifts(&mut self, items: Vec<Value>) {
        if !items.is_empty() {
            self.push("GAME_INIT_GIFT", "initGift", json!({"items":items}));
        }
    }

    pub(super) fn support(&mut self, theme: &str, choices: Value, extra: i64) {
        let mut scene = json!({"id":startbuff_scene(theme),"choices":choices});
        if extra > 0 {
            scene["chance"] = json!(1 + extra);
            self.push("GAME_INIT_SUPPORT_MULTI", "initSupportMulti", json!({"scene":scene}));
        } else {
            self.push("GAME_INIT_SUPPORT", "initSupport", json!({"scene":scene}));
        }
    }

    pub(super) fn recruit(&mut self, groups: Vec<String>, team: Option<&str>) {
        self.push("GAME_INIT_RECRUIT_SET", "initRecruitSet", json!({"option":groups}));
        self.push("GAME_INIT_RECRUIT", "initRecruit", json!({"tickets":[],"showChar":[],"team":team}));
    }

    pub(super) fn finish(mut self, theme: &str) -> Vec<Value> {
        // 古堡与黑流的 step 追加在内容之后，其他主题保留首字段。
        number_steps(&mut self.0, !matches!(theme, "rogue_1" | "rogue_6"));
        self.0
    }
}

pub(super) fn normalize_mode_name(mode: &str) -> Option<&'static str> {
    match mode.trim().to_ascii_uppercase().as_str() {
        "EASY" | "1" => Some("EASY"),
        "NORMAL" | "2" => Some("NORMAL"),
        "MONTH_TEAM" | "5" => Some("MONTH_TEAM"),
        "CHALLENGE" | "6" => Some("CHALLENGE"),
        _ => None,
    }
}

pub(super) fn find_init_row<'a>(
    detail: &Record<'a>,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
) -> Option<Record<'a>> {
    let init = detail.list("Init")?;
    let want_id = mode_id(mode);
    let predefined = predefined.unwrap_or("");
    for i in 0..init.len() {
        let Some(row) = init.table(i) else { continue };
        if row.i64("ModeId") != Some(want_id) {
            continue;
        }
        let row_grade = row.i64_or_zero("ModeGrade");
        let row_predefined = row.str("PredefinedId").unwrap_or("");
        let matched = if want_id == 2 || want_id == 1 {
            row_grade == mode_grade
        } else {
            row_predefined == predefined
        };
        if matched {
            return Some(row);
        }
    }
    None
}

pub(super) fn init_property(init: &Record<'_>, previous: Option<&Value>) -> Value {
    let hp = init.i64_or_zero("InitialHp");
    let max_hp = init.i64("InitialMaxHp").unwrap_or(hp);
    let gold = init.i64_or_zero("InitialGold");
    // InitialPopulation 在 MONTH_TEAM/CHALLENGE 行可为 null；回退到普通难度默认 6（推断）。
    let population = init.i64("InitialPopulation").unwrap_or(6);
    let capacity = init.i64("InitialSquadCapacity").unwrap_or(6);
    let shield = init.i64_or_zero("InitialShield");
    let level = previous
        .and_then(|p| p.get("level"))
        .and_then(Value::as_i64)
        .unwrap_or(1);
    let exp = previous
        .and_then(|p| p.get("exp"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    json!({
        "exp": exp,
        "level": level,
        "maxLevel": 10,
        "hp": { "current": hp, "max": max_hp },
        "gold": gold,
        "shield": shield,
        "capacity": capacity,
        "population": { "cost": 0, "max": population },
        "conPerfectBattle": 0,
    })
}

pub(super) fn equivalent_grade(detail: &Record<'_>, mode: &str, mode_grade: i64) -> i64 {
    let Some(rows) = detail.list("Difficulties") else {
        return mode_grade;
    };
    let want = mode_id(mode);
    for i in 0..rows.len() {
        let Some(row) = rows.table(i) else { continue };
        if row.i64("ModeDifficulty") != Some(want) {
            continue;
        }
        if row.i64_or_zero("Grade") != mode_grade {
            continue;
        }
        return row.i64("EquivalentGrade").unwrap_or(mode_grade);
    }
    mode_grade
}

/// 归航信标的支援资格从历史关卡编号推断。
pub(super) fn has_reached_zone3(record: &Value) -> bool {
    let Some(stage_cnt) = record.field_object("stageCnt") else {
        return false;
    };
    stage_cnt.keys().any(|key| {
        let Some((head, tail)) = key.split_once('_') else {
            return false;
        };
        if !head.starts_with("ro") || !head[2..].chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        let mut parts = tail.split('_');
        let Some(kind) = parts.next() else {
            return false;
        };
        let Some(zone_number) = parts.next().and_then(|n| n.parse::<i64>().ok()) else {
            return false;
        };
        match kind {
            // ro<N>_n_2_5 / ro<N>_e_3_1：层号之后还有节点号。
            "n" | "e" => zone_number >= 2 && parts.next().is_some(),
            // ro<N>_b_3 / ro<N>_c_2：节点号就是层号。
            "b" | "c" => zone_number >= 2,
            _ => false,
        }
    })
}

pub fn ensure_outer_theme(
    state: &mut PlayerState,
    _pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    init: &Record<'_>,
) -> RuleResult {
    let existing = state.get(&["rlv2", "outer", theme]);
    let mut outer = existing
        .as_ref()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let mut collect = outer.field_object("collect")
        .cloned()
        .unwrap_or_default();
    for key in [
        "relic",
        "capsule",
        "activeTool",
        "bgm",
        "pic",
        "chat",
        "band",
        "buff",
        "endBook",
        "mode",
        "recruitSet",
        "chatV2",
    ] {
        if !collect.contains_key(key) {
            collect.insert(key.to_string(), json!({}));
        }
    }
    let mut band = collect.field_object("band")
        .cloned()
        .unwrap_or_default();
    let band_refs = band_ref_rows(detail);
    let mut band_ids: Vec<String> = vec_strings(init, "InitialBandRelic");
    for (id, _) in &band_refs {
        if !band_ids.contains(id) {
            band_ids.push(id.clone());
        }
    }
    for id in band_ids {
        if theme == "rogue_6" {
            if let Some(gate) = development::band_gate(&id) {
                let open = buff_unlocked(
                    outer.get("buff").and_then(|buff| buff.get("unlocked")),
                    gate,
                );
                band.insert(id, json!({"state": i64::from(open), "progress":null}));
                continue;
            }
        }
        if band.contains_key(&id) {
            continue;
        }
        let level = band_refs
            .iter()
            .find(|(key, _)| key == &id)
            .map(|(_, row)| row.band_level)
            .unwrap_or(0);
        let unlocked = match theme {
            "rogue_1" => level == 0 && id == "rogue_1_band_1",
            "rogue_2" => level == 0 && !caerula_progress::conditionally_unlocked_band(&id),
            "rogue_3" => id == "rogue_3_band_1",
            "rogue_6" => level == 0 && !blackstream_progress::conditional_band(&id),
            _ => level == 0,
        };
        band.insert(id, json!({"state": i64::from(unlocked), "progress": null}));
    }
    collect.insert("band".into(), Value::Object(band));
    outer.insert("collect".into(), Value::Object(collect));

    outer
        .entry("bank".to_string())
        .or_insert_with(|| json!({ "show": false, "current": 0, "record": 0, "reward": {} }));
    outer
        .entry("bp".to_string())
        .or_insert_with(|| json!({ "point": 0, "reward": {} }));
    outer
        .entry("buff".to_string())
        .or_insert_with(|| json!({ "pointOwned": 0, "pointCost": 0, "unlocked": {}, "score": 0 }));
    outer
        .entry("mission".to_string())
        .or_insert_with(|| json!({ "updateId": "", "refresh": 0, "list": [] }));
    if !outer.contains_key("record") {
        let mut record = Map::new();
        record.insert("last".into(), json!(0));
        record.insert("stageCnt".into(), json!({}));
        record.insert("bandCnt".into(), json!({}));
        record.insert("bandGrade".into(), json!({}));
        outer.insert("record".into(), Value::Object(record));
    }

    state.set_value(&["rlv2", "outer", theme], Value::Object(outer))?;
    Ok(())
}

/// 只解析本次待选快照中的选项；优先按编号匹配，分队 ID 必须唯一。
pub(super) fn resolve_initial_relic<'a>(
    event: &'a Value,
    select: &str,
) -> Option<(&'a str, &'a Value)> {
    if select.is_empty() {
        return None;
    }
    let items = event["content"]["initRelic"]["items"].as_object()?;
    if let Some((key, item)) = items.get_key_value(select) {
        return Some((key.as_str(), item));
    }
    let mut matches = items.iter().filter(|(_, item)| item["id"].as_str() == Some(select));
    let (key, item) = matches.next()?;
    matches.next().is_none().then_some((key.as_str(), item))
}

pub(super) fn finish_mapped_opening(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    theme: &str,
    mut current: Value,
    mut player: Value,
    event: Value,
) -> RuleResult<Vec<Value>> {
    let mut candidate = state.fork();
    let pushes = if event["type"] == "GAME_INIT_TEAM" {
        let path = ["rlv2", "run", "mappedCharacter"];
        let character = crate::ext::ext_get(&mut candidate, &path).or_bad_request("没有待加入的映射对象")?;
        current["troop"]["chars"]["1"] = character;
        crate::ext::ext_remove(&mut candidate, &path)?;
        candidate.save_part("troop", current["troop"].take())?;
        Vec::new()
    } else {
        let pushes = grant_mode_relics(
            &mut candidate, pkg, now, theme, &mut current, &mut player, &event,
        )?;
        for part in ["inventory", "module", "buff"] {
            candidate.set_value(&["rlv2", "current", part], current[part].take())?;
        }
        pushes
    };
    candidate.save_part("player", player)?;
    *state = candidate;
    Ok(pushes)
}

pub(super) fn grant_mode_relics(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    theme: &str,
    current: &mut Value,
    player: &mut Value,
    event: &Value,
) -> RuleResult<Vec<Value>> {
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, theme)
        .ok_or_else(|| RuleError::internal(format!("缺少集成战略主题内容 {theme}")))?;
    let items = event["content"]["initModeRelic"]["items"].as_array().or_internal("开局藏品列表缺失")?;
    let mut pushes = Vec::new();
    let mut grant = |id: &str, count: i64| -> RuleResult {
        pushes.extend(super::battle_reward::grant_reward_item(
            state, pkg, theme, &detail, player, current, &json!({"id":id,"count":count}), now,
        )?);
        Ok(())
    };
    for item in items {
        let id = item.as_str().filter(|id| !id.is_empty()).or_internal("开局藏品编号缺失")?;
        grant(id, 1)?;
        if theme == "rogue_2" {
            for buff in relic_buffs(pkg, theme, id)
                .into_iter()
                .flatten()
                .filter(|buff| buff.key == "immediate_reward")
            {
                if let Some(reward) = buff.text("id") {
                    grant(&reward, buff.num("count").unwrap_or(1.0) as i64)?;
                }
            }
        }
    }
    Ok(pushes)
}

pub(super) fn init_relic_items(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    init: &Record<'_>,
    mode: &str,
) -> Value {
    let ids = vec_strings(init, "InitialBandRelic");
    let band = state
        .get(&["rlv2", "outer", theme, "collect", "band"])
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let band_refs = band_ref_rows(detail);
    let special = theme == "rogue_2" && matches!(mode, "MONTH_TEAM" | "CHALLENGE");
    let available = |id: &str| {
        if special && !band_refs.iter().any(|(key, row)| key == id && row.band_level > 0) {
            return true;
        }
        band.is_empty() || band.get(id).and_then(|row| row["state"].as_i64()) == Some(1)
    };
    let max_level: std::collections::HashMap<String, i64> = {
        let mut map: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
        for (id, row) in &band_refs {
            if row.normal_band_id.is_empty() || !available(id) || !ids.contains(id) {
                continue;
            }
            let level = row.band_level;
            map.entry(row.normal_band_id.clone())
                .and_modify(|cur| *cur = (*cur).max(level))
                .or_insert(level);
        }
        map
    };
    let mut items = Map::new();
    let mut slot = 0i64;
    for id in ids {
        if theme == "rogue_4" && mode == "NORMAL"
            && matches!(id.as_str(), "rogue_4_band_20" | "rogue_4_band_26" | "rogue_4_band_27")
        {
            if id == "rogue_4_band_20" && available(&id) {
                let unlocked = state.get(&["rlv2", "outer", theme, "buff", "unlocked"]);
                let granted = if buff_unlocked(unlocked.as_ref(), "rogue_4_outbuff_75") {
                    "rogue_4_band_27"
                } else if buff_unlocked(unlocked.as_ref(), "rogue_4_outbuff_65") {
                    "rogue_4_band_26"
                } else {
                    &id
                };
                items.insert(slot.to_string(), json!({"id":granted,"count":1}));
                slot += 1;
            }
            continue;
        }
        if theme == "rogue_5" && matches!(id.as_str(), "rogue_5_band_3" | "rogue_5_band_4") {
            if id == "rogue_5_band_3" {
                let granted = training_effects::account_band(state, pkg, theme, &id).unwrap_or(&id);
                items.insert(slot.to_string(), json!({"id":granted,"count":1}));
                slot += 1;
            }
            continue;
        }
        if !band.is_empty() {
            if !available(&id) {
                continue;
            }
            if let Some((_, row)) = band_refs.iter().find(|(key, _)| key == &id) {
                let top = max_level
                    .get(&row.normal_band_id)
                    .copied()
                    .unwrap_or(row.band_level);
                if row.band_level != top {
                    continue;
                }
            }
        }
        items.insert(slot.to_string(), json!({ "id": id, "count": 1 }));
        slot += 1;
    }
    Value::Object(items)
}

pub(super) fn init_gift_items(pkg: &Package, theme: &str, legacy: &[String]) -> Vec<Value> {
    let mut order: Vec<String> = Vec::new();
    let mut counts: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for id in legacy {
        let Some(buffs) = relic_buffs(pkg, theme, id) else {
            continue;
        };
        for buff in buffs {
            if buff.key != "init_gift" {
                continue;
            }
            let (Some(item), Some(count)) = (buff.text("id"), buff.num("count")) else {
                continue;
            };
            let count = count as i64;
            if count <= 0 {
                continue;
            }
            if !counts.contains_key(&item) {
                order.push(item.clone());
            }
            *counts.entry(item).or_insert(0) += count;
        }
    }
    order
        .into_iter()
        .map(|id| {
            let count = counts.get(&id).copied().unwrap_or(1);
            json!({ "id": id, "count": count })
        })
        .collect()
}

/// 客户端按 ExploreTools 的原始键序展示与选择探索工具。
pub(super) fn challenge_explore_tool_items(detail: &Record<'_>, mode: &str) -> Option<Value> {
    if mode != "CHALLENGE" {
        return None;
    }
    let rows = detail.list("ExploreTools")?;
    let mut items = Map::new();
    let mut slot = 0usize;
    for entry in rows.records() {
        let Some(id) = entry.str("Key") else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        items.insert(slot.to_string(), json!({ "id": id, "count": 1 }));
        slot += 1;
    }
    (!items.is_empty()).then_some(Value::Object(items))
}

pub(super) fn pick_band_grant(
    pkg: &Package,
    theme: &str,
    relic_id: &str,
    now: i64,
    select: &str,
    pool_config: Option<&RunPoolConfig>,
) -> String {
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme) else {
        return relic_id.to_string();
    };
    let Some(relics) = detail.list("Relics") else {
        return relic_id.to_string();
    };
    let prefix = format!("{relic_id}_");
    let mut variants: Vec<String> = Vec::new();
    for entry in relics.records() {
        let Some(key) = entry.str("Key") else {
            continue;
        };
        let Some(suffix) = key.strip_prefix(&prefix) else {
            continue;
        };
        if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
            variants.push(key.to_string());
        }
    }
    if variants.is_empty() {
        return relic_id.to_string();
    }
    variants.sort();
    let mut rng = SeededRng::new(seed(now, theme, select));
    let Some(picked) = pool_index(&mut rng, &variants, pool_config, PoolKind::BandVariant) else {
        return relic_id.to_string();
    };
    variants
        .get(picked.min(variants.len() - 1))
        .cloned()
        .unwrap_or_else(|| relic_id.to_string())
}

/// 除 DicePredefines 外，内容包只提供模块常量与候选池，未提供完整初值。
pub(super) fn module_state(
    pkg: &Package,
    theme: &str,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
    unlocked: Option<&Value>,
) -> Value {
    let Some(module) = pkg.record(RLV2_TABLE, RLV2_MODULES, theme) else {
        return json!({});
    };
    let mut out = Map::new();
    if module.table("SanCheck").is_some() {
        // 满灯火为 100，抓包中的 70 已扣除难度惩罚。
        out.insert("san".into(), json!({ "sanity": 100 }));
    }
    if let Some(dice) = module.table("Dice") {
        // 官方 createGame 2/2：predefine 1 + 已解锁 outbuff 的 display_dice_point。
        let count = dice_predefine_count(&dice, mode, mode_grade, predefined)
            + unlocked_dice_points(pkg, theme, unlocked);
        out.insert("dice".into(), json!({ "id": "", "count": count }));
    }
    if module.table("Chaos").is_some() {
        out.insert(
            "chaos".into(),
            json!({
                "value": 0,
                "level": 0,
                "curMaxValue": sami_chaos::initial_threshold(pkg, mode, mode_grade, predefined),
                "chaosList": [],
                "predict": "",
                "deltaChaos": { "dValue": 0, "preLevel": 0, "afterLevel": 0, "dChaos": [] },
                "lastBattleGain": 0,
            }),
        );
    }
    if module.table("TotemBuff").is_some() {
        out.insert(
            "totem".into(),
            json!({ "totemPiece": [], "predictTotemId": "" }),
        );
    }
    if module.table("Vision").is_some() {
        out.insert("vision".into(), json!({ "value": 0, "isMax": false }));
    }
    if let Some(fragment) = module.table("Fragment") {
        let limit = fragment.table("ModuleConsts")
            .and_then(|row| row.i64("LimitWeightThresholdValue")).unwrap_or(5);
        out.insert(
            "fragment".into(),
            json!({
                "totalWeight": 0,
                "limitWeight": limit,
                "overWeight": limit * 3 / 2,
                "fragments": {},
                "troopWeights": {},
                "troopCarry": [],
                "currInspiration": null,
            }),
        );
    }
    if module.table("Disaster").is_some() {
        out.insert(
            "disaster".into(),
            json!({ "curDisaster": null, "disperseStep": 0 }),
        );
    }
    if module.table("NodeUpgrade").is_some() {
        out.insert("nodeUpgrade".into(), json!({ "nodeTypeInfoMap": {} }));
    }
    if module.table("Copper").is_some() {
        out.insert("copper".into(), jiyuan_copper::projection());
    }
    if module.table("Wrath").is_some() {
        out.insert("wrath".into(), json!({ "wraths": [], "newWrath": -1 }));
    }
    if module.table("Sky").is_some() {
        out.insert("sky".into(), json!({"zones": {}}));
    }
    if module.table("GridZone").is_some() {
        out.insert(
            "gridZone".into(),
            json!({ "zones": {}, "stepRemain": 0, "needConfirmStepZero": false }),
        );
    }
    if module.table("Weather").is_some() {
        out.insert(
            "weather".into(),
            json!({
                "currentMain": "",
                "currentSub": "",
                "eye": "",
                "effectArea": {},
                "weatherStep": 0,
            }),
        );
    }
    if module.table("Scrap").is_some() {
        out.insert(
            "scrap".into(),
            json!({
                "activeVehicle": { "isWalk": true },
                "inventory": {},
                "limit": 10,
            }),
        );
    }
    Value::Object(out)
}

fn dice_predefine_count(
    dice: &Record<'_>,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
) -> i64 {
    let Some(rows) = dice.list("DicePredefines") else {
        return 1;
    };
    let want = mode_id(mode);
    let predefined = predefined.unwrap_or("");
    for i in 0..rows.len() {
        let Some(row) = rows.table(i) else { continue };
        if row.i64("ModeId") != Some(want) {
            continue;
        }
        if row.i64_or_zero("ModeGrade") != mode_grade {
            continue;
        }
        if row.str("PredefinedId").unwrap_or("") != predefined {
            continue;
        }
        return row.i64("InitialDiceCount").unwrap_or(1);
    }
    1
}

pub(super) fn buff_unlocked(unlocked: Option<&Value>, buff_id: &str) -> bool {
    let Some(map) = unlocked.and_then(Value::as_object) else {
        return false;
    };
    match map.get(buff_id) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(num)) => num.as_i64().unwrap_or(1) > 0,
        Some(_) => true,
    }
}

fn unlocked_dice_points(pkg: &Package, theme: &str, unlocked: Option<&Value>) -> i64 {
    if theme != "rogue_2" {
        return 0;
    }
    let Some(map) = unlocked.and_then(Value::as_object) else {
        return 0;
    };
    if map.is_empty() {
        return 0;
    }
    let Some(root) = pkg.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable") else {
        return 0;
    };
    let Some(developments) = root
        .table("CustomizeData")
        .and_then(|customize| customize.table("Rl02"))
        .and_then(|rl02| rl02.list("Developments"))
    else {
        return 0;
    };
    let mut total = 0;
    for row in developments.records() {
        let Some(node_id) = row.str("Key") else {
            continue;
        };
        if !buff_unlocked(unlocked, node_id) {
            continue;
        }
        let Some(value) = row.table("Value") else {
            continue;
        };
        let Some(display) = value.list("BuffDisplayInfo") else {
            continue;
        };
        for item in display.records() {
            if item.str("DisplayType") != Some("display_dice_point") {
                continue;
            }
            total += item.i64_or_zero("DisplayNum");
        }
    }
    total
}

pub(super) fn startbuff_scene(theme: &str) -> String {
    let num = theme.strip_prefix("rogue_").unwrap_or("1");
    if num == "1" {
        "scene_startbuff_enter".to_string()
    } else {
        format!("scene_ro{num}_startbuff_enter")
    }
}

pub(super) fn startbuff_choices(
    _pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    now: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Value {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(choices) = detail.list("Choices") {
        for entry in choices.records() {
            let Some(key) = entry.str("Key") else {
                continue;
            };
            if !key.contains("startbuff") {
                continue;
            }
            if theme == "rogue_6" {
                let suffix = key.rsplit('_').next().unwrap_or("");
                match suffix.parse::<i64>() {
                    Ok(num) if num > 6 => continue,
                    Ok(_) => {}
                    Err(_) => continue,
                }
            }
            candidates.push(key.to_string());
        }
    }
    candidates.sort();
    let picked = pick_pool_n(
        seed(now, theme, "startbuff"),
        &candidates,
        3,
        pool_config,
        PoolKind::StartBuff,
    );
    let mut map = Map::new();
    for id in picked {
        map.insert(id, json!(1));
    }
    Value::Object(map)
}
